use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{ReportResult, ReportText};
use mesh_codegen::mir::{MirFunction, MirModule, MirSourceId, MirSourceSpan};
use mesh_common::module_graph::ModuleId;
use mesh_common::span::{LineIndex, Span};
use mesh_diagnostics::{Code, Diagnostic, Failed, Reporter, SourceFile};
use mesh_parser::ast::expr::Expr;
use mesh_parser::ast::item::{Block, FnDef, Item, LetBinding};
use mesh_parser::law::{
    LawContextImport, LawDeclaration, LawFile, LawImport, LawPremise, LawProof, ProofTerm,
};
use mesh_parser::{AstNode, SyntaxKind, SyntaxNode};
use mesh_pkg::project::{laws, CheckedProject, ProjectData};
use mesh_typeck::ty::Ty;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::verify_native::{self, NativeArtifact};
use crate::verify_proof;
use crate::verify_solver::{self, Verdict};
use mesh_verify_core::dependent_replay::{DependentArtifact, DependentRequirement};
use mesh_verify_core::list_replay::ListArtifact;
use mesh_verify_core::proof::{
    Declaration as NativeDeclaration, DeclarationId as NativeDeclarationId,
    Evidence as NativeEvidence, Proposition as NativeProposition,
};
use mesh_verify_core::proof_replay::{ProofArtifact, ProofRequirement};
use mesh_verify_core::replay::Requirement;

#[path = "verify_adjacent.rs"]
mod adjacent_checkpoint;
#[cfg(test)]
#[path = "verify_adjacent_lean.rs"]
mod adjacent_lean;
#[path = "verify_logic.rs"]
mod logic;
#[path = "verify_private_helpers.rs"]
mod private_helpers;
pub(crate) use logic::EntryLogic;

pub(crate) enum BuildProofs<'a> {
    Native,
    Capture(&'a [&'a Path], &'a mut EntryLogic),
    Test(&'a EntryLogic),
}

fn source_ids(
    project: &ProjectData,
) -> std::collections::HashMap<*const mesh_parser::Parse, MirSourceId> {
    project
        .module_parses
        .iter()
        .enumerate()
        .map(|(index, parse)| (std::ptr::from_ref(parse), MirSourceId(index)))
        .collect()
}

/// Lower the same project that will be built, retaining verifier metadata only
/// when a source module declares an embedded proof obligation.
/// `files` holds each module's file by module id.
pub(crate) fn lower_for_build(
    project: &ProjectData,
    checked: &mut CheckedProject,
    files: &[SourceFile],
    package: &str,
    mode: BuildProofs<'_>,
    reporter: &mut Reporter,
) -> Result<Vec<MirModule>, Failed> {
    let mut proofs = logic::PackagePrograms::default();
    if let BuildProofs::Test(entry) = &mode {
        if project
            .graph
            .modules
            .iter()
            .zip(&project.module_parses)
            .any(|(module, parse)| {
                module.dependency_root.is_none() && parse.tree().logic_blocks().next().is_some()
            })
        {
            entry
                .add_to(&mut proofs.root, project, checked)
                .reported(reporter)?;
        }
    }
    proofs
        .add_project_blocks(project, checked, files)
        .reported(reporter)?;
    let inventory = proofs
        .inventory(package)
        .reported_as(Code::LawBindingUnresolved, reporter)?;
    let sources = source_ids(project);
    let source_id = |parse: &mesh_parser::Parse| sources.get(&std::ptr::from_ref(parse)).copied();
    if inventory.is_empty()
        && !checked.typeck.iter().any(|module| {
            !module.proof_values.is_empty() || module.types.values().any(Ty::contains_proof)
        })
    {
        return crate::lower_checked_modules(project, checked, source_id, files, None, reporter)
            .reported(reporter);
    }

    let mut lowering = proofs.verification_lowering();
    let modules = crate::lower_checked_modules(
        project,
        checked,
        source_id,
        files,
        Some(&mut lowering),
        reporter,
    )
    .reported(reporter)?;
    if inventory.is_empty() {
        return Ok(modules);
    }
    let backend = match std::env::var("MESH_VERIFY_BUILD_BACKEND") {
        Ok(value) if value == "native" => Backend::Native,
        Ok(value) if value == "reference" => Backend::Reference,
        Err(std::env::VarError::NotPresent) => Backend::Native,
        _ => {
            return Err(reporter.fail(Diagnostic::new(
                Code::InvalidArguments,
                "MESH_VERIFY_BUILD_BACKEND must be `reference` or `native`",
            )))
        }
    };
    for group in inventory {
        let result = match backend {
            Backend::Reference => group.program.verify(
                project,
                checked,
                &modules,
                &lowering.signatures,
                verify_proof::Settings {
                    emit: None,
                    verdict: false,
                },
            ),
            Backend::Native => (|| {
                let deadline = verify_native::deadline_for(30_000)?;
                verify_native::remaining(deadline)?;
                group.program.native_selected_evidence(
                    project,
                    checked,
                    &modules,
                    &lowering.signatures,
                    package,
                )?;
                verify_native::remaining(deadline)?;
                Ok(())
            })(),
        };
        result
            .map_err(|failure| {
                let mut sources = project_sources(project, files);
                if let BuildProofs::Test(entry) = &mode {
                    sources.extend(entry.diagnostic_sources().clone());
                }
                law_diagnostic(
                    failure.code,
                    failure.reason,
                    failure.location.as_ref(),
                    &sources,
                )
            })
            .reported(reporter)?;
    }
    if let BuildProofs::Capture(paths, output) = mode {
        *output = EntryLogic::capture(
            &proofs.root,
            project,
            checked,
            &modules,
            &lowering.signatures,
            files,
            paths,
            backend,
            package,
        )
        .map_err(|failure| {
            law_diagnostic(
                failure.code,
                failure.reason,
                failure.location.as_ref(),
                &project_sources(project, files),
            )
        })
        .reported(reporter)?;
    }
    Ok(modules)
}

const INVENTORY_VERSION: u32 = 1;

/// The native backend is the default; reference is an explicit alternative.
/// Neither backend falls back to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Backend {
    Reference,
    Native,
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    Verify(Backend),
    Replay(&'a NativeArtifact),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Target {
    package: String,
    module: String,
    function: String,
    arity: usize,
    signature: String,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}::{}.{}/{} {}",
            self.package, self.module, self.function, self.arity, self.signature
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Location {
    path: String,
    line: u32,
    column: u32,
    start: u32,
    end: u32,
}

impl Location {
    fn new(path: &str, lines: &LineIndex, span: Span) -> Self {
        let (line, column) = lines.line_col(span.start);
        Self {
            path: path.to_owned(),
            line,
            column,
            start: span.start,
            end: span.end,
        }
    }

    fn span(&self) -> Span {
        Span::new(self.start, self.end)
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.path, self.line, self.column)
    }
}

#[derive(Serialize, Deserialize)]
struct InventoryEntry {
    target: Target,
    #[serde(skip)]
    legacy_target: Option<Target>,
    access: Access,
    requirement_digest: String,
    location: Location,
    declaration: Location,
}

impl InventoryEntry {
    fn native_requirement(&self) -> Requirement {
        Requirement {
            package: self.target.package.clone(),
            module: self.target.module.clone(),
            function: self.target.function.clone(),
            arity: self.target.arity,
            signature: self.target.signature.clone(),
            access: self.access.as_str().to_owned(),
            requirement_digest: self.requirement_digest.clone(),
        }
    }

    fn is_replay_target(&self, requirement: &Requirement) -> bool {
        self.target.package == requirement.package
            && self.target.module == requirement.module
            && self.target.function == requirement.function
            && self.target.arity == requirement.arity
            && self.target.signature == requirement.signature
    }
}

#[derive(Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Access {
    Public,
    Private,
    Theorem,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Theorem => "theorem",
        }
    }
}

struct BoundLaw {
    entry: InventoryEntry,
    module_id: ModuleId,
    symbol: String,
    source_symbol: String,
    signature: Ty,
    expected: mesh_parser::Parse,
    expected_types: mesh_typeck::TypeckResult,
    // Original law-file bytes shared with diagnostics, and the uniquely
    // selected target import. Neither enters the legacy requirement digest.
    law_source: SourceFile,
    target_import_span: Span,
    context: Option<CheckedLawContext>,
    helpers: Vec<private_helpers::BoundHelper>,
    premise: Option<BoundPremise>,
    proof: Option<BoundProof>,
}

/// Selection is retained from binding, not recovered by MIR name. The
/// registry is a snapshot of just the selected checked public exports.
struct CheckedLawContext {
    owner: ModuleId,
    module: String,
    selected: mesh_typeck::TypeRegistry,
    nominal_owners: BTreeMap<String, SelectedNominalOwner>,
    digest_bindings: BTreeMap<String, serde_json::Value>,
}

struct SelectedNominalOwner {
    id: ModuleId,
    module: String,
    dependency: Option<mesh_pkg::project::DirectPathContextOwner>,
}

struct BoundPremise {
    owner: ModuleId,
    source_symbol: String,
    symbol: String,
    signature: Ty,
    declaration: Location,
    cst_digest: String,
}

struct BoundProof {
    term: ProofTerm,
    location: Location,
}

#[derive(Serialize)]
struct LawReport<'a> {
    #[serde(flatten)]
    entry: &'a InventoryEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    proof_location: Option<&'a Location>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsupported_at: Option<Location>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assurance: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_request: Option<mesh_verify_core::adjacent_reference::RequestReport>,
    #[serde(skip)]
    failure_code: Option<Code>,
}

#[derive(Deserialize)]
struct Baseline {
    schema_version: u32,
    laws: Vec<InventoryEntry>,
}

#[derive(Serialize)]
struct PreservationChange<'a> {
    target: &'a Target,
    change: &'static str,
    old_location: &'a Location,
    new_location: Option<&'a Location>,
}

pub(crate) fn run(
    project_dir: &Path,
    list: bool,
    json: bool,
    preserve: Option<&Path>,
    proof_settings: verify_proof::Settings<'_>,
    backend: Backend,
    reporter: &mut Reporter,
) -> Result<(), Failed> {
    run_mode(
        project_dir,
        list,
        json,
        preserve,
        proof_settings,
        Mode::Verify(backend),
        reporter,
        &mut |report| println!("{report}"),
    )
}

pub(crate) fn replay(
    path: &Path,
    project: Option<&Path>,
    preserve: Option<&Path>,
    json: bool,
    independent: bool,
    reporter: &mut Reporter,
) -> Result<(), Failed> {
    replay_with_report(
        path,
        project,
        preserve,
        json,
        independent,
        reporter,
        &mut |report| println!("{report}"),
    )
}

/// Capture the same replay JSON report at its emission boundary. The CLI
/// emits it to stdout; tests inspect the actual report from checked replay.
fn replay_with_report(
    path: &Path,
    project: Option<&Path>,
    preserve: Option<&Path>,
    json: bool,
    independent: bool,
    reporter: &mut Reporter,
    emit_report: &mut dyn FnMut(serde_json::Value),
) -> Result<(), Failed> {
    let artifact = verify_native::load_artifact(path)
        .map_err(|error| reporter.fail(Diagnostic::new(error.code, error.reason)))?;
    if independent {
        verify_native::check_independent(&artifact)
            .map_err(|error| reporter.fail(Diagnostic::new(error.code, error.reason)))?;
    }
    if let Some(project) = project {
        run_mode(
            project,
            false,
            json,
            preserve,
            verify_proof::Settings {
                emit: None,
                verdict: independent,
            },
            Mode::Replay(&artifact),
            reporter,
            emit_report,
        )
    } else {
        if json {
            emit_report(replay_report(
                &artifact,
                "not_checked",
                "verified",
                None,
                independent,
            ));
        } else {
            println!(
                "Native evidence replayed ({}); current project not checked; {}.",
                artifact.obligation_digest(),
                if independent {
                    "second native checker accepted"
                } else {
                    "not an independent verdict"
                }
            );
        }
        Ok(())
    }
}

fn replay_report(
    artifact: &NativeArtifact,
    project_match: &str,
    status: &str,
    preservation: Option<serde_json::Value>,
    independent: bool,
) -> serde_json::Value {
    let mut report = serde_json::json!({
        "format": "mesh-native-replay-report",
        "schema_version": 1,
        "status": status,
        "project_match": project_match,
        "assurance": if independent && status == "verified" { "native_second_checker" } else { "native_replay" },
        "independent_verdict": independent && status == "verified",
        "obligation_digest": artifact.obligation_digest(),
        "preservation": preservation,
    });
    match artifact {
        NativeArtifact::Scalar(artifact) => {
            report["requirement"] = serde_json::json!(artifact.requirement)
        }
        NativeArtifact::Adjacent(artifact) => {
            report["requirement"] = serde_json::json!(artifact.requirement);
            report["model_digest"] = serde_json::json!(artifact.model_digest());
            report["source_digest"] = serde_json::json!(artifact.source_digest_hex());
        }
        NativeArtifact::Proof(artifact) => {
            report["requirements"] = serde_json::json!(artifact.requirements)
        }
        NativeArtifact::List(artifact) => {
            report["requirement"] = serde_json::json!(artifact.requirement)
        }
        NativeArtifact::Dependent(artifact) => {
            report["requirements"] = serde_json::json!(artifact.requirements)
        }
    }
    report
}

fn run_mode(
    project_dir: &Path,
    list: bool,
    json: bool,
    preserve: Option<&Path>,
    proof_settings: verify_proof::Settings<'_>,
    mode: Mode<'_>,
    reporter: &mut Reporter,
    emit_report: &mut dyn FnMut(serde_json::Value),
) -> Result<(), Failed> {
    let project_dir = project_dir
        .canonicalize()
        .map_err(|error| {
            format!(
                "Failed to resolve project '{}': {error}",
                project_dir.display()
            )
        })
        .reported_as(Code::PathNotFound, reporter)?;
    let analysis = mesh_pkg::frontend::check(
        mesh_pkg::frontend::Target::Project { root: &project_dir },
        &mesh_pkg::frontend::CheckOptions::cli(),
    )
    .report(reporter)?;
    let files = laws::discover(&project_dir, analysis.manifest.as_ref())
        .reported_as(Code::PathNotFound, reporter)?;
    let sources = parse_law_files(&project_dir, &files.paths, reporter)?;
    verify_laws(
        &project_dir,
        analysis,
        &files.roots,
        sources,
        list,
        json,
        preserve,
        proof_settings,
        mode,
        reporter,
        emit_report,
    )
}

/// A discovered law file and what it parsed to.
struct LawSource {
    /// Its package-relative path with `/` separators.
    path: String,
    file: SourceFile,
    parsed: Parsed,
}

enum Parsed {
    Laws(LawFile),
    Logic(mesh_parser::logic::LogicFile),
}

/// Read and parse each law file. A syntax error is reported where it is in
/// its file (`P02xx`, or `P03xx` in a `logic` file).
fn parse_law_files(
    project_dir: &Path,
    paths: &[PathBuf],
    reporter: &mut Reporter,
) -> Result<Vec<LawSource>, Failed> {
    paths
        .iter()
        .map(|path| {
            let display = portable_path(path).reported_as(Code::PathNotFound, reporter)?;
            let full = project_dir.join(path);
            let text = mesh_pkg::project::read_file(&full).reported(reporter)?;
            let parsed = if mesh_parser::logic::is_logic_file(&text) {
                mesh_parser::logic::parse(&text).map(Parsed::Logic)
            } else {
                mesh_parser::law::parse(&text).map(Parsed::Laws)
            };
            let file = SourceFile::new(full, text);
            let parsed = parsed.map_err(|error| reporter.fail(error.to_diagnostic(&file)))?;
            Ok(LawSource {
                path: display,
                file,
                parsed,
            })
        })
        .collect()
}

