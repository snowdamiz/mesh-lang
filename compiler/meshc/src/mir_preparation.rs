//! The read-only, post-lowering part of artifact preparation. No frontend
//! loading, proof selection, LLVM emission or handler preparation lives here.

use std::path::Path;

use mesh_codegen::{mir::MirModule, DeclaredHandlerPlanEntry, LibraryExport};
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{Code, Diagnostic, SourceFile};
use mesh_pkg::manifest::ClusteredExecutionMetadata;

use crate::BuildArtifact;

#[derive(Debug)]
pub(crate) enum PreparationError {
    Stopped(WorkStopped),
    Diagnostic(Diagnostic),
}

impl From<WorkStopped> for PreparationError {
    fn from(stopped: WorkStopped) -> Self {
        Self::Stopped(stopped)
    }
}

impl PreparationError {
    pub(crate) fn into_cli_diagnostic(self) -> Diagnostic {
        match self {
            Self::Diagnostic(diagnostic) => diagnostic,
            Self::Stopped(reason) => unreachable!("CLI work cannot stop: {reason}"),
        }
    }
}

/// Ordinary CLI reachability roots, gathered with the same work control
/// used by the merge and pruning pass. The caller supplies already-lowered MIR.
pub(crate) fn merge(
    modules: Vec<MirModule>,
    entry_module_idx: usize,
    clustered_execution_plan: &[ClusteredExecutionMetadata],
    clustered_route_handler_plan: &[DeclaredHandlerPlanEntry],
    library_exports: &[LibraryExport],
    work: &WorkControl<'_>,
) -> Result<MirModule, WorkStopped> {
    work.checkpoint()?;
    let mut roots = Vec::new();
    for symbol in clustered_execution_plan
        .iter()
        .map(|entry| &entry.executable_symbol)
        .chain(
            clustered_route_handler_plan
                .iter()
                .map(|entry| &entry.executable_symbol),
        )
        .chain(library_exports.iter().map(|export| &export.function))
    {
        work.charge(1)?;
        roots.push(symbol.clone());
    }
    mesh_codegen::merge_mir_modules_with_work(modules, entry_module_idx, &roots, work)
}

