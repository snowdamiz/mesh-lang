//! A Mesh project's modules: its files, its dependencies' and installed
//! packages' files, its native bindings and its `module` blocks, parsed and
//! ordered so each comes after the modules it uses. `meshc` builds a project
//! and the language server analyses one through this one path, so an editor
//! sees the program the compiler builds.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use mesh_common::module_graph::{self, CycleError, ModuleGraph, ModuleId, ModuleInfo};
use mesh_common::span::Span;
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{Code, Diagnostic, SourceFile};
use mesh_parser::ast::item::{Item, SourceFile as SyntaxFile};
use mesh_parser::ast::AstNode;
use mesh_parser::syntax_kind::SyntaxKind;

use crate::manifest::DEFAULT_ENTRYPOINT;
use crate::native::ResolvedNativeBinding;

pub mod laws;
pub mod snapshot;

/// A discovery rule failure is distinct from interruption by editor policy.
#[derive(Debug)]
pub(crate) enum DiscoveryError<E> {
    Rule(E),
    Stopped(WorkStopped),
}

impl From<Diagnostic> for DiscoveryError<Diagnostic> {
    fn from(error: Diagnostic) -> Self {
        Self::Rule(error)
    }
}

impl<E> From<WorkStopped> for DiscoveryError<E> {
    fn from(stopped: WorkStopped) -> Self {
        Self::Stopped(stopped)
    }
}

impl<E> DiscoveryError<E> {
    pub(crate) fn cli(self) -> E {
        match self {
            Self::Rule(error) => error,
            Self::Stopped(_) => unreachable!("CLI discovery has no editor limit"),
        }
    }
}

pub(crate) fn module_unreadable(path: &Path, message: impl Into<String>) -> Diagnostic {
    Diagnostic::in_file(Code::ModuleUnreadable, &SourceFile::unread(path), message)
}

/// Convert a snake_case string to PascalCase.
///
/// Splits on `_`, capitalizes the first character of each non-empty part,
/// and joins them together.
///
/// # Examples
///
/// - `"vector"` -> `"Vector"`
/// - `"linear_algebra"` -> `"LinearAlgebra"`
/// - `"my_cool_lib"` -> `"MyCoolLib"`
pub fn to_pascal_case(s: &str) -> String {
    s.split('_')
        .filter_map(|part| {
            let mut chars = part.chars();
            let first = chars.next()?;
            Some(first.to_uppercase().chain(chars).collect::<String>())
        })
        .collect()
}

/// The module a project file is: `Main` for the default entrypoint, else
/// its path's module name, which a path not in UTF-8 lacks.
fn project_module_name(root: &Path, relative_path: &Path) -> Result<String, Diagnostic> {
    if relative_path == Path::new(DEFAULT_ENTRYPOINT) {
        return Ok("Main".to_string());
    }
    path_to_module_name(relative_path).ok_or_else(|| {
        module_unreadable(
            &root.join(relative_path),
            format!("Cannot determine module name for '{}'", relative_path.display()),
        )
        .with_repair("Rename the file and its parent directories to UTF-8 names that form a Mesh module name.")
    })
}

/// The synthetic name for root `main.mpl` (or a standalone source), not a
/// named module whose path happens to contain a `Main` segment.
pub(crate) fn is_unnamed_main(module: &ModuleInfo) -> bool {
    module.name == "Main" && (module.is_entry || module.path == Path::new(DEFAULT_ENTRYPOINT))
}

/// Convert a relative file path to a PascalCase module name.
///
/// Returns `None` for `main.mpl` in the project root (the entry point), and
/// for a path with a name that is not UTF-8.
///
/// # Convention
///
/// - `math/vector.mpl` -> `Some("Math.Vector")`
/// - `utils.mpl` -> `Some("Utils")`
/// - `math/linear_algebra.mpl` -> `Some("Math.LinearAlgebra")`
/// - `a/b/c/d.mpl` -> `Some("A.B.C.D")`
/// - `main.mpl` -> `None`
pub fn path_to_module_name(relative_path: &Path) -> Option<String> {
    let stem = relative_path.file_stem()?.to_str()?;
    // A directory whose name is not UTF-8 names no module.
    let directories = relative_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_str()),
            _ => None,
        })
        .collect::<Option<Vec<&str>>>()?;
    if stem == "main" && directories.is_empty() {
        return None;
    }
    let parts: Vec<String> = directories
        .into_iter()
        .chain([stem])
        .map(to_pascal_case)
        .collect();
    parts
        .iter()
        .all(|part| !part.is_empty())
        .then(|| parts.join("."))
}

/// Recursively discover all `.mpl` files in a project directory.
///
/// Returns paths relative to `project_root`, sorted alphabetically for
/// determinism. Hidden directories (names starting with `.`) and the top-level
/// `tests/` tree are skipped.
pub fn discover_mesh_files(project_root: &Path) -> Result<Vec<PathBuf>, Diagnostic> {
    discover_mesh_files_with_test_helpers(project_root, false)
}

fn discover_mesh_files_with_test_helpers(
    project_root: &Path,
    include_test_helpers: bool,
) -> Result<Vec<PathBuf>, Diagnostic> {
    discover_mesh_files_with_work(project_root, include_test_helpers, &WorkControl::cli())
        .map_err(DiscoveryError::cli)
}

pub(crate) fn discover_mesh_files_with_work(
    project_root: &Path,
    include_test_helpers: bool,
    work: &WorkControl<'_>,
) -> Result<Vec<PathBuf>, DiscoveryError<Diagnostic>> {
    discover_frontend_files(project_root, include_test_helpers, None, work)
}

pub(crate) fn discover_test_view_with_work(
    root: &Path,
    selected: &Path,
    work: &WorkControl<'_>,
) -> Result<Option<(Vec<PathBuf>, bool)>, DiscoveryError<Diagnostic>> {
    let mut selection = TestViewDiscovery {
        path: selected,
        found: false,
        has_support_fragments: false,
    };
    let files = discover_frontend_files(root, true, Some(&mut selection), work)?;
    Ok(selection
        .found
        .then_some((files, selection.has_support_fragments)))
}

struct TestViewDiscovery<'a> {
    path: &'a Path,
    found: bool,
    has_support_fragments: bool,
}

fn discover_frontend_files(
    root: &Path,
    include_test_helpers: bool,
    mut selected_test: Option<&mut TestViewDiscovery<'_>>,
    work: &WorkControl<'_>,
) -> Result<Vec<PathBuf>, DiscoveryError<Diagnostic>> {
    let mut files = Vec::new();
    discover_recursive(
        root,
        root,
        &mut files,
        include_test_helpers,
        &mut selected_test,
        work,
    )?;
    work.charge(files.len())?;
    files.sort();
    work.checkpoint()?;
    Ok(files)
}

/// Internal recursive walker that collects `.mpl` files as relative paths.
fn discover_recursive(
    root: &Path,
    dir: &Path,
    files: &mut Vec<PathBuf>,
    include_test_helpers: bool,
    selected_test: &mut Option<&mut TestViewDiscovery<'_>>,
    work: &WorkControl<'_>,
) -> Result<(), DiscoveryError<Diagnostic>> {
    work.charge(1)?;
    let walk_error = |error| {
        DiscoveryError::Rule(module_unreadable(
            dir,
            format!("Failed to walk directory '{}': {error}", dir.display()),
        ))
    };
    let mut entries = std::fs::read_dir(dir).map_err(walk_error)?;
    loop {
        work.charge(64)?;
        let Some(entry) = entries.next() else { break };
        let entry = entry.map_err(walk_error)?;
        let entry_path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();

        // Skip hidden directories and files
        if name_str.starts_with('.') {
            continue;
        }

        let file_type = entry.file_type().map_err(walk_error)?;
        if file_type.is_symlink() {
            return Err(DiscoveryError::Rule(module_unreadable(
                &entry_path,
                format!(
                    "Mesh project path '{}' must not be a symbolic link",
                    entry_path.display()
                ),
            )
            .with_repair(
                "Replace the symbolic link with the actual file or directory inside the project.",
            )));
        }

        if file_type.is_dir() {
            if !include_test_helpers && dir == root && name_str == "tests" {
                continue;
            }
            if is_package_boundary(&entry_path).map_err(walk_error)? {
                continue;
            }
            discover_recursive(
                root,
                &entry_path,
                files,
                include_test_helpers,
                selected_test,
                work,
            )?;
        } else if file_type.is_file()
            && entry_path.extension().and_then(|e| e.to_str()) == Some("mpl")
        {
            // Test DSL files and support fragments belong only to `meshc test`.
            if name_str.ends_with(".test.mpl") {
                if let Some(selection) = selected_test {
                    if entry_path.strip_prefix(root).ok() == Some(selection.path) {
                        selection.found = true;
                    }
                }
                continue;
            }
            if name_str.ends_with(".test-support.mpl") {
                if let Some(selection) = selected_test {
                    selection.has_support_fragments = true;
                }
                continue;
            }
            // Store path relative to root
            let relative = entry_path
                .strip_prefix(root)
                .unwrap_or(&entry_path)
                .to_path_buf();
            files.push(relative);
        }
    }
    Ok(())
}

/// A nested Mesh manifest marks a separate package.
pub fn is_package_boundary(dir: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(dir.join("mesh.toml")) {
        Ok(metadata) => Ok(metadata.is_file() || metadata.is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn discover_installed_package_roots(packages_dir: &Path) -> Result<Vec<PathBuf>, Diagnostic> {
    let mut package_roots = Vec::new();
    let walk_error = |e| {
        module_unreadable(
            packages_dir,
            format!(
                "Failed to walk installed packages under '{}': {e}",
                packages_dir.display()
            ),
        )
    };
    let root = std::path::absolute(packages_dir).map_err(walk_error)?;
    discover_installed_package_roots_recursive(&root, &mut package_roots).map_err(walk_error)?;
    package_roots.sort();
    Ok(package_roots)
}

fn discover_installed_package_roots_recursive(
    dir: &Path,
    package_roots: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let mut child_dirs = Vec::new();
    let mut has_manifest = false;

    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();

        if name.starts_with('.') {
            continue;
        }

        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Installed package path '{}' must not be a symbolic link",
                    path.display(),
                ),
            ));
        }
        if kind.is_dir() {
            child_dirs.push(path);
        } else if name == "mesh.toml" {
            has_manifest = true;
        }
    }

    if has_manifest {
        package_roots.push(dir.to_path_buf());
        return Ok(());
    }

    child_dirs.sort();
    for child_dir in child_dirs {
        discover_installed_package_roots_recursive(&child_dir, package_roots)?;
    }

    Ok(())
}