fn named_proof_requirements(
    theorems: &[logic::Theorem],
    ids: &BTreeMap<String, NativeDeclarationId>,
    declarations: &[NativeDeclaration],
) -> Result<Vec<ProofRequirement>, verify_solver::EncodingError> {
    let declared: BTreeSet<_> = declarations
        .iter()
        .filter_map(|item| match item {
            NativeDeclaration::Theorem { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let mapped: BTreeSet<_> = ids.values().copied().collect();
    if theorems.len() != ids.len() || mapped.len() != ids.len() || mapped != declared {
        return Err(verify_native::replay_error(
            "native theorem identities do not cover the complete named inventory",
        ));
    }
    theorems
        .iter()
        .map(|theorem| {
            let id = ids
                .get(&theorem.entry.target.function)
                .copied()
                .ok_or_else(|| {
                    verify_native::replay_error(
                        "native theorem identity is missing from the checked evidence",
                    )
                })?;
            Ok(ProofRequirement {
                requirement: theorem.entry.native_requirement(),
                theorem: id,
            })
        })
        .collect()
}

fn result_proof_payload(
    entry: &InventoryEntry,
    proposition: NativeProposition,
    evidence: NativeEvidence,
) -> (Vec<ProofRequirement>, Vec<NativeDeclaration>) {
    // A result law has a single closed proposition in its own environment.
    // The requirement key, not this local ID, binds it to the project target.
    let id = NativeDeclarationId {
        module: [0; 32],
        ordinal: 0,
    };
    (
        vec![ProofRequirement {
            requirement: entry.native_requirement(),
            theorem: id,
        }],
        vec![NativeDeclaration::Theorem {
            id,
            proposition,
            evidence,
        }],
    )
}

fn named_dependent_requirements(
    theorems: &[logic::Theorem],
    ids: &BTreeMap<String, mesh_verify_core::dependent::GlobalId>,
    declarations: &[mesh_verify_core::dependent::Declaration],
) -> Result<Vec<DependentRequirement>, verify_solver::EncodingError> {
    // Imported/library theorems may be present, but every user theorem must
    // map exactly once to a checked theorem in the user declaration owner.
    let mapped: BTreeSet<_> = ids.values().copied().collect();
    let owners: BTreeSet<_> = mapped.iter().map(|id| id.owner).collect();
    let declared: BTreeSet<_> = declarations
        .iter()
        .filter_map(|item| match item {
            mesh_verify_core::dependent::Declaration::Theorem { id, .. }
                if owners.contains(&id.owner) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    if theorems.len() != ids.len()
        || mapped.len() != ids.len()
        || owners.len() != 1
        || mapped != declared
    {
        return Err(verify_native::replay_error(
            "dependent theorem identities do not cover the complete named inventory",
        ));
    }
    theorems
        .iter()
        .map(|theorem| {
            let id = ids
                .get(&theorem.entry.target.function)
                .copied()
                .ok_or_else(|| {
                    verify_native::replay_error(
                        "dependent theorem identity is missing from the checked evidence",
                    )
                })?;
            Ok(DependentRequirement {
                requirement: theorem.entry.native_requirement(),
                theorem: id,
            })
        })
        .collect()
}

fn verify_laws(
    project_dir: &Path,
    analysis: mesh_pkg::frontend::Analysis,
    law_roots: &[PathBuf],
    sources: Vec<LawSource>,
    list: bool,
    json: bool,
    preserve: Option<&Path>,
    proof_settings: verify_proof::Settings<'_>,
    mode: Mode<'_>,
    reporter: &mut Reporter,
    emit_report: &mut dyn FnMut(serde_json::Value),
) -> Result<(), Failed> {
    let mesh_pkg::frontend::Analysis {
        manifest,
        project,
        mut checked,
        files: module_files,
        ..
    } = analysis;
    let package = manifest.as_ref().map_or_else(
        || {
            project_dir
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(".")
        },
        |manifest| manifest.package.name.as_str(),
    );
    let mut bound = BTreeMap::<_, BoundLaw>::new();
    let mut logic = logic::PackagePrograms::default();
    logic
        .add_project_blocks(&project, &checked, &module_files)
        .reported(reporter)?;
    let mut diagnostic_sources = project_sources(&project, &module_files);
    for source in &sources {
        diagnostic_sources.insert(source.path.clone(), source.file.clone());
    }
    for source in sources {
        let laws = match source.parsed {
            Parsed::Logic(file) => {
                logic
                    .root
                    .add_file(&project, &checked, &source.path, &source.file, file)
                    .reported(reporter)?;
                continue;
            }
            Parsed::Laws(file) => file,
        };
        for law in bind_file(
            package,
            &source.path,
            &source.file,
            laws,
            &project,
            &checked,
        )
        .reported(reporter)?
        {
            let target = &law.entry.target;
            let key = (target.module.clone(), target.function.clone(), target.arity);
            if let Some(previous) = bound.get(&key) {
                return Err(reporter.fail(law_diagnostic(
                    Code::LawBindingUnresolved,
                    format!(
                        "Duplicate law for `{target}` at {} and {}",
                        previous.entry.location, law.entry.location
                    ),
                    Some(&law.entry.location),
                    &diagnostic_sources,
                )));
            }
            bound.insert(key, law);
        }
    }

    let groups = logic
        .inventory(package)
        .reported_as(Code::LawBindingUnresolved, reporter)?;
    if bound.is_empty()
        && groups.is_empty()
        && preserve.is_none()
        && !matches!(mode, Mode::Replay(_))
    {
        return Err(reporter.fail(Diagnostic::new(Code::LawUnverified, "No laws found under the effective law roots")
            .with_repair("Declare a law under the effective law roots, or configure `[verify].law_roots` in the manifest.")));
    }
    let baseline = preserve.map(read_baseline).transpose().reported(reporter)?;
    let changes = baseline.as_ref().map(|base| {
        compare(
            base,
            bound.values().map(|law| &law.entry).chain(
                groups
                    .iter()
                    .flat_map(|group| group.theorems.iter().map(|theorem| &theorem.entry)),
            ),
        )
    });
    let replay_artifact = match mode {
        Mode::Replay(artifact) => Some(artifact),
        Mode::Verify(_) => None,
    };
    let replay_bound = replay_artifact.and_then(NativeArtifact::bound_requirement);
    let replay_named = replay_artifact.is_some_and(NativeArtifact::named_batch);
    // Named evidence binds the entire theorem set of exactly one package
    // program. Groups may share manifest names and local theorem spellings;
    // only the full checked target set uniquely selects the current group.
    let replay_group = if replay_named {
        let requests: Vec<_> = match replay_artifact.unwrap() {
            NativeArtifact::Proof(artifact) => artifact
                .requirements
                .iter()
                .map(|item| &item.requirement)
                .collect(),
            NativeArtifact::Dependent(artifact) => artifact
                .requirements
                .iter()
                .map(|item| &item.requirement)
                .collect(),
            _ => unreachable!("named artifact kind checked above"),
        };
        let mut matching = groups.iter().enumerate().filter(|(_, group)| {
            group.theorems.len() == requests.len()
                && requests.iter().all(|request| {
                    group
                        .theorems
                        .iter()
                        .any(|theorem| theorem.entry.is_replay_target(request))
                })
        });
        let first = matching.next().map(|(index, _)| index);
        if matching.next().is_none() {
            first
        } else {
            None
        }
    } else {
        None
    };
    if let Some(artifact) = replay_artifact {
        let found = if replay_named {
            replay_group.is_some()
        } else {
            replay_bound.is_some_and(|requirement| {
                bound
                    .values()
                    .any(|law| law.entry.is_replay_target(requirement))
            })
        };
        if !found {
            if json {
                emit_report(replay_report(
                    artifact,
                    "not_matched",
                    "unverified",
                    changes.as_ref().map(|changes| serde_json::json!({"preserved": changes.is_empty(), "changes": changes})),
                    proof_settings.verdict
                ));
            }
            return Err(reporter.fail(Diagnostic::new(
                Code::ProofReplayMismatch,
                if replay_named {
                    "native replay requirements do not match the checked project named theorem group"
                } else {
                    "native replay target does not match a current result law"
                },
            )));
        }
    }
    let native_backend =
        (!list && matches!(mode, Mode::Verify(Backend::Native))).then_some("native");
    let assurance = |verdict: &Option<Verdict>| {
        if native_backend.is_some() && matches!(verdict, Some(Verdict::Verified)) {
            Some(if proof_settings.verdict {
                "native_second_checker"
            } else {
                "native_checked"
            })
        } else {
            None
        }
    };
    let mut lowering = logic.verification_lowering();
    let program = if list || (bound.is_empty() && groups.is_empty()) {
        None
    } else {
        let source_ids = source_ids(&project);
        Some(crate::lower_checked_modules(
            &project,
            &mut checked,
            |parse| source_ids.get(&std::ptr::from_ref(parse)).copied(),
            &module_files,
            Some(&mut lowering),
            reporter,
        ))
    };
    let mut reports = bound
        .values()
        .filter(|law| {
            replay_artifact.is_none()
                || replay_bound.is_some_and(|requirement| law.entry.is_replay_target(requirement))
        })
        .map(|law| {
            let mut unsupported_at = None;
            let mut failure_code = None;
            let mut reference_request = None;
            let verdict = program.as_ref().map(|program| {
                let result = match program {
                    Ok(modules) => prove_with_reference_report(
                        law,
                        &project,
                        &checked,
                        modules,
                        &lowering.signatures,
                        proof_settings,
                        mode,
                        &mut reference_request,
                    ),
                    Err(error) => Err(verify_solver::EncodingError::new(
                        Code::LawUnverified,
                        crate::diagnostic_reason(error),
                    )),
                };
                result.unwrap_or_else(|error| {
                    failure_code = Some(error.code);
                    unsupported_at = error
                        .location
                        .and_then(|location| expression_location(law, &project, location))
                        .or_else(|| law.proof.as_ref().map(|proof| proof.location.clone()));
                    Verdict::Unverified {
                        reason: error.reason,
                    }
                })
            });
            let reference_request =
                reference_request.filter(|_| matches!(verdict, Some(Verdict::Verified)));
            LawReport {
                entry: &law.entry,
                proof_location: law.proof.as_ref().map(|proof| &proof.location),
                assurance: if reference_request.is_some() {
                    Some("reference_solver")
                } else {
                    assurance(&verdict)
                },
                verdict,
                unsupported_at,
                backend: if reference_request.is_some() {
                    Some("reference")
                } else {
                    native_backend
                },
                reference_request,
                failure_code,
            }
        })
        .collect::<Vec<_>>();

    for (group_index, group) in groups.iter().enumerate() {
        if replay_artifact.is_some() && replay_group != Some(group_index) {
            continue;
        }
        let logic_result = program.as_ref().map(|program| match program {
            Ok(modules) if replay_named => (|| {
                match (replay_artifact, group.program.native_selected_evidence(&project, &checked, modules, &lowering.signatures, package)?) {
                    (Some(NativeArtifact::Proof(artifact)), logic::SelectedNativeEvidence::FirstOrder((declarations, ids))) => {
                        let requirements = named_proof_requirements(&group.theorems, &ids, &declarations)?;
                        artifact.check_project(&requirements, &declarations).map_err(verify_native::replay_error)?;
                    }
                    (Some(NativeArtifact::Dependent(artifact)), logic::SelectedNativeEvidence::Dependent((declarations, ids), source_digest)) => {
                        let requirements = named_dependent_requirements(&group.theorems, &ids, declarations.as_slice())?;
                        match source_digest {
                            Some(digest) => artifact.check_project_bound(&requirements, declarations.as_slice(), digest),
                            None if artifact.source_model_digest.is_none() => artifact.check_project(&requirements, declarations.as_slice()),
                            None => return Err(verify_native::replay_error("unexpected executable model binding for a closed named proof batch").into()),
                        }.map_err(verify_native::replay_error)?;
                    }
                    _ => return Err(verify_native::replay_error("native replay calculus does not match the current named proof batch").into()),
                }
                Ok(())
            })(),
            Ok(modules) if native_backend.is_some() => (|| {
                let deadline = verify_native::deadline_for(30_000)?;
                verify_native::remaining(deadline)?;
                let evidence = group.program.native_selected_evidence(&project, &checked, modules, &lowering.signatures, package)?;
                verify_native::remaining(deadline)?;
                if proof_settings.verdict {
                    match &evidence {
                        logic::SelectedNativeEvidence::FirstOrder((declarations, ids)) => {
                            named_proof_requirements(&group.theorems, ids, declarations)?;
                            verify_native::check_independent_proof(declarations)?;
                        }
                        logic::SelectedNativeEvidence::Dependent((declarations, ids), _) => {
                            named_dependent_requirements(&group.theorems, ids, declarations.as_slice())?;
                            verify_native::check_independent_dependent(declarations.as_slice())?;
                        }
                    }
                    verify_native::remaining(deadline)?;
                }
                if let Some(directory) = proof_settings.emit {
                    match evidence {
                        logic::SelectedNativeEvidence::FirstOrder((declarations, ids)) => {
                            let requirements = named_proof_requirements(&group.theorems, &ids, &declarations)?;
                            let artifact = ProofArtifact::new(requirements, declarations).map_err(verify_native::replay_error)?;
                            verify_native::remaining(deadline)?;
                            verify_native::emit_proof_artifact(directory, &artifact)?;
                        }
                        logic::SelectedNativeEvidence::Dependent((declarations, ids), source_digest) => {
                            let requirements = named_dependent_requirements(&group.theorems, &ids, declarations.as_slice())?;
                            let artifact = DependentArtifact::new_encoded_from_checked(requirements, declarations, source_digest)
                                .map_err(verify_native::replay_error)?;
                            verify_native::remaining(deadline)?;
                            verify_native::emit_dependent_artifact(directory, &artifact)?;
                        }
                    }
                    verify_native::remaining(deadline)?;
                }
                Ok(())
            })(),
            Ok(modules) => group.program.verify(
                &project,
                &checked,
                modules,
                &lowering.signatures,
                proof_settings,
            ),
            Err(error) => Err(verify_solver::EncodingError::new(
                Code::LawUnverified,
                crate::diagnostic_reason(error),
            )
            .into()),
        });
        for theorem in &group.theorems {
            let verdict = logic_result.as_ref().map(|result| match result {
                Ok(()) => Verdict::Verified,
                Err(failure) => Verdict::Unverified {
                    reason: failure.reason.clone(),
                },
            });
            let unsupported_at = logic_result.as_ref().and_then(|result| {
                let failure = result.as_ref().err()?;
                failure
                    .location
                    .clone()
                    .or_else(|| theorem.proof_location.clone())
                    .or_else(|| Some(theorem.entry.location.clone()))
            });
            reports.push(LawReport {
                entry: &theorem.entry,
                proof_location: theorem.proof_location.as_ref(),
                assurance: assurance(&verdict),
                verdict,
                unsupported_at,
                backend: native_backend,
                reference_request: None,
                failure_code: logic_result
                    .as_ref()
                    .and_then(|result| result.as_ref().err())
                    .map(|failure| failure.code),
            });
        }
    }
    reports.sort_by(|left, right| left.entry.target.cmp(&right.entry.target));

    let roots = law_roots
        .iter()
        .map(|path| portable_path(path))
        .collect::<Result<Vec<_>, _>>()
        .reported_as(Code::PathNotFound, reporter)?;
    if let Some(artifact) = replay_artifact {
        let matched = !reports.is_empty()
            && (replay_named || reports.len() == 1)
            && reports
                .iter()
                .all(|report| matches!(report.verdict, Some(Verdict::Verified)));
        let preserved = changes.as_ref().map(
            |changes| serde_json::json!({"preserved": changes.is_empty(), "changes": changes}),
        );
        let success = matched && changes.as_ref().is_none_or(Vec::is_empty);
        if json {
            emit_report(replay_report(
                artifact,
                if matched { "matched" } else { "not_matched" },
                if success { "verified" } else { "unverified" },
                preserved,
                proof_settings.verdict,
            ));
        } else {
            println!(
                "Native evidence replay: {}; current project {}; {}.",
                if success { "verified" } else { "unverified" },
                if matched { "matched" } else { "did not match" },
                if success && proof_settings.verdict {
                    "second native checker accepted"
                } else {
                    "not an independent verdict"
                }
            );
            if let Some(changes) = &changes {
                println!(
                    "Law preservation: {}",
                    if changes.is_empty() {
                        "preserved"
                    } else {
                        "failed"
                    }
                );
            }
        }
    } else if json {
        let report = serde_json::json!({
            "schema_version": INVENTORY_VERSION,
            "law_roots": roots,
            "laws": reports,
            "preservation": changes.as_ref().map(|changes| serde_json::json!({
                "preserved": changes.is_empty(),
                "changes": changes,
            })),
        });
        println!("{report}");
    } else {
        println!("Law roots: {}", roots.join(", "));
        for law in &reports {
            print_law(law);
        }
        if let Some(changes) = &changes {
            for change in changes {
                match change.new_location {
                    Some(new) => println!(
                        "Requirement changed: `{}` (base {}, candidate {new})",
                        change.target, change.old_location
                    ),
                    None => println!(
                        "Requirement missing: `{}` (base {})",
                        change.target, change.old_location
                    ),
                }
            }
            if changes.is_empty() {
                println!("All baseline requirements preserved.");
            }
        }
    }

    let mut failure = None;
    match &program {
        // The program did not lower: its own diagnostic says why every law
        // went unverified, once.
        Some(Err(error)) => failure = Some(reporter.fail(error.clone())),
        _ => {
            for law in &reports {
                if let Some(diagnostic) = verdict_diagnostic(law, &diagnostic_sources) {
                    failure = Some(reporter.fail(diagnostic));
                }
            }
        }
    }
    if changes.is_some_and(|changes| !changes.is_empty()) {
        failure = Some(reporter.fail(
            Diagnostic::new(Code::LawUnverified, "Law preservation failed").with_repair(
                "Restore the missing or changed requirements listed in the verification report.",
            ),
        ));
    }
    failure.map_or(Ok(()), Err)
}

fn project_sources(project: &ProjectData, files: &[SourceFile]) -> BTreeMap<String, SourceFile> {
    project
        .graph
        .modules
        .iter()
        .zip(files)
        .filter_map(|(module, file)| Some((portable_path(&module.path).ok()?, file.clone())))
        .collect()
}

fn law_diagnostic(
    code: Code,
    message: String,
    location: Option<&Location>,
    sources: &BTreeMap<String, SourceFile>,
) -> Diagnostic {
    if let Some((at, source)) = location.and_then(|at| Some((at, sources.get(&at.path)?))) {
        Diagnostic::in_file(code, source, message).at(at.span(), "")
    } else {
        Diagnostic::new(code, message)
    }
}

fn verdict_diagnostic(
    law: &LawReport<'_>,
    sources: &BTreeMap<String, SourceFile>,
) -> Option<Diagnostic> {
    let target = &law.entry.target;
    let location = &law.entry.location;
    match law.verdict.as_ref()? {
        Verdict::Verified => None,
        Verdict::Falsified {
            inputs,
            expected,
            actual,
        } => Some(
            law_diagnostic(
                Code::LawFalsified,
                format!("Law for `{target}` was falsified"),
                Some(location),
                sources,
            )
            .with_note(format!(
                "Counterexample: {}, expected {expected}, actual {actual}",
                serde_json::json!(inputs),
            )),
        ),
        Verdict::Unverified { reason } => {
            let code = law.failure_code.unwrap_or(Code::LawUnverified);
            let unsupported = law
                .unsupported_at
                .as_ref()
                .filter(|_| code == Code::LawUnsupported);
            let primary = unsupported
                .filter(|at| at.path == location.path)
                .unwrap_or(location);
            let mut diagnostic = law_diagnostic(
                code,
                format!("Law for `{target}` did not verify: {reason}"),
                Some(primary),
                sources,
            );
            if let Some(at) = unsupported.filter(|at| at.path != primary.path) {
                if let Some(file) = sources.get(&at.path) {
                    diagnostic = diagnostic.with_label_in(file, at.span(), "unsupported here");
                }
            }
            Some(diagnostic)
        }
    }
}

fn print_law(law: &LawReport<'_>) {
    let entry = law.entry;
    println!(
        "`{}` [{}] at {} (declared at {}; sha256 {})",
        entry.target,
        entry.access.as_str(),
        entry.location,
        entry.declaration,
        entry.requirement_digest,
    );
    if let Some(backend) = law.backend {
        println!(
            "  backend: {backend}{}",
            law.assurance.map_or(String::new(), |assurance| format!(
                "; assurance: {assurance}"
            ))
        );
    }
    match &law.verdict {
        Some(Verdict::Verified) => println!("  verified"),
        Some(Verdict::Falsified {
            inputs,
            expected,
            actual,
        }) => {
            let inputs = serde_json::json!(inputs);
            println!("  falsified: {inputs}, expected {expected}, actual {actual}");
        }
        Some(Verdict::Unverified { reason }) => match &law.unsupported_at {
            Some(location) => println!("  unverified at {location}: {reason}"),
            None => println!("  unverified: {reason}"),
        },
        None => {}
    }
}

fn bind_file(
    package: &str,
    path: &str,
    source: &SourceFile,
    file: LawFile,
    project: &ProjectData,
    checked: &CheckedProject,
) -> Result<Vec<BoundLaw>, Diagnostic> {
    let lines = LineIndex::new(source.text().expect("law source text"));
    let at = |span| Location::new(path, &lines, span);
    let binding = |span, message| {
        Diagnostic::in_file(Code::LawBindingUnresolved, source, message).at(span, "")
    };
    let LawFile {
        imports,
        context_imports,
        premises,
        laws,
        proofs,
    } = file;
    let mut names = BTreeSet::new();
    let ambiguous_names: BTreeSet<_> = laws
        .iter()
        .map(|law| law.name.as_str())
        .filter(|name| !names.insert(*name))
        .collect();
    let mut premises_by_name = BTreeMap::new();
    for premise in premises {
        let name = premise.law.clone();
        if ambiguous_names.contains(name.as_str()) || !names.contains(name.as_str()) {
            return Err(binding(
                premise.span,
                format!("Premise must select a unique law in this file: `{name}`"),
            ));
        }
        let span = premise.span;
        if premises_by_name.insert(name.clone(), premise).is_some() {
            return Err(binding(span, format!("Duplicate premise for `{name}`")));
        }
    }
    let mut proofs_by_name = BTreeMap::new();
    for proof in proofs {
        let span = proof.span;
        let name = proof.name.clone();
        if ambiguous_names.contains(name.as_str()) {
            return Err(binding(
                span,
                format!("Ambiguous proof for `{name}`: place each overload and its proof in a separate law file"),
            ));
        }
        if let Some(previous) = proofs_by_name.insert(name.clone(), proof) {
            return Err(binding(
                span,
                format!(
                    "Duplicate proof for `{name}` (previously at {})",
                    at(previous.span)
                ),
            ));
        }
    }
    let mut by_name = BTreeMap::<_, Vec<_>>::new();
    for import in &imports {
        by_name
            .entry(import.name.as_str())
            .or_default()
            .push(import);
    }
    // A private import without a law declaration is a law-local helper,
    // never an ordinary Mesh import. Keep this slice isolated from
    // multi-target files and conditional proof selection.
    let helpers: Vec<_> = imports
        .iter()
        .filter(|import| import.private && !names.contains(import.name.as_str()))
        .collect();
    if !helpers.is_empty() && (laws.len() != 1 || !premises_by_name.is_empty()) {
        return Err(binding(
            helpers[0].span,
            "Private helper imports require a single law without premises".into(),
        ));
    }
    let mut used = BTreeSet::new();
    let mut bound = Vec::new();
    for law in laws {
        let import = match by_name.get(law.name.as_str()).map(Vec::as_slice) {
            Some([import]) => *import,
            Some(candidates) => {
                let candidates = candidates
                    .iter()
                    .map(|import| {
                        format!("`{}.{}` at {}", import.module, import.name, at(import.span))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(binding(
                    law.span,
                    format!("Ambiguous target import for `{}`: {candidates}", law.name),
                ));
            }
            None => {
                return Err(binding(
                    law.span,
                    format!("Missing target import for `{}`", law.name),
                ))
            }
        };
        used.insert(import.name.as_str());
        let proof = proofs_by_name.remove(&law.name);
        let premise = premises_by_name.remove(&law.name);
        bound.push(bind_law(
            package,
            project,
            checked,
            import,
            &context_imports,
            &helpers,
            premise,
            law,
            proof,
            &at,
            source,
        )?);
    }
    if let Some((name, proof)) = proofs_by_name.first_key_value() {
        return Err(binding(
            proof.span,
            format!("Proof `{name}` has no law in this file"),
        ));
    }
    if let Some(unused) = imports
        .iter()
        .find(|import| !used.contains(import.name.as_str()) && !import.private)
    {
        return Err(binding(
            unused.span,
            format!(
                "Target import `{}.{}` has no law",
                unused.module, unused.name
            ),
        ));
    }
    Ok(bound)
}

fn bind_law(
    package: &str,
    project: &ProjectData,
    checked: &CheckedProject,
    import: &LawImport,
    context_imports: &[LawContextImport],
    helper_imports: &[&LawImport],
    premise: Option<LawPremise>,
    law: LawDeclaration,
    proof: Option<LawProof>,
    at: &impl Fn(Span) -> Location,
    source: &SourceFile,
) -> Result<BoundLaw, Diagnostic> {
    let location = at(law.span);
    let contextual = !context_imports.is_empty() || premise.is_some();
    let binding = |span, message| {
        Diagnostic::in_file(Code::LawBindingUnresolved, source, message).at(span, "")
    };
    let signature =
        |message| Diagnostic::in_file(Code::LawSignatureMismatch, source, message).at(law.span, "");
    let target_name = format!("{}.{}", import.module, import.name);
    let module_id = project.graph.resolve(&import.module).ok_or_else(|| {
        let candidates = project
            .graph
            .modules
            .iter()
            .filter(|module| module.name.rsplit('.').next() == import.module.rsplit('.').next())
            .map(|module| module.name.as_str())
            .collect::<Vec<_>>();
        binding(
            import.span,
            format!(
                "Unknown target module `{}`{}",
                import.module,
                candidate_list(&candidates)
            ),
        )
    })?;
    let module = project.graph.get(module_id);
    if module.path.is_absolute() {
        return Err(binding(import.span, format!(
            "Law target `{target_name}` must belong to the selected package `{package}`; found '{}'",
            module.path.display()
        )));
    }

    let expected_function = law
        .expected
        .tree()
        .fn_defs()
        .next()
        .ok_or_else(|| signature("Expected a law function".into()))?;
    let expected_params = expected_function
        .param_list()
        .ok_or_else(|| signature("Expected an explicit law parameter list".into()))?;
    let mut params = BTreeSet::new();
    for param in expected_params.params() {
        let Some(name) = param.name() else {
            return Err(signature("Law parameters must be named".into()));
        };
        if param.type_annotation().is_none() || param.ownership_modifier().is_some() {
            return Err(signature(format!(
                "Law parameter `{name}` needs a type annotation"
            )));
        }
        if !params.insert(name.text().to_owned()) {
            return Err(signature(format!("Duplicate law parameter `{name}`")));
        }
    }
    let arity = params.len();

    let idx = module_id.0 as usize;
    let tree = project.module_parses[idx].tree();
    let target_functions = tree.fn_defs().collect::<Vec<_>>();
    let actual = target_functions
        .iter()
        .find(|function| {
            function.name().and_then(|name| name.text()).as_deref() == Some(&import.name)
                && parameter_count(function) == arity
        })
        .ok_or_else(|| {
            let candidates = target_functions
                .iter()
                .filter_map(|function| {
                    let name = function.name()?.text()?;
                    Some(format!(
                        "{}.{}/{}",
                        module.name,
                        name,
                        parameter_count(function)
                    ))
                })
                .collect::<BTreeSet<_>>();
            let candidates = candidates.iter().map(String::as_str).collect::<Vec<_>>();
            let message = format!(
                "No checked function `{target_name}/{arity}`{}",
                candidate_list(&candidates)
            );
            if target_functions.iter().any(|function| {
                function.name().and_then(|name| name.text()).as_deref() == Some(&import.name)
            }) {
                signature(message)
            } else {
                binding(import.span, message)
            }
        })?;

    let source_symbol = if checked.typeck[idx]
        .overloaded_fn_names
        .contains(&import.name)
    {
        format!("{}__{arity}", import.name)
    } else {
        import.name.clone()
    };
    let public = checked.exports[idx]
        .as_ref()
        .is_some_and(|exports| exports.functions.contains_key(&source_symbol));
    let access = match (public, import.private) {
        (true, false) => Access::Public,
        (false, true) => Access::Private,
        (false, false) => {
            return Err(binding(
                import.span,
                format!(
            "`{target_name}/{arity}` is private; use `from {} import private {}` in this law file",
            import.module, import.name,
        ),
            ))
        }
        (true, true) => {
            return Err(binding(
                import.span,
                format!("`{target_name}/{arity}` is public; remove `private` from the import",),
            ))
        }
    };

    if contextual || !helper_imports.is_empty() {
        // The contextual slice binds exactly one concrete declaration, not
        // the first clause of an overloaded/multi-clause source definition.
        let matches = target_functions
            .iter()
            .filter(|function| {
                function.name().and_then(|name| name.text()).as_deref() == Some(&import.name)
                    && parameter_count(function) == arity
            })
            .count();
        if matches != 1 || actual.visibility().is_some() != public {
            return Err(binding(import.span, format!(
                "Contextual law requires one checked target declaration with matching visibility: `{target_name}/{arity}`"
            )));
        }
    }

    let actual_range = actual.syntax().text_range();
    let actual_type = checked.typeck[idx]
        .types
        .get(&actual_range)
        .ok_or_else(|| {
            signature(format!(
                "Missing checked signature for `{target_name}/{arity}`"
            ))
        })?;
    let (expected_types, context, helpers) = if contextual {
        let (types, context, helpers) = check_law_context(
            package,
            project,
            checked,
            module_id,
            context_imports,
            helper_imports,
            actual_type,
            &law,
            source,
        )?;
        (types, Some(context), helpers)
    } else if !helper_imports.is_empty() {
        let helpers = private_helpers::bind(
            project,
            checked,
            module_id,
            helper_imports,
            actual_type,
            None,
            &law,
            source,
        )?;
        (
            private_helpers::check_expected(&law, &helpers, source)?,
            None,
            helpers,
        )
    } else {
        (mesh_typeck::check(&law.expected), None, Vec::new())
    };
    if let Some(error) = expected_types.errors.first() {
        let location = error.span().map_or(location.clone(), |range| {
            at(Span::new(
                law.span.start + u32::from(range.start()),
                law.span.start + u32::from(range.end()),
            ))
        });
        return Err(Diagnostic::in_file(
            error.code(),
            source,
            format!("Invalid law body for `{target_name}`: {error}"),
        )
        .at(location.span(), ""));
    }
    if !helpers.is_empty() {
        private_helpers::check_references(
            &law.expected,
            &expected_types,
            &helpers,
            context.as_ref().map(|context| &context.selected),
        )
        .map_err(|reason| binding(law.span, reason))?;
    }
    let expected_type = expected_types
        .types
        .get(&expected_function.syntax().text_range())
        .ok_or_else(|| signature(format!("Missing checked law signature for `{target_name}`")))?;
    if actual_type != expected_type
        || !matches!(actual_type, Ty::Fun(..))
        || actual_type.has_type_vars()
    {
        return Err(signature(format!(
            "Law signature {expected_type} does not match the concrete target `{target_name}` signature {actual_type}"
        )));
    }

    if let Some(context) = &context {
        if public
            && !checked.exports[idx]
                .as_ref()
                .and_then(|exports| exports.functions.get(&source_symbol))
                .is_some_and(|scheme| &scheme.ty == actual_type)
        {
            return Err(signature(format!(
                "Target export signature does not match `{target_name}/{arity}`"
            )));
        }
        if !actual_type
            .parts()
            .all(|ty| contextual_value_type(ty, &context.digest_bindings))
        {
            return Err(signature(format!(
                "Contextual law signature contains an unbound or inadmissible type: {actual_type}"
            )));
        }
        verify_proof::model::check_contextual_semantic_layouts(
            &context.selected,
            &checked.typeck[idx].type_registry,
            &expected_types.type_registry,
            premise.is_some(),
        )
        .map_err(|error| binding(law.span, error.reason))?;
    }

    let premise = match (premise, &context) {
        (Some(selection), Some(context)) => Some(bind_premise(
            project,
            checked,
            context,
            &selection,
            &source_symbol,
            actual_type,
            source,
        )?),
        (Some(_), None) => return Err(signature("Missing checked premise context".into())),
        (None, _) => None,
    };
    let declaration = Location::new(
        &portable_path(&module.path)
            .map_err(|message| Diagnostic::new(Code::PathNotFound, message))?,
        &LineIndex::new(&project.module_sources[idx]),
        Span::new(actual_range.start().into(), actual_range.end().into()),
    );
    let target = Target {
        package: package.into(),
        module: module.name.clone(),
        function: law.name,
        arity,
        signature: actual_type.to_string(),
    };
    let entry = InventoryEntry {
        legacy_target: None,
        requirement_digest: if let (Some(context), Some(premise)) = (&context, &premise) {
            premise_digest(
                &target,
                access,
                expected_function.syntax(),
                &context.digest_bindings,
                premise,
            )
        } else if let (Some(context), false) = (&context, helpers.is_empty()) {
            private_helpers::mixed_digest(
                &target,
                access,
                expected_function.syntax(),
                &context.digest_bindings,
                &helpers,
            )
        } else if let Some(context) = &context {
            contextual_digest(
                &target,
                access,
                expected_function.syntax(),
                &context.digest_bindings,
            )
        } else if !helpers.is_empty() {
            private_helpers::digest(&target, access, expected_function.syntax(), &helpers)
        } else {
            digest(&target, access, expected_function.syntax())
        },
        target,
        access,
        location,
        declaration,
    };
    let symbol = mesh_codegen::verification_function_symbol(&module.name, &source_symbol, public);
    Ok(BoundLaw {
        entry,
        module_id,
        symbol,
        source_symbol,
        signature: actual_type.clone(),
        expected: law.expected,
        expected_types,
        law_source: source.clone(),
        target_import_span: import.span,
        context,
        helpers,
        premise,
        proof: proof.map(|proof| BoundProof {
            term: proof.term,
            location: at(proof.span),
        }),
    })
}

/// The requirement selects a public declaration, not a callable value or a
/// separately reconstructed predicate. Overloaded predicates are excluded
/// from this first slice, even when one arity would be unambiguous.
fn bind_premise(
    project: &ProjectData,
    checked: &CheckedProject,
    context: &CheckedLawContext,
    selection: &LawPremise,
    actual_symbol: &str,
    actual_type: &Ty,
    source: &SourceFile,
) -> Result<BoundPremise, Diagnostic> {
    let import = &selection.predicate;
    let invalid = |reason: &str| {
        Diagnostic::in_file(
            Code::LawBindingUnresolved,
            source,
            format!(
                "Invalid premise `{}.{}`: {reason}",
                import.module, import.name
            ),
        )
        .at(selection.span, "")
    };
    let owner = context.owner;
    let module = project.graph.get(owner);
    if project.graph.resolve(&import.module) != Some(owner)
        || module.dependency_root.is_some()
        || module.path.is_absolute()
        || module.is_entry
    {
        return Err(invalid(
            "expected the target's own importable package module",
        ));
    }
    let idx = owner.0 as usize;
    let typeck = &checked.typeck[idx];
    let tree = project.module_parses[idx].tree();
    let mut candidates = tree
        .fn_defs()
        .filter(|f| f.name().and_then(|name| name.text()).as_deref() == Some(import.name.as_str()));
    let function = candidates
        .next()
        .ok_or_else(|| invalid("missing ordinary declaration"))?;
    if candidates.next().is_some()
        || typeck.overloaded_fn_names.contains(&import.name)
        || import.name == actual_symbol
        || function.visibility().is_none()
        || function.native_decl().is_some()
        || function.export_decl().is_some()
        || function.clustered_decl().is_some()
        || function.display_decl().is_some()
        || function.guard().is_some()
        || function.syntax().children().any(|n| {
            matches!(
                n.kind(),
                SyntaxKind::TYPE_PARAM_LIST | SyntaxKind::GENERIC_PARAM_LIST
            )
        })
    {
        return Err(invalid(
            "expected a distinct, public, concrete ordinary function",
        ));
    }
    let range = function.syntax().text_range();
    let signature = typeck
        .types
        .get(&range)
        .ok_or_else(|| invalid("missing checked declaration signature"))?;
    let Ty::Fun(params, _) = actual_type else {
        return Err(invalid("target is not a concrete function"));
    };
    if signature != &Ty::Fun(params.clone(), Box::new(Ty::bool()))
        || signature.has_type_vars()
        || !checked.exports[idx]
            .as_ref()
            .and_then(|exports| exports.functions.get(&import.name))
            .is_some_and(|scheme| scheme.vars.is_empty() && &scheme.ty == signature)
    {
        return Err(invalid(
            "expected the exact target parameter vector and public Bool result",
        ));
    }
    // Keep a closed dependency surface for the requirement digest, even in
    // inventory-only mode. The independently checked actual MIR must also
    // pass the model admission below before any proof is considered.
    check_premise_source(&function, typeck, &context.selected).map_err(|reason| {
        Diagnostic::in_file(
            Code::LawUnverified,
            source,
            format!("Checked premise source refused: {reason}"),
        )
        .at(selection.span, "")
    })?;
    Ok(BoundPremise {
        owner,
        source_symbol: import.name.clone(),
        symbol: mesh_codegen::verification_function_symbol(&module.name, &import.name, true),
        signature: signature.clone(),
        declaration: Location::new(
            &portable_path(&module.path).map_err(|reason| invalid(&reason))?,
            &LineIndex::new(&project.module_sources[idx]),
            Span::new(range.start().into(), range.end().into()),
        ),
        cst_digest: predicate_cst(function.syntax()),
    })
}

fn predicate_cst(function: &SyntaxNode) -> String {
    let mut hash = Sha256::new();
    hash.update(b"mesh-law-predicate-cst-v1\0");
    hash_syntax(function, &mut hash);
    format!("{:x}", hash.finalize())
}

/// A deliberately closed source fragment. Walk initializers before binding
/// their names and branch blocks in separate scopes; inspect even discarded
/// expressions. Model admission independently checks the lowered body.
fn check_premise_source(
    function: &FnDef,
    typeck: &mesh_typeck::TypeckResult,
    selected: &mesh_typeck::TypeRegistry,
) -> Result<(), &'static str> {
    fn block(
        body: &Block,
        locals: &BTreeSet<String>,
        typeck: &mesh_typeck::TypeckResult,
        selected: &mesh_typeck::TypeRegistry,
    ) -> bool {
        let mut locals = locals.clone();
        let mut tail = false;
        for child in body.syntax().children() {
            if let Some(binding) = LetBinding::cast(child.clone()) {
                // Simple, unannotated, nonrecursive lexical local only.
                let Some(name) = binding.name().and_then(|name| name.text()) else {
                    return false;
                };
                if binding.pattern().is_some()
                    || binding.type_annotation().is_some()
                    || locals.contains(&name)
                    || !binding
                        .initializer()
                        .is_some_and(|value| expr(&value, &locals, typeck, selected))
                {
                    return false;
                }
                locals.insert(name);
                tail = false;
            } else if let Some(value) = Expr::cast(child) {
                if !expr(&value, &locals, typeck, selected) {
                    return false;
                }
                tail = true;
            } else {
                return false;
            }
        }
        tail
    }
    fn expr(
        value: &Expr,
        locals: &BTreeSet<String>,
        typeck: &mesh_typeck::TypeckResult,
        selected: &mesh_typeck::TypeRegistry,
    ) -> bool {
        use SyntaxKind::*;
        let check = |value: Expr| expr(&value, locals, typeck, selected);
        let scalar = |value: &Expr| {
            typeck
                .types
                .get(&value.syntax().text_range())
                .is_some_and(|ty| *ty == Ty::int() || *ty == Ty::bool())
        };
        match value {
            Expr::Literal(lit) => lit
                .token()
                .is_some_and(|t| matches!(t.kind(), INT_LITERAL | TRUE_KW | FALSE_KW)),
            Expr::NameRef(name) => name.text().is_some_and(|name| locals.contains(&name)),
            Expr::UnaryExpr(unary) => {
                unary
                    .op()
                    .is_some_and(|t| matches!(t.kind(), MINUS | BANG | NOT_KW))
                    && unary.operand().is_some_and(|v| scalar(&v) && check(v))
            }
            Expr::BinaryExpr(binary) => {
                binary.op().is_some_and(|t| {
                    matches!(
                        t.kind(),
                        PLUS | MINUS
                            | STAR
                            | EQ_EQ
                            | NOT_EQ
                            | LT
                            | GT
                            | LT_EQ
                            | GT_EQ
                            | AND_KW
                            | OR_KW
                            | AMP_AMP
                            | PIPE_PIPE
                    )
                }) && binary.lhs().is_some_and(|v| scalar(&v) && check(v))
                    && binary.rhs().is_some_and(|v| scalar(&v) && check(v))
            }
            Expr::FieldAccess(field) => {
                let Some(base) = field.base() else {
                    return false;
                };
                let Some(name) = field.field() else {
                    return false;
                };
                let Some(ty) = typeck.types.get(&base.syntax().text_range()) else {
                    return false;
                };
                let head = match ty {
                    Ty::Con(con) => con,
                    Ty::App(con, args) if args.is_empty() => match con.as_ref() {
                        Ty::Con(con) => con,
                        _ => return false,
                    },
                    _ => return false,
                };
                head.indexed_origin.is_none()
                    && selected
                        .struct_defs
                        .get(&head.name)
                        .is_some_and(|def| def.fields.iter().any(|(field, _)| field == name.text()))
                    && check(base)
            }
            Expr::IfExpr(branch) => {
                branch.condition().is_some_and(check)
                    && branch
                        .then_branch()
                        .is_some_and(|b| block(&b, locals, typeck, selected))
                    && branch.else_branch().is_some_and(|b| {
                        if let Some(body) = b.block() {
                            block(&body, locals, typeck, selected)
                        } else {
                            b.if_expr()
                                .is_some_and(|nested| check(Expr::IfExpr(nested)))
                        }
                    })
            }
            Expr::Block(body) => block(body, locals, typeck, selected),
            _ => false,
        }
    }
    let params = function.param_list().ok_or("missing explicit parameters")?;
    let mut locals = BTreeSet::new();
    for param in params.params() {
        let name = param.name().ok_or("expected named parameters")?;
        if param.is_self()
            || param.pattern().is_some()
            || param.type_annotation().is_none()
            || param.ownership_modifier().is_some()
            || !locals.insert(name.text().to_owned())
        {
            return Err("expected distinct, annotated ordinary parameters");
        }
    }
    let valid = if let Some(body) = function.body() {
        block(&body, &locals, typeck, selected)
    } else {
        function
            .expr_body()
            .is_some_and(|body| expr(&body, &locals, typeck, selected))
    };
    if !valid {
        return Err("predicate must be a total call-free expression over its own parameters and lexical locals");
    }
    Ok(())
}

/// Ordinary Mesh nominal type equality is based on short names. This first
/// slice permits only public, globally unambiguous, non-generic declarations
/// in importable modules of the selected package or an authorized direct
/// path dependency. The declaring module's checked exports, not reconstructed
/// source or the target's entire private
/// environment, seed inference. The target's checked registry must also
/// contain the exact selected layouts.
/// Selected fields and target signatures must be closed over these exact
/// declarations and the admitted ordinary builtin value-type constructors.
/// This is source binding, not proof-model admission.
fn check_law_context(
    package: &str,
    project: &ProjectData,
    checked: &CheckedProject,
    target: ModuleId,
    imports: &[LawContextImport],
    helper_imports: &[&LawImport],
    actual_type: &Ty,
    law: &LawDeclaration,
    source: &SourceFile,
) -> Result<
    (
        mesh_typeck::TypeckResult,
        CheckedLawContext,
        Vec<private_helpers::BoundHelper>,
    ),
    Diagnostic,
> {
    use mesh_typeck::{ImportContext, ModuleExports, VariantFieldInfo};

    let binding = |span, message| {
        Diagnostic::in_file(Code::LawBindingUnresolved, source, message).at(span, "")
    };
    let module = project.graph.get(target);
    let idx = target.0 as usize;
    let mut context = ImportContext::empty();
    context.module_exports.insert(
        module.name.clone(),
        ModuleExports {
            module_name: module.name.clone(),
            ..Default::default()
        },
    );
    let mut selected = mesh_typeck::TypeRegistry::default();
    let mut nominal_owners = BTreeMap::new();
    let mut bindings = BTreeMap::new();
    // A checked ordinary nominal key is not module-qualified. Count actual
    // declaration owners, including private types and aliases, before any
    // comparison involving such keys. Also exclude shadowed scalar builtins.
    let declared_names = contextual_declared_names(project);
    if let Some(name) = ["Int", "Bool"]
        .into_iter()
        .find(|name| declared_names.contains_key(*name))
    {
        return Err(binding(
            law.span,
            format!("Contextual law cannot resolve shadowed scalar type `{name}`"),
        ));
    }
    for import in imports {
        let full_name = format!("{}.{}", import.module, import.name);
        let invalid = |reason: &str| {
            binding(
                import.span,
                format!("Invalid context import `{full_name}`: {reason}"),
            )
        };
        let id = project
            .graph
            .resolve(&import.module)
            .ok_or_else(|| invalid("unknown checked module"))?;
        let owner = project.graph.get(id);
        if module.dependency_root.is_some()
            || module.path.is_absolute()
            || module.is_entry
            || owner.is_entry
        {
            return Err(invalid(
                "expected an importable same-package law target and nominal owner",
            ));
        }
        let dependency = if owner.dependency_root.is_some() || owner.path.is_absolute() {
            Some(
                project
                    .direct_path_context_owner(id)
                    .filter(|owner| owner.parent_package == package)
                    .ok_or_else(|| {
                        invalid("expected a unique direct-declared-path dependency owner")
                    })?
                    .clone(),
            )
        } else {
            None
        };
        let owner_idx = id.0 as usize;
        if bindings.contains_key(&import.name) {
            return Err(invalid("duplicate context import"));
        }
        let exports = checked.exports[owner_idx]
            .as_ref()
            .ok_or_else(|| invalid("missing checked module exports"))?;
        if exports.private_names.contains(&import.name) {
            return Err(invalid("context imports must name public types"));
        }
        let tree = project.module_parses[owner_idx].tree();
        let declaration = tree
            .items()
            .find(|item| match item {
                Item::StructDef(def) => {
                    def.visibility().is_some() && nominal_name(item).as_ref() == Some(&import.name)
                }
                Item::SumTypeDef(def) => {
                    def.visibility().is_some() && nominal_name(item).as_ref() == Some(&import.name)
                }
                _ => false,
            })
            .ok_or_else(|| {
                invalid("expected a public struct or sum type declared in the selected module")
            })?;
        if declared_names.get(&import.name) != Some(&1) {
            return Err(invalid(
                "ambiguous nominal declaration name in the checked project",
            ));
        }
        if exports.resource_types.contains(&import.name)
            || exports.plaintext_types.contains(&import.name)
        {
            return Err(invalid("resource and plaintext types are unsupported"));
        }
        let expected_exports = context
            .module_exports
            .entry(owner.name.clone())
            .or_insert_with(|| ModuleExports {
                module_name: owner.name.clone(),
                ..Default::default()
            });
        let layout = match declaration {
            Item::StructDef(_) => {
                let def = exports
                    .struct_defs
                    .get(&import.name)
                    .ok_or_else(|| invalid("missing checked struct export"))?;
                if def.name != import.name || !def.generic_params.is_empty() || def.schema.is_some()
                {
                    return Err(invalid("expected a non-generic data struct"));
                }
                selected
                    .struct_defs
                    .insert(import.name.clone(), def.clone());
                expected_exports
                    .struct_defs
                    .insert(import.name.clone(), def.clone());
                let fields = def
                    .fields
                    .iter()
                    .map(|(name, ty)| (name, ty.to_string()))
                    .collect::<Vec<_>>();
                serde_json::json!({"kind": "struct", "fields": fields})
            }
            Item::SumTypeDef(_) => {
                let def = exports
                    .sum_type_defs
                    .get(&import.name)
                    .ok_or_else(|| invalid("missing checked sum export"))?;
                if def.name != import.name
                    || !def.generic_params.is_empty()
                    || def.indexed.is_some()
                {
                    return Err(invalid("generic and indexed sum types are unsupported"));
                }
                let mut variants = Vec::new();
                for variant in &def.variants {
                    if variant.indexed.is_some() {
                        return Err(invalid("indexed constructors are unsupported"));
                    }
                    let mut fields = Vec::new();
                    for field in &variant.fields {
                        let (name, ty) = match field {
                            VariantFieldInfo::Positional(ty) => (None, ty),
                            VariantFieldInfo::Named(name, ty) => (Some(name), ty),
                        };
                        fields.push((name, ty.to_string()));
                    }
                    variants.push((&variant.name, fields));
                }
                selected
                    .sum_type_defs
                    .insert(import.name.clone(), def.clone());
                expected_exports
                    .sum_type_defs
                    .insert(import.name.clone(), def.clone());
                serde_json::json!({"kind": "sum", "variants": variants})
            }
            _ => unreachable!("only public nominal declarations passed the filter"),
        };
        let mut identity = serde_json::json!({
            "module": &owner.name,
            "name": &import.name,
            "layout": layout,
        });
        if let Some(dependency) = &dependency {
            // Retain the stable logical edge, not the canonical checkout
            // root or the session-local module ID. Local-only digests keep
            // exactly their previous serialization.
            let relative_source =
                portable_path(&dependency.relative_source).map_err(|reason| invalid(&reason))?;
            identity["dependency"] = serde_json::json!({
                "parent_package": &dependency.parent_package,
                "parent_version": &dependency.parent_version,
                "key": &dependency.dependency_key,
                "path": &dependency.declared_path,
                "package": &dependency.package,
                "version": &dependency.version,
                "source": relative_source,
            });
        }
        nominal_owners.insert(
            import.name.clone(),
            SelectedNominalOwner {
                id,
                module: owner.name.clone(),
                dependency,
            },
        );
        bindings.insert(import.name.clone(), identity);
    }
    // Check the transitive field-type closure only after every explicit
    // import is resolved. Import order cannot affect name binding. A field
    // mentioning a private, unauthorized, ambiguous or unselected type
    // must not be smuggled into the standalone environment via layout data.
    let fields = contextual_fields(&selected.struct_defs, &selected.sum_type_defs);
    // Only newly admitted builtins that actually occur in the bound types
    // require a new shadow check. Unrelated declarations must not invalidate
    // the established scalar/tuple proof route.
    if let Some(name) = [
        "String", "Bytes", "Float", "Result", "Option", "List", "Set", "Map", "Queue",
    ]
    .into_iter()
    .find(|name| {
        declared_names.contains_key(*name)
            && (mentions_type(actual_type, name)
                || fields.iter().any(|(_, _, ty)| mentions_type(ty, name)))
    }) {
        return Err(binding(
            law.span,
            format!("Contextual law cannot resolve shadowed builtin type `{name}`"),
        ));
    }
    for (name, field, ty) in fields {
        if !contextual_value_type(ty, &bindings) {
            let span = imports
                .iter()
                .find(|import| import.name == name)
                .map_or(law.span, |import| import.span);
            return Err(binding(
                span,
                format!(
                    "Invalid context import `{}.{name}`: field `{field}` has unbound or inadmissible type {ty}",
                    nominal_owners[name].module
                ),
            ));
        }
    }
    // Only the exact owner may contribute a selected layout. In particular
    // a law context cannot introduce a foreign type that was not visible in
    // the ordinary target's checked registry.
    for (name, owner) in &nominal_owners {
        if owner.id != target {
            let registry = &checked.typeck[owner.id.0 as usize].type_registry;
            verify_proof::model::check_contextual_nominal_layout(name, &selected, registry)
                .and_then(|()| verify_proof::model::check_contextual_nominal_layout(
                    name, &selected, &checked.typeck[idx].type_registry,
                ))
                .map_err(|error| {
                    let span = imports.iter().find(|import| import.name == *name)
                        .map_or(law.span, |import| import.span);
                    binding(span, format!(
                        "Context import `{name}` must have the exact checked layout in its declaring and target modules: {}",
                        error.reason
                    ))
                })?;
        }
    }
    // Do not expose the ordinary module's unselected exports, trait impls,
    // helpers or private names, nor let the expected body add declarations
    // that replace the imported registry entries.
    if let Some(item) = law
        .expected
        .syntax()
        .descendants()
        .filter_map(Item::cast)
        .find(|item| !matches!(item, Item::FnDef(_) | Item::LetBinding(_)))
    {
        let range = item.syntax().text_range();
        return Err(binding(
            Span::new(
                law.span.start + u32::from(range.start()),
                law.span.start + u32::from(range.end()),
            ),
            "Contextual law bodies cannot declare additional imports or types".into(),
        ));
    }
    context.project_modules = project
        .graph
        .modules
        .iter()
        .map(|module| module.name.clone())
        .collect();
    let helpers = private_helpers::bind(
        project,
        checked,
        target,
        helper_imports,
        actual_type,
        Some(&bindings),
        law,
        source,
    )?;
    let result = if helpers.is_empty() {
        mesh_typeck::check_with_nominal_context(&law.expected, &context)
        .map_err(|(nominal, conflicting)| {
            let span = imports.iter().find(|import| import.name == nominal)
                .map_or(law.span, |import| import.span);
            binding(span, format!("Context import `{nominal}` conflicts with type or constructor name `{conflicting}`"))
        })?
    } else {
        private_helpers::check_expected_with_context(law, &context, &helpers, source)?
    };
    Ok((
        result,
        CheckedLawContext {
            owner: target,
            module: module.name.clone(),
            selected,
            nominal_owners,
            digest_bindings: bindings,
        },
        helpers,
    ))
}

fn contextual_declared_names(project: &ProjectData) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::<String, usize>::new();
    for item in project
        .module_parses
        .iter()
        .flat_map(|parse| parse.syntax().descendants().filter_map(Item::cast))
    {
        if let Some(name) = nominal_name(&item) {
            *counts.entry(name).or_default() += 1;
        }
    }
    counts
}

fn nominal_name(item: &Item) -> Option<String> {
    match item {
        Item::StructDef(def) => def.name(),
        Item::SumTypeDef(def) => def.name(),
        Item::TypeAliasDef(def) => def.name(),
        Item::InterfaceDef(def) => def.name(),
        Item::ActorDef(def) => def.name(),
        Item::ServiceDef(def) => def.name(),
        Item::SupervisorDef(def) => def.name(),
        _ => None,
    }?
    .text()
}

fn mentions_type(ty: &Ty, name: &str) -> bool {
    ty.con_name() == Some(name) || ty.parts().any(|part| mentions_type(part, name))
}

/// The closed ordinary type-binding fragment. Builtin applications have
/// exact arity; short nominal names refer only to explicitly selected unique
/// non-generic declarations. The narrow proof model is checked separately.
fn contextual_value_type(ty: &Ty, bindings: &BTreeMap<String, serde_json::Value>) -> bool {
    let nominal = |ty: &Ty| matches!(ty, Ty::Con(con) if con.indexed_origin.is_none() && bindings.contains_key(&con.name));
    match ty {
        Ty::Con(con) if con.indexed_origin.is_none() => {
            matches!(
                con.name.as_str(),
                "Int" | "Bool" | "String" | "Bytes" | "Float"
            ) || nominal(ty)
        }
        Ty::App(head, args) => {
            if args.is_empty() && nominal(head) {
                return true;
            }
            let Ty::Con(con) = head.as_ref() else {
                return false;
            };
            con.indexed_origin.is_none()
                && match con.name.as_str() {
                    "Option" | "List" | "Set" | "Queue" => args.len() == 1,
                    "Result" | "Map" => args.len() == 2,
                    _ => false,
                }
                && args.iter().all(|arg| contextual_value_type(arg, bindings))
        }
        Ty::Tuple(parts) => parts
            .iter()
            .all(|part| contextual_value_type(part, bindings)),
        _ => false,
    }
}

fn contextual_fields<'a>(
    structs: impl IntoIterator<Item = (&'a String, &'a mesh_typeck::StructDefInfo)>,
    sums: impl IntoIterator<Item = (&'a String, &'a mesh_typeck::SumTypeDefInfo)>,
) -> Vec<(&'a str, String, &'a Ty)> {
    use mesh_typeck::VariantFieldInfo;
    let mut fields = Vec::new();
    for (name, def) in structs {
        fields.extend(
            def.fields
                .iter()
                .map(|(field, ty)| (name.as_str(), field.clone(), ty)),
        );
    }
    for (name, def) in sums {
        for variant in &def.variants {
            for (index, field) in variant.fields.iter().enumerate() {
                let (field, ty) = match field {
                    VariantFieldInfo::Positional(ty) => (index.to_string(), ty),
                    VariantFieldInfo::Named(name, ty) => (name.clone(), ty),
                };
                fields.push((name.as_str(), format!("{}.{field}", variant.name), ty));
            }
        }
    }
    fields.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    fields
}

fn contextual_model_field_type(ty: &Ty) -> bool {
    *ty == Ty::int()
        || *ty == Ty::bool()
        || matches!(ty, Ty::Tuple(parts) if parts.iter().all(contextual_model_field_type))
}

fn contextual_model_signature_type(
    ty: &Ty,
    bindings: &BTreeMap<String, serde_json::Value>,
) -> bool {
    let nominal = |ty: &Ty| matches!(ty, Ty::Con(con) if con.indexed_origin.is_none() && bindings.contains_key(&con.name));
    contextual_model_field_type(ty)
        || nominal(ty)
        || matches!(ty, Ty::Tuple(parts) if parts.iter().all(|part| contextual_model_signature_type(part, bindings)))
        || matches!(ty, Ty::App(con, args) if args.is_empty() && nominal(con))
}

/// Only known, newly bound type forms have a typed model limitation. An
/// arbitrary lowering, model extraction or proof error is not this case.
fn contextual_model_limitation(law: &BoundLaw, context: &CheckedLawContext) -> Option<String> {
    if let Some(ty) = law
        .signature
        .parts()
        .find(|ty| !contextual_model_signature_type(ty, &context.digest_bindings))
    {
        return Some(format!(
            "contextual proof model does not support checked signature type `{ty}`"
        ));
    }
    if let Some((name, field, ty)) = contextual_fields(
        &context.selected.struct_defs,
        &context.selected.sum_type_defs,
    )
    .into_iter()
    .find(|(_, _, ty)| !contextual_model_field_type(ty))
    {
        return Some(format!(
            "contextual proof model does not support checked field `{}.{name}.{field}` of type `{ty}`",
            context.nominal_owners[name].module
        ));
    }
    context
        .nominal_owners
        .iter()
        .find(|(_, owner)| owner.id != context.owner)
        .map(|(name, owner)| {
            format!(
                "contextual proof model does not support checked cross-module nominal `{}.{name}`",
                owner.module
            )
        })
}

fn parameter_count(function: &FnDef) -> usize {
    function
        .param_list()
        .map_or(0, |params| params.params().count())
}

fn candidate_list(names: &[&str]) -> String {
    if names.is_empty() {
        String::new()
    } else {
        format!("; candidates: {}", names.join(", "))
    }
}

fn portable_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| format!("Law path '{}' is not UTF-8", path.display()))?;
    Ok(path.replace(std::path::MAIN_SEPARATOR, "/"))
}

fn digest(target: &Target, access: Access, function: &SyntaxNode) -> String {
    let identity = serde_json::to_vec(&(target, access)).expect("law identity is serializable");
    let mut hash = Sha256::new();
    hash.update(b"mesh-law-v1\0");
    hash.update(identity);
    hash_syntax(function, &mut hash);
    format!("{:x}", hash.finalize())
}

/// Use a new digest domain only for contextual requirements. The declaring
/// module, exported names and checked layouts (including field/variant order)
/// travel with the existing target identity and expected expression.
fn contextual_digest(
    target: &Target,
    access: Access,
    function: &SyntaxNode,
    bindings: &BTreeMap<String, serde_json::Value>,
) -> String {
    let identity =
        serde_json::to_vec(&(target, access, bindings)).expect("law context is serializable");
    let mut hash = Sha256::new();
    hash.update(b"mesh-law-context-v1\0");
    hash.update(identity);
    hash_syntax(function, &mut hash);
    format!("{:x}", hash.finalize())
}

/// Separate domain for conditional requirements. The predicate declaration
/// hash uses the same trivia-independent structural CST encoding as the law.
fn premise_digest(
    target: &Target,
    access: Access,
    function: &SyntaxNode,
    bindings: &BTreeMap<String, serde_json::Value>,
    premise: &BoundPremise,
) -> String {
    let identity = serde_json::to_vec(&(
        target,
        access,
        bindings,
        &target.package,
        &target.module,
        &premise.source_symbol,
        &premise.symbol,
        "public",
        target.arity,
        premise.signature.to_string(),
        &premise.cst_digest,
    ))
    .expect("law premise is serializable");
    let mut hash = Sha256::new();
    hash.update(b"mesh-law-context-premise-v1\0");
    hash.update(identity);
    hash_syntax(function, &mut hash);
    format!("{:x}", hash.finalize())
}

/// Hash CST structure as well as token spelling. A newline that changes how
/// Mesh parsed the function changes its tree even though trivia is skipped.
fn hash_syntax(node: &SyntaxNode, hash: &mut Sha256) {
    hash.update([0]);
    hash.update((node.kind() as u16).to_le_bytes());
    for child in node.children_with_tokens() {
        match child {
            mesh_parser::SyntaxElement::Node(node) => hash_syntax(&node, hash),
            mesh_parser::SyntaxElement::Token(token) if !token.kind().is_trivia() => {
                hash.update([1]);
                hash.update((token.kind() as u16).to_le_bytes());
                hash.update((token.text().len() as u64).to_le_bytes());
                hash.update(token.text().as_bytes());
            }
            mesh_parser::SyntaxElement::Token(_) => {}
        }
    }
    hash.update([2]);
}

enum ContextualAdmission<T> {
    Admitted(T),
    UnsupportedModel(String),
}

fn contextual_nominal_owners<'a>(
    context: &'a CheckedLawContext,
    project: &ProjectData,
    checked: &'a CheckedProject,
) -> Result<
    BTreeMap<String, verify_proof::model::ContextualNominalOwner<'a>>,
    verify_solver::EncodingError,
> {
    let declared_names = contextual_declared_names(project);
    context
        .nominal_owners
        .iter()
        .map(|(name, selection)| {
            if declared_names.get(name) != Some(&1) {
                return Err(format!(
                    "contextual nominal `{name}` has no unique checked declaration"
                )
                .into());
            }
            let id = selection.id;
            let module = &selection.module;
            let owner = project
                .graph
                .modules
                .get(id.0 as usize)
                .ok_or("missing contextual nominal source owner")?;
            let correct_package = if let Some(dependency) = &selection.dependency {
                project.direct_path_context_owner(id) == Some(dependency)
            } else {
                owner.dependency_root.is_none() && !owner.path.is_absolute()
            };
            if owner.name != *module || owner.is_entry || !correct_package {
                return Err(
                    "contextual nominal source owner disagrees with checked binding".into(),
                );
            }
            if project.graph.resolve(module) != Some(id) {
                return Err("contextual nominal module resolution disagrees".into());
            }
            let idx = id.0 as usize;
            let tree = project.module_parses[idx].tree();
            let mut declarations = tree
                .items()
                .filter(|item| nominal_name(item).as_ref() == Some(name));
            let exports = checked.exports[idx]
                .as_ref()
                .ok_or("missing checked contextual nominal owner exports")?;
            let public = match declarations.next() {
                Some(Item::StructDef(def)) => {
                    def.visibility().is_some() && exports.struct_defs.contains_key(name)
                }
                Some(Item::SumTypeDef(def)) => {
                    def.visibility().is_some() && exports.sum_type_defs.contains_key(name)
                }
                _ => false,
            };
            if !public || declarations.next().is_some() || exports.private_names.contains(name) {
                return Err(format!(
                    "contextual nominal `{module}.{name}` has no unique checked public declaration"
                )
                .into());
            }
            let registry = &checked
                .typeck
                .get(idx)
                .ok_or("missing contextual nominal owner registry")?
                .type_registry;
            Ok((
                name.clone(),
                verify_proof::model::ContextualNominalOwner {
                    id,
                    module,
                    dependency: selection.dependency.as_ref(),
                    registry,
                },
            ))
        })
        .collect()
}

/// Pair the original checked owner body and signature with an independently
/// lowered standalone expected body. Consume the result while that exact
/// session and isolated expected MIR are alive. Admission is extraction only.
fn with_contextual_law<T>(
    law: &BoundLaw,
    context: &CheckedLawContext,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<mesh_codegen::mir::lower::LoweredSignature>],
    consume: impl FnOnce(
        &verify_proof::ModelSession<'_>,
        verify_proof::model::AdmittedContextualResult,
        &MirFunction,
    ) -> T,
) -> Result<ContextualAdmission<T>, verify_solver::EncodingError> {
    with_checked_contextual_law(
        law,
        context,
        project,
        checked,
        modules,
        signatures,
        |session, checked, expected| {
            // A model limitation is not a substitute for checking the actual
            // predicate. If its own executable model cannot be checked, fail closed.
            if let Some(reason) = contextual_model_limitation(law, context) {
                session.check_contextual_premise(&checked)?;
                return Ok(ContextualAdmission::UnsupportedModel(reason));
            }
            if !law
                .expected_types
                .layout_only_nominal_constructors()
                .is_empty()
            {
                return Err("Contextual law with layout-only constructors is not eligible for proof admission".into());
            }
            let admitted = session.admit_contextual_result(checked)?;
            Ok(ContextualAdmission::Admitted(consume(
                session, admitted, expected,
            )))
        },
    )
}

