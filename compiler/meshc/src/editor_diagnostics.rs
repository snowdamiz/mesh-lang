//! Read-only source preparation for the language server.
//!
//! The existing declaration scans and written law grammar stay on the
//! foundation path. Deep jobs admit the isolated frozen original frontend
//! and its restricted ordinary source-preparation and embedded native diagnostic continuations.
//! A single captured open selected-test frontend and narrow ordinary source
//! preparation may report independently, as may ordinary standalone native
//! law diagnostics. Full test preparation, other proof modes and emission stay held.

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::SourceFile;
use mesh_lsp::{
    CapturedSource, CapturedSourceOrigin, DeepPhase, DeepPhaseOutcome, DeepReadSet, DeepSnapshot,
    DeepValidation, DeepValidator, OverlayScope, ProjectAnchor, SourceCoverage, SourceStop,
    SourceValidator, SourceWork, ValidationOutcome,
};
use mesh_pkg::frontend::Analysis;
use mesh_pkg::project::snapshot::{CaptureError, FrozenPackage, FrozenProject, FrozenReadSetError};

use crate::editor_worker::{
    AttemptError, NativeLawOutcome, PreparationOutcome, SelectedTestOutcome, Stage, WorkerClient,
    WorkerObservation,
};

pub(crate) struct Validator {
    worker: WorkerClient,
    stage: Stage,
}

impl Validator {
    pub(crate) fn new() -> Self {
        Self {
            worker: WorkerClient::new(),
            stage: Stage::CheckOriginalAndPrepareOrdinary,
        }
    }

    #[cfg(test)]
    fn for_unit_tests() -> Self {
        Self {
            worker: WorkerClient::in_process(),
            stage: Stage::RegisterOriginal,
        }
    }
}

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_MODULES: usize = 64;

impl SourceValidator for Validator {
    fn prepare(&self, analysis: &Analysis, work: &SourceWork) -> ValidationOutcome {
        if let Some(reason) = work.stop_reason() {
            return stopped(reason);
        }
        // Bound the additional source scan, not the existing frontend. The
        // total number of declarations is bounded by the checked source bytes.
        let project = &analysis.project;
        let budget = source_budget(&project.module_sources, MAX_MODULES, MAX_SOURCE_BYTES);
        if let Some(reason) = work.stop_reason() {
            return stopped(reason);
        }
        if let Err(coverage) = budget {
            return ValidationOutcome {
                diagnostics: vec![],
                coverage,
            };
        }
        let diagnostics = crate::prepare_build_declarations(
            project,
            &analysis.checked,
            &analysis.files,
            crate::default_cluster_replicas(analysis.manifest.as_ref()),
        )
        .err()
        .map(|diagnostic| analysis.relocate_test_diagnostic(diagnostic))
        .into_iter()
        .collect();
        if let Some(reason) = work.stop_reason() {
            return stopped(reason);
        }
        ValidationOutcome {
            diagnostics,
            coverage: SourceCoverage::Partial("Build declaration preparation checked. MIR, artifact entry and native proof diagnostics not run in this declaration phase."),
        }
    }

    fn law_syntax(&self, file: &SourceFile, work: &SourceWork) -> ValidationOutcome {
        if let Some(reason) = work.stop_reason() {
            return stopped(reason);
        }
        let Some(text) = file.text() else {
            return ValidationOutcome {
                diagnostics: vec![],
                coverage: SourceCoverage::NotApplicable("Law syntax not checked: no written source. Standalone native verification not run."),
            };
        };
        if text.len() > MAX_SOURCE_BYTES {
            return ValidationOutcome {
                diagnostics: vec![],
                coverage: SourceCoverage::BudgetExceeded("Law syntax not checked: editor source budget. Standalone native verification not run."),
            };
        }
        let diagnostics = crate::verify::law_syntax_diagnostics(file);
        if let Some(reason) = work.stop_reason() {
            return stopped(reason);
        }
        ValidationOutcome {
            diagnostics,
            coverage: SourceCoverage::Partial("Written law syntax checked. Standalone law discovery, binding and native verification not run in this syntax phase."),
        }
    }
}

