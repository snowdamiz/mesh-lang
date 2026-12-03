//! Law discovery shared by verification and source packaging.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::manifest::Manifest;

pub struct LawFiles {
    /// Sorted, unique, package-relative roots. The default is `.`.
    pub roots: Vec<PathBuf>,
    /// Sorted, unique, package-relative regular `.law` files.
    pub paths: Vec<PathBuf>,
}

pub fn discover(package: &Path, manifest: Option<&Manifest>) -> Result<LawFiles, String> {
    let roots = match manifest.and_then(|manifest| manifest.verify.law_roots.as_deref()) {
        None => BTreeSet::from([PathBuf::from(".")]),
        Some([]) => return Err("[verify].law_roots must contain at least one directory".into()),
        Some(roots) => roots
            .iter()
            .map(|root| checked_root(package, root))
            .collect::<Result<BTreeSet<_>, _>>()?,
    };

    let mut paths = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for root in &roots {
        // Use an empty relative path internally so descendants are canonical,
        // including when an explicit root overlaps the package root.
        let dir = if root == Path::new(".") {
            Path::new("")
        } else {
            root
        };
        walk(package, dir, &mut visited, &mut paths)?;
    }
    Ok(LawFiles {
        roots: roots.into_iter().collect(),
        paths: paths.into_iter().collect(),
    })
}

fn checked_root(package: &Path, text: &str) -> Result<PathBuf, String> {
    let fail = |reason| format!("Invalid [verify].law_roots directory `{text}`: {reason}");
    if text.trim().is_empty() || text.contains(['\\', ':']) {
        return Err(fail("expected a package-relative path using '/'"));
    }
    let mut relative = PathBuf::new();
    for component in Path::new(text).components() {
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
            Component::Normal(_) => return Err(fail("hidden paths and build output are excluded")),
            _ => return Err(fail("expected a path inside the package")),
        }
        let dir = package.join(&relative);
        let metadata = fs::symlink_metadata(&dir)
            .map_err(|error| format!("{} ({error})", fail("directory could not be opened")))?;
        if metadata.is_symlink() {
            return Err(fail("symbolic links are excluded"));
        }
        if !metadata.is_dir() {
            return Err(fail("expected a directory"));
        }
        if super::is_package_boundary(&dir)
            .map_err(|error| format!("{}: {error}", dir.display()))?
        {
            return Err(fail("nested packages are excluded"));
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
) -> Result<(), String> {
    if !visited.insert(relative.to_path_buf()) {
        return Ok(());
    }
    let dir = package.join(relative);
    let fail = |error| format!("Failed to discover laws in '{}': {error}", dir.display());
    let mut entries = fs::read_dir(&dir)
        .map_err(fail)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    entries.sort_unstable_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let kind = entry.file_type().map_err(fail)?;
        if excluded(
            name.to_string_lossy().as_ref(),
            relative.as_os_str().is_empty() && (kind.is_dir() || kind.is_symlink()),
        ) {
            continue;
        }
        let path = relative.join(name);
        if kind.is_symlink() {
            return Err(format!(
                "Law discovery path '{}' must not be a symbolic link",
                entry.path().display()
            ));
        }
        if kind.is_dir() && !super::is_package_boundary(&entry.path()).map_err(fail)? {
            walk(package, &path, visited, paths)?;
        } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "law") {
            paths.insert(path);
        }
    }
    Ok(())
}

/// A freshly checked, single standalone law source in the root package.
/// This restricted owner does not admit a theorem or establish its proof.
/// Standalone laws have no runtime ModuleId; callers must not invent one.
///
/// The constructor uses the same frontend and law discovery as verification.
/// Other admitted laws, embedded logic, dependencies and native bindings are
/// outside the isolated fragment, rather than silently omitted. Like ordinary
/// verification, loading assumes the project is not concurrently rewritten.
pub struct CheckedStandaloneLogicSource {
    root: PathBuf,
    package: crate::manifest::SourcePackageIdentity,
    roots: Vec<PathBuf>,
    path: PathBuf,
    text: String,
}

/// Minted together from one checked project load. Callers cannot assemble
/// a source owner and a different frontend snapshot into this authority.
pub struct CheckedStandaloneLogicProject {
    owner: CheckedStandaloneLogicSource,
    analysis: crate::frontend::Analysis,
}

