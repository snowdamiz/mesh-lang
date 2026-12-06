//! The frontend every tool shares: load a project, parse and type-check its
//! modules, and run the checks that need the whole project. `meshc check`,
//! `meshc build`, `meshc test`, and the language server all call [`check`],
//! so an editor shows exactly what the compiler reports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use mesh_common::module_graph::ModuleId;
use mesh_common::span::Span;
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
use crate::project::{self, CheckedProject, ProjectData};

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
    /// The entry module's path, relative to the project root.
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
        Ok(loaded) => analyze(loaded, options),
        Err(diagnostic) => Frontend {
            diagnostics: vec![diagnostic],
            analysis: None,
        },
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
    /// Where the test program's spans are in the test file as written.
    test_map: Option<mesh_diagnostics::SourceMap>,
}

/// The project at `root`; with `entry_text`, its entry module read as that
/// text.
fn load(
    root: &Path,
    package: &Path,
    options: &CheckOptions<'_>,
    entry_text: Option<&str>,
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
        &|path| match (entry_text, &entry_file) {
            (Some(text), Some(entry)) if path == entry => Ok(text.to_string()),
            _ => options.read(path),
        },
    )?;
    Ok(Loaded {
        root: root.to_path_buf(),
        manifest,
        entry,
        native_bindings,
        project,
        test_file: None,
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
    let program = mesh_parser::test_harness::preprocess_test_source(&source)
        .map_err(|error| error.to_diagnostic(&written))?;
    let mut loaded = load(root, root, &options, Some(&program.text))?;
    loaded.test_file = Some((mesh_parser::parse(&source), written));
    loaded.test_map = Some(program.map);
    let project = &mut loaded.project;
    if let Some(entry) = &loaded.entry {
        // The entry's module, and those of the module blocks in it, are
        // the program's now.
        for module in &mut project.graph.modules {
            if module.path == *entry {
                module.path = path.clone();
            }
        }
        return Ok(loaded);
    }
    let parse = mesh_parser::parse(&program.text);
    let id = project.graph.add_module("Main".to_string(), path, false);
    for import in project::extract_imports(&parse.tree()) {
        if let Some(dependency) = project.graph.resolve(&import) {
            project.graph.add_dependency(id, dependency);
        }
    }
    project.compilation_order.push(id);
    project.module_sources.push(program.text);
    project.module_parses.push(parse);
    Ok(loaded)
}

fn analyze(loaded: Loaded, options: &CheckOptions<'_>) -> Frontend {
    let Loaded {
        root,
        manifest,
        entry,
        native_bindings,
        project,
        test_file,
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
    let checked = project::check_project(&project, options.test_builtins);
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
            !file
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
