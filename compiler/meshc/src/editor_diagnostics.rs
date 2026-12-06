//! Read-only source preparation for the language server.
//!
//! The existing declaration scans and written law grammar stay on the
//! foundation path. Deep jobs admit the isolated frozen original frontend
//! and its narrow ordinary proof-free source-preparation continuation.
//! Selected-test preparation, emission and mathematical checking stay held.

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
    AttemptError, PreparationOutcome, Stage, WorkerClient, WorkerObservation,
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
            coverage: SourceCoverage::Partial("Build declaration preparation checked. MIR, artifact entry and native proof diagnostics not run in editor."),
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
            coverage: SourceCoverage::Partial("Written law syntax checked. Standalone law discovery, binding and native verification not run in editor."),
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
        let before_capture = work.remaining_allowance().ok_or(WorkStopped::Allowance)?;
        let captured = (|| {
            let frozen = FrozenProject::capture(&snapshot.root, &overlays, work)?;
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
            Ok(frozen)
        })();
        let frozen = match captured {
            Ok(frozen) => frozen,
            Err(error) => return capture_failure(error),
        };
        let capture_units = before_capture - work.remaining_allowance().unwrap();
        let observation = self.worker.run(
            &frozen,
            &overlays,
            work,
            snapshot.generation,
            self.stage,
            capture_units,
        );
        let mut phases = Vec::new();
        let coverage = match observation {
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
