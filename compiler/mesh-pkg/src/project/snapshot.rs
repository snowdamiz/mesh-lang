//! Immutable ordinary source/law inputs. Capture and revalidation use the
//! package owner's discovery rules; consumers of a snapshot need no disk read.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{Code, Diagnostic, SourceFile};

use crate::manifest::{self, Dependency, Manifest, DEFAULT_ENTRYPOINT};

use super::{laws, DiscoveryError};

mod bundle;
pub use bundle::{FrozenBundle, FrozenBundleError, FrozenBundleSource, FrozenBundleSourceId};

/// Cancellation/limits are not source errors. Unsupported input modes must
/// not be treated as a successfully frozen project.
#[derive(Debug)]
pub enum CaptureError {
    Stopped(WorkStopped),
    Unavailable(String),
    Changed,
    Deferred(&'static str),
}

impl From<WorkStopped> for CaptureError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

impl From<Diagnostic> for CaptureError {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Unavailable(diagnostic.message().to_string())
    }
}

impl From<DiscoveryError<Diagnostic>> for CaptureError {
    fn from(error: DiscoveryError<Diagnostic>) -> Self {
        match error {
            DiscoveryError::Rule(diagnostic) => diagnostic.into(),
            DiscoveryError::Stopped(reason) => reason.into(),
        }
    }
}

impl From<DiscoveryError<String>> for CaptureError {
    fn from(error: DiscoveryError<String>) -> Self {
        match error {
            DiscoveryError::Rule(message) => Self::Unavailable(message),
            DiscoveryError::Stopped(reason) => reason.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenSource {
    canonical_path: PathBuf,
    text: Arc<str>,
    open: bool,
}

impl FrozenSource {
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Zero-copy shared handle to the captured text.
    pub fn shared_text(&self) -> Arc<str> {
        Arc::clone(&self.text)
    }

    pub fn is_overlay(&self) -> bool {
        self.open
    }

    pub fn source_file(&self) -> SourceFile {
        SourceFile::new(&self.canonical_path, self.text.clone())
    }
}

/// Package ownership of one captured input inside `FrozenProject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrozenPackage {
    Root,
    PathDependency { package_root: PathBuf },
}

/// One captured source file with exact package ownership and shared text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenInput {
    canonical_path: PathBuf,
    package: FrozenPackage,
    open: bool,
    text: Arc<str>,
}

impl FrozenInput {
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }
    pub fn package(&self) -> &FrozenPackage {
        &self.package
    }
    pub fn is_overlay(&self) -> bool {
        self.open
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn shared_text(&self) -> Arc<str> {
        Arc::clone(&self.text)
    }
}

/// Immutable captured inputs, sorted and deduplicated by canonical path,
/// with the saved root manifest anchor. No disk reads or text copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenReadSet {
    root: PathBuf,
    manifest_path: PathBuf,
    manifest_text: Arc<str>,
    inputs: Vec<FrozenInput>,
}

impl FrozenReadSet {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn manifest_path(&self) -> &Path {
        &self.manifest_path
    }
    pub fn manifest_text(&self) -> &str {
        &self.manifest_text
    }
    pub fn shared_manifest_text(&self) -> Arc<str> {
        Arc::clone(&self.manifest_text)
    }
    pub fn inputs(&self) -> &[FrozenInput] {
        &self.inputs
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrozenReadSetError {
    Stopped(WorkStopped),
    ConflictingInput(PathBuf),
}

impl From<WorkStopped> for FrozenReadSetError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

/// Provenance of a captured standalone `.law` source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrozenLawOrigin {
    SavedDisk,
    OpenOverlay,
    VirtualOverlay,
}

/// Source identity and shared captured text of one standalone law.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenLawFile {
    relative_path: PathBuf,
    portable_path: String,
    canonical_path: PathBuf,
    text: Arc<str>,
    origin: FrozenLawOrigin,
}

impl FrozenLawFile {
    pub fn relative_path(&self) -> &Path {
        &self.relative_path
    }
    pub fn portable_path(&self) -> &str {
        &self.portable_path
    }
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn origin(&self) -> FrozenLawOrigin {
        self.origin
    }
    pub fn is_overlay(&self) -> bool {
        self.origin != FrozenLawOrigin::SavedDisk
    }
    pub fn is_virtual(&self) -> bool {
        self.origin == FrozenLawOrigin::VirtualOverlay
    }
    pub fn source_file(&self) -> SourceFile {
        SourceFile::new(&self.canonical_path, Arc::clone(&self.text))
    }
}

/// Standalone law inventory and saved package names from a frozen project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenLawInputs {
    project_root: PathBuf,
    root_package_name: String,
    dependency_package_names: BTreeMap<PathBuf, String>,
    law_roots: Vec<PathBuf>,
    portable_law_roots: Vec<String>,
    files: Vec<FrozenLawFile>,
}

