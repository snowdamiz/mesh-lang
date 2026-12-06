//! Read-only source preparation for the language server.
//!
//! Only bounded declaration scans and the written law grammar are admitted
//! here. MIR lowering and mathematical checking do not yet have a cooperative
//! editor work contract, so they must not be started through this interface.

use mesh_diagnostics::SourceFile;
use mesh_lsp::{SourceValidator, SourceWork, ValidationOutcome};
use mesh_pkg::frontend::Analysis;

pub(crate) struct Validator;

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_MODULES: usize = 64;

impl SourceValidator for Validator {
    fn prepare(&self, analysis: &Analysis, work: &SourceWork) -> ValidationOutcome {
        if work.stopped() {
            return stopped();
        }
        // Bound the additional source scan, not the existing frontend. The
        // total number of declarations is bounded by the checked source bytes.
        let project = &analysis.project;
        let within_budget = project.module_sources.len() <= MAX_MODULES
            && project
                .module_sources
                .iter()
                .try_fold(0usize, |sum, source| {
                    sum.checked_add(source.len())
                        .filter(|&n| n <= MAX_SOURCE_BYTES)
                })
                .is_some();
        if work.stopped() {
            return stopped();
        }
        if !within_budget {
            return ValidationOutcome {
                diagnostics: vec![],
                incomplete: "Build preparation not checked: editor source budget. Native proof and MIR checks not run.",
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
        if work.stopped() {
            return stopped();
        }
        ValidationOutcome {
            diagnostics,
            incomplete: "Build declaration preparation checked. MIR, artifact entry and native proof diagnostics not run in editor.",
        }
    }

    fn law_syntax(&self, file: &SourceFile, work: &SourceWork) -> ValidationOutcome {
        if work.stopped() {
            return stopped();
        }
        if file.text().is_none_or(|text| text.len() > MAX_SOURCE_BYTES) {
            return ValidationOutcome {
                diagnostics: vec![],
                incomplete: "Law syntax not checked: editor source budget. Standalone native verification not run.",
            };
        }
        let diagnostics = crate::verify::law_syntax_diagnostics(file);
        if work.stopped() {
            return stopped();
        }
        ValidationOutcome {
            diagnostics,
            incomplete: "Written law syntax checked. Standalone law discovery, binding and native verification not run in editor.",
        }
    }
}

fn stopped() -> ValidationOutcome {
    ValidationOutcome {
        diagnostics: vec![],
        incomplete: "Additional source diagnostics incomplete: editor work stopped. Native verification and MIR checks not run.",
    }
}
