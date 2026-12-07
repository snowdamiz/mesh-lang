//! Complete, same-host frozen package values. Transport and computation policy
//! belong to callers; neither conversion discovers or reads project files.

use super::*;
use crate::manifest::{DirectPathEdge, SourceDependencyDiscovery, SourcePackageIdentity};
use serde::{Deserialize, Serialize};

/// Index into the bundle's canonical-path-ordered source table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenBundleSourceId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenBundleSource {
    pub canonical_path: PathBuf,
    pub text: String,
    pub open: bool,
}

/// Complete computation inputs, not just publication provenance. Paths are
/// lossless UTF-8 paths on the capturing host. Package ownership is derived
/// from membership, not supplied independently by a source record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenBundle {
    root: PathBuf,
    packages: Vec<BundlePackage>,
    sources: Vec<FrozenBundleSource>,
    // Absolute logical lookup paths are independent of canonical identity.
    // Includes saved manifests and the optional saved root lock by presence.
    membership: Vec<(PathBuf, FrozenBundleSourceId)>,
    direct_edges: Vec<(PathBuf, Vec<Option<DirectPathEdge>>)>,
    law_roots: Vec<PathBuf>,
    law_paths: Vec<PathBuf>,
    virtual_laws: Vec<PathBuf>,
    entry: Option<PathBuf>,
    pending: Vec<PathBuf>,
    test: Option<BundleTest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BundlePackage {
    root: PathBuf,
    identity: SourcePackageIdentity,
    modules: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BundleTest {
    path: PathBuf,
    modules: Vec<PathBuf>,
    has_support_fragments: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrozenBundleError {
    Stopped(WorkStopped),
    NonUtf8Path,
    Deferred(&'static str),
    Inconsistent(&'static str),
    ConflictingInput(PathBuf),
    Manifest(String),
}

impl From<WorkStopped> for FrozenBundleError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

impl From<CaptureError> for FrozenBundleError {
    fn from(error: CaptureError) -> Self {
        match error {
            CaptureError::Stopped(reason) => Self::Stopped(reason),
            CaptureError::Deferred(reason) => Self::Deferred(reason),
            CaptureError::Unavailable(message) => Self::Manifest(message),
            CaptureError::Changed => Self::Inconsistent("saved manifest changed"),
        }
    }
}

type BundleResult<T> = Result<T, FrozenBundleError>;

impl FrozenBundle {
    pub fn sources(&self) -> &[FrozenBundleSource] {
        &self.sources
    }

    pub fn membership(&self) -> &[(PathBuf, FrozenBundleSourceId)] {
        &self.membership
    }
}

impl FrozenProject {
    /// Project every captured input and membership using the existing read-set
    /// identity rule. The caller retains the original for currency checks.
    pub fn to_bundle(&self, work: &WorkControl<'_>) -> Result<FrozenBundle, FrozenBundleError> {
        work.checkpoint()?;
        let root = copy_path(&self.root, work)?;
        let mut packages = Vec::new();
        for (package, manifest) in &self.manifests {
            work.charge(1)?;
            work.charge(
                manifest
                    .package
                    .name
                    .len()
                    .saturating_add(manifest.package.version.len()),
            )?;
            let identity = SourcePackageIdentity::from(manifest.as_ref());
            if package != &self.root && self.dependencies.packages.get(package) != Some(&identity) {
                return Err(FrozenBundleError::Inconsistent(
                    "dependency package identity",
                ));
            }
            packages.push(BundlePackage {
                root: copy_path(package, work)?,
                identity,
                modules: copy_paths(
                    self.modules
                        .get(package)
                        .ok_or(FrozenBundleError::Inconsistent("package modules"))?,
                    work,
                )?,
            });
        }
        if self.dependencies.packages.len().checked_add(1) != Some(packages.len())
            || self.dependencies.packages.contains_key(&self.root)
            || self.modules.len() != packages.len()
        {
            return Err(FrozenBundleError::Inconsistent("package roots"));
        }

        let (logical, canonical) = collect_membership(self, work)?;
        let mut ids = BTreeMap::new();
        let mut sources = Vec::new();
        for (path, input) in canonical {
            work.charge(input.text().len().saturating_add(1))?;
            let id = u32::try_from(sources.len())
                .map_err(|_| FrozenBundleError::Deferred("canonical source count"))?;
            ids.insert(copy_path(&path, work)?, FrozenBundleSourceId(id));
            sources.push(FrozenBundleSource {
                canonical_path: path,
                open: input.is_overlay(),
                text: input.text().to_owned(),
            });
        }
        let mut membership = Vec::new();
        for (path, canonical) in logical {
            work.charge(1)?;
            membership.push((path, ids[&canonical]));
        }
        let mut direct_edges = Vec::new();
        for (package, edges) in &self.dependencies.direct_edges {
            let package = copy_path(package, work)?;
            let mut copied = Vec::new();
            for edge in edges {
                charge_edge(edge.as_ref(), work)?;
                copied.push(edge.clone());
            }
            direct_edges.push((package, copied));
        }
        let test = self
            .test
            .as_ref()
            .map(|test| {
                work.charge(1)?;
                Ok::<_, FrozenBundleError>(BundleTest {
                    path: copy_path(&test.path, work)?,
                    modules: copy_paths(&test.modules, work)?,
                    has_support_fragments: test.has_support_fragments,
                })
            })
            .transpose()?;
        let bundle = FrozenBundle {
            root,
            packages,
            sources,
            membership,
            direct_edges,
            law_roots: copy_paths(&self.laws.roots, work)?,
            law_paths: copy_paths(&self.laws.paths, work)?,
            virtual_laws: copy_paths(&self.laws.virtual_paths, work)?,
            entry: self
                .entry
                .as_ref()
                .map(|entry| copy_path(entry, work))
                .transpose()?,
            pending: self
                .pending
                .iter()
                .map(|path| copy_path(path, work))
                .collect::<BundleResult<_>>()?,
            test,
        };
        work.checkpoint()?;
        Ok(bundle)
    }

    /// Reconstruct from the recorded graph and exact saved manifest text.
    /// In particular, no dependency resolution, entry resolution or walk.
    pub fn from_bundle(
        bundle: FrozenBundle,
        work: &WorkControl<'_>,
    ) -> Result<Self, FrozenBundleError> {
        work.checkpoint()?;
        let FrozenBundle {
            root,
            packages,
            sources,
            membership,
            direct_edges,
            law_roots,
            law_paths,
            virtual_laws,
            entry,
            pending,
            test,
        } = bundle;
        absolute(&root, work)?;
        let mut canonical: Vec<FrozenSource> = Vec::new();
        for source in sources {
            absolute(&source.canonical_path, work)?;
            work.charge(source.text.len().saturating_add(1))?;
            if canonical
                .last()
                .is_some_and(|last| last.canonical_path >= source.canonical_path)
            {
                return Err(FrozenBundleError::Inconsistent("canonical source order"));
            }
            canonical.push(FrozenSource {
                canonical_path: source.canonical_path,
                text: source.text.into(),
                open: source.open,
            });
        }
        let mut inputs = BTreeMap::new();
        for (path, id) in membership {
            absolute(&path, work)?;
            if inputs
                .last_key_value()
                .is_some_and(|(last, _)| last >= &path)
            {
                return Err(FrozenBundleError::Inconsistent("logical membership order"));
            }
            let source = usize::try_from(id.0)
                .ok()
                .and_then(|index| canonical.get(index))
                .ok_or(FrozenBundleError::Inconsistent("logical source identity"))?;
            charge_path(&source.canonical_path, work)?;
            inputs.insert(path, source.clone());
        }

        let mut manifests = BTreeMap::new();
        let mut modules = BTreeMap::new();
        let mut dependencies = SourceDependencyDiscovery::default();
        for package in packages {
            absolute(&package.root, work)?;
            if manifests
                .last_key_value()
                .is_some_and(|(last, _)| last >= &package.root)
            {
                return Err(FrozenBundleError::Inconsistent("package order"));
            }
            let path = package.root.join("mesh.toml");
            let source = inputs
                .get(&path)
                .filter(|source| !source.open)
                .ok_or(FrozenBundleError::Inconsistent("saved package manifest"))?;
            work.charge(source.text().len().saturating_add(1))?;
            let manifest = parse_saved_manifest(&path, source.text(), work)?;
            charge_identity(&package.identity, work)?;
            if manifest.package.name != package.identity.name
                || manifest.package.version != package.identity.version
            {
                return Err(FrozenBundleError::Inconsistent("package identity"));
            }
            relative_paths(&package.modules, work)?;
            if package.root != root {
                if package
                    .modules
                    .binary_search(&PathBuf::from(DEFAULT_ENTRYPOINT))
                    .is_ok()
                {
                    return Err(FrozenBundleError::Inconsistent(
                        "dependency entry membership",
                    ));
                }
                dependencies
                    .packages
                    .insert(copy_path(&package.root, work)?, package.identity);
            }
            manifests.insert(copy_path(&package.root, work)?, manifest);
            modules.insert(package.root, package.modules);
        }
        let root_manifest = manifests
            .get(&root)
            .ok_or(FrozenBundleError::Inconsistent("root manifest membership"))?;
        if inputs
            .get(&root.join("mesh.lock"))
            .is_some_and(|source| source.open)
        {
            return Err(FrozenBundleError::Inconsistent("saved root lock"));
        }

        for (package, edges) in direct_edges {
            absolute(&package, work)?;
            if !dependencies.packages.contains_key(&package)
                || dependencies
                    .direct_edges
                    .last_key_value()
                    .is_some_and(|(last, _)| last >= &package)
                || edges.is_empty()
            {
                return Err(FrozenBundleError::Inconsistent(
                    "direct dependency membership",
                ));
            }
            for edge in &edges {
                charge_edge(edge.as_ref(), work)?;
            }
            dependencies.direct_edges.insert(package, edges);
        }
        check_direct_edges(root_manifest, &dependencies, work)?;

        if let Some(path) = &entry {
            relative(path, work)?;
            if modules[&root].binary_search(path).is_err()
                || path
                    != root_manifest
                        .package
                        .entrypoint
                        .as_deref()
                        .unwrap_or(Path::new(DEFAULT_ENTRYPOINT))
            {
                return Err(FrozenBundleError::Inconsistent("original entry membership"));
            }
        } else if root_manifest.package.entrypoint.is_some()
            || modules[&root]
                .binary_search(&PathBuf::from(DEFAULT_ENTRYPOINT))
                .is_ok()
        {
            return Err(FrozenBundleError::Inconsistent("original entry membership"));
        }
        let test = test
            .map(|test| {
                work.charge(1)?;
                relative(&test.path, work)?;
                relative_paths(&test.modules, work)?;
                if !test
                    .path
                    .to_str()
                    .is_some_and(|path| path.ends_with(".test.mpl"))
                {
                    return Err(FrozenBundleError::Inconsistent(
                        "selected TestFile membership",
                    ));
                }
                for path in &modules[&root] {
                    work.charge(1)?;
                    if test.modules.binary_search(path).is_err() {
                        return Err(FrozenBundleError::Inconsistent(
                            "selected original module membership",
                        ));
                    }
                }
                Ok(FrozenTest {
                    path: test.path,
                    modules: test.modules,
                    has_support_fragments: test.has_support_fragments,
                })
            })
            .transpose()?;

        relative_paths(&law_roots, work)?;
        relative_paths(&law_paths, work)?;
        relative_paths(&virtual_laws, work)?;
        if law_roots.is_empty() {
            return Err(FrozenBundleError::Inconsistent("effective law roots"));
        }
        for path in &virtual_laws {
            work.charge(1)?;
            if law_paths.binary_search(path).is_err()
                || !inputs
                    .get(&root.join(path))
                    .is_some_and(|source| source.open)
            {
                return Err(FrozenBundleError::Inconsistent("virtual law membership"));
            }
        }
        let mut pending_paths = BTreeSet::new();
        work.charge(canonical.len())?;
        let open: BTreeSet<_> = canonical
            .iter()
            .filter(|source| source.open)
            .map(|source| source.canonical_path())
            .collect();
        for path in pending {
            absolute(&path, work)?;
            if pending_paths.last().is_some_and(|last| last >= &path)
                || open.contains(path.as_path())
            {
                return Err(FrozenBundleError::Inconsistent("pending membership"));
            }
            let mut owned = false;
            for ancestor in path.ancestors() {
                work.charge(1)?;
                if manifests.contains_key(ancestor) {
                    owned = true;
                    break;
                }
            }
            if !owned {
                return Err(FrozenBundleError::Inconsistent(
                    "pending package membership",
                ));
            }
            pending_paths.insert(path);
        }

        let frozen = Self {
            root,
            manifests,
            inputs,
            modules,
            laws: laws::LawFiles {
                roots: law_roots,
                paths: law_paths,
                virtual_paths: virtual_laws,
            },
            entry,
            pending: pending_paths,
            dependencies,
            test,
        };
        let (_, referenced) = collect_membership(&frozen, work)?;
        if referenced.len() != canonical.len() {
            return Err(FrozenBundleError::Inconsistent(
                "unreferenced canonical source",
            ));
        }
        work.checkpoint()?;
        Ok(frozen)
    }
}

// The read-set visitor is the sole definition of package/source ownership.
// Store all logical keys; only the canonical table may collapse equal inputs.
type LogicalPaths = BTreeMap<PathBuf, PathBuf>;
type CanonicalInputs = BTreeMap<PathBuf, FrozenInput>;

fn collect_membership(
    project: &FrozenProject,
    work: &WorkControl<'_>,
) -> BundleResult<(LogicalPaths, CanonicalInputs)> {
    let mut logical = BTreeMap::new();
    let mut canonical = CanonicalInputs::new();
    project.visit_membership(|path, package| {
        absolute(path, work)?;
        let source = project
            .inputs
            .get(path)
            .ok_or(FrozenBundleError::Inconsistent("missing captured input"))?;
        absolute(source.canonical_path(), work)?;
        let input = FrozenInput {
            canonical_path: source.canonical_path.clone(),
            package,
            open: source.open,
            text: source.shared_text(),
        };
        match canonical.entry(source.canonical_path.clone()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(input);
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                // Equal same-owner aliases are legitimate. Charge comparisons
                // of distinct text handles before using the read-set equality.
                if !Arc::ptr_eq(&entry.get().text, &input.text) {
                    work.charge(input.text.len().saturating_add(1))?;
                }
                if entry.get() != &input {
                    return Err(FrozenBundleError::ConflictingInput(entry.key().clone()));
                }
            }
        }
        logical.insert(path.to_path_buf(), source.canonical_path.clone());
        Ok::<_, FrozenBundleError>(())
    })?;
    if logical.len() != project.inputs.len() {
        return Err(FrozenBundleError::Inconsistent(
            "unreferenced logical input",
        ));
    }
    Ok((logical, canonical))
}

// Validate only the recorded alternatives, not their resolution. Absolute
// direct paths have a None slot; preserve those slots and repeated roots.
fn check_direct_edges(
    root: &Manifest,
    dependencies: &SourceDependencyDiscovery,
    work: &WorkControl<'_>,
) -> BundleResult<()> {
    let mut expected = BTreeMap::new();
    let mut absolute_count = 0usize;
    for (key, dependency) in &root.dependencies {
        work.charge(1)?;
        if let Dependency::Path { path } = dependency {
            work.charge(key.len().saturating_add(path.len()))?;
        }
        work.charge(
            root.package
                .name
                .len()
                .saturating_add(root.package.version.len()),
        )?;
        if let Some(edge) = DirectPathEdge::from_dependency(root, key, dependency) {
            expected.insert(key.as_str(), edge);
        } else {
            absolute_count += 1;
        }
    }
    for edges in dependencies.direct_edges.values() {
        let mut last = None;
        for edge in edges {
            work.charge(1)?;
            match edge {
                Some(edge) => {
                    if last.is_some_and(|key: &str| key >= edge.key.as_str())
                        || expected.remove(edge.key.as_str()).as_ref() != Some(edge)
                    {
                        return Err(FrozenBundleError::Inconsistent("direct dependency edge"));
                    }
                    last = Some(edge.key.as_str());
                }
                None => {
                    absolute_count = absolute_count
                        .checked_sub(1)
                        .ok_or(FrozenBundleError::Inconsistent("absolute dependency edge"))?;
                }
            }
        }
    }
    if !expected.is_empty() || absolute_count != 0 {
        return Err(FrozenBundleError::Inconsistent(
            "direct dependency alternatives",
        ));
    }
    Ok(())
}

fn charge_identity(identity: &SourcePackageIdentity, work: &WorkControl<'_>) -> BundleResult<()> {
    work.charge(
        identity
            .name
            .len()
            .saturating_add(identity.version.len())
            .saturating_add(1),
    )?;
    Ok(())
}

fn charge_edge(edge: Option<&DirectPathEdge>, work: &WorkControl<'_>) -> BundleResult<()> {
    work.charge(1)?;
    if let Some(edge) = edge {
        work.charge(edge.key.len().saturating_add(edge.path.len()))?;
        charge_identity(&edge.parent, work)?;
    }
    Ok(())
}

fn charge_path(path: &Path, work: &WorkControl<'_>) -> BundleResult<()> {
    work.charge(path.as_os_str().len().saturating_add(1))?;
    if path.to_str().is_none() {
        return Err(FrozenBundleError::NonUtf8Path);
    }
    Ok(())
}

fn copy_path(path: &Path, work: &WorkControl<'_>) -> BundleResult<PathBuf> {
    charge_path(path, work)?;
    Ok(path.to_path_buf())
}

fn copy_paths(paths: &[PathBuf], work: &WorkControl<'_>) -> BundleResult<Vec<PathBuf>> {
    paths.iter().map(|path| copy_path(path, work)).collect()
}

fn absolute(path: &Path, work: &WorkControl<'_>) -> BundleResult<()> {
    charge_path(path, work)?;
    if !path.is_absolute() {
        return Err(FrozenBundleError::Inconsistent("absolute capture path"));
    }
    Ok(())
}

fn relative(path: &Path, work: &WorkControl<'_>) -> BundleResult<()> {
    charge_path(path, work)?;
    if path.as_os_str().is_empty() || !path.is_relative() {
        return Err(FrozenBundleError::Inconsistent(
            "package-relative membership",
        ));
    }
    Ok(())
}

fn relative_paths(paths: &[PathBuf], work: &WorkControl<'_>) -> BundleResult<()> {
    let mut previous = None;
    for path in paths {
        relative(path, work)?;
        if previous.is_some_and(|last: &PathBuf| last >= path) {
            return Err(FrozenBundleError::Inconsistent(
                "ordered relative membership",
            ));
        }
        previous = Some(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
