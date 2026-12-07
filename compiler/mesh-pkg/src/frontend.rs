//! The frontend every tool shares: load a project, parse and type-check its
//! modules, and run the checks that need the whole project. `meshc check`,
//! `meshc build`, `meshc test`, and the language server all call [`check`],
//! so an editor shows exactly what the compiler reports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use mesh_common::module_graph::ModuleId;
use mesh_common::span::Span;
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{Code, Diagnostic, Failed, Reporter, Severity, SourceFile};
use mesh_parser::ast::item::Item;
use mesh_parser::ast::AstNode;
use mesh_parser::syntax_kind::SyntaxKind;
use mesh_typeck::error::TypeError;

use crate::manifest::{
    plan_cluster_declarations, resolve_entrypoint, ClusteredDeclarationError,
    ClusteredExecutionMetadata, Manifest, DEFAULT_ENTRYPOINT,
};
use crate::native::ResolvedNativeBinding;
use crate::project::snapshot::{FrozenProject, FrozenTest};
use crate::project::{self, CheckedProject, DiscoveryError, ProjectData, RegisteredModules};

/// What to check.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// A project directory, or a lone `.mpl` file, as `meshc check` and
    /// `meshc build` take them.
    Project { root: &'a Path },
    /// Generated test sources in `root` use dependencies and native artifacts from `package`.
    StagedTest { root: &'a Path, package: &'a Path },
    /// A `*.test.mpl` file of the project at `root`: the program `meshc test`
    /// makes of it, in place of the project's entry, checked with the
    /// project's other modules and its test helpers.
    TestFile { root: &'a Path, test: &'a Path },
    /// A document outside any project, by the path it is known by (which
    /// need not exist) and its text.
    Source { path: &'a Path, text: &'a str },
}

/// Where source files are read from.
#[derive(Clone, Copy, Debug)]
pub enum Read<'a> {
    Disk,
    /// An editor's open documents, by canonical path, read in place of
    /// their saved files.
    Overlays(&'a HashMap<PathBuf, String>),
}

#[derive(Clone, Copy, Debug)]
pub struct CheckOptions<'a> {
    pub read: Read<'a>,
    /// Check with `meshc test`'s builtins, and load the helper modules
    /// under the project's `tests/`.
    pub test_builtins: bool,
    /// A project without an entrypoint is an error (a build needs one)
    /// rather than a library.
    pub require_entrypoint: bool,
}

impl CheckOptions<'static> {
    /// `meshc check`: files from disk, a project without an entrypoint is
    /// a library.
    pub fn cli() -> Self {
        CheckOptions {
            read: Read::Disk,
            test_builtins: false,
            require_entrypoint: false,
        }
    }
}

impl<'a> CheckOptions<'a> {
    /// An editor: as [`cli`](CheckOptions::cli), reading open documents as
    /// the editor holds them.
    pub fn editor(overlays: &'a HashMap<PathBuf, String>) -> Self {
        CheckOptions {
            read: Read::Overlays(overlays),
            ..CheckOptions::cli()
        }
    }

    fn read(&self, path: &Path) -> Result<String, Diagnostic> {
        if let Read::Overlays(overlays) = self.read {
            let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            if let Some(text) = overlays.get(&canonical) {
                return Ok(text.clone());
            }
        }
        project::read_file(path)
    }
}

/// Everything the frontend found, and the analysis it finished.
pub struct Frontend {
    /// Ordered by file, in the order its first module is compiled, then by
    /// span start. Diagnostics about no file come first.
    pub diagnostics: Vec<Diagnostic>,
    /// `None` when the project could not be loaded; an error says why.
    pub analysis: Option<Analysis>,
}

/// A loaded and type-checked project.
pub struct Analysis {
    pub manifest: Option<Manifest>,
    /// The original entry module's path, relative to the project root.
    pub entry: Option<PathBuf>,
    pub project: ProjectData,
    pub checked: CheckedProject,
    /// Each module's file, by module id. A `module` block shares its file's.
    pub files: Vec<SourceFile>,
    /// The `@cluster` functions. Empty when the project has errors.
    pub clustered_execution_plan: Vec<ClusteredExecutionMetadata>,
    /// A checked `.test.mpl` file as written, parsed. Its module is the
    /// program `meshc test` generates from it.
    pub test_file: Option<(mesh_parser::Parse, SourceFile)>,
    /// The generated test program's actual module id, even for an entryless
    /// library. The original entry path remains in `entry`.
    pub test_entry: Option<ModuleId>,
    /// Relocates diagnostics about the generated test entry to its written file.
    pub test_map: Option<mesh_diagnostics::SourceMap>,
}

impl Analysis {
    pub fn relocate_test_diagnostic(&self, diagnostic: Diagnostic) -> Diagnostic {
        match (&self.test_file, &self.test_map) {
            (Some((_, written)), Some(map)) => diagnostic.relocated(written.path(), written, map),
            _ => diagnostic,
        }
    }
}

impl Frontend {
    pub fn has_errors(&self) -> bool {
        has_errors(&self.diagnostics)
    }

    /// Each file whose own module parsed without errors, with that parse:
    /// what a linter reads. A `module` block is linted with its file, and a
    /// test file as written, not as the program generated from it.
    pub fn lintable(&self) -> impl Iterator<Item = (&mesh_parser::Parse, &SourceFile)> + '_ {
        self.analysis.iter().flat_map(|analysis| {
            let test_file = analysis
                .test_file
                .as_ref()
                .map(|(parse, file)| (parse, file));
            let mut seen: HashSet<&Path> = test_file.iter().map(|(_, file)| file.path()).collect();
            analysis
                .project
                .module_parses
                .iter()
                .zip(&analysis.files)
                .filter(move |(_, file)| seen.insert(file.path()))
                .chain(test_file)
                .filter(|(parse, _)| parse.ok())
        })
    }

    /// Adds diagnostics found outside the frontend, such as lint findings,
    /// in the order of the frontend's own.
    pub fn extend(&mut self, diagnostics: impl IntoIterator<Item = Diagnostic>) {
        self.diagnostics.extend(diagnostics);
        if let Some(analysis) = &self.analysis {
            sort(&mut self.diagnostics, &analysis.project, &analysis.files);
        }
    }

    /// Emits every diagnostic, and hands back the analysis when none was an
    /// error.
    pub fn report<W: Write>(self, reporter: &mut Reporter<W>) -> Result<Analysis, Failed> {
        reporter.emit_all(self.diagnostics)?;
        self.analysis.ok_or_else(|| {
            reporter.fail(Diagnostic::internal(
                "the project did not load, and no error says why",
            ))
        })
    }
}

/// Checks `target`. One policy holds for every caller:
/// - A module with a parse error, or importing one that has, is not
///   type-checked for diagnostics, so its parse errors are not followed by
///   errors they caused.
/// - The checks that compare modules (`E0102`, `E0103`, `CFG0001`) run only
///   when the modules they compare are free of errors.
pub fn check(target: Target<'_>, options: &CheckOptions<'_>) -> Frontend {
    let loaded = match target {
        Target::Project { root } => load(root, root, options, None),
        Target::StagedTest { root, package } => load(root, package, options, None),
        Target::TestFile { root, test } => load_test(root, test, options),
        Target::Source { path, text } => load_source(path, text),
    };
    match loaded {
        Ok(loaded) => analyze(loaded, options.test_builtins),
        Err(diagnostic) => load_failure(diagnostic),
    }
}

/// Two independent frontend programs derived from one frozen read set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrozenTarget {
    Original,
    SelectedTest,
}

/// Unsupported work is distinct from a compiler diagnostic and an editor stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrozenStage {
    TestNotCaptured,
    TestPreprocessing,
    ParseAndLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrozenCheckError {
    Stopped(WorkStopped),
    Deferred(FrozenStage),
}

impl From<WorkStopped> for FrozenCheckError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

/// Terminal outcome of the worker's original-entry file registration only.
/// Registration neither checks source syntax nor completes project preparation.
#[derive(Debug, PartialEq)]
pub enum WorkerOriginalRegistration {
    Registered,
    BlockedBySource(Diagnostic),
    DeferredUncontrolledWork,
    Stopped(WorkStopped),
}