/// Whether module `from` depends on `to`, directly or through others.
fn module_reaches(graph: &ModuleGraph, from: ModuleId, to: ModuleId) -> bool {
    let mut stack = vec![from];
    let mut seen = std::collections::HashSet::new();
    while let Some(module) = stack.pop() {
        if module == to {
            return true;
        }
        if seen.insert(module) {
            stack.extend(graph.get(module).dependencies.iter().copied());
        }
    }
    false
}

/// Extract import module paths from a parsed source file.
///
/// Walks the top-level items and collects module paths from both
/// `import Foo.Bar` and `from Foo.Bar import { ... }` declarations.
/// Returns PascalCase dot-separated module names.
pub fn extract_imports(source_file: &SyntaxFile) -> Vec<String> {
    import_declarations(source_file)
        .map(|(name, _)| name)
        .collect()
}

fn import_declarations(source_file: &SyntaxFile) -> impl Iterator<Item = (String, Span)> + '_ {
    source_file.items().filter_map(|item| {
        let (path, range) = match item {
            Item::ImportDecl(decl) => (decl.module_path()?, decl.syntax().text_range()),
            Item::FromImportDecl(decl) => (decl.module_path()?, decl.syntax().text_range()),
            _ => return None,
        };
        let name = path.segments().join(".");
        (!name.is_empty()).then(|| (name, Span::new(range.start().into(), range.end().into())))
    })
}

/// Provenance of an ordinary source-file module loaded through exactly one
/// direct, declared relative path dependency. The resolved root is retained
/// to check ownership in this session; portable consumers use the manifest
/// edge and package-relative source path, not the absolute root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectPathContextOwner {
    pub dependency_key: String,
    pub declared_path: String,
    pub parent_package: String,
    pub parent_version: String,
    pub package: String,
    pub version: String,
    pub root: PathBuf,
    pub module: String,
    pub relative_source: PathBuf,
}

/// Complete project data after discovery, parsing, and graph construction.
///
/// All Vecs are indexed by ModuleId.0 -- the i-th entry corresponds to
/// the module with ModuleId(i).
pub struct ProjectData {
    /// The module dependency graph.
    pub graph: ModuleGraph,
    /// Modules in compilation order (dependencies before dependents).
    pub compilation_order: Vec<ModuleId>,
    /// Source code for each module (indexed by ModuleId.0).
    pub module_sources: Vec<String>,
    /// Parsed AST for each module (indexed by ModuleId.0).
    pub module_parses: Vec<mesh_parser::Parse>,
    // Interface names whose implicit dependency was skipped to avoid a cycle,
    // indexed by the using module, then by interface name.
    skipped_interface_dependencies: HashMap<ModuleId, HashMap<String, ModuleId>>,
    direct_path_context_owners: HashMap<ModuleId, DirectPathContextOwner>,
}

impl ProjectData {
    /// Authority minted only while discovering ordinary file modules; a
    /// dependency root alone is not sufficient. Inline and native-only
    /// modules are deliberately outside the contextual dependency slice.
    pub fn direct_path_context_owner(&self, id: ModuleId) -> Option<&DirectPathContextOwner> {
        let owner = self.direct_path_context_owners.get(&id)?;
        let module = self.graph.modules.get(id.0 as usize)?;
        (module.id == id
            && module.name == owner.module
            && !module.is_entry
            && module.dependency_root.as_ref() == Some(&owner.root)
            && module.path == owner.root.join(&owner.relative_source)
            && self.graph.resolve(&owner.module) == Some(id))
        .then_some(owner)
    }
}

/// Read a project file from disk.
pub fn read_file(path: &Path) -> Result<String, Diagnostic> {
    std::fs::read_to_string(path).map_err(|error| {
        module_unreadable(
            path,
            format!("Failed to read '{}': {error}", path.display()),
        )
        .with_repair("Restore the file or its read permissions, and save it as UTF-8.")
    })
}

/// Build a complete project: discover files, parse all, build dependency graph.
///
/// Pipeline:
/// 1. Discover all `.mpl` files in the project (with the helpers under the
///    top-level `tests/` when `include_test_helpers`, as `meshc test` builds).
/// 2. Register each file as a module, read it with `read_source` and parse it,
///    and the same for dependencies, installed packages and native bindings.
/// 3. Extract imports from parsed ASTs to build dependency edges.
/// 4. Run topological sort to get compilation order.
///
/// `read_source` is [`read_file`] for a build; an editor passes one that
/// returns the text of open documents instead.
///
/// Unknown imports (stdlib, typos) are silently skipped.
/// Self-imports produce a specific error.
/// Circular dependencies produce an error with the cycle path.
pub fn build_project(
    project_root: &Path,
    entry_relative_path: &Path,
    native_bindings: &[ResolvedNativeBinding],
    include_test_helpers: bool,
    read_source: &dyn Fn(&Path) -> Result<String, Diagnostic>,
) -> Result<ProjectData, Diagnostic> {
    load_modules(
        project_root,
        Some(entry_relative_path),
        native_bindings,
        include_test_helpers,
        read_source,
    )
}

/// Load all checked project modules. A library can omit its executable entry.
pub fn load_modules(
    project_root: &Path,
    entry_relative_path: Option<&Path>,
    native_bindings: &[ResolvedNativeBinding],
    include_test_helpers: bool,
    read_source: &dyn Fn(&Path) -> Result<String, Diagnostic>,
) -> Result<ProjectData, Diagnostic> {
    load_modules_from_package(
        project_root,
        project_root,
        entry_relative_path,
        native_bindings,
        include_test_helpers,
        read_source,
    )
}

pub(crate) fn load_modules_from_package(
    project_root: &Path,
    package: &Path,
    entry_relative_path: Option<&Path>,
    native_bindings: &[ResolvedNativeBinding],
    include_test_helpers: bool,
    read_source: &dyn Fn(&Path) -> Result<String, Diagnostic>,
) -> Result<ProjectData, Diagnostic> {
    if let Some(entry) = entry_relative_path {
        if entry.as_os_str().is_empty()
            || entry.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(module_unreadable(
                &project_root.join(entry),
                format!(
                    "Resolved entrypoint '{}' must stay within project '{}'",
                    entry.display(),
                    project_root.display()
                ),
            )
            .with_repair("Set [package].entrypoint to a relative .mpl path inside the project."));
        }
    }
    let files = discover_mesh_files_with_test_helpers(project_root, include_test_helpers)?;
    if let Some(entry) = entry_relative_path.filter(|entry| !files.iter().any(|path| path == entry))
    {
        return Err(module_unreadable(
            &project_root.join(entry),
            format!("Resolved entrypoint '{}' was not found under project '{}'", entry.display(), project_root.display()),
        ).with_repair("Set [package].entrypoint to an existing .mpl file outside hidden directories, test files, and nested packages."));
    }
    let work = WorkControl::cli();
    let mut registered = RegisteredModules::default();
    registered
        .register_package(
            project_root,
            None,
            &files,
            entry_relative_path,
            &work,
            &|path| read_source(path).map_err(DiscoveryError::from),
        )
        .map_err(DiscoveryError::cli)?;

    // Phase 1b: Discover declared path and git dependencies and installed
    // package modules under .mesh/packages.
    let discovered = crate::manifest::discover_source_dependencies(package)?;
    let mut package_roots: Vec<_> = discovered.packages.keys().cloned().collect();
    let packages_dir = package.join(".mesh").join("packages");
    let installed_roots = if packages_dir.exists() {
        discover_installed_package_roots(&packages_dir)?
    } else {
        Vec::new()
    };
    // Deduplicate module loading, not the discovery origins that authorize
    // contextual binding. A root may have both source and installed origins.
    package_roots.extend(installed_roots.iter().cloned());
    package_roots.sort();
    package_roots.dedup();
    for package_root in &package_roots {
        let mut files = discover_mesh_files(package_root)?;
        files.retain(|path| path != Path::new(DEFAULT_ENTRYPOINT));
        registered
            .register_package(
                project_root,
                Some(package_root),
                &files,
                None,
                &work,
                &|path| read_source(path).map_err(DiscoveryError::from),
            )
            .map_err(DiscoveryError::cli)?;
    }

    let RegisteredModules {
        mut graph,
        mut module_sources,
        dependency_files,
    } = registered;
    for extra in native_bindings {
        let name = path_to_module_name(&extra.relative_path).ok_or_else(|| {
            Diagnostic::in_file(
                Code::NativeBindingInvalid,
                &SourceFile::unread(&extra.path),
                format!(
                    "Cannot determine native binding module name for '{}'",
                    extra.relative_path.display()
                ),
            )
            .with_repair(
                "Rename the binding to a file that names a module, and update [native].bindings.",
            )
        })?;
        if let Some(existing) = graph.resolve(&name) {
            let existing_path = &graph.get(existing).path;
            let existing_full_path = if existing_path.is_absolute() {
                existing_path.clone()
            } else {
                project_root.join(existing_path)
            };
            if matches!(
                (existing_full_path.canonicalize(), extra.path.canonicalize()),
                (Ok(existing), Ok(binding)) if existing == binding
            ) {
                continue;
            }
            return Err(Diagnostic::in_file(
                Code::NativeBindingInvalid,
                &SourceFile::unread(&extra.path),
                format!(
                    "Native binding module `{name}` from '{}' conflicts with '{}'",
                    extra.path.display(),
                    existing_full_path.display()
                ),
            )
            .with_repair(
                "Give the native binding a unique module name and update [native].bindings.",
            ));
        }
        let source = read_source(&extra.path)?;
        let local = project_root.join(&extra.relative_path).canonicalize().ok();
        let path = if local.as_ref() == Some(&extra.path) {
            extra.relative_path.clone()
        } else {
            extra.path.clone()
        };
        let dependency_root = path.is_absolute().then(|| extra.package_root.clone());
        graph.add_package_module(name, path, false, dependency_root);
        module_sources.push(source);
    }

    let direct_path_context_owners = direct_path_context_owners(
        package,
        &graph,
        &discovered,
        &package_roots,
        &installed_roots,
        dependency_files,
    );
    let mut project = parse_and_link(project_root, graph, module_sources)?;
    project.direct_path_context_owners = direct_path_context_owners;
    Ok(project)
}