impl CheckedStandaloneLogicProject {
    pub fn owner(&self) -> &CheckedStandaloneLogicSource {
        &self.owner
    }

    pub fn into_parts(self) -> (CheckedStandaloneLogicSource, crate::frontend::Analysis) {
        (self.owner, self.analysis)
    }
}

impl CheckedStandaloneLogicSource {
    pub fn load(root: &Path) -> Result<Self, String> {
        Self::load_with_analysis(root).map(|checked| checked.owner)
    }

    /// Return the actual checked analysis alongside the minted source owner.
    /// The compiler must use this snapshot to build the owning Program.
    pub fn load_with_analysis(root: &Path) -> Result<CheckedStandaloneLogicProject, String> {
        use crate::frontend::{check, CheckOptions, Target};
        use std::io::Read;

        let root = root.canonicalize().map_err(|error| error.to_string())?;
        let manifest_path = root.join("mesh.toml");
        require_owned_regular_file(&manifest_path)?;
        let (manifest, manifest_source) = Manifest::from_file_with_source(&manifest_path)
            .map_err(|error| error.message().to_owned())?;
        if !manifest.dependencies.is_empty() || manifest.native.is_some() {
            return Err("standalone logic owner requires a root package without dependencies or native bindings".into());
        }

        let frontend = check(Target::Project { root: &root }, &CheckOptions::cli());
        if let Some(error) = frontend
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.severity() == mesh_diagnostics::Severity::Error)
        {
            return Err(format!(
                "standalone logic owner requires a successfully checked project: {}",
                error.message()
            ));
        }
        let analysis = frontend.analysis.ok_or("missing checked project")?;
        let checked_manifest = analysis
            .manifest
            .as_ref()
            .ok_or("missing checked manifest")?;
        let package = crate::manifest::SourcePackageIdentity::from(checked_manifest);
        require_owned_regular_file(&manifest_path)?;
        if package != crate::manifest::SourcePackageIdentity::from(&manifest)
            || !checked_manifest.dependencies.is_empty()
            || checked_manifest.native.is_some()
            || super::read_file(&manifest_path).map_err(|error| error.message().to_owned())?
                != manifest_source
        {
            return Err("standalone logic package changed while checking".into());
        }
        if analysis
            .project
            .graph
            .modules
            .iter()
            .any(|module| module.dependency_root.is_some())
            || analysis
                .project
                .module_parses
                .iter()
                .any(|parse| parse.tree().logic_blocks().next().is_some())
        {
            return Err("embedded or dependency logic is outside the standalone owner".into());
        }

        let LawFiles { roots, paths } = discover(&root, Some(checked_manifest))?;
        let [path] = paths.as_slice() else {
            return Err("standalone logic owner requires exactly one discovered law file".into());
        };
        // Use the actual discovered relative path, never a caller-selected
        // file. Limit the read before allocating the held source text.
        let full = root.join(path);
        require_owned_regular_file(&full)?;
        let max = mesh_parser::logic::closed_string::MAX_HELD_SOURCE_BYTES;
        let mut bytes = Vec::new();
        fs::File::open(&full)
            .map_err(|error| error.to_string())?
            .take((max + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > max {
            return Err("standalone logic source exceeds the byte limit".into());
        }
        let text = String::from_utf8(bytes).map_err(|_| "standalone logic source is not UTF-8")?;
        if !mesh_parser::logic::is_logic_file(&text) {
            return Err("standalone owner does not contain a logic file".into());
        }
        Ok(CheckedStandaloneLogicProject {
            owner: Self {
                root,
                package,
                roots,
                path: path.clone(),
                text,
            },
            analysis,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn package(&self) -> &str {
        &self.package.name
    }

    pub fn version(&self) -> &str {
        &self.package.version
    }

    pub fn law_roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

fn require_owned_regular_file(path: &Path) -> Result<(), String> {
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .is_file()
        || path.canonicalize().map_err(|error| error.to_string())? != path
    {
        return Err(format!(
            "standalone logic owner path '{}' is not an owned regular file",
            path.display()
        ));
    }
    Ok(())
}