/// Explicit registration-only worker policy. Unlike the offline frozen check,
/// this entry requires a controlled work allowance and cannot enter the parser,
/// graph linker, lock parser, or selected-test preprocessing.
pub fn register_frozen_worker_original(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> WorkerOriginalRegistration {
    if work.remaining_allowance().is_none() {
        return WorkerOriginalRegistration::DeferredUncontrolledWork;
    }
    if let Err(reason) = work.checkpoint() {
        return WorkerOriginalRegistration::Stopped(reason);
    }
    match register_frozen_modules(frozen, &frozen.modules()[frozen.root()], None, work) {
        Ok(_) => WorkerOriginalRegistration::Registered,
        Err(DiscoveryError::Rule(diagnostic)) => {
            WorkerOriginalRegistration::BlockedBySource(diagnostic)
        }
        Err(DiscoveryError::Stopped(reason)) => WorkerOriginalRegistration::Stopped(reason),
    }
}

/// Terminal diagnostics of the original ordinary frontend only. Neither a
/// successful frontend nor a source block completes project preparation.
#[derive(Debug, PartialEq)]
pub enum WorkerOriginalFrontend {
    Finished(Vec<Diagnostic>),
    BlockedBySource(Vec<Diagnostic>),
    DeferredUncontrolledWork,
    Stopped(WorkStopped),
}

/// Original-only diagnostic entry for an approved isolated worker. The caller
/// must own the process lifetime and enforce its deadline and cancellation:
/// parsing, graph linking and semantic analysis are not cooperative. The
/// controlled ledger accounts for the saved lock and original module inputs,
/// not compiler internals.
/// This diagnostic projection never stages tests or discovers project files.
pub fn check_frozen_worker_original(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> WorkerOriginalFrontend {
    let outcome = match analyze_frozen_worker_original(frozen, work) {
        Ok(frontend) if frontend.has_errors() => {
            WorkerOriginalFrontend::BlockedBySource(frontend.diagnostics)
        }
        Ok(frontend) => WorkerOriginalFrontend::Finished(frontend.diagnostics),
        Err(WorkerOriginalAnalysisError::DeferredUncontrolledWork) => {
            WorkerOriginalFrontend::DeferredUncontrolledWork
        }
        Err(WorkerOriginalAnalysisError::BlockedBySource(diagnostic)) => {
            WorkerOriginalFrontend::BlockedBySource(vec![diagnostic])
        }
        Err(WorkerOriginalAnalysisError::Stopped(reason)) => {
            WorkerOriginalFrontend::Stopped(reason)
        }
    };
    // A stop wins even over source diagnostics or an empty successful result.
    match work.checkpoint() {
        Ok(()) => outcome,
        Err(reason) => WorkerOriginalFrontend::Stopped(reason),
    }
}

#[derive(Debug, PartialEq)]
pub enum WorkerOriginalAnalysisError {
    DeferredUncontrolledWork,
    BlockedBySource(Diagnostic),
    Stopped(WorkStopped),
}

/// Retain the same original frontend analysis for private child-side source
/// preparation. Like the diagnostic projection, this needs an owned isolated
/// process lifetime; the controlled input ledger does not meter parser,
/// linker or type checker internals. No deeper editor phase is admitted here.
pub fn analyze_frozen_worker_original(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> Result<Frontend, WorkerOriginalAnalysisError> {
    if work.remaining_allowance().is_none() {
        return Err(WorkerOriginalAnalysisError::DeferredUncontrolledWork);
    }
    let result = match register_frozen_modules_with_lock(
        frozen,
        &frozen.modules()[frozen.root()],
        None,
        work,
    ) {
        Ok(registered) => {
            finish_frozen_frontend(frozen, registered, None, work).map_err(DiscoveryError::Stopped)
        }
        Err(error) => Err(error),
    };
    work.checkpoint()
        .map_err(WorkerOriginalAnalysisError::Stopped)?;
    match result {
        Ok(frontend) => Ok(frontend),
        Err(DiscoveryError::Rule(diagnostic)) => {
            Err(WorkerOriginalAnalysisError::BlockedBySource(diagnostic))
        }
        Err(DiscoveryError::Stopped(reason)) => Err(WorkerOriginalAnalysisError::Stopped(reason)),
    }
}

/// Terminal diagnostics of the captured selected-test frontend only. Neither
/// success nor a source block completes test preparation.
#[derive(Debug, PartialEq)]
pub enum WorkerSelectedTestFrontend {
    Finished(Vec<Diagnostic>),
    BlockedBySource(Vec<Diagnostic>),
    DeferredUncontrolledWork,
    DeferredTestNotCaptured,
    Stopped(WorkStopped),
}

/// Selected-test diagnostic entry for an approved isolated worker. Only the
/// selected membership already captured in `frozen` is used. The caller must
/// own the process lifetime and enforce its deadline and cancellation;
/// preprocessing, parsing, graph linking and type checking are not cooperative.
/// The input ledger accounts for written test bytes and registered module
/// inputs (including the generated test entry), not compiler internals.
/// This does not stage tests, merge support fragments or prepare a build.
pub fn check_frozen_worker_selected_test(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> WorkerSelectedTestFrontend {
    use WorkerSelectedTestFrontend::*;
    let outcome = match analyze_frozen_worker_selected_test(frozen, work) {
        Ok(frontend) if frontend.has_errors() => BlockedBySource(frontend.diagnostics),
        Ok(frontend) => Finished(frontend.diagnostics),
        Err(WorkerSelectedTestAnalysisError::DeferredUncontrolledWork) => DeferredUncontrolledWork,
        Err(WorkerSelectedTestAnalysisError::DeferredTestNotCaptured) => DeferredTestNotCaptured,
        Err(WorkerSelectedTestAnalysisError::Stopped(reason)) => Stopped(reason),
    };
    match work.checkpoint() {
        Ok(()) => outcome,
        Err(reason) => Stopped(reason),
    }
}

#[derive(Debug, PartialEq)]
pub enum WorkerSelectedTestAnalysisError {
    DeferredUncontrolledWork,
    DeferredTestNotCaptured,
    Stopped(WorkStopped),
}

/// Same selected frontend, retaining the generated entry and written source
/// map for a diagnostic-only continuation in the isolated child.
pub fn analyze_frozen_worker_selected_test(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> Result<Frontend, WorkerSelectedTestAnalysisError> {
    use WorkerSelectedTestAnalysisError::*;
    if work.remaining_allowance().is_none() {
        return Err(DeferredUncontrolledWork);
    }
    work.checkpoint().map_err(Stopped)?;
    let outcome = match frozen.test() {
        Some(test) => check_frozen_selected_test(frozen, test, work).map_err(Stopped),
        None => Err(DeferredTestNotCaptured),
    };
    work.checkpoint().map_err(Stopped)?;
    outcome
}

/// Check the ordinary frontend against only the immutable captured inputs.
/// The disk frontend and this path share file registration, parsing, linking,
/// contextual owner selection, test transformation and semantic analysis.
///
/// Currently only file registration is cooperative. An editor policy may
/// reach that boundary but must not start the parser/linker or type checker;
/// this entry returns full checked results only under the unrestricted CLI policy.
/// This is never CLI test staging, build preparation or proof validation.
pub fn check_frozen(
    frozen: &FrozenProject,
    target: FrozenTarget,
    work: &WorkControl<'_>,
) -> Result<Frontend, FrozenCheckError> {
    work.checkpoint()?;
    let root = frozen.root();
    if target == FrozenTarget::SelectedTest {
        let test = frozen
            .test()
            .ok_or(FrozenCheckError::Deferred(FrozenStage::TestNotCaptured))?;
        if work.remaining_allowance().is_some() {
            return Err(FrozenCheckError::Deferred(FrozenStage::TestPreprocessing));
        }
        return check_frozen_selected_test(frozen, test, work).map_err(FrozenCheckError::Stopped);
    }
    let root_files = &frozen.modules()[root];
    let registration = if work.remaining_allowance().is_none() {
        register_frozen_modules_with_lock(frozen, root_files, None, work)
    } else {
        register_frozen_modules(frozen, root_files, None, work)
    };
    let registered = match registration {
        Ok(registered) => registered,
        Err(DiscoveryError::Stopped(reason)) => return Err(reason.into()),
        Err(DiscoveryError::Rule(diagnostic)) => return Ok(load_failure(diagnostic)),
    };
    if work.remaining_allowance().is_some() {
        return Err(FrozenCheckError::Deferred(FrozenStage::ParseAndLink));
    }
    finish_frozen_frontend(frozen, registered, None, work).map_err(FrozenCheckError::Stopped)
}

fn check_frozen_selected_test(
    frozen: &FrozenProject,
    test: &FrozenTest,
    work: &WorkControl<'_>,
) -> Result<Frontend, WorkStopped> {
    work.charge(1)?;
    let source = frozen
        .input(&frozen.root().join(test.path()))
        .expect("captured selected test");
    work.charge(source.text().len())?;
    let prepared = PreparedTest::new(test.path().to_path_buf(), source.source_file());
    work.checkpoint()?;
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(diagnostic) => return Ok(load_failure(diagnostic)),
    };
    let entry_file = frozen.entry().map(|entry| frozen.root().join(entry));
    let entry_override = entry_file
        .as_deref()
        .map(|entry| (entry, prepared.program.text.as_str()));
    let registered =
        match register_frozen_modules_with_lock(frozen, test.modules(), entry_override, work) {
            Ok(registered) => registered,
            Err(DiscoveryError::Stopped(reason)) => return Err(reason),
            Err(DiscoveryError::Rule(diagnostic)) => return Ok(load_failure(diagnostic)),
        };
    // The substituted entry is charged by registration. An entryless
    // library's generated module is appended by finish_test instead.
    if entry_file.is_none() {
        work.charge(1)?;
        work.charge(prepared.program.text.len())?;
    }
    finish_frozen_frontend(frozen, registered, Some(prepared), work)
}

fn finish_frozen_frontend(
    frozen: &FrozenProject,
    registered: RegisteredModules,
    prepared_test: Option<PreparedTest>,
    work: &WorkControl<'_>,
) -> Result<Frontend, WorkStopped> {
    let root = frozen.root();
    work.checkpoint()?;
    let project = registered.finish_frozen(frozen);
    work.checkpoint()?;
    let project = match project {
        Ok(project) => project,
        Err(diagnostic) => {
            let entry_file = frozen.entry().map(|entry| root.join(entry));
            return Ok(load_failure(relocate_test_load_error(
                prepared_test.as_ref(),
                entry_file.as_deref(),
                diagnostic,
            )));
        }
    };
    let mut loaded = Loaded {
        root: root.to_path_buf(),
        manifest: frozen.manifest(root).cloned(),
        entry: frozen.entry().map(Path::to_path_buf),
        native_bindings: Vec::new(),
        project,
        test_file: None,
        test_entry: None,
        test_map: None,
    };
    let test_builtins = prepared_test.is_some();
    if let Some(test) = prepared_test {
        loaded = finish_test(loaded, test);
    }
    work.checkpoint()?;
    let frontend = analyze(loaded, test_builtins);
    work.checkpoint()?;
    Ok(frontend)
}

fn register_frozen_modules_with_lock(
    frozen: &FrozenProject,
    root_files: &[PathBuf],
    entry_override: Option<(&Path, &str)>,
    work: &WorkControl<'_>,
) -> Result<RegisteredModules, DiscoveryError<Diagnostic>> {
    // The CLI's native-binding resolver parses the saved root lock even for
    // an ordinary path-only project. Reuse that parser without native
    // resolution or a disk read. The cooperative editor cannot enter it.
    work.charge(1)?;
    if let Some(lock) = frozen.input(&frozen.root().join("mesh.lock")) {
        work.charge(lock.text().len())?;
        let parsed = crate::Lockfile::from_source(&lock.source_file());
        work.checkpoint()?;
        parsed?;
    }
    register_frozen_modules(frozen, root_files, entry_override, work)
}

fn register_frozen_modules(
    frozen: &FrozenProject,
    root_files: &[PathBuf],
    entry_override: Option<(&Path, &str)>,
    work: &WorkControl<'_>,
) -> Result<RegisteredModules, DiscoveryError<Diagnostic>> {
    let root = frozen.root();
    let read = |path: &Path| {
        let source = frozen
            .input(path)
            .expect("registered paths belong to the frozen input table");
        let text = match entry_override {
            Some((entry, text)) if path == entry => text,
            _ => source.text(),
        };
        work.charge(text.len())?;
        Ok(text.to_owned())
    };
    let mut registered = RegisteredModules::default();
    let result = (|| {
        registered.register_package(root, None, root_files, frozen.entry(), work, &read)?;
        for (package, files) in frozen.modules() {
            work.charge(1)?;
            if package != root {
                registered.register_package(root, Some(package), files, None, work, &read)?;
            }
        }
        Ok(registered)
    })();
    // As in the current editor, a stop supersedes even a registration rule
    // failure before either can become a terminal outcome.
    if !matches!(&result, Err(DiscoveryError::Stopped(_))) {
        work.checkpoint()?;
    }
    result
}

fn load_failure(diagnostic: Diagnostic) -> Frontend {
    Frontend {
        diagnostics: vec![diagnostic],
        analysis: None,
    }
}

/// A project read and parsed, not yet checked.
struct Loaded {
    /// The directory module paths are relative to.
    root: PathBuf,
    manifest: Option<Manifest>,
    entry: Option<PathBuf>,
    native_bindings: Vec<ResolvedNativeBinding>,
    project: ProjectData,
    test_file: Option<(mesh_parser::Parse, SourceFile)>,
    test_entry: Option<ModuleId>,
    /// Where the test program's spans are in the test file as written.
    test_map: Option<mesh_diagnostics::SourceMap>,
}

/// The project at `root`; with a prepared test, its entry module read as
/// the test program.
fn load(
    root: &Path,
    package: &Path,
    options: &CheckOptions<'_>,
    test: Option<&PreparedTest>,
) -> Result<Loaded, Diagnostic> {
    if !root.exists() {
        return Err(project::module_unreadable(
            root,
            format!("Project directory '{}' does not exist", root.display()),
        )
        .with_repair("Pass the path to an existing Mesh project directory or .mpl file."));
    }
    if root.is_file() && root.extension().is_some_and(|ext| ext == "mpl") {
        return load_source(root, &options.read(root)?);
    }
    if !root.is_dir() {
        return Err(project::module_unreadable(
            root,
            format!(
                "'{}' is not a directory or a .mpl source file",
                root.display()
            ),
        )
        .with_repair("Pass the path to a Mesh project directory or .mpl file."));
    }
    let manifest_path = root.join("mesh.toml");
    let manifest = manifest_path
        .exists()
        .then(|| Manifest::from_file(&manifest_path))
        .transpose()?;
    let mut native_bindings = if manifest.is_some() {
        crate::resolve_native_bindings(package)?
    } else {
        Vec::new()
    };
    if package != root && !native_bindings.is_empty() {
        let owner = package
            .canonicalize()
            .map_err(|error| project::module_unreadable(package, error.to_string()))?;
        if native_bindings
            .iter()
            .any(|binding| binding.package_root == owner)
        {
            let original = Manifest::from_file(&package.join("mesh.toml"))?;
            let entry = original
                .package
                .entrypoint
                .as_deref()
                .unwrap_or(Path::new(DEFAULT_ENTRYPOINT));
            native_bindings.retain(|binding| {
                binding.package_root != owner
                    || (binding.relative_path != entry
                        && binding.relative_path != Path::new(DEFAULT_ENTRYPOINT))
            });
        }
        for binding in native_bindings
            .iter_mut()
            .filter(|binding| binding.package_root == owner)
        {
            let staged = root.join(&binding.relative_path);
            binding.path = staged
                .canonicalize()
                .map_err(|error| project::module_unreadable(&staged, error.to_string()))?;
        }
    }
    let has_configured_entrypoint = manifest
        .as_ref()
        .is_some_and(|manifest| manifest.package.entrypoint.is_some());
    let entry = if options.require_entrypoint
        || has_configured_entrypoint
        || root.join(DEFAULT_ENTRYPOINT).exists()
    {
        Some(resolve_entrypoint(root, manifest.as_ref())?)
    } else {
        None
    };
    let entry_file = entry.as_ref().map(|entry| root.join(entry));
    let project = project::load_modules_from_package(
        root,
        package,
        entry.as_deref(),
        &native_bindings,
        options.test_builtins,
        &|path| match (test, &entry_file) {
            (Some(test), Some(entry)) if path == entry => Ok(test.program.text.clone()),
            _ => options.read(path),
        },
    )
    .map_err(|diagnostic| relocate_test_load_error(test, entry_file.as_deref(), diagnostic))?;
    Ok(Loaded {
        root: root.to_path_buf(),
        manifest,
        entry,
        native_bindings,
        project,
        test_file: None,
        test_entry: None,
        test_map: None,
    })
}

fn load_source(path: &Path, text: &str) -> Result<Loaded, Diagnostic> {
    let name = Path::new(path.file_name().unwrap_or(DEFAULT_ENTRYPOINT.as_ref()));
    let root = path.parent().unwrap_or(Path::new(""));
    Ok(Loaded {
        root: root.to_path_buf(),
        manifest: None,
        entry: Some(name.to_path_buf()),
        native_bindings: Vec::new(),
        project: project::single_source_project_in(root, name, text)?,
        test_file: None,
        test_entry: None,
        test_map: None,
    })
}

/// The project with its test helpers, and the test program in place of its
/// entry module, at the test file's path, as `meshc test` builds it. A
/// project without an entry gets the program as the module `Main`,
/// compiled last.
fn load_test(root: &Path, test: &Path, options: &CheckOptions<'_>) -> Result<Loaded, Diagnostic> {
    let options = CheckOptions {
        test_builtins: true,
        require_entrypoint: false,
        ..*options
    };
    let path = test.strip_prefix(root).unwrap_or(test).to_path_buf();
    let source = options.read(test)?;
    let written = SourceFile::new(root.join(&path), source.as_str());
    let test = PreparedTest::new(path, written)?;
    let loaded = load(root, root, &options, Some(&test))?;
    Ok(finish_test(loaded, test))
}

struct PreparedTest {
    path: PathBuf,
    written: SourceFile,
    program: mesh_parser::test_harness::TestProgram,
}

impl PreparedTest {
    fn new(path: PathBuf, written: SourceFile) -> Result<Self, Diagnostic> {
        let program = mesh_parser::test_harness::preprocess_test_source(
            written.text().expect("written test source"),
        )
        .map_err(|error| error.to_diagnostic(&written))?;
        Ok(Self {
            path,
            written,
            program,
        })
    }
}

/// The linker can diagnose an import in the generated entry before the
/// graph's paths have been rewritten to the test file. Remap only actual
/// generated text, never a load/discovery error merely naming the entry.
fn relocate_test_load_error(
    test: Option<&PreparedTest>,
    entry: Option<&Path>,
    diagnostic: Diagnostic,
) -> Diagnostic {
    if let (Some(test), Some(entry)) = (test, entry) {
        let generated = |file: &SourceFile| {
            file.path() == entry && file.text() == Some(test.program.text.as_str())
        };
        if diagnostic.file().is_some_and(generated)
            || diagnostic
                .labels()
                .iter()
                .filter_map(|label| label.file())
                .any(generated)
            || diagnostic
                .edits()
                .iter()
                .filter_map(|edit| edit.file())
                .any(generated)
        {
            return diagnostic.relocated(entry, &test.written, &test.program.map);
        }
    }
    diagnostic
}

fn finish_test(mut loaded: Loaded, test: PreparedTest) -> Loaded {
    let PreparedTest {
        path,
        written,
        program,
    } = test;
    loaded.test_file = Some((
        mesh_parser::parse(written.text().expect("written test source")),
        written,
    ));
    loaded.test_map = Some(program.map);
    let project = &mut loaded.project;
    if let Some(entry) = &loaded.entry {
        // The entry's module, and those of the module blocks in it, are
        // the program's now.
        for module in &mut project.graph.modules {
            if module.path == *entry {
                if module.is_entry {
                    loaded.test_entry = Some(module.id);
                }
                module.path = path.clone();
            }
        }
        return loaded;
    }
    let parse = mesh_parser::parse(&program.text);
    let id = project.graph.add_module("Main".to_string(), path, false);
    loaded.test_entry = Some(id);
    for import in project::extract_imports(&parse.tree()) {
        if let Some(dependency) = project.graph.resolve(&import) {
            project.graph.add_dependency(id, dependency);
        }
    }
    project.compilation_order.push(id);
    project.module_sources.push(program.text);
    project.module_parses.push(parse);
    loaded
}

fn analyze(loaded: Loaded, test_builtins: bool) -> Frontend {
    let Loaded {
        root,
        manifest,
        entry,
        native_bindings,
        project,
        test_file,
        test_entry,
        test_map,
    } = loaded;
    let files = project_files(&root, &project);
    let mut diagnostics = syntax_errors(&project, &files);
    let parsed = diagnostics.is_empty();
    // Types checked against a misplaced or ambiguous declaration mislead.
    let mut declarations = misplaced_native_declarations(&project, &files, &native_bindings);
    if parsed {
        declarations.extend(duplicate_type_names(&project, &files));
    }
    let declared = declarations.is_empty();
    diagnostics.extend(declarations);
    let checked = project::check_project(&project, test_builtins);
    if declared {
        let blocked = blocked_by_parse_errors(&project);
        let unnamed_main = project
            .graph
            .resolve("Main")
            .is_some_and(|id| project::is_unnamed_main(project.graph.get(id)));
        for &id in &project.compilation_order {
            let idx = id.0 as usize;
            if !blocked[idx] {
                let result = &checked.typeck[idx];
                let file = &files[idx];
                diagnostics.extend(result.errors.iter().chain(&result.warnings).map(|error| {
                    // The ordinary import context excludes the unnamed entry,
                    // so type checking reports it as a missing module. Give
                    // that error its project-specific repair here, without
                    // bypassing parse suppression or diagnostic ordering.
                    match error {
                        TypeError::ImportModuleNotFound { module_name, span, .. }
                            if unnamed_main && module_name == "Main" =>
                        {
                            Diagnostic::in_file(
                                Code::ModuleNotFound,
                                file,
                                "`Main` is the unnamed entry module and cannot be imported",
                            )
                            .at(
                                Span::new(span.start().into(), span.end().into()),
                                "entry module is not importable",
                            )
                            .with_repair("Move shared definitions into a named module and import that module instead.")
                        }
                        _ => error.to_diagnostic(file),
                    }
                }));
            }
        }
    }
    if !has_errors(&diagnostics) {
        diagnostics.extend(duplicate_pub_functions(&project, &files, &checked.exports));
    }
    let mut clustered_execution_plan = Vec::new();
    if !has_errors(&diagnostics) {
        match plan_cluster_declarations(&project.graph, &project.module_parses) {
            Ok(plan) => clustered_execution_plan = plan,
            Err(issues) => diagnostics.extend(
                issues
                    .iter()
                    .map(|issue| cluster_declaration_error(&project, &files, issue)),
            ),
        }
    }
    if let (Some((_, written)), Some(map)) = (&test_file, &test_map) {
        diagnostics = diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.relocated(written.path(), written, map))
            .collect();
    }
    sort(&mut diagnostics, &project, &files);
    Frontend {
        diagnostics,
        analysis: Some(Analysis {
            manifest,
            entry,
            project,
            checked,
            files,
            clustered_execution_plan,
            test_file,
            test_entry,
            test_map,
        }),
    }
}

fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity() == Severity::Error)
}

/// Each module's file, by module id. A `module` block shares its file's,
/// as its spans index that file.
fn project_files(root: &Path, project: &ProjectData) -> Vec<SourceFile> {
    let mut by_path = HashMap::new();
    project
        .graph
        .modules
        .iter()
        .zip(&project.module_sources)
        .map(|(module, source)| {
            by_path
                .entry(&module.path)
                .or_insert_with(|| SourceFile::new(root.join(&module.path), source.as_str()))
                .clone()
        })
        .collect()
}

fn syntax_errors(project: &ProjectData, files: &[SourceFile]) -> Vec<Diagnostic> {
    project
        .compilation_order
        .iter()
        .flat_map(|id| {
            let idx = id.0 as usize;
            let file = &files[idx];
            project.module_parses[idx]
                .errors()
                .iter()
                .map(move |error| error.to_diagnostic(file))
        })
        .collect()
}

/// By module id: whether the module, or a module it imports, has a parse
/// error. Its exports, or those it imports, are then incomplete.
fn blocked_by_parse_errors(project: &ProjectData) -> Vec<bool> {
    let mut blocked = vec![false; project.graph.module_count()];
    // Dependencies come first in the compilation order.
    for &id in &project.compilation_order {
        let idx = id.0 as usize;
        blocked[idx] = !project.module_parses[idx].errors().is_empty()
            || project
                .graph
                .get(id)
                .dependencies
                .iter()
                .any(|dependency| blocked[dependency.0 as usize]);
    }
    blocked
}

/// A native declaration belongs in a binding the manifest declares: one
/// diagnostic per file that has one elsewhere.
fn misplaced_native_declarations(
    project: &ProjectData,
    files: &[SourceFile],
    native_bindings: &[ResolvedNativeBinding],
) -> Vec<Diagnostic> {
    let allowed = native_bindings
        .iter()
        .map(|binding| binding.path.as_path())
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    project
        .compilation_order
        .iter()
        .filter_map(|id| {
            let idx = id.0 as usize;
            let decl = project.module_parses[idx]
                .tree()
                .fn_defs()
                .find_map(|function| function.native_decl())?;
            Some((&files[idx], decl.syntax().text_range()))
        })
        .filter(|(file, _)| seen.insert(file.path()))
        .filter(|(file, _)| {
            allowed.is_empty()
                || !file
                    .path()
                    .canonicalize()
                    .is_ok_and(|path| allowed.contains(path.as_path()))
        })
        .map(|(file, range)| {
            Diagnostic::in_file(
                Code::NativeDeclarationOutsideBinding,
                file,
                format!(
                    "Native declaration in '{}' is outside a manifest-declared native binding",
                    file.path().display()
                ),
            )
            .at(
                Span::new(range.start().into(), range.end().into()),
                "native declaration",
            )
        })
        .collect()
}

/// A struct, sum type, interface, actor, service or supervisor name that
/// more than one module defines, public or not (`E0102`). These names are
/// one namespace across a project: the type checker took two `State`
/// structs for one type and codegen emitted one of them, so `Z.run_z()`
/// showed its `State` laid out as `A`'s, and a module's `spawn(worker)`
/// could start another module's `worker`.
fn duplicate_type_names(project: &ProjectData, files: &[SourceFile]) -> Vec<Diagnostic> {
    // A struct or sum type copied verbatim into several modules (a private
    // helper) is one layout, so its definitions are compared by their
    // tokens; code (actors, services) may call each module's own functions.
    let fingerprint = |item: &Item| -> Option<String> {
        if !matches!(item, Item::StructDef(_) | Item::SumTypeDef(_)) {
            return None;
        }
        // An indexed declaration retains its defining module in the checked
        // type. Even identical source declarations would collide after their
        // module identity and indices are projected to the native layout.
        if item.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::INDEX_PARAM | SyntaxKind::VARIANT_RESULT
            )
        }) {
            return None;
        }
        let tokens: Vec<String> = item
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia() && token.kind() != SyntaxKind::PUB_KW)
            .map(|token| token.text().to_string())
            .collect();
        Some(tokens.join(" "))
    };
    struct Definition {
        kind: &'static str,
        module: ModuleId,
        span: Span,
        fingerprint: Option<String>,
    }
    let mut owners = BTreeMap::<String, Vec<Definition>>::new();
    for &id in &project.compilation_order {
        for item in project.module_parses[id.0 as usize].tree().items() {
            let (kind, name) = match &item {
                Item::StructDef(def) => ("struct", def.name()),
                Item::SumTypeDef(def) => ("type", def.name()),
                Item::InterfaceDef(def) => ("interface", def.name()),
                Item::ActorDef(def) => ("actor", def.name()),
                Item::ServiceDef(def) => ("service", def.name()),
                Item::SupervisorDef(def) => ("supervisor", def.name()),
                _ => continue,
            };
            if let Some((text, range)) =
                name.and_then(|name| name.text().map(|text| (text, name.syntax().text_range())))
            {
                owners.entry(text).or_default().push(Definition {
                    kind,
                    module: id,
                    span: Span::new(range.start().into(), range.end().into()),
                    fingerprint: fingerprint(&item),
                });
            }
        }
    }

    owners
        .iter()
        .filter_map(|(name, defs)| {
            let first = &defs[0];
            if defs.iter().all(|def| def.module == first.module) {
                // One module (a duplicate there is the type checker's E0068).
                return None;
            }
            if first.fingerprint.is_some()
                && defs.iter().all(|def| def.fingerprint == first.fingerprint)
            {
                return None;
            }
            let label = |def: &Definition| {
                format!("{} in `{}`", def.kind, project.graph.get(def.module).name)
            };
            let mut diagnostic = Diagnostic::in_file(
                Code::DuplicateTypeAcrossModules,
                &files[first.module.0 as usize],
                format!("`{name}` is defined in more than one module"),
            )
            .at(first.span, label(first))
            .with_note(
                "Identical, non-indexed struct and sum type definitions can share a layout.",
            );
            for def in &defs[1..] {
                diagnostic =
                    diagnostic.with_label_in(&files[def.module.0 as usize], def.span, label(def));
            }
            Some(diagnostic)
        })
        .collect()
}