fn with_checked_contextual_law<T>(
    law: &BoundLaw,
    context: &CheckedLawContext,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<mesh_codegen::mir::lower::LoweredSignature>],
    consume: impl FnOnce(
        &mut verify_proof::ModelSession<'_>,
        verify_proof::model::CheckedContextualResult<'_>,
        &MirFunction,
    ) -> Result<T, verify_solver::EncodingError>,
) -> Result<T, verify_solver::EncodingError> {
    if context.owner != law.module_id
        || context.module != law.entry.target.module
        || project.compilation_order.len() != modules.len()
        || signatures.len() != modules.len()
    {
        return Err("contextual law target owner or lowering order disagrees".into());
    }
    let index = project
        .compilation_order
        .iter()
        .position(|id| *id == context.owner)
        .ok_or("missing contextual law target module")?;
    let actual_body = lowered_function(&modules[index], &law.symbol)?;
    verify_proof::require_unambiguous_definition(modules, actual_body)?;

    let declared = verify_proof::nominal_declarations(project, checked);
    let callees = verify_proof::checked_callees(project, checked, modules, signatures);
    let actual = callees
        .get(law.symbol.as_str())
        .copied()
        .ok_or("missing unique checked contextual target signature")?;
    let actual_entry = actual
        .lowering
        .ok_or("missing lowered contextual target signature")?;
    if !std::ptr::eq(actual.function, actual_body)
        || !std::ptr::eq(
            actual.registry,
            &checked.typeck[context.owner.0 as usize].type_registry,
        )
        || actual.signature != &law.signature
        || checked.typeck[context.owner.0 as usize]
            .types
            .get(&actual_entry.declaration)
            != Some(&law.signature)
        || (matches!(law.entry.access, Access::Public)
            && !checked.exports[context.owner.0 as usize]
                .as_ref()
                .and_then(|exports| exports.functions.get(&law.source_symbol))
                .is_some_and(|scheme| scheme.vars.is_empty() && scheme.ty == law.signature))
        || actual_entry.source_name != law.source_symbol
        || actual_entry.source_file != Some(MirSourceId(context.owner.0 as usize))
        || u32::from(actual_entry.declaration.start()) != law.entry.declaration.start
        || u32::from(actual_entry.declaration.end()) != law.entry.declaration.end
    {
        return Err("lowered contextual target does not match its checked declaration".into());
    }

    let premise = if let Some(bound) = &law.premise {
        if bound.owner != context.owner || bound.symbol == law.symbol {
            return Err("checked premise owner or root identity disagrees".into());
        }
        let idx = context.owner.0 as usize;
        let tree = project.module_parses[idx].tree();
        let mut declarations = tree.fn_defs().filter(|f| {
            f.name().and_then(|name| name.text()).as_deref() == Some(bound.source_symbol.as_str())
        });
        let declaration = declarations
            .next()
            .ok_or("missing checked premise declaration")?;
        if declarations.next().is_some() || predicate_cst(declaration.syntax()) != bound.cst_digest
        {
            return Err("checked premise declaration disagrees with the bound requirement".into());
        }
        check_premise_source(&declaration, &checked.typeck[idx], &context.selected)?;
        let body = lowered_function(&modules[index], &bound.symbol)?;
        verify_proof::require_unambiguous_definition(modules, body)?;
        let callee = callees
            .get(bound.symbol.as_str())
            .copied()
            .ok_or("missing unique checked premise callee")?;
        let entry = callee.lowering.ok_or("missing lowered premise signature")?;
        if !std::ptr::eq(callee.function, body)
            || !std::ptr::eq(callee.registry, actual.registry)
            || callee.signature != &bound.signature
            || entry.source_name != bound.source_symbol
            || entry.source_file != Some(MirSourceId(idx))
            || entry.declaration != declaration.syntax().text_range()
            || u32::from(entry.declaration.start()) != bound.declaration.start
            || u32::from(entry.declaration.end()) != bound.declaration.end
            || checked.typeck[idx].types.get(&entry.declaration) != Some(&bound.signature)
            || !checked.exports[idx]
                .as_ref()
                .and_then(|exports| exports.functions.get(&bound.source_symbol))
                .is_some_and(|scheme| scheme.vars.is_empty() && scheme.ty == bound.signature)
        {
            return Err("lowered premise does not match its checked public declaration".into());
        }
        Some(callee)
    } else {
        None
    };

    let expected_source = MirSourceId(project.module_parses.len());
    let function = law
        .expected
        .tree()
        .fn_defs()
        .next()
        .ok_or("missing expected contextual law declaration")?;
    let range = function.syntax().text_range();
    let expected_type = law
        .expected_types
        .types
        .get(&range)
        .ok_or("missing checked contextual law signature")?;
    verify_proof::model::check_contextual_semantic_layouts(
        &context.selected,
        actual.registry,
        &law.expected_types.type_registry,
        law.premise.is_some(),
    )?;
    let (expected_module, expected_signatures) =
        mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
            &law.expected,
            &law.expected_types,
            &context.selected,
            expected_source,
        )?;
    let expected_symbol =
        mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
    let expected = lowered_function(&expected_module, &expected_symbol)?;
    let mut entries = expected_signatures
        .iter()
        .filter(|entry| entry.symbol == expected_symbol);
    let entry = entries
        .next()
        .ok_or("missing lowered contextual law signature")?;
    if entries.next().is_some()
        || entry.source_file != Some(expected_source)
        || entry.declaration != range
        || entry.source_name != law.entry.target.function
        || &entry.signature != expected_type
        || expected_type != &law.signature
    {
        return Err("lowered contextual law does not match its checked declaration".into());
    }
    let expected = verify_proof::CheckedCallee {
        function: expected,
        signature: expected_type,
        registry: &law.expected_types.type_registry,
        lowering: Some(entry),
    };
    let mut session = verify_proof::ModelSession::new(modules, &declared)
        .with_callees(callees)
        .with_project_owners(project, &law.entry.target.package);
    let checked = session.check_contextual_result(
        context.owner,
        &context.module,
        &law.entry.target.package,
        &context.selected,
        &contextual_nominal_owners(context, project, checked)?,
        actual,
        expected,
        premise,
        &expected_module,
    )?;
    consume(&mut session, checked, expected.function)
}