/// File registration before the parser and graph linker. Both disk and
/// frozen callers use the same naming, ordering and dependency identities.
#[derive(Default)]
pub(crate) struct RegisteredModules {
    graph: ModuleGraph,
    module_sources: Vec<String>,
    dependency_files: Vec<(ModuleId, PathBuf, PathBuf)>,
}

impl RegisteredModules {
    pub(crate) fn register_package(
        &mut self,
        project_root: &Path,
        dependency_root: Option<&Path>,
        files: &[PathBuf],
        entry: Option<&Path>,
        work: &WorkControl<'_>,
        read: &impl Fn(&Path) -> Result<String, DiscoveryError<Diagnostic>>,
    ) -> Result<(), DiscoveryError<Diagnostic>> {
        let package = dependency_root.unwrap_or(project_root);
        for relative in files {
            // Reserve the file visit before looking up/copying its input.
            work.charge(1)?;
            let absolute = package.join(relative);
            // The frozen reader reserves the text bytes before copying.
            let (name, source) = if dependency_root.is_some() {
                (project_module_name(package, relative)?, read(&absolute)?)
            } else {
                let source = read(&absolute)?;
                (project_module_name(package, relative)?, source)
            };
            let path = if dependency_root.is_some() {
                absolute
            } else {
                relative.clone()
            };
            let id = add_file_module(
                project_root,
                &mut self.graph,
                name,
                path,
                Some(relative.as_path()) == entry,
                dependency_root.map(Path::to_path_buf),
            )?;
            if let Some(owner) = dependency_root {
                self.dependency_files
                    .push((id, owner.to_path_buf(), relative.clone()));
            }
            self.module_sources.push(source);
        }
        work.checkpoint()?;
        Ok(())
    }

    /// Non-cooperative parser, graph linker and contextual-owner construction.
    /// Only the offline frontend and the explicit isolated-worker frontend
    /// policy may enter this stage.
    pub(crate) fn finish_frozen(
        self,
        frozen: &snapshot::FrozenProject,
    ) -> Result<ProjectData, Diagnostic> {
        let Self {
            graph,
            module_sources,
            dependency_files,
        } = self;
        let discovered = frozen.dependencies();
        let owners = contextual_owners(
            frozen.root(),
            &graph,
            discovered,
            &Default::default(),
            &discovered.packages,
            dependency_files,
        );
        let mut project = parse_and_link(frozen.root(), graph, module_sources)?;
        project.direct_path_context_owners = owners;
        Ok(project)
    }
}

fn parse_and_link(
    root: &Path,
    graph: ModuleGraph,
    sources: Vec<String>,
) -> Result<ProjectData, Diagnostic> {
    let parses = sources
        .iter()
        .map(|source| mesh_parser::parse(source))
        .collect();
    link(root, graph, sources, parses)
}

/// Retain authority only for uniquely owned packages reached by the actual
/// direct path edge. Other source/installed packages still load normally,
/// but may never supply a contextual owner merely by being present.
fn direct_path_context_owners(
    package: &Path,
    graph: &ModuleGraph,
    discovered: &crate::manifest::SourceDependencyDiscovery,
    package_roots: &[PathBuf],
    installed_roots: &[PathBuf],
    files: Vec<(ModuleId, PathBuf, PathBuf)>,
) -> HashMap<ModuleId, DirectPathContextOwner> {
    use crate::manifest::{Manifest, SourcePackageIdentity};

    if discovered.direct_edges.is_empty() {
        return HashMap::new();
    }
    let Ok(local_root) = package.canonicalize() else {
        return HashMap::new();
    };
    // Source path edges resolve canonical roots. Installed discovery may
    // return a different spelling of the same directory; compare canonical
    // identities before minting authority. If that cannot be established,
    // refuse contextual dependency authority rather than assume disjointness.
    let Ok(installed_roots) = installed_roots
        .iter()
        .map(|root| root.canonicalize())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
    else {
        return HashMap::new();
    };
    let mut identities = discovered.packages.clone();
    // Also account for installed and native-only roots for ambiguity checks.
    // An unreadable identity cannot authorize another package by omission.
    for root in package_roots.iter().chain(
        graph
            .modules
            .iter()
            .filter_map(|module| module.dependency_root.as_ref()),
    ) {
        if !identities.contains_key(root) {
            let Ok(manifest) = Manifest::from_file(&root.join("mesh.toml")) else {
                return HashMap::new();
            };
            identities.insert(root.clone(), SourcePackageIdentity::from(&manifest));
        }
    }
    contextual_owners(
        &local_root,
        graph,
        discovered,
        &installed_roots,
        &identities,
        files,
    )
}

fn contextual_owners(
    local_root: &Path,
    graph: &ModuleGraph,
    discovered: &crate::manifest::SourceDependencyDiscovery,
    installed_roots: &std::collections::BTreeSet<PathBuf>,
    identities: &BTreeMap<PathBuf, crate::manifest::SourcePackageIdentity>,
    files: Vec<(ModuleId, PathBuf, PathBuf)>,
) -> HashMap<ModuleId, DirectPathContextOwner> {
    let mut name_counts = BTreeMap::<_, usize>::new();
    for identity in identities.values() {
        *name_counts.entry(identity.name.as_str()).or_default() += 1;
    }
    files
        .into_iter()
        .filter_map(|(id, root, relative_source)| {
            let [Some(edge)] = discovered.direct_edges.get(&root)?.as_slice() else {
                return None;
            };
            let identity = discovered.packages.get(&root)?;
            if root == local_root
                || installed_roots.contains(&root)
                || edge.key.is_empty()
                || identity.version.is_empty()
                || edge.parent.name.is_empty()
                || edge.parent.version.is_empty()
                || edge.key != identity.name
                || edge.parent.name == identity.name
                || name_counts.get(identity.name.as_str()) != Some(&1)
            {
                return None;
            }
            Some((
                id,
                DirectPathContextOwner {
                    dependency_key: edge.key.clone(),
                    declared_path: edge.path.clone(),
                    parent_package: edge.parent.name.clone(),
                    parent_version: edge.parent.version.clone(),
                    package: identity.name.clone(),
                    version: identity.version.clone(),
                    root,
                    module: graph.get(id).name.clone(),
                    relative_source,
                },
            ))
        })
        .collect()
}

fn add_file_module(
    root: &Path,
    graph: &mut ModuleGraph,
    name: String,
    path: PathBuf,
    is_entry: bool,
    dependency_root: Option<PathBuf>,
) -> Result<ModuleId, Diagnostic> {
    if let Some(existing) = graph.resolve(&name) {
        return Err(module_unreadable(
            &root.join(&path),
            format!("Ambiguous module `{name}`: '{}' and '{}'", graph.get(existing).path.display(), path.display()),
        ).with_repair(format!("Rename one of the files to give `{name}` a unique module name, then update its imports.")));
    }
    Ok(graph.add_package_module(name, path, is_entry, dependency_root))
}

/// A file outside any project, built as meshc builds a directory holding
/// only it: the entry module `Main`, with its module blocks and imports.
pub fn single_source_project(source: &str) -> Result<ProjectData, Diagnostic> {
    single_source_project_at(source, Path::new(DEFAULT_ENTRYPOINT))
}

/// Load a standalone source file with its actual path for diagnostics.
pub fn single_source_project_at(source: &str, path: &Path) -> Result<ProjectData, Diagnostic> {
    single_source_project_in(Path::new(""), path, source)
}

pub(crate) fn single_source_project_in(
    root: &Path,
    path: &Path,
    source: &str,
) -> Result<ProjectData, Diagnostic> {
    let mut graph = ModuleGraph::new();
    graph.add_module("Main".to_string(), path.to_path_buf(), true);
    link(
        root,
        graph,
        vec![source.to_string()],
        vec![mesh_parser::parse(source)],
    )
}

