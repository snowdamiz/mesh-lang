//! Shared content-addressed native proof writer. Adjacent export checks
//! its deadline only after complete staging and before publication.
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct StagedArtifact {
    path: PathBuf,
    file: tempfile::NamedTempFile,
}

pub(super) fn stage_artifact(directory: &Path, bytes: &[u8]) -> io::Result<StagedArtifact> {
    std::fs::create_dir_all(directory)?;
    let hash = Sha256::digest(bytes);
    let path = directory.join(format!("Proof_{hash:x}.mesh-proof.json"));
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(bytes)?;
    Ok(StagedArtifact { path, file })
}

fn publish_artifact(staged: StagedArtifact, bytes: &[u8]) -> io::Result<PathBuf> {
    let StagedArtifact { path, file } = staged;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(path),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = std::fs::symlink_metadata(&path)?;
            if metadata.is_file()
                && metadata.len() == bytes.len() as u64
                && std::fs::read(&path)? == bytes
            {
                Ok(path)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("proof artifact differs at {}", path.display()),
                ))
            }
        }
        Err(error) => Err(error.error),
    }
}

/// The legacy writer retains its prior staging and publication semantics.
pub(super) fn save_artifact(directory: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    publish_artifact(stage_artifact(directory, bytes)?, bytes)
}

#[derive(Debug)]
pub(super) enum PublicationError {
    Deadline,
    Io(io::Error),
}

pub(super) fn publish_before(
    staged: StagedArtifact,
    bytes: &[u8],
    deadline: Instant,
) -> Result<PathBuf, PublicationError> {
    if Instant::now() >= deadline {
        return Err(PublicationError::Deadline);
    }
    // This is the final commit point for newly published adjacent evidence.
    // Do not convert a completed publication into a timeout afterwards.
    publish_artifact(staged, bytes).map_err(PublicationError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn adjacent_deadline_expired_after_staging_never_publishes_or_removes_existing() {
        let directory = tempfile::tempdir().unwrap();
        let bytes = b"already checked canonical proof bytes";
        // Deterministic expiration after complete staging: no sleeps or
        // timing race. A prior check at entry would not be sufficient.
        let staged = stage_artifact(directory.path(), bytes).unwrap();
        let target = staged.path.clone();
        let scratch = staged.file.path().to_owned();
        assert_eq!(fs::read(&scratch).unwrap(), bytes);
        assert!(!target.exists());
        assert!(matches!(
            publish_before(staged, bytes, Instant::now()),
            Err(PublicationError::Deadline)
        ));
        assert!(!target.exists());
        assert!(!scratch.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);

        // An expired attempt must not remove or alter an earlier proof,
        // even if the earlier target contains differing bytes.
        for existing in [bytes.as_slice(), b"different prior bytes".as_slice()] {
            fs::write(&target, existing).unwrap();
            let staged = stage_artifact(directory.path(), bytes).unwrap();
            let scratch = staged.file.path().to_owned();
            assert!(matches!(
                publish_before(staged, bytes, Instant::now()),
                Err(PublicationError::Deadline)
            ));
            assert_eq!(fs::read(&target).unwrap(), existing);
            assert!(!scratch.exists());
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn adjacent_publication_and_legacy_writer_share_exact_no_clobber_semantics() {
        let directory = tempfile::tempdir().unwrap();
        let bytes = b"already checked canonical proof bytes";
        let staged = stage_artifact(directory.path(), bytes).unwrap();
        let target = staged.path.clone();
        let deadline = Instant::now() + Duration::from_secs(60);
        assert_eq!(publish_before(staged, bytes, deadline).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert_eq!(save_artifact(directory.path(), bytes).unwrap(), target);
        assert_eq!(
            publish_before(
                stage_artifact(directory.path(), bytes).unwrap(),
                bytes,
                deadline
            )
            .unwrap(),
            target
        );
        fs::write(&target, b"different prior bytes").unwrap();
        assert!(matches!(
            publish_before(stage_artifact(directory.path(), bytes).unwrap(), bytes, deadline),
            Err(PublicationError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists
        ));
        assert_eq!(
            save_artifact(directory.path(), bytes).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&target).unwrap(), b"different prior bytes");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