impl FrozenLawInputs {
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }
    pub fn root_package_name(&self) -> &str {
        &self.root_package_name
    }
    pub fn dependency_package_names(&self) -> &BTreeMap<PathBuf, String> {
        &self.dependency_package_names
    }
    pub fn dependency_package_name(&self, dependency_root: &Path) -> Option<&str> {
        self.dependency_package_names
            .get(dependency_root)
            .map(String::as_str)
    }
    pub fn law_roots(&self) -> &[PathBuf] {
        &self.law_roots
    }
    pub fn portable_law_roots(&self) -> &[String] {
        &self.portable_law_roots
    }
    pub fn files(&self) -> &[FrozenLawFile] {
        &self.files
    }
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
    pub fn has_virtual_laws(&self) -> bool {
        self.files.iter().any(FrozenLawFile::is_virtual)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrozenLawInputError {
    Stopped(WorkStopped),
    InvalidPath(String),
}

impl From<WorkStopped> for FrozenLawInputError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

/// Root plus ordinary declared path dependencies, with saved manifests.
/// Module membership is package-relative; the text table is absolute.
pub struct FrozenProject {
    root: PathBuf,
    manifests: BTreeMap<PathBuf, Arc<Manifest>>,
    inputs: BTreeMap<PathBuf, FrozenSource>,
    modules: BTreeMap<PathBuf, Vec<PathBuf>>,
    laws: laws::LawFiles,
    entry: Option<PathBuf>,
    pending: BTreeSet<PathBuf>,
    dependencies: manifest::SourceDependencyDiscovery,
    test: Option<FrozenTest>,
}

/// The selected saved test and the root's test-helper module membership.
/// Original-entry membership remains independent in `FrozenProject`.
#[derive(Debug, PartialEq, Eq)]
pub struct FrozenTest {
    path: PathBuf,
    modules: Vec<PathBuf>,
    has_support_fragments: bool,
}

impl FrozenTest {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn modules(&self) -> &[PathBuf] {
        &self.modules
    }
    /// The same selected discovery walk encountered support fragments, which
    /// the TestFile frontend does not merge. Revalidation compares this flag.
    pub fn has_support_fragments(&self) -> bool {
        self.has_support_fragments
    }
}

impl FrozenProject {
    /// Capture only ordinary original-entry inputs. Installed/native binding
    /// resolution and test-entry generation need their own controlled seams;
    /// do not infer their absence or use this as an analyzed project.
    pub fn capture(
        root: &Path,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
    ) -> Result<Self, CaptureError> {
        Self::capture_inner(root, None, overlays, work)
    }

    /// Capture a saved, selected TestFile as well as the independent original
    /// project. `test` is relative to the package root; the shared discovery
    /// walk must actually encounter it. This is the in-memory TestFile
    /// frontend view, not CLI test staging or test-support fragment merging.
    pub fn capture_test(
        root: &Path,
        test: &Path,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
    ) -> Result<Self, CaptureError> {
        Self::capture_inner(root, Some(test), overlays, work)
    }

    fn capture_inner(
        root: &Path,
        selected_test: Option<&Path>,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
    ) -> Result<Self, CaptureError> {
        let root = canonical_project_root(root, work)?;
        let ManifestGraph {
            manifest,
            manifests,
            mut inputs,
            dependencies,
        } = capture_manifest_graph(&root, work, &mut BTreeSet::new())?;
        let lock = root.join("mesh.lock");
        work.charge(1)?;
        if lock
            .try_exists()
            .map_err(|error| unavailable(&lock, error))?
        {
            inputs.insert(lock.clone(), read_disk(&lock, work)?);
        }

        work.charge(1)?;
        let entry = if manifest.package.entrypoint.is_some()
            || root
                .join(DEFAULT_ENTRYPOINT)
                .try_exists()
                .map_err(|error| unavailable(&root, error))?
        {
            Some(manifest::resolve_entrypoint(&root, Some(&manifest))?)
        } else {
            None
        };

        let mut modules = BTreeMap::new();
        for package in manifests.keys() {
            work.charge(1)?;
            let mut paths = super::discover_mesh_files_with_work(package, false, work)?;
            if package != &root {
                paths.retain(|path| path != Path::new(DEFAULT_ENTRYPOINT));
            }
            for path in &paths {
                let absolute = package.join(path);
                inputs.insert(absolute.clone(), read_source(&absolute, overlays, work)?);
            }
            modules.insert(package.clone(), paths);
        }
        if let Some(entry) = &entry {
            if !modules[&root].contains(entry) {
                return Err(CaptureError::Unavailable(format!(
                    "Resolved entrypoint '{}' was not discovered",
                    entry.display()
                )));
            }
        }

        let test = if let Some(selected) = selected_test {
            let Some((test_modules, has_support_fragments)) =
                super::discover_test_view_with_work(&root, selected, work)?
            else {
                return Err(CaptureError::Deferred("selected saved TestFile membership"));
            };
            for path in &test_modules {
                work.charge(1)?;
                let absolute = root.join(path);
                if !inputs.contains_key(&absolute) {
                    inputs.insert(absolute.clone(), read_source(&absolute, overlays, work)?);
                }
            }
            let absolute = root.join(selected);
            inputs.insert(absolute.clone(), read_source(&absolute, overlays, work)?);
            Some(FrozenTest {
                path: selected.to_path_buf(),
                modules: test_modules,
                has_support_fragments,
            })
        } else {
            None
        };

        let mut open_laws = Vec::new();
        for path in overlays.keys() {
            work.charge(64)?;
            if let Ok(relative) = path.strip_prefix(&root) {
                if relative.extension().is_some_and(|ext| ext == "law") {
                    open_laws.push(relative.to_path_buf());
                }
            }
        }
        let laws = laws::discover_with_work(&root, Some(&manifest), &open_laws, work)?;
        for path in &laws.paths {
            let absolute = root.join(path);
            let input = if laws.virtual_paths.binary_search(path).is_ok() {
                read_overlay(&absolute, &overlays[&absolute], work)?
            } else {
                read_source(&absolute, overlays, work)?
            };
            inputs.insert(absolute, input);
        }

        let mut pending = BTreeSet::new();
        let captured_overlays: BTreeSet<_> = inputs
            .values()
            .filter(|input| input.open)
            .map(|input| input.canonical_path.as_path())
            .collect();
        for path in overlays.keys() {
            work.charge(64)?;
            if captured_overlays.contains(path.as_path()) {
                continue;
            }
            for ancestor in path.ancestors() {
                work.charge(1)?;
                if manifests.contains_key(ancestor) {
                    pending.insert(path.clone());
                    break;
                }
            }
        }
        work.checkpoint()?;
        Ok(Self {
            root,
            manifests,
            inputs,
            modules,
            laws,
            entry,
            pending,
            dependencies,
            test,
        })
    }

    /// Re-enumerate and compare captured membership, canonical paths and exact
    /// bytes, not timestamps. Use the same job control as capture/computation.
    /// This is an observation of the read set, not a filesystem transaction.
    pub fn revalidate(
        &self,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
    ) -> Result<(), CaptureError> {
        let current = Self::capture_inner(
            &self.root,
            self.test.as_ref().map(FrozenTest::path),
            overlays,
            work,
        )?;
        work.charge(self.inputs.len())?;
        // Bytes are charged by recapture; comparison is over the same bounded
        // input set, and revalidation does not replace the original inputs.
        let same = self.root == current.root
            && self.modules == current.modules
            && self.laws == current.laws
            && self.entry == current.entry
            && self.test == current.test
            && self.pending == current.pending
            && self.dependencies.packages == current.dependencies.packages
            && self.dependencies.direct_edges == current.dependencies.direct_edges
            && self.inputs == current.inputs;
        work.checkpoint()?;
        if same {
            Ok(())
        } else {
            Err(CaptureError::Changed)
        }
    }

    /// Project the already captured law membership, text and package names.
    /// No discovery, filesystem reads or parsing take place here.
    pub fn law_inputs(
        &self,
        work: &WorkControl<'_>,
    ) -> Result<FrozenLawInputs, FrozenLawInputError> {
        work.checkpoint()?;
        let root_package_name = self
            .manifests
            .get(&self.root)
            .expect("captured root manifest")
            .package
            .name
            .clone();
        let mut portable_law_roots = Vec::new();
        for root in &self.laws.roots {
            work.charge(1)?;
            portable_law_roots
                .push(laws::portable_path(root).map_err(FrozenLawInputError::InvalidPath)?);
        }
        let mut dependency_package_names = BTreeMap::new();
        for root in self.dependency_roots() {
            work.charge(1)?;
            let manifest = self
                .manifests
                .get(root)
                .expect("captured dependency manifest");
            dependency_package_names.insert(root.to_path_buf(), manifest.package.name.clone());
        }
        let mut files = Vec::new();
        for relative in &self.laws.paths {
            work.charge(1)?;
            let portable_path =
                laws::portable_path(relative).map_err(FrozenLawInputError::InvalidPath)?;
            let source = self
                .inputs
                .get(&self.root.join(relative))
                .expect("captured law input");
            let origin = if self.laws.virtual_paths.binary_search(relative).is_ok() {
                FrozenLawOrigin::VirtualOverlay
            } else if source.is_overlay() {
                FrozenLawOrigin::OpenOverlay
            } else {
                FrozenLawOrigin::SavedDisk
            };
            files.push(FrozenLawFile {
                relative_path: relative.clone(),
                portable_path,
                canonical_path: source.canonical_path.clone(),
                text: Arc::clone(&source.text),
                origin,
            });
        }
        work.checkpoint()?;
        Ok(FrozenLawInputs {
            project_root: self.root.clone(),
            root_package_name,
            dependency_package_names,
            law_roots: self.laws.roots.clone(),
            portable_law_roots,
            files,
        })
    }

    /// Project already-captured membership, ownership and saved manifest bytes.
    /// No filesystem reads or parsing take place here.
    pub fn read_set(&self, work: &WorkControl<'_>) -> Result<FrozenReadSet, FrozenReadSetError> {
        work.checkpoint()?;
        let manifest_path = self.root.join("mesh.toml");
        let manifest = self
            .inputs
            .get(&manifest_path)
            .expect("captured root manifest");
        let mut by_path = BTreeMap::new();
        let insert = |path: &Path, package: FrozenPackage| -> Result<(), FrozenReadSetError> {
            work.charge(1)?;
            let source = self.inputs.get(path).expect("captured input");
            let input = FrozenInput {
                canonical_path: source.canonical_path.clone(),
                package,
                open: source.is_overlay(),
                text: source.shared_text(),
            };
            match by_path.entry(source.canonical_path.clone()) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(input);
                }
                std::collections::btree_map::Entry::Occupied(entry) => {
                    if entry.get() != &input {
                        return Err(FrozenReadSetError::ConflictingInput(entry.key().clone()));
                    }
                }
            }
            Ok(())
        };
        self.visit_membership(insert)?;
        let inputs = by_path.into_values().collect();
        work.checkpoint()?;
        Ok(FrozenReadSet {
            root: self.root.clone(),
            manifest_path: manifest.canonical_path.clone(),
            manifest_text: manifest.shared_text(),
            inputs,
        })
    }

    fn visit_membership<E>(
        &self,
        mut insert: impl FnMut(&Path, FrozenPackage) -> Result<(), E>,
    ) -> Result<(), E> {
        insert(&self.root.join("mesh.toml"), FrozenPackage::Root)?;
        for dep in self.dependency_roots() {
            insert(
                &dep.join("mesh.toml"),
                FrozenPackage::PathDependency {
                    package_root: dep.to_path_buf(),
                },
            )?;
        }
        let lock = self.root.join("mesh.lock");
        if self.inputs.contains_key(&lock) {
            insert(&lock, FrozenPackage::Root)?;
        }
        for (package, rels) in &self.modules {
            let owner = if package == &self.root {
                FrozenPackage::Root
            } else {
                FrozenPackage::PathDependency {
                    package_root: package.clone(),
                }
            };
            for rel in rels {
                insert(&package.join(rel), owner.clone())?;
            }
        }
        if let Some(test) = &self.test {
            for rel in test.modules() {
                insert(&self.root.join(rel), FrozenPackage::Root)?;
            }
            insert(&self.root.join(test.path()), FrozenPackage::Root)?;
        }
        for rel in &self.laws.paths {
            insert(&self.root.join(rel), FrozenPackage::Root)?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn manifest(&self, package: &Path) -> Option<&Manifest> {
        self.manifests.get(package).map(Arc::as_ref)
    }
    pub fn modules(&self) -> &BTreeMap<PathBuf, Vec<PathBuf>> {
        &self.modules
    }
    pub fn laws(&self) -> &laws::LawFiles {
        &self.laws
    }
    pub fn entry(&self) -> Option<&Path> {
        self.entry.as_deref()
    }
    pub fn input(&self, absolute: &Path) -> Option<&FrozenSource> {
        self.inputs.get(absolute)
    }
    pub fn test(&self) -> Option<&FrozenTest> {
        self.test.as_ref()
    }
    /// Sorted canonical roots of all captured transitive path dependencies.
    /// Never includes the project root.
    pub fn dependency_roots(&self) -> impl Iterator<Item = &Path> {
        self.dependencies.packages.keys().map(PathBuf::as_path)
    }
    pub(crate) fn dependencies(&self) -> &manifest::SourceDependencyDiscovery {
        &self.dependencies
    }
    /// Open inputs not admitted by the selected source/law/test view.
    pub fn pending(&self) -> &BTreeSet<PathBuf> {
        &self.pending
    }
}

/// The saved manifest graph for ordinary path-dependency indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathDependencyScan {
    /// All reached manifests are ordinary path-only, non-native packages;
    /// the root is not its own dependency and has no installed package inputs.
    Complete {
        root: PathBuf,
        dependency_roots: BTreeSet<PathBuf>,
    },
    /// A manifest or dependency was unavailable or a deferred input mode was
    /// encountered. Retain canonical dependency roots reached before stopping,
    /// excluding the project root itself. A deferred root manifest stops
    /// before visiting any dependencies. The root is canonical when resolved;
    /// otherwise it is the requested path.
    Incomplete {
        root: PathBuf,
        reached: BTreeSet<PathBuf>,
    },
}

