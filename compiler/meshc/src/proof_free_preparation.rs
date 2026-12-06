//! Ordinary original and selected-test source preparation for the isolated child.
//! Ordinary embedded diagnostics use only the explicitly admitted native build computation.

use std::collections::HashMap;

use mesh_codegen::mir::MirSourceId;
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::Diagnostic;
use mesh_parser::SyntaxKind;
use mesh_pkg::frontend::{
    self, Analysis, WorkerOriginalAnalysisError, WorkerSelectedTestAnalysisError,
};
use mesh_pkg::manifest::DEFAULT_ENTRYPOINT;
use mesh_pkg::project::snapshot::FrozenProject;
use serde::{Deserialize, Serialize};

use crate::{mir_preparation, source_lowering, verify, BuildArtifact, BuildDeclarations};
use verify::{EmbeddedBuildConfig, EmbeddedBuildError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeferredReason {
    UncontrolledWork,
    PendingMembership,
    MissingBuildEntrypoint,
    AnalysisUnavailable,
    EmbeddedProofOrProofSource,
    EmbeddedNativeConfiguration,
    EmbeddedNativeScope,
    AutonomousConfiguration,
    AmbiguousArtifactIntent,
    StandaloneLawInputs,
    SelectedTest,
    SelectedTestStaging,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// Only the named proof-free source-preparation stage, for this artifact.
    /// This is not a complete editor project phase, standalone law check or
    /// build result.
    ProofFreeSourcePrepared,
    EmbeddedNativeChecked,
    EmbeddedNativeBlocked,
    BlockedBySource,
    Deferred(DeferredReason),
}

#[derive(Debug)]
pub(crate) struct Observation {
    pub(crate) status: Status,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// A continuation is separate from the original frontend, even when it
/// cannot proceed. Diagnostics from a deferred continuation are not findings.
#[derive(Debug)]
pub(crate) enum OriginalObservation {
    FrontendBlocked(Vec<Diagnostic>),
    FrontendUncontrolled,
    FrontendFinished {
        diagnostics: Vec<Diagnostic>,
        preparation: Observation,
    },
}

pub(crate) enum SelectedObservation {
    FrontendBlocked(Vec<Diagnostic>),
    FrontendUncontrolled,
    TestNotCaptured,
    FrontendFinished {
        diagnostics: Vec<Diagnostic>,
        preparation: Observation,
    },
}

enum Incomplete {
    Deferred(DeferredReason),
    Diagnostic(Diagnostic),
    EmbeddedDiagnostic(Diagnostic),
    Stopped(WorkStopped),
}

impl From<DeferredReason> for Incomplete {
    fn from(reason: DeferredReason) -> Self {
        Self::Deferred(reason)
    }
}

impl From<Diagnostic> for Incomplete {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Diagnostic(diagnostic)
    }
}

impl From<WorkStopped> for Incomplete {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

impl From<mir_preparation::PreparationError> for Incomplete {
    fn from(error: mir_preparation::PreparationError) -> Self {
        match error {
            mir_preparation::PreparationError::Stopped(reason) => reason.into(),
            mir_preparation::PreparationError::Diagnostic(diagnostic) => diagnostic.into(),
        }
    }
}

/// Analyze the original input once, retaining its ordinary findings for
/// every artifact shape. Only the isolated child may call this continuation:
/// compiler internals are not cooperatively metered.
pub(crate) fn prepare_original(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
    embedded: Option<EmbeddedBuildConfig>,
) -> Result<OriginalObservation, WorkStopped> {
    prepare_with_intent(frozen, work, embedded, |analysis| {
        ordinary_artifact(frozen, analysis, work)
    })
}

fn prepare_with_intent(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
    embedded: Option<EmbeddedBuildConfig>,
    artifact_intent: impl FnOnce(&Analysis) -> Result<BuildArtifact, Incomplete>,
) -> Result<OriginalObservation, WorkStopped> {
    let frontend = match frontend::analyze_frozen_worker_original(frozen, work) {
        Ok(frontend) => frontend,
        Err(WorkerOriginalAnalysisError::DeferredUncontrolledWork) => {
            return Ok(OriginalObservation::FrontendUncontrolled);
        }
        Err(WorkerOriginalAnalysisError::BlockedBySource(diagnostic)) => {
            return Ok(OriginalObservation::FrontendBlocked(vec![diagnostic]));
        }
        Err(WorkerOriginalAnalysisError::Stopped(reason)) => return Err(reason),
    };
    if frontend.has_errors() {
        return Ok(OriginalObservation::FrontendBlocked(frontend.diagnostics));
    }
    let preparation = observe(work, |diagnostics| {
        let mut analysis = frontend
            .analysis
            .ok_or(DeferredReason::AnalysisUnavailable)?;
        let artifact = artifact_intent(&analysis)?;
        prepare_checked(
            &mut analysis,
            artifact,
            work,
            diagnostics,
            embedded.map(|config| (frozen, config)),
        )
    })?;
    Ok(OriginalObservation::FrontendFinished {
        diagnostics: frontend.diagnostics,
        preparation,
    })
}

/// The selected frontend has already relocated its findings. Retain its
/// generated analysis for preparation and relocate only the new diagnostics.
pub(crate) fn prepare_selected(
    frozen: &FrozenProject,
    work: &WorkControl<'_>,
) -> Result<SelectedObservation, WorkStopped> {
    let frontend = match frontend::analyze_frozen_worker_selected_test(frozen, work) {
        Ok(frontend) => frontend,
        Err(WorkerSelectedTestAnalysisError::DeferredUncontrolledWork) => {
            return Ok(SelectedObservation::FrontendUncontrolled);
        }
        Err(WorkerSelectedTestAnalysisError::DeferredTestNotCaptured) => {
            return Ok(SelectedObservation::TestNotCaptured);
        }
        Err(WorkerSelectedTestAnalysisError::Stopped(reason)) => return Err(reason),
    };
    if frontend.has_errors() {
        work.checkpoint()?;
        return Ok(SelectedObservation::FrontendBlocked(frontend.diagnostics));
    }
    let mut analysis = frontend.analysis;
    let mut preparation = observe(work, |diagnostics| {
        let analysis = analysis
            .as_mut()
            .ok_or(DeferredReason::AnalysisUnavailable)?;
        ordinary_selected(frozen, analysis, work)?;
        prepare_checked(analysis, BuildArtifact::Executable, work, diagnostics, None)
    })?;
    if let Some(analysis) = analysis {
        preparation.diagnostics = preparation
            .diagnostics
            .into_iter()
            .map(|diagnostic| {
                work.charge(1)?;
                Ok(analysis.relocate_test_diagnostic(diagnostic))
            })
            .collect::<Result<_, WorkStopped>>()?;
    }
    work.checkpoint()?;
    Ok(SelectedObservation::FrontendFinished {
        diagnostics: frontend.diagnostics,
        preparation,
    })
}

/// The in-memory selected view agrees with ordinary CLI staging only in
/// this subset: the synthetic entry replaces the default entry, no support
/// fragments need merging, and no captured test/module is under a staging-
/// excluded target directory. The other shapes keep frontend-only coverage.
fn ordinary_selected(
    frozen: &FrozenProject,
    analysis: &Analysis,
    work: &WorkControl<'_>,
) -> Result<(), Incomplete> {
    if !frozen.pending().is_empty() {
        return Err(DeferredReason::PendingMembership.into());
    }
    if !frozen.laws().paths.is_empty() {
        return Err(DeferredReason::StandaloneLawInputs.into());
    }
    let test = frozen.test().ok_or(DeferredReason::AnalysisUnavailable)?;
    let entry = frozen
        .entry()
        .filter(|path| *path == std::path::Path::new(DEFAULT_ENTRYPOINT))
        .ok_or(DeferredReason::SelectedTestStaging)?;
    if test.has_support_fragments() {
        return Err(DeferredReason::SelectedTestStaging.into());
    }
    for path in std::iter::once(test.path()).chain(test.modules().iter().map(|p| p.as_path())) {
        work.charge(1)?;
        if path.components().any(|part| part.as_os_str() == "target") {
            return Err(DeferredReason::SelectedTestStaging.into());
        }
    }
    // The replaced source is absent from selected parses. Conservatively
    // exclude written logic/Proof markers there as well; do not attempt
    // displaced-entry semantics in this diagnostic stage.
    let displaced = frozen
        .input(&frozen.root().join(entry))
        .ok_or(DeferredReason::AnalysisUnavailable)?;
    work.charge(displaced.text().len())?;
    if displaced.text().contains("logic") || displaced.text().contains("Proof") {
        return Err(DeferredReason::EmbeddedProofOrProofSource.into());
    }
    let id = analysis
        .test_entry
        .ok_or(DeferredReason::AnalysisUnavailable)?;
    let module = analysis.project.graph.get(id);
    if !module.is_entry || module.path != test.path() || analysis.test_map.is_none() {
        return Err(DeferredReason::AnalysisUnavailable.into());
    }
    let (_, written) = analysis
        .test_file
        .as_ref()
        .ok_or(DeferredReason::AnalysisUnavailable)?;
    let written = written.text().ok_or(DeferredReason::AnalysisUnavailable)?;
    let generated = &analysis.project.module_sources[id.0 as usize];
    work.charge(written.len())?;
    if written == generated.as_str() {
        // No transformed test harness; do not infer executable intent for a
        // pass-through TestFile from its suffix alone.
        return Err(DeferredReason::SelectedTestStaging.into());
    }
    work.checkpoint()?;
    Ok(())
}

/// The saved manifest has an entrypoint, but no artifact kind. Admit only
/// an explicitly configured source entry with a written zero-argument main
/// and no library exports in the captured project. Never use the CLI default
/// to guess an artifact for an entryless or potentially library project.
fn ordinary_artifact(
    frozen: &FrozenProject,
    analysis: &Analysis,
    work: &WorkControl<'_>,
) -> Result<BuildArtifact, Incomplete> {
    if !frozen.pending().is_empty() {
        return Err(DeferredReason::PendingMembership.into());
    }
    if frozen.test().is_some() {
        return Err(DeferredReason::SelectedTest.into());
    }
    if frozen.entry().is_none() {
        return Err(DeferredReason::MissingBuildEntrypoint.into());
    }
    if !frozen.laws().paths.is_empty() {
        return Err(DeferredReason::StandaloneLawInputs.into());
    }
    if analysis
        .manifest
        .as_ref()
        .and_then(|manifest| manifest.package.entrypoint.as_ref())
        .is_none()
    {
        return Err(DeferredReason::AmbiguousArtifactIntent.into());
    }
    let project = &analysis.project;
    let entry = project
        .compilation_order
        .iter()
        .find(|&&id| project.graph.get(id).is_entry)
        .ok_or(DeferredReason::AnalysisUnavailable)?;
    let mut has_main = false;
    for function in project.module_parses[entry.0 as usize].tree().fn_defs() {
        work.charge(1)?;
        if function.name().and_then(|name| name.text()).as_deref() == Some("main")
            && function.native_decl().is_none()
            && function
                .param_list()
                .is_some_and(|params| params.params().next().is_none())
        {
            has_main = true;
        }
    }
    if !has_main {
        return Err(DeferredReason::AmbiguousArtifactIntent.into());
    }
    for parse in &project.module_parses {
        work.charge(1)?;
        for element in parse.syntax().descendants_with_tokens() {
            work.charge(1)?;
            if element.kind() == SyntaxKind::EXPORT_DECORATOR_DECL {
                return Err(DeferredReason::AmbiguousArtifactIntent.into());
            }
        }
    }
    work.checkpoint()?;
    Ok(BuildArtifact::Executable)
}

/// Explicit artifact intent for the independently owned preparation controls.
#[cfg(test)]
fn prepare(
    frozen: &FrozenProject,
    artifact: BuildArtifact,
    work: &WorkControl<'_>,
) -> Result<Observation, WorkStopped> {
    match prepare_with_intent(frozen, work, None, |_| {
        if !frozen.pending().is_empty() {
            return Err(DeferredReason::PendingMembership.into());
        }
        if frozen.entry().is_none() {
            return Err(DeferredReason::MissingBuildEntrypoint.into());
        }
        Ok(artifact)
    })? {
        OriginalObservation::FrontendUncontrolled => {
            observe(work, |_| Err(DeferredReason::UncontrolledWork.into()))
        }
        OriginalObservation::FrontendBlocked(diagnostics) => Ok(Observation {
            status: Status::BlockedBySource,
            diagnostics,
        }),
        OriginalObservation::FrontendFinished {
            mut diagnostics,
            mut preparation,
        } => {
            diagnostics.append(&mut preparation.diagnostics);
            preparation.diagnostics = diagnostics;
            Ok(preparation)
        }
    }
}

fn observe(
    work: &WorkControl<'_>,
    compute: impl FnOnce(&mut Vec<Diagnostic>) -> Result<Status, Incomplete>,
) -> Result<Observation, WorkStopped> {
    let mut diagnostics = Vec::new();
    let status = match compute(&mut diagnostics) {
        Ok(status) => status,
        Err(Incomplete::Deferred(reason)) => Status::Deferred(reason),
        Err(Incomplete::Diagnostic(diagnostic)) => {
            // The lowering sink leaves its terminal error for the caller.
            diagnostics.push(diagnostic);
            Status::BlockedBySource
        }
        Err(Incomplete::EmbeddedDiagnostic(diagnostic)) => {
            diagnostics.push(diagnostic);
            Status::EmbeddedNativeBlocked
        }
        Err(Incomplete::Stopped(reason)) => return Err(reason),
    };
    work.checkpoint()?;
    Ok(Observation {
        status,
        diagnostics,
    })
}

fn prepare_checked(
    analysis: &mut Analysis,
    artifact: BuildArtifact,
    work: &WorkControl<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    embedded: Option<(&FrozenProject, EmbeddedBuildConfig)>,
) -> Result<Status, Incomplete> {
    let Analysis {
        manifest,
        entry,
        project,
        checked,
        clustered_execution_plan,
        files,
        test_entry,
        ..
    } = analysis;
    let entry_relative_path = match *test_entry {
        Some(id) => &project.graph.get(id).path,
        None => entry.as_ref().ok_or(DeferredReason::AnalysisUnavailable)?,
    };
    let entry_mir_idx = project
        .compilation_order
        .iter()
        .position(|id| match *test_entry {
            Some(test_entry) => *id == test_entry,
            None => project.graph.get(*id).is_entry,
        })
        .ok_or(DeferredReason::AnalysisUnavailable)?;

    // Keep the original proof-valued and selected-test exclusions. Only
    // ordinary original root embedded logic can enter the new continuation.
    let mut has_embedded = false;
    for (index, parse) in project.module_parses.iter().enumerate() {
        work.charge(1)?;
        for element in parse.syntax().descendants_with_tokens() {
            work.charge(1)?;
            if element.kind() == SyntaxKind::LOGIC_BLOCK {
                if embedded.is_none()
                    || project
                        .graph
                        .modules
                        .get(index)
                        .is_none_or(|module| module.dependency_root.is_some())
                {
                    return Err(DeferredReason::EmbeddedProofOrProofSource.into());
                }
                has_embedded = true;
            }
            if element
                .into_token()
                .is_some_and(|token| token.kind() == SyntaxKind::IDENT && token.text() == "Proof")
            {
                return Err(DeferredReason::EmbeddedProofOrProofSource.into());
            }
        }
    }
    for module in &checked.typeck {
        work.charge(1)?;
        if !module.proof_values.is_empty() {
            return Err(DeferredReason::EmbeddedProofOrProofSource.into());
        }
        for ty in module.types.values() {
            work.charge(1)?;
            if ty.contains_proof() {
                return Err(DeferredReason::EmbeddedProofOrProofSource.into());
            }
        }
    }
    work.checkpoint()?;

    // The editor is not admitting autonomous runtime configuration. Defer
    // before doing any deeper preparation rather than return a later finding.
    if manifest
        .as_ref()
        .and_then(|manifest| manifest.autonomous_cluster.as_ref())
        .is_some_and(|config| config.mode == mesh_pkg::ClusterMode::Autonomous)
    {
        return Err(DeferredReason::AutonomousConfiguration.into());
    }

    // The CLI's declaration checks precede embedded inventory/lowering.
    let replicas = crate::default_cluster_replicas(manifest.as_ref());
    crate::apply_default_cluster_replicas(clustered_execution_plan, replicas);
    let BuildDeclarations {
        clustered_route_handler_plan,
        library_exports,
    } = crate::prepare_build_declarations(project, checked, files, replicas).map_err(
        |diagnostic| {
            if has_embedded {
                // The verifier inventory has not established the admitted
                // scope yet. Preserve original frontend-only coverage.
                Incomplete::Deferred(DeferredReason::EmbeddedNativeScope)
            } else {
                Incomplete::Diagnostic(diagnostic)
            }
        },
    )?;
    work.checkpoint()?;

    if has_embedded {
        let (frozen, config) = embedded.ok_or(DeferredReason::EmbeddedNativeScope)?;
        verify::diagnose_frozen_embedded_build(
            frozen,
            project,
            checked,
            files,
            config,
            work,
            |diagnostic| diagnostics.push(diagnostic),
        )
        .map_err(|error| match error {
            EmbeddedBuildError::DeferredScope => DeferredReason::EmbeddedNativeScope.into(),
            EmbeddedBuildError::DeferredConfiguration => {
                DeferredReason::EmbeddedNativeConfiguration.into()
            }
            EmbeddedBuildError::Diagnostic(diagnostic) => {
                Incomplete::EmbeddedDiagnostic(diagnostic)
            }
            EmbeddedBuildError::Stopped(reason) => reason.into(),
        })?;
        // Only the named pre-merge native diagnostic stage ran.
        return Ok(Status::EmbeddedNativeChecked);
    }

    let mut sources = HashMap::new();
    for (index, parse) in project.module_parses.iter().enumerate() {
        work.charge(1)?;
        sources.insert(std::ptr::from_ref(parse), MirSourceId(index));
    }
    let source_id = |parse: &mesh_parser::Parse| sources.get(&std::ptr::from_ref(parse)).copied();
    let mir_modules = source_lowering::lower_checked_modules(
        project,
        checked,
        source_id,
        files,
        None,
        |diagnostic| diagnostics.push(diagnostic),
    )?;
    work.checkpoint()?;
    let mut merged = mir_preparation::merge(
        mir_modules,
        entry_mir_idx,
        clustered_execution_plan,
        &clustered_route_handler_plan,
        &library_exports,
        work,
    )?;

    if artifact == BuildArtifact::Executable {
        mir_preparation::check_artifact_entry(
            artifact,
            &merged,
            entry_relative_path,
            &library_exports,
            files,
            work,
        )?;
    }
    let handler_plan = crate::prepare_declared_handler_plan(
        clustered_execution_plan,
        &clustered_route_handler_plan,
    );
    let _startup = mesh_codegen::prepare_startup_work_registrations(&handler_plan);
    mesh_codegen::prepare_declared_runtime_handlers(&mut merged, &handler_plan, files)?;
    work.checkpoint()?;
    if artifact != BuildArtifact::Executable {
        // Like CLI library codegen, check the library export requirement
        // after handler planning, not the executable's fn main requirement.
        mir_preparation::check_artifact_entry(
            artifact,
            &merged,
            entry_relative_path,
            &library_exports,
            files,
            work,
        )?;
    }
    Ok(Status::ProofFreeSourcePrepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_diagnostics::Code;
    use std::{
        collections::BTreeMap,
        path::Path,
        sync::{atomic::AtomicBool, Arc},
        time::{Duration, Instant},
    };

    fn observe(source: &str, artifact: BuildArtifact) -> Observation {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/retry_policy")
            .canonicalize()
            .unwrap();
        let overlays = BTreeMap::from([(root.join("main.mpl"), Arc::from(source))]);
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(30),
            512 * 1024,
        );
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        prepare(&frozen, artifact, &work).unwrap()
    }

    #[test]
    fn original_proof_free_executable_prepares_without_diagnostics() {
        let observation = observe(
            "from Policy import retry\nfn main() do\n  println(\"#{retry(503, 1)}\")\nend\n",
            BuildArtifact::Executable,
        );
        assert_eq!(observation.status, Status::ProofFreeSourcePrepared);
        assert!(
            observation.diagnostics.is_empty(),
            "{:?}",
            observation.diagnostics
        );
    }

    #[test]
    fn original_proof_free_library_preserves_artifact_intent() {
        let source = "@export(\"echo_bytes\")\npub fn echo(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n";
        for artifact in [BuildArtifact::Staticlib, BuildArtifact::Cdylib] {
            let observation = observe(source, artifact);
            assert_eq!(observation.status, Status::ProofFreeSourcePrepared);
            assert!(
                observation.diagnostics.is_empty(),
                "{:?}",
                observation.diagnostics
            );
        }
        let observation = observe(source, BuildArtifact::Executable);
        assert_eq!(observation.status, Status::BlockedBySource);
        assert_eq!(observation.diagnostics.len(), 1);
        let diagnostic = &observation.diagnostics[0];
        assert_eq!(diagnostic.code(), Code::ArtifactEntryMissing);
        let file = diagnostic.file().unwrap();
        assert!(file.path().ends_with("main.mpl"));
        assert_eq!(file.text(), Some(source));
    }
}