/// Check the artifact-specific B0302 requirement on prepared MIR, using the
/// ordinary diagnostic for the intended artifact. A stop is not a diagnostic.
pub(crate) fn check_artifact_entry(
    artifact: BuildArtifact,
    mir: &MirModule,
    entry_relative_path: &Path,
    exports: &[LibraryExport],
    files: &[SourceFile],
    work: &WorkControl<'_>,
) -> Result<(), PreparationError> {
    work.charge(1)?;
    let result = match artifact {
        BuildArtifact::Executable if mir.entry_function.is_none() => {
            let message = format!(
                "{} has no `fn main()`: an executable starts there",
                entry_relative_path.display()
            );
            let mut entry = None;
            for file in files {
                work.charge(1)?;
                if file.path().ends_with(entry_relative_path) {
                    entry = Some(file);
                    break;
                }
            }
            let error = match entry {
                Some(file) => Diagnostic::in_file(Code::ArtifactEntryMissing, file, message),
                None => Diagnostic::new(Code::ArtifactEntryMissing, message),
            };
            Err(error.with_repair(
                "Define `fn main()` in the entrypoint, or build a library with `--artifact staticlib` or `--artifact cdylib` from `@export` functions.",
            ))
        }
        BuildArtifact::Executable => Ok(()),
        BuildArtifact::Staticlib | BuildArtifact::Cdylib => {
            mesh_codegen::require_library_exports(exports)
        }
    };
    work.checkpoint()?;
    result.map_err(PreparationError::Diagnostic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Barrier,
    };
    use std::time::{Duration, Instant};

    const ALLOWANCE: usize = 100_000;
    const ENTRY: &str = "fn helper() -> Int = 1\n";
    const PROGRAM: &str =
        "fn helper() -> Int = 1\nfn unused() -> Int = 2\nfn main() do\n  helper()\nend\n";

    // Only test setup performs ordinary lowering. It is not part of the
    // controlled operation under test or exposed as editor-capable.
    fn lower(source: &str) -> MirModule {
        let parse = mesh_parser::parse(source);
        let checked = mesh_typeck::check(&parse);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        mesh_codegen::lower_module_to_mir_raw(
            &parse,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
            &[],
        )
        .unwrap()
    }

    #[test]
    fn cooperative_merge_and_artifact_entry_share_one_allowance() {
        let program = lower(PROGRAM);
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        let work = WorkControl::editor(&cancelled, deadline, ALLOWANCE);
        let merged = merge(vec![program.clone()], 0, &[], &[], &[], &work).unwrap();
        let names: Vec<_> = merged.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"helper"), "{names:?}");
        assert!(names.contains(&"mesh_main"), "{names:?}");
        assert!(!names.contains(&"unused"), "{names:?}");
        let cost = ALLOWANCE - work.remaining_allowance().unwrap();
        assert!(cost > 1);
        check_artifact_entry(
            BuildArtifact::Executable,
            &merged,
            Path::new("main.mpl"),
            &[],
            &[],
            &work,
        )
        .unwrap();

        let work = WorkControl::editor(&cancelled, deadline, cost - 1);
        assert!(matches!(
            merge(vec![program.clone()], 0, &[], &[], &[], &work),
            Err(WorkStopped::Allowance)
        ));

        let work = WorkControl::editor(&cancelled, deadline, cost);
        let merged = merge(vec![program], 0, &[], &[], &[], &work).unwrap();
        assert!(matches!(
            check_artifact_entry(
                BuildArtifact::Executable,
                &merged,
                Path::new("main.mpl"),
                &[],
                &[],
                &work
            ),
            Err(PreparationError::Stopped(WorkStopped::Allowance))
        ));
    }

    #[test]
    fn cooperative_entry_diagnostic_preserves_source_and_intent() {
        let mir = lower(ENTRY);
        let files = [
            SourceFile::new("project/helper.mpl", "fn another() -> Int = 2"),
            SourceFile::new("project/src/entry.mpl", ENTRY),
        ];
        let entry = Path::new("src/entry.mpl");
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);

        let work = WorkControl::editor(&cancelled, deadline, 2);
        assert!(matches!(
            check_artifact_entry(BuildArtifact::Executable, &mir, entry, &[], &files, &work),
            Err(PreparationError::Stopped(WorkStopped::Allowance))
        ));
        let work = WorkControl::editor(&cancelled, deadline, ALLOWANCE);
        let Err(PreparationError::Diagnostic(diagnostic)) =
            check_artifact_entry(BuildArtifact::Executable, &mir, entry, &[], &files, &work)
        else {
            panic!("expected the ordinary missing-entry diagnostic");
        };
        assert_eq!(diagnostic.code(), Code::ArtifactEntryMissing);
        assert_eq!(
            diagnostic.message(),
            "src/entry.mpl has no `fn main()`: an executable starts there"
        );
        assert_eq!(diagnostic.file().unwrap().path(), files[1].path());
        assert_eq!(diagnostic.file().unwrap().text(), Some(ENTRY));
        assert!(diagnostic.repair().contains("Define `fn main()`"));

        // Library input is a normal exported function, not an executable.
        let source = "@export(\"echo_bytes\")\npub fn echo(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n";
        let parsed = mesh_parser::parse(source);
        let exports =
            crate::collect_library_exports(&[parsed], &[SourceFile::new("entry.mpl", source)])
                .unwrap();
        let library = lower(source);
        let library = merge(vec![library], 0, &[], &[], &exports, &work).unwrap();
        assert!(library.entry_function.is_none());
        assert!(library.functions.iter().any(|f| f.name == "echo"));
        for artifact in [BuildArtifact::Staticlib, BuildArtifact::Cdylib] {
            let Err(PreparationError::Diagnostic(diagnostic)) =
                check_artifact_entry(artifact, &mir, entry, &[], &files, &work)
            else {
                panic!("expected library export diagnostic");
            };
            assert_eq!(diagnostic.code(), Code::ArtifactEntryMissing);
            assert_eq!(
                diagnostic.message(),
                "library artifacts require at least one `@export` function"
            );
            assert!(diagnostic.file().is_none());
            check_artifact_entry(artifact, &library, entry, &exports, &[], &work).unwrap();
        }
    }

    #[test]
    fn cooperative_project_merge_preserves_imported_callback_and_source_identity() {
        use mesh_codegen::mir::{MirExpr, MirSourceId, SpawnPlacement};
        use mesh_pkg::frontend::{self, CheckOptions, Target};

        let fixture = tempfile::tempdir().unwrap();
        let worker_source = "actor worker() do
  0
  terminate do
    println(\"worker stopped\")
  end
end
";
        let entry_source = "from Workers import worker
fn main() do
  spawn grouped(worker)
end
";
        std::fs::write(fixture.path().join("workers.mpl"), worker_source).unwrap();
        std::fs::write(fixture.path().join("main.mpl"), entry_source).unwrap();
        let checked = frontend::check(
            Target::Project {
                root: fixture.path(),
            },
            &CheckOptions::cli(),
        );
        assert!(!checked.has_errors(), "{:?}", checked.diagnostics);
        let mut analysis = checked.analysis.unwrap();
        let project = &analysis.project;
        let files = &analysis.files;
        let entry_idx = project
            .compilation_order
            .iter()
            .position(|id| project.graph.get(*id).is_entry)
            .unwrap();
        let source_id = |parse: &mesh_parser::Parse| {
            project
                .module_parses
                .iter()
                .position(|candidate| std::ptr::eq(candidate, parse))
                .map(MirSourceId)
        };
        let mut reporter = mesh_diagnostics::Reporter::stderr(mesh_diagnostics::Format::Json);
        let modules = crate::lower_checked_modules(
            project,
            &mut analysis.checked,
            source_id,
            files,
            None,
            &mut reporter,
        )
        .unwrap();

        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            ALLOWANCE,
        );
        let merged = merge(modules, entry_idx, &[], &[], &[], &work).unwrap();
        let main = merged
            .functions
            .iter()
            .find(|f| f.name == "mesh_main")
            .unwrap();
        let (callback, location) = main
            .body
            .descendants()
            .into_iter()
            .find_map(|expr| match expr {
                MirExpr::ActorSpawn {
                    placement: SpawnPlacement::Grouped,
                    terminate_callback: Some(callback),
                    source_span,
                    ..
                } => Some((callback.var_name().unwrap(), source_span.unwrap())),
                _ => None,
            })
            .expect("merged imported grouped spawn has its callback");
        assert!(merged
            .actors
            .iter()
            .any(|actor| actor.terminate.as_deref() == Some(callback)));
        assert!(merged
            .functions
            .iter()
            .any(|function| function.name == callback));
        assert!(files[location.file.0].path().ends_with("main.mpl"));
        assert_eq!(files[location.file.0].text(), Some(entry_source));
        check_artifact_entry(
            BuildArtifact::Executable,
            &merged,
            analysis.entry.as_ref().unwrap(),
            &[],
            files,
            &work,
        )
        .unwrap();
    }

    #[test]
    fn cooperative_barrier_cancels_before_entry_diagnostic() {
        let program = lower(ENTRY);
        let cancelled = AtomicBool::new(false);
        let arrived = Barrier::new(2);
        let resume = Barrier::new(2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let work = WorkControl::editor(
                    &cancelled,
                    Instant::now() + Duration::from_secs(60),
                    ALLOWANCE,
                );
                let result = merge(vec![program], 0, &[], &[], &[], &work);
                arrived.wait();
                resume.wait();
                check_artifact_entry(
                    BuildArtifact::Executable,
                    &result.unwrap(),
                    Path::new("main.mpl"),
                    &[],
                    &[],
                    &work,
                )
            });
            arrived.wait();
            cancelled.store(true, Ordering::Release);
            resume.wait();
            assert!(matches!(
                worker.join().unwrap(),
                Err(PreparationError::Stopped(WorkStopped::Cancelled))
            ));
        });
        let work = WorkControl::editor(&cancelled, Instant::now(), ALLOWANCE);
        cancelled.store(false, Ordering::Release);
        assert!(matches!(
            merge(vec![lower(ENTRY)], 0, &[], &[], &[], &work),
            Err(WorkStopped::Deadline)
        ));
    }
}