/// Discover dependencies from saved manifests using the frozen capture's
/// ordinary graph rules and the caller's work control. No overlay, source,
/// law, test, lockfile, native binding or installed package contents are read.
pub fn discover_saved_path_dependencies(
    root: &Path,
    work: &WorkControl<'_>,
) -> Result<PathDependencyScan, WorkStopped> {
    let root = match canonical_project_root(root, work) {
        Ok(root) => root,
        Err(CaptureError::Stopped(reason)) => return Err(reason),
        Err(_) => {
            work.checkpoint()?;
            return Ok(PathDependencyScan::Incomplete {
                root: root.to_path_buf(),
                reached: BTreeSet::new(),
            });
        }
    };
    let mut reached = BTreeSet::new();
    let graph = capture_manifest_graph(&root, work, &mut reached);
    work.checkpoint()?;
    match graph {
        Ok(_) => Ok(PathDependencyScan::Complete {
            root,
            dependency_roots: reached,
        }),
        Err(CaptureError::Stopped(reason)) => Err(reason),
        Err(_) => Ok(PathDependencyScan::Incomplete { root, reached }),
    }
}

fn canonical_project_root(root: &Path, work: &WorkControl<'_>) -> Result<PathBuf, CaptureError> {
    work.charge(1)?;
    root.canonicalize()
        .map_err(|error| unavailable(root, error))
}

