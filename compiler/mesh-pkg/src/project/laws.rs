//! Law discovery shared by verification and source packaging.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::manifest::Manifest;
use mesh_common::work_control::WorkControl;

use super::DiscoveryError;

type LawError = DiscoveryError<String>;

#[derive(Debug, PartialEq, Eq)]
pub struct LawFiles {
    /// Sorted, unique, package-relative roots. The default is `.`.
    pub roots: Vec<PathBuf>,
    /// Sorted, unique, package-relative regular `.law` files.
    pub paths: Vec<PathBuf>,
    /// Eligible open documents that are not yet saved. A disk-only discovery
    /// never has virtual paths.
    pub virtual_paths: Vec<PathBuf>,
}

/// Normalize a path to portable `/` separators for law inventory keys and diagnostic locations.
pub fn portable_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| format!("Law path '{}' is not UTF-8", path.display()))?;
    Ok(path.replace(std::path::MAIN_SEPARATOR, "/"))
}

pub fn discover(package: &Path, manifest: Option<&Manifest>) -> Result<LawFiles, String> {
    discover_with_work(package, manifest, &[], &WorkControl::cli()).map_err(DiscoveryError::cli)
}

/// Discover using the CLI walker, then extend membership only in directories
/// actually reached by that walker. Overlay paths are package-relative.
pub(crate) fn discover_with_work(
    package: &Path,
    manifest: Option<&Manifest>,
    open_laws: &[PathBuf],
    work: &WorkControl<'_>,
) -> Result<LawFiles, LawError> {
    let roots = match manifest.and_then(|manifest| manifest.verify.law_roots.as_deref()) {
        None => BTreeSet::from([PathBuf::from(".")]),
        Some([]) => {
            return Err(LawError::Rule(
                "[verify].law_roots must contain at least one directory".into(),
            ))
        }
        Some(roots) => roots
            .iter()
            .map(|root| checked_root(package, root, work))
            .collect::<Result<BTreeSet<_>, _>>()?,
    };

    let mut paths = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for root in &roots {
        let dir = if root == Path::new(".") {
            Path::new("")
        } else {
            root
        };
        walk(package, dir, &mut visited, &mut paths, work)?;
    }
    let mut virtual_paths = BTreeSet::new();
    for path in open_laws {
        work.charge(64)?;
        if paths.contains(path)
            || path.extension().is_none_or(|extension| extension != "law")
            || !path.parent().is_some_and(|parent| visited.contains(parent))
            || path
                .file_name()
                .is_none_or(|name| excluded(&name.to_string_lossy(), false))
        {
            continue;
        }
        // An unsaved regular-file document may extend membership, but not
        // replace a directory or a disk entry omitted by the CLI walk.
        match fs::symlink_metadata(package.join(path)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                virtual_paths.insert(path.clone());
            }
            Err(error) => {
                return Err(LawError::Rule(format!(
                    "Failed to discover law '{}': {error}",
                    package.join(path).display()
                )))
            }
        }
    }
    paths.extend(virtual_paths.iter().cloned());
    work.checkpoint()?;
    Ok(LawFiles {
        roots: roots.into_iter().collect(),
        paths: paths.into_iter().collect(),
        virtual_paths: virtual_paths.into_iter().collect(),
    })
}

fn checked_root(package: &Path, text: &str, work: &WorkControl<'_>) -> Result<PathBuf, LawError> {
    work.charge(text.len().saturating_add(1))?;
    let fail = |reason| format!("Invalid [verify].law_roots directory `{text}`: {reason}");
    if text.trim().is_empty() || text.contains(['\\', ':']) {
        return Err(LawError::Rule(fail(
            "expected a package-relative path using '/'",
        )));
    }
    let mut relative = PathBuf::new();
    for component in Path::new(text).components() {
        work.charge(64)?;
        match component {
            Component::CurDir => continue,
            Component::Normal(name)
                if !excluded(
                    name.to_string_lossy().as_ref(),
                    relative.as_os_str().is_empty(),
                ) =>
            {
                relative.push(name);
            }
            Component::Normal(_) => {
                return Err(LawError::Rule(fail(
                    "hidden paths and build output are excluded",
                )))
            }
            _ => return Err(LawError::Rule(fail("expected a path inside the package"))),
        }
        let dir = package.join(&relative);
        let metadata = fs::symlink_metadata(&dir).map_err(|error| {
            LawError::Rule(format!(
                "{} ({error})",
                fail("directory could not be opened")
            ))
        })?;
        if metadata.is_symlink() {
            return Err(LawError::Rule(fail("symbolic links are excluded")));
        }
        if !metadata.is_dir() {
            return Err(LawError::Rule(fail("expected a directory")));
        }
        if super::is_package_boundary(&dir)
            .map_err(|error| LawError::Rule(format!("{}: {error}", dir.display())))?
        {
            return Err(LawError::Rule(fail("nested packages are excluded")));
        }
    }
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    Ok(relative)
}

fn excluded(name: &str, at_package_root: bool) -> bool {
    name.starts_with('.') || (at_package_root && matches!(name, "build" | "dist" | "target"))
}

fn walk(
    package: &Path,
    relative: &Path,
    visited: &mut BTreeSet<PathBuf>,
    paths: &mut BTreeSet<PathBuf>,
    work: &WorkControl<'_>,
) -> Result<(), LawError> {
    work.charge(1)?;
    if !visited.insert(relative.to_path_buf()) {
        return Ok(());
    }
    let dir = package.join(relative);
    let fail = |error| {
        LawError::Rule(format!(
            "Failed to discover laws in '{}': {error}",
            dir.display()
        ))
    };
    let mut entries = Vec::new();
    let mut directory = fs::read_dir(&dir).map_err(fail)?;
    loop {
        work.charge(64)?;
        let Some(entry) = directory.next() else { break };
        let entry = entry.map_err(fail)?;
        entries.push((entry.file_name(), entry));
    }
    work.charge(entries.len())?;
    entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    for (name, entry) in entries {
        work.charge(1)?;
        let kind = entry.file_type().map_err(fail)?;
        if excluded(
            name.to_string_lossy().as_ref(),
            relative.as_os_str().is_empty() && (kind.is_dir() || kind.is_symlink()),
        ) {
            continue;
        }
        let path = relative.join(name);
        if kind.is_symlink() {
            return Err(LawError::Rule(format!(
                "Law discovery path '{}' must not be a symbolic link",
                entry.path().display()
            )));
        }
        if kind.is_dir() && !super::is_package_boundary(&entry.path()).map_err(fail)? {
            walk(package, &path, visited, paths, work)?;
        } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "law") {
            paths.insert(path);
        }
    }
    Ok(())
}