// Admission and capture now use the project worker. Neither the existing
// declaration scan nor the law parser is cooperatively controlled internally.
// Keep those foundation diagnostics on their existing path; do not pretend
// that a checkpoint around either scan makes it a cancellable deep stage.
impl DeepValidator for Validator {
    fn validate(
        &self,
        snapshot: &DeepSnapshot,
        work: &WorkControl<'_>,
    ) -> Result<DeepValidation, WorkStopped> {
        let mut overlays = std::collections::BTreeMap::new();
        for source in &snapshot.overlays {
            work.charge(1)?;
            if overlays
                .insert(source.path.clone(), source.text.clone())
                .is_some()
            {
                return Ok(incomplete_capture(
                    "Deep diagnostics incomplete: conflicting open source aliases.",
                ));
            }
        }
        // The combined capture retains independent original membership and
        // the selected view in one bundle. Ambiguous or unavailable test
        // membership does not prevent the original-only capture.
        let selected = if self.stage == Stage::CheckOriginalAndPrepareOrdinary {
            selected_open_test(snapshot, work)?
        } else {
            None
        };
        let capture = |selected: Option<&std::path::Path>| {
            let mut before_capture = work.remaining_allowance().ok_or(WorkStopped::Allowance)?;
            let mut frozen = None;
            if let Some(relative) = selected {
                match FrozenProject::capture_test(&snapshot.root, relative, &overlays, work) {
                    Ok(project) => {
                        let path = snapshot.root.join(relative);
                        if project.input(&path).is_some_and(|input| {
                            input.is_overlay() && input.canonical_path() == path
                        }) {
                            frozen = Some(project);
                        }
                    }
                    Err(error @ CaptureError::Stopped(_)) => return Err(error),
                    Err(_) => {}
                }
            }
            let frozen = match frozen {
                Some(project) => project,
                None => {
                    before_capture = work.remaining_allowance().ok_or(WorkStopped::Allowance)?;
                    FrozenProject::capture(&snapshot.root, &overlays, work)?
                }
            };
            // The server's earlier saved manifest scan selected the overlays.
            // Only admit original work if that complete, sorted root set agrees
            // with the independently captured saved graph.
            if !snapshot.dependency_roots_complete
                || !frozen
                    .dependency_roots()
                    .eq(snapshot.dependency_roots.iter().map(|root| root.as_path()))
            {
                return Err(CaptureError::Changed);
            }
            let capture_units = before_capture - work.remaining_allowance().unwrap();
            Ok((frozen, capture_units))
        };
        let (mut frozen, capture_units) = match capture(selected) {
            Ok(captured) => captured,
            Err(error) => return capture_failure(error),
        };
        let run = |frozen: &FrozenProject, capture_units| {
            let stage = if frozen.test().is_some() {
                Stage::CheckOriginalAndSelectedOrdinary
            } else {
                self.stage
            };
            self.worker.run(
                frozen,
                &overlays,
                work,
                snapshot.generation,
                stage,
                capture_units,
            )
        };
        let mut observation = run(&frozen, capture_units);
        // These two dispositions arise only during parent request preparation,
        // before exchange starts. An unsupported combined bundle may fall
        // back to original-only capture without ever launching another child.
        if frozen.test().is_some()
            && matches!(
                &observation,
                Err(AttemptError::FrozenInput | AttemptError::RequestUnavailable)
            )
        {
            let (original, capture_units) = match capture(None) {
                Ok(captured) => captured,
                Err(error) => return capture_failure(error),
            };
            frozen = original;
            observation = run(&frozen, capture_units);
        }
        let (original, selected, native_laws) = match observation {
            Ok(result) => (Ok(result.original), result.selected, result.native_laws),
            Err(error) => (Err(error), None, None),
        };
        let mut phases = Vec::new();
        let coverage = match original {
            Ok(WorkerObservation::Registered) => {
                if frozen.modules().len() > 1 {
                    if frozen.pending().is_empty() {
                        "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run."
                    } else {
                        "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; some open documents are outside captured membership. Parsing, graph linking, type checking, MIR and native proof checks not run."
                    }
                } else if !frozen.pending().is_empty() {
                    "Deep diagnostics incomplete: frozen original-entry file modules registered and inputs revalidated; some open documents are outside captured membership. Parsing, graph linking, type checking, MIR and native proof checks not run."
                } else {
                    "Deep diagnostics incomplete: frozen original-entry file modules registered and source and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run."
                }
            }
            // Registration-only controls never publish deep findings.
            Ok(WorkerObservation::RegistrationBlocked(_)) => "Deep diagnostics incomplete: frozen frontend registration failed; no checked deep analysis or native proof checks.",
            Ok(WorkerObservation::FrontendFinished(diagnostics)) => {
                let coverage = frontend_coverage(&frozen, false);
                phases.push(DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics,
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial(coverage),
                });
                coverage
            }
            Ok(WorkerObservation::FrontendBlocked(diagnostics)) => {
                let coverage = frontend_coverage(&frozen, true);
                phases.push(DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics,
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial(coverage),
                });
                coverage
            }
            Ok(WorkerObservation::OriginalPreparation { frontend, preparation }) => {
                let (continuation, coverage) = match preparation {
                    PreparationOutcome::Prepared(diagnostics) => (
                        diagnostics,
                        "Deep diagnostics incomplete: frozen original-entry frontend and ordinary proof-free executable source preparation checked and inputs revalidated; selected-test preparation, native proof checks and emission/link not run.",
                    ),
                    PreparationOutcome::Blocked(diagnostics) => (
                        diagnostics,
                        "Deep diagnostics incomplete: frozen original-entry frontend checked and ordinary proof-free executable source preparation blocked by source diagnostics; inputs revalidated. Selected-test preparation, native proof checks and emission/link not run.",
                    ),
                    PreparationOutcome::EmbeddedNativeChecked(diagnostics) => (
                        diagnostics,
                        "Deep diagnostics incomplete: frozen original-entry frontend and ordinary closed embedded native build diagnostics checked and inputs revalidated; remaining source preparation, selected-test preparation and emission/link not run."),
                    PreparationOutcome::EmbeddedNativeBlocked(diagnostics) => (
                        diagnostics,
                        "Deep diagnostics incomplete: frozen original-entry frontend checked and ordinary embedded native build diagnostic stage blocked; inputs revalidated. Remaining source preparation, selected-test preparation and emission/link not run."),
                    PreparationOutcome::Deferred(crate::proof_free_preparation::DeferredReason::EmbeddedNativeConfiguration) => (
                        Vec::new(),
                        "Deep diagnostics incomplete: frozen original-entry frontend checked and inputs revalidated; embedded native diagnostics deferred for reference or invalid build verification configuration."),
                    PreparationOutcome::Deferred(crate::proof_free_preparation::DeferredReason::EmbeddedNativeScope) => (
                        Vec::new(),
                        "Deep diagnostics incomplete: frozen original-entry frontend checked and inputs revalidated; embedded native diagnostics deferred before the ordinary closed root inventory was established."),
                    PreparationOutcome::Deferred(_) => (Vec::new(), frontend_coverage(&frozen, false)),
                    PreparationOutcome::DiagnosticUnavailable => (
                        Vec::new(),
                        "Deep diagnostics incomplete: frozen original-entry frontend checked and inputs revalidated; ordinary source-preparation diagnostics unavailable. Selected-test preparation, native proof checks and emission/link not run.",
                    ),
                };
                phases.push(DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics: frontend,
                    continuation,
                    coverage: SourceCoverage::Partial(coverage),
                });
                coverage
            }
            Ok(WorkerObservation::Deferred(_)) => "Deep diagnostics incomplete: frozen worker computation or diagnostic mapping deferred; no checked deep analysis or native proof checks.",
            Err(AttemptError::Stopped(reason)) => return Err(reason),
            Err(AttemptError::Revalidation(error)) => return capture_failure(error),
            Err(AttemptError::FrozenInput) => return Ok(incomplete_capture("Deep diagnostics incomplete: frozen project inputs unavailable for isolated frontend.")),
            Err(_) => return Ok(incomplete_capture("Deep diagnostics incomplete: isolated diagnostic worker unavailable; no checked deep analysis or native proof checks.")),
        };
        let coverage = match (frozen.test(), selected) {
            (Some(test), Some(outcome)) => {
                let (diagnostics, continuation, selected_coverage) = match outcome {
                    SelectedTestOutcome::Blocked(diagnostics) => (diagnostics, Vec::new(),
                        "Deep diagnostics incomplete: frozen selected-test frontend blocked by source diagnostics and inputs revalidated; original findings retained independently. Selected-test build preparation, MIR and native proof checks not run."),
                    SelectedTestOutcome::Deferred(_) => (Vec::new(), Vec::new(),
                        "Deep diagnostics incomplete: frozen selected-test frontend diagnostics deferred or unavailable; original findings retained independently. Selected-test build preparation, MIR and native proof checks not run."),
                    SelectedTestOutcome::Preparation { frontend, preparation } => {
                        let (continuation, coverage) = match preparation {
                            PreparationOutcome::Prepared(diagnostics) => (diagnostics,
                                "Deep diagnostics incomplete: frozen selected-test frontend and ordinary proof-free executable source preparation checked and inputs revalidated; original findings retained independently. Native proof checks, emission/link and test execution not run."),
                            PreparationOutcome::Blocked(diagnostics) => (diagnostics,
                                "Deep diagnostics incomplete: frozen selected-test frontend checked and ordinary proof-free executable source preparation blocked by source diagnostics; inputs revalidated and original findings retained independently. Native proof checks, emission/link and test execution not run."),
                            PreparationOutcome::Deferred(_) | PreparationOutcome::EmbeddedNativeChecked(_) | PreparationOutcome::EmbeddedNativeBlocked(_) => (Vec::new(),
                                "Deep diagnostics incomplete: frozen selected-test frontend checked and inputs revalidated; original findings retained independently. Selected-test build preparation, MIR and native proof checks not run."),
                            PreparationOutcome::DiagnosticUnavailable => (Vec::new(),
                                "Deep diagnostics incomplete: frozen selected-test frontend checked and inputs revalidated; original findings retained independently. Ordinary selected-test source-preparation diagnostics unavailable. Native proof checks, emission/link and test execution not run."),
                        };
                        (frontend, continuation, coverage)
                    }
                };
                phases.push(DeepPhaseOutcome {
                    phase: DeepPhase::PrepareTest(frozen.root().join(test.path())),
                    diagnostics,
                    continuation,
                    coverage: SourceCoverage::Partial(selected_coverage),
                });
                selected_coverage
            }
            _ => coverage,
        };
        let coverage = match native_laws {
            Some(outcome) => {
                // Native-law inputs exclude ordinary executable preparation;
                // keep the original phase truthful about its own work only.
                if let Some(original) = phases
                    .iter_mut()
                    .find(|phase| phase.phase == DeepPhase::PrepareProject)
                {
                    original.coverage = SourceCoverage::Partial("Deep diagnostics incomplete: frozen original-entry frontend checked and inputs revalidated; ordinary executable source preparation not run.");
                }
                let (diagnostics, native_coverage) = match outcome {
                    NativeLawOutcome::Finished(diagnostics) => (diagnostics,
                        "Deep diagnostics incomplete: ordinary standalone native-law diagnostic pass completed and inputs revalidated; original and any selected-test findings retained independently. Build/test preparation, excluded proof modes and emission/link not run."),
                    NativeLawOutcome::Reported(diagnostics) => (diagnostics,
                        "Deep diagnostics incomplete: ordinary standalone native-law findings reported and inputs revalidated; verification incomplete. Original and any selected-test findings retained independently. Build/test preparation, excluded proof modes and emission/link not run."),
                    NativeLawOutcome::Deferred(_) => (Vec::new(),
                        "Deep diagnostics incomplete: ordinary standalone native-law diagnostics deferred or unavailable; inputs revalidated and original and any selected-test findings retained independently. Build/test preparation, excluded proof modes and emission/link not run."),
                };
                phases.push(DeepPhaseOutcome {
                    phase: DeepPhase::StandaloneNativeVerify,
                    diagnostics,
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial(native_coverage),
                });
                native_coverage
            }
            None => coverage,
        };
        let read_set = match frozen.read_set(work) {
            Ok(read_set) => read_set,
            Err(FrozenReadSetError::Stopped(reason)) => return Err(reason),
            Err(FrozenReadSetError::ConflictingInput(_)) => {
                return Ok(incomplete_capture(
                    "Deep diagnostics incomplete: conflicting captured project inputs.",
                ));
            }
        };
        let mut sources = Vec::with_capacity(read_set.inputs().len());
        for input in read_set.inputs() {
            work.charge(1)?;
            sources.push(CapturedSource {
                path: input.canonical_path().to_path_buf(),
                scope: match input.package() {
                    FrozenPackage::Root => OverlayScope::Root,
                    FrozenPackage::PathDependency { package_root } => {
                        OverlayScope::PathDependency {
                            package_root: package_root.clone(),
                        }
                    }
                },
                origin: if input.is_overlay() {
                    CapturedSourceOrigin::Overlay
                } else {
                    CapturedSourceOrigin::SavedDisk
                },
                text: input.shared_text(),
            });
        }
        work.checkpoint()?;
        Ok(DeepValidation {
            read_set: Some(DeepReadSet {
                project_anchor: Some(ProjectAnchor::Manifest {
                    path: read_set.manifest_path().to_path_buf(),
                    text: read_set.shared_manifest_text(),
                }),
                sources,
                revalidated: true,
            }),
            phases,
            coverage: SourceCoverage::Partial(coverage),
        })
    }
}

