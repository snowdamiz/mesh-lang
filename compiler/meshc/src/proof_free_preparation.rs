//! Original-project source preparation for a future isolated child stage.
//! This owner has no transport, publication, proof or emission entry point.

use std::collections::HashMap;

use mesh_codegen::mir::MirSourceId;
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::Diagnostic;
use mesh_parser::SyntaxKind;
use mesh_pkg::frontend::{self, Analysis, WorkerOriginalAnalysisError};
use mesh_pkg::project::snapshot::FrozenProject;

use crate::{mir_preparation, source_lowering, BuildArtifact, BuildDeclarations};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DeferredReason {
    UncontrolledWork,
    PendingMembership,
    MissingBuildEntrypoint,
    AnalysisUnavailable,
    EmbeddedProofOrProofSource,
    AutonomousConfiguration,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// Only the named proof-free source-preparation stage, for this artifact.
    /// This is not a complete editor project phase, standalone law check or
    /// build result.
    ProofFreeSourcePrepared,
    BlockedBySource,
    Deferred(DeferredReason),
}

#[derive(Debug)]
pub(crate) struct Observation {
    pub(crate) status: Status,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

enum Incomplete {
    Deferred(DeferredReason),
    BlockedBySource,
    Diagnostic(Diagnostic),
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

/// Consume only captured original inputs with explicit artifact intent. The
/// future caller must own the isolated process's deadline and cancellation:
/// the existing frontend, lowering and handler planning are non-cooperative.
/// The captured-input ledger, cooperative MIR merge and entry check use the
/// same work control; checkpoints do not meter compiler internals.
pub(crate) fn prepare(
    frozen: &FrozenProject,
    artifact: BuildArtifact,
    work: &WorkControl<'_>,
) -> Result<Observation, WorkStopped> {
    let mut diagnostics = Vec::new();
    let status = match prepare_source(frozen, artifact, work, &mut diagnostics) {
        Ok(()) => Status::ProofFreeSourcePrepared,
        Err(Incomplete::Deferred(reason)) => Status::Deferred(reason),
        Err(Incomplete::BlockedBySource) => Status::BlockedBySource,
        Err(Incomplete::Diagnostic(diagnostic)) => {
            // The lowering sink leaves its terminal error for the caller.
            diagnostics.push(diagnostic);
            Status::BlockedBySource
        }
        Err(Incomplete::Stopped(reason)) => return Err(reason),
    };
    work.checkpoint()?;
    Ok(Observation {
        status,
        diagnostics,
    })
}

fn prepare_source(
    frozen: &FrozenProject,
    artifact: BuildArtifact,
    work: &WorkControl<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Incomplete> {
    if work.remaining_allowance().is_none() {
        return Err(DeferredReason::UncontrolledWork.into());
    }
    work.checkpoint()?;
    if !frozen.pending().is_empty() {
        return Err(DeferredReason::PendingMembership.into());
    }
    // The CLI build (including library artifacts) requires a source
    // entrypoint before analysis. The frozen *check* view can be entryless;
    // do not invent a module or substitute its B0302 diagnostic for that
    // earlier missing-file rule. An entry file without fn main is different.
    if frozen.entry().is_none() {
        return Err(DeferredReason::MissingBuildEntrypoint.into());
    }
    let frontend =
        frontend::analyze_frozen_worker_original(frozen, work).map_err(|error| match error {
            WorkerOriginalAnalysisError::DeferredUncontrolledWork => {
                DeferredReason::UncontrolledWork.into()
            }
            WorkerOriginalAnalysisError::BlockedBySource(diagnostic) => diagnostic.into(),
            WorkerOriginalAnalysisError::Stopped(reason) => Incomplete::Stopped(reason),
        })?;
    let blocked = frontend.has_errors();
    diagnostics.extend(frontend.diagnostics);
    if blocked {
        return Err(Incomplete::BlockedBySource);
    }
    let Analysis {
        manifest,
        entry,
        project,
        mut checked,
        mut clustered_execution_plan,
        files,
        ..
    } = frontend
        .analysis
        .ok_or(DeferredReason::AnalysisUnavailable)?;
    let entry_relative_path = entry.ok_or(DeferredReason::AnalysisUnavailable)?;
    let entry_mir_idx = project
        .compilation_order
        .iter()
        .position(|id| project.graph.get(*id).is_entry)
        .ok_or(DeferredReason::AnalysisUnavailable)?;

    // The CLI's declaration checks precede embedded inventory/lowering.
    let replicas = crate::default_cluster_replicas(manifest.as_ref());
    crate::apply_default_cluster_replicas(&mut clustered_execution_plan, replicas);
    let BuildDeclarations {
        clustered_route_handler_plan,
        library_exports,
    } = crate::prepare_build_declarations(&project, &checked, &files, replicas)?;
    work.checkpoint()?;

    // Conservatively establish the empty-inventory ordinary branch without
    // invoking the proof inventory/verification pipeline. Even an embedded
    // block with no theorem is deferred. The typed predicate is also the
    // ordinary lowering precondition; the written Proof name covers source
    // declarations that need not appear among inferred expression types.
    for parse in &project.module_parses {
        work.charge(1)?;
        for element in parse.syntax().descendants_with_tokens() {
            work.charge(1)?;
            if element.kind() == SyntaxKind::LOGIC_BLOCK
                || element.into_token().is_some_and(|token| {
                    token.kind() == SyntaxKind::IDENT && token.text() == "Proof"
                })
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

    let mut sources = HashMap::new();
    for (index, parse) in project.module_parses.iter().enumerate() {
        work.charge(1)?;
        sources.insert(std::ptr::from_ref(parse), MirSourceId(index));
    }
    let source_id = |parse: &mesh_parser::Parse| sources.get(&std::ptr::from_ref(parse)).copied();
    let mir_modules = source_lowering::lower_checked_modules(
        &project,
        &mut checked,
        source_id,
        &files,
        None,
        |diagnostic| diagnostics.push(diagnostic),
    )?;
    work.checkpoint()?;
    let mut merged = mir_preparation::merge(
        mir_modules,
        entry_mir_idx,
        &clustered_execution_plan,
        &clustered_route_handler_plan,
        &library_exports,
        work,
    )?;

    // The CLI validates autonomous runtime configuration after merge and
    // before entry/handler planning. Do not skip that applicable stage and
    // claim success or report a later diagnostic ahead of it.
    if manifest
        .as_ref()
        .and_then(|manifest| manifest.autonomous_cluster.as_ref())
        .is_some_and(|config| config.mode == mesh_pkg::ClusterMode::Autonomous)
    {
        return Err(DeferredReason::AutonomousConfiguration.into());
    }

    if artifact == BuildArtifact::Executable {
        mir_preparation::check_artifact_entry(
            artifact,
            &merged,
            &entry_relative_path,
            &library_exports,
            &files,
            work,
        )?;
    }
    let handler_plan = crate::prepare_declared_handler_plan(
        &clustered_execution_plan,
        &clustered_route_handler_plan,
    );
    let _startup = mesh_codegen::prepare_startup_work_registrations(&handler_plan);
    mesh_codegen::prepare_declared_runtime_handlers(&mut merged, &handler_plan, &files)?;
    work.checkpoint()?;
    if artifact != BuildArtifact::Executable {
        // Like CLI library codegen, check the library export requirement
        // after handler planning, not the executable's fn main requirement.
        mir_preparation::check_artifact_entry(
            artifact,
            &merged,
            &entry_relative_path,
            &library_exports,
            &files,
            work,
        )?;
    }
    Ok(())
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