struct ManifestGraph {
    manifest: Arc<Manifest>,
    manifests: BTreeMap<PathBuf, Arc<Manifest>>,
    inputs: BTreeMap<PathBuf, FrozenSource>,
    dependencies: manifest::SourceDependencyDiscovery,
}

fn capture_manifest_graph(
    root: &Path,
    work: &WorkControl<'_>,
    reached: &mut BTreeSet<PathBuf>,
) -> Result<ManifestGraph, CaptureError> {
    let mut inputs = BTreeMap::new();
    let mut manifests = BTreeMap::new();

    let mut load_manifest = |path: &Path| -> Result<Arc<Manifest>, CaptureError> {
        work.charge(1)?;
        let package = path.parent().expect("package manifest has a parent");
        if package != root {
            reached.insert(package.to_path_buf());
        }
        if let Some(manifest) = manifests.get(package) {
            return Ok(Arc::clone(manifest));
        }
        let source = read_disk(path, work)?;
        let manifest = parse_saved_manifest(path, source.text(), work)?;
        inputs.insert(path.to_path_buf(), source);
        manifests.insert(package.to_path_buf(), manifest.clone());
        Ok(manifest)
    };

    let manifest = load_manifest(&root.join("mesh.toml"))?;
    let dependencies = manifest::discover_source_dependencies_from_manifest(
        root,
        &manifest,
        work,
        &mut load_manifest,
    )?;

    if dependencies.packages.contains_key(root) {
        return Err(CaptureError::Deferred(
            "project also discovered as its own dependency",
        ));
    }
    work.charge(1)?;
    if root
        .join(".mesh/packages")
        .try_exists()
        .map_err(|error| unavailable(root, error))?
    {
        return Err(CaptureError::Deferred(
            "installed package membership capture",
        ));
    }
    Ok(ManifestGraph {
        manifest,
        manifests,
        inputs,
        dependencies,
    })
}

fn parse_saved_manifest(
    path: &Path,
    text: &str,
    work: &WorkControl<'_>,
) -> Result<Arc<Manifest>, CaptureError> {
    let manifest = Arc::new(Manifest::from_source(path, text, Code::ManifestInvalid)?);
    work.checkpoint()?;
    if manifest.native.is_some() {
        return Err(CaptureError::Deferred("native binding input capture"));
    }
    if manifest
        .dependencies
        .values()
        .any(|dep| !matches!(dep, Dependency::Path { .. }))
    {
        return Err(CaptureError::Deferred("installed dependency input capture"));
    }
    Ok(manifest)
}

fn unavailable(path: &Path, error: impl std::fmt::Display) -> CaptureError {
    CaptureError::Unavailable(format!("Could not capture '{}': {error}", path.display()))
}

fn read_source(
    path: &Path,
    overlays: &BTreeMap<PathBuf, Arc<str>>,
    work: &WorkControl<'_>,
) -> Result<FrozenSource, CaptureError> {
    work.charge(1)?;
    let canonical = path
        .canonicalize()
        .map_err(|error| unavailable(path, error))?;
    if let Some(text) = overlays.get(&canonical) {
        return read_overlay(&canonical, text, work);
    }
    read_disk(path, work)
}

fn read_overlay(
    path: &Path,
    text: &Arc<str>,
    work: &WorkControl<'_>,
) -> Result<FrozenSource, CaptureError> {
    work.charge(text.len().saturating_add(1))?;
    Ok(FrozenSource {
        canonical_path: path.to_path_buf(),
        text: text.clone(),
        open: true,
    })
}