/// Make each `module` block a module of its own, connect every module to
/// those it imports or whose interfaces it uses, and order them.
fn link(
    root: &Path,
    mut graph: ModuleGraph,
    mut module_sources: Vec<String>,
    mut module_parses: Vec<mesh_parser::Parse>,
) -> Result<ProjectData, Diagnostic> {
    // Phase 1c: a `module Name do ... end` block is a module of its own,
    // which files import like any other (the file holding it too). Its
    // source is the file with the rest blanked, so diagnostics point into
    // the file. A block without `pub` is private to its file.
    let mut private_inline: std::collections::HashMap<ModuleId, ModuleId> =
        std::collections::HashMap::new();
    let mut next = 0;
    while next < graph.module_count() {
        let owner = ModuleId(next as u32);
        // A file that does not parse is reported as it is.
        let inline = if module_parses[next].ok() {
            mesh_parser::inline_modules(&module_sources[next], &module_parses[next])
        } else {
            Vec::new()
        };
        for module in inline {
            let path = graph.get(owner).path.clone();
            if let Some(existing) = graph.resolve(&module.name) {
                return Err(module_unreadable(
                    &root.join(&path),
                    format!(
                        "Module `{}` declared in '{}' conflicts with the module of '{}'",
                        module.name,
                        path.display(),
                        graph.get(existing).path.display()
                    ),
                )
                .with_repair(
                    "Rename the module block or the conflicting file and update its imports.",
                ));
            }
            let parse = mesh_parser::parse(&module.source);
            let dependency_root = graph.get(owner).dependency_root.clone();
            let id = graph.add_package_module(module.name, path, false, dependency_root);
            if !module.public {
                private_inline.insert(id, owner);
            }
            module_sources.push(module.source);
            module_parses.push(parse);
        }
        next += 1;
    }

    // Phase 2: Build dependency edges from import declarations.
    for (index, parse) in module_parses.iter().enumerate() {
        let id = ModuleId(index as u32);
        let tree = parse.tree();
        let module_name = graph.get(id).name.clone();
        let mut qualifiers = std::collections::BTreeMap::new();
        for path in whole_module_imports(parse).filter(|path| {
            graph
                .resolve(path)
                .is_some_and(|dep_id| !is_unnamed_main(graph.get(dep_id)))
        }) {
            let qualifier = path.rsplit('.').next().unwrap_or(&path).to_string();
            if let Some(previous) = qualifiers.insert(qualifier.clone(), path.clone()) {
                if previous != path {
                    return Err(module_unreadable(
                        &root.join(&graph.get(id).path),
                        format!("Ambiguous module qualifier `{qualifier}` in '{}': `{previous}` and `{path}`. Use selective imports.", graph.get(id).path.display()),
                    ).with_repair("Use selective imports to give each imported name an unambiguous qualifier."));
                }
            }
        }

        for import_name in extract_imports(&tree) {
            match graph.resolve(&import_name) {
                None => {
                    // Unknown import (stdlib or typo) -- skip silently.
                }
                // Like an unknown import, the unnamed entry is not an
                // ordinary dependency. The frontend reports it after parsing.
                Some(dep_id) if is_unnamed_main(graph.get(dep_id)) => {}
                Some(dep_id) if dep_id == id => {
                    return Err(module_cycle_diagnostic(
                        root,
                        &graph,
                        &module_sources,
                        &module_parses,
                        CycleError {
                            cycle_path: vec![module_name.clone(), module_name],
                        },
                    )
                    .with_repair("Remove the import of this module from its own source."));
                }
                Some(dep_id) => {
                    if let Some(&owner) = private_inline.get(&dep_id) {
                        if graph.get(owner).path != graph.get(id).path {
                            return Err(module_unreadable(
                                &root.join(&graph.get(id).path),
                                format!(
                                    "Module `{import_name}` is private to '{}': declare it `pub module` to import it from '{}'",
                                    graph.get(owner).path.display(), graph.get(id).path.display()
                                ),
                            ).with_repair(format!("Declare `{import_name}` as `pub module` or remove the import.")));
                        }
                    }
                    graph.add_dependency(id, dep_id);
                }
            }
        }
    }

    // Phase 2b: interfaces are visible in the modules checked after the
    // module declaring them, so one that implements another module's
    // `pub interface` (or bounds or calls through it) without importing
    // that module depends on it too. Remember edges skipped to avoid cycles
    // for diagnostics, without turning possible uses into errors.
    let mut interface_homes: std::collections::HashMap<String, Vec<ModuleId>> =
        std::collections::HashMap::new();
    for (index, parse) in module_parses.iter().enumerate() {
        for item in parse.tree().items() {
            if let Item::InterfaceDef(interface) = item {
                if interface.visibility().is_some() {
                    if let Some(name) = interface.name().and_then(|name| name.text()) {
                        interface_homes
                            .entry(name)
                            .or_default()
                            .push(ModuleId(index as u32));
                    }
                }
            }
        }
    }
    let mut skipped_interface_dependencies = HashMap::new();
    for (index, parse) in module_parses.iter().enumerate() {
        let id = ModuleId(index as u32);
        let root = parse.syntax();
        let used = root.descendants_with_tokens().filter_map(|element| {
            let token = element.into_token()?;
            let in_use = token.parent_ancestors().any(|node| {
                matches!(
                    node.kind(),
                    SyntaxKind::PATH | SyntaxKind::WHERE_CLAUSE | SyntaxKind::NAME_REF
                )
            });
            (token.kind() == SyntaxKind::IDENT && in_use).then(|| token.text().to_string())
        });
        let mut homes: Vec<(ModuleId, Vec<String>)> = Vec::new();
        for name in used {
            if let Some([home]) = interface_homes.get(&name).map(|homes| homes.as_slice()) {
                if *home == id {
                    continue;
                }
                if let Some((_, names)) = homes.iter_mut().find(|(id, _)| id == home) {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                } else {
                    homes.push((*home, vec![name]));
                }
            }
        }
        for (home, names) in homes {
            if !module_reaches(&graph, home, id) {
                graph.add_dependency(id, home);
            } else {
                skipped_interface_dependencies
                    .entry(id)
                    .or_insert_with(HashMap::new)
                    .extend(names.into_iter().map(|name| (name, home)));
            }
        }
    }

    // Phase 3: Topological sort.
    let compilation_order = module_graph::topological_sort(&graph).map_err(|cycle| {
        module_cycle_diagnostic(root, &graph, &module_sources, &module_parses, cycle)
    })?;

    Ok(ProjectData {
        graph,
        compilation_order,
        module_sources,
        module_parses,
        skipped_interface_dependencies,
        direct_path_context_owners: HashMap::new(),
    })
}

fn module_cycle_diagnostic(
    root: &Path,
    graph: &ModuleGraph,
    sources: &[String],
    parses: &[mesh_parser::Parse],
    cycle: CycleError,
) -> Diagnostic {
    let mut imports = cycle.cycle_path.windows(2).map(|edge| {
        let id = graph
            .resolve(&edge[0])
            .expect("cycle module is in the graph");
        let path = &graph.get(id).path;
        let owner = graph
            .modules
            .iter()
            .position(|module| &module.path == path)
            .expect("every module has a source file");
        let file = SourceFile::new(root.join(path), sources[owner].as_str());
        let tree = parses[id.0 as usize].tree();
        let (_, span) = import_declarations(&tree)
            .find(|(name, _)| name == &edge[1])
            .expect("only explicit import edges can form a cycle");
        (
            file,
            span,
            format!("`{}` imports `{}` here", edge[0], edge[1]),
        )
    });
    let (file, span, label) = imports.next().expect("a cycle has at least one import");
    let message = if cycle.cycle_path.len() == 2 {
        format!(
            "Module '{}' cannot import itself ({cycle})",
            cycle.cycle_path[0]
        )
    } else {
        format!("Circular dependency: {cycle}")
    };
    let diagnostic = Diagnostic::in_file(Code::ModuleCycle, &file, message)
        .at(span, "")
        .with_label(span, label);
    imports.fold(diagnostic, |diagnostic, (file, span, label)| {
        diagnostic.with_label_in(&file, span, label)
    })
}

/// Each module's type-check result and exports, indexed by `ModuleId.0`
/// (every export entry is `Some`; the shape is what the import context takes).
pub struct CheckedProject {
    pub typeck: Vec<mesh_typeck::TypeckResult>,
    pub exports: Vec<Option<mesh_typeck::ExportedSymbols>>,
}

/// Type-check every module in compilation order, each with the exports of
/// the modules it imports. `test_builtins` gives `meshc test`'s builtins.
///
/// A `let` outside a function is an error here, not in the type checker: the
/// REPL runs its bindings inside each evaluation, but in a project nothing
/// evaluates one, and a function naming it failed with "Undefined variable".
pub fn check_project(project: &ProjectData, test_builtins: bool) -> CheckedProject {
    let module_count = project.graph.module_count();
    let mut exports: Vec<Option<mesh_typeck::ExportedSymbols>> = vec![None; module_count];
    let mut typeck: Vec<Option<mesh_typeck::TypeckResult>> =
        (0..module_count).map(|_| None).collect();
    for &id in &project.compilation_order {
        let idx = id.0 as usize;
        let parse = &project.module_parses[idx];
        let mut import_ctx = build_import_context(&project.graph, &exports, parse);
        // Clustered route handlers are named with the module's name.
        import_ctx.current_module = Some(project.graph.get(id).name.clone());
        import_ctx.test_builtins = test_builtins;
        let mut result = mesh_typeck::check_with_imports(parse, &import_ctx);
        if let Some(skipped) = project.skipped_interface_dependencies.get(&id) {
            for error in &mut result.errors {
                if let mesh_typeck::error::TypeError::UnknownInterface { name, cycle, .. } = error {
                    if let Some(&home) = skipped.get(name) {
                        *cycle = Some(mesh_typeck::error::InterfaceDependencyCycle {
                            module: project.graph.get(id).name.clone(),
                            interface_module: project.graph.get(home).name.clone(),
                        });
                    }
                }
            }
        }
        result.errors.extend(top_level_lets(parse));
        result.errors.extend(top_level_statements(parse));
        exports[idx] = Some(mesh_typeck::collect_exports(parse, &result));
        typeck[idx] = Some(result);
    }
    let typeck = typeck
        .into_iter()
        .map(|result| result.expect("the compilation order has every module"))
        .collect();
    CheckedProject { typeck, exports }
}

/// The `let`s outside every function, actor, service and closure.
fn top_level_lets(parse: &mesh_parser::Parse) -> Vec<mesh_typeck::error::TypeError> {
    parse
        .syntax()
        .descendants()
        .filter(|node| {
            node.kind() == SyntaxKind::LET_BINDING
                && !node.ancestors().any(|ancestor| {
                    matches!(
                        ancestor.kind(),
                        SyntaxKind::FN_DEF
                            | SyntaxKind::ACTOR_DEF
                            | SyntaxKind::SERVICE_DEF
                            | SyntaxKind::SUPERVISOR_DEF
                            | SyntaxKind::IMPL_DEF
                            | SyntaxKind::INTERFACE_DEF
                            | SyntaxKind::CLOSURE_EXPR
                            | SyntaxKind::TRAILING_CLOSURE
                    )
                })
        })
        .map(|let_| mesh_typeck::error::TypeError::TopLevelLet {
            name: let_
                .children()
                .find(|child| child.kind() == SyntaxKind::NAME)
                .map_or_else(|| "_".to_string(), |name| name.text().to_string()),
            span: let_.text_range(),
        })
        .collect()
}

/// The expressions at the top level of a file or of a `module` body, which
/// nothing runs: a program runs `main` and what it calls.
fn top_level_statements(parse: &mesh_parser::Parse) -> Vec<mesh_typeck::error::TypeError> {
    parse
        .syntax()
        .descendants()
        .filter(|node| {
            node.parent().is_some_and(|parent| {
                parent.kind() == SyntaxKind::SOURCE_FILE
                    || parent.kind() == SyntaxKind::BLOCK
                        && parent
                            .parent()
                            .is_some_and(|module| module.kind() == SyntaxKind::MODULE_DEF)
            }) && mesh_parser::ast::expr::Expr::cast(node.clone()).is_some()
        })
        .map(
            |statement| mesh_typeck::error::TypeError::TopLevelStatement {
                span: statement.text_range(),
            },
        )
        .collect()
}

