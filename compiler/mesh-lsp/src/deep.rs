//! One independently scheduled, cooperative diagnostic job per project.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mesh_common::work_control::{WorkControl, WorkStopped};
use tokio::sync::oneshot;
use tower_lsp::lsp_types::Url;

use crate::analysis::DocumentKind;
use crate::diagnostics::PublishedDiagnostic;
use crate::{SourceCoverage, ValidationOutcome};

const DEBOUNCE: Duration = Duration::from_millis(300);
const DEADLINE: Duration = Duration::from_millis(750);
const READY_CAPACITY: usize = 8;
// One allowance for overlay capture, ordinary saved inputs and read-set
// revalidation. This is not a mathematical checker limit; none is admitted.
const CAPTURE_ALLOWANCE: usize = 512 * 1024;

/// Immutable editor inputs captured at admission, not at enqueue time.
/// The saved path manifest scan identifies eligible dependency overlays;
/// closed input capture remains the validator's responsibility.
pub struct DeepSnapshot {
    pub root: PathBuf,
    pub generation: u64,
    pub dependency_roots: Vec<PathBuf>,
    pub dependency_roots_complete: bool,
    pub overlays: Vec<OpenSource>,
}

impl DeepSnapshot {
    pub(crate) fn normalize(&mut self) {
        self.overlays.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.uri.as_str().cmp(b.uri.as_str()))
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayScope {
    Root,
    PathDependency { package_root: PathBuf },
}

pub struct OpenSource {
    pub uri: Url,
    pub path: PathBuf,
    pub version: i32,
    pub text_generation: u64,
    pub kind: DocumentKind,
    pub scope: OverlayScope,
    pub text: Arc<str>,
}

/// The worker owns its frozen inputs and exposes only diagnostic output.
/// Implementations must cooperate with the one job control. Do not reload
/// project inputs, invoke commands, emit artifacts or start unchecked stages.
pub trait DeepValidator: Send + Sync {
    fn validate(
        &self,
        snapshot: &DeepSnapshot,
        work: &WorkControl<'_>,
    ) -> Result<ValidationOutcome, WorkStopped>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Intent {
    pub root: PathBuf,
    pub generation: u64,
}

pub(crate) struct DeepResult {
    pub diagnostics: HashMap<Url, Vec<PublishedDiagnostic>>,
    pub coverage: SourceCoverage,
    pub captured_overlays: Vec<(Url, u64)>,
    deadline: Option<Instant>,
}

impl DeepResult {
    pub fn incomplete(coverage: SourceCoverage) -> Self {
        Self {
            diagnostics: HashMap::new(),
            coverage,
            captured_overlays: Vec::new(),
            deadline: None,
        }
    }

    /// The publication lock can be contended after the worker sends a result.
    /// Never publish findings after the admitted job's absolute deadline.
    pub fn before_publication(self) -> Self {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            && !matches!(
                self.coverage,
                SourceCoverage::Cancelled
                    | SourceCoverage::DeadlineExpired(_)
                    | SourceCoverage::BudgetExceeded(_)
            )
        {
            Self {
                captured_overlays: self.captured_overlays,
                ..Self::stopped(WorkStopped::Deadline)
            }
        } else {
            self
        }
    }

    fn stopped(reason: WorkStopped) -> Self {
        Self::incomplete(match reason {
            WorkStopped::Cancelled => SourceCoverage::Cancelled,
            WorkStopped::Deadline => SourceCoverage::DeadlineExpired(
                "Deep diagnostics incomplete: editor deadline expired.",
            ),
            WorkStopped::Allowance => SourceCoverage::BudgetExceeded(
                "Deep diagnostics incomplete: editor work allowance exhausted.",
            ),
        })
    }
}

struct Queued {
    intent: Intent,
    ready_at: Instant,
    result: oneshot::Sender<DeepResult>,
}

struct Running {
    intent: Intent,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Queued>,
    running: Option<Running>,
    shutdown: bool,
}

impl State {
    fn invalidate(&mut self, root: &std::path::Path) {
        self.queue.retain(|job| job.intent.root != root);
        if let Some(running) = &self.running {
            if running.intent.root == root {
                running.cancelled.store(true, Ordering::Release);
            }
        }
    }