// Selection is per admitted snapshot, not per focus document or disk scan.
// Do not guess one of multiple open root tests, or use a dependency test.
fn selected_open_test<'a>(
    snapshot: &'a DeepSnapshot,
    work: &WorkControl<'_>,
) -> Result<Option<&'a std::path::Path>, WorkStopped> {
    let mut selected = None;
    for source in &snapshot.overlays {
        work.charge(1)?;
        if source.scope != OverlayScope::Root
            || !source.path.file_name().is_some_and(|name| {
                name.to_str()
                    .is_some_and(|name| name.ends_with(".test.mpl"))
            })
        {
            continue;
        }
        if selected.is_some() || source.kind != mesh_lsp::analysis::DocumentKind::Mesh {
            return Ok(None);
        }
        let Ok(relative) = source.path.strip_prefix(&snapshot.root) else {
            return Ok(None);
        };
        selected = Some(relative);
    }
    Ok(selected)
}

// Stage completion only: neither an ordinary frontend success nor a source
// block completes PrepareProject, and pending membership is kept explicit.
fn frontend_coverage(frozen: &FrozenProject, blocked: bool) -> &'static str {
    match (blocked, frozen.modules().len() > 1, frozen.pending().is_empty()) {
        (false, false, true) => "Deep diagnostics incomplete: frozen original-entry frontend checked and source and law inputs revalidated; build/test preparation, MIR and native proof checks not run.",
        (false, true, true) => "Deep diagnostics incomplete: frozen original-entry and path dependency frontend checked and source, dependency and law inputs revalidated; build/test preparation, MIR and native proof checks not run.",
        (false, false, false) => "Deep diagnostics incomplete: frozen original-entry frontend checked and inputs revalidated; some open documents are outside captured membership. Build/test preparation, MIR and native proof checks not run.",
        (false, true, false) => "Deep diagnostics incomplete: frozen original-entry and path dependency frontend checked and source, dependency and law inputs revalidated; some open documents are outside captured membership. Build/test preparation, MIR and native proof checks not run.",
        (true, _, true) => "Deep diagnostics incomplete: frozen original-entry frontend blocked by source diagnostics and inputs revalidated; build/test preparation, MIR and native proof checks not run.",
        (true, _, false) => "Deep diagnostics incomplete: frozen original-entry frontend blocked by source diagnostics and inputs revalidated; some open documents are outside captured membership. Build/test preparation, MIR and native proof checks not run.",
    }
}