/// Public function base names are project-wide, independent of arity.
fn duplicate_pub_functions(
    project: &ProjectData,
    files: &[SourceFile],
    all_exports: &[Option<mesh_typeck::ExportedSymbols>],
) -> Vec<Diagnostic> {
    #[derive(Clone, Copy)]
    struct Owner<'a> {
        module: ModuleId,
        declaration: Option<&'a mesh_typeck::ExportedFunctionDeclaration>,
    }

    let mut names = BTreeMap::<&str, Vec<Owner<'_>>>::new();
    let mut symbols = BTreeMap::<&str, Vec<Owner<'_>>>::new();
    for &module in &project.compilation_order {
        let Some(exports) = &all_exports[module.0 as usize] else {
            continue;
        };
        let mut declared_symbols = HashSet::new();
        for declaration in &exports.public_function_declarations {
            let owner = Owner {
                module,
                declaration: Some(declaration),
            };
            names.entry(&declaration.name).or_default().push(owner);
            symbols.entry(&declaration.symbol).or_default().push(owner);
            declared_symbols.insert(declaration.symbol.as_str());
        }
        // Keep checking exact export keys, including exports that are not
        // ordinary function declarations (e.g. proof values).
        for symbol in exports.functions.keys() {
            if !declared_symbols.contains(symbol.as_str()) {
                symbols.entry(symbol).or_default().push(Owner {
                    module,
                    declaration: None,
                });
            }
        }
    }

    let across_modules =
        |owners: &[Owner<'_>]| owners.iter().any(|owner| owner.module != owners[0].module);
    let diagnostic = |owners: &[Owner<'_>], message: String, note: String| {
        let mut declarations = owners.iter().filter_map(|owner| {
            let declaration = owner.declaration?;
            let range = declaration.name_range;
            Some((
                &files[owner.module.0 as usize],
                Span::new(range.start().into(), range.end().into()),
                format!(
                    "public definition in `{}`",
                    project.graph.get(owner.module).name
                ),
            ))
        });
        let mut d = if let Some((file, span, label)) = declarations.next() {
            Diagnostic::in_file(Code::DuplicatePubFnAcrossModules, file, message).at(span, label)
        } else {
            Diagnostic::new(Code::DuplicatePubFnAcrossModules, message)
        };
        for (file, span, label) in declarations {
            d = d.with_label_in(file, span, label);
        }
        d.with_note(note)
    };

    let mut diagnostics = Vec::new();
    for (name, owners) in names {
        if across_modules(&owners) {
            diagnostics.push(diagnostic(
                &owners,
                format!("public function `{name}` is defined in more than one module"),
                "Public function base names are unique across modules, even at different arities."
                    .into(),
            ));
        }
    }
    for (symbol, owners) in symbols {
        if !across_modules(&owners) {
            continue;
        }
        // A collision between overloads of a single base name was already
        // reported above. Distinct source names can still share an exact
        // export key, which must remain rejected.
        if let Some(first) = owners[0].declaration {
            if owners.iter().all(|owner| {
                owner
                    .declaration
                    .is_some_and(|decl| decl.name == first.name)
            }) {
                continue;
            }
        }
        diagnostics.push(diagnostic(
            &owners,
            format!("public function symbol `{symbol}` is shared by more than one module"),
            "Public function exports share a global symbol space.".into(),
        ));
    }
    diagnostics
}