    fn next_ready(&mut self, now: Instant) -> Option<Queued> {
        // A debouncing project never prevents an unrelated ready one taking
        // its turn. Replacing a project moves it to the tail, not the front.
        let index = self.queue.iter().position(|job| job.ready_at <= now)?;
        self.queue.remove(index)
    }
}

type Shared = (Mutex<State>, Condvar);

/// Single joinable worker. At most eight waiting intents, no queued project
/// snapshots. The running job is cancelled rather than detached.
pub(crate) struct DeepScheduler {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
    debounce: Duration,
    capacity: usize,
}

impl DeepScheduler {
    pub fn new(
        run: impl Fn(&Intent, &WorkControl<'_>) -> Result<DeepResult, WorkStopped> + Send + 'static,
    ) -> Self {
        Self::with_policy(DEBOUNCE, READY_CAPACITY, run)
    }

    fn with_policy(
        debounce: Duration,
        capacity: usize,
        run: impl Fn(&Intent, &WorkControl<'_>) -> Result<DeepResult, WorkStopped> + Send + 'static,
    ) -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = shared.clone();
        let thread = thread::Builder::new()
            .name("mesh-lsp-deep".into())
            .spawn(move || worker_loop(&worker, run))
            .expect("start the project diagnostic worker");
        Self {
            shared,
            thread: Mutex::new(Some(thread)),
            debounce,
            capacity,
        }
    }

    /// Called in the same publication transaction as project invalidation.
    /// A full queue defers this generation explicitly; it never grows.
    pub fn submit(&self, intent: Intent) -> Option<oneshot::Receiver<DeepResult>> {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.invalidate(&intent.root);
        if state.shutdown || state.queue.len() >= self.capacity {
            return None;
        }
        let (result, receiver) = oneshot::channel();
        state.queue.push_back(Queued {
            intent,
            ready_at: Instant::now() + self.debounce,
            result,
        });
        wake.notify_one();
        Some(receiver)
    }

    pub fn invalidate(&self, root: &std::path::Path) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().invalidate(root);
        wake.notify_one();
    }