/// A module's import context: the exports of the modules it imports, and the
/// interfaces and implementations of every module checked before it (those
/// are visible everywhere).
pub fn build_import_context(
    graph: &ModuleGraph,
    all_exports: &[Option<mesh_typeck::ExportedSymbols>],
    parse: &mesh_parser::Parse,
) -> mesh_typeck::ImportContext {
    let mut ctx = mesh_typeck::ImportContext::empty();
    // Do not suggest importing the internal entry module name.
    ctx.project_modules = graph
        .modules
        .iter()
        .map(|module| module.name.clone())
        .filter(|name| name != "Main")
        .collect();
    for exports in all_exports.iter().flatten() {
        ctx.all_trait_defs
            .extend(exports.trait_defs.iter().cloned());
        ctx.all_trait_impls
            .extend(exports.trait_impls.iter().cloned());
    }
    for module_name in extract_imports(&parse.tree()) {
        // A module not in the graph is reported by the type checker.
        let Some(Some(exports)) = graph
            .resolve(&module_name)
            .filter(|&dep_id| !is_unnamed_main(graph.get(dep_id)))
            .and_then(|dep_id| all_exports.get(dep_id.0 as usize))
        else {
            continue;
        };
        ctx.module_exports.insert(
            module_name.clone(),
            mesh_typeck::ModuleExports::new(module_name, exports),
        );
    }
    for path in whole_module_imports(parse).filter(|path| ctx.module_exports.contains_key(path)) {
        let qualifier = path.rsplit('.').next().unwrap_or(&path).to_string();
        ctx.module_qualifiers.insert(qualifier, path);
    }
    ctx
}

