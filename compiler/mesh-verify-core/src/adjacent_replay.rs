//! Versioned positive evidence for the guarded adjacent-divmod checkpoint.
//! Detached checking establishes the stated original model, not source
//! authority. Project replay must regenerate requirement, model, bindings
//! and checked-source digest. The ordinary scalar v2/v3 wire is unchanged.

use crate::replay::{self, BindingTrace, ReplayError, Requirement, MAX_ARTIFACT_BYTES};
use crate::scalar::Model;
use crate::scalar_divmod_checkpoint as checkpoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const FORMAT: &str = "mesh-native-adjacent-divmod-replay";
pub const ARTIFACT_VERSION: u32 = 1;
const DOMAIN: &[u8] = b"mesh-native-adjacent-divmod-obligation-v1\0";

#[derive(Debug)]
pub enum Error {
    Replay(ReplayError),
    Checkpoint(checkpoint::Error),
    ProjectSourceMismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replay(e) => e.fmt(f),
            Self::Checkpoint(e) => e.fmt(f),
            Self::ProjectSourceMismatch => write!(
                f,
                "adjacent replay source does not match the checked project"
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<ReplayError> for Error {
    fn from(value: ReplayError) -> Self {
        Self::Replay(value)
    }
}
impl From<checkpoint::Error> for Error {
    fn from(value: checkpoint::Error) -> Self {
        Self::Checkpoint(value)
    }
}
type Result<T> = std::result::Result<T, Error>;

/// Untrusted wire payload. Only checked construction/decoding/replay conveys
/// validity. A source digest supplied by a producer is not source authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjacentArtifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    checkpoint_version: u32,
    hash_algorithm: String,
    pub requirement: Requirement,
    pub model: Model,
    pub bindings: BindingTrace,
    pub source_digest: [u8; 32],
    pub obligation_digest: String,
    evidence: checkpoint::Evidence,
}

fn bound_identity(
    requirement: &Requirement,
    model: &Model,
    bindings: &BindingTrace,
    source_digest: &[u8; 32],
) -> Result<String> {
    // Reuse the exact existing requirement, model and trace validation and
    // their canonical identity. First source-bound slice is direct scalar
    // roots only; no inferred helper-source authority.
    let scalar = replay::obligation_digest(requirement, model, Some(bindings))?;
    if bindings.frames.len() != 2 {
        return Err(ReplayError::InvalidBinding(
            "adjacent source binding requires exactly two direct roots",
        )
        .into());
    }
    let mut hash = Sha256::new();
    hash.update(DOMAIN);
    hash.update(ARTIFACT_VERSION.to_le_bytes());
    hash.update(replay::MODEL_VERSION.to_le_bytes());
    hash.update(replay::SEMANTICS_VERSION.to_le_bytes());
    hash.update(checkpoint::CHECKPOINT_VERSION.to_le_bytes());
    hash.update(scalar.as_bytes()); // fixed 64 lowercase hex bytes
    hash.update(source_digest); // fixed 32 bytes
    Ok(format!("{:x}", hash.finalize()))
}

fn limit(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_ARTIFACT_BYTES {
        return Err(ReplayError::LimitExceeded {
            resource: "artifact bytes",
            limit: MAX_ARTIFACT_BYTES,
        }
        .into());
    }
    Ok(())
}

impl AdjacentArtifact {
    /// The original, never reduced, checkpoint model identity. Valid after
    /// checked construction or decoding, like the public obligation digest.
    pub fn model_digest(&self) -> &str {
        self.evidence.original_model_digest()
    }

    pub fn source_digest_hex(&self) -> String {
        self.source_digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Positive-only issuance for the exact original scalar model. No
    /// fallback to direct search, no assumed division value or eager erasure.
    pub fn prove_bound(
        requirement: Requirement,
        model: Model,
        bindings: BindingTrace,
        source_digest: [u8; 32],
    ) -> Result<Self> {
        let obligation_digest = bound_identity(&requirement, &model, &bindings, &source_digest)?;
        let evidence = checkpoint::prove(&model)?;
        let artifact = Self {
            format: FORMAT.into(),
            artifact_version: ARTIFACT_VERSION,
            model_version: replay::MODEL_VERSION,
            semantics_version: replay::SEMANTICS_VERSION,
            checkpoint_version: checkpoint::CHECKPOINT_VERSION,
            hash_algorithm: replay::HASH_ALGORITHM.into(),
            requirement,
            model,
            bindings,
            source_digest,
            obligation_digest,
            evidence,
        };
        artifact.check()?;
        artifact.check_independent()?;
        artifact.canonical_json()?;
        Ok(artifact)
    }

    fn check_identity(&self) -> Result<()> {
        for (field, valid) in [
            ("format", self.format == FORMAT),
            (
                "artifact_version",
                self.artifact_version == ARTIFACT_VERSION,
            ),
            ("model_version", self.model_version == replay::MODEL_VERSION),
            (
                "semantics_version",
                self.semantics_version == replay::SEMANTICS_VERSION,
            ),
            (
                "checkpoint_version",
                self.checkpoint_version == checkpoint::CHECKPOINT_VERSION,
            ),
            (
                "hash_algorithm",
                self.hash_algorithm == replay::HASH_ALGORITHM,
            ),
        ] {
            if !valid {
                return Err(ReplayError::UnsupportedHeader(field).into());
            }
        }
        if self.obligation_digest
            != bound_identity(
                &self.requirement,
                &self.model,
                &self.bindings,
                &self.source_digest,
            )?
        {
            return Err(ReplayError::ObligationDigestMismatch.into());
        }
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        self.check_identity()?;
        checkpoint::check(&self.model, &self.evidence)?;
        Ok(())
    }

    pub fn check_independent(&self) -> Result<()> {
        self.check_identity()?;
        checkpoint::check_independent(&self.model, &self.evidence)?;
        Ok(())
    }

    pub fn check_project_bound(
        &self,
        requirement: &Requirement,
        model: &Model,
        bindings: &BindingTrace,
        source_digest: &[u8; 32],
    ) -> Result<()> {
        if &self.requirement != requirement {
            return Err(ReplayError::ProjectRequirementMismatch.into());
        }
        if &self.model != model {
            return Err(ReplayError::ProjectModelMismatch.into());
        }
        if &self.bindings != bindings {
            return Err(ReplayError::ProjectBindingMismatch.into());
        }
        if &self.source_digest != source_digest {
            return Err(Error::ProjectSourceMismatch);
        }
        self.check()
    }

    fn canonical_json(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(ReplayError::Json)?;
        limit(&bytes)?;
        Ok(bytes)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        self.canonical_json()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        limit(bytes)?;
        let artifact: Self = serde_json::from_slice(bytes).map_err(ReplayError::Json)?;
        if artifact.canonical_json()? != bytes {
            return Err(ReplayError::NonCanonical.into());
        }
        artifact.check()?;
        Ok(artifact)
    }
}