fn cluster_declaration_error(
    project: &ProjectData,
    files: &[SourceFile],
    issue: &ClusteredDeclarationError,
) -> Diagnostic {
    let idx = project
        .graph
        .modules
        .iter()
        .position(|module| module.path == issue.file)
        .expect("an `@cluster` decorator belongs to a project file");
    issue.to_diagnostic(&files[idx])
}

/// By file, in the order its first module is compiled, then by span
/// start. Diagnostics about no file, or about a whole file, come first.
fn sort(diagnostics: &mut [Diagnostic], project: &ProjectData, files: &[SourceFile]) {
    let mut rank = HashMap::new();
    for id in &project.compilation_order {
        let next = rank.len();
        rank.entry(files[id.0 as usize].path()).or_insert(next);
    }
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic
                .file()
                .map(|file| rank.get(file.path()).copied().unwrap_or(usize::MAX)),
            diagnostic.span().map(|span| span.start),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mesh.toml"), MANIFEST).unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    // Compare the artifacts actual callers receive, including module IDs,
    // graph edges, contextual ownership, source identity and diagnostic
    // relocation; do not compare just the existence of a checked result.
    fn same_frontend(expected: &Frontend, actual: &Frontend) {
        assert_eq!(expected.diagnostics, actual.diagnostics);
        for (expected, actual) in expected.diagnostics.iter().zip(&actual.diagnostics) {
            assert_eq!(
                expected.file().and_then(SourceFile::text),
                actual.file().and_then(SourceFile::text)
            );
            for (expected, actual) in expected.labels().iter().zip(actual.labels()) {
                assert_eq!(
                    expected.file().and_then(SourceFile::text),
                    actual.file().and_then(SourceFile::text)
                );
            }
            for (expected, actual) in expected.edits().iter().zip(actual.edits()) {
                assert_eq!(
                    expected.file().and_then(SourceFile::text),
                    actual.file().and_then(SourceFile::text)
                );
            }
        }
        let expected = expected.analysis.as_ref().expect("expected analysis");
        let actual = actual.analysis.as_ref().expect("frozen analysis");
        assert_eq!(expected.entry, actual.entry);
        assert_eq!(expected.test_entry, actual.test_entry);
        assert_eq!(
            expected.project.compilation_order,
            actual.project.compilation_order
        );
        assert_eq!(
            expected.project.module_sources,
            actual.project.module_sources
        );
        let views = |analysis: &Analysis| {
            analysis
                .project
                .graph
                .modules
                .iter()
                .map(|module| {
                    (
                        module.id,
                        module.name.clone(),
                        module.path.clone(),
                        module.dependency_root.clone(),
                        module.dependencies.clone(),
                        module.is_entry,
                        analysis
                            .project
                            .direct_path_context_owner(module.id)
                            .cloned(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(views(expected), views(actual));
        let files = |analysis: &Analysis| {
            analysis
                .files
                .iter()
                .map(|file| (file.path().to_path_buf(), file.text().map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        assert_eq!(files(expected), files(actual));
        let parses = |analysis: &Analysis| {
            analysis
                .project
                .module_parses
                .iter()
                .map(|parse| parse.syntax().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(parses(expected), parses(actual));
        assert_eq!(expected.checked.typeck.len(), actual.checked.typeck.len());
        assert_eq!(expected.checked.exports.len(), actual.checked.exports.len());
        for (left, right) in expected.checked.typeck.iter().zip(&actual.checked.typeck) {
            assert_eq!(left.types, right.types);
            assert_eq!(left.result_type, right.result_type);
        }
        for (left, right) in expected.checked.exports.iter().zip(&actual.checked.exports) {
            let left = left.as_ref().unwrap();
            let right = right.as_ref().unwrap();
            assert_eq!(left.functions.len(), right.functions.len());
            for (name, scheme) in &left.functions {
                let other = &right.functions[name];
                assert_eq!(scheme.ty, other.ty);
                assert_eq!(scheme.vars, other.vars);
            }
        }
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn frozen_frontend_uses_exact_original_and_path_dependency_inputs() {
        use std::sync::Arc;
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        write(&root, "mesh.toml", &format!("{MANIFEST}entrypoint = \"run.mpl\"\n[dependencies]\ndep = {{ path = \"../dep\" }}\n"));
        write(&root, "mesh.lock", "version = 1\npackages = []\n");
        write(
            &root,
            "run.mpl",
            "import Support\nfn main() do\n  let n :: Int = Support.answer()\nend\n",
        );
        write(&root, "helper.mpl", "pub fn one() -> Int do 1 end\n");
        write(
            &root,
            "identity.law",
            "from Helper import one\nlaw one() -> Int do 1 end\n",
        );
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
        );
        write(&dep, "main.mpl", "fn main() do nil end\n");
        write(&dep, "support.mpl", "pub fn answer() -> Int do 41 end\n");
        write(
            &dep,
            "extra.mpl",
            "pub module ExtraInner do\n  pub fn value() -> Int do 7 end\nend\n",
        );
        let overlays: BTreeMap<_, Arc<str>> = BTreeMap::from([
            (
                root.join("helper.mpl"),
                Arc::from("pub fn one() -> Int do 2 end\n"),
            ),
            (
                dep.join("support.mpl"),
                Arc::from("pub fn answer() -> Int do 42 end\n"),
            ),
        ]);
        let open: HashMap<_, _> = overlays
            .iter()
            .map(|(p, s)| (p.clone(), s.to_string()))
            .collect();
        let disk = check(
            Target::Project { root: &root },
            &CheckOptions::editor(&open),
        );
        assert!(!disk.has_errors(), "{:?}", disk.diagnostics);
        let work = WorkControl::cli();
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        frozen.revalidate(&overlays, &work).unwrap();

        // Change saved closed input, package identity and underlying open text.
        // The checked program must still be the exact original frozen view.
        write(
            &root,
            "run.mpl",
            "fn main() do\n  let n :: Int = \"changed\"\nend\n",
        );
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.2.0\"\n",
        );
        write(&dep, "support.mpl", "pub fn answer() -> Int do 43 end\n");
        write(
            &root,
            "mesh.lock",
            "version = 1\npackages = []\n# changed\n",
        );
        let checked = check_frozen(&frozen, FrozenTarget::Original, &work).unwrap();
        same_frontend(&disk, &checked);
        let analysis = checked.analysis.as_ref().unwrap();
        assert_eq!(analysis.entry.as_deref(), Some(Path::new("run.mpl")));
        let graph = &analysis.project.graph;
        let run = graph.resolve("Run").unwrap();
        let support = graph.resolve("Support").unwrap();
        assert!(graph.get(run).is_entry);
        assert!(graph.get(run).dependencies.contains(&support));
        assert!(graph.resolve("Main").is_none());
        let owner = analysis.project.direct_path_context_owner(support).unwrap();
        assert_eq!(owner.version, "0.1.0");
        assert_eq!(owner.root, dep);
        assert_eq!(
            analysis.files[support.0 as usize].text(),
            Some("pub fn answer() -> Int do 42 end\n")
        );
        let inline = graph.resolve("ExtraInner").unwrap();
        assert!(analysis.project.direct_path_context_owner(inline).is_none());
        assert_eq!(
            analysis.files[inline.0 as usize].path(),
            dep.join("extra.mpl")
        );
        assert!(matches!(
            frozen.revalidate(&overlays, &work),
            Err(crate::project::snapshot::CaptureError::Changed)
        ));
        let next = check(
            Target::Project { root: &root },
            &CheckOptions::editor(&open),
        );
        assert!(next.has_errors());
    }

    #[test]
    fn frozen_closed_dependency_diagnostic_keeps_exact_source() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        write(
            &root,
            "mesh.toml",
            &format!("{MANIFEST}[dependencies]\ndep = {{ path = \"../dep\" }}\n"),
        );
        write(&root, "main.mpl", "fn main() do nil end\n");
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
        );
        let text = "pub fn answer() -> Int do\n  \"one\"\nend\n";
        write(&dep, "support.mpl", text);
        let expected = check(Target::Project { root: &root }, &CheckOptions::cli());
        assert!(expected.has_errors());
        let work = WorkControl::cli();
        let overlays = BTreeMap::new();
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        write(&dep, "support.mpl", "pub fn answer() -> Int do 1 end\n");
        let actual = check_frozen(&frozen, FrozenTarget::Original, &work).unwrap();
        same_frontend(&expected, &actual);
        let [diagnostic] = actual.diagnostics.as_slice() else {
            panic!("{:?}", actual.diagnostics)
        };
        assert_eq!(diagnostic.file().unwrap().path(), dep.join("support.mpl"));
        assert_eq!(diagnostic.file().unwrap().text(), Some(text));
        assert_eq!(diagnostic.line(), Some(2));
        assert!(matches!(
            frozen.revalidate(&overlays, &work),
            Err(crate::project::snapshot::CaptureError::Changed)
        ));
    }

    #[test]
    fn worker_selected_test_uses_captured_membership_independently_of_original() {
        use std::sync::{atomic::AtomicBool, Arc};
        use std::time::{Duration, Instant};

        let dir = project(&[
            ("run.mpl", "fn main() do\n  let n :: Int = \"one\"\nend\n"),
            ("tests/helpers.mpl", "pub fn count() -> Int do 1 end\n"),
            (
                "tests/count.test.mpl",
                "test(\"saved\") do\n  assert_eq(1, \"one\")\nend\n",
            ),
            (
                "tests/other.test.mpl",
                "test(\"other\") do\n  assert_eq(1, \"one\")\nend\n",
            ),
        ]);
        let root = dir.path().canonicalize().unwrap();
        write(
            &root,
            "mesh.toml",
            &format!("{MANIFEST}entrypoint = \"run.mpl\"\n"),
        );
        let relative = Path::new("tests/count.test.mpl");
        let absolute = root.join(relative);
        let written =
            "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), 1)\nend\n";
        let overlays = BTreeMap::from([(absolute.clone(), Arc::from(written))]);
        let open = HashMap::from([(absolute.clone(), written.to_owned())]);
        let original = check(Target::Project { root: &root }, &CheckOptions::cli());
        assert!(original.has_errors(), "{:?}", original.diagnostics);
        let selected = check(
            Target::TestFile {
                root: &root,
                test: &absolute,
            },
            &CheckOptions::editor(&open),
        );
        assert!(!selected.has_errors(), "{:?}", selected.diagnostics);
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(30);
        let work = WorkControl::editor(&cancelled, deadline, 512 * 1024);
        let without_test = FrozenProject::capture(&root, &overlays, &work).unwrap();
        assert_eq!(
            check_frozen_worker_selected_test(&without_test, &work),
            WorkerSelectedTestFrontend::DeferredTestNotCaptured
        );
        let frozen = FrozenProject::capture_test(&root, relative, &overlays, &work).unwrap();
        assert_eq!(
            check_frozen_worker_selected_test(&frozen, &WorkControl::cli()),
            WorkerSelectedTestFrontend::DeferredUncontrolledWork
        );
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::SelectedTest, &work),
            Err(FrozenCheckError::Deferred(FrozenStage::TestPreprocessing))
        ));

        // The current disk would now give different original and selected
        // results. The worker must retain both captured views independently.
        write(&root, "run.mpl", "fn main() do nil end\n");
        write(
            &root,
            "tests/helpers.mpl",
            "pub fn count() -> String do \"one\" end\n",
        );
        let before = work.remaining_allowance().unwrap();
        assert_eq!(
            check_frozen_worker_selected_test(&frozen, &work),
            WorkerSelectedTestFrontend::Finished(selected.diagnostics)
        );
        assert!(before - work.remaining_allowance().unwrap() > written.len());
        assert_eq!(
            check_frozen_worker_original(&frozen, &work),
            WorkerOriginalFrontend::BlockedBySource(original.diagnostics)
        );
        let limited = WorkControl::editor(&cancelled, deadline, written.len());
        assert_eq!(
            check_frozen_worker_selected_test(&frozen, &limited),
            WorkerSelectedTestFrontend::Stopped(WorkStopped::Allowance)
        );
    }

    #[test]
    fn frozen_test_and_original_are_independent_with_written_spans_and_entry_identity() {
        use std::sync::Arc;
        for entry in [Some("run.mpl"), None] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            write(
                &root,
                "mesh.toml",
                if entry.is_some() {
                    "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentrypoint = \"run.mpl\"\n"
                } else {
                    MANIFEST
                },
            );
            if let Some(entry) = entry {
                write(&root, entry, "fn main() do nil end\n");
            }
            write(&root, "util.mpl", "pub fn one() -> Int do 1 end\n");
            write(
                &root,
                "tests/helpers.mpl",
                "pub fn count() -> Int do 1 end\n",
            );
            let test_path = Path::new("tests/count.test.mpl");
            let absolute = root.join(test_path);
            let written = "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), \"one\")\nend\n";
            write(
                &root,
                test_path.to_str().unwrap(),
                "test(\"saved\") do\n  assert(true)\nend\n",
            );
            let overlays = BTreeMap::from([(absolute.clone(), Arc::from(written))]);
            let open = HashMap::from([(absolute.clone(), written.to_owned())]);
            let original = check(
                Target::Project { root: &root },
                &CheckOptions::editor(&open),
            );
            assert!(!original.has_errors(), "{:?}", original.diagnostics);
            let expected = check(
                Target::TestFile {
                    root: &root,
                    test: &absolute,
                },
                &CheckOptions::editor(&open),
            );
            assert!(expected.has_errors(), "{:?}", expected.diagnostics);
            let work = WorkControl::cli();
            let frozen = FrozenProject::capture_test(&root, test_path, &overlays, &work).unwrap();
            assert!(!frozen.pending().contains(&absolute));
            frozen.revalidate(&overlays, &work).unwrap();
            // Change a closed helper and the saved test after capture.
            write(
                &root,
                "tests/helpers.mpl",
                "pub fn count() -> String do \"one\" end\n",
            );
            write(
                &root,
                test_path.to_str().unwrap(),
                "test(\"changed\") do\n  assert(true)\nend\n",
            );
            let actual_original = check_frozen(&frozen, FrozenTarget::Original, &work).unwrap();
            same_frontend(&original, &actual_original);
            assert!(actual_original
                .analysis
                .as_ref()
                .unwrap()
                .project
                .graph
                .resolve("Tests.Helpers")
                .is_none());
            let actual = check_frozen(&frozen, FrozenTarget::SelectedTest, &work).unwrap();
            same_frontend(&expected, &actual);
            let [finding] = actual.diagnostics.as_slice() else {
                panic!("{:?}", actual.diagnostics)
            };
            assert_eq!(finding.file().unwrap().path(), absolute);
            assert_eq!(finding.file().unwrap().text(), Some(written));
            assert_eq!(finding.line(), Some(4));
            let cancelled = std::sync::atomic::AtomicBool::new(false);
            let worker = WorkControl::editor(
                &cancelled,
                std::time::Instant::now() + std::time::Duration::from_secs(30),
                512 * 1024,
            );
            assert_eq!(
                check_frozen_worker_original(&frozen, &worker),
                WorkerOriginalFrontend::Finished(original.diagnostics)
            );
            let WorkerSelectedTestFrontend::BlockedBySource(diagnostics) =
                check_frozen_worker_selected_test(&frozen, &worker)
            else {
                panic!("expected selected-test source diagnostic");
            };
            assert_eq!(diagnostics, actual.diagnostics);
            let [finding] = diagnostics.as_slice() else {
                panic!("{diagnostics:?}");
            };
            assert_eq!(finding.file().unwrap().path(), absolute);
            assert_eq!(finding.file().unwrap().text(), Some(written));
            assert_eq!(finding.line(), Some(4));
            let analysis = actual.analysis.as_ref().unwrap();
            let generated = analysis.test_entry.unwrap();
            let module = analysis.project.graph.get(generated);
            assert_eq!(module.path, test_path);
            assert_eq!(module.name, if entry.is_some() { "Run" } else { "Main" });
            assert_eq!(analysis.entry.as_deref(), entry.map(Path::new));
            assert!(analysis.test_map.is_some());
            assert_eq!(analysis.test_file.as_ref().unwrap().1.text(), Some(written));
            assert!(matches!(
                frozen.revalidate(&overlays, &work),
                Err(crate::project::snapshot::CaptureError::Changed)
            ));
        }
    }

    #[test]
    fn frozen_test_link_diagnostic_points_to_written_test() {
        let test = "import Run\ntest(\"one\") do\n  assert(true)\nend\n";
        let dir = project(&[
            ("run.mpl", "fn main() do nil end\n"),
            ("tests/one.test.mpl", test),
        ]);
        let root = dir.path().canonicalize().unwrap();
        write(
            &root,
            "mesh.toml",
            &format!("{MANIFEST}entrypoint = \"run.mpl\"\n"),
        );
        let relative = Path::new("tests/one.test.mpl");
        let path = root.join(relative);
        let original = check(
            Target::TestFile {
                root: &root,
                test: &path,
            },
            &CheckOptions::cli(),
        );
        let work = WorkControl::cli();
        let frozen = FrozenProject::capture_test(&root, relative, &BTreeMap::new(), &work).unwrap();
        let checked = check_frozen(&frozen, FrozenTarget::SelectedTest, &work).unwrap();
        assert!(checked.analysis.is_none());
        assert_eq!(checked.diagnostics, original.diagnostics);
        let [diagnostic] = checked.diagnostics.as_slice() else {
            panic!("{:?}", checked.diagnostics)
        };
        assert_eq!(diagnostic.code(), Code::ModuleCycle);
        assert_eq!(diagnostic.file().unwrap().path(), path);
        assert_eq!(diagnostic.file().unwrap().text(), Some(test));
        let span = diagnostic.span().unwrap();
        assert_eq!(&test[span.start as usize..span.end as usize], "import Run");
    }

    #[test]
    fn frozen_frontend_editor_registration_uses_capture_allowance_and_defers_parser() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        let dir = project(&[
            ("main.mpl", "fn main() do nil end\n"),
            ("util.mpl", "pub fn one() -> Int do 1 end\n"),
            (
                "tests/one.test.mpl",
                "test(\"one\") do\n  assert(true)\nend\n",
            ),
        ]);
        let root = dir.path().canonicalize().unwrap();
        let overlays = BTreeMap::new();
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(30);
        let work = |units| WorkControl::editor(&cancelled, deadline, units);
        let measured = work(512 * 1024);
        let frozen = FrozenProject::capture(&root, &overlays, &measured).unwrap();
        let after_capture = measured.remaining_allowance().unwrap();
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::Original, &measured),
            Err(FrozenCheckError::Deferred(FrozenStage::ParseAndLink))
        ));
        let registration_units = after_capture - measured.remaining_allowance().unwrap();
        assert!(registration_units > 1);
        let capture_units = 512 * 1024 - after_capture;
        let limited = work(capture_units + 1);
        let frozen = FrozenProject::capture(&root, &overlays, &limited).unwrap();
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::Original, &limited),
            Err(FrozenCheckError::Stopped(WorkStopped::Allowance))
        ));
        assert_eq!(limited.checkpoint(), Err(WorkStopped::Allowance));

        let no_revalidation = work(capture_units + registration_units);
        let frozen = FrozenProject::capture(&root, &overlays, &no_revalidation).unwrap();
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::Original, &no_revalidation),
            Err(FrozenCheckError::Deferred(FrozenStage::ParseAndLink))
        ));
        assert!(matches!(
            frozen.revalidate(&overlays, &no_revalidation),
            Err(crate::project::snapshot::CaptureError::Stopped(
                WorkStopped::Allowance
            ))
        ));
        frozen.revalidate(&overlays, &measured).unwrap();
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::SelectedTest, &measured),
            Err(FrozenCheckError::Deferred(FrozenStage::TestNotCaptured))
        ));

        let test = FrozenProject::capture_test(
            &root,
            Path::new("tests/one.test.mpl"),
            &overlays,
            &measured,
        )
        .unwrap();
        assert!(matches!(
            check_frozen(&test, FrozenTarget::SelectedTest, &measured),
            Err(FrozenCheckError::Deferred(FrozenStage::TestPreprocessing))
        ));
        cancelled.store(true, Ordering::Release);
        assert!(matches!(
            check_frozen(&frozen, FrozenTarget::Original, &measured),
            Err(FrozenCheckError::Stopped(WorkStopped::Cancelled))
        ));
    }

    #[test]
    fn frozen_frontend_holds_native_dependency_inputs() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().canonicalize().unwrap();
        let root = workspace.join("app");
        let dep = workspace.join("dep");
        write(
            &root,
            "mesh.toml",
            &format!("{MANIFEST}[dependencies]\ndep = {{ path = \"../dep\" }}\n"),
        );
        write(&root, "main.mpl", "fn main() do nil end\n");
        write(
            &dep,
            "mesh.toml",
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n[native]\nabi = 1\n",
        );
        write(&dep, "util.mpl", "pub fn one() -> Int do 1 end\n");
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            std::time::Instant::now() + std::time::Duration::from_secs(30),
            512 * 1024,
        );
        assert!(matches!(
            FrozenProject::capture(&root, &BTreeMap::new(), &work),
            Err(crate::project::snapshot::CaptureError::Deferred(
                "native binding input capture"
            ))
        ));
    }

    /// The code and file name of each diagnostic, in order, once each.
    fn found(frontend: &Frontend) -> Vec<(&'static str, String)> {
        let mut found: Vec<_> = frontend
            .diagnostics
            .iter()
            .map(|d| {
                let file = d.file().map_or_else(String::new, |file| {
                    file.path()
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                });
                (d.code().id(), file)
            })
            .collect();
        found.dedup();
        found
    }

    fn found_in(root: &Path) -> Vec<(&'static str, String)> {
        found(&check(Target::Project { root }, &CheckOptions::cli()))
    }

    #[test]
    fn native_declaration_outside_a_binding_points_to_the_decorator() {
        let source = "@native(\"mesh_math_add\")\npub fn add(left :: Int, right :: Int) -> Int\n";
        let path = Path::new("project/main.mpl");
        let checked = check(Target::Source { path, text: source }, &CheckOptions::cli());
        let [error] = checked.diagnostics.as_slice() else {
            panic!("expected one diagnostic, got {:?}", checked.diagnostics);
        };
        assert_eq!(error.code().id(), "M0302");
        assert_eq!(error.file().unwrap().path(), path);
        let span = error.span().unwrap();
        assert_eq!(
            &source[span.start as usize..span.end as usize],
            "@native(\"mesh_math_add\")"
        );
    }

    #[test]
    fn a_parse_error_is_not_followed_by_the_errors_it_causes() {
        let dir = project(&[
            (
                "main.mpl",
                "from Util import helper\n\nfn main() do\n  let n :: Int = helper()\nend\n",
            ),
            ("util.mpl", "pub fn helper( -> Int do\n  1\nend\n"),
            (
                "other.mpl",
                "pub fn other() -> Int do\n  \"not an Int\"\nend\n",
            ),
        ]);
        // `main` imports the module that does not parse, so it is not
        // checked; `other` does not, so its error is still reported.
        assert_eq!(
            found_in(dir.path()),
            [
                ("E0001", "other.mpl".to_string()),
                ("P0001", "util.mpl".to_string()),
            ]
        );
    }

    #[test]
    fn root_main_import_diagnostics_follow_parse_errors() {
        for source in [
            "from Main import private retry\n",
            "from Main import *\n",
            "from Main import\n",
        ] {
            let parse = mesh_parser::parse(source);
            assert!(!parse.ok(), "{source}");
            let dir = project(&[
                (
                    "main.mpl",
                    "fn retry() -> Bool = true\nfn main() do nil end\n",
                ),
                ("util.mpl", source),
            ]);
            let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
            assert_eq!(
                found(&frontend),
                [("P0001", "util.mpl".to_string())],
                "{source}: {:?}",
                frontend.diagnostics
            );
            assert!(frontend.analysis.is_some());
        }
    }

    #[test]
    fn root_main_import_errors_do_not_hide_independent_diagnostics() {
        let dir = project(&[
            ("main.mpl", "fn main() do nil end\n"),
            ("first.mpl", "import Main\n"),
            ("second.mpl", "from Main import value\n"),
            ("broken.mpl", "from Main import *\n"),
            ("other.mpl", "pub fn value() -> Int = \"wrong\"\n"),
        ]);
        let target = Target::Project { root: dir.path() };
        let frontend = check(target, &CheckOptions::cli());
        let mut diagnostics = found(&frontend);
        diagnostics.sort_unstable();
        assert_eq!(
            diagnostics,
            [
                ("E0001", "other.mpl".to_string()),
                ("E0031", "first.mpl".to_string()),
                ("E0031", "second.mpl".to_string()),
                ("P0001", "broken.mpl".to_string()),
            ]
        );
        assert!(frontend.analysis.is_some());
        let overlays = HashMap::from([(
            dir.path().join("first.mpl").canonicalize().unwrap(),
            "from Main import *\n".to_string(),
        )]);
        let frontend = check(target, &CheckOptions::editor(&overlays));
        let mut diagnostics = found(&frontend);
        diagnostics.sort_unstable();
        assert_eq!(
            diagnostics,
            [
                ("E0001", "other.mpl".to_string()),
                ("E0031", "second.mpl".to_string()),
                ("P0001", "broken.mpl".to_string()),
                ("P0001", "first.mpl".to_string()),
            ]
        );
        assert!(frontend.analysis.is_some());
    }

    #[test]
    fn root_main_import_in_a_test_file_points_to_the_written_source() {
        let test = "import Main\n\ntest(\"example\") do\n  assert(true)\nend\n";
        let dir = project(&[
            ("main.mpl", "fn main() do nil end\n"),
            ("tests/example.test.mpl", test),
        ]);
        let path = dir.path().join("tests/example.test.mpl");
        let frontend = check(
            Target::TestFile {
                root: dir.path(),
                test: &path,
            },
            &CheckOptions::cli(),
        );
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.code(), Code::ModuleNotFound);
        assert_eq!(d.file().unwrap().path(), path);
        assert_eq!(d.file().unwrap().text(), Some(test));
        assert_eq!(d.line(), Some(1));
        assert!(frontend.analysis.is_some());
    }

    #[test]
    fn a_parse_error_keeps_its_related_span() {
        let text = "logic do\n  x\n";
        let frontend = check(
            Target::Source {
                path: Path::new("proof.mpl"),
                text,
            },
            &CheckOptions::cli(),
        );
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.code(), Code::MissingEnd);
        assert_eq!(d.labels()[0].message(), "block opened here");
        assert_eq!(d.labels()[0].span(), Span::new(6, 8));
    }

    #[test]
    fn a_test_file_structure_error_is_at_its_block_in_the_test_file() {
        let test = "describe(\"g\") do\n  teardown do\n    1\n  end\n  teardown do\n    2\n  end\n  test(\"a\") do\n    assert(true)\n  end\nend\n";
        let dir = project(&[("main.mpl", "fn main() do\nend\n"), ("g.test.mpl", test)]);
        let path = dir.path().join("g.test.mpl");
        let frontend = check(
            Target::TestFile {
                root: dir.path(),
                test: &path,
            },
            &CheckOptions::cli(),
        );
        assert!(frontend.analysis.is_none());
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.code(), Code::TestFileSyntax);
        assert_eq!(d.file().map(SourceFile::path), Some(path.as_path()));
        assert_eq!(d.line(), Some(5));
        let second = test.rfind("teardown").unwrap() as u32;
        assert_eq!(d.span(), Some(Span::new(second, second + 8)));
        assert_eq!(d.labels()[0].message(), "its first `teardown`");
        assert_eq!(
            d.labels()[0].span().start,
            test.find("teardown").unwrap() as u32
        );
    }

    #[test]
    fn diagnostics_are_ordered_by_file_in_compilation_order_then_position() {
        let dir = project(&[
            (
                "main.mpl",
                "from Util import helper\n\nfn main() do\n  let a :: Int = \"a\"\n  let b :: Int = helper()\nend\n",
            ),
            (
                "util.mpl",
                "pub fn helper() -> String do\n  \"h\"\nend\n\nfn unused() -> Int do\n  \"u\"\nend\n",
            ),
        ]);
        let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        let at: Vec<_> = frontend
            .diagnostics
            .iter()
            .map(|d| {
                (
                    d.file().unwrap().path().file_name().unwrap().to_owned(),
                    d.line(),
                )
            })
            .collect();
        assert_eq!(
            at,
            [
                ("util.mpl".into(), Some(6)),
                ("main.mpl".into(), Some(4)),
                ("main.mpl".into(), Some(5)),
            ]
        );
    }

    #[test]
    fn modules_are_compared_only_once_they_are_free_of_errors() {
        let duplicate = "module A do\n  pub fn count() do\n    1\n  end\nend\n\nmodule B do\n  pub fn count() do\n    2\n  end\nend\n";
        let source = |text| Target::Source {
            path: Path::new("main.mpl"),
            text,
        };
        let codes = |text| -> Vec<&str> {
            check(source(text), &CheckOptions::cli())
                .diagnostics
                .iter()
                .map(|d| d.code().id())
                .collect()
        };
        assert_eq!(codes(duplicate), ["E0103"]);
        let with_type_error = format!("{duplicate}\nfn main() do\n  let n :: Int = \"n\"\nend\n");
        assert_eq!(codes(&with_type_error), ["E0001"]);
    }

    #[test]
    fn public_function_base_names_are_unique_across_modules() {
        let one = "pub fn score(n :: Int) -> Int = n\n";
        let two = "pub fn score(n :: Int, m :: Int) -> Int = n+m\n";
        let three = "pub fn score(n :: Int, m :: Int, k :: Int) -> Int = n+m+k\n";
        let one_two = format!("{one}{two}");
        let two_three = format!("{two}{three}");
        let underscore = "pub fn score__7(n :: Int) -> Int = n\n";
        for (a, b, name) in [
            (one, one, "score"),
            (one, two, "score"),
            (&one_two, one, "score"),
            (one, &one_two, "score"),
            (&one_two, three, "score"),
            (&one_two, &one_two, "score"),
            (&one_two, &two_three, "score"),
            (underscore, underscore, "score__7"),
        ] {
            let dir = project(&[
                ("a.mpl", a),
                ("b.mpl", b),
                ("main.mpl", "fn main() do nil end\n"),
            ]);
            let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
            let [d] = frontend.diagnostics.as_slice() else {
                panic!(
                    "expected one duplicate base-name diagnostic for {a:?}, {b:?}; got {:?}",
                    frontend.diagnostics
                );
            };
            assert_eq!(d.code(), Code::DuplicatePubFnAcrossModules);
            assert_eq!(
                d.message(),
                format!("public function `{name}` is defined in more than one module")
            );

            let mut actual = vec![(
                d.file()
                    .unwrap()
                    .path()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap(),
                d.span().unwrap(),
            )];
            actual.extend(d.labels().iter().map(|label| {
                (
                    label
                        .file()
                        .unwrap()
                        .path()
                        .file_name()
                        .unwrap()
                        .to_str()
                        .unwrap(),
                    label.span(),
                )
            }));
            let mut expected = Vec::new();
            for (file, source) in [("a.mpl", a), ("b.mpl", b)] {
                for (offset, _) in source.match_indices(&format!("fn {name}(")) {
                    let start = (offset + 3) as u32;
                    expected.push((file, Span::new(start, start + name.len() as u32)));
                }
            }
            actual.sort_by_key(|(file, span)| (*file, span.start));
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn public_function_base_names_allow_local_overloads_and_distinct_names() {
        let dir = project(&[
            ("a.mpl", "pub fn score(n :: Int) -> Int = n\npub fn score(n :: Int, m :: Int) -> Int = n+m\nfn helper(n :: Int) -> Int = n\n"),
            ("b.mpl", "pub fn score__7(n :: Int) -> Int = n\nfn score(n :: Int) -> Int = n\nfn helper(n :: Int) -> Int = n\n"),
            ("main.mpl", "fn main() do nil end\n"),
        ]);
        let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        assert!(
            frontend.diagnostics.is_empty(),
            "{:?}",
            frontend.diagnostics
        );
    }

    #[test]
    fn public_function_names_still_require_distinct_export_symbols() {
        let dir = project(&[
            ("a.mpl", "pub fn score(n :: Int) -> Int = n\npub fn score(n :: Int, m :: Int) -> Int = n+m\n"),
            ("b.mpl", "pub fn score__1(n :: Int) -> Int = n\n"),
            ("main.mpl", "fn main() do nil end\n"),
        ]);
        let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.code(), Code::DuplicatePubFnAcrossModules);
        assert_eq!(d.file().unwrap().path().file_name().unwrap(), "a.mpl");
        assert_eq!(d.span(), Some(Span::new(7, 12)));
        let [label] = d.labels() else {
            panic!("{:?}", d.labels())
        };
        assert_eq!(label.file().unwrap().path().file_name().unwrap(), "b.mpl");
        assert_eq!(label.span(), Span::new(7, 15));
    }

    #[test]
    fn a_project_that_does_not_load_says_why() {
        let dir = project(&[
            ("main.mpl", "fn main() do\nend\n"),
            ("a.mpl", "import B\n"),
            ("b.mpl", "import A\n"),
        ]);
        let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        assert!(frontend.analysis.is_none());
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert!(
            d.message().contains("Circular dependency"),
            "{}",
            d.message()
        );

        let missing = dir.path().join("missing");
        let frontend = check(Target::Project { root: &missing }, &CheckOptions::cli());
        assert!(frontend.diagnostics[0].message().contains("does not exist"));
    }

    #[test]
    fn an_editor_reads_its_open_documents_in_place_of_their_files() {
        let dir = project(&[("main.mpl", "fn main() do\n  let n :: Int = \"n\"\nend\n")]);
        let root = dir.path().canonicalize().unwrap();
        assert_eq!(found_in(&root), [("E0001", "main.mpl".to_string())]);
        let overlays = HashMap::from([(
            root.join("main.mpl"),
            "fn main() do\n  let n :: Int = 1\nend\n".to_string(),
        )]);
        let frontend = check(
            Target::Project { root: &root },
            &CheckOptions::editor(&overlays),
        );
        assert_eq!(found(&frontend), []);
    }

    #[test]
    fn a_test_file_is_checked_as_meshc_test_builds_it() {
        let test =
            "from Greeting import message\n\ntest(\"greets\") do\n  assert_eq(message(), 1)\nend\n";
        let dir = project(&[
            ("main.mpl", "fn main() do\nend\n"),
            (
                "greeting.mpl",
                "pub fn message() -> String do\n  \"hi\"\nend\n",
            ),
            ("tests/greeting.test.mpl", test),
        ]);
        let path = dir.path().join("tests/greeting.test.mpl");
        let frontend = check(
            Target::TestFile {
                root: dir.path(),
                test: &path,
            },
            &CheckOptions::cli(),
        );
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.file().unwrap().path(), path);
        assert_eq!(d.line(), Some(4));
        let analysis = frontend.analysis.unwrap();
        let modules = &analysis.project.graph.modules;
        assert!(modules
            .iter()
            .all(|module| module.path != Path::new("main.mpl")));
        let program = modules
            .iter()
            .find(|module| module.path == Path::new("tests/greeting.test.mpl"))
            .unwrap();
        assert!(program.is_entry);
    }

    /// A test file's diagnostics index it as written, though the program
    /// checked rewrote the header before the typo, moving its bytes: the
    /// span is the typo, and so is the edit's.
    #[test]
    fn a_test_files_spans_index_it_as_written() {
        let test = "fn count() -> Int = 1\n\ntest(\"typo\") do\n  assert(cuont() == 1)\nend\n";
        let dir = project(&[
            ("main.mpl", "fn main() do\nend\n"),
            ("tests/typo.test.mpl", test),
        ]);
        let path = dir.path().join("tests/typo.test.mpl");
        let frontend = check(
            Target::TestFile {
                root: dir.path(),
                test: &path,
            },
            &CheckOptions::cli(),
        );
        let [d] = frontend.diagnostics.as_slice() else {
            panic!("{:?}", frontend.diagnostics);
        };
        assert_eq!(d.code(), Code::UnboundVariable);
        assert_eq!(d.file().unwrap().text(), Some(test));
        let text = |span: Span| &test[span.start as usize..span.end as usize];
        assert_eq!(text(d.span().unwrap()), "cuont");
        assert_eq!(text(d.edits()[0].span()), "cuont");
        assert_eq!((d.line(), d.col()), (Some(4), Some(10)));
    }

    #[test]
    fn report_hands_back_the_analysis_unless_an_error_was_reported() {
        let mut out = Vec::new();
        let mut reporter = Reporter::new(mesh_diagnostics::Format::Json, &mut out);
        let warning = "fn main() do\n  let n = case 1 do\n    _ -> 0\n    1 -> 2\n  end\n  println(\"#{n}\")\nend\n";
        let checked = check(
            Target::Source {
                path: Path::new("main.mpl"),
                text: warning,
            },
            &CheckOptions::cli(),
        );
        assert!(!checked.has_errors());
        assert!(checked.report(&mut reporter).is_ok());
        let error = check(
            Target::Source {
                path: Path::new("main.mpl"),
                text: "fn main() do\n  let = 1\nend\n",
            },
            &CheckOptions::cli(),
        );
        assert!(error.has_errors());
        let errors = error.diagnostics.len() as u32;
        assert!(error.report(&mut reporter).is_err());
        assert_eq!(
            reporter.finish(),
            mesh_diagnostics::Summary {
                errors,
                warnings: 1
            }
        );
    }

    #[test]
    fn each_file_that_parsed_is_lintable_once() {
        let dir = project(&[
            (
                "main.mpl",
                "import Geo\n\nmodule Geo do\n  pub fn area() = 1\nend\n\nfn main() do\nend\n",
            ),
            ("broken.mpl", "fn broken( do\n"),
        ]);
        let frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        let files: Vec<_> = frontend
            .lintable()
            .map(|(_, file)| file.path().file_name().unwrap().to_owned())
            .collect();
        assert_eq!(files, ["main.mpl"]);
    }

    #[test]
    fn a_test_file_is_lintable_as_written() {
        let test = "describe(\"group\") do\n  test(\"one\") do\n    assert(true)\n  end\nend\n";
        let dir = project(&[
            ("main.mpl", "fn main() do\nend\n"),
            ("tests/group.test.mpl", test),
        ]);
        let path = dir.path().join("tests/group.test.mpl");
        let target = Target::TestFile {
            root: dir.path(),
            test: &path,
        };
        let frontend = check(target, &CheckOptions::cli());
        assert!(
            frontend.diagnostics.is_empty(),
            "{:?}",
            frontend.diagnostics
        );
        let files: Vec<_> = frontend
            .lintable()
            .map(|(parse, file)| {
                (
                    file.path().to_owned(),
                    file.text(),
                    parse.syntax().to_string(),
                )
            })
            .collect();
        // The test program takes the entry's place, as `meshc test` builds
        // it: `main.mpl` is not checked with it.
        assert_eq!(files, [(path, Some(test), test.to_owned())]);
    }

    #[test]
    fn extended_diagnostics_take_their_place_in_file_and_span_order() {
        let dir = project(&[
            (
                "main.mpl",
                "import Util\n\nfn main() do\n  let n :: Int = \"one\"\nend\n",
            ),
            ("util.mpl", "pub fn helper() -> Int do\n  \"h\"\nend\n"),
        ]);
        let mut frontend = check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        let file = |name: &str| {
            frontend
                .analysis
                .as_ref()
                .unwrap()
                .files
                .iter()
                .find(|file| file.path().ends_with(name))
                .unwrap()
                .clone()
        };
        // One before the file's type error, at `import`; one after it, at
        // the last `end`.
        let at = |file: SourceFile, start: usize| {
            let span = Span::new(start as u32, start as u32 + 3);
            Diagnostic::in_file(Code::BoolComparison, &file, "late").at(span, "")
        };
        let util = file("util.mpl");
        let last_end = util.text().unwrap().rfind("end").unwrap();
        frontend.extend([at(file("main.mpl"), 0), at(util, last_end)]);
        let order: Vec<_> = frontend
            .diagnostics
            .iter()
            .map(|d| {
                let name = d.file().unwrap().path().file_name().unwrap().to_owned();
                (name.into_string().unwrap(), d.code().id())
            })
            .collect();
        assert_eq!(
            order,
            [
                ("util.mpl".to_owned(), "E0001"),
                ("util.mpl".to_owned(), "L0004"),
                ("main.mpl".to_owned(), "L0004"),
                ("main.mpl".to_owned(), "E0001"),
            ]
        );
    }
}