fn prove_admitted_contextual(
    law: &BoundLaw,
    session: &verify_proof::ModelSession<'_>,
    admitted: verify_proof::model::AdmittedContextualResult,
    expected: &MirFunction,
    settings: verify_proof::Settings<'_>,
    mode: Mode<'_>,
) -> Result<Verdict, verify_solver::EncodingError> {
    let unverified = |reason| verify_solver::EncodingError::new(Code::LawUnverified, reason);
    let proof = law.proof.as_ref().ok_or_else(|| {
        unverified("Checked contextual nominal proof-model admission succeeded; an authored proof is required")
    })?;
    match mode {
        Mode::Verify(Backend::Reference) => {
            return verify_proof::contextual::check_reference(
                session,
                admitted,
                expected,
                &proof.term,
                settings,
            );
        }
        Mode::Verify(Backend::Native) | Mode::Replay(NativeArtifact::Dependent(_)) => {}
        Mode::Replay(_) => {
            return Err(unverified("Checked contextual nominal proof-model admission succeeded; this replay calculus cannot check a contextual authored result proof"));
        }
    }

    let deadline = verify_native::deadline_for(30_000)?;
    verify_native::remaining(deadline)?;
    let evidence =
        verify_proof::contextual::native_evidence(session, &admitted, expected, &proof.term)?;
    verify_native::remaining(deadline)?;
    let requirements = vec![DependentRequirement {
        requirement: law.entry.native_requirement(),
        theorem: evidence.theorem,
    }];
    if settings.verdict {
        verify_native::check_independent_dependent(evidence.checked.as_slice())?;
        verify_native::remaining(deadline)?;
    }
    if let Mode::Replay(NativeArtifact::Dependent(artifact)) = mode {
        // Saved evidence is not a substitute for the current authored proof.
        // Both it and the freshly checked environment must satisfy the
        // authentic current requirement and project-model identity.
        artifact
            .check_project_bound(&requirements, evidence.checked.as_slice(), admitted.digest)
            .map_err(verify_native::replay_error)?;
        verify_native::remaining(deadline)?;
        return Ok(Verdict::Verified);
    }
    let artifact = DependentArtifact::new_encoded_from_checked(
        requirements,
        evidence.checked,
        Some(admitted.digest),
    )
    .map_err(verify_native::replay_error)?;
    verify_native::remaining(deadline)?;
    if let Some(directory) = settings.emit {
        // Publication is the last step, after all proof, independent,
        // canonical encoding and deadline checks have succeeded.
        verify_native::emit_dependent_artifact(directory, &artifact)?;
    }
    Ok(Verdict::Verified)
}

#[cfg(test)]
fn prove(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<mesh_codegen::mir::lower::LoweredSignature>],
    proof_settings: verify_proof::Settings<'_>,
    mode: Mode<'_>,
) -> Result<Verdict, verify_solver::EncodingError> {
    prove_with_reference_report(
        law,
        project,
        checked,
        modules,
        signatures,
        proof_settings,
        mode,
        &mut None,
    )
}

fn prove_with_reference_report(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<mesh_codegen::mir::lower::LoweredSignature>],
    proof_settings: verify_proof::Settings<'_>,
    mode: Mode<'_>,
    reference_request: &mut Option<mesh_verify_core::adjacent_reference::RequestReport>,
) -> Result<Verdict, verify_solver::EncodingError> {
    // A distinct positive artifact can replay only through its own exact
    // source and model gate, before any contextual/authored/helper route.
    if let Mode::Replay(NativeArtifact::Adjacent(artifact)) = mode {
        let bound =
            adjacent_checkpoint::checked_obligation(law, project, checked, modules, signatures)?;
        artifact
            .check_project_bound(
                &bound.requirement,
                &bound.model,
                &bound.bindings,
                &bound.source_digest,
            )
            .map_err(verify_native::replay_error)?;
        return Ok(Verdict::Verified);
    }
    if law.context.is_none()
        && !law
            .expected_types
            .layout_only_nominal_constructors()
            .is_empty()
    {
        return Err(verify_solver::EncodingError::new(
            Code::LawUnverified,
            "Layout-only constructors require a checked nominal context",
        ));
    }
    if !law.helpers.is_empty() {
        return private_helpers::prove(law, project, checked, modules, signatures, mode);
    }
    // A corrupted or stale binding must not reach a context-only model
    // limitation with an unchecked law-local function reference.
    if law
        .expected_types
        .function_references
        .values()
        .any(|reference| matches!(reference, mesh_typeck::FunctionReference::LawHelper(_)))
    {
        return Err(verify_solver::EncodingError::new(
            Code::LawUnverified,
            "Expected law has private helper references without bound selections",
        ));
    }
    if let Some(context) = &law.context {
        // Admission remains ahead of every contextual proof/replay route.
        // Only the explicit type-domain boundary can produce V0003.
        // Lowering failures, other model errors, proof failures and replay
        // refusals remain V0002 and cannot fall back.
        let admission = with_contextual_law(
            law,
            context,
            project,
            checked,
            modules,
            signatures,
            |session, admitted, expected| {
                prove_admitted_contextual(law, session, admitted, expected, proof_settings, mode)
            },
        );
        let mut error = match admission {
            Ok(ContextualAdmission::Admitted(Ok(verdict))) => return Ok(verdict),
            Ok(ContextualAdmission::Admitted(Err(error))) => error,
            Ok(ContextualAdmission::UnsupportedModel(reason)) => {
                let code = if law.proof.is_none() && matches!(mode, Mode::Verify(_)) {
                    Code::LawUnsupported
                } else {
                    Code::LawUnverified
                };
                verify_solver::EncodingError::new(code, reason)
            }
            Err(error) => {
                let mut refusal = verify_solver::EncodingError::new(
                    Code::LawUnverified,
                    format!(
                        "Checked contextual nominal proof-model admission refused: {}",
                        error.reason
                    ),
                );
                refusal.location = error.location;
                refusal
            }
        };
        if matches!(error.code, Code::LawUnverified | Code::LawUnsupported) {
            let range = law.expected.syntax().text_range();
            error.location = error.location.or(Some(MirSourceSpan {
                file: MirSourceId(project.module_parses.len()),
                span: Span::new(range.start().into(), range.end().into()),
            }));
        }
        return Err(error);
    }
    if matches!(mode, Mode::Replay(NativeArtifact::Dependent(_))) {
        return Err(verify_native::replay_error(
            "dependent result evidence requires a current contextual authored result law",
        ));
    }
    if law.proof.is_none()
        && !law
            .signature
            .parts()
            .all(|ty| *ty == Ty::int() || *ty == Ty::bool())
    {
        return Err(format!(
            "automatic result laws require Mesh Int or Bool parameters and result; found {}",
            law.signature
        )
        .into());
    }
    let idx = project
        .compilation_order
        .iter()
        .position(|id| *id == law.module_id)
        .ok_or_else(|| format!("No lowered module for `{}`", law.entry.target.module))?;
    let actual = lowered_function(&modules[idx], &law.symbol)?;
    let (expected_module, expected_signatures) =
        mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &law.expected,
            &law.expected_types,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(MirSourceId(project.module_parses.len())),
        )?;
    let expected_symbol =
        mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
    let expected = lowered_function(&expected_module, &expected_symbol)?;
    if let Mode::Replay(NativeArtifact::Scalar(artifact)) = mode {
        if law.proof.is_some() {
            return Err(verify_native::replay_error(
                "native scalar evidence cannot replace an authored proof",
            ));
        }
        let (model, _, bindings) = verify_solver::extract_bound(modules, actual, expected)?;
        artifact
            .check_project_bound(&law.entry.native_requirement(), &model, &bindings)
            .map_err(verify_native::replay_error)?;
        return Ok(Verdict::Verified);
    }

    match &law.proof {
        Some(proof) => {
            verify_proof::require_unambiguous_definition(modules, actual)?;
            let declared = verify_proof::nominal_declarations(project, checked);
            let callees = verify_proof::checked_callees(project, checked, modules, signatures);
            let mut session =
                verify_proof::ModelSession::new(modules, &declared).with_callees(callees);
            if matches!(
                mode,
                Mode::Verify(Backend::Native)
                    | Mode::Replay(NativeArtifact::Proof(_) | NativeArtifact::List(_))
            ) {
                let deadline = verify_native::deadline_for(30_000)?;
                verify_native::remaining(deadline)?;
                let checked_actual = (
                    actual,
                    &checked.typeck[law.module_id.0 as usize].type_registry,
                );
                let checked_expected = verify_proof::CheckedCallee {
                    function: expected,
                    signature: &law.signature,
                    registry: &law.expected_types.type_registry,
                    lowering: Some(
                        expected_signatures
                            .iter()
                            .find(|entry| entry.symbol == expected_symbol)
                            .ok_or_else(|| {
                                format!("Missing checked signature for law `{expected_symbol}`")
                            })?,
                    ),
                };
                let mut session = session.with_project_owners(project, &law.entry.target.package);
                let evidence = verify_proof::check_native_evidence(
                    &mut session,
                    checked_actual,
                    checked_expected,
                    &proof.term,
                )?;
                verify_native::remaining(deadline)?;
                if let Mode::Replay(artifact) = mode {
                    match (artifact, evidence) {
                        (
                            NativeArtifact::Proof(artifact),
                            verify_proof::NativeProofEvidence::FirstOrder(
                                proposition,
                                evidence,
                                source_digest,
                            ),
                        ) => {
                            let (requirements, declarations) =
                                result_proof_payload(&law.entry, proposition, evidence);
                            artifact
                                .check_project_bound(&requirements, &declarations, source_digest)
                                .map_err(verify_native::replay_error)?;
                        }
                        (
                            NativeArtifact::List(artifact),
                            verify_proof::NativeProofEvidence::List(
                                definitions,
                                goal,
                                _,
                                source_digest,
                            ),
                        ) => {
                            artifact
                                .check_project_bound(
                                    &law.entry.native_requirement(),
                                    &definitions,
                                    &goal,
                                    source_digest,
                                )
                                .map_err(verify_native::replay_error)?;
                        }
                        _ => {
                            return Err(verify_native::replay_error(
                                "native replay calculus does not match the current authored proof",
                            ))
                        }
                    }
                    return Ok(Verdict::Verified);
                }
                if proof_settings.verdict {
                    match &evidence {
                        verify_proof::NativeProofEvidence::FirstOrder(proposition, evidence, _) => {
                            let (_, declarations) = result_proof_payload(
                                &law.entry,
                                proposition.clone(),
                                evidence.clone(),
                            );
                            verify_native::check_independent_proof(&declarations)?;
                        }
                        verify_proof::NativeProofEvidence::List(definitions, goal, evidence, _) => {
                            verify_native::check_independent_list(definitions, goal, evidence)?;
                        }
                    }
                    verify_native::remaining(deadline)?;
                }
                if let Some(directory) = proof_settings.emit {
                    match evidence {
                        verify_proof::NativeProofEvidence::FirstOrder(
                            proposition,
                            evidence,
                            source_digest,
                        ) => {
                            let (requirements, declarations) =
                                result_proof_payload(&law.entry, proposition, evidence);
                            let artifact =
                                ProofArtifact::new_bound(requirements, declarations, source_digest)
                                    .map_err(verify_native::replay_error)?;
                            verify_native::remaining(deadline)?;
                            verify_native::emit_proof_artifact(directory, &artifact)?;
                        }
                        verify_proof::NativeProofEvidence::List(
                            definitions,
                            goal,
                            evidence,
                            source_digest,
                        ) => {
                            let artifact = ListArtifact::new_bound(
                                law.entry.native_requirement(),
                                definitions,
                                goal,
                                evidence,
                                source_digest,
                            )
                            .map_err(verify_native::replay_error)?;
                            verify_native::remaining(deadline)?;
                            verify_native::emit_list_artifact(directory, &artifact)?;
                        }
                    }
                    verify_native::remaining(deadline)?;
                }
                return Ok(Verdict::Verified);
            }
            verify_proof::check(
                &mut session,
                (
                    actual,
                    &checked.typeck[law.module_id.0 as usize].type_registry,
                ),
                verify_proof::CheckedCallee {
                    function: expected,
                    signature: &law.signature,
                    registry: &law.expected_types.type_registry,
                    lowering: Some(
                        expected_signatures
                            .iter()
                            .find(|entry| entry.symbol == expected_symbol)
                            .ok_or_else(|| {
                                format!("Missing checked signature for law `{expected_symbol}`")
                            })?,
                    ),
                },
                &proof.term,
                proof_settings,
            )
        }
        None if matches!(
            mode,
            Mode::Replay(NativeArtifact::Proof(_) | NativeArtifact::List(_))
        ) =>
        {
            Err(verify_native::replay_error(
                "authored proof artifact cannot replace an automatic scalar law",
            ))
        }
        None if matches!(mode, Mode::Verify(Backend::Native)) => {
            let (model, names, bindings) = verify_solver::extract_bound(modules, actual, expected)?;
            let deadline = verify_native::deadline()?;
            let result = verify_native::check_scalar(
                &model,
                &names,
                &bindings,
                law.entry.native_requirement(),
                deadline,
                proof_settings.emit.is_some(),
                proof_settings.verdict,
                || {
                    // The ordinary partial extractor above remains the
                    // first gate. A selected adjacent route additionally
                    // regenerates exact checked-source authority, and
                    // may not substitute a different model or trace.
                    let bound = adjacent_checkpoint::checked_obligation(
                        law, project, checked, modules, signatures,
                    )
                    .map_err(|mut error| {
                        error.code = Code::LawUnverified;
                        error
                    })?;
                    if bound.requirement != law.entry.native_requirement()
                        || bound.model != model
                        || bound.bindings != bindings
                    {
                        return Err(verify_solver::EncodingError::new(
                            Code::LawUnverified,
                            "adjacent checked source disagrees with ordinary scalar extraction",
                        ));
                    }
                    Ok(bound.source_digest)
                },
            )?;
            verify_native::remaining(deadline)?;
            if let (Some(directory), Some(artifact)) =
                (proof_settings.emit, result.artifact.as_ref())
            {
                verify_native::emit_scalar_evidence(directory, artifact, deadline)?;
            }
            Ok(result.verdict)
        }
        None if matches!(mode, Mode::Verify(Backend::Reference)) => {
            use mesh_verify_core::adjacent_reference::{self, Request};
            // Preserve the original reference extractor, including all
            // eager-erasure refusals. Only a structurally matching entire
            // original DAG selects the new reference proof route.
            let (model, names) = verify_solver::extract(modules, actual, expected)?;
            if !adjacent_reference::eligible(&model).map_err(|error| {
                verify_solver::EncodingError::new(Code::LawUnverified, error.to_string())
            })? {
                return verify_solver::check_reference_model(&model, &names);
            }
            // The proven mathematical recheck is not an independent
            // proof artifact. Do not satisfy either stronger flag with
            // solver status, a request, or a native certificate.
            if proof_settings.verdict || proof_settings.emit.is_some() {
                return Err(verify_solver::EncodingError::new(
                    Code::LawUnverified,
                    "reference adjacent independent proof evidence is unavailable; --verdict and --emit-proof are refused",
                ));
            }
            let request = verify_solver::check_reference_adjacent(|| {
                let bound = adjacent_checkpoint::checked_obligation(
                    law, project, checked, modules, signatures,
                )
                .map_err(|mut error| {
                    error.code = Code::LawUnverified;
                    error
                })?;
                if bound.requirement != law.entry.native_requirement() || bound.model != model {
                    return Err(verify_solver::EncodingError::new(
                        Code::LawUnverified,
                        "adjacent reference checked source disagrees with ordinary scalar extraction",
                    ));
                }
                Request::new(
                    bound.requirement,
                    bound.model,
                    bound.bindings,
                    bound.source_digest,
                )
                .map_err(|error| {
                    verify_solver::EncodingError::new(Code::LawUnverified, error.to_string())
                })
            })?;
            *reference_request = Some(request.report().map_err(|error| {
                verify_solver::EncodingError::new(Code::LawUnverified, error.to_string())
            })?);
            Ok(Verdict::Verified)
        }
        None => verify_solver::check(modules, actual, expected),
    }
}

fn expression_location(
    law: &BoundLaw,
    project: &ProjectData,
    location: MirSourceSpan,
) -> Option<Location> {
    let MirSourceSpan { file, span } = location;
    if file.0 == project.module_parses.len() {
        // The standalone law parse substitutes a same-width `fn ` for `law`.
        // Its ranges begin at the declaration, so rebase them into the file.
        let origin = &law.entry.location;
        let lines = LineIndex::new(&law.expected.syntax().text().to_string());
        let mut relative = Location::new(&origin.path, &lines, span);
        if relative.line == 1 {
            relative.column += origin.column - 1;
        }
        relative.line += origin.line - 1;
        relative.start += origin.start;
        relative.end += origin.start;
        return Some(relative);
    }
    project_expression_location(project, location)
}

fn project_expression_location(project: &ProjectData, location: MirSourceSpan) -> Option<Location> {
    let MirSourceSpan { file, span } = location;
    let source = project.module_sources.get(file.0)?;
    let module = project.graph.modules.get(file.0)?;
    let path = portable_path(&module.path).ok()?;
    Some(Location::new(&path, &LineIndex::new(source), span))
}

fn lowered_function<'a>(module: &'a MirModule, symbol: &str) -> Result<&'a MirFunction, String> {
    let mut functions = module
        .functions
        .iter()
        .filter(|function| function.name == symbol);
    let function = functions
        .next()
        .ok_or_else(|| format!("No typed MIR body for `{symbol}`"))?;
    if functions.next().is_some() {
        return Err(format!("Ambiguous typed MIR bodies for `{symbol}`"));
    }
    Ok(function)
}

fn read_baseline(path: &Path) -> Result<Baseline, Diagnostic> {
    let invalid = |reason: &str| {
        Diagnostic::new(
            Code::InvalidArguments,
            format!("Invalid baseline inventory '{}': {reason}", path.display()),
        )
    };
    let source = fs::read_to_string(path).map_err(|error| {
        Diagnostic::new(
            Code::PathNotFound,
            format!(
                "Failed to read baseline inventory '{}': {error}",
                path.display()
            ),
        )
    })?;
    let baseline: Baseline =
        serde_json::from_str(&source).map_err(|error| invalid(&error.to_string()))?;
    if baseline.schema_version != INVENTORY_VERSION || baseline.laws.is_empty() {
        return Err(invalid(
            "expected an inventory of the current version with at least one law",
        ));
    }
    let mut targets = BTreeSet::new();
    for entry in &baseline.laws {
        if !targets.insert(&entry.target) {
            return Err(invalid(&format!("duplicate target `{}`", entry.target)));
        }
        if entry.requirement_digest.len() != 64
            || !entry
                .requirement_digest
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid(&format!("invalid digest for `{}`", entry.target)));
        }
    }
    Ok(baseline)
}

fn compare<'a>(
    baseline: &'a Baseline,
    candidate: impl Iterator<Item = &'a InventoryEntry>,
) -> Vec<PreservationChange<'a>> {
    let mut candidates = BTreeMap::new();
    let mut legacy = BTreeMap::new();
    for entry in candidate {
        candidates.insert(&entry.target, entry);
        if let Some(target) = &entry.legacy_target {
            legacy
                .entry(target)
                .and_modify(|unique| *unique = None)
                .or_insert(Some(entry));
        }
    }
    baseline
        .laws
        .iter()
        .filter_map(|old| {
            let matched = candidates
                .get(&old.target)
                .copied()
                .or_else(|| legacy.get(&old.target).copied().flatten());
            let (change, new_location) = match matched {
                Some(new) if new.requirement_digest == old.requirement_digest => return None,
                Some(new) => ("changed", Some(&new.location)),
                None => ("missing", None),
            };
            Some(PreservationChange {
                target: &old.target,
                change,
                old_location: &old.location,
                new_location,
            })
        })
        .collect()
}

#[cfg(test)]
mod native_named_identity_tests {
    use super::*;

    fn theorem(name: &str) -> logic::Theorem {
        let location = Location {
            path: "laws/sample.law".into(),
            line: 1,
            column: 1,
            start: 0,
            end: 1,
        };
        logic::Theorem {
            entry: InventoryEntry {
                target: Target {
                    package: "fixture".into(),
                    module: "<logic>".into(),
                    function: name.into(),
                    arity: 0,
                    signature: "Prop".into(),
                },
                legacy_target: None,
                access: Access::Theorem,
                requirement_digest: "a".repeat(64),
                declaration: location.clone(),
                location,
            },
            proof_location: None,
        }
    }

    #[test]
    fn first_order_named_verdict_requires_distinct_complete_theorem_ids() {
        let id = |ordinal| NativeDeclarationId {
            module: [1; 32],
            ordinal,
        };
        let decl = |ordinal| NativeDeclaration::Theorem {
            id: id(ordinal),
            proposition: NativeProposition::True,
            evidence: NativeEvidence::Truth,
        };
        let theorems = [theorem("alpha"), theorem("beta")];
        let declarations = [decl(0), decl(1)];
        let valid = BTreeMap::from([("alpha".into(), id(0)), ("beta".into(), id(1))]);
        assert!(named_proof_requirements(&theorems, &valid, &declarations).is_ok());
        for invalid in [
            BTreeMap::from([("alpha".into(), id(0)), ("beta".into(), id(0))]),
            BTreeMap::from([("alpha".into(), id(0)), ("beta".into(), id(2))]),
            BTreeMap::from([("alpha".into(), id(0)), ("other".into(), id(1))]),
            BTreeMap::from([("alpha".into(), id(0))]),
        ] {
            assert!(named_proof_requirements(&theorems, &invalid, &declarations).is_err());
        }
    }

    #[test]
    fn dependent_named_verdict_distinguishes_library_and_user_coverage() {
        use mesh_verify_core::dependent::{Declaration, Expr, GlobalId, Node};
        let id = |owner, ordinal| GlobalId {
            owner: [owner; 32],
            ordinal,
        };
        let decl = |owner, ordinal| {
            let nat = Expr::new(Node::Nat).unwrap();
            let zero = Expr::new(Node::NatLit(0)).unwrap();
            Declaration::Theorem {
                id: id(owner, ordinal),
                proposition: Expr::new(Node::Eq(nat.clone(), zero.clone(), zero.clone())).unwrap(),
                evidence: Expr::new(Node::Refl(nat, zero)).unwrap(),
            }
        };
        let theorems = [theorem("alpha"), theorem("beta")];
        let declarations = [decl(2, 0), decl(1, 0), decl(1, 1)];
        let valid = BTreeMap::from([("alpha".into(), id(1, 0)), ("beta".into(), id(1, 1))]);
        assert!(named_dependent_requirements(&theorems, &valid, &declarations).is_ok());
        for invalid in [
            BTreeMap::from([("alpha".into(), id(1, 0)), ("beta".into(), id(1, 0))]),
            BTreeMap::from([("alpha".into(), id(1, 0)), ("beta".into(), id(2, 0))]),
            BTreeMap::from([("alpha".into(), id(1, 0)), ("beta".into(), id(1, 2))]),
            BTreeMap::from([("alpha".into(), id(1, 0))]),
        ] {
            assert!(named_dependent_requirements(&theorems, &invalid, &declarations).is_err());
        }
    }
}

#[cfg(test)]
#[path = "verify_assess_observation_tests.rs"]
mod assess_observation_tests;

#[cfg(test)]
pub(crate) fn pinned_adjacent_reference_sources() -> mesh_verify_core::adjacent_reference::Request {
    contextual_admission_tests::prove_reference_adjacent_generic();
    assess_observation_tests::prove_reference_adjacent_archived()
}

#[cfg(test)]
pub(crate) fn pinned_adjacent_reference_wire_reproof() {
    assess_observation_tests::reference_request_wire_reproof();
}

#[cfg(test)]
pub(crate) fn pinned_adjacent_lean_reference() {
    contextual_admission_tests::prove_lean_adjacent_generic();
    assess_observation_tests::prove_lean_adjacent_archived();
}

#[cfg(test)]
mod contextual_admission_tests {
    use super::*;
    use mesh_codegen::mir::lower::LoweredSignature;
    use mesh_codegen::mir::MirType;
    use mesh_pkg::project::{check_project, load_modules, read_file};

    const IMPLEMENTATION: &str = include_str!("../tests/fixtures/context/context_admission.mpl");
    const REQUIREMENT: &str = include_str!("../tests/fixtures/context/context_admission.law");

    struct Fixture {
        _directory: tempfile::TempDir,
        project: ProjectData,
        checked: CheckedProject,
        modules: Vec<MirModule>,
        signatures: Vec<Vec<LoweredSignature>>,
        law: BoundLaw,
    }

    fn fixture(file: &str, implementation: &str, requirement: &str) -> Fixture {
        fixture_with_sources(file, implementation, requirement, &[])
    }

    fn fixture_with_sources(
        file: &str,
        implementation: &str,
        requirement: &str,
        other_sources: &[(&str, &str)],
    ) -> Fixture {
        fixture_with_dependency(file, implementation, requirement, other_sources, None)
    }

    fn fixture_with_dependency(
        file: &str,
        implementation: &str,
        requirement: &str,
        other_sources: &[(&str, &str)],
        dependency_source: Option<&str>,
    ) -> Fixture {
        let directory = tempfile::tempdir().unwrap();
        let mut manifest = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n".to_owned();
        let root = if let Some(source) = dependency_source {
            let root = directory.path().join("app");
            let dependency = directory.path().join("record");
            fs::create_dir_all(&root).unwrap();
            fs::create_dir_all(&dependency).unwrap();
            fs::write(
                dependency.join("mesh.toml"),
                "[package]\nname = \"bind-record\"\nversion = \"0.1.0\"\n",
            )
            .unwrap();
            fs::write(dependency.join("record_json.mpl"), source).unwrap();
            manifest.push_str("[dependencies]\nbind-record = { path = \"../record\" }\n");
            root
        } else {
            directory.path().to_path_buf()
        };
        fs::write(root.join("mesh.toml"), manifest).unwrap();
        // Force dependency order to differ from module-id order. The target
        // file sorts before Zzz, but its ordinary import makes Zzz lower first.
        fs::write(root.join("aaa.mpl"), "fn unused() -> Int = 1\n").unwrap();
        fs::write(
            root.join("zzz.mpl"),
            "pub fn dependency_value() -> Int = 1\n",
        )
        .unwrap();
        fs::write(
            root.join(file),
            format!("from Zzz import dependency_value\n{implementation}"),
        )
        .unwrap();
        for (file, source) in other_sources {
            fs::write(root.join(file), source).unwrap();
        }
        let project = load_modules(&root, None, &[], false, &read_file).unwrap();
        let mut checked = check_project(&project, false);
        for result in &checked.typeck {
            assert!(result.errors.is_empty(), "{:?}", result.errors);
        }
        let path = "laws/context_admission.law";
        let source = SourceFile::new(PathBuf::from(path), requirement.to_owned());
        let mut laws = bind_file(
            "fixture",
            path,
            &source,
            mesh_parser::law::parse(requirement).unwrap(),
            &project,
            &checked,
        )
        .unwrap();
        assert_eq!(laws.len(), 1);
        let law = laws.pop().unwrap();
        let owner_index = project
            .compilation_order
            .iter()
            .position(|id| *id == law.module_id)
            .unwrap();
        let dependency = project.graph.resolve("Zzz").unwrap();
        let dependency_index = project
            .compilation_order
            .iter()
            .position(|id| *id == dependency)
            .unwrap();
        assert!(law.module_id.0 < dependency.0);
        assert!(dependency_index < owner_index);
        assert_ne!(owner_index, law.module_id.0 as usize);
        let ids = source_ids(&project);
        let mut lowering = crate::VerificationLowering::default();
        let modules = crate::lower_checked_modules(
            &project,
            &mut checked,
            |parse| ids.get(&std::ptr::from_ref(parse)).copied(),
            &[],
            Some(&mut lowering),
            &mut Reporter::stderr(mesh_diagnostics::Format::Json),
        )
        .unwrap();
        Fixture {
            _directory: directory,
            project,
            checked,
            modules,
            signatures: lowering.signatures,
            law,
        }
    }

    fn admit(law: &BoundLaw, project: &Fixture) -> Result<[u8; 32], verify_solver::EncodingError> {
        with_contextual_law(
            law,
            law.context.as_ref().unwrap(),
            &project.project,
            &project.checked,
            &project.modules,
            &project.signatures,
            |_, admitted, _| admitted.digest,
        )
        .and_then(|admission| match admission {
            ContextualAdmission::Admitted(digest) => Ok(digest),
            ContextualAdmission::UnsupportedModel(reason) => Err(reason.into()),
        })
    }

    use verify_proof::model::guarded_probe::evaluator as probe;