/// Reserve the observed byte count BEFORE allocation/read. A change in
/// length while the file is being read is incomplete, not truncated input.
fn read_disk(path: &Path, work: &WorkControl<'_>) -> Result<FrozenSource, CaptureError> {
    work.charge(1)?;
    let canonical_path = path
        .canonicalize()
        .map_err(|error| unavailable(path, error))?;
    let mut file = File::open(&canonical_path).map_err(|error| unavailable(path, error))?;
    let metadata = file.metadata().map_err(|error| unavailable(path, error))?;
    if !metadata.is_file() {
        return Err(unavailable(path, "expected a regular file"));
    }
    let len =
        usize::try_from(metadata.len()).map_err(|_| CaptureError::Deferred("source length"))?;
    work.charge(len.saturating_add(1))?;
    let mut bytes = vec![0; len];
    for chunk in bytes.chunks_mut(8192) {
        work.checkpoint()?;
        if let Err(error) = file.read_exact(chunk) {
            return Err(if error.kind() == ErrorKind::UnexpectedEof {
                CaptureError::Changed
            } else {
                unavailable(path, error)
            });
        }
    }
    let mut extra = [0];
    if file
        .read(&mut extra)
        .map_err(|error| unavailable(path, error))?
        != 0
    {
        return Err(CaptureError::Changed);
    }
    let text = String::from_utf8(bytes).map_err(|error| unavailable(path, error))?;
    work.checkpoint()?;
    Ok(FrozenSource {
        canonical_path,
        text: text.into(),
        open: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    const LAW: &str = "from Flags import keep\nlaw keep(x :: Bool) -> Bool do x end\n";
    const MODULE: &str = "pub fn keep(x :: Bool) -> Bool do x end\n";

    fn write(root: &Path, path: &str, text: &str) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn editor_work(cancelled: &AtomicBool, allowance: usize) -> WorkControl<'_> {
        WorkControl::editor(
            cancelled,
            Instant::now() + Duration::from_secs(30),
            allowance,
        )
    }

    fn write_package(workspace: &Path, name: &str, dependencies: &str) {
        write(
            &workspace.join(name),
            "mesh.toml",
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{dependencies}"),
        );
    }

    #[test]
    fn discover_saved_path_dependencies_handles_transitive_diamond_and_mutual_cycle() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        write_package(
            &workspace,
            "app",
            "[dependencies]\ndep_a = { path = \"../dep_a\" }\ndep_b = { path = \"../dep_b\" }\n",
        );
        for name in ["dep_a", "dep_b"] {
            write_package(
                &workspace,
                name,
                "[dependencies]\nshared = { path = \"../shared\" }\n",
            );
        }
        write_package(&workspace, "shared", "");
        write_package(
            &workspace,
            "app2",
            "[dependencies]\ncycle_a = { path = \"../cycle_a\" }\n",
        );
        write_package(
            &workspace,
            "cycle_a",
            "[dependencies]\ncycle_b = { path = \"../cycle_b\" }\n",
        );
        write_package(
            &workspace,
            "cycle_b",
            "[dependencies]\ncycle_a = { path = \"../cycle_a\" }\n",
        );

        for (name, expected) in [
            ("app", &["dep_a", "dep_b", "shared"][..]),
            ("app2", &["cycle_a", "cycle_b"][..]),
        ] {
            // Use the ordinary input path and independently assert canonical
            // identities in both public views, even for module-less packages.
            let requested = temp.path().join(name);
            let root = workspace.join(name);
            let test = Path::new("tests/one.test.mpl");
            write(&root, "flags.mpl", MODULE);
            write(&root, "keep.law", LAW);
            write(
                &root,
                test.to_str().unwrap(),
                "test(\"one\") do\n  assert(true)\nend\n",
            );
            let expected: BTreeSet<_> = expected.iter().map(|name| workspace.join(name)).collect();
            let cancelled = AtomicBool::new(false);
            let work = editor_work(&cancelled, 512 * 1024);
            assert_eq!(
                discover_saved_path_dependencies(&requested, &work),
                Ok(PathDependencyScan::Complete {
                    root: root.clone(),
                    dependency_roots: expected.clone(),
                })
            );

            let overlays = BTreeMap::new();
            for frozen in [
                FrozenProject::capture(&requested, &overlays, &work).unwrap(),
                FrozenProject::capture_test(&requested, test, &overlays, &work).unwrap(),
            ] {
                assert_eq!(frozen.root(), root);
                assert_eq!(
                    frozen.dependency_roots().collect::<Vec<_>>(),
                    expected.iter().map(PathBuf::as_path).collect::<Vec<_>>()
                );
                frozen.revalidate(&overlays, &work).unwrap();
            }
        }
    }

    #[test]
    fn discover_saved_path_dependencies_reports_incomplete_reached_and_stops_on_work_control() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dependencies =
            "[dependencies]\ndep_a = { path = \"../dep_a\" }\ndep_b = { path = \"../dep_b\" }\ndep_c = { path = \"../dep_c\" }\n";
        write_package(&workspace, "app", dependencies);
        write_package(
            &workspace,
            "dep_a",
            "[dependencies]\nshared = { path = \"../shared\" }\n",
        );
        write_package(&workspace, "shared", "");
        write_package(
            &workspace,
            "dep_b",
            "[dependencies]\ntransitive = { path = \"../transitive\" }\n",
        );
        write_package(&workspace, "dep_c", "");
        let git = "remote = { git = \"https://example.com/ordinary.git\", tag = \"v1.0.0\" }\n";
        write_package(&workspace, "transitive", &format!("[dependencies]\n{git}"));
        let cancelled = AtomicBool::new(false);
        let work = editor_work(&cancelled, 512 * 1024);
        assert_eq!(
            discover_saved_path_dependencies(&root, &work),
            Ok(PathDependencyScan::Incomplete {
                root: root.clone(),
                reached: BTreeSet::from([
                    workspace.join("dep_a"),
                    workspace.join("dep_b"),
                    workspace.join("shared"),
                    workspace.join("transitive"),
                ]),
            })
        );
        let overlays = BTreeMap::new();
        assert!(matches!(
            FrozenProject::capture(&root, &overlays, &work),
            Err(CaptureError::Deferred("installed dependency input capture"))
        ));

        // A mixed root manifest still defers before traversing even its valid
        // path dependencies, matching frozen capture's original ordering.
        write_package(&workspace, "app", &format!("{dependencies}{git}"));
        assert_eq!(
            discover_saved_path_dependencies(&root, &work),
            Ok(PathDependencyScan::Incomplete {
                root: root.clone(),
                reached: BTreeSet::new(),
            })
        );
        assert!(matches!(
            FrozenProject::capture(&root, &overlays, &work),
            Err(CaptureError::Deferred("installed dependency input capture"))
        ));

        write_package(&workspace, "app", dependencies);
        write_package(&workspace, "transitive", "");
        let measured = editor_work(&cancelled, 512 * 1024);
        let complete = discover_saved_path_dependencies(&root, &measured).unwrap();
        assert_eq!(
            complete,
            PathDependencyScan::Complete {
                root: root.clone(),
                dependency_roots: ["dep_a", "dep_b", "dep_c", "shared", "transitive"]
                    .into_iter()
                    .map(|name| workspace.join(name))
                    .collect(),
            }
        );
        let units = 512 * 1024 - measured.remaining_allowance().unwrap();

        // Saved non-manifest inputs do not spend any scan allowance or change
        // its result (full frozen capture needs additional work).
        write(&root, "mesh.lock", "version = 1\npackages = []\n");
        write(&root, "flags.mpl", MODULE);
        write(&root, "keep.law", LAW);
        write(
            &root,
            "one.test.mpl",
            "test(\"one\") do\n  assert(true)\nend\n",
        );
        write(&workspace.join("shared"), "support.mpl", MODULE);
        let work = editor_work(&cancelled, units);
        assert_eq!(discover_saved_path_dependencies(&root, &work), Ok(complete));
        assert_eq!(work.remaining_allowance(), Some(0));
        assert!(matches!(
            FrozenProject::capture(&root, &overlays, &work),
            Err(CaptureError::Stopped(WorkStopped::Allowance))
        ));
        let work = editor_work(&cancelled, units - 1);
        assert_eq!(
            discover_saved_path_dependencies(&root, &work),
            Err(WorkStopped::Allowance)
        );
        assert_eq!(work.checkpoint(), Err(WorkStopped::Allowance));

        let expired = WorkControl::editor(&cancelled, Instant::now(), units);
        assert_eq!(
            discover_saved_path_dependencies(&root, &expired),
            Err(WorkStopped::Deadline)
        );
        cancelled.store(true, Ordering::Release);
        let work = editor_work(&cancelled, units);
        assert_eq!(
            discover_saved_path_dependencies(&root, &work),
            Err(WorkStopped::Cancelled)
        );
    }

    #[test]
    fn frozen_law_inputs_match_cli_membership_origins_and_captured_package_names() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        let manifest = "[package]\nname = \"app_pkg\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n[verify]\nlaw_roots = [\"laws\", \"laws/nested\"]\n";
        write(&root, "mesh.toml", manifest);
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep_pkg\"\nversion = \"0.1.0\"\n",
        );
        write(&dep, "helper.mpl", MODULE);
        write(&root, "flags.mpl", MODULE);
        for path in [
            "laws/keep.law",
            "laws/a/same.law",
            "laws/b/same.law",
            "other/ignored.law",
            "laws/subpkg/child.law",
        ] {
            write(&root, path, LAW);
        }
        write(&root, "laws/subpkg/mesh.toml", MANIFEST);
        let props = "logic\n# note 😃\ntheorem identity(n :: Nat) do n == n end\nproof identity do refl end\n";
        write(&root, "laws/nested/props.law", props);
        let edited = format!("# edited\n{LAW}");
        let overlays = BTreeMap::from([
            (root.join("laws/keep.law"), Arc::from(edited.as_str())),
            (root.join("laws/nested/virtual.law"), Arc::from(LAW)),
        ]);
        let cli = WorkControl::cli();
        let frozen = FrozenProject::capture(&root, &overlays, &cli).unwrap();
        let disk = laws::discover(&root, frozen.manifest(&root)).unwrap();
        let inputs = frozen.law_inputs(&cli).unwrap();
        assert_eq!(inputs.project_root(), frozen.root());
        assert_eq!(inputs.root_package_name(), "app_pkg");
        assert_eq!(
            inputs.dependency_package_names(),
            &BTreeMap::from([(dep.clone(), "dep_pkg".into())])
        );
        assert_eq!(inputs.dependency_package_name(&dep), Some("dep_pkg"));
        assert_eq!(inputs.law_roots(), disk.roots);
        assert_eq!(inputs.portable_law_roots(), ["laws", "laws/nested"]);
        assert!(!inputs.is_empty());
        assert!(inputs.has_virtual_laws());
        let mut paths = disk.paths;
        paths.push("laws/nested/virtual.law".into());
        paths.sort();
        assert_eq!(
            paths,
            [
                "laws/a/same.law",
                "laws/b/same.law",
                "laws/keep.law",
                "laws/nested/props.law",
                "laws/nested/virtual.law"
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            inputs
                .files()
                .iter()
                .map(|file| file.relative_path())
                .collect::<Vec<_>>(),
            paths.iter().map(PathBuf::as_path).collect::<Vec<_>>()
        );
        for (file, (origin, expected)) in inputs.files().iter().zip([
            (FrozenLawOrigin::SavedDisk, LAW),
            (FrozenLawOrigin::SavedDisk, LAW),
            (FrozenLawOrigin::OpenOverlay, edited.as_str()),
            (FrozenLawOrigin::SavedDisk, props),
            (FrozenLawOrigin::VirtualOverlay, LAW),
        ]) {
            assert_eq!(file.origin(), origin);
            assert_eq!(file.is_overlay(), origin != FrozenLawOrigin::SavedDisk);
            assert_eq!(file.is_virtual(), origin == FrozenLawOrigin::VirtualOverlay);
            assert_eq!(
                file.portable_path(),
                laws::portable_path(file.relative_path()).unwrap()
            );
            assert_eq!(file.canonical_path(), root.join(file.relative_path()));
            assert_eq!(file.text(), expected);
            let source = file.source_file();
            assert_eq!(source.path(), file.canonical_path());
            assert_eq!(source.text(), Some(expected));
            assert!(Arc::ptr_eq(
                &file.text,
                &frozen.input(file.canonical_path()).unwrap().text
            ));
        }
        assert_ne!(
            inputs.files()[0].canonical_path(),
            inputs.files()[1].canonical_path()
        );
        fs::remove_file(dep.join("mesh.toml")).unwrap();
        write(&root, "laws/a/same.law", &edited);
        assert_eq!(frozen.law_inputs(&cli), Ok(inputs.clone()));
        assert!(matches!(
            frozen.revalidate(&overlays, &cli),
            Err(CaptureError::Changed | CaptureError::Unavailable(_))
        ));

        let cancelled = AtomicBool::new(false);
        let measured = editor_work(&cancelled, 100);
        assert_eq!(frozen.law_inputs(&measured), Ok(inputs.clone()));
        let units = 100 - measured.remaining_allowance().unwrap();
        assert_eq!(units, 2 + 1 + 5);
        let exact = editor_work(&cancelled, units);
        assert_eq!(frozen.law_inputs(&exact), Ok(inputs));
        assert_eq!(exact.remaining_allowance(), Some(0));
        let short = editor_work(&cancelled, units - 1);
        assert_eq!(
            frozen.law_inputs(&short),
            Err(FrozenLawInputError::Stopped(WorkStopped::Allowance))
        );
        assert_eq!(short.checkpoint(), Err(WorkStopped::Allowance));
        let expired = WorkControl::editor(&cancelled, Instant::now(), units);
        assert_eq!(
            frozen.law_inputs(&expired),
            Err(FrozenLawInputError::Stopped(WorkStopped::Deadline))
        );
        cancelled.store(true, Ordering::Release);
        let work = editor_work(&cancelled, units);
        assert_eq!(
            frozen.law_inputs(&work),
            Err(FrozenLawInputError::Stopped(WorkStopped::Cancelled))
        );
    }

    #[test]
    fn frozen_read_set_projects_manifest_anchor_root_and_dependency_ownership_without_disk_reads() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        let sub = root.join("libs/sub");
        let manifest = "# proj 😀\n[package]\nname = \"app_pkg\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\nsub = { path = \"libs/sub\" }\n[verify]\nlaw_roots = [\"laws\"]\n";
        let dep_manifest = "[package]\nname = \"dep_pkg\"\nversion = \"0.1.0\"\n";
        let sub_manifest = "[package]\nname = \"sub_pkg\"\nversion = \"0.1.0\"\n";
        let lock = format!(
            "version = 1\n[[packages]]\nname = \"dep\"\nsource = \"{}\"\nrevision = \"local\"\n[[packages]]\nname = \"sub\"\nsource = \"{}\"\nrevision = \"local\"\n",
            dep.display(),
            sub.display(),
        );
        let main = "fn main() do\n  println(\"hello\")\nend\n";
        let edited_module = "# edited 😀\npub fn keep(x :: Bool) -> Bool do x end\n";
        let edited_law =
            "# note 😃\nfrom Flags import keep\nlaw keep(x :: Bool) -> Bool do x end\n";
        let selected = "test(\"one\") do\n  assert(true)\nend\n";
        write(&root, "mesh.toml", manifest);
        write(&root, "mesh.lock", &lock);
        write(&root, "main.mpl", main);
        write(&root, "flags.mpl", MODULE);
        write(&root, "laws/keep.law", LAW);
        write(&root, "laws/open.law", LAW);
        write(&root, "tests/support.mpl", MODULE);
        write(&root, "tests/one.test.mpl", selected);
        write(&dep, "mesh.toml", dep_manifest);
        write(&dep, "closed.mpl", MODULE);
        write(&dep, "helper.mpl", MODULE);
        write(&sub, "mesh.toml", sub_manifest);
        write(&sub, "util.mpl", MODULE);
        let overlays = BTreeMap::from([
            (
                root.join("mesh.toml"),
                Arc::from(format!("# unsaved\n{manifest}")),
            ),
            (root.join("laws/open.law"), Arc::from(edited_law)),
            (root.join("laws/virtual.law"), Arc::from(LAW)),
            (dep.join("helper.mpl"), Arc::from(edited_module)),
        ]);
        let cli = WorkControl::cli();
        let original = FrozenProject::capture(&root, &overlays, &cli).unwrap();
        let test =
            FrozenProject::capture_test(&root, Path::new("tests/one.test.mpl"), &overlays, &cli)
                .unwrap();

        let root_owner = FrozenPackage::Root;
        let dep_owner = FrozenPackage::PathDependency {
            package_root: dep.clone(),
        };
        let sub_owner = FrozenPackage::PathDependency {
            package_root: sub.clone(),
        };
        let expected_original = [
            (root.join("flags.mpl"), &root_owner, false, MODULE),
            (root.join("laws/keep.law"), &root_owner, false, LAW),
            (root.join("laws/open.law"), &root_owner, true, edited_law),
            (root.join("laws/virtual.law"), &root_owner, true, LAW),
            (sub.join("mesh.toml"), &sub_owner, false, sub_manifest),
            (sub.join("util.mpl"), &sub_owner, false, MODULE),
            (root.join("main.mpl"), &root_owner, false, main),
            (root.join("mesh.lock"), &root_owner, false, lock.as_str()),
            (root.join("mesh.toml"), &root_owner, false, manifest),
            (dep.join("closed.mpl"), &dep_owner, false, MODULE),
            (dep.join("helper.mpl"), &dep_owner, true, edited_module),
            (dep.join("mesh.toml"), &dep_owner, false, dep_manifest),
        ];
        let mut expected_test = expected_original.to_vec();
        expected_test.extend([
            (
                root.join("tests/one.test.mpl"),
                &root_owner,
                false,
                selected,
            ),
            (root.join("tests/support.mpl"), &root_owner, false, MODULE),
        ]);
        expected_test.sort_by(|left, right| left.0.cmp(&right.0));
        let cancelled = AtomicBool::new(false);
        for (frozen, expected, units) in [
            (&original, expected_original.as_slice(), 12),
            (&test, expected_test.as_slice(), 16),
        ] {
            frozen.revalidate(&overlays, &cli).unwrap();
            let work = editor_work(&cancelled, units);
            let read_set = frozen.read_set(&work).unwrap();
            assert_eq!(work.remaining_allowance(), Some(0));
            assert_eq!(read_set.root(), root);
            assert_eq!(read_set.manifest_path(), root.join("mesh.toml"));
            assert_eq!(read_set.manifest_text(), manifest);
            assert!(Arc::ptr_eq(
                &read_set.shared_manifest_text(),
                &frozen
                    .input(read_set.manifest_path())
                    .unwrap()
                    .shared_text(),
            ));
            assert_eq!(read_set.inputs().len(), expected.len());
            for (input, (path, package, open, text)) in read_set.inputs().iter().zip(expected) {
                assert_eq!(input.canonical_path(), path);
                assert_eq!(input.package(), *package);
                assert_eq!(input.is_overlay(), *open);
                assert_eq!(input.text(), *text);
                assert!(Arc::ptr_eq(
                    &input.shared_text(),
                    &frozen.input(path).unwrap().shared_text(),
                ));
            }
            let short = editor_work(&cancelled, units - 1);
            assert_eq!(
                frozen.read_set(&short),
                Err(FrozenReadSetError::Stopped(WorkStopped::Allowance))
            );
            assert_eq!(short.checkpoint(), Err(WorkStopped::Allowance));
            assert_eq!(
                frozen.read_set(&short),
                Err(FrozenReadSetError::Stopped(WorkStopped::Allowance))
            );
            let expired = WorkControl::editor(&cancelled, Instant::now(), units);
            assert_eq!(
                frozen.read_set(&expired),
                Err(FrozenReadSetError::Stopped(WorkStopped::Deadline))
            );
            assert_eq!(expired.checkpoint(), Err(WorkStopped::Deadline));
            cancelled.store(true, Ordering::Release);
            let work = editor_work(&cancelled, units);
            assert_eq!(
                frozen.read_set(&work),
                Err(FrozenReadSetError::Stopped(WorkStopped::Cancelled))
            );
            cancelled.store(false, Ordering::Release);
            assert_eq!(work.checkpoint(), Err(WorkStopped::Cancelled));
        }
        let before = original.read_set(&cli).unwrap();
        let before_test = test.read_set(&cli).unwrap();
        write(&root, "flags.mpl", edited_module);
        fs::remove_file(dep.join("closed.mpl")).unwrap();
        assert_eq!(original.read_set(&cli), Ok(before));
        assert_eq!(test.read_set(&cli), Ok(before_test));
        assert!(matches!(
            original.revalidate(&overlays, &cli),
            Err(CaptureError::Changed)
        ));
        assert!(matches!(
            test.revalidate(&overlays, &cli),
            Err(CaptureError::Changed)
        ));
    }

    #[test]
    fn captures_cli_membership_and_eligible_law_overlays() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let manifest =
            format!("{MANIFEST}\n[verify]\nlaw_roots = [\"policy\", \"policy/nested\"]\n");
        write(&root, "mesh.toml", &manifest);
        write(&root, "flags.mpl", MODULE);
        write(&root, "policy/keep.law", LAW);
        write(&root, "policy/nested/keep.law", LAW);
        write(&root, "other/ignored.law", LAW);
        write(&root, "policy/child/mesh.toml", MANIFEST);
        write(&root, "policy/child/child.law", LAW);
        let edited_module = "pub fn keep(x :: Bool) -> Bool do true end\n";
        let edited_law = "from Flags import keep\nlaw keep(x :: Bool) -> Bool do true end\n";
        let overlays = BTreeMap::from([
            (root.join("flags.mpl"), Arc::from(edited_module)),
            (root.join("policy/keep.law"), Arc::from(edited_law)),
            (root.join("policy/nested/new.law"), Arc::from(LAW)),
            (root.join("other/new.law"), Arc::from(LAW)),
            (root.join("policy/child/new.law"), Arc::from(LAW)),
            (root.join("policy/new-parent/new.law"), Arc::from(LAW)),
            (root.join("unsaved.mpl"), Arc::from(MODULE)),
            (root.join("mesh.toml"), Arc::from(MANIFEST)),
        ]);
        let cancelled = AtomicBool::new(false);
        let work = editor_work(&cancelled, 512 * 1024);
        let snapshot = FrozenProject::capture(&root, &overlays, &work).unwrap();
        let disk_manifest = Manifest::from_file(&root.join("mesh.toml")).unwrap();
        let disk = laws::discover(&root, Some(&disk_manifest)).unwrap();
        assert_eq!(
            disk.paths,
            [
                PathBuf::from("policy/keep.law"),
                PathBuf::from("policy/nested/keep.law")
            ]
        );
        assert_eq!(snapshot.laws().roots, disk.roots);
        assert_eq!(
            snapshot.laws().paths,
            [
                PathBuf::from("policy/keep.law"),
                PathBuf::from("policy/nested/keep.law"),
                PathBuf::from("policy/nested/new.law"),
            ]
        );
        assert_eq!(
            snapshot.laws().virtual_paths,
            [PathBuf::from("policy/nested/new.law")]
        );
        assert_eq!(
            snapshot.modules()[&root],
            super::super::discover_mesh_files(&root).unwrap()
        );
        assert_eq!(
            snapshot.input(&root.join("flags.mpl")).unwrap().text(),
            edited_module
        );
        assert_eq!(
            snapshot
                .input(&root.join("policy/keep.law"))
                .unwrap()
                .text(),
            edited_law
        );
        let virtual_file = snapshot.input(&root.join("policy/nested/new.law")).unwrap();
        assert_eq!(virtual_file.source_file().text(), Some(LAW));
        assert!(virtual_file.is_overlay());
        assert_eq!(
            snapshot.input(&root.join("mesh.toml")).unwrap().text(),
            manifest
        );
        assert_eq!(
            snapshot.pending(),
            &BTreeSet::from([
                root.join("mesh.toml"),
                root.join("other/new.law"),
                root.join("policy/child/new.law"),
                root.join("policy/new-parent/new.law"),
                root.join("unsaved.mpl"),
            ])
        );
        assert_eq!(snapshot.entry(), None);
        snapshot.revalidate(&overlays, &work).unwrap();

        // The same text becoming a saved file changes the inventory's origin.
        write(&root, "policy/nested/new.law", LAW);
        assert!(matches!(
            snapshot.revalidate(&overlays, &work),
            Err(CaptureError::Changed)
        ));
        assert_eq!(
            snapshot.laws().virtual_paths,
            [PathBuf::from("policy/nested/new.law")]
        );
        fs::remove_file(root.join("policy/nested/new.law")).unwrap();
        let mut closed = overlays;
        closed.remove(&root.join("policy/nested/new.law"));
        let closed = FrozenProject::capture(&root, &closed, &work).unwrap();
        assert_eq!(closed.laws().paths, disk.paths);
        assert!(closed.laws().virtual_paths.is_empty());
    }

    #[test]
    fn frozen_dependency_owner_and_closed_inputs_are_revalidated() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        write(
            &root,
            "mesh.toml",
            &format!("{MANIFEST}\n[dependencies]\ndep = {{ path = \"../dep\" }}\n"),
        );
        write(&root, "main.mpl", "fn main() do nil end\n");
        write(&root, "flags.mpl", MODULE);
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
        );
        write(&dep, "main.mpl", "fn main() do nil end\n");
        write(&dep, "support.mpl", "pub fn answer() -> Int do 42 end\n");
        let overlays = BTreeMap::new();
        let cancelled = AtomicBool::new(false);
        let work = editor_work(&cancelled, 512 * 1024);
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        assert_eq!(frozen.root(), root);
        assert_eq!(frozen.entry(), Some(Path::new("main.mpl")));
        assert_eq!(frozen.manifest(&dep).unwrap().package.name, "dep");
        assert_eq!(frozen.modules()[&dep], [PathBuf::from("support.mpl")]);
        assert_eq!(
            frozen.input(&dep.join("support.mpl")).unwrap().text(),
            "pub fn answer() -> Int do 42 end\n"
        );
        assert!(frozen.input(&dep.join("main.mpl")).is_none());
        frozen.revalidate(&overlays, &work).unwrap();

        let open_dependency = BTreeMap::from([(
            dep.join("support.mpl"),
            Arc::from("pub fn answer() -> Int do 44 end\n"),
        )]);
        let with_overlay = FrozenProject::capture(&root, &open_dependency, &work).unwrap();
        let support = with_overlay.input(&dep.join("support.mpl")).unwrap();
        assert!(support.is_overlay());
        assert_eq!(support.text(), "pub fn answer() -> Int do 44 end\n");
        with_overlay.revalidate(&open_dependency, &work).unwrap();

        write(&dep, "support.mpl", "pub fn answer() -> Int do 43 end\n");
        // The open text wins; closed-input revalidation detects the same edit.
        with_overlay.revalidate(&open_dependency, &work).unwrap();
        assert!(matches!(
            frozen.revalidate(&overlays, &work),
            Err(CaptureError::Changed)
        ));
        assert_eq!(
            frozen.input(&dep.join("support.mpl")).unwrap().text(),
            "pub fn answer() -> Int do 42 end\n"
        );
        write(&dep, "support.mpl", "pub fn answer() -> Int do 42 end\n");
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.2.0\"\n",
        );
        assert!(matches!(
            frozen.revalidate(&overlays, &work),
            Err(CaptureError::Changed)
        ));
        assert_eq!(frozen.manifest(&dep).unwrap().package.version, "0.1.0");
        fs::remove_file(dep.join("mesh.toml")).unwrap();
        assert!(matches!(
            frozen.revalidate(&overlays, &work),
            Err(CaptureError::Unavailable(_))
        ));
    }

    #[test]
    fn capture_and_revalidation_share_allowance_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        write(&root, "mesh.toml", MANIFEST);
        write(&root, "flags.mpl", MODULE);
        write(&root, "keep.law", LAW);
        let overlays = BTreeMap::new();
        let cancelled = AtomicBool::new(false);
        let measured = editor_work(&cancelled, 512 * 1024);
        FrozenProject::capture(&root, &overlays, &measured).unwrap();
        let units = 512 * 1024 - measured.remaining_allowance().unwrap();
        let work = editor_work(&cancelled, units);
        let captured = FrozenProject::capture(&root, &overlays, &work).unwrap();
        assert!(matches!(
            captured.revalidate(&overlays, &work),
            Err(CaptureError::Stopped(WorkStopped::Allowance))
        ));
        cancelled.store(true, Ordering::Release);
        let work = editor_work(&cancelled, 512 * 1024);
        assert!(matches!(
            FrozenProject::capture(&root, &overlays, &work),
            Err(CaptureError::Stopped(WorkStopped::Cancelled))
        ));
    }
}