    pub fn shutdown(&self) {
        let (lock, wake) = &*self.shared;
        {
            let mut state = lock.lock().unwrap();
            state.shutdown = true;
            state.queue.clear();
            if let Some(running) = &state.running {
                running.cancelled.store(true, Ordering::Release);
            }
            wake.notify_one();
        }
        // Do not hold the queue or document locks while waiting for idle.
        if let Some(thread) = self.thread.lock().unwrap().take() {
            thread.join().expect("project diagnostic worker panicked");
        }
    }
}

impl Drop for DeepScheduler {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(
    shared: &Shared,
    run: impl Fn(&Intent, &WorkControl<'_>) -> Result<DeepResult, WorkStopped>,
) {
    let (lock, wake) = shared;
    loop {
        let (job, cancelled, started) = {
            let mut state = lock.lock().unwrap();
            loop {
                if state.shutdown {
                    return;
                }
                let now = Instant::now();
                if let Some(job) = state.next_ready(now) {
                    let cancelled = Arc::new(AtomicBool::new(false));
                    state.running = Some(Running {
                        intent: job.intent.clone(),
                        cancelled: cancelled.clone(),
                    });
                    break (job, cancelled, now);
                }
                state = if let Some(next) = state.queue.iter().map(|job| job.ready_at).min() {
                    wake.wait_timeout(state, next.saturating_duration_since(now))
                        .unwrap()
                        .0
                } else {
                    wake.wait(state).unwrap()
                };
            }
        };

        let work = WorkControl::editor(&cancelled, started + DEADLINE, CAPTURE_ALLOWANCE);
        let mut outcome = work
            .checkpoint()
            .and_then(|()| run(&job.intent, &work))
            .and_then(|result| work.checkpoint().map(|()| result))
            .unwrap_or_else(DeepResult::stopped);
        outcome.deadline = Some(started + DEADLINE);

        let mut state = lock.lock().unwrap();
        state.running = None;
        if !state.shutdown && !cancelled.load(Ordering::Acquire) {
            let _ = job.result.send(outcome);
        }
    }
}

/// Admit primary findings and edits only in exact open root overlays.
/// Related labels may refer to exact captured dependency overlays. Other
/// findings and ambiguous aliases remain explicitly incomplete.
pub(crate) fn validate_snapshot(
    snapshot: &DeepSnapshot,
    validator: &dyn DeepValidator,
    work: &WorkControl<'_>,
) -> Result<DeepResult, WorkStopped> {
    use mesh_diagnostics::SourceFile;

    let captured_overlays: Vec<_> = snapshot
        .overlays
        .iter()
        .map(|source| (source.uri.clone(), source.text_generation))
        .collect();
    let incomplete = |coverage| DeepResult {
        captured_overlays: captured_overlays.clone(),
        ..DeepResult::incomplete(coverage)
    };
    let mut paths = HashMap::new();
    for source in &snapshot.overlays {
        work.charge(1)?;
        if paths.insert(source.path.as_path(), source).is_some() {
            return Ok(incomplete(SourceCoverage::Partial(
                "Deep diagnostics incomplete: open source aliases need a frozen project read view.",
            )));
        }
    }
    let outcome = validator.validate(snapshot, work)?;
    // Never map stopped findings to the current editor text.
    work.checkpoint()?;
    if matches!(
        outcome.coverage,
        SourceCoverage::Cancelled
            | SourceCoverage::DeadlineExpired(_)
            | SourceCoverage::BudgetExceeded(_)
    ) {
        return Ok(incomplete(outcome.coverage));
    }
    let mut diagnostics = HashMap::<Url, Vec<PublishedDiagnostic>>::new();
    let exact = |file: &SourceFile, root_only: bool| {
        paths.get(file.path()).is_some_and(|source| {
            (!root_only || source.scope == OverlayScope::Root)
                && file.text() == Some(source.text.as_ref())
        })
    };
    let uri_for = |path: &std::path::Path| paths.get(path).map(|source| source.uri.clone());
    for diagnostic in outcome.diagnostics {
        work.charge(1)?;
        let Some(file) = diagnostic.file().filter(|file| exact(file, true)) else {
            return Ok(incomplete(SourceCoverage::Partial(
                "Deep diagnostics incomplete: findings require an exact open root source.",
            )));
        };
        if diagnostic
            .labels()
            .iter()
            .filter_map(|label| label.file())
            .any(|file| !exact(file, false))
            || diagnostic
                .edits()
                .iter()
                .filter_map(|edit| edit.file())
                .any(|file| !exact(file, true))
        {
            return Ok(incomplete(SourceCoverage::Partial(
                "Deep diagnostics incomplete: related sources must be exact open overlays and edits must target open root sources.",
            )));
        }
        for (uri, ds) in crate::diagnostics::by_uri(&[diagnostic.clone()], file, &uri_for) {
            diagnostics.entry(uri).or_default().extend(ds);
        }
    }
    Ok(DeepResult {
        diagnostics,
        coverage: outcome.coverage,
        captured_overlays,
        deadline: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn intent(root: &str, generation: u64) -> Intent {
        Intent {
            root: PathBuf::from(root),
            generation,
        }
    }

    fn partial() -> DeepResult {
        DeepResult::incomplete(SourceCoverage::Partial("fake diagnostic phase"))
    }

    #[test]
    fn validate_snapshot_enforces_root_primary_allows_dep_related_and_defers_closed_or_dep_primary()
    {
        use mesh_common::span::Span;
        use mesh_diagnostics::{Applicability, Code, Diagnostic, SourceFile};
        use tower_lsp::lsp_types::{Position, Range};

        struct Findings(Vec<Diagnostic>);
        impl DeepValidator for Findings {
            fn validate(
                &self,
                _: &DeepSnapshot,
                _: &WorkControl<'_>,
            ) -> Result<ValidationOutcome, WorkStopped> {
                Ok(ValidationOutcome {
                    diagnostics: self.0.clone(),
                    coverage: SourceCoverage::Partial("fake diagnostic-only phase"),
                })
            }
        }
        // Ordinary source with a non-BMP character preceding both labels.
        let text = "fn name() do \"😀\" end\n";
        let base = std::env::temp_dir();
        let app_root = base.join("app");
        let dep_root = base.join("dep");
        let mut snapshot = DeepSnapshot {
            root: app_root.clone(),
            generation: 1,
            dependency_roots: vec![dep_root.clone()],
            dependency_roots_complete: true,
            overlays: [
                (app_root.join("main.mpl"), OverlayScope::Root, 1),
                (
                    dep_root.join("helper.mpl"),
                    OverlayScope::PathDependency {
                        package_root: dep_root.clone(),
                    },
                    2,
                ),
            ]
            .into_iter()
            .map(|(path, scope, text_generation)| OpenSource {
                uri: Url::from_file_path(&path).unwrap(),
                path,
                version: 1,
                text_generation,
                kind: DocumentKind::Mesh,
                scope,
                text: Arc::from(text),
            })
            .collect(),
        };
        let root = SourceFile::new(&snapshot.overlays[0].path, text);
        let dep = SourceFile::new(&snapshot.overlays[1].path, text);
        let closed = SourceFile::new(dep_root.join("closed.mpl"), text);
        let span = Span::new(14, 18); // emoji: four bytes, two UTF-16 units
        let root_finding = || {
            Diagnostic::in_file(Code::ExportSymbolCollision, &root, "root finding").at(span, "root")
        };
        let run = |snapshot: &DeepSnapshot, findings| {
            let cancelled = AtomicBool::new(false);
            let work =
                WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(3), 4096);
            validate_snapshot(snapshot, &Findings(findings), &work).unwrap()
        };
        let accepted = run(
            &snapshot,
            vec![root_finding().with_label_in(&dep, span, "dependency")],
        );
        assert_eq!(
            accepted.coverage,
            SourceCoverage::Partial("fake diagnostic-only phase")
        );
        assert_eq!(
            accepted.captured_overlays,
            snapshot
                .overlays
                .iter()
                .map(|source| (source.uri.clone(), source.text_generation))
                .collect::<Vec<_>>()
        );
        assert_eq!(accepted.diagnostics.len(), 1);
        let diagnostic = &accepted.diagnostics[&snapshot.overlays[0].uri][0].lsp;
        let range = Range::new(Position::new(0, 14), Position::new(0, 16));
        assert_eq!(diagnostic.range, range);
        let related = &diagnostic.related_information.as_ref().unwrap()[0];
        assert_eq!(related.location.uri, snapshot.overlays[1].uri);
        assert_eq!(related.location.range, range);

        for finding in [
            Diagnostic::in_file(Code::ExportSymbolCollision, &dep, "dependency primary"),
            Diagnostic::in_file(Code::ExportSymbolCollision, &closed, "closed primary"),
            Diagnostic::new(Code::ExportSymbolCollision, "fileless"),
            root_finding().with_label_in(&closed, span, "closed related"),
            root_finding().with_edit_in(&dep, span, "x", Applicability::MachineApplicable),
            root_finding().with_edit_in(&closed, span, "x", Applicability::MachineApplicable),
            root_finding().with_label_in(
                &SourceFile::new(dep.path(), "fn name() do nil end\n"),
                span,
                "different text",
            ),
        ] {
            let result = run(&snapshot, vec![root_finding(), finding]);
            assert!(
                matches!(result.coverage, SourceCoverage::Partial(message) if message != "fake diagnostic-only phase")
            );
            assert!(result.diagnostics.is_empty());
            assert_eq!(result.captured_overlays, accepted.captured_overlays);
        }

        let mut alias_uri = Url::from_file_path(dep.path()).unwrap();
        alias_uri.set_query(Some("editor=2"));
        snapshot.overlays.push(OpenSource {
            uri: alias_uri,
            path: dep.path().to_path_buf(),
            version: 1,
            text_generation: 3,
            kind: DocumentKind::Mesh,
            scope: OverlayScope::PathDependency {
                package_root: dep_root,
            },
            text: Arc::from(text),
        });
        snapshot.normalize();
        let alias = run(&snapshot, vec![root_finding()]);
        assert!(
            matches!(alias.coverage, SourceCoverage::Partial(message) if message.contains("aliases"))
        );
        assert!(alias.diagnostics.is_empty());
    }

    #[test]
    fn a_completed_job_past_its_publication_deadline_reports_incomplete() {
        let mut result = partial();
        result.deadline = Some(Instant::now());
        let late = result.before_publication();
        assert!(matches!(late.coverage, SourceCoverage::DeadlineExpired(_)));
        assert!(late.diagnostics.is_empty());
    }

    #[test]
    fn quiet_ready_project_bypasses_debouncing_project() {
        let now = Instant::now();
        let mut state = State::default();
        for (root, ready_at) in [("a", now + DEBOUNCE), ("b", now)] {
            state.queue.push_back(Queued {
                intent: intent(root, 1),
                ready_at,
                result: oneshot::channel().0,
            });
        }
        assert_eq!(state.next_ready(now).unwrap().intent, intent("b", 1));
        assert!(state.next_ready(now).is_none());
        assert_eq!(
            state.next_ready(now + DEBOUNCE).unwrap().intent,
            intent("a", 1)
        );
    }

    #[test]
    fn actual_worker_cancels_running_coalesces_latest_rotates_and_joins() {
        let (started, starts) = mpsc::channel();
        let (finished, finishes) = mpsc::channel();
        let worker = DeepScheduler::with_policy(Duration::ZERO, 2, move |job, work| {
            let (release, barrier) = mpsc::channel();
            started.send((job.clone(), release)).unwrap();
            // A test-only barrier at an ordinary cooperative checkpoint.
            let result = loop {
                if let Err(reason) = work.checkpoint() {
                    break Err(reason);
                }
                match barrier.recv_timeout(Duration::from_millis(2)) {
                    Ok(()) => break work.checkpoint(),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break work.checkpoint(),
                }
            };
            finished.send((job.clone(), result)).unwrap();
            result.map(|()| partial())
        });
        let take = || starts.recv_timeout(Duration::from_secs(3)).unwrap();
        let first = worker.submit(intent("a", 1)).unwrap();
        let (job, _first_gate) = take();
        assert_eq!(job, intent("a", 1));

        // Queue the quiet project before cancelling A. Regardless of when
        // A acknowledges cancellation, B takes the next turn.
        let quiet = worker.submit(intent("b", 2)).unwrap();
        let replacement = worker.submit(intent("a", 3));
        let (ended, stopped) = finishes.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(ended, intent("a", 1));
        assert_eq!(stopped, Err(WorkStopped::Cancelled));
        assert!(first.blocking_recv().is_err());
        let (job, release) = take();
        assert_eq!(job, intent("b", 2));
        release.send(()).unwrap();
        assert_eq!(quiet.blocking_recv().unwrap().coverage, partial().coverage);
        assert_eq!(
            finishes.recv_timeout(Duration::from_secs(3)).unwrap(),
            (job, Ok(()))
        );
        let replacement = replacement.expect("one quiet project and one latest intent fit");
        let (job, _gate) = take();
        assert_eq!(job, intent("a", 3));
        worker.shutdown();
        assert_eq!(
            finishes.recv_timeout(Duration::from_secs(3)).unwrap(),
            (job, Err(WorkStopped::Cancelled))
        );
        assert!(replacement.blocking_recv().is_err());
        assert!(worker.thread.lock().unwrap().is_none());
        assert!(worker.shared.0.lock().unwrap().running.is_none());
    }

    #[test]
    fn bounded_queue_replaces_only_the_same_project() {
        let worker = DeepScheduler::with_policy(Duration::from_secs(60), 2, |_, _| {
            unreachable!("all intents remain in their quiet interval")
        });
        let old = worker.submit(intent("a", 1)).unwrap();
        let b = worker.submit(intent("b", 2)).unwrap();
        let a = worker.submit(intent("a", 3)).unwrap();
        assert!(old.blocking_recv().is_err());
        assert!(worker.submit(intent("c", 4)).is_none());
        {
            let state = worker.shared.0.lock().unwrap();
            assert_eq!(
                state
                    .queue
                    .iter()
                    .map(|job| &job.intent)
                    .collect::<Vec<_>>(),
                [&intent("b", 2), &intent("a", 3)]
            );
        }
        worker.invalidate(std::path::Path::new("b"));
        assert!(b.blocking_recv().is_err());
        worker.shutdown();
        assert!(a.blocking_recv().is_err());
    }
}