    fn guarded_fixture(body: &str, expected: &str, predicate: Option<&str>) -> Fixture {
        let mut source = String::from(
            "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\n\
             fn ignored(value :: Int) -> Int = 7\n",
        );
        let mut law = String::from(
            "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\n",
        );
        if let Some(predicate) = predicate {
            source.push_str(&format!(
                "pub fn eligible(input :: Reading) -> Bool = {predicate}\n"
            ));
            law.push_str("premise calc from GuardedProbe import eligible\n");
        }
        source.push_str(&format!(
            "pub fn calc(input :: Reading) -> Int do\n{body}\nend\n"
        ));
        law.push_str(&format!(
            "law calc(input :: Reading) -> Int do\n{expected}\nend\n"
        ));
        fixture("guarded_probe.mpl", &source, &law)
    }

    fn guarded_model(
        law: &BoundLaw,
        fixture: &Fixture,
    ) -> Result<probe::Model, verify_solver::EncodingError> {
        let context = law.context.as_ref().unwrap();
        with_checked_contextual_law(
            law,
            context,
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
            |session, binding, _| {
                assert!(contextual_model_limitation(law, context).is_none());
                assert!(law
                    .expected_types
                    .layout_only_nominal_constructors()
                    .is_empty());
                let model = verify_proof::model::guarded_probe::extract(
                    session,
                    binding,
                    &law.entry.requirement_digest,
                )?;
                // Even a model without partial arithmetic cannot use the
                // ordinary canonical or project digest from a probe session.
                assert!(session.canonical_digest(&[]).is_err());
                assert!(session.project_model_digest(&[]).is_err());
                assert!(session.admit_contextual_result(binding).is_err());
                Ok(model)
            },
        )
    }

    fn guarded_args(n: i64, d: i64) -> [probe::Value; 1] {
        use mesh_verify_core::scalar::{Sort, Value};
        [probe::Value::Record(
            probe::Record {
                package: "fixture".into(),
                module: "GuardedProbe".into(),
                name: "Reading".into(),
                fields: vec![
                    ("numerator".into(), Sort::Int),
                    ("denominator".into(), Sort::Int),
                ],
            },
            vec![Value::Int(n), Value::Int(d)],
        )]
    }

    fn guarded_same(n: i64) -> probe::Observation {
        let value = probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(n));
        probe::Observation::Compared {
            actual: value.clone(),
            expected: value,
        }
    }

    #[test]
    fn guarded_probe_checked_nominal_partial_model_keeps_production_refusal() {
        for (op, result) in [("/", i64::MIN), ("%", 0)] {
            let body = format!("input.numerator {op} input.denominator");
            let fixture = guarded_fixture(&body, &body, Some("input.denominator != 0"));
            let model = guarded_model(&fixture.law, &fixture).unwrap();
            assert_eq!(
                model.observe(model.identity(), &guarded_args(i64::MIN, -1)),
                Ok(guarded_same(result))
            );
            assert_eq!(
                model.observe(model.identity(), &guarded_args(7, 0)),
                Ok(probe::Observation::OutsideDomain)
            );
            assert_refused(
                &fixture,
                Code::LawUnverified,
                "unsupported kernel model binary operator",
            );
        }
        let fixture = guarded_fixture(
            "if input.denominator != 0 do\n  input.numerator / input.denominator\nelse\n  7\nend",
            "7",
            None,
        );
        let model = guarded_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(7))
        );
        let mut wrong = guarded_args(1, 0);
        let probe::Value::Record(owner, _) = &mut wrong[0] else {
            unreachable!()
        };
        owner.module = "Other".into();
        assert_eq!(
            model.observe(model.identity(), &wrong),
            Err(probe::Error::InvalidModel)
        );
        let mut wrong = guarded_args(1, 0);
        let probe::Value::Record(owner, _) = &mut wrong[0] else {
            unreachable!()
        };
        owner.fields.reverse();
        assert_eq!(
            model.observe(model.identity(), &wrong),
            Err(probe::Error::InvalidModel)
        );
    }

    #[test]
    fn guarded_probe_checked_eager_evaluation_and_short_circuit() {
        for body in [
            "ignored(input.numerator / input.denominator)",
            "let unused = input.numerator / input.denominator\n7",
            "input.numerator / input.denominator\n7",
            // Reversed source initializer order, with the unused field
            // undefined. Projection is not permission to discard it.
            "let next = Reading { denominator: input.numerator / input.denominator, numerator: 7 }\nnext.numerator",
        ] {
            let fixture = guarded_fixture(body, "7", None);
            let model = guarded_model(&fixture.law, &fixture).unwrap();
            assert_eq!(model.observe(model.identity(), &guarded_args(1, 1)), Ok(guarded_same(7)));
            assert_eq!(model.observe(model.identity(), &guarded_args(1, 0)), Err(probe::Error::Undefined(probe::Root::Actual)));
        }
        for body in [
            "if input.denominator != 0 && input.numerator / input.denominator == 1 do\n  7\nelse\n  7\nend",
            "if input.denominator == 0 || input.numerator / input.denominator == 1 do\n  7\nelse\n  7\nend",
        ] {
            let fixture = guarded_fixture(body, "7", None);
            let model = guarded_model(&fixture.law, &fixture).unwrap();
            assert_eq!(model.observe(model.identity(), &guarded_args(1, 0)), Ok(guarded_same(7)));
        }
        let fixture = guarded_fixture(
            "let next = Reading { denominator: input.numerator / input.denominator, numerator: 7 }\nnext.denominator",
            "input.numerator / input.denominator", None,
        );
        let model = guarded_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-7, 3)),
            Ok(guarded_same(-2))
        );
    }

    #[test]
    fn guarded_probe_checked_guard_denominator_and_stale_binding() {
        let actual = "input.numerator / input.denominator";
        let predicate = "input.denominator != 0";
        let fixture = guarded_fixture(actual, "7", Some(predicate));
        let model = guarded_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.identity(),
            guarded_model(&fixture.law, &fixture).unwrap().identity()
        );
        let mutation = guarded_fixture(
            "input.numerator / (input.denominator - 1)",
            "7",
            Some(predicate),
        );
        let changed = guarded_model(&mutation.law, &mutation).unwrap();
        assert_eq!(changed.identity().requirement, model.identity().requirement);
        assert_ne!(changed.identity().model, model.identity().model);
        assert_eq!(
            changed.observe(model.identity(), &guarded_args(7, 1)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            changed.observe(changed.identity(), &guarded_args(7, 1)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );

        let mutation = guarded_fixture(actual, "7", Some("input.denominator == 0"));
        assert!(guarded_model(&fixture.law, &mutation)
            .err()
            .unwrap()
            .reason
            .contains("bound requirement"));
        let changed = guarded_model(&mutation.law, &mutation).unwrap();
        assert_ne!(changed.identity().requirement, model.identity().requirement);
        assert_ne!(changed.identity().model, model.identity().model);
        assert_eq!(
            changed.observe(model.identity(), &guarded_args(7, 0)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            changed.observe(changed.identity(), &guarded_args(7, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
    }

    #[test]
    fn guarded_probe_checked_field_and_helper_identity() {
        const REQUIREMENT: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do 7 end\n";
        let source = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\nfn helper(n :: Int) -> Int = 7\npub fn calc(input :: Reading) -> Int = helper(input.numerator / input.denominator)\n";
        let fixture = fixture("guarded_probe.mpl", source, REQUIREMENT);
        let original = guarded_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            original.observe(original.identity(), &guarded_args(7, 1)),
            Ok(guarded_same(7))
        );

        let edited = source.replace("Int = 7", "Int = 8");
        let edited = fixture_with_sources("guarded_probe.mpl", &edited, REQUIREMENT, &[]);
        let model = guarded_model(&edited.law, &edited).unwrap();
        assert_eq!(
            model.identity().requirement,
            original.identity().requirement
        );
        assert_ne!(model.identity().model, original.identity().model);
        assert_eq!(
            model.observe(original.identity(), &guarded_args(7, 1)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(7, 1)),
            Ok(probe::Observation::Compared {
                actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(8)),
                expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(7)),
            }),
        );

        let edited = source.replace(
            "numerator :: Int\n  denominator :: Int",
            "denominator :: Int\n  numerator :: Int",
        );
        let edited = fixture_with_sources("guarded_probe.mpl", &edited, REQUIREMENT, &[]);
        let model = guarded_model(&edited.law, &edited).unwrap();
        assert_ne!(model.identity().model, original.identity().model);
        assert_eq!(
            model.observe(model.identity(), &guarded_args(7, 1)),
            Err(probe::Error::InvalidModel)
        );
    }

    #[test]
    fn guarded_probe_does_not_change_ordinary_proof_or_replay_admission() {
        const REQUIREMENT: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do 7 end\nproof calc do refl end\n";
        let source = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\npub fn calc(input :: Reading) -> Int = 7\n";
        let ordinary = fixture("guarded_probe.mpl", source, REQUIREMENT);
        let ordinary_digest = admit(&ordinary.law, &ordinary).unwrap();
        let diagnostic = guarded_model(&ordinary.law, &ordinary).unwrap();
        assert_ne!(ordinary_digest, diagnostic.identity().model);
        let evidence = tempfile::tempdir().unwrap();
        assert!(matches!(
            prove(
                &ordinary.law,
                &ordinary.project,
                &ordinary.checked,
                &ordinary.modules,
                &ordinary.signatures,
                verify_proof::Settings {
                    emit: Some(evidence.path()),
                    verdict: true
                },
                Mode::Verify(Backend::Native),
            ),
            Ok(Verdict::Verified)
        ));
        let files = fs::read_dir(evidence.path())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(files.len(), 1);
        let artifact = verify_native::load_artifact(&files[0].path()).unwrap();
        let settings = verify_proof::Settings {
            emit: None,
            verdict: true,
        };
        assert!(matches!(
            prove(
                &ordinary.law,
                &ordinary.project,
                &ordinary.checked,
                &ordinary.modules,
                &ordinary.signatures,
                settings,
                Mode::Replay(&artifact),
            ),
            Ok(Verdict::Verified)
        ));
        let changed = source.replace(
            "= 7",
            "do\n  let unused = input.numerator / input.denominator\n  7\nend",
        );
        let changed = fixture("guarded_probe.mpl", &changed, REQUIREMENT);
        assert_eq!(
            changed.law.entry.requirement_digest,
            ordinary.law.entry.requirement_digest
        );
        assert_refused(
            &changed,
            Code::LawUnverified,
            "unsupported kernel model binary operator",
        );
        let replay = prove(
            &changed.law,
            &changed.project,
            &changed.checked,
            &changed.modules,
            &changed.signatures,
            settings,
            Mode::Replay(&artifact),
        )
        .err()
        .expect("partial contextual replay must refuse");
        assert_eq!(replay.code, Code::LawUnverified);
        assert!(replay
            .reason
            .contains("unsupported kernel model binary operator"));
    }

    #[test]
    fn guarded_probe_does_not_admit_a_partial_source_premise() {
        let requirement = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do 7 end\n";
        let fixture = fixture(
            "guarded_probe.mpl",
            "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\npub fn eligible(input :: Reading) -> Bool = input.numerator / input.denominator == 7\npub fn calc(input :: Reading) -> Int = 7\n",
            requirement,
        );
        let candidate = requirement.replace(
            "law calc",
            "premise calc from GuardedProbe import eligible\nlaw calc",
        );
        let path = "laws/context_admission.law";
        let source = SourceFile::new(PathBuf::from(path), candidate.clone());
        let error = bind_file(
            "fixture",
            path,
            &source,
            mesh_parser::law::parse(&candidate).unwrap(),
            &fixture.project,
            &fixture.checked,
        )
        .err()
        .expect("ordinary source premise gate must refuse division");
        assert!(crate::diagnostic_reason(&error).contains("Checked premise source refused"));
    }

    #[test]
    fn guarded_probe_checked_selected_rhs_and_distinct_branch_values() {
        for (op, rhs_true) in [("/", 4), ("%", 0)] {
            for (logical, conjunction) in [("&&", true), ("||", false)] {
                let body = format!(
                    "if input.numerator != 0 {logical} 8 {op} input.denominator == {rhs_true} do\n  17\nelse\n  29\nend"
                );
                let fixture = guarded_fixture(&body, "17", None);
                let model = guarded_model(&fixture.law, &fixture).unwrap();
                let cases = if conjunction {
                    [
                        (0, 0, Some(29)),
                        (1, 0, None),
                        (1, 2, Some(17)),
                        (0, 2, Some(29)),
                        (1, 3, Some(29)),
                    ]
                } else {
                    [
                        (1, 0, Some(17)),
                        (0, 0, None),
                        (0, 2, Some(17)),
                        (1, 3, Some(17)),
                        (0, 3, Some(29)),
                    ]
                };
                for (n, d, expected_actual) in cases {
                    let expected = match expected_actual {
                        Some(n) => Ok(probe::Observation::Compared {
                            actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(n)),
                            expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(
                                17,
                            )),
                        }),
                        None => Err(probe::Error::Undefined(probe::Root::Actual)),
                    };
                    assert_eq!(
                        model.observe(model.identity(), &guarded_args(n, d)),
                        expected,
                        "{logical} with {op}, input ({n}, {d})"
                    );
                }
            }
        }
    }

    #[test]
    fn guarded_probe_refuses_stale_owner_after_checked_project_rebinding() {
        const DECLARATION: &str =
            "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\n";
        const FUNCTION: &str =
            "pub fn calc(input :: Reading) -> Int = input.numerator / input.denominator\n";
        const REQUIREMENT: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do 7 end\n";
        let original = fixture_with_sources(
            "guarded_probe.mpl",
            &format!("{DECLARATION}{FUNCTION}"),
            REQUIREMENT,
            &[("shapes.mpl", "fn placeholder() -> Int = 0\n")],
        );
        let model = guarded_model(&original.law, &original).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(7, 1)),
            Ok(guarded_same(7))
        );

        // Move the same public nominal declaration to a genuinely different
        // checked module. Keep the target module, signature, native symbol,
        // body and byte span unchanged. No mutation of BoundLaw or input.
        let import = "from Shapes import Reading\n";
        let rebound_source = format!(
            "{import}{}{FUNCTION}",
            "\n".repeat(DECLARATION.len() - import.len()),
        );
        let rebound_requirement = REQUIREMENT.replace(
            "context from GuardedProbe import Reading",
            "context from Shapes import Reading",
        );
        let rebound = fixture_with_sources(
            "guarded_probe.mpl",
            &rebound_source,
            &rebound_requirement,
            &[("shapes.mpl", DECLARATION)],
        );
        assert_eq!(original.law.module_id, rebound.law.module_id);
        assert_eq!(original.law.symbol, rebound.law.symbol);
        assert_eq!(original.law.signature, rebound.law.signature);
        assert_eq!(
            original.law.entry.declaration.start,
            rebound.law.entry.declaration.start
        );
        assert_eq!(
            original.law.entry.declaration.end,
            rebound.law.entry.declaration.end
        );
        assert_ne!(
            original.law.entry.requirement_digest,
            rebound.law.entry.requirement_digest
        );
        let old_context = original.law.context.as_ref().unwrap();
        let new_context = rebound.law.context.as_ref().unwrap();
        let owners =
            contextual_nominal_owners(new_context, &rebound.project, &rebound.checked).unwrap();
        assert_eq!(owners["Reading"].module, "Shapes");
        assert_ne!(
            old_context.nominal_owners["Reading"].id,
            new_context.nominal_owners["Reading"].id
        );
        let reason =
            "contextual nominal `GuardedProbe.Reading` has no unique checked public declaration";
        let stale = contextual_nominal_owners(old_context, &rebound.project, &rebound.checked)
            .err()
            .expect("old owner cannot bind to the rebuilt project");
        assert!(stale.reason.contains(reason), "{}", stale.reason);
        let stale = guarded_model(&original.law, &rebound)
            .err()
            .expect("stale checked nominal owner must refuse model extraction");
        assert!(stale.reason.contains(reason), "{}", stale.reason);
        // Even a newly bound lawful owner remains outside the current
        // production cross-module model slice; no admission is added.
        assert_refused(
            &rebound,
            Code::LawUnsupported,
            "checked cross-module nominal",
        );
    }

    const TEXT: &str = include_str!("../tests/fixtures/context/context_text.mpl");
    const TEXT_LAW: &str = include_str!("../tests/fixtures/context/context_text.law");
    const STATUS_LAW: &str = include_str!("../tests/fixtures/context/context_result.law");

    fn assert_refused(fixture: &Fixture, code: Code, reason: &str) {
        for backend in [Backend::Native, Backend::Reference] {
            for verdict in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let evidence = dir.path().join("evidence");
                let error = match prove(
                    &fixture.law,
                    &fixture.project,
                    &fixture.checked,
                    &fixture.modules,
                    &fixture.signatures,
                    verify_proof::Settings {
                        emit: Some(&evidence),
                        verdict,
                    },
                    Mode::Verify(backend),
                ) {
                    Err(error) => error,
                    Ok(_) => panic!("unexpected verification success"),
                };
                assert_eq!(error.code, code, "{}", error.reason);
                assert!(error.reason.contains(reason), "{}", error.reason);
                assert!(!evidence.exists());
            }
        }
    }

    fn owner_index(fixture: &Fixture) -> usize {
        fixture
            .project
            .compilation_order
            .iter()
            .position(|id| *id == fixture.law.module_id)
            .unwrap()
    }

    const MATCHER_PENDING: &str =
        include_str!("../tests/fixtures/context/bind_simple_matcher/laws-pending/selection.law");

    fn bind_matcher_pending(
        requirement: &str,
        project: &ProjectData,
        checked: &CheckedProject,
    ) -> Result<Vec<BoundLaw>, Diagnostic> {
        let path = "laws-pending/selection.law";
        let source = SourceFile::new(PathBuf::from(path), requirement.to_owned());
        bind_file(
            "bind-loader-gate",
            path,
            &source,
            mesh_parser::law::parse(requirement).unwrap(),
            project,
            checked,
        )
    }

    fn authentic_matcher_fixture() -> Fixture {
        let directory = tempfile::tempdir().unwrap();
        for (path, source) in [
            (
                "mesh.toml",
                include_str!("../tests/fixtures/context/bind_simple_matcher/mesh.toml"),
            ),
            (
                "main.mpl",
                include_str!("../tests/fixtures/context/bind_simple_matcher/main.mpl"),
            ),
            (
                "matcher.mpl",
                include_str!("../tests/fixtures/context/bind_simple_matcher/matcher.mpl"),
            ),
            (
                "laws/selection.law",
                include_str!("../tests/fixtures/context/bind_simple_matcher/laws/selection.law"),
            ),
            ("laws-pending/selection.law", MATCHER_PENDING),
            (
                "laws-pending/README.md",
                include_str!(
                    "../tests/fixtures/context/bind_simple_matcher/laws-pending/README.md"
                ),
            ),
            (
                "tests/matcher.test.mpl",
                include_str!(
                    "../tests/fixtures/context/bind_simple_matcher/tests/matcher.test.mpl"
                ),
            ),
        ] {
            let path = directory.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
        let project = load_modules(directory.path(), None, &[], false, &read_file).unwrap();
        let mut checked = check_project(&project, false);
        for result in &checked.typeck {
            assert!(result.errors.is_empty(), "{:?}", result.errors);
        }
        let mut laws = bind_matcher_pending(MATCHER_PENDING, &project, &checked).unwrap();
        assert_eq!(laws.len(), 1);
        let law = laws.pop().unwrap();
        let ids = source_ids(&project);
        let mut lowering = crate::VerificationLowering::default();
        let modules = crate::lower_checked_modules(
            &project,
            &mut checked,
            |parse| ids.get(&std::ptr::from_ref(parse)).copied(),
            &[],
            Some(&mut lowering),
            &mut Reporter::stderr(mesh_diagnostics::Format::Json),
        )
        .unwrap();
        Fixture {
            _directory: directory,
            project,
            checked,
            modules,
            signatures: lowering.signatures,
            law,
        }
    }

    #[test]
    fn authentic_matcher_binds_unused_conflicting_constructor_before_model_refusal() {
        let mut fixture = authentic_matcher_fixture();
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        assert_eq!(
            law.expected_types.layout_only_nominal_constructors(),
            &[("Value".to_owned(), "Text".to_owned())]
        );
        assert_eq!(
            context
                .nominal_owners
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["Fields", "Match", "Value", "Winner"]
        );
        assert!(context
            .nominal_owners
            .values()
            .all(|owner| owner.module == "Matcher" && owner.id == law.module_id));
        let owner = owner_index(&fixture);
        for registry in [
            &context.selected,
            &law.expected_types.type_registry,
            &fixture.checked.typeck[law.module_id.0 as usize].type_registry,
        ] {
            let variants = &registry.sum_type_defs["Value"].variants;
            assert_eq!(variants.len(), 3);
            for (variant, (name, ty)) in variants.iter().zip([
                ("Whole", Ty::int()),
                ("Decimal", Ty::float()),
                ("Text", Ty::string()),
            ]) {
                assert_eq!(variant.name, name);
                assert!(
                    matches!(variant.fields.as_slice(), [mesh_typeck::VariantFieldInfo::Positional(field)] if *field == ty)
                );
            }
        }

        // The original unsupported signature still controls the outcome; the
        // withheld name is not a new model-limitation classification.
        let reason = "checked signature type `Option<Match>`";
        assert_refused(&fixture, Code::LawUnsupported, reason);

        for expression in [
            "let _ = Text(\"sample\")",
            "let _ = Value.Text(\"sample\")",
            "let _ = DbValue.Text(\"sample\")",
            "let _ = case Value.Whole(1) do\n    Text(_) -> 1\n    _ -> 0\n  end",
            "let _ = case Value.Whole(1) do\n    Value.Text(_) -> 1\n    _ -> 0\n  end",
            "let _ = case Value.Whole(1) do\n    Text -> 1\n    _ -> 0\n  end",
        ] {
            let bad = MATCHER_PENDING.replace(
                "  case (first, candidate) do",
                &format!("  {expression}\n  case (first, candidate) do"),
            );
            let error = bind_matcher_pending(&bad, &fixture.project, &fixture.checked)
                .err()
                .expect("conflicting spelling must not bind");
            assert_eq!(error.code(), Code::LawBindingUnresolved);
            assert!(
                error.message().contains(
                    "Context import `Value` conflicts with type or constructor name `Text`"
                ),
                "{error:?}"
            );
        }

        let missing = MATCHER_PENDING.replace("context from Matcher import Value\n", "");
        let error = bind_matcher_pending(&missing, &fixture.project, &fixture.checked)
            .err()
            .expect("incomplete nominal closure must not bind");
        assert_eq!(error.code(), Code::LawBindingUnresolved);
        assert!(error.message().contains("unbound or inadmissible type"));

        let original = fixture.modules[owner].clone();
        let value = original
            .sum_types
            .iter()
            .find(|def| def.name == "Value")
            .unwrap();
        assert_eq!(
            value
                .variants
                .iter()
                .map(|variant| (
                    variant.name.as_str(),
                    variant.tag,
                    variant.fields.as_slice()
                ))
                .collect::<Vec<_>>(),
            [
                ("Whole", 0, [MirType::Int].as_slice()),
                ("Decimal", 1, [MirType::Float].as_slice()),
                ("Text", 2, [MirType::String].as_slice()),
            ]
        );
        for mutation in 0..4 {
            let mut wrong = original.clone();
            let variants = &mut wrong
                .sum_types
                .iter_mut()
                .find(|def| def.name == "Value")
                .unwrap()
                .variants;
            match mutation {
                0 => variants[2].tag = 0,
                1 => variants[2].fields[0] = MirType::Int,
                2 => {
                    variants.pop();
                }
                _ => variants.swap(0, 2),
            }
            fixture.modules[owner] = wrong;
            assert_refused(
                &fixture,
                Code::LawUnverified,
                "native MIR layout disagree for `Value`",
            );
        }
        fixture.modules[owner] = original;
        assert_refused(&fixture, Code::LawUnsupported, reason);

        // A layout-only variant is not optional in the checked registry either.
        let value = fixture.law.expected_types.type_registry.sum_type_defs["Value"].clone();
        fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .get_mut("Value")
            .unwrap()
            .variants
            .pop();
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "checked contextual nominal layout disagrees for `Value`",
        );
        fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .insert("Value".into(), value);
        assert_refused(&fixture, Code::LawUnsupported, reason);

        // Independently lower the expected expression and corrupt its hidden
        // variant's concrete layout. The same admission gate must refuse it.
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let (expected_module, entries) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                MirSourceId(fixture.project.module_parses.len()),
            )
            .unwrap();
        let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
        let callees = verify_proof::checked_callees(
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
        );
        let actual = callees[law.symbol.as_str()];
        let session = verify_proof::ModelSession::new(&fixture.modules, &declarations)
            .with_callees(callees)
            .with_project_owners(&fixture.project, &law.entry.target.package);
        let entry = &entries[0];
        let check = |module: &MirModule| {
            session
                .check_contextual_result(
                    context.owner,
                    &context.module,
                    &law.entry.target.package,
                    &context.selected,
                    &contextual_nominal_owners(context, &fixture.project, &fixture.checked)
                        .unwrap(),
                    actual,
                    verify_proof::CheckedCallee {
                        function: lowered_function(module, &entry.symbol).unwrap(),
                        signature: &entry.signature,
                        registry: &law.expected_types.type_registry,
                        lowering: Some(entry),
                    },
                    None,
                    module,
                )
                .map(|_| ())
        };
        check(&expected_module).unwrap();
        for mutation in 0..3 {
            let mut wrong = expected_module.clone();
            let variants = &mut wrong
                .sum_types
                .iter_mut()
                .find(|def| def.name == "Value")
                .unwrap()
                .variants;
            match mutation {
                0 => variants[2].tag = 0,
                1 => variants[2].fields[0] = MirType::Int,
                _ => {
                    variants.pop();
                }
            }
            assert!(check(&wrong)
                .unwrap_err()
                .reason
                .contains("native MIR layout disagree for `Value`"));
        }
    }

    #[test]
    fn layout_only_constructor_binding_remains_ineligible_for_proof_and_replay() {
        let implementation = "pub type Payload do\n  Text(Int)\nend\npub fn keep(value :: Payload) -> Payload = value\n";
        let requirement = "context from Collision import Payload\nfrom Collision import keep\nlaw keep(value :: Payload) -> Payload do value end\n";
        let reason = "layout-only constructors is not eligible for proof admission";
        let mut no_proof = fixture("collision.mpl", implementation, requirement);
        assert!(
            contextual_model_limitation(&no_proof.law, no_proof.law.context.as_ref().unwrap())
                .is_none()
        );
        assert_refused(&no_proof, Code::LawUnverified, reason);
        let context = no_proof.law.context.take();
        assert_refused(
            &no_proof,
            Code::LawUnverified,
            "Layout-only constructors require a checked nominal context",
        );
        no_proof.law.context = context;
        let authored = fixture(
            "collision.mpl",
            implementation,
            &format!("{requirement}proof keep do refl end\n"),
        );
        assert!(authored.law.proof.is_some());
        assert_refused(&authored, Code::LawUnverified, reason);

        // A previously supported scalar verification route must still emit
        // and replay its genuine evidence. Passing that artifact to the
        // context-only prove route must not bypass the new refusal.
        let scalar = fixture(
            "scalar_keep.mpl",
            "pub fn keep(n :: Int) -> Int = n\n",
            "from ScalarKeep import keep\nlaw keep(n :: Int) -> Int do n end\n",
        );
        let evidence = tempfile::tempdir().unwrap();
        let settings = verify_proof::Settings {
            emit: Some(evidence.path()),
            verdict: true,
        };
        assert!(matches!(
            prove(
                &scalar.law,
                &scalar.project,
                &scalar.checked,
                &scalar.modules,
                &scalar.signatures,
                settings,
                Mode::Verify(Backend::Native)
            ),
            Ok(Verdict::Verified)
        ));
        let files = fs::read_dir(evidence.path())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(files.len(), 1);
        let artifact = verify_native::load_artifact(&files[0].path()).unwrap();
        let replay_settings = verify_proof::Settings {
            emit: None,
            verdict: true,
        };
        assert!(matches!(
            prove(
                &scalar.law,
                &scalar.project,
                &scalar.checked,
                &scalar.modules,
                &scalar.signatures,
                replay_settings,
                Mode::Replay(&artifact)
            ),
            Ok(Verdict::Verified)
        ));
        let error = prove(
            &authored.law,
            &authored.project,
            &authored.checked,
            &authored.modules,
            &authored.signatures,
            verify_proof::Settings {
                emit: None,
                verdict: true,
            },
            Mode::Replay(&artifact),
        )
        .err()
        .expect("layout-only context must refuse replay");
        assert_eq!(error.code, Code::LawUnverified);
        assert!(error.reason.contains(reason), "{}", error.reason);
    }

    const CROSS_TYPES: &str = "pub struct QueueEntry do
  value :: Int
end
pub type QueueLabel do
  First(Int)
  Second
end
";
    const CROSS_TARGET: &str = "from Shapes import QueueEntry, QueueLabel
pub struct CacheState do
  order :: Queue<QueueEntry>
  z_label :: QueueLabel
end
pub fn keep(cache :: CacheState) -> CacheState = cache
";
    const CROSS_LAW: &str = "context from Shapes import QueueEntry