fn capture_failure(error: CaptureError) -> Result<DeepValidation, WorkStopped> {
    match error {
        CaptureError::Stopped(reason) => Err(reason),
        CaptureError::Changed => Ok(incomplete_capture("Deep diagnostics incomplete: saved project inputs changed during capture or original frontend work.")),
        CaptureError::Unavailable(_) => Ok(incomplete_capture("Deep diagnostics incomplete: saved project inputs unavailable.")),
        CaptureError::Deferred(_) => Ok(incomplete_capture("Deep diagnostics incomplete: this project's input mode is not admitted for frozen capture.")),
    }
}

fn incomplete_capture(message: &'static str) -> DeepValidation {
    DeepValidation::incomplete(SourceCoverage::Partial(message))
}

fn stopped(reason: SourceStop) -> ValidationOutcome {
    ValidationOutcome {
        diagnostics: vec![],
        coverage: match reason {
            SourceStop::Cancelled => SourceCoverage::Cancelled,
            SourceStop::DeadlineExpired => SourceCoverage::DeadlineExpired("Additional source diagnostics incomplete: editor deadline expired. Native verification and MIR checks not run."),
        },
    }
}

fn source_budget(
    sources: &[String],
    max_modules: usize,
    max_bytes: usize,
) -> Result<(), SourceCoverage> {
    let within_budget = sources.len() <= max_modules
        && sources
            .iter()
            .try_fold(0usize, |sum, source| {
                sum.checked_add(source.len()).filter(|&n| n <= max_bytes)
            })
            .is_some();
    within_budget.then_some(()).ok_or(SourceCoverage::BudgetExceeded("Build preparation not checked: editor source budget. MIR, artifact entry and native proof diagnostics not run."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_test_worker_keeps_original_and_written_test_diagnostics_independent() {
        use mesh_lsp::{analysis::DocumentKind, OpenSource};
        use mesh_pkg::frontend::{check, CheckOptions, Target};
        use std::collections::HashMap;
        use std::fs;
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let main = "fn main() do\n  let n :: Int = \"one\"\nend\n";
        let saved =
            "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), 1)\nend\n";
        let written = "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), \"one\")\nend\n";
        let collision = format!(
            "{saved}\n@export(\"echo_bytes\")\npub fn first(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n@export(\"echo_bytes\")\npub fn second(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n"
        );
        fs::create_dir(root.join("tests")).unwrap();
        let files = [
            (
                "mesh.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentrypoint = \"main.mpl\"\n",
            ),
            ("main.mpl", main),
            ("tests/helpers.mpl", "pub fn count() -> Int do 1 end\n"),
            ("tests/count.test.mpl", saved),
        ];
        for (path, text) in files {
            fs::write(root.join(path), text).unwrap();
        }
        let absolute = root.join("tests/count.test.mpl");
        let original = check(Target::Project { root: &root }, &CheckOptions::cli());
        assert!(original.has_errors());
        let validator = Validator {
            worker: WorkerClient::in_process(),
            stage: Stage::CheckOriginalAndPrepareOrdinary,
        };
        let cancelled = AtomicBool::new(false);
        for (generation, text) in [
            (1, written),
            (2, saved),
            (3, collision.as_str()),
            (4, saved),
        ] {
            if generation == 4 {
                // The selected frontend ignores these fragments; preparation
                // must not claim parity with the CLI's merged sources.
                let overlays = std::collections::BTreeMap::new();
                let work = WorkControl::cli();
                let before = FrozenProject::capture_test(
                    &root,
                    std::path::Path::new("tests/count.test.mpl"),
                    &overlays,
                    &work,
                )
                .unwrap();
                assert!(!before.test().unwrap().has_support_fragments());
                fs::write(root.join("tests/helpers.test-support.mpl"), "# support\n").unwrap();
                assert!(matches!(
                    before.revalidate(&overlays, &work),
                    Err(CaptureError::Changed)
                ));
            }
            let open = HashMap::from([(absolute.clone(), text.to_owned())]);
            let expected = check(
                Target::TestFile {
                    root: &root,
                    test: &absolute,
                },
                &CheckOptions::editor(&open),
            );
            let snapshot = DeepSnapshot {
                root: root.clone(),
                generation,
                dependency_roots: vec![],
                dependency_roots_complete: true,
                overlays: vec![OpenSource {
                    uri: format!("file://{}", absolute.display()).parse().unwrap(),
                    path: absolute.clone(),
                    version: generation as i32,
                    text_generation: generation,
                    kind: DocumentKind::Mesh,
                    scope: OverlayScope::Root,
                    text: text.into(),
                }],
            };
            let work = WorkControl::editor(
                &cancelled,
                Instant::now() + Duration::from_secs(30),
                512 * 1024,
            );
            let result = validator.validate(&snapshot, &work).unwrap();
            let [project, test] = result.phases.as_slice() else {
                panic!("expected independent original and selected phases");
            };
            assert_eq!(project.phase, DeepPhase::PrepareProject);
            assert_eq!(project.diagnostics, original.diagnostics);
            assert!(project.continuation.is_empty());
            assert_eq!(test.phase, DeepPhase::PrepareTest(absolute.clone()));
            assert_eq!(test.diagnostics, expected.diagnostics);
            let SourceCoverage::Partial(coverage) = test.coverage else {
                panic!("selected test preparation must stay partial");
            };
            assert_eq!(expected.has_errors(), generation == 1);
            match generation {
                1 => {
                    assert!(test.continuation.is_empty());
                    let [finding] = test.diagnostics.as_slice() else {
                        panic!("expected one selected diagnostic");
                    };
                    assert_eq!(finding.file().unwrap().path(), absolute);
                    assert_eq!(finding.file().unwrap().text(), Some(written));
                    assert_eq!(finding.line(), Some(4));
                }
                2 => {
                    assert!(test.continuation.is_empty());
                    assert!(coverage
                        .contains("ordinary proof-free executable source preparation checked"));
                }
                3 => {
                    let analysis = expected.analysis.as_ref().unwrap();
                    let raw = crate::prepare_build_declarations(
                        &analysis.project,
                        &analysis.checked,
                        &analysis.files,
                        crate::default_cluster_replicas(analysis.manifest.as_ref()),
                    )
                    .err()
                    .unwrap();
                    let finding = analysis.relocate_test_diagnostic(raw);
                    assert_eq!(
                        finding.code(),
                        mesh_diagnostics::Code::ExportSymbolCollision
                    );
                    assert_eq!(finding.file().unwrap().path(), absolute);
                    assert_eq!(finding.file().unwrap().text(), Some(text));
                    assert_eq!(finding.line(), Some(11));
                    assert_eq!(test.continuation, [finding]);
                    assert!(coverage.contains("source preparation blocked by source diagnostics"));
                }
                4 => {
                    assert!(test.continuation.is_empty());
                    assert!(coverage.contains(
                        "Selected-test build preparation, MIR and native proof checks not run"
                    ));
                }
                _ => unreachable!(),
            }
            let read_set = result.read_set.unwrap();
            assert!(read_set.revalidated);
            assert_eq!(read_set.sources.len(), files.len());
            assert!(read_set.sources.iter().any(|source| {
                source.path == absolute
                    && source.origin == CapturedSourceOrigin::Overlay
                    && source.text.as_ref() == text
            }));
            assert!(read_set.sources.iter().any(|source| {
                source.path == root.join("tests/helpers.mpl")
                    && source.origin == CapturedSourceOrigin::SavedDisk
            }));
        }
        for (path, text) in files {
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
        }
    }

    #[test]
    fn validate_checks_dependency_root_completeness_and_reports_routed_partial_coverage() {
        use mesh_lsp::{analysis::DocumentKind, OpenSource, OverlayScope};
        use mesh_pkg::lockfile::{LockedPackage, Lockfile};
        use mesh_pkg::project::snapshot::{discover_saved_path_dependencies, PathDependencyScan};
        use std::fs;
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let app = base.join("app");
        let dep = base.join("dep");
        let former = base.join("former");
        for (root, name) in [(&app, "app"), (&dep, "dep"), (&former, "former")] {
            fs::create_dir(root).unwrap();
            fs::write(root.join("main.mpl"), "fn main() do nil end\n").unwrap();
            let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
            if root == &app {
                manifest.push_str("[dependencies]\ndep = { path = \"../dep\" }\n");
            }
            fs::write(root.join("mesh.toml"), manifest).unwrap();
        }
        Lockfile::new(vec![LockedPackage {
            name: "dep".into(),
            version: String::new(),
            source: "../dep".into(),
            revision: "local".into(),
            sha256: None,
        }])
        .write(&app.join("mesh.lock"))
        .unwrap();
        fs::write(
            app.join("identity.law"),
            "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n",
        )
        .unwrap();
        let helper = dep.join("helper.mpl");
        let saved = "pub fn identity(n :: Int) -> Int do n end\n";
        fs::write(&helper, saved).unwrap();
        let overlay = |path: std::path::PathBuf| OpenSource {
            uri: format!("file://{}", path.display()).parse().unwrap(),
            path,
            version: 2,
            text_generation: 2,
            kind: DocumentKind::Mesh,
            scope: OverlayScope::PathDependency {
                package_root: dep.clone(),
            },
            text: "pub fn identity(n :: Int) -> Int do n + 0 end\n".into(),
        };
        let mut snapshot = DeepSnapshot {
            root: app.clone(),
            generation: 1,
            dependency_roots: vec![],
            dependency_roots_complete: true,
            overlays: vec![overlay(helper.clone())],
        };
        let cancelled = AtomicBool::new(false);
        let work = || {
            WorkControl::editor(
                &cancelled,
                Instant::now() + Duration::from_secs(5),
                512 * 1024,
            )
        };
        let PathDependencyScan::Complete {
            dependency_roots, ..
        } = discover_saved_path_dependencies(&app, &work()).unwrap()
        else {
            panic!("ordinary graph must be complete");
        };
        snapshot.dependency_roots = dependency_roots.into_iter().collect();
        assert_eq!(snapshot.dependency_roots, vec![dep.clone()]);
        let check = |snapshot: &DeepSnapshot, expected| {
            let outcome = Validator::for_unit_tests()
                .validate(snapshot, &work())
                .unwrap();
            assert!(outcome.phases.is_empty());
            assert_eq!(outcome.coverage, SourceCoverage::Partial(expected));
        };
        let registered = "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run.";
        let changed = "Deep diagnostics incomplete: saved project inputs changed during capture or original frontend work.";
        check(&snapshot, registered);
        let frozen = FrozenProject::capture(
            &snapshot.root,
            &snapshot
                .overlays
                .iter()
                .map(|source| (source.path.clone(), source.text.clone()))
                .collect(),
            &work(),
        )
        .unwrap();
        let captured_helper = frozen.input(&helper).unwrap();
        assert!(captured_helper.is_overlay());
        assert_eq!(captured_helper.text(), snapshot.overlays[0].text.as_ref());
        assert!(frozen.pending().is_empty());
        snapshot.dependency_roots_complete = false;
        check(&snapshot, changed);
        snapshot.dependency_roots_complete = true;
        snapshot.dependency_roots.clear();
        check(&snapshot, changed);
        snapshot.dependency_roots.push(dep.clone());
        // A formerly reached dependency retained by an older scan also
        // prevents admitting the registration notice.
        snapshot.dependency_roots.push(former);
        check(&snapshot, changed);
        snapshot.dependency_roots.pop();
        snapshot.overlays.push(overlay(dep.join("preview.mpl")));
        check(&snapshot, "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; some open documents are outside captured membership. Parsing, graph linking, type checking, MIR and native proof checks not run.");
        snapshot.overlays.clear();
        check(&snapshot, registered);
        let frozen = FrozenProject::capture(&snapshot.root, &Default::default(), &work()).unwrap();
        let captured_helper = frozen.input(&helper).unwrap();
        assert!(!captured_helper.is_overlay());
        assert_eq!(captured_helper.text(), saved);
        assert_eq!(fs::read_to_string(helper).unwrap(), saved);
        assert!(!dep.join("preview.mpl").exists());
    }

    #[test]
    fn validate_projects_revalidated_read_set_without_admitting_deeper_phases() {
        use mesh_lsp::{analysis::DocumentKind, OpenSource};
        use mesh_pkg::lockfile::{LockedPackage, Lockfile};
        use std::fs;
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let app = base.join("app");
        let dep = base.join("dep");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&dep).unwrap();
        let app_manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n";
        let dep_manifest = "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n";
        let lock = Lockfile::new(vec![LockedPackage {
            name: "dep".into(),
            version: String::new(),
            source: "../dep".into(),
            revision: "local".into(),
            sha256: None,
        }])
        .to_string()
        .unwrap();
        let main = "fn main() do nil end\n";
        let law = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
        let open_law =
            "# identity\nfrom Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
        let helper = "pub fn identity(n :: Int) -> Int do n end\n";
        let open_helper = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
        let util = "pub fn one() -> Int do 1 end\n";
        let files = [
            (app.join("identity.law"), law),
            (app.join("main.mpl"), main),
            (app.join("mesh.lock"), lock.as_str()),
            (app.join("mesh.toml"), app_manifest),
            (dep.join("helper.mpl"), helper),
            (dep.join("mesh.toml"), dep_manifest),
            (dep.join("util.mpl"), util),
        ];
        for (path, text) in &files {
            fs::write(path, text).unwrap();
        }
        let dependency = OverlayScope::PathDependency {
            package_root: dep.clone(),
        };
        let overlay = |path: std::path::PathBuf, kind, scope, text: &str| OpenSource {
            uri: format!("file://{}", path.display()).parse().unwrap(),
            path,
            version: 1,
            text_generation: 1,
            kind,
            scope,
            text: text.into(),
        };
        let mut snapshot = DeepSnapshot {
            root: app.clone(),
            generation: 1,
            dependency_roots: vec![dep.clone()],
            dependency_roots_complete: true,
            overlays: vec![
                overlay(
                    app.join("identity.law"),
                    DocumentKind::Law,
                    OverlayScope::Root,
                    open_law,
                ),
                overlay(
                    dep.join("helper.mpl"),
                    DocumentKind::Mesh,
                    dependency.clone(),
                    open_helper,
                ),
            ],
        };
        let cancelled = AtomicBool::new(false);
        let validate = |snapshot: &DeepSnapshot| {
            let work = WorkControl::editor(
                &cancelled,
                Instant::now() + Duration::from_secs(5),
                512 * 1024,
            );
            let outcome = Validator::for_unit_tests()
                .validate(snapshot, &work)
                .unwrap();
            assert!(outcome.phases.is_empty());
            outcome
        };
        let source = |path, scope, origin, text: &str| CapturedSource {
            path,
            scope,
            origin,
            text: text.into(),
        };
        use CapturedSourceOrigin::{Overlay, SavedDisk};
        let expected = Some(DeepReadSet {
            project_anchor: Some(ProjectAnchor::Manifest {
                path: app.join("mesh.toml"),
                text: app_manifest.into(),
            }),
            sources: vec![
                source(
                    app.join("identity.law"),
                    OverlayScope::Root,
                    Overlay,
                    open_law,
                ),
                source(app.join("main.mpl"), OverlayScope::Root, SavedDisk, main),
                source(app.join("mesh.lock"), OverlayScope::Root, SavedDisk, &lock),
                source(
                    app.join("mesh.toml"),
                    OverlayScope::Root,
                    SavedDisk,
                    app_manifest,
                ),
                source(
                    dep.join("helper.mpl"),
                    dependency.clone(),
                    Overlay,
                    open_helper,
                ),
                source(
                    dep.join("mesh.toml"),
                    dependency.clone(),
                    SavedDisk,
                    dep_manifest,
                ),
                source(dep.join("util.mpl"), dependency, SavedDisk, util),
            ],
            revalidated: true,
        });
        let outcome = validate(&snapshot);
        assert_eq!(outcome.read_set, expected);
        assert_eq!(outcome.coverage, SourceCoverage::Partial("Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run."));

        let dirty = format!("# unsaved comment\n{app_manifest}");
        snapshot.overlays.push(overlay(
            app.join("mesh.toml"),
            DocumentKind::Mesh,
            OverlayScope::Root,
            &dirty,
        ));
        let outcome = validate(&snapshot);
        assert_eq!(outcome.read_set, expected);
        assert_eq!(outcome.coverage, SourceCoverage::Partial("Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; some open documents are outside captured membership. Parsing, graph linking, type checking, MIR and native proof checks not run."));

        let changed = SourceCoverage::Partial("Deep diagnostics incomplete: saved project inputs changed during capture or original frontend work.");
        snapshot.dependency_roots_complete = false;
        let outcome = validate(&snapshot);
        assert_eq!(outcome.read_set, None);
        assert_eq!(outcome.coverage, changed);
        snapshot.dependency_roots_complete = true;
        snapshot.dependency_roots.clear();
        let outcome = validate(&snapshot);
        assert_eq!(outcome.read_set, None);
        assert_eq!(outcome.coverage, changed);

        assert_eq!(fs::read_dir(&app).unwrap().count(), 4);
        assert_eq!(fs::read_dir(&dep).unwrap().count(), 3);
        for (path, text) in files {
            assert_eq!(fs::read_to_string(path).unwrap(), text);
        }
    }

    #[test]
    fn source_budget_accounts_for_modules_and_bytes_without_running_more_stages() {
        let sources = [
            "fn main() do nil end".to_string(),
            "pub fn one() -> Int do 1 end".to_string(),
        ];
        let bytes = sources.iter().map(String::len).sum();
        assert_eq!(source_budget(&sources, 2, bytes), Ok(()));
        for budget in [
            source_budget(&sources, 1, bytes),
            source_budget(&sources, 2, bytes - 1),
        ] {
            assert!(matches!(budget, Err(SourceCoverage::BudgetExceeded(_))));
        }
        assert_eq!(
            stopped(SourceStop::Cancelled).coverage,
            SourceCoverage::Cancelled
        );
        assert!(matches!(
            stopped(SourceStop::DeadlineExpired).coverage,
            SourceCoverage::DeadlineExpired(_)
        ));
        assert!(stopped(SourceStop::DeadlineExpired).diagnostics.is_empty());
    }
}