fn whole_module_imports(parse: &mesh_parser::Parse) -> impl Iterator<Item = String> {
    parse
        .tree()
        .items()
        .filter_map(|item| match item {
            Item::ImportDecl(decl) => decl.module_path(),
            _ => None,
        })
        .map(|path| path.segments().join("."))
        .collect::<Vec<_>>()
        .into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_files_name_their_modules() {
        assert_eq!(
            project_module_name(Path::new(""), Path::new("main.mpl")),
            Ok("Main".to_string())
        );
        assert_eq!(
            project_module_name(Path::new(""), Path::new("api/user_store.mpl")),
            Ok("Api.UserStore".to_string())
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;
            let not_utf8 = Path::new(std::ffi::OsStr::from_bytes(b"api/\xff.mpl"));
            assert!(project_module_name(Path::new(""), not_utf8)
                .unwrap_err()
                .message()
                .starts_with("Cannot determine module name for 'api/"));
        }
    }
    use std::fs;

    fn build_project_with_entrypoint(root: &Path, entry: &Path) -> Result<ProjectData, Diagnostic> {
        super::build_project(root, entry, &[], false, &read_file)
    }

    fn build_project(root: &Path) -> Result<ProjectData, Diagnostic> {
        build_project_with_entrypoint(root, Path::new(DEFAULT_ENTRYPOINT))
    }

    fn build_module_graph(root: &Path) -> Result<(ModuleGraph, Vec<ModuleId>), Diagnostic> {
        let project = build_project(root)?;
        Ok((project.graph, project.compilation_order))
    }

    #[test]
    fn test_to_pascal_case() {
        assert_eq!(to_pascal_case("vector"), "Vector");
        assert_eq!(to_pascal_case("linear_algebra"), "LinearAlgebra");
        assert_eq!(to_pascal_case("a"), "A");
        assert_eq!(to_pascal_case("already_long_name"), "AlreadyLongName");
    }

    #[test]
    fn test_path_to_module_name_simple() {
        let path = Path::new("utils.mpl");
        assert_eq!(path_to_module_name(path), Some("Utils".to_string()));
    }

    #[test]
    fn test_path_to_module_name_nested() {
        let path = Path::new("math/vector.mpl");
        assert_eq!(path_to_module_name(path), Some("Math.Vector".to_string()));
    }

    #[test]
    fn test_path_to_module_name_snake_case() {
        let path = Path::new("math/linear_algebra.mpl");
        assert_eq!(
            path_to_module_name(path),
            Some("Math.LinearAlgebra".to_string())
        );
    }

    #[test]
    fn test_path_to_module_name_deeply_nested() {
        let path = Path::new("a/b/c/d.mpl");
        assert_eq!(path_to_module_name(path), Some("A.B.C.D".to_string()));
    }

    #[test]
    fn test_path_to_module_name_main() {
        let path = Path::new("main.mpl");
        assert_eq!(path_to_module_name(path), None);
    }

    #[test]
    fn test_discover_mesh_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // Create test files
        fs::write(root.join("main.mpl"), "").unwrap();
        fs::create_dir_all(root.join("math")).unwrap();
        fs::write(root.join("math/vector.mpl"), "").unwrap();
        fs::write(root.join("utils.mpl"), "").unwrap();
        fs::write(root.join("utils.test-support.mpl"), "").unwrap();
        fs::create_dir_all(root.join("tests/fixtures")).unwrap();
        fs::write(root.join("tests/support.mpl"), "").unwrap();
        fs::write(root.join("tests/fixtures/account.mpl"), "").unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join(".hidden/secret.mpl"), "").unwrap();

        let files = discover_mesh_files(root).unwrap();
        let file_strs: Vec<&str> = files.iter().map(|p| p.to_str().unwrap()).collect();

        assert_eq!(file_strs, vec!["main.mpl", "math/vector.mpl", "utils.mpl"]);

        let test_files = discover_mesh_files_with_test_helpers(root, true).unwrap();
        let test_file_strs: Vec<&str> = test_files
            .iter()
            .map(|path| path.to_str().unwrap())
            .collect();
        assert_eq!(
            test_file_strs,
            vec![
                "main.mpl",
                "math/vector.mpl",
                "tests/fixtures/account.mpl",
                "tests/support.mpl",
                "utils.mpl",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_discover_mesh_files_rejects_visible_symlink_aliases() {
        use std::os::unix::fs::symlink;

        for target_name in ["tests", "outside"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("project");
            fs::create_dir(&root).unwrap();
            fs::write(root.join("main.mpl"), "").unwrap();
            fs::create_dir(root.join("tests")).unwrap();
            fs::write(root.join("tests/support.mpl"), "").unwrap();
            fs::create_dir(tmp.path().join("outside")).unwrap();
            fs::write(tmp.path().join("outside/support.mpl"), "").unwrap();
            let target = if target_name == "tests" {
                root.join("tests")
            } else {
                tmp.path().join("outside")
            };
            let alias = root.join(format!("{target_name}_alias"));
            symlink(target, &alias).unwrap();

            let error = discover_mesh_files(&root).unwrap_err();
            assert_eq!(error.code().id(), "M0202");
            assert!(
                error.message().contains("symbolic link")
                    && error
                        .message()
                        .contains(alias.file_name().unwrap().to_str().unwrap()),
                "unexpected error: {error:?}"
            );
        }
    }

    #[test]
    fn test_discover_installed_package_roots_scoped_and_flat() {
        let tmp = tempfile::tempdir().unwrap();
        let packages_dir = tmp.path().join(".mesh/packages");

        fs::create_dir_all(packages_dir.join("acme/greeter@1.0.0")).unwrap();
        fs::write(
            packages_dir.join("acme/greeter@1.0.0/mesh.toml"),
            "[package]\nname = \"acme/greeter\"\nversion = \"1.0.0\"\n\n[dependencies]\n",
        )
        .unwrap();
        fs::write(packages_dir.join("acme/greeter@1.0.0/main.mpl"), "").unwrap();

        fs::create_dir_all(packages_dir.join("flat@1.0.0")).unwrap();
        fs::write(
            packages_dir.join("flat@1.0.0/mesh.toml"),
            "[package]\nname = \"flat\"\nversion = \"1.0.0\"\n\n[dependencies]\n",
        )
        .unwrap();

        fs::create_dir_all(packages_dir.join("owner-only")).unwrap();
        fs::write(packages_dir.join("owner-only/main.mpl"), "").unwrap();

        fs::create_dir_all(packages_dir.join(".hidden/ignored@1.0.0")).unwrap();
        fs::write(
            packages_dir.join(".hidden/ignored@1.0.0/mesh.toml"),
            "[package]\nname = \"ignored\"\nversion = \"1.0.0\"\n\n[dependencies]\n",
        )
        .unwrap();

        let roots = discover_installed_package_roots(&packages_dir).unwrap();
        let relative_roots: Vec<String> = roots
            .iter()
            .map(|path| {
                path.strip_prefix(&packages_dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();

        assert_eq!(relative_roots, vec!["acme/greeter@1.0.0", "flat@1.0.0"]);
    }

    #[test]
    fn direct_path_context_authority_tracks_discovered_manifest_edges_and_file_modules() {
        let tmp = tempfile::tempdir().unwrap();
        let write_package = |relative: &str, name: &str, dependencies: &str, file: &str| {
            let root = tmp.path().join(relative);
            fs::create_dir_all(&root).unwrap();
            fs::write(
                root.join("mesh.toml"),
                format!(
                "[package]\nname = \"{name}\"\nversion = \"1.2.3\"\n[dependencies]\n{dependencies}"
            ),
            )
            .unwrap();
            fs::write(root.join(file), "pub fn marker() -> Int = 1\n").unwrap();
            root
        };
        let dep = write_package("record", "bind-record", "", "record_json.mpl");
        let _parser = write_package(
            "parser",
            "bind-parser",
            "bind-record = { path = \"../record\" }\n",
            "parser.mpl",
        );
        let app = write_package(
            "app",
            "fixture",
            "bind-parser = { path = \"../parser\" }\nbind-record = { path = \"../record\" }\n",
            "target.mpl",
        );
        let load = || load_modules(&app, None, &[], false, &read_file).unwrap();
        let mut project = load();
        let id = project.graph.resolve("RecordJson").unwrap();
        let owner = project.direct_path_context_owner(id).unwrap();
        assert_eq!(owner.root, dep.canonicalize().unwrap());
        assert_eq!(owner.parent_package, "fixture");
        assert_eq!(owner.parent_version, "1.2.3");
        assert_eq!(owner.dependency_key, "bind-record");
        assert_eq!(owner.declared_path, "../record");
        assert_eq!(owner.package, "bind-record");
        assert_eq!(owner.version, "1.2.3");
        assert_eq!(owner.module, "RecordJson");
        assert_eq!(owner.relative_source, PathBuf::from("record_json.mpl"));
        // The directly declared edge was found after DFS had already
        // loaded record via parser. Do not lose that direct authority.
        assert!(project
            .direct_path_context_owner(project.graph.resolve("Parser").unwrap())
            .is_some());
        assert!(project
            .direct_path_context_owner(project.graph.resolve("Target").unwrap())
            .is_none());

        project.graph.modules[id.0 as usize].dependency_root = Some(tmp.path().join("wrong"));
        assert!(project.direct_path_context_owner(id).is_none());
        let mut project = load();
        let id = project.graph.resolve("RecordJson").unwrap();
        project.graph.modules[id.0 as usize].path = dep.join("different.mpl");
        assert!(project.direct_path_context_owner(id).is_none());

        // A transitive-only package is checked, but not direct authority.
        write_package(
            "app",
            "fixture",
            "bind-parser = { path = \"../parser\" }\n",
            "target.mpl",
        );
        let project = load();
        let id = project.graph.resolve("RecordJson").unwrap();
        assert!(project.direct_path_context_owner(id).is_none());

        // The actual declared edge key must agree with its loaded manifest.
        write_package(
            "app",
            "fixture",
            "alias = { path = \"../record\" }\n",
            "target.mpl",
        );
        let project = load();
        assert!(project
            .direct_path_context_owner(project.graph.resolve("RecordJson").unwrap())
            .is_none());

        // Two direct edges to one root are also ambiguous.
        write_package(
            "app",
            "fixture",
            "alias = { path = \"../record\" }\nbind-record = { path = \"../record\" }\n",
            "target.mpl",
        );
        let project = load();
        assert!(project
            .direct_path_context_owner(project.graph.resolve("RecordJson").unwrap())
            .is_none());

        // An installed package may load normally, but it cannot mint
        // direct-path contextual authority, or hide an ambiguous identity.
        write_package(
            "app/.mesh/packages/installed",
            "bind-record",
            "",
            "installed.mpl",
        );
        write_package(
            "app",
            "fixture",
            "bind-record = { path = \"../record\" }\n",
            "target.mpl",
        );
        let project = load();
        for name in ["RecordJson", "Installed"] {
            assert!(project
                .direct_path_context_owner(project.graph.resolve(name).unwrap())
                .is_none());
        }
        write_package("app", "fixture", "", "target.mpl");
        let project = load();
        assert!(project
            .direct_path_context_owner(project.graph.resolve("Installed").unwrap())
            .is_none());
    }

    #[test]
    fn direct_path_context_authority_refuses_same_canonical_installed_root() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().canonicalize().unwrap();
        let packages_dir = app.join(".mesh/packages");
        let data = packages_dir.join("data@1.0.0");
        fs::create_dir_all(&data).unwrap();
        fs::write(
            app.join("mesh.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndata = { path = \".mesh/packages/data@1.0.0\" }\n",
        ).unwrap();
        fs::write(
            data.join("mesh.toml"),
            "[package]\nname = \"data\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        fs::write(
            data.join("data.mpl"),
            "pub struct Value do\n  item :: Int\nend\n",
        )
        .unwrap();
        fs::write(
            app.join("target.mpl"),
            "from Data import Value\npub fn keep(value :: Value) -> Value = value\n",
        )
        .unwrap();

        // This is one ordinary module at the exact same root, discovered
        // by both paths, not a duplicate package name at different roots.
        let canonical = data.canonicalize().unwrap();
        let declared = crate::manifest::discover_source_dependencies(&app).unwrap();
        assert!(declared.packages.contains_key(&canonical));
        assert!(matches!(
            declared.direct_edges[&canonical].as_slice(),
            [Some(_)]
        ));
        let installed = discover_installed_package_roots(&packages_dir).unwrap();
        assert_eq!(installed, vec![canonical.clone()]);
        let project = load_modules(&app, None, &[], false, &read_file).unwrap();
        let owner = project.graph.resolve("Data").unwrap();
        assert_eq!(
            project.graph.get(owner).dependency_root.as_ref(),
            Some(&canonical)
        );
        assert_eq!(
            project
                .graph
                .modules
                .iter()
                .filter(|module| module.name == "Data")
                .count(),
            1
        );
        let checked = check_project(&project, false);
        assert!(checked.typeck.iter().all(|result| result.errors.is_empty()));
        assert!(project.direct_path_context_owner(owner).is_none());
    }

    #[test]
    fn test_build_project_discovers_scoped_installed_package_modules() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let package_root = root.join(".mesh/packages/acme/greeter@1.0.0");

        fs::write(
            root.join("main.mpl"),
            "from Support.Message import message\n\nfn main() do\n  println(message())\nend\n",
        )
        .unwrap();
        fs::create_dir_all(package_root.join("support")).unwrap();
        fs::write(
            package_root.join("mesh.toml"),
            "[package]\nname = \"acme/greeter\"\nversion = \"1.0.0\"\n\n[dependencies]\n",
        )
        .unwrap();
        fs::write(package_root.join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();
        fs::write(
            package_root.join("support/message.mpl"),
            "fn message() -> String do\n  \"hello from package\"\nend\n",
        )
        .unwrap();

        let project = build_project(root).unwrap();

        assert!(project.graph.resolve("Support.Message").is_some());
        assert!(project
            .graph
            .resolve("Greeter@1.0.0.Support.Message")
            .is_none());
    }

    #[test]
    fn test_build_project_discovers_path_dependency_modules() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let dependency = tmp.path().join("shared");

        fs::create_dir_all(root.clone()).unwrap();
        fs::create_dir_all(dependency.join("support")).unwrap();
        fs::write(
            root.join("mesh.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nshared = { path = \"../shared\" }\n",
        )
        .unwrap();
        fs::write(
            root.join("main.mpl"),
            "from Support.Message import message\n\nfn main() do\n  println(message())\nend\n",
        )
        .unwrap();
        fs::write(
            dependency.join("mesh.toml"),
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            dependency.join("support/message.mpl"),
            "pub fn message() -> String do\n  \"hello from path dependency\"\nend\n",
        )
        .unwrap();

        let project = build_project(&root).unwrap();

        assert!(project.graph.resolve("Support.Message").is_some());
    }

    #[test]
    fn test_build_project_discovers_git_dependency_checkouts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("mesh.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nshared = { git = \"https://example.invalid/shared.git\", tag = \"v1\" }\n",
        )
        .unwrap();
        fs::write(
            root.join("main.mpl"),
            "from Support.Message import message\n\nfn main() do\n  println(message())\nend\n",
        )
        .unwrap();

        let error = build_project(&root)
            .err()
            .expect("unfetched git dependency");
        assert!(error.repair().contains("Run `meshc deps`"), "{error:?}");

        let checkout = root.join(".mesh/deps/shared");
        fs::create_dir_all(checkout.join("support")).unwrap();
        fs::write(
            checkout.join("mesh.toml"),
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            checkout.join("support/message.mpl"),
            "pub fn message() -> String do\n  \"hello from git dependency\"\nend\n",
        )
        .unwrap();

        let project = build_project(&root).unwrap();
        assert!(project.graph.resolve("Support.Message").is_some());
    }

    // ── Import extraction tests ─────────────────────────────────────────

    #[test]
    fn test_extract_imports_both_forms() {
        let source = r#"
import Foo.Bar
from Baz.Qux import { name1, name2 }
"#;
        let parse = mesh_parser::parse(source);
        let tree = parse.tree();
        let imports = extract_imports(&tree);
        assert_eq!(imports, vec!["Foo.Bar".to_string(), "Baz.Qux".to_string()]);
    }

    // ── build_module_graph integration tests ────────────────────────────

    #[test]
    fn test_build_module_graph_simple() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "import Utils\n").unwrap();
        fs::write(root.join("utils.mpl"), "fn helper() do\n  1\nend\n").unwrap();

        let (graph, order) = build_module_graph(root).unwrap();
        assert_eq!(graph.module_count(), 2);

        let names: Vec<&str> = order
            .iter()
            .map(|id| graph.get(*id).name.as_str())
            .collect();
        assert_eq!(names, vec!["Utils", "Main"]);
    }

    #[test]
    fn root_main_is_not_an_import_target() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (main, import) in [
            (
                "pub fn value() -> Int = 5\nfn main() do nil end\n",
                "import Main",
            ),
            (
                "pub fn value() -> Int = 5\nfn main() do nil end\n",
                "from Main import value",
            ),
            ("import Utils\nfn main() do nil end\n", "import Main"),
        ] {
            fs::write(root.join("main.mpl"), main).unwrap();
            fs::write(root.join("utils.mpl"), format!("{import}\n")).unwrap();
            let (graph, _) = build_module_graph(root).unwrap();
            let util = graph.resolve("Utils").unwrap();
            assert!(graph.get(util).dependencies.is_empty());
            let frontend = crate::frontend::check(
                crate::frontend::Target::Project { root },
                &crate::frontend::CheckOptions::cli(),
            );
            let [diagnostic] = frontend.diagnostics.as_slice() else {
                panic!("{:?}", frontend.diagnostics);
            };
            assert_eq!(diagnostic.code().id(), "E0031", "{diagnostic:?}");
            assert_eq!(diagnostic.file().unwrap().path(), root.join("utils.mpl"));
            assert_eq!(diagnostic.line(), Some(1));
        }
    }

    #[test]
    fn main_in_an_ordinary_module_path_is_importable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("lib")).unwrap();
        fs::create_dir(root.join("main")).unwrap();
        fs::write(root.join("lib/main.mpl"), "pub fn value() -> Int = 5\n").unwrap();
        fs::write(root.join("main/helpers.mpl"), "pub fn other() -> Int = 7\n").unwrap();
        fs::write(
            root.join("main.mpl"),
            "import Lib.Main\nfrom Main.Helpers import other\nfn main() do println(\"#{Main.value() + other()}\") end\n",
        ).unwrap();
        let project = build_project(root).unwrap();
        let main = project.graph.resolve("Main").unwrap();
        assert!(project.graph.get(main).is_entry);
        assert_eq!(project.graph.get(main).dependencies.len(), 2);
        let checked = check_project(&project, false);
        assert!(checked.typeck.iter().all(|result| result.errors.is_empty()));
    }

    #[test]
    fn named_custom_entry_remains_importable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("app.mpl"),
            "pub fn answer() -> Int = 12\nfn main() do nil end\n",
        )
        .unwrap();
        fs::write(
            root.join("util.mpl"),
            "from App import answer\npub fn wrap() -> Int = answer()\n",
        )
        .unwrap();
        let project = build_project_with_entrypoint(root, Path::new("app.mpl")).unwrap();
        let checked = check_project(&project, false);
        assert!(checked.typeck.iter().all(|result| result.errors.is_empty()));
    }

    #[test]
    fn test_build_module_graph_cycle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let imports = [
            ("a.mpl", "\nimport B"),
            ("b.mpl", "\nfrom C import c"),
            ("c.mpl", "\nimport A"),
        ];
        fs::write(root.join("main.mpl"), "import A\n").unwrap();
        for (path, import) in imports {
            fs::write(root.join(path), format!("{import}\n")).unwrap();
        }

        let diagnostic = build_module_graph(root).unwrap_err();
        assert_eq!(diagnostic.code().id(), "M0201");
        assert!(diagnostic.message().contains("A -> B -> C -> A"));
        let primary = diagnostic.file().unwrap();
        assert_eq!(primary.path(), root.join("a.mpl"));
        assert_eq!(diagnostic.line(), Some(2));
        assert_eq!(diagnostic.labels().len(), imports.len());
        for (label, (path, import)) in diagnostic.labels().iter().zip(imports) {
            let file = label.file().unwrap_or(primary);
            assert_eq!(file.path(), root.join(path));
            let span = label.span();
            assert_eq!(
                &file.text().unwrap()[span.start as usize..span.end as usize],
                import.trim()
            );
        }
    }

    #[test]
    fn whole_imports_with_equal_module_path_suffixes_are_ambiguous() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("billing")).unwrap();
        fs::create_dir(root.join("support")).unwrap();
        fs::write(
            root.join("billing/policy.mpl"),
            "fn helper() -> Int = 10\npub fn invoice() -> Int = helper() + 1\npub fn rebate() -> Int = 2\n",
        )
        .unwrap();
        fs::write(
            root.join("support/policy.mpl"),
            "fn helper() -> Int = 20\npub fn escalate() -> Int = helper() + 3\n",
        )
        .unwrap();
        fs::write(
            root.join("main.mpl"),
            "import Billing.Policy\nimport Support.Policy\nfn main() do nil end\n",
        )
        .unwrap();

        let diagnostic = build_module_graph(root).unwrap_err();
        assert_eq!(diagnostic.code().id(), "M0202");
        assert!(diagnostic
            .message()
            .contains("Ambiguous module qualifier `Policy`"));
        assert!(diagnostic.message().contains("`Billing.Policy`"));
        assert!(diagnostic.message().contains("`Support.Policy`"));
        assert_eq!(diagnostic.file().unwrap().path(), root.join("main.mpl"));
    }

    #[test]
    fn test_build_module_graph_diamond() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "import A\nimport B\n").unwrap();
        fs::write(root.join("a.mpl"), "import C\n").unwrap();
        fs::write(root.join("b.mpl"), "import C\n").unwrap();
        fs::write(root.join("c.mpl"), "fn base() do\n  1\nend\n").unwrap();

        let (graph, order) = build_module_graph(root).unwrap();
        let names: Vec<&str> = order
            .iter()
            .map(|id| graph.get(*id).name.as_str())
            .collect();

        // C first (no deps), then A and B (alphabetical), then Main last.
        assert_eq!(names, vec!["C", "A", "B", "Main"]);
    }

    #[test]
    fn test_build_module_graph_unknown_import_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "import NonExistent\nimport IO\n").unwrap();

        let (graph, order) = build_module_graph(root).unwrap();
        assert_eq!(graph.module_count(), 1);

        let names: Vec<&str> = order
            .iter()
            .map(|id| graph.get(*id).name.as_str())
            .collect();
        assert_eq!(names, vec!["Main"]);
    }

    #[test]
    fn test_build_module_graph_self_import() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "fn main() do\n  1\nend\n").unwrap();
        fs::write(root.join("utils.mpl"), "import Utils\n").unwrap();

        let result = build_module_graph(root);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.message().contains("cannot import itself"),
            "Expected self-import error, got: {:?}",
            err
        );
    }

    // ── build_project tests ──────────────────────────────────────────────

    /// Each module is checked with the exports of those it imports, and a
    /// `let` outside every function is an error, named when it has a name.
    #[test]
    fn a_project_is_checked_module_by_module() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("geo.mpl"),
            "pub fn area(r :: Int) -> Int do\n  r * r\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("main.mpl"),
            "import Geo\nimport Missing\n\nlet limit = 3\nlet (a, b) = (1, 2)\n\nfn main() do\n  let inner = Geo.area(2)\n  println(\"#{inner}\")\nend\n",
        )
        .unwrap();
        let project = build_project(root).unwrap();
        let checked = check_project(&project, false);

        let main = project.graph.resolve("Main").unwrap().0 as usize;
        let geo = project.graph.resolve("Geo").unwrap().0 as usize;
        assert!(checked.exports[geo]
            .as_ref()
            .unwrap()
            .functions
            .contains_key("area"));
        let top_level: Vec<&str> = checked.typeck[main]
            .errors
            .iter()
            .filter_map(|error| match error {
                mesh_typeck::error::TypeError::TopLevelLet { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(top_level, ["limit", "_"]);

        let context = build_import_context(
            &project.graph,
            &checked.exports,
            &project.module_parses[main],
        );
        assert!(context.module_exports.contains_key("Geo"));
        assert!(!context.module_exports.contains_key("Missing"));
        assert!(context.project_modules.iter().any(|name| name == "Geo"));
        assert!(!context.project_modules.iter().any(|name| name == "Main"));
    }

    #[test]
    fn module_names_come_from_the_path() {
        assert_eq!(to_pascal_case("my__cool_"), "MyCool");
        assert_eq!(
            path_to_module_name(Path::new("./net/http_client.mpl")).as_deref(),
            Some("Net.HttpClient")
        );
        assert_eq!(
            path_to_module_name(Path::new("lib/main.mpl")).as_deref(),
            Some("Lib.Main")
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let dir = std::ffi::OsStr::from_bytes(b"\xff");
            assert_eq!(path_to_module_name(&Path::new(dir).join("x.mpl")), None);
        }
    }

    #[test]
    fn an_entrypoint_outside_the_project_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        for entry in ["../main.mpl", "/main.mpl"] {
            let error = build_project_with_entrypoint(tmp.path(), Path::new(entry))
                .err()
                .unwrap();
            assert!(
                error.message().contains("must stay within project"),
                "{entry}: {error:?}"
            );
        }
    }

    /// A native binding is a module of its own, unless it is a file of the
    /// project already; one named like another file's module is refused.
    #[test]
    fn native_bindings_join_the_project_once() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        fs::create_dir_all(root.join("bindings")).unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  1\nend\n").unwrap();
        fs::write(
            root.join("bindings/own.mpl"),
            "pub fn own() -> Int do\n  1\nend\n",
        )
        .unwrap();
        let dependency = tmp.path().join("dep");
        fs::create_dir_all(dependency.join("bindings")).unwrap();
        fs::write(
            dependency.join("bindings/own.mpl"),
            "pub fn other() -> Int do\n  2\nend\n",
        )
        .unwrap();
        fs::write(
            dependency.join("bindings/extra.mpl"),
            "pub fn extra() -> Int do\n  3\nend\n",
        )
        .unwrap();
        let binding = |package_root: &Path, relative: &str| ResolvedNativeBinding {
            package_root: package_root.to_path_buf(),
            package: "p".to_string(),
            path: package_root.join(relative),
            relative_path: PathBuf::from(relative),
        };
        let build = |bindings: &[ResolvedNativeBinding]| {
            super::build_project(
                &root,
                Path::new(DEFAULT_ENTRYPOINT),
                bindings,
                false,
                &read_file,
            )
        };

        let project = build(&[
            binding(&root, "bindings/own.mpl"),
            binding(&dependency, "bindings/extra.mpl"),
        ])
        .unwrap();
        let names: Vec<&str> = project
            .graph
            .modules
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, ["Bindings.Own", "Main", "Bindings.Extra"]);

        let error = build(&[binding(&dependency, "bindings/own.mpl")])
            .err()
            .unwrap();
        assert!(
            error
                .message()
                .contains("Native binding module `Bindings.Own`"),
            "{error:?}"
        );
        // A binding at a package's root `main.mpl` names no module.
        fs::write(
            dependency.join("main.mpl"),
            "pub fn m() -> Int do\n  1\nend\n",
        )
        .unwrap();
        let error = build(&[binding(&dependency, "main.mpl")]).err().unwrap();
        assert!(
            error
                .message()
                .contains("Cannot determine native binding module name"),
            "{error:?}"
        );
    }

    #[test]
    fn a_module_block_named_like_a_file_module_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("geo.mpl"), "pub fn area() -> Int do\n  1\nend\n").unwrap();
        fs::write(
            root.join("main.mpl"),
            "module Geo do\nend\n\nfn main() do\n  1\nend\n",
        )
        .unwrap();
        let error = build_project(root).err().unwrap();
        assert!(
            error.message().contains("Module `Geo` declared in"),
            "{error:?}"
        );
    }

    #[test]
    fn a_private_module_block_is_not_imported_from_another_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("shapes.mpl"),
            "module Inner do\n  pub fn f() -> Int do\n    1\n  end\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("main.mpl"),
            "import Inner\n\nfn main() do\n  1\nend\n",
        )
        .unwrap();
        let error = build_project(root).err().unwrap();
        assert!(error.message().contains("is private to"), "{error:?}");
    }

    /// Using an interface adds a dependency on the module defining it,
    /// unless that module already depends on the user: a cycle would
    /// follow. An impl whose interface is unavailable explains the skipped edge.
    #[test]
    fn using_an_interface_adds_no_edge_that_would_close_a_cycle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("greeting.mpl"),
            "import Numbers\n\npub interface Greet do\n  fn greet(self) -> String\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("numbers.mpl"),
            "impl Greet for Int do\n  fn greet(self) -> String do\n    \"hi\"\n  end\nend\n",
        )
        .unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  1\nend\n").unwrap();
        let (graph, order) = build_module_graph(root).unwrap();
        let position = |name: &str| order.iter().position(|id| graph.get(*id).name == name);
        assert!(position("Numbers") < position("Greeting"));

        let project = build_project(root).unwrap();
        let id = project.graph.resolve("Numbers").unwrap().0 as usize;
        let checked = check_project(&project, false);
        let file = SourceFile::new(
            root.join("numbers.mpl"),
            project.module_sources[id].as_str(),
        );
        let diagnostics: Vec<_> = checked.typeck[id].diagnostics(&file).collect();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.code().id(), "E0071");
        assert_eq!(diagnostic.span(), Some(Span::new(5, 10)));
        assert!(
            diagnostic
                .message()
                .contains("implicit interface dependency"),
            "{diagnostic:?}"
        );
        assert!(diagnostic.message().contains("cycle"), "{diagnostic:?}");
        assert!(diagnostic.message().contains("Greeting"), "{diagnostic:?}");
        assert!(diagnostic.message().contains("Numbers"), "{diagnostic:?}");
    }

    #[test]
    fn interfaces_from_one_home_explain_the_transitive_reverse_dependency() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("greeting.mpl"),
            "import Intermediate\npub interface Greet do\n  fn greet(self) -> String\nend\npub interface Label do\n  fn label(self) -> String\nend\n",
        )
        .unwrap();
        fs::write(root.join("intermediate.mpl"), "import Numbers\n").unwrap();
        let numbers = "impl Greet for Int do\n  fn greet(self) -> String = \"hi\"\nend\nimpl Label for Int do\n  fn label(self) -> String = \"label\"\nend\n";
        fs::write(root.join("numbers.mpl"), numbers).unwrap();
        fs::write(root.join("main.mpl"), "fn main() do nil end\n").unwrap();
        let project = build_project(root).unwrap();
        let checked = check_project(&project, false);
        let id = project.graph.resolve("Numbers").unwrap().0 as usize;
        let file = SourceFile::new(root.join("numbers.mpl"), numbers);
        let diagnostics: Vec<_> = checked.typeck[id].diagnostics(&file).collect();
        assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
        for name in ["Greet", "Label"] {
            let diagnostic = diagnostics
                .iter()
                .find(|diagnostic| diagnostic.message().contains(&format!("`{name}`")))
                .unwrap();
            assert_eq!(diagnostic.code().id(), "E0071");
            let span = diagnostic.span().unwrap();
            assert_eq!(&numbers[span.start as usize..span.end as usize], name);
            assert!(
                diagnostic
                    .message()
                    .contains("implicit interface dependency would create a cycle"),
                "{diagnostic:?}"
            );
            assert!(diagnostic.message().contains("Greeting"), "{diagnostic:?}");
            assert!(diagnostic.message().contains("Numbers"), "{diagnostic:?}");
        }
    }

    #[test]
    fn mutually_used_interfaces_diagnose_only_the_unavailable_interface() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("alpha.mpl"),
            "pub interface First do\n  fn first(self) -> String\nend\nimpl Second for Int do\n  fn second(self) -> String = \"two\"\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("beta.mpl"),
            "pub interface Second do\n  fn second(self) -> String\nend\nimpl First for Int do\n  fn first(self) -> String = \"one\"\nend\n",
        )
        .unwrap();
        fs::write(root.join("main.mpl"), "fn main() do nil end\n").unwrap();
        let project = build_project(root).unwrap();
        let checked = check_project(&project, false);
        let errors: Vec<_> = checked
            .typeck
            .iter()
            .flat_map(|result| &result.errors)
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let mesh_typeck::error::TypeError::UnknownInterface {
            name,
            cycle: Some(cycle),
            ..
        } = errors[0]
        else {
            panic!("expected an unavailable interface due to a cycle: {errors:?}");
        };
        // Either edge may be chosen by the existing ordering; only the
        // skipped edge should be diagnosed, not an explicit import cycle.
        assert!(
            (name == "First" && cycle.module == "Beta" && cycle.interface_module == "Alpha")
                || (name == "Second"
                    && cycle.module == "Alpha"
                    && cycle.interface_module == "Beta"),
            "{errors:?}"
        );
    }

    #[test]
    fn using_an_interface_orders_its_module_first() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("zeta.mpl"),
            "pub interface Greet do\n  fn greet(self) -> String\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("alpha.mpl"),
            "impl Greet for Int do\n  fn greet(self) -> String do\n    \"hi\"\n  end\nend\n",
        )
        .unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  1\nend\n").unwrap();
        let (graph, order) = build_module_graph(root).unwrap();
        let position = |name: &str| order.iter().position(|id| graph.get(*id).name == name);
        // Discovered after `Alpha`, `Zeta` comes first only through the edge.
        assert!(position("Zeta") < position("Alpha"));
    }

    #[test]
    fn test_build_project_simple() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(
            root.join("main.mpl"),
            "import Utils\nfn main() do\n  1\nend\n",
        )
        .unwrap();
        fs::write(root.join("utils.mpl"), "fn helper() do\n  1\nend\n").unwrap();

        let project = build_project(root).unwrap();

        // Graph has 2 modules
        assert_eq!(project.graph.module_count(), 2);

        // Sources and parses are indexed in parallel
        assert_eq!(project.module_sources.len(), 2);
        assert_eq!(project.module_parses.len(), 2);

        // Compilation order: Utils before Main (Main imports Utils)
        let names: Vec<&str> = project
            .compilation_order
            .iter()
            .map(|id| project.graph.get(*id).name.as_str())
            .collect();
        assert_eq!(names, vec!["Utils", "Main"]);

        // Parse results have no errors
        for parse in &project.module_parses {
            assert!(parse.errors().is_empty(), "Expected no parse errors");
        }

        // Sources contain expected text
        let main_id = project.graph.resolve("Main").unwrap();
        let utils_id = project.graph.resolve("Utils").unwrap();
        assert!(project.module_sources[main_id.0 as usize].contains("import Utils"));
        assert!(project.module_sources[utils_id.0 as usize].contains("fn helper()"));
    }

    #[test]
    fn test_build_project_with_entrypoint_override_marks_non_root_entry_without_renaming() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();
        fs::write(
            root.join("lib/start.mpl"),
            "from Lib.Support import answer\n\nfn main() do\n  answer()\nend\n",
        )
        .unwrap();
        fs::write(
            root.join("lib/support.mpl"),
            "pub fn answer() -> Int do\n  42\nend\n",
        )
        .unwrap();

        let project = build_project_with_entrypoint(root, Path::new("lib/start.mpl")).unwrap();

        let root_main = project
            .graph
            .resolve("Main")
            .expect("root main should still exist");
        let override_entry = project
            .graph
            .resolve("Lib.Start")
            .expect("override entry should keep its path-derived module name");
        let support = project
            .graph
            .resolve("Lib.Support")
            .expect("support module should be discovered");

        assert!(!project.graph.get(root_main).is_entry);
        assert!(project.graph.get(override_entry).is_entry);
        assert_eq!(
            project.graph.get(override_entry).path,
            PathBuf::from("lib/start.mpl")
        );
        assert_eq!(
            project.graph.get(support).path,
            PathBuf::from("lib/support.mpl")
        );
    }

    #[test]
    fn test_build_project_with_entrypoint_override_wins_when_both_entry_files_exist() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();
        fs::write(root.join("lib/start.mpl"), "fn main() do\n  1\nend\n").unwrap();

        let project = build_project_with_entrypoint(root, Path::new("lib/start.mpl")).unwrap();

        let entry_modules: Vec<&str> = project
            .graph
            .modules
            .iter()
            .filter(|module| module.is_entry)
            .map(|module| module.name.as_str())
            .collect();
        assert_eq!(entry_modules, vec!["Lib.Start"]);
    }

    #[test]
    fn test_build_project_with_entrypoint_missing_override_reports_resolved_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();

        let err = match build_project_with_entrypoint(root, Path::new("lib/start.mpl")) {
            Ok(project) => panic!(
                "expected missing override entrypoint to fail, discovered {} modules",
                project.graph.module_count()
            ),
            Err(err) => err,
        };

        assert!(
            err.message().contains("lib/start.mpl"),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn test_build_project_single_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "fn main() do\n  42\nend\n").unwrap();

        let project = build_project(root).unwrap();

        assert_eq!(project.graph.module_count(), 1);
        assert_eq!(project.module_sources.len(), 1);
        assert_eq!(project.module_parses.len(), 1);

        // Single entry in compilation order, marked as entry
        assert_eq!(project.compilation_order.len(), 1);
        let entry_id = project.compilation_order[0];
        assert!(project.graph.get(entry_id).is_entry);

        // Parse has no errors
        assert!(project.module_parses[0].errors().is_empty());
    }

    #[test]
    fn test_build_project_parse_error_retained() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        fs::write(root.join("main.mpl"), "fn main() do\n  1\nend\n").unwrap();
        fs::write(root.join("broken.mpl"), "fn incomplete(\n").unwrap();

        let project = build_project(root).unwrap();

        // build_project succeeds even with parse errors (that is build()'s job to check)
        assert_eq!(project.graph.module_count(), 2);

        let main_id = project.graph.resolve("Main").unwrap();
        let broken_id = project.graph.resolve("Broken").unwrap();

        // Broken module has parse errors
        assert!(
            !project.module_parses[broken_id.0 as usize]
                .errors()
                .is_empty(),
            "Expected parse errors in broken module"
        );

        // Main module has no parse errors
        assert!(
            project.module_parses[main_id.0 as usize]
                .errors()
                .is_empty(),
            "Expected no parse errors in main module"
        );
    }

    /// Installed packages that cannot be listed, and (where file names need
    /// not be UTF-8) a source file that names no module, are errors.
    #[cfg(unix)]
    #[test]
    fn unreadable_packages_and_unnameable_files_are_errors() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("main.mpl"), "fn main() do\nend\n").unwrap();
        let packages = tmp.path().join(".mesh/packages");
        std::fs::create_dir_all(packages.join("pkg@1.0.0")).unwrap();
        std::fs::set_permissions(&packages, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = std::fs::read_dir(&packages).is_ok();
        let result = build_project(tmp.path());
        std::fs::set_permissions(&packages, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Permissions do not bind a privileged user.
        if !listed {
            let error = result.err().expect("the packages cannot be listed");
            assert!(
                error
                    .message()
                    .contains("Failed to walk installed packages"),
                "{error:?}"
            );
        }

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            let name = std::ffi::OsStr::from_bytes(b"bad\xff.mpl");
            std::fs::write(tmp.path().join(name), "pub fn f() do\n  1\nend\n").unwrap();
            let error = build_project(tmp.path())
                .err()
                .expect("an unnameable module");
            assert!(
                error.message().contains("Cannot determine module name"),
                "{error:?}"
            );
        }
    }
}