context from Shapes import QueueLabel
context from CacheTarget import CacheState
from CacheTarget import keep
law keep(cache :: CacheState) -> CacheState do
  cache
end
";

    #[test]
    fn contextual_queue_requires_real_cross_module_owner_layouts() {
        let mut fixture = fixture_with_sources(
            "cache_target.mpl",
            CROSS_TARGET,
            CROSS_LAW,
            &[("shapes.mpl", CROSS_TYPES)],
        );
        assert_refused(&fixture, Code::LawUnsupported, "CacheState.order");
        let target = owner_index(&fixture);
        let shapes = fixture.project.graph.resolve("Shapes").unwrap();
        let owner = fixture
            .project
            .compilation_order
            .iter()
            .position(|id| *id == shapes)
            .unwrap();
        assert_ne!(owner, target);
        let original = fixture.modules[owner].clone();

        // An imported struct need not be re-emitted by the target, but
        // removing its real definition must never permit V0003.
        fixture.modules[owner]
            .structs
            .retain(|def| def.name != "QueueEntry");
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `QueueEntry`",
        );
        fixture.modules[owner] = original.clone();

        fixture.modules[owner]
            .structs
            .iter_mut()
            .find(|def| def.name == "QueueEntry")
            .unwrap()
            .fields[0]
            .1 = MirType::Bool;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `QueueEntry`",
        );
        fixture.modules[owner] = original.clone();

        fixture.modules[owner]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "QueueLabel")
            .unwrap()
            .variants[1]
            .tag = 0;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `QueueLabel`",
        );
        fixture.modules[owner] = original;

        let target_mir = fixture.modules[target].clone();
        let holder = fixture.modules[target]
            .structs
            .iter_mut()
            .find(|def| def.name == "CacheState")
            .unwrap();
        assert_eq!(holder.fields[0].1, MirType::Ptr);
        holder.fields[0].1 = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `CacheState`",
        );
        fixture.modules[target] = target_mir;

        // A retained selection pointing at an importer rather than the
        // declaration must fail before the model-domain limitation.
        let context = fixture.law.context.as_mut().unwrap();
        context.nominal_owners.insert(
            "QueueEntry".into(),
            SelectedNominalOwner {
                id: context.owner,
                module: context.module.clone(),
                dependency: None,
            },
        );
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "no unique checked public declaration",
        );
    }

    #[test]
    fn contextual_queue_requires_exact_expected_layout_and_signature() {
        let fixture = fixture_with_sources(
            "cache_target.mpl",
            CROSS_TARGET,
            CROSS_LAW,
            &[("shapes.mpl", CROSS_TYPES)],
        );
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let (original, entries) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                MirSourceId(fixture.project.module_parses.len()),
            )
            .unwrap();
        let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
        let callees = verify_proof::checked_callees(
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
        );
        let actual = callees[law.symbol.as_str()];
        let session = verify_proof::ModelSession::new(&fixture.modules, &declarations)
            .with_callees(callees)
            .with_project_owners(&fixture.project, &law.entry.target.package);
        let owners =
            contextual_nominal_owners(context, &fixture.project, &fixture.checked).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "keep")
            .unwrap();
        let check = |module: &MirModule| {
            let expected = verify_proof::CheckedCallee {
                function: lowered_function(module, &entry.symbol).unwrap(),
                signature: &entry.signature,
                registry: &law.expected_types.type_registry,
                lowering: Some(entry),
            };
            session
                .check_contextual_result(
                    context.owner,
                    &context.module,
                    &law.entry.target.package,
                    &context.selected,
                    &owners,
                    actual,
                    expected,
                    None,
                    module,
                )
                .map(|_| ())
        };
        check(&original).unwrap();
        let mut wrong = original.clone();
        wrong
            .structs
            .iter_mut()
            .find(|def| def.name == "CacheState")
            .unwrap()
            .fields[0]
            .1 = MirType::Bool;
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree for `CacheState`"));
        let mut wrong = original.clone();
        wrong
            .functions
            .iter_mut()
            .find(|f| f.name == entry.symbol)
            .unwrap()
            .return_type = MirType::Ptr;
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR representation disagree"));
    }

    #[test]
    fn contextual_cross_module_keeps_model_and_checked_premise_boundaries() {
        let source = "from Shapes import QueueEntry
pub fn keep(value :: QueueEntry) -> QueueEntry = value
";
        let law = "context from Shapes import QueueEntry
from CacheTarget import keep
law keep(value :: QueueEntry) -> QueueEntry do
  value
end
";
        let scalar = fixture_with_sources(
            "cache_target.mpl",
            source,
            law,
            &[("shapes.mpl", CROSS_TYPES)],
        );
        assert_refused(
            &scalar,
            Code::LawUnsupported,
            "checked cross-module nominal",
        );

        let source = "from Shapes import QueueEntry
pub fn eligible(ready :: Bool) -> Bool = ready
pub fn keep(ready :: Bool) -> Queue<QueueEntry> do
  Queue.new()
end
";
        let law = "context from Shapes import QueueEntry
premise keep from CacheTarget import eligible
from CacheTarget import keep
law keep(ready :: Bool) -> Queue<QueueEntry> do
  Queue.new()
end
";
        let mut fixture = fixture_with_sources(
            "cache_target.mpl",
            source,
            law,
            &[("shapes.mpl", CROSS_TYPES)],
        );
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `Queue<QueueEntry>`",
        );
        let owner = owner_index(&fixture);
        let predicate = &fixture.law.premise.as_ref().unwrap().symbol;
        fixture.modules[owner]
            .functions
            .iter_mut()
            .find(|f| &f.name == predicate)
            .unwrap()
            .body = mesh_codegen::mir::MirExpr::IntLit(1, MirType::Int);
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
    }

    #[test]
    fn contextual_float_is_checked_as_a_native_primitive_not_a_proof_type() {
        let implementation = "pub type FloatPayload do
  Integral(Int)
  Decimal(Float)
end
pub fn keep(value :: FloatPayload) -> FloatPayload = value
";
        let law = "context from FloatContext import FloatPayload
from FloatContext import keep
law keep(value :: FloatPayload) -> FloatPayload do
  value
end
";
        let mut fixture = fixture("float_context.mpl", implementation, law);
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked field `FloatContext.FloatPayload.Decimal.0` of type `Float`",
        );
        let target = owner_index(&fixture);
        let def = fixture.modules[target]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "FloatPayload")
            .unwrap();
        assert_eq!(def.variants[1].fields[0], MirType::Float);
        def.variants[1].fields[0] = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `FloatPayload`",
        );

        let source = "pub struct Marker do
  value :: Int
end
pub fn float_identity(value :: Float) -> Float = value
";
        let requirement = "context from FloatContext import Marker
from FloatContext import float_identity
law float_identity(value :: Float) -> Float do
  value
end
";
        let mut primitive = self::fixture("float_context.mpl", source, requirement);
        assert_refused(
            &primitive,
            Code::LawUnsupported,
            "checked signature type `Float`",
        );
        let owner = owner_index(&primitive);
        let function = primitive.modules[owner]
            .functions
            .iter_mut()
            .find(|f| f.name == primitive.law.symbol)
            .unwrap();
        assert_eq!(function.params[0].1, MirType::Float);
        function.params[0].1 = MirType::Int;
        assert_refused(
            &primitive,
            Code::LawUnverified,
            "native MIR representation disagree",
        );

        // An independent expected MIR body may not substitute a result
        // layout whose width happens to be the same as the real Float.
        let fixture = self::fixture("float_context.mpl", implementation, law);
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let (mut expected_module, entries) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                MirSourceId(fixture.project.module_parses.len()),
            )
            .unwrap();
        let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
        let callees = verify_proof::checked_callees(
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
        );
        let actual = callees[law.symbol.as_str()];
        let session = verify_proof::ModelSession::new(&fixture.modules, &declarations)
            .with_callees(callees)
            .with_project_owners(&fixture.project, &law.entry.target.package);
        let owners =
            contextual_nominal_owners(context, &fixture.project, &fixture.checked).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "keep")
            .unwrap();
        let check = |module: &MirModule| {
            let expected = verify_proof::CheckedCallee {
                function: lowered_function(module, &entry.symbol).unwrap(),
                signature: &entry.signature,
                registry: &law.expected_types.type_registry,
                lowering: Some(entry),
            };
            session
                .check_contextual_result(
                    context.owner,
                    &context.module,
                    &law.entry.target.package,
                    &context.selected,
                    &owners,
                    actual,
                    expected,
                    None,
                    module,
                )
                .map(|_| ())
        };
        check(&expected_module).unwrap();
        expected_module
            .sum_types
            .iter_mut()
            .find(|def| def.name == "FloatPayload")
            .unwrap()
            .variants[1]
            .fields[0] = MirType::Int;
        assert!(check(&expected_module)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree for `FloatPayload`"));

        let selected = BTreeMap::new();
        assert!(contextual_value_type(&Ty::float(), &selected));
        assert!(!contextual_value_type(
            &Ty::App(Box::new(Ty::float()), vec![Ty::int()]),
            &selected
        ));
    }

    #[test]
    fn contextual_queue_is_not_an_arbitrary_opaque_value_type() {
        use mesh_typeck::ty::TyCon;
        let selected = BTreeMap::new();
        assert!(contextual_value_type(&Ty::queue(Ty::int()), &selected));
        assert!(contextual_value_type(
            &Ty::queue(Ty::queue(Ty::bool())),
            &selected
        ));
        let queue = Ty::Con(TyCon::new("Queue"));
        assert!(!contextual_value_type(&queue, &selected));
        assert!(!contextual_value_type(
            &Ty::App(Box::new(queue), vec![Ty::int(), Ty::bool()]),
            &selected
        ));
        for name in ["Unselected", "Ptr", "Regex", "Range"] {
            let element = Ty::Con(TyCon::new(name));
            assert!(
                !contextual_value_type(&Ty::queue(element), &selected),
                "{name}"
            );
        }
    }

    const JSON_DEPENDENCY: &str =
        include_str!("../tests/fixtures/context/actual_parser/record/record_json.mpl");
    const JSON_TARGET: &str = "from RecordJson import JsonValue
pub fn keep(note :: String, value :: JsonValue) -> JsonValue = value
";
    const JSON_REQUIREMENT: &str = "context from RecordJson import JsonValue
