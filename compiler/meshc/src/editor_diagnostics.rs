//! Read-only source preparation for the language server.
//!
//! The existing declaration scans and written law grammar stay on the
//! foundation path. Deep jobs admit frozen input capture and cooperative file
//! module registration only. Parsing, linking, type checking, MIR lowering
//! and mathematical checking must not start in the deep worker yet.

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::SourceFile;
use mesh_lsp::{
    DeepSnapshot, DeepValidator, SourceCoverage, SourceStop, SourceValidator, SourceWork,
    ValidationOutcome,
};
use mesh_pkg::frontend::{self, Analysis, FrozenCheckError, FrozenStage, FrozenTarget};
use mesh_pkg::project::snapshot::{CaptureError, FrozenProject};

pub(crate) struct Validator;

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
    ) -> Result<ValidationOutcome, WorkStopped> {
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
        let captured = (|| {
            let frozen = FrozenProject::capture(&snapshot.root, &overlays, work)?;
            // The server's earlier saved manifest scan selected the overlays.
            // Only register files if that complete, sorted root set agrees
            // with the independently captured saved graph.
            if !snapshot.dependency_roots_complete
                || !frozen
                    .dependency_roots()
                    .eq(snapshot.dependency_roots.iter().map(|root| root.as_path()))
            {
                return Err(CaptureError::Changed);
            }
            let frontend = frontend::check_frozen(&frozen, FrozenTarget::Original, work);
            if let Err(FrozenCheckError::Stopped(reason)) = &frontend {
                return Err(CaptureError::Stopped(*reason));
            }
            // Validate the original read set after the actual shared frontend
            // work, including a deferred or failed registration.
            frozen.revalidate(&overlays, work)?;
            Ok((frozen, frontend))
        })();
        let (frozen, frontend) = match captured {
            Ok(captured) => captured,
            Err(CaptureError::Stopped(reason)) => return Err(reason),
            Err(CaptureError::Changed) => return Ok(incomplete_capture("Deep diagnostics incomplete: saved project inputs changed during capture or frontend registration.")),
            Err(CaptureError::Unavailable(_)) => return Ok(incomplete_capture("Deep diagnostics incomplete: saved project inputs unavailable.")),
            Err(CaptureError::Deferred(_)) => return Ok(incomplete_capture("Deep diagnostics incomplete: this project's input mode is not admitted for frozen capture.")),
        };
        let coverage = match frontend {
            Err(FrozenCheckError::Stopped(reason)) => return Err(reason),
            Err(FrozenCheckError::Deferred(FrozenStage::ParseAndLink)) => {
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
            Err(FrozenCheckError::Deferred(_)) => "Deep diagnostics incomplete: frozen frontend target not admitted.",
            // A registration rule may already return a load diagnostic.
            // Closed and fileless finding ownership is not yet qualified for
            // deep publication. The foundation owns existing load diagnostics.
            Ok(frontend) if frontend.analysis.is_none() => "Deep diagnostics incomplete: frozen frontend registration failed; no checked deep analysis or native proof checks.",
            Ok(_) => "Deep diagnostics incomplete: checked frozen frontend findings are not admitted for deep publication; MIR and native proof checks not run.",
        };
        Ok(incomplete_capture(coverage))
    }
}

fn incomplete_capture(message: &'static str) -> ValidationOutcome {
    ValidationOutcome {
        diagnostics: vec![],
        coverage: SourceCoverage::Partial(message),
    }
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
            let outcome = Validator.validate(snapshot, &work()).unwrap();
            assert!(outcome.diagnostics.is_empty());
            assert_eq!(outcome.coverage, SourceCoverage::Partial(expected));
        };
        let registered = "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run.";
        let changed = "Deep diagnostics incomplete: saved project inputs changed during capture or frontend registration.";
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