from ContextJson import keep
law keep(note :: String, value :: JsonValue) -> JsonValue do value end
";

    fn json_dependency_fixture() -> Fixture {
        fixture_with_dependency(
            "context_json.mpl",
            JSON_TARGET,
            JSON_REQUIREMENT,
            &[],
            Some(JSON_DEPENDENCY),
        )
    }

    #[test]
    fn contextual_dependency_owner_and_recursive_layout_are_checked_before_unsupported() {
        let mut fixture = json_dependency_fixture();
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `String`",
        );
        let owner_id = fixture.project.graph.resolve("RecordJson").unwrap();
        let index = fixture
            .project
            .compilation_order
            .iter()
            .position(|id| *id == owner_id)
            .unwrap();
        let original = fixture.modules[index].clone();
        let layout = fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "JsonValue")
            .unwrap();
        assert_eq!(layout.variants[4].fields, vec![MirType::Ptr]);
        assert_eq!(layout.variants[5].fields, vec![MirType::Ptr]);
        layout.variants[5].tag = 4;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `JsonValue`",
        );
        fixture.modules[index] = original.clone();

        fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "JsonValue")
            .unwrap()
            .variants[5]
            .fields[0] = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `JsonValue`",
        );
        fixture.modules[index] = original.clone();

        assert!(fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "JsonValue")
            .unwrap()
            .variants
            .pop()
            .is_some());
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `JsonValue`",
        );
        fixture.modules[index] = original.clone();
        fixture.modules[index]
            .structs
            .push(mesh_codegen::mir::MirStructDef {
                name: "JsonValue".into(),
                fields: Vec::new(),
            });
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `JsonValue`",
        );
        fixture.modules[index] = original.clone();

        fixture.modules[index]
            .sum_types
            .retain(|def| def.name != "JsonValue");
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `JsonValue`",
        );
        fixture.modules[index] = original;

        // Corrupt a pointee type while leaving every pointer-sized MIR field
        // unchanged. A different checked layout is still a refusal.
        let registry = &mut fixture.checked.typeck[owner_id.0 as usize].type_registry;
        let def = registry.sum_type_defs.get_mut("JsonValue").unwrap();
        let original = def.variants[5].fields[0].clone();
        def.variants[5].fields[0] =
            mesh_typeck::VariantFieldInfo::Positional(Ty::list(Ty::Tuple(vec![
                Ty::bool(),
                Ty::Con(mesh_typeck::ty::TyCon::new("JsonValue")),
            ])));
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "checked contextual nominal layout disagrees",
        );
        fixture.checked.typeck[owner_id.0 as usize]
            .type_registry
            .sum_type_defs
            .get_mut("JsonValue")
            .unwrap()
            .variants[5]
            .fields[0] = original;

        let expected = &mut fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .get_mut("JsonValue")
            .unwrap()
            .variants[5]
            .fields[0];
        let original = expected.clone();
        *expected = mesh_typeck::VariantFieldInfo::Positional(Ty::list(Ty::int()));
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "checked contextual nominal layout disagrees",
        );
        fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .get_mut("JsonValue")
            .unwrap()
            .variants[5]
            .fields[0] = original;

        let target = owner_index(&fixture);
        let original = fixture.modules[target].clone();
        fixture.modules[target]
            .functions
            .iter_mut()
            .find(|f| f.name == fixture.law.symbol)
            .unwrap()
            .params[1]
            .1 = MirType::Ptr;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
        fixture.modules[target] = original;

        // The retained checked owner is not just a package/module spelling.
        let binding = fixture
            .law
            .context
            .as_mut()
            .unwrap()
            .nominal_owners
            .get_mut("JsonValue")
            .unwrap();
        binding.dependency.as_mut().unwrap().root = PathBuf::from("/wrong/record");
        assert_refused(&fixture, Code::LawUnverified, "source owner disagrees");
    }

    #[test]
    fn contextual_dependency_requires_independent_expected_lowering() {
        let fixture = json_dependency_fixture();
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let (mut expected_module, entries) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                MirSourceId(fixture.project.module_parses.len()),
            )
            .unwrap();
        let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
        let callees = verify_proof::checked_callees(
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
        );
        let actual = callees[law.symbol.as_str()];
        let session = verify_proof::ModelSession::new(&fixture.modules, &declarations)
            .with_callees(callees)
            .with_project_owners(&fixture.project, &law.entry.target.package);
        let mut owners =
            contextual_nominal_owners(context, &fixture.project, &fixture.checked).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "keep")
            .unwrap();
        let check = |module: &MirModule, owners: &BTreeMap<String, verify_proof::model::ContextualNominalOwner<'_>>| {
            let expected = verify_proof::CheckedCallee {
                function: lowered_function(module, &entry.symbol).unwrap(),
                signature: &entry.signature,
                registry: &law.expected_types.type_registry,
                lowering: Some(entry),
            };
            session.check_contextual_result(
                context.owner, &context.module, &law.entry.target.package,
                &context.selected, owners, actual, expected, None, module,
            ).map(|_| ())
        };
        check(&expected_module, &owners).unwrap();
        // A correct checked source owner does not license a wrong isolated
        // native sum layout or a wrong function ABI.
        let mut wrong = expected_module.clone();
        wrong
            .sum_types
            .iter_mut()
            .find(|def| def.name == "JsonValue")
            .unwrap()
            .variants[4]
            .fields[0] = MirType::Int;
        assert!(check(&wrong, &owners)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree"));
        wrong = expected_module.clone();
        wrong
            .functions
            .iter_mut()
            .find(|f| f.name == entry.symbol)
            .unwrap()
            .params[1]
            .1 = MirType::Ptr;
        assert!(check(&wrong, &owners)
            .unwrap_err()
            .reason
            .contains("native MIR representation disagree"));
        expected_module
            .sum_types
            .retain(|def| def.name != "JsonValue");
        assert!(check(&expected_module, &owners)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree"));
        owners.get_mut("JsonValue").unwrap().dependency = None;
        assert!(check(&wrong, &owners)
            .unwrap_err()
            .reason
            .contains("different checked owner"));
    }

    #[test]
    fn contextual_dependency_checks_actual_premise_before_refusing_model() {
        let source = "from RecordJson import JsonValue
pub fn eligible(ready :: Bool) -> Bool = ready
pub fn keep(ready :: Bool) -> JsonValue = JsonNull
";
        let requirement = "context from RecordJson import JsonValue
premise keep from ContextJson import eligible
from ContextJson import keep
law keep(ready :: Bool) -> JsonValue do JsonNull end
";
        let mut fixture = fixture_with_dependency(
            "context_json.mpl",
            source,
            requirement,
            &[],
            Some(JSON_DEPENDENCY),
        );
        assert_refused(&fixture, Code::LawUnsupported, "checked field");
        let target = owner_index(&fixture);
        let premise = &fixture.law.premise.as_ref().unwrap().symbol;
        fixture.modules[target]
            .functions
            .iter_mut()
            .find(|f| &f.name == premise)
            .unwrap()
            .body = mesh_codegen::mir::MirExpr::IntLit(1, MirType::Int);
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
    }

    #[test]
    fn contextual_dependency_rejects_unsized_mixed_aggregate_cycle_before_model_limitation() {
        let dependency = "pub struct CycleRecord do
  note :: String
  payload :: CycleSum
end
pub type CycleSum do
  Again(CycleRecord)
  Done
end
";
        let source = "from RecordJson import CycleRecord, CycleSum
pub fn keep(note :: String, value :: CycleRecord) -> CycleRecord = value
";
        let requirement = "context from RecordJson import CycleRecord
context from RecordJson import CycleSum
from ContextJson import keep
law keep(note :: String, value :: CycleRecord) -> CycleRecord do value end
";
        let fixture = fixture_with_dependency(
            "context_json.mpl",
            source,
            requirement,
            &[],
            Some(dependency),
        );
        assert_refused(&fixture, Code::LawUnverified, "holds itself by value");
    }

    // Exercise the actual checked type entries at the failed call sites,
    // not reconstructed or ABI-derived type strings.
    fn assert_selected_struct_literal_argument(law: &BoundLaw, symbol: &str, nominal: &str) {
        use mesh_parser::ast::expr::CallExpr;
        let types = &law.expected_types;
        let (range, _) = types
            .function_references
            .iter()
            .find(|(_, reference)| {
                matches!(reference,
                mesh_typeck::FunctionReference::LawHelper(name) if name == symbol)
            })
            .unwrap();
        let call = law
            .expected
            .syntax()
            .descendants()
            .filter_map(CallExpr::cast)
            .find(|call| {
                call.callee()
                    .is_some_and(|callee| callee.syntax().text_range() == *range)
            })
            .unwrap();
        let Ty::Fun(params, _) = types.types.get(range).unwrap() else {
            panic!("missing checked helper callable signature");
        };
        let arg = call.args().into_iter().next().unwrap();
        let actual = types.types.get(&arg.syntax().text_range()).unwrap();

        assert!(matches!(&params[0], Ty::Con(con) if con.name == nominal));
        assert!(matches!(actual, Ty::App(head, args)
            if args.is_empty() && matches!(head.as_ref(), Ty::Con(con) if con.name == nominal)));
        assert_ne!(
            actual, &params[0],
            "the checked expression retains the zero-argument App representation"
        );

        let selected = &law.context.as_ref().unwrap().selected;
        assert!(private_helpers::check_references(
            &law.expected,
            types,
            &law.helpers,
            Some(selected)
        )
        .is_ok());
        let refused = private_helpers::check_references(&law.expected, types, &law.helpers, None)
            .unwrap_err();
        assert!(
            refused.contains("private helper call does not match its checked signature"),
            "{refused}"
        );
        assert!(refused.contains("argument 1 type"), "{refused}");
    }

    #[test]
    fn mixed_cross_module_nominal_helper_requires_the_declaring_layout_and_helper_abi() {
        let mut fixture = fixture_with_sources(
            "mixed_rule.mpl",
            include_str!("../tests/fixtures/context/mixed_cross_module_helper.mpl"),
            include_str!("../tests/fixtures/context/mixed_cross_module_helper.law"),
            &[(
                "shapes.mpl",
                include_str!("../tests/fixtures/context/mixed_helper_shapes.mpl"),
            )],
        );
        assert_selected_struct_literal_argument(&fixture.law, "MixedRule__local", "Reading");
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked cross-module nominal `Shapes.Reading`",
        );
        let shapes = fixture.project.graph.resolve("Shapes").unwrap();
        let index = fixture
            .project
            .compilation_order
            .iter()
            .position(|id| *id == shapes)
            .unwrap();
        let original = fixture.modules[index].clone();
        fixture.modules[index]
            .structs
            .iter_mut()
            .find(|def| def.name == "Reading")
            .unwrap()
            .fields[0]
            .1 = MirType::Bool;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `Reading`",
        );
        fixture.modules[index] = original;

        let owner = owner_index(&fixture);
        fixture.modules[owner]
            .functions
            .iter_mut()
            .find(|f| f.name == "MixedRule__local")
            .unwrap()
            .params[0]
            .1 = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
    }

    #[test]
    fn mixed_queue_helper_signature_alone_requires_model_refusal_after_representation() {
        let mut fixture = fixture(
            "mixed_rule.mpl",
            include_str!("../tests/fixtures/context/mixed_queue_helper.mpl"),
            include_str!("../tests/fixtures/context/mixed_queue_helper.law"),
        );
        assert_selected_struct_literal_argument(&fixture.law, "MixedRule__make_queue", "Marker");
        let context = fixture.law.context.as_ref().unwrap();
        // Neither the target's Int -> Int signature nor the same-module
        // Marker(Int) context is unsupported. Only the checked helpers'
        // concrete Queue parameter/result signatures cross that boundary.
        assert!(contextual_model_limitation(&fixture.law, context).is_none());
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "Private helper law proof model does not support checked signature type `Queue<Int>`",
        );
        let owner = owner_index(&fixture);
        let original = fixture.modules[owner].clone();
        fixture.modules[owner]
            .functions
            .iter_mut()
            .find(|f| f.name == "MixedRule__make_queue")
            .unwrap()
            .return_type = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
        fixture.modules[owner] = original;
        fixture.modules[owner]
            .functions
            .iter_mut()
            .find(|f| f.name == "MixedRule__count_queue")
            .unwrap()
            .params[0]
            .1 = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
    }

    #[test]
    fn mixed_helper_context_checks_both_nominal_and_each_helper_representation() {
        const SOURCE: &str = r#"
pub type FieldValue do
  IntValue(Int)
  FloatValue(Float)
end
fn local(value :: FieldValue) -> Int!String do
  case value do
    IntValue(n) -> Ok(n)
    _ -> Err("bad")
  end
end
fn fallback(value :: FieldValue) -> Int!String = Err("bad")
fn target(value :: FieldValue) -> Int!String do
  case local(value) do
    Ok(n) -> Ok(n)
    Err(_) -> fallback(value)
  end
end
"#;
        const LAW: &str = r#"context from MixedRule import FieldValue
from MixedRule import private local
from MixedRule import private fallback
from MixedRule import private target
law target(value :: FieldValue) -> Int!String do
  case local(value) do
    Ok(n) -> Ok(n)
    Err(_) -> fallback(value)
  end
end
"#;
        let mut fixture = fixture("mixed_rule.mpl", SOURCE, LAW);
        assert_refused(&fixture, Code::LawUnsupported, "checked signature type");
        let selections = std::mem::take(&mut fixture.law.helpers);
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "references without bound selections",
        );
        fixture.law.helpers = selections;
        let index = owner_index(&fixture);
        let original = fixture.modules[index].clone();

        // A genuine String/Result limitation cannot hide a malformed second
        // helper's ABI or a corrupt selected nominal representation.
        let helper = fixture.modules[index]
            .functions
            .iter_mut()
            .find(|f| f.name == "MixedRule__fallback")
            .unwrap();
        helper.params[0].1 = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
        fixture.modules[index] = original.clone();

        let layout = fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "FieldValue")
            .unwrap();
        layout.variants[1].fields[0] = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `FieldValue`",
        );
        fixture.modules[index] = original;

        // The expected registry must also retain the exact selected layout.
        let selected = fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .get_mut("FieldValue")
            .unwrap();
        let original_field = selected.variants[1].fields[0].clone();
        selected.variants[1].fields[0] = mesh_typeck::VariantFieldInfo::Positional(Ty::int());
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "checked contextual nominal layout disagree",
        );
        fixture
            .law
            .expected_types
            .type_registry
            .sum_type_defs
            .get_mut("FieldValue")
            .unwrap()
            .variants[1]
            .fields[0] = original_field;

        let reference = fixture.law.expected_types.function_references.values_mut()
            .find(|reference| matches!(reference, mesh_typeck::FunctionReference::LawHelper(symbol) if symbol == "MixedRule__local")).unwrap();
        *reference = mesh_typeck::FunctionReference::LawHelper("MixedRule__fallback".into());
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "private helper must be used as a direct call",
        );

        let current = self::fixture("mixed_rule.mpl", SOURCE, LAW);
        let mut changed = self::fixture(
            "mixed_rule.mpl",
            &SOURCE.replace("Err(\"bad\")", "Err(\"new\")"),
            LAW,
        );
        changed.law = current.law;
        assert_refused(
            &changed,
            Code::LawUnverified,
            "source disagrees with its binding",
        );
    }

    #[test]
    fn private_helper_unsupported_requires_exact_checked_helper_lowering() {
        const SOURCE: &str = "fn local(x :: String) -> String = x <> \"a\"\npub fn target(x :: String) -> String = local(x)\n";
        const LAW: &str = "from Rule import private local\nfrom Rule import target\nlaw target(x :: String) -> String do local(x) end\n";
        let mut fixture = fixture("rule.mpl", SOURCE, LAW);
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `String`",
        );
        let index = owner_index(&fixture);
        let helper = fixture.modules[index]
            .functions
            .iter()
            .position(|f| f.name == "Rule__local")
            .unwrap();
        let original = fixture.modules[index].clone();
        fixture.modules[index].functions[helper].params[0].1 = MirType::Int;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );
        fixture.modules[index] = original;
        let entry = fixture.signatures[index]
            .iter()
            .position(|entry| entry.symbol == "Rule__local")
            .unwrap();
        let original = fixture.signatures[index][entry].clone();
        fixture.signatures[index][entry].source_file = Some(MirSourceId(usize::MAX));
        assert_refused(&fixture, Code::LawUnverified, "checked source declaration");
        fixture.signatures[index][entry] = original.clone();
        fixture.signatures[index][entry].signature =
            Ty::Fun(vec![Ty::int()], Box::new(Ty::string()));
        assert_refused(&fixture, Code::LawUnverified, "checked source declaration");
        fixture.signatures[index][entry] = original;
        let reference = fixture
            .law
            .expected_types
            .function_references
            .values_mut()
            .find(|reference| matches!(reference, mesh_typeck::FunctionReference::LawHelper(_)))
            .unwrap();
        *reference = mesh_typeck::FunctionReference::LawHelper("Zzz__dependency_value".into());
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "unselected checked helper reference",
        );
        let reference = fixture
            .law
            .expected_types
            .function_references
            .values_mut()
            .find(|reference| matches!(reference, mesh_typeck::FunctionReference::LawHelper(_)))
            .unwrap();
        *reference = mesh_typeck::FunctionReference::LawHelper("Rule__local".into());
        let mut stale = self::fixture("rule.mpl", &SOURCE.replace("\"a\"", "\"b\""), LAW);
        stale.law = fixture.law;
        assert_refused(
            &stale,
            Code::LawUnverified,
            "source disagrees with its binding",
        );
    }

    #[test]
    fn contextual_unsupported_requires_concrete_actual_representations() {
        let mut fixture = fixture("context_text.mpl", TEXT, TEXT_LAW);
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `String`",
        );
        let index = owner_index(&fixture);
        let original = fixture.modules[index].clone();
        let law_symbol = fixture.law.symbol.clone();
        let actual_index = original
            .functions
            .iter()
            .position(|f| f.name == law_symbol)
            .unwrap();

        let mut wrong = original.clone();
        wrong.functions[actual_index].params[0].1 = MirType::Int;
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );

        let mut wrong = original.clone();
        wrong.functions[actual_index].body =
            mesh_codegen::mir::MirExpr::BoolLit(true, MirType::Bool);
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );

        let mut wrong = original.clone();
        wrong.functions[actual_index].return_type = MirType::Bool;
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR representation disagree",
        );

        let mut wrong = original.clone();
        wrong
            .structs
            .iter_mut()
            .find(|def| def.name == "EmailContent")
            .unwrap()
            .fields[0]
            .1 = MirType::Int;
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `EmailContent`",
        );

        let mut wrong = original.clone();
        wrong
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Result")
            .unwrap()
            .variants[1]
            .tag = 0;
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `Result`",
        );

        let mut wrong = original.clone();
        wrong.structs.retain(|def| def.name != "EmailContent");
        fixture.modules[index] = wrong;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `EmailContent`",
        );

        let mut wrong = original.clone();
        let mut override_layout = wrong
            .sum_types
            .iter()
            .find(|def| def.name == "Result")
            .unwrap()
            .clone();
        let MirType::SumType(name) = &wrong.functions[actual_index].return_type else {
            panic!("expected concrete Result slot")
        };
        override_layout.name = name.clone();
        wrong.sum_types.push(override_layout);
        fixture.modules[index] = wrong;
        assert_refused(&fixture, Code::LawUnverified, "does not uniquely fall back");

        fixture.modules[index] = original;
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `String`",
        );
    }

    #[test]
    fn contextual_unsupported_requires_concrete_expected_representations() {
        let fixture = fixture("context_text.mpl", TEXT, TEXT_LAW);
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let source = MirSourceId(fixture.project.module_parses.len());
        let (original, entries) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                source,
            )
            .unwrap();
        let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
        let callees = verify_proof::checked_callees(
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
        );
        let actual = callees[law.symbol.as_str()];
        let session = verify_proof::ModelSession::new(&fixture.modules, &declarations)
            .with_callees(callees)
            .with_project_owners(&fixture.project, &law.entry.target.package);
        let entry = &entries[0];
        let check = |module: &MirModule| {
            let expected = verify_proof::CheckedCallee {
                function: lowered_function(module, &entry.symbol).unwrap(),
                signature: &entry.signature,
                registry: &law.expected_types.type_registry,
                lowering: Some(entry),
            };
            session
                .check_contextual_result(
                    context.owner,
                    &context.module,
                    &law.entry.target.package,
                    &context.selected,
                    &contextual_nominal_owners(context, &fixture.project, &fixture.checked)
                        .unwrap(),
                    actual,
                    expected,
                    None,
                    module,
                )
                .map(|_| ())
        };
        check(&original).unwrap();
        let expected_index = original
            .functions
            .iter()
            .position(|f| f.name == entry.symbol)
            .unwrap();
        let mut wrong = original.clone();
        wrong.functions[expected_index].params[0].1 = MirType::Bool;
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR representation disagree"));
        let mut wrong = original.clone();
        wrong.functions[expected_index].return_type = MirType::Int;
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR representation disagree"));
        let mut wrong = original.clone();
        wrong
            .structs
            .iter_mut()
            .find(|def| def.name == "EmailContent")
            .unwrap()
            .fields
            .swap(0, 1);
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree"));
        let mut wrong = original.clone();
        wrong
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Result")
            .unwrap()
            .variants[0]
            .fields[0] = MirType::String;
        assert!(check(&wrong)
            .unwrap_err()
            .reason
            .contains("native MIR layout disagree"));
    }

    #[test]
    fn contextual_unsupported_checks_the_actual_predicate_first() {
        let source = format!("{TEXT}\npub fn eligible(ready :: Bool) -> Bool = ready\n");
        let law = format!("premise status from ContextText import eligible\n{STATUS_LAW}");
        let mut fixture = fixture("context_text.mpl", &source, &law);
        assert_refused(
            &fixture,
            Code::LawUnsupported,
            "checked signature type `Result<Marker, Bool>`",
        );
        let index = owner_index(&fixture);
        let predicate = fixture.law.premise.as_ref().unwrap();
        // The preserved checked declaration is still total and call-free;
        // only the actual lowered predicate's body representation disagrees.
        let body = fixture.modules[index]
            .functions
            .iter_mut()
            .find(|f| f.name == predicate.symbol)
            .unwrap();
        body.body = mesh_codegen::mir::MirExpr::IntLit(1, MirType::Int);
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "contextual nominal proof-model admission refused",
        );
        use mesh_codegen::mir::{BinOp, MirExpr};
        let body = fixture.modules[index]
            .functions
            .iter_mut()
            .find(|f| f.name == predicate.symbol)
            .unwrap();
        // A Bool at the root is not enough: the actual MIR's predicate
        // operation must also be admitted by the existing total subset.
        body.body = MirExpr::BinOp {
            source_span: None,
            op: BinOp::Eq,
            lhs: Box::new(MirExpr::BinOp {
                source_span: None,
                op: BinOp::Div,
                lhs: Box::new(MirExpr::IntLit(1, MirType::Int)),
                rhs: Box::new(MirExpr::IntLit(1, MirType::Int)),
                ty: MirType::Int,
            }),
            rhs: Box::new(MirExpr::IntLit(1, MirType::Int)),
            ty: MirType::Bool,
        };
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "unsupported kernel model binary operator Div",
        );
    }

    #[test]
    fn contextual_unsupported_does_not_admit_an_unmodeled_predicate_parameter() {
        let source = "pub fn eligible(values :: List<Int>) -> Bool = true\npub fn keep(values :: List<Int>) -> Bool = true\n";
        let law = "premise keep from ContextList import eligible\nfrom ContextList import keep\nlaw keep(values :: List<Int>) -> Bool do\n  true\nend\n";
        let fixture = fixture("context_list.mpl", source, law);
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "predicate parameter outside the concrete model subset",
        );
    }

    #[test]
    fn contextual_unsupported_rejects_unsized_selected_record() {
        let source = "pub struct Record do\n  text :: String\n  next :: Record\nend\npub fn keep(value :: Record) -> Record = value\n";
        let law = "context from ContextRecord import Record\nfrom ContextRecord import keep\nlaw keep(value :: Record) -> Record do\n  value\nend\n";
        let fixture = fixture("context_record.mpl", source, law);
        assert_refused(&fixture, Code::LawUnverified, "holds itself by value");
    }

    #[test]
    fn contextual_unsupported_rejects_invalid_native_constructor_count_and_tags() {
        let variants = (0..257)
            .map(|index| format!("  Tag{index}(String)\n"))
            .collect::<String>();
        let source = format!(
            "pub type Label do\n{variants}end\npub fn keep(value :: Label) -> Label = value\n"
        );
        let law = "context from ContextTags import Label\nfrom ContextTags import keep\nlaw keep(value :: Label) -> Label do\n  value\nend\n";
        let max_source = source.replace("  Tag256(String)\n", "");
        let max = fixture("context_tags.mpl", &max_source, law);
        assert_refused(&max, Code::LawUnsupported, "checked field");
        let oversized = fixture("context_tags.mpl", &source, law);
        assert_refused(
            &oversized,
            Code::LawUnverified,
            "invalid number of native constructors",
        );

        let source = "pub type Label do\n  First(String)\n  Second\nend\npub fn keep(value :: Label) -> Label = value\n";
        let mut fixture = fixture("context_tags.mpl", source, law);
        assert_refused(&fixture, Code::LawUnsupported, "checked field");
        let index = owner_index(&fixture);
        let layout = fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Label")
            .unwrap();
        layout.variants[1].tag = 0;
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "native MIR layout disagree for `Label`",
        );
    }

    #[test]
    fn checked_premise_admission_binds_current_owner_source_and_three_root_digest() {
        const IMPL: &str = include_str!("../tests/fixtures/context/context_premise.mpl");
        const LAW: &str = include_str!("../tests/fixtures/context/context_premise_select.law");
        const SCALAR: &str = include_str!("../tests/fixtures/context/context_premise_scalar.law");
        let initial = fixture("context_premise.mpl", IMPL, LAW);
        let original = admit(&initial.law, &initial).unwrap();
        assert_eq!(original, admit(&initial.law, &initial).unwrap());
        let predicate = initial.law.premise.as_ref().unwrap();
        assert_eq!(predicate.owner, initial.law.module_id);
        assert_eq!(predicate.source_symbol, "eligible");
        assert_ne!(predicate.symbol, initial.law.symbol);
        let index = initial
            .project
            .compilation_order
            .iter()
            .position(|id| *id == predicate.owner)
            .unwrap();
        let entry = initial.signatures[index]
            .iter()
            .find(|entry| entry.symbol == predicate.symbol)
            .unwrap();
        assert_eq!(
            entry.source_file,
            Some(MirSourceId(predicate.owner.0 as usize))
        );
        assert_eq!(entry.signature, predicate.signature);
        assert_eq!(
            u32::from(entry.declaration.start()),
            predicate.declaration.start
        );
        assert_eq!(
            u32::from(entry.declaration.end()),
            predicate.declaration.end
        );

        let changed = IMPL.replace("amount >= 0", "amount >= 1");
        let changed = fixture("context_premise.mpl", &changed, LAW);
        // Same source ranges and ABI, but a different predicate declaration.
        assert!(admit(&initial.law, &changed)
            .unwrap_err()
            .reason
            .contains("bound requirement"));
        assert_ne!(admit(&changed.law, &changed).unwrap(), original);
        assert_ne!(
            initial.law.entry.requirement_digest,
            changed.law.entry.requirement_digest
        );

        let plain = LAW.replace("premise select from ContextPremise import eligible\n", "");
        let plain = fixture("context_premise.mpl", IMPL, &plain);
        assert_ne!(admit(&plain.law, &plain).unwrap(), original);
        let scalar = fixture("context_premise.mpl", IMPL, SCALAR);
        assert!(scalar
            .law
            .context
            .as_ref()
            .unwrap()
            .digest_bindings
            .is_empty());
        assert!(admit(&scalar.law, &scalar).is_ok());
    }

    #[test]
    fn contextual_expected_mir_keeps_selected_checked_shapes_and_signatures() {
        let fixture = fixture("context_admission.mpl", IMPLEMENTATION, REQUIREMENT);
        let law = &fixture.law;
        let context = law.context.as_ref().unwrap();
        let source = MirSourceId(fixture.project.module_parses.len());
        let (expected, signatures) =
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                source,
            )
            .unwrap();
        let index = fixture
            .project
            .compilation_order
            .iter()
            .position(|id| *id == context.owner)
            .unwrap();
        for module in [&fixture.modules[index], &expected] {
            let record = module
                .structs
                .iter()
                .find(|def| def.name == "Reading")
                .unwrap();
            assert_eq!(
                record.fields,
                [
                    ("amount".to_owned(), MirType::Int),
                    ("ready".to_owned(), MirType::Bool),
                    ("sample".to_owned(), MirType::Ptr),
                ]
            );
            let sum = module
                .sum_types
                .iter()
                .find(|def| def.name == "Choice")
                .unwrap();
            assert_eq!(
                sum.variants
                    .iter()
                    .map(|variant| (variant.name.as_str(), variant.tag, variant.fields.clone()))
                    .collect::<Vec<_>>(),
                [
                    ("Waiting", 0, vec![]),
                    ("Count", 1, vec![MirType::Int]),
                    ("Flag", 2, vec![MirType::Bool]),
                ]
            );
        }
        assert!(!expected
            .structs
            .iter()
            .any(|def| def.name == "HiddenRecord"));
        assert!(!expected
            .sum_types
            .iter()
            .any(|def| def.name == "UnselectedChoice"));
        assert!(!expected
            .functions
            .iter()
            .any(|function| function.name == "helper"));
        assert_eq!(signatures.len(), 1);
        let signature = &signatures[0];
        assert_eq!(signature.source_name, "adjust");
        assert_eq!(signature.source_file, Some(source));
        assert_eq!(signature.signature, law.signature);
        assert_eq!(
            signature.declaration,
            law.expected
                .tree()
                .fn_defs()
                .next()
                .unwrap()
                .syntax()
                .text_range()
        );
        // Admission runs the existing typed translator over every arm of
        // both programs and computes the project-bound structural digest.
        let digest = admit(law, &fixture).unwrap();
        assert_eq!(digest, admit(law, &fixture).unwrap());
    }

    #[test]
    fn contextual_admission_rejects_binding_from_different_checked_source() {
        let initial = fixture("context_admission.mpl", IMPLEMENTATION, REQUIREMENT);
        let original = admit(&initial.law, &initial).unwrap();

        // These are independently checked ordinary programs with unchanged
        // function source ranges. The tuple field edit retains the same Ptr
        // ABI; only its checked element types change.
        let changed = IMPLEMENTATION.replace("sample :: (Int, Bool)", "sample :: (Bool, Int)");
        let layout = fixture("context_admission.mpl", &changed, REQUIREMENT);
        assert!(admit(&initial.law, &layout)
            .unwrap_err()
            .reason
            .contains("checked contextual nominal layout disagrees"));
        assert_ne!(admit(&layout.law, &layout).unwrap(), original);

        // Reordering a sum's variants preserves each payload type but
        // changes the declared tags. A retained selection cannot be reused.
        let changed = IMPLEMENTATION.replace(
            "  Waiting\n  Count(value :: Int)\n",
            "  Count(value :: Int)\n  Waiting\n",
        );
        let reordered = fixture("context_admission.mpl", &changed, REQUIREMENT);
        assert!(admit(&initial.law, &reordered)
            .unwrap_err()
            .reason
            .contains("checked contextual nominal layout disagrees"));
        assert_ne!(admit(&reordered.law, &reordered).unwrap(), original);

        // The same declarations and body in a different owning module must
        // have a different project identity, not resolve by their short names.
        let moved_requirement = REQUIREMENT.replace("ContextAdmission", "ContextRelocated");
        let moved = fixture("context_relocated.mpl", IMPLEMENTATION, &moved_requirement);
        assert!(admit(&initial.law, &moved)
            .unwrap_err()
            .reason
            .contains("owner"));
        assert_ne!(admit(&moved.law, &moved).unwrap(), original);

        // A different boxed tuple signature uses the same MIR ABI. It is
        // not the checked function bound by the original law.
        let change_signature = |source: &str| {
            source
                .replace("pair :: (Int, Bool)", "pair :: (Bool, Int)")
                .replace(
                    "(Reading, Choice, (Int, Bool))",
                    "(Reading, Choice, (Bool, Int))",
                )
                .replace(
                    "(reading.amount, reading.ready)",
                    "(reading.ready, reading.amount)",
                )
        };
        let signature = fixture(
            "context_admission.mpl",
            &change_signature(IMPLEMENTATION),
            &change_signature(REQUIREMENT),
        );
        assert!(admit(&initial.law, &signature)
            .unwrap_err()
            .reason
            .contains("checked declaration"));
        assert_ne!(admit(&signature.law, &signature).unwrap(), original);
    }

    fn guarded_flow_model(
        law: &BoundLaw,
        fixture: &Fixture,
    ) -> Result<probe::Model, verify_solver::EncodingError> {
        let context = law.context.as_ref().unwrap();
        with_checked_contextual_law(
            law,
            context,
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
            |session, binding, _| {
                assert!(contextual_model_limitation(law, context).is_none());
                assert!(law
                    .expected_types
                    .layout_only_nominal_constructors()
                    .is_empty());
                let model = verify_proof::model::guarded_probe::extract_flow(
                    session,
                    binding,
                    &law.entry.requirement_digest,
                )?;
                assert!(session.canonical_digest(&[]).is_err());
                assert!(session.project_model_digest(&[]).is_err());
                assert!(session.admit_contextual_result(binding).is_err());
                if session.definitions().iter().any(|definition| {
                    matches!(
                        &definition.body.kind,
                        verify_proof::model::TermKind::ProbeFunctionFlow(_)
                    )
                }) {
                    assert!(verify_proof::model::canonical_model_bytes(
                        session.family_definitions(),
                        session.definitions(),
                        &[]
                    )
                    .is_err());
                }
                Ok(model)
            },
        )
    }

    #[test]
    fn guarded_flow_checked_selected_exit_and_fallthrough() {
        let fixture = guarded_fixture(
            "if input.numerator > 0 do\n  return 17\nend\n58 / input.denominator",
            "if input.numerator > 0 do\n  17\nelse\n  58 / input.denominator\nend",
            None,
        );
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        for (n, d, value) in [(1, 0, 17), (-1, 2, 29), (1, 2, 17)] {
            assert_eq!(
                model.observe(model.identity(), &guarded_args(n, d)),
                Ok(guarded_same(value))
            );
        }
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "Checked contextual nominal proof-model admission refused",
        );
        let fixture = guarded_fixture(
            "if input.numerator > 0 do\n  return -7 / input.denominator\nelse\n  29\nend",
            "if input.numerator > 0 do\n  -7 / input.denominator\nelse\n  29\nend",
            None,
        );
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Ok(guarded_same(29))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 3)),
            Ok(guarded_same(-2))
        );
        let condition = guarded_fixture(
            "if 1 / input.denominator > 0 do\n  return 17\nend\n29",
            "29",
            None,
        );
        let model = guarded_flow_model(&condition.law, &condition).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 2)),
            Ok(guarded_same(29))
        );
        // The independently checked law can have its own early exit too;
        // undefinedness must identify the expected root, not the actual one.
        let fixture = guarded_fixture(
            "29",
            "if input.numerator > 0 do\n  return -7 / input.denominator\nend\n29",
            None,
        );
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Ok(guarded_same(29))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Expected))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 3)),
            Ok(probe::Observation::Compared {
                actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(29)),
                expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(-2))
            })
        );
    }

    #[test]
    fn guarded_flow_checked_eager_before_and_skipped_after_exit() {
        for body in [
            "let unused = 1 / input.denominator\nreturn 17",
            "ignored(1 / input.denominator)\nreturn 17",
            "1 / input.denominator\nreturn 17",
        ] {
            let fixture = guarded_fixture(body, "17", None);
            let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 0)),
                Err(probe::Error::Undefined(probe::Root::Actual))
            );
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 1)),
                Ok(guarded_same(17))
            );
        }
        let fixture = guarded_fixture("return 17\n1 / input.denominator", "17", None);
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        // The Return-bearing match is not the supported structured branch
        // slice. Refuse it even when an earlier Return would skip it.
        let fixture = guarded_fixture(
            "return 17\ncase input.numerator do\n  0 -> return 29\n  _ -> 29\nend",
            "17",
            None,
        );
        let error = guarded_flow_model(&fixture.law, &fixture)
            .err()
            .expect("unreachable unsupported checked flow must refuse");
        assert!(
            error.reason.contains("Return-bearing match"),
            "{}",
            error.reason
        );
    }

    #[test]
    fn guarded_flow_checked_helper_exit_is_function_local() {
        const SOURCE: &str = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\nfn local_helper(input :: Reading) -> Int do\n  if input.numerator > 0 do\n    return 7\n  end\n  20 / input.denominator\nend\npub fn calc(input :: Reading) -> Int do\n  local_helper(input) + 10\nend\n";
        const LAW: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do\n  if input.numerator > 0 do\n    17\n  else\n    20 / input.denominator + 10\n  end\nend\n";
        let fixture = fixture("guarded_probe.mpl", SOURCE, LAW);
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 2)),
            Ok(guarded_same(20))
        );
    }

    #[test]
    fn guarded_flow_checked_nominal_result_and_eager_return_fields() {
        const SOURCE: &str = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\npub fn calc(input :: Reading) -> Reading do\n  if input.numerator > 0 do\n    return Reading { denominator: 1 / input.denominator, numerator: 17 }\n  end\n  Reading { numerator: 29, denominator: 0 }\nend\n";
        const LAW: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Reading do\n  if input.numerator > 0 do\n    Reading { numerator: 17, denominator: 1 / input.denominator }\n  else\n    Reading { numerator: 29, denominator: 0 }\n  end\nend\n";
        let fixture = fixture("guarded_probe.mpl", SOURCE, LAW);
        let model = guarded_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        for (n, d, expected) in [
            (-1, 0, guarded_args(29, 0)[0].clone()),
            (1, 1, guarded_args(17, 1)[0].clone()),
        ] {
            assert_eq!(
                model.observe(model.identity(), &guarded_args(n, d)),
                Ok(probe::Observation::Compared {
                    actual: expected.clone(),
                    expected
                })
            );
        }
        let mut wrong = guarded_args(1, 1);
        let probe::Value::Record(owner, _) = &mut wrong[0] else {
            unreachable!()
        };
        owner.module = "Other".into();
        assert_eq!(
            model.observe(model.identity(), &wrong),
            Err(probe::Error::InvalidModel)
        );
    }

    #[test]
    fn guarded_flow_checked_premise_and_stale_identity() {
        let body = "if input.numerator > 0 do\n  return 17\nend\n1 / input.denominator";
        let original = guarded_fixture(body, "17", Some("input.numerator > 0"));
        let model = guarded_flow_model(&original.law, &original).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(0, 0)),
            Ok(probe::Observation::OutsideDomain)
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        let edited = guarded_fixture(
            &body.replace("return 17", "return 19"),
            "17",
            Some("input.numerator > 0"),
        );
        let changed = guarded_flow_model(&edited.law, &edited).unwrap();
        assert_eq!(model.identity().requirement, changed.identity().requirement);
        assert_ne!(model.identity().model, changed.identity().model);
        assert_eq!(
            changed.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            changed.observe(changed.identity(), &guarded_args(1, 0)),
            Ok(probe::Observation::Compared {
                actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(19)),
                expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(17))
            })
        );
        let changed_premise = guarded_fixture(body, "17", Some("input.numerator >=0"));
        assert_ne!(
            original.law.entry.requirement_digest,
            changed_premise.law.entry.requirement_digest
        );
        let error = guarded_flow_model(&original.law, &changed_premise)
            .err()
            .expect("stale checked premise must refuse");
        assert!(
            error
                .reason
                .contains("checked premise declaration disagrees"),
            "{}",
            error.reason
        );
        // No partial arithmetic here: canonical identity must still refuse
        // the flow root itself, and the original probe must still refuse Return.
        let return_only = guarded_fixture("return 17", "17", None);
        let old_error = guarded_model(&return_only.law, &return_only)
            .err()
            .expect("return-free probe must refuse Return");
        assert!(old_error.reason.contains("Never"), "{}", old_error.reason);
        let checked_flow = guarded_flow_model(&return_only.law, &return_only).unwrap();
        assert_eq!(
            checked_flow.observe(checked_flow.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        let return_free = guarded_fixture("17", "17", None);
        let old = guarded_model(&return_free.law, &return_free).unwrap();
        let flow = guarded_flow_model(&return_free.law, &return_free).unwrap();
        assert_ne!(old.identity().model, flow.identity().model);
    }

    fn guarded_tuple_flow_model(
        law: &BoundLaw,
        fixture: &Fixture,
    ) -> Result<probe::Model, verify_solver::EncodingError> {
        let context = law.context.as_ref().unwrap();
        with_checked_contextual_law(
            law,
            context,
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
            |session, binding, _| {
                assert!(contextual_model_limitation(law, context).is_none());
                let model = verify_proof::model::guarded_probe::extract_tuple_flow(
                    session,
                    binding,
                    &law.entry.requirement_digest,
                )?;
                assert!(session.canonical_digest(&[]).is_err());
                assert!(session.project_model_digest(&[]).is_err());
                assert!(session.admit_contextual_result(binding).is_err());
                Ok(model)
            },
        )
    }

    #[test]
    fn guarded_tuple_flow_checked_destructure_selected_return_and_value_match() {
        let subject = "let (day, used) = if input.numerator > 0 do\n  (17, 58 / input.denominator)\nelse\n  (29, 7)\nend\n";
        let body = format!("{subject}if input.numerator > 0 do\n  return day\nend\nday + used");
        let expected =
            format!("{subject}if input.numerator > 0 do\n  day\nelse\n  day + used\nend");
        let fixture = guarded_fixture(&body, &expected, None);
        let model = guarded_tuple_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        for (n, d, answer) in [(1, 2, 17), (-1, 0, 36), (-1, 2, 36)] {
            assert_eq!(
                model.observe(model.identity(), &guarded_args(n, d)),
                Ok(guarded_same(answer))
            );
        }
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "Checked contextual nominal proof-model admission refused",
        );
        // The reference's value-only irrefutable match is independently
        // evaluated, not erased just because the wildcard is unused.
        let reference = guarded_fixture(
            "17",
            "let (day, _) = (17, 1 / input.denominator)\nday",
            None,
        );
        let model = guarded_tuple_flow_model(&reference.law, &reference).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Expected))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 1)),
            Ok(guarded_same(17))
        );
    }

    #[test]
    fn guarded_tuple_flow_checked_eager_subject_and_skipped_continuation() {
        for body in [
            "let (keep, _) = (17, 1 / input.denominator)\nreturn keep",
            "let (_, _) = (17, 1 / input.denominator)\nreturn 17",
        ] {
            let fixture = guarded_fixture(body, "17", None);
            let model = guarded_tuple_flow_model(&fixture.law, &fixture).unwrap();
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 0)),
                Err(probe::Error::Undefined(probe::Root::Actual))
            );
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 1)),
                Ok(guarded_same(17))
            );
        }
        let fixture = guarded_fixture("if input.numerator > 0 do\n  return 17\nend\nlet (_, used) = (7, 58 / input.denominator)\nreturn used", "17", None);
        let model = guarded_tuple_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 2)),
            Ok(probe::Observation::Compared {
                actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(29)),
                expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(17))
            })
        );
        // Even an unreachable or unselected match must satisfy the restricted
        // checked grammar, not be removed before encoding.
        for body in [
            "return 17\ncase (input.numerator, input.denominator) do\n  (0, y) -> return y\n  _ -> 29\nend",
            "if input.numerator > 0 do\n  return 17\nelse\n  let ((x, y), z) = ((1, 2), 3)\n  return x + y + z\nend",
        ] {
            let fixture = guarded_fixture(body, "17", None);
            let error = guarded_tuple_flow_model(&fixture.law, &fixture).err().expect("unsupported checked pattern must refuse");
            assert!(error.reason.contains("single unguarded irrefutable flat tuple pattern"), "{}", error.reason);
        }
    }

    #[test]
    fn guarded_tuple_flow_checked_callee_return_is_consumed() {
        const SOURCE: &str = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\nfn helper(input :: Reading) -> (Int, Int) do\n  if input.numerator > 0 do\n    return (7, 11)\n  end\n  (20 / input.denominator, 13)\nend\npub fn calc(input :: Reading) -> Int do\n  let (x, y) = helper(input)\n  x + y + 10\nend\n";
        const LAW: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Int do\n  if input.numerator > 0 do\n    28\n  else\n    20 / input.denominator + 23\n  end\nend\n";
        let fixture = fixture("guarded_probe.mpl", SOURCE, LAW);
        let model = guarded_tuple_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(28))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 2)),
            Ok(guarded_same(33))
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
    }

    #[test]
    fn guarded_tuple_flow_checked_ordered_nominal_payload_and_input() {
        use mesh_verify_core::scalar::Value;
        const SOURCE: &str = "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\npub fn calc(input :: (Reading, Int)) -> (Reading, Int) do\n  let (reading, divisor) = input\n  if reading.numerator > 0 do\n    return (reading, 17)\n  end\n  (reading, 58 / divisor)\nend\n";
        const LAW: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: (Reading, Int)) -> (Reading, Int) do\n  let (reading, divisor) = input\n  if reading.numerator > 0 do\n    (reading, 17)\n  else\n    (reading, 58 / divisor)\n  end\nend\n";
        let fixture = fixture("guarded_probe.mpl", SOURCE, LAW);
        let model = guarded_tuple_flow_model(&fixture.law, &fixture).unwrap();
        let input = |n, d| {
            probe::Value::Tuple(vec![
                guarded_args(n, d)[0].clone(),
                probe::Value::Scalar(Value::Int(d)),
            ])
        };
        for (n, d, answer) in [(1, 0, 17), (-1, 2, 29)] {
            let expected = probe::Value::Tuple(vec![
                guarded_args(n, d)[0].clone(),
                probe::Value::Scalar(Value::Int(answer)),
            ]);
            assert_eq!(
                model.observe(model.identity(), &[input(n, d)]),
                Ok(probe::Observation::Compared {
                    actual: expected.clone(),
                    expected
                })
            );
        }
        assert_eq!(
            model.observe(model.identity(), &[input(-1, 0)]),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        let probe::Value::Tuple(mut fields) = input(1, 0) else {
            unreachable!()
        };
        fields.swap(0, 1);
        assert_eq!(
            model.observe(model.identity(), &[probe::Value::Tuple(fields.clone())]),
            Err(probe::Error::InvalidModel)
        );
        fields.swap(0, 1);
        let probe::Value::Record(owner, _) = &mut fields[0] else {
            unreachable!()
        };
        owner.module = "Other".into();
        assert_eq!(
            model.observe(model.identity(), &[probe::Value::Tuple(fields)]),
            Err(probe::Error::InvalidModel)
        );
        assert_eq!(
            model.observe(
                model.identity(),
                &[probe::Value::Tuple(vec![guarded_args(1, 0)[0].clone()])]
            ),
            Err(probe::Error::InvalidModel)
        );
    }

    #[test]
    fn guarded_tuple_flow_refuses_actual_checked_owner_rebinding() {
        const DECLARATION: &str =
            "pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\n";
        const FUNCTION: &str = "pub fn calc(input :: (Reading, Int)) -> Int do\n  let (reading, used) = input\n  if reading.numerator > 0 do\n    return used\n  end\n  reading.denominator\nend\n";
        const REQUIREMENT: &str = "context from GuardedProbe import Reading\nfrom GuardedProbe import calc\nlaw calc(input :: (Reading, Int)) -> Int do 7 end\n";
        let original = fixture_with_sources(
            "guarded_probe.mpl",
            &format!("{DECLARATION}{FUNCTION}"),
            REQUIREMENT,
            &[("shapes.mpl", "fn placeholder() -> Int = 0\n")],
        );
        let model = guarded_tuple_flow_model(&original.law, &original).unwrap();
        let args = [probe::Value::Tuple(vec![
            guarded_args(1, 1)[0].clone(),
            probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(7)),
        ])];
        assert_eq!(model.observe(model.identity(), &args), Ok(guarded_same(7)));
        let import = "from Shapes import Reading\n";
        let source = format!(
            "{import}{}{FUNCTION}",
            "\n".repeat(DECLARATION.len() - import.len())
        );
        let requirement = REQUIREMENT.replace(
            "context from GuardedProbe import Reading",
            "context from Shapes import Reading",
        );
        let rebound = fixture_with_sources(
            "guarded_probe.mpl",
            &source,
            &requirement,
            &[("shapes.mpl", DECLARATION)],
        );
        assert_eq!(original.law.module_id, rebound.law.module_id);
        assert_eq!(original.law.signature, rebound.law.signature);
        assert_eq!(original.law.symbol, rebound.law.symbol);
        assert_eq!(
            original.law.entry.declaration.start,
            rebound.law.entry.declaration.start
        );
        assert_eq!(
            original.law.entry.declaration.end,
            rebound.law.entry.declaration.end
        );
        assert_ne!(
            original.law.entry.requirement_digest,
            rebound.law.entry.requirement_digest
        );
        let context = rebound.law.context.as_ref().unwrap();
        let owners =
            contextual_nominal_owners(context, &rebound.project, &rebound.checked).unwrap();
        assert_eq!(owners["Reading"].module, "Shapes");
        assert_ne!(
            original.law.context.as_ref().unwrap().nominal_owners["Reading"].id,
            context.nominal_owners["Reading"].id
        );
        let error = guarded_tuple_flow_model(&original.law, &rebound)
            .err()
            .expect("old checked tuple owner must refuse after rebinding");
        assert!(error.reason.contains("contextual nominal `GuardedProbe.Reading` has no unique checked public declaration"), "{}", error.reason);
        assert_refused(
            &rebound,
            Code::LawUnsupported,
            "checked cross-module nominal",
        );
    }

    #[test]
    fn guarded_tuple_flow_checked_binding_order_and_stale_identity() {
        let body = "let (day, used) = (17, 29)\nif input.numerator > 0 do\n  return day\nend\nused";
        let original = guarded_fixture(body, "17", Some("input.numerator > 0"));
        let model = guarded_tuple_flow_model(&original.law, &original).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(0, 0)),
            Ok(probe::Observation::OutsideDomain)
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(guarded_same(17))
        );
        let changed = guarded_fixture(
            &body.replace("(day, used)", "(used, day)"),
            "17",
            Some("input.numerator > 0"),
        );
        let changed_model = guarded_tuple_flow_model(&changed.law, &changed).unwrap();
        assert_eq!(
            model.identity().requirement,
            changed_model.identity().requirement
        );
        assert_ne!(model.identity().model, changed_model.identity().model);
        assert_eq!(
            changed_model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            changed_model.observe(changed_model.identity(), &guarded_args(1, 0)),
            Ok(probe::Observation::Compared {
                actual: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(29)),
                expected: probe::Value::Scalar(mesh_verify_core::scalar::Value::Int(17))
            })
        );
        let changed_premise = guarded_fixture(body, "17", Some("input.numerator >=0"));
        let error = guarded_tuple_flow_model(&original.law, &changed_premise)
            .err()
            .expect("stale checked premise must refuse");
        assert!(
            error
                .reason
                .contains("checked premise declaration disagrees"),
            "{}",
            error.reason
        );
        let old = guarded_flow_model(&original.law, &original)
            .err()
            .expect("old exact domain retains its Match refusal");
        assert!(
            old.reason.contains("Return-bearing match"),
            "{}",
            old.reason
        );
        let simple = guarded_fixture("return 17", "17", None);
        let old = guarded_flow_model(&simple.law, &simple).unwrap();
        let new = guarded_tuple_flow_model(&simple.law, &simple).unwrap();
        assert_ne!(old.identity().model, new.identity().model);
    }

    const GUARDED_SUM_DECLARATION: &str = "pub type Decision do\n  Accepted\n  Delayed(seconds :: Int, positive :: Bool)\n  Other(seconds :: Int, positive :: Bool)\nend\n";

    fn guarded_sum_descriptor() -> probe::Sum {
        use mesh_verify_core::scalar::Sort;
        let payload = vec![
            (Some("seconds".into()), Sort::Int),
            (Some("positive".into()), Sort::Bool),
        ];
        probe::Sum {
            package: "fixture".into(),
            module: "GuardedProbe".into(),
            name: "Decision".into(),
            variants: vec![
                probe::Variant {
                    name: "Accepted".into(),
                    fields: vec![],
                },
                probe::Variant {
                    name: "Delayed".into(),
                    fields: payload.clone(),
                },
                probe::Variant {
                    name: "Other".into(),
                    fields: payload,
                },
            ],
        }
    }

    fn guarded_sum_value(
        tag: usize,
        payload: Vec<mesh_verify_core::scalar::Value>,
    ) -> probe::Value {
        probe::Value::Sum(guarded_sum_descriptor(), tag, payload)
    }

    fn guarded_sum_fixture(body: &str, expected: &str) -> Fixture {
        let source = format!("pub struct Reading do\n  numerator :: Int\n  denominator :: Int\nend\n{GUARDED_SUM_DECLARATION}fn ignored(value :: Decision) -> Int = 7\npub fn calc(input :: Reading) -> Decision do\n{body}\nend\n");
        let law = format!("context from GuardedProbe import Reading\ncontext from GuardedProbe import Decision\nfrom GuardedProbe import calc\nlaw calc(input :: Reading) -> Decision do\n{expected}\nend\n");
        fixture("guarded_probe.mpl", &source, &law)
    }

    fn guarded_sum_flow_model(
        law: &BoundLaw,
        fixture: &Fixture,
    ) -> Result<probe::Model, verify_solver::EncodingError> {
        let context = law.context.as_ref().unwrap();
        with_checked_contextual_law(
            law,
            context,
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
            |session, binding, _| {
                assert!(contextual_model_limitation(law, context).is_none());
                let model = verify_proof::model::guarded_probe::extract_sum_flow(
                    session,
                    binding,
                    &law.entry.requirement_digest,
                )?;
                assert!(session.canonical_digest(&[]).is_err());
                assert!(session.project_model_digest(&[]).is_err());
                assert!(session.admit_contextual_result(binding).is_err());
                Ok(model)
            },
        )
    }

    #[test]
    fn guarded_sum_flow_checked_selected_constructor_and_payload() {
        use mesh_verify_core::scalar::Value;
        let fixture = guarded_sum_fixture("if input.numerator > 0 do\n  return Accepted\nend\nDelayed(7 / input.denominator, true)", "if input.numerator > 0 do\n  Accepted\nelse\n  Delayed(7 / input.denominator, true)\nend");
        let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
        for (n, d, expected) in [
            (1, 0, guarded_sum_value(0, vec![])),
            (
                -1,
                2,
                guarded_sum_value(1, vec![Value::Int(3), Value::Bool(true)]),
            ),
        ] {
            assert_eq!(
                model.observe(model.identity(), &guarded_args(n, d)),
                Ok(probe::Observation::Compared {
                    actual: expected.clone(),
                    expected
                })
            );
        }
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Err(probe::Error::Undefined(probe::Root::Actual))
        );
        assert_refused(
            &fixture,
            Code::LawUnverified,
            "Checked contextual nominal proof-model admission refused",
        );
        let old = guarded_tuple_flow_model(&fixture.law, &fixture)
            .err()
            .expect("old tuple probe still refuses sum");
        assert_eq!(
            old.reason,
            "guarded tuple flow has no concrete sum value for `Decision`"
        );
        let fixture = guarded_sum_fixture(
            "if input.numerator > 0 do\n  return Delayed(7, true)\nend\nOther(7, true)",
            "Delayed(7, true)",
        );
        let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
        let delayed = guarded_sum_value(1, vec![Value::Int(7), Value::Bool(true)]);
        let other = guarded_sum_value(2, vec![Value::Int(7), Value::Bool(true)]);
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(probe::Observation::Compared {
                actual: delayed.clone(),
                expected: delayed.clone()
            })
        );
        assert_eq!(
            model.observe(model.identity(), &guarded_args(-1, 0)),
            Ok(probe::Observation::Compared {
                actual: other,
                expected: delayed
            })
        );
    }

    #[test]
    fn guarded_sum_flow_checked_eager_partial_payload_and_ignored_argument() {
        for body in [
            "let unused = Delayed(7 / input.denominator, true)\nreturn Accepted",
            "ignored(Delayed(7 / input.denominator, true))\nreturn Accepted",
            "Delayed(7 / input.denominator, true)\nreturn Accepted",
        ] {
            let fixture = guarded_sum_fixture(body, "Accepted");
            let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 0)),
                Err(probe::Error::Undefined(probe::Root::Actual))
            );
            let value = guarded_sum_value(0, vec![]);
            assert_eq!(
                model.observe(model.identity(), &guarded_args(1, 2)),
                Ok(probe::Observation::Compared {
                    actual: value.clone(),
                    expected: value
                })
            );
        }
        let fixture = guarded_sum_fixture(
            "return Accepted\nDelayed(7 / input.denominator, true)",
            "Accepted",
        );
        let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
        let value = guarded_sum_value(0, vec![]);
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Ok(probe::Observation::Compared {
                actual: value.clone(),
                expected: value
            })
        );
        let fixture = guarded_sum_fixture(
            "Accepted",
            "let unused = Delayed(7 / input.denominator, true)\nAccepted",
        );
        let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
        assert_eq!(
            model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::Undefined(probe::Root::Expected))
        );
    }

    #[test]
    fn guarded_sum_flow_checked_input_and_native_layout_negatives() {
        use mesh_verify_core::scalar::Value;
        let source = format!(
            "{GUARDED_SUM_DECLARATION}pub fn calc(input :: Decision) -> Decision = input\n"
        );
        const LAW: &str = "context from GuardedProbe import Decision\nfrom GuardedProbe import calc\nlaw calc(input :: Decision) -> Decision do input end\n";
        let mut fixture = fixture("guarded_probe.mpl", &source, LAW);
        let model = guarded_sum_flow_model(&fixture.law, &fixture).unwrap();
        let input = guarded_sum_value(2, vec![Value::Int(21), Value::Bool(false)]);
        assert_eq!(
            model.observe(model.identity(), &[input.clone()]),
            Ok(probe::Observation::Compared {
                actual: input.clone(),
                expected: input
            })
        );
        let mut owner = guarded_sum_descriptor();
        owner.module = "Shapes".into();
        let mut layout = guarded_sum_descriptor();
        layout.variants[1].fields.swap(0, 1);
        let mut order = guarded_sum_descriptor();
        order.variants.swap(1, 2);
        for input in [
            probe::Value::Sum(owner, 0, vec![]),
            probe::Value::Sum(layout, 0, vec![]),
            probe::Value::Sum(order, 0, vec![]),
            guarded_sum_value(3, vec![]),
            guarded_sum_value(1, vec![Value::Int(21)]),
            guarded_sum_value(1, vec![Value::Bool(false), Value::Int(21)]),
        ] {
            assert_eq!(
                model.observe(model.identity(), &[input]),
                Err(probe::Error::InvalidModel)
            );
        }
        let index = owner_index(&fixture);
        let layout = fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Decision")
            .unwrap();
        layout.variants[1].tag = 0;
        let err = guarded_sum_flow_model(&fixture.law, &fixture)
            .err()
            .expect("checked native tag mutation must refuse");
        assert!(
            err.reason
                .contains("native MIR layout disagree for `Decision`"),
            "{}",
            err.reason
        );
        let layout = fixture.modules[index]
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Decision")
            .unwrap();
        layout.variants[1].tag = 1;
        layout.variants[1].fields.swap(0, 1);
        let err = guarded_sum_flow_model(&fixture.law, &fixture)
            .err()
            .expect("checked native payload storage order must refuse");
        assert!(
            err.reason
                .contains("native MIR layout disagree for `Decision`"),
            "{}",
            err.reason
        );
    }

    #[test]
    fn guarded_sum_flow_refuses_actual_checked_owner_rebinding() {
        const FUNCTION: &str = "pub fn calc(input :: Decision) -> Decision = input\n";
        const LAW: &str = "context from GuardedProbe import Decision\nfrom GuardedProbe import calc\nlaw calc(input :: Decision) -> Decision do input end\n";
        let original = fixture_with_sources(
            "guarded_probe.mpl",
            &format!("{GUARDED_SUM_DECLARATION}{FUNCTION}"),
            LAW,
            &[("shapes.mpl", "fn placeholder() -> Int = 0\n")],
        );
        let model = guarded_sum_flow_model(&original.law, &original).unwrap();
        let input = guarded_sum_value(0, vec![]);
        assert_eq!(
            model.observe(model.identity(), &[input.clone()]),
            Ok(probe::Observation::Compared {
                actual: input.clone(),
                expected: input
            })
        );
        let import = "from Shapes import Decision\n";
        let source = format!(
            "{import}{}{FUNCTION}",
            "\n".repeat(GUARDED_SUM_DECLARATION.len() - import.len())
        );
        let law = LAW.replace(
            "context from GuardedProbe import Decision",
            "context from Shapes import Decision",
        );
        let rebound = fixture_with_sources(
            "guarded_probe.mpl",
            &source,
            &law,
            &[("shapes.mpl", GUARDED_SUM_DECLARATION)],
        );
        assert_eq!(original.law.signature, rebound.law.signature);
        assert_eq!(original.law.symbol, rebound.law.symbol);
        assert_eq!(
            original.law.entry.declaration.start,
            rebound.law.entry.declaration.start
        );
        assert_eq!(
            original.law.entry.declaration.end,
            rebound.law.entry.declaration.end
        );
        assert_ne!(
            original.law.entry.requirement_digest,
            rebound.law.entry.requirement_digest
        );
        let context = rebound.law.context.as_ref().unwrap();
        let owners =
            contextual_nominal_owners(context, &rebound.project, &rebound.checked).unwrap();
        assert_eq!(owners["Decision"].module, "Shapes");
        assert_ne!(
            context.nominal_owners["Decision"].id,
            original.law.context.as_ref().unwrap().nominal_owners["Decision"].id
        );
        let error = guarded_sum_flow_model(&original.law, &rebound)
            .err()
            .expect("stale checked sum owner must refuse");
        assert!(error.reason.contains("contextual nominal `GuardedProbe.Decision` has no unique checked public declaration"),"{}",error.reason);
        assert_refused(
            &rebound,
            Code::LawUnsupported,
            "checked cross-module nominal",
        );
    }

    #[test]
    fn guarded_sum_flow_refuses_unsupported_payload_and_match() {
        let source = "pub type Decision do\n  Accepted\n  Wrapped(value :: (Int, Int))\nend\npub fn calc(input :: Decision) -> Decision = Accepted\n";
        let law = "context from GuardedProbe import Decision\nfrom GuardedProbe import calc\nlaw calc(input :: Decision) -> Decision do Accepted end\n";
        let f = fixture("guarded_probe.mpl", source, law);
        let err = guarded_sum_flow_model(&f.law, &f)
            .err()
            .expect("unused unsupported payload still refuses");
        assert!(
            err.reason
                .contains("guarded contextual probe requires scalar fields"),
            "{}",
            err.reason
        );
        let source = format!("{GUARDED_SUM_DECLARATION}pub fn calc(input :: Decision) -> Int do\n  case input do\n    Accepted -> 0\n    Delayed(seconds, _) -> seconds\n    Other(seconds, _) -> seconds\n  end\nend\n");
        let law = "context from GuardedProbe import Decision\nfrom GuardedProbe import calc\nlaw calc(input :: Decision) -> Int do 0 end\n";
        let f = fixture("guarded_probe.mpl", &source, law);
        let err = guarded_sum_flow_model(&f.law, &f)
            .err()
            .expect("sum matching has no concrete evaluator");
        assert!(
            err.reason
                .contains("guarded sum flow does not evaluate refutable matches"),
            "{}",
            err.reason
        );
    }

    #[test]
    fn guarded_sum_flow_checked_variant_mutation_and_stale_identity() {
        use mesh_verify_core::scalar::Value;
        let original = guarded_sum_fixture("return Delayed(7, true)", "Delayed(7, true)");
        let changed = guarded_sum_fixture("return Other(7, true)", "Delayed(7, true)");
        let model = guarded_sum_flow_model(&original.law, &original).unwrap();
        let changed_model = guarded_sum_flow_model(&changed.law, &changed).unwrap();
        assert_eq!(
            model.identity().requirement,
            changed_model.identity().requirement
        );
        assert_ne!(model.identity().model, changed_model.identity().model);
        assert_eq!(
            changed_model.observe(model.identity(), &guarded_args(1, 0)),
            Err(probe::Error::StaleIdentity)
        );
        assert_eq!(
            changed_model.observe(changed_model.identity(), &guarded_args(1, 0)),
            Ok(probe::Observation::Compared {
                actual: guarded_sum_value(2, vec![Value::Int(7), Value::Bool(true)]),
                expected: guarded_sum_value(1, vec![Value::Int(7), Value::Bool(true)])
            })
        );
        let simple = guarded_fixture("return 17", "17", None);
        let old = guarded_tuple_flow_model(&simple.law, &simple).unwrap();
        let new = guarded_sum_flow_model(&simple.law, &simple).unwrap();
        assert_ne!(old.identity().model, new.identity().model);
    }

    #[test]
    fn adjacent_artifact_generic_active_law_uses_actual_project_replay_api() {
        use mesh_verify_core::adjacent_replay::AdjacentArtifact;
        // Different module/function/parameter names from the archived quota
        // source; selection is by checked scalar DAG eligibility only.
        const SOURCE: &str = "pub fn cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else\n    1 + (width - 1) / step\n  end\nend\n";
        const LAW: &str = "from GuardedProbe import cover\nlaw cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else if width % step == 0 do\n    width / step\n  else\n    width / step + 1\n  end\nend\n";
        let make = |source: &str, law: &str| {
            let f = fixture("guarded_probe.mpl", source, law);
            let root = f._directory.path();
            fs::create_dir_all(root.join("laws")).unwrap();
            fs::write(root.join("laws/context_admission.law"), law).unwrap();
            fs::write(root.join("mesh.toml"),"[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n[verify]\nlaw_roots = [\"laws\"]\n").unwrap();
            f
        };
        let f = make(SOURCE, LAW);
        let obligation = adjacent_checkpoint::checked_obligation(
            &f.law,
            &f.project,
            &f.checked,
            &f.modules,
            &f.signatures,
        )
        .unwrap();
        let artifact = AdjacentArtifact::prove_bound(
            obligation.requirement,
            obligation.model,
            obligation.bindings,
            obligation.source_digest,
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = verify_native::emit_adjacent_artifact(directory.path(), &artifact).unwrap();
        let replay_report_for = |project: Option<&Path>, independent, success| {
            let mut reports = Vec::new();
            let result = replay_with_report(
                &path,
                project,
                None,
                true,
                independent,
                &mut Reporter::stderr(mesh_diagnostics::Format::Json),
                &mut |report| reports.push(report),
            );
            assert_eq!(result.is_ok(), success);
            assert_eq!(reports.len(), 1);
            let report = reports.pop().unwrap();
            assert_eq!(report["format"], "mesh-native-replay-report");
            assert_eq!(report["schema_version"], 1);
            assert_eq!(
                report["status"],
                if success { "verified" } else { "unverified" }
            );
            assert_eq!(
                report["project_match"],
                if project.is_none() {
                    "not_checked"
                } else if success {
                    "matched"
                } else {
                    "not_matched"
                }
            );
            assert_eq!(report["independent_verdict"], independent && success);
            assert_eq!(
                report["assurance"],
                if independent && success {
                    "native_second_checker"
                } else {
                    "native_replay"
                }
            );
            assert_eq!(
                report["requirement"],
                serde_json::to_value(&artifact.requirement).unwrap()
            );
            assert_eq!(report["obligation_digest"], artifact.obligation_digest);
            assert!(report["preservation"].is_null());
        };
        let fresh = make(SOURCE, LAW);
        for independent in [false, true] {
            replay_report_for(None, independent, true);
            replay_report_for(Some(fresh._directory.path()), independent, true);
        }
        let changed = make(
            &SOURCE.replace("1 + (width - 1) / step", "2 + (width - 1) / step"),
            LAW,
        );
        replay_report_for(Some(changed._directory.path()), true, false);
        let changed_law = make(SOURCE, &LAW.replace("width / step + 1", "width / step + 2"));
        replay_report_for(Some(changed_law._directory.path()), true, false);

        // The selected import bytes change, but length, law declaration,
        // target, model and bindings are otherwise exactly unchanged.
        let changed_import = make(
            SOURCE,
            &LAW.replace("GuardedProbe import", "GuardedProbe\timport"),
        );
        let rebound = adjacent_checkpoint::checked_obligation(
            &changed_import.law,
            &changed_import.project,
            &changed_import.checked,
            &changed_import.modules,
            &changed_import.signatures,
        )
        .unwrap();
        assert_eq!(rebound.requirement, artifact.requirement);
        assert_eq!(rebound.model, artifact.model);
        assert_eq!(rebound.bindings, artifact.bindings);
        assert_eq!(
            changed_import.law.entry.location.start,
            f.law.entry.location.start
        );
        assert_eq!(
            changed_import.law.target_import_span,
            f.law.target_import_span
        );
        assert_ne!(rebound.source_digest, artifact.source_digest);
        assert!(matches!(
            artifact.check_project_bound(
                &rebound.requirement,
                &rebound.model,
                &rebound.bindings,
                &rebound.source_digest
            ),
            Err(mesh_verify_core::adjacent_replay::Error::ProjectSourceMismatch)
        ));
        replay_report_for(Some(changed_import._directory.path()), true, false);

        // Move the same checked function into a real public inline owner.
        // The graph links the inline module to the carrier's path; reject the
        // synthesized owner before treating its blanked view as source bytes.
        let inline = make(SOURCE, LAW);
        let root = inline._directory.path();
        fs::remove_file(root.join("guarded_probe.mpl")).unwrap();
        fs::write(
            root.join("carrier.mpl"),
            format!("pub module GuardedProbe do\n{SOURCE}end\n"),
        )
        .unwrap();
        let project = load_modules(root, None, &[], false, &read_file).unwrap();
        let mut checked = check_project(&project, false);
        assert!(checked.typeck.iter().all(|result| result.errors.is_empty()));
        let mut laws = bind_file(
            "fixture",
            "laws/context_admission.law",
            &SourceFile::new(root.join("laws/context_admission.law"), LAW),
            mesh_parser::law::parse(LAW).unwrap(),
            &project,
            &checked,
        )
        .unwrap();
        assert_eq!(laws.len(), 1);
        let law = laws.pop().unwrap();
        assert_eq!(law.entry.native_requirement(), artifact.requirement);
        let owner = project.graph.get(law.module_id);
        let carrier = project.graph.get(project.graph.resolve("Carrier").unwrap());
        assert_ne!(owner.id, carrier.id);
        assert_eq!(owner.path, carrier.path);
        let ids = source_ids(&project);
        let mut lowering = crate::VerificationLowering::default();
        let modules = crate::lower_checked_modules(
            &project,
            &mut checked,
            |parse| ids.get(&std::ptr::from_ref(parse)).copied(),
            &[],
            Some(&mut lowering),
            &mut Reporter::stderr(mesh_diagnostics::Format::Json),
        )
        .unwrap();
        // Actual direct scalar extraction remains possible; the adjacent
        // source identity subset alone excludes the synthesized owner.
        let owner_index = project
            .compilation_order
            .iter()
            .position(|id| *id == law.module_id)
            .unwrap();
        let actual = lowered_function(&modules[owner_index], &law.symbol).unwrap();
        let (expected_module, _) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &law.expected,
            &law.expected_types,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(MirSourceId(project.module_parses.len())),
        )
        .unwrap();
        let expected_symbol =
            mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
        let expected = lowered_function(&expected_module, &expected_symbol).unwrap();
        let (model, _, bindings) =
            verify_solver::extract_bound(&modules, actual, expected).unwrap();
        assert_eq!(model, artifact.model);
        assert_eq!(bindings, artifact.bindings);
        let error = adjacent_checkpoint::checked_obligation(
            &law,
            &project,
            &checked,
            &modules,
            &lowering.signatures,
        )
        .err()
        .expect("inline owner must refuse adjacent source identity");
        assert_eq!(error.code, Code::ProofReplayMismatch);
        assert_eq!(
            error.reason,
            "adjacent replay does not support synthesized inline module owners"
        );
        replay_report_for(Some(root), true, false);
        // Preserve the eager-erasure gate for new issuance: an ignored eager
        // division never becomes a positive checkpoint merely by its shape.
        let eager = make(
            &SOURCE.replace("  if width <= 0", "  let ignored = 1 / 0\n  if width <= 0"),
            LAW,
        );
        let error = adjacent_checkpoint::checked_obligation(
            &eager.law,
            &eager.project,
            &eager.checked,
            &eager.modules,
            &eager.signatures,
        )
        .err()
        .expect("ordinary extraction must refuse eager partial arithmetic");
        assert!(
            error
                .reason
                .contains("unsupported integer division or remainder with eager bindings"),
            "{}",
            error.reason
        );
    }

    pub(super) fn prove_reference_adjacent_generic() {
        use mesh_verify_core::adjacent_reference::{Error, Request};
        // Deliberately use different source/module/parameter spellings.
        const SOURCE: &str = "pub fn cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else\n    1 + (width - 1) / step\n  end\nend\n";
        const LAW: &str = "from GuardedProbe import cover\nlaw cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else if width % step == 0 do\n    width / step\n  else\n    width / step + 1\n  end\nend\n";
        let bind = |source: &str, law: &str| {
            let fixture = fixture("guarded_probe.mpl", source, law);
            let bound = adjacent_checkpoint::checked_obligation(
                &fixture.law,
                &fixture.project,
                &fixture.checked,
                &fixture.modules,
                &fixture.signatures,
            )
            .unwrap();
            Request::new(
                bound.requirement,
                bound.model,
                bound.bindings,
                bound.source_digest,
            )
        };
        let original = bind(SOURCE, LAW).unwrap();
        verify_solver::check_reference_adjacent_request(&original).unwrap();
        let fresh = bind(SOURCE, LAW).unwrap();
        original.check_fresh(&fresh).unwrap();
        verify_solver::check_reference_adjacent_request(&fresh).unwrap();
        let changed_import = bind(
            SOURCE,
            &LAW.replace("GuardedProbe import", "GuardedProbe\timport"),
        )
        .unwrap();
        assert!(matches!(
            original.check_fresh(&changed_import),
            Err(Error::ProjectMismatch)
        ));
        let changed = bind(&SOURCE.replace("1 + (width - 1)", "2 + (width - 1)"), LAW);
        assert!(matches!(changed, Err(Error::Ineligible)));
        let eager = fixture(
            "guarded_probe.mpl",
            &SOURCE.replace("  if width <= 0", "  let ignored = 1 / 0\n  if width <= 0"),
            LAW,
        );
        let error = adjacent_checkpoint::checked_obligation(
            &eager.law,
            &eager.project,
            &eager.checked,
            &eager.modules,
            &eager.signatures,
        )
        .err()
        .expect("eager partial arithmetic must not reach the reference query");
        assert_eq!(error.code, Code::LawUnsupported);
        assert!(error
            .reason
            .contains("unsupported integer division or remainder with eager bindings"));
    }

    pub(super) fn prove_lean_adjacent_generic() {
        use mesh_verify_core::adjacent_reference::{Error, Request};
        // Reverse the parameter order relative to the archived function:
        // the same shape theorem must bind the actual checked input slots.
        const SOURCE: &str = "pub fn cover(step :: Int, width :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else\n    1 + (width - 1) / step\n  end\nend\n";
        const LAW: &str = "from GuardedProbe import cover\nlaw cover(step :: Int, width :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else if width % step == 0 do\n    width / step\n  else\n    width / step + 1\n  end\nend\n";
        let bind = |source: &str, law: &str| {
            let fixture = fixture("guarded_probe.mpl", source, law);
            let bound = adjacent_checkpoint::checked_obligation(
                &fixture.law,
                &fixture.project,
                &fixture.checked,
                &fixture.modules,
                &fixture.signatures,
            )
            .unwrap();
            Request::new(
                bound.requirement,
                bound.model,
                bound.bindings,
                bound.source_digest,
            )
            .map(adjacent_lean::LeanRequest::new)
        };
        let original = bind(SOURCE, LAW).unwrap();
        assert!(original
            .source()
            .contains("MeshAdjacentReference.guarded arg1 arg0 h1 h0"));
        original.check_and_export().unwrap();
        let fresh = bind(SOURCE, LAW).unwrap();
        original.check_fresh(&fresh).unwrap();
        fresh.check_and_export().unwrap();
        let changed = bind(
            SOURCE,
            &LAW.replace("GuardedProbe import", "GuardedProbe\timport"),
        )
        .unwrap();
        assert_eq!(
            original.check_fresh(&changed).unwrap_err().code,
            Code::ProofReplayMismatch
        );
        assert!(matches!(
            bind(&SOURCE.replace("1 + (width - 1)", "2 + (width - 1)"), LAW),
            Err(Error::Ineligible)
        ));
    }
}
