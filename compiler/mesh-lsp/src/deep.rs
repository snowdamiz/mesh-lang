//! One independently scheduled, cooperative diagnostic job per project.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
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
use crate::SourceCoverage;
use mesh_common::span::Span;
use mesh_diagnostics::{Diagnostic, SourceFile};

const DEBOUNCE: Duration = Duration::from_millis(300);
const DEADLINE: Duration = Duration::from_millis(750);
const READY_CAPACITY: usize = 8;
// One allowance for overlay capture, ordinary saved inputs and read-set
// revalidation. This is not a mathematical checker limit; isolated native
// diagnostics use the existing checker limits and this same job lifetime.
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

/// Independently owned diagnostic phase, ordered for deterministic publication.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeepPhase {
    PrepareProject,
    PrepareTest(PathBuf),
    StandaloneNativeVerify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedSourceOrigin {
    Overlay,
    SavedDisk,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedSource {
    pub path: PathBuf,
    pub scope: OverlayScope,
    pub origin: CapturedSourceOrigin,
    pub text: Arc<str>,
}

/// Root manifest anchor for fileless diagnostics, never an arbitrary focus file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectAnchor {
    Manifest { path: PathBuf, text: Arc<str> },
    UnreadManifest { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepReadSet {
    pub project_anchor: Option<ProjectAnchor>,
    pub sources: Vec<CapturedSource>,
    /// Whether post-computation revalidation of the captured inputs succeeded.
    pub revalidated: bool,
}

#[derive(Clone, Debug)]
pub struct DeepPhaseOutcome {
    pub phase: DeepPhase,
    pub diagnostics: Vec<Diagnostic>,
    /// Later diagnostic-only findings in the same phase. If this group cannot
    /// be mapped, retain the already mapped original group with partial coverage.
    pub continuation: Vec<Diagnostic>,
    pub coverage: SourceCoverage,
}

#[derive(Clone, Debug)]
pub struct DeepValidation {
    pub read_set: Option<DeepReadSet>,
    pub phases: Vec<DeepPhaseOutcome>,
    pub coverage: SourceCoverage,
}

impl DeepValidation {
    pub fn incomplete(coverage: SourceCoverage) -> Self {
        Self {
            read_set: None,
            phases: Vec::new(),
            coverage,
        }
    }
}

/// The worker owns its frozen inputs and exposes only diagnostic output.
/// Implementations must cooperate with the one job control. Do not reload
/// project inputs, invoke commands, emit artifacts or start unchecked stages.
pub trait DeepValidator: Send + Sync {
    fn validate(
        &self,
        snapshot: &DeepSnapshot,
        work: &WorkControl<'_>,
    ) -> Result<DeepValidation, WorkStopped>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Intent {
    pub root: PathBuf,
    pub generation: u64,
}

#[derive(Default)]
pub(crate) struct DeepPhaseDiagnostics {
    pub coverage: Option<SourceCoverage>,
    pub by_uri: BTreeMap<Url, Vec<PublishedDiagnostic>>,
}

pub(crate) struct DeepResult {
    pub phases: BTreeMap<DeepPhase, DeepPhaseDiagnostics>,
    pub open_primary_uris: BTreeSet<Url>,
    pub closed_targets: BTreeMap<Url, PathBuf>,
    pub coverage: SourceCoverage,
    pub captured_overlays: Vec<(Url, u64)>,
    deadline: Option<Instant>,
}

impl DeepResult {
    pub fn incomplete(coverage: SourceCoverage) -> Self {
        Self {
            phases: BTreeMap::new(),
            open_primary_uris: BTreeSet::new(),
            closed_targets: BTreeMap::new(),
            coverage,
            captured_overlays: Vec::new(),
            deadline: None,
        }
    }

    /// The publication lock can be contended after the worker sends a result.
    /// Never publish findings after the admitted job's absolute deadline.
    pub fn before_publication(mut self) -> Self {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.phases.clear();
            self.open_primary_uris.clear();
            self.closed_targets.clear();
            if !matches!(
                self.coverage,
                SourceCoverage::Cancelled
                    | SourceCoverage::DeadlineExpired(_)
                    | SourceCoverage::BudgetExceeded(_)
            ) {
                self.coverage = Self::stopped(WorkStopped::Deadline).coverage;
            }
        }
        self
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

fn nearest_package<'a>(snapshot: &'a DeepSnapshot, path: &Path) -> Option<&'a Path> {
    std::iter::once(snapshot.root.as_path())
        .chain(snapshot.dependency_roots.iter().map(PathBuf::as_path))
        .filter(|root| path != *root && path.starts_with(root))
        .max_by_key(|root| root.components().count())
}

const DEP_PRIMARY: &str =
    "Deep diagnostics incomplete: dependency-primary findings are not yet admitted for cross-project publication.";
const DIRTY_OPEN: &str =
    "Deep diagnostics incomplete: open buffer differs from captured saved input.";
const EXACT_SOURCE: &str = "Deep diagnostics incomplete: findings require exact captured sources.";
const CLOSED_SOURCE: &str =
    "Deep diagnostics incomplete: closed sources require a revalidated read set.";
const EDIT_SOURCE: &str = "Deep diagnostics incomplete: edits must target exact open root sources.";
const ANCHOR: &str =
    "Deep diagnostics incomplete: fileless findings require a captured root manifest anchor.";
const SPAN: &str = "Deep diagnostics incomplete: findings require valid source spans.";

struct ReadView<'a, 'w> {
    work: &'a WorkControl<'w>,
    open: HashMap<&'a Path, &'a OpenSource>,
    sources: HashMap<&'a Path, (&'a OverlayScope, &'a str)>,
    anchor: Option<&'a ProjectAnchor>,
    revalidated: bool,
}

#[derive(Default)]
struct PhaseTargets {
    open_primaries: BTreeSet<Url>,
    closed: BTreeMap<Url, PathBuf>,
}

enum MappingError {
    Unpublishable(&'static str),
    Stopped(WorkStopped),
}

impl From<&'static str> for MappingError {
    fn from(message: &'static str) -> Self {
        Self::Unpublishable(message)
    }
}

impl From<WorkStopped> for MappingError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

fn same_text(
    work: &WorkControl<'_>,
    left: Option<&str>,
    right: Option<&str>,
) -> Result<bool, WorkStopped> {
    work.charge(1)?;
    match (left, right) {
        (None, None) => Ok(true),
        (Some(left), Some(right)) if left.len() == right.len() => {
            for (left, right) in left
                .as_bytes()
                .chunks(4096)
                .zip(right.as_bytes().chunks(4096))
            {
                work.charge(left.len())?;
                let equal = left == right;
                work.checkpoint()?;
                if !equal {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

impl ReadView<'_, '_> {
    fn target(
        &self,
        path: &Path,
        text: Option<&str>,
        targets: &mut PhaseTargets,
        primary: bool,
    ) -> Result<(), MappingError> {
        self.work.charge(1)?;
        if let Some(open) = self.open.get(path) {
            if !same_text(self.work, text, Some(open.text.as_ref()))? {
                return Err(DIRTY_OPEN.into());
            }
            if primary {
                targets.open_primaries.insert(open.uri.clone());
            }
            Ok(())
        } else {
            if !self.revalidated {
                return Err(CLOSED_SOURCE.into());
            }
            let uri = Url::from_file_path(path).map_err(|_| EXACT_SOURCE)?;
            targets.closed.insert(uri, path.to_path_buf());
            Ok(())
        }
    }

    fn source(
        &self,
        file: &SourceFile,
        targets: &mut PhaseTargets,
        primary: bool,
        edit: bool,
    ) -> Result<(), MappingError> {
        self.work.charge(1)?;
        let (scope, text) = self.sources.get(file.path()).ok_or(EXACT_SOURCE)?;
        if primary && **scope != OverlayScope::Root {
            return Err(DEP_PRIMARY.into());
        }
        if edit && (**scope != OverlayScope::Root || !self.open.contains_key(file.path())) {
            return Err(EDIT_SOURCE.into());
        }
        if !same_text(self.work, file.text(), Some(*text))?
            || self
                .open
                .get(file.path())
                .is_some_and(|open| &open.scope != *scope)
        {
            return Err(EXACT_SOURCE.into());
        }
        self.target(file.path(), Some(text), targets, primary)?;
        Ok(())
    }

    fn map(
        &self,
        diagnostic: &Diagnostic,
        targets: &mut PhaseTargets,
    ) -> Result<HashMap<Url, Vec<PublishedDiagnostic>>, MappingError> {
        let valid_span = |file: &SourceFile, span: Span| {
            span.start <= span.end
                && file
                    .text()
                    .is_some_and(|text| span.end as usize <= text.len())
        };
        if diagnostic.span().is_none() && diagnostic.line().is_some() {
            return Err(SPAN.into());
        }
        let anchor = if let Some(file) = diagnostic.file() {
            self.source(file, targets, true, false)?;
            if diagnostic
                .span()
                .is_some_and(|span| !valid_span(file, span))
            {
                return Err(SPAN.into());
            }
            file.clone()
        } else {
            if !self.revalidated || diagnostic.span().is_some() {
                return Err(ANCHOR.into());
            }
            let file = match self.anchor.ok_or(ANCHOR)? {
                ProjectAnchor::Manifest { path, text } => SourceFile::new(path, text.clone()),
                ProjectAnchor::UnreadManifest { path } => SourceFile::unread(path),
            };
            self.target(file.path(), file.text(), targets, true)?;
            // The manifest identifies a fileless project finding, not a source
            // location. Match the foundation's zero-width project anchor even
            // when the manifest text was captured and revalidated.
            SourceFile::unread(file.path())
        };
        for label in diagnostic.labels() {
            self.work.charge(1)?;
            let file = label.file().or_else(|| diagnostic.file()).ok_or(ANCHOR)?;
            self.source(file, targets, false, false)?;
            if !valid_span(file, label.span()) {
                return Err(SPAN.into());
            }
        }
        for edit in diagnostic.edits() {
            self.work.charge(1)?;
            let file = edit.file().or_else(|| diagnostic.file()).ok_or(ANCHOR)?;
            self.source(file, targets, false, true)?;
            let span = edit.span();
            if file
                .text()
                .and_then(|text| text.get(span.start as usize..span.end as usize))
                .is_none()
            {
                return Err(SPAN.into());
            }
        }
        // All referenced paths have already been checked against the read view.
        let uri_for = |path: &Path| {
            self.open
                .get(path)
                .map(|source| source.uri.clone())
                .or_else(|| Url::from_file_path(path).ok())
        };
        Ok(crate::diagnostics::by_uri_with_work(
            std::slice::from_ref(diagnostic),
            &anchor,
            &uri_for,
            self.work,
        )?)
    }
}

/// Each group retains its own targets until every finding can be mapped.
/// No extra ledger or publication phase is created for a continuation.
fn map_group(
    view: &ReadView<'_, '_>,
    diagnostics: &[Diagnostic],
) -> Result<(BTreeMap<Url, Vec<PublishedDiagnostic>>, PhaseTargets), MappingError> {
    let mut mapped = BTreeMap::new();
    let mut targets = PhaseTargets::default();
    for diagnostic in diagnostics {
        view.work.charge(1)?;
        merge_group(&mut mapped, view.map(diagnostic, &mut targets)?, view.work)?;
    }
    Ok((mapped, targets))
}

fn merge_group(
    mapped: &mut BTreeMap<Url, Vec<PublishedDiagnostic>>,
    group: impl IntoIterator<Item = (Url, Vec<PublishedDiagnostic>)>,
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    for (uri, diagnostics) in group {
        let existing = mapped.entry(uri).or_default();
        for diagnostic in diagnostics {
            work.charge(1)?;
            let mut duplicate = false;
            for prior in existing.iter() {
                work.charge(1)?;
                if prior.lsp == diagnostic.lsp {
                    duplicate = true;
                    break;
                }
            }
            if !duplicate {
                existing.push(diagnostic);
            }
        }
    }
    Ok(())
}

/// Validate the owned read view once, then admit each phase independently.
/// No capture or filesystem reads occur while mapping diagnostic locations.
pub(crate) fn validate_snapshot(
    snapshot: &DeepSnapshot,
    validator: &dyn DeepValidator,
    work: &WorkControl<'_>,
) -> Result<DeepResult, WorkStopped> {
    let captured_overlays: Vec<_> = snapshot
        .overlays
        .iter()
        .map(|source| (source.uri.clone(), source.text_generation))
        .collect();
    let incomplete = |coverage| DeepResult {
        captured_overlays: captured_overlays.clone(),
        ..DeepResult::incomplete(coverage)
    };
    let invalid = |message| incomplete(SourceCoverage::Partial(message));
    let mut open = HashMap::new();
    for source in &snapshot.overlays {
        work.charge(1)?;
        if open.insert(source.path.as_path(), source).is_some() {
            return Ok(invalid(
                "Deep diagnostics incomplete: open source aliases need a frozen project read view.",
            ));
        }
    }
    let deps: BTreeSet<_> = snapshot.dependency_roots.iter().collect();
    if deps.len() != snapshot.dependency_roots.len() || deps.contains(&snapshot.root) {
        return Ok(invalid(
            "Deep diagnostics incomplete: inconsistent dependency roots.",
        ));
    }

    let validation = validator.validate(snapshot, work)?;
    work.checkpoint()?;
    if validation.coverage == SourceCoverage::Cancelled
        || validation
            .phases
            .iter()
            .any(|phase| phase.coverage == SourceCoverage::Cancelled)
    {
        return Ok(incomplete(SourceCoverage::Cancelled));
    }
    if matches!(
        validation.coverage,
        SourceCoverage::DeadlineExpired(_) | SourceCoverage::BudgetExceeded(_)
    ) {
        return Ok(incomplete(validation.coverage));
    }
    let mut view = ReadView {
        work,
        open,
        sources: HashMap::new(),
        anchor: None,
        revalidated: false,
    };
    if let Some(rs) = &validation.read_set {
        view.revalidated = rs.revalidated;
        view.anchor = rs.project_anchor.as_ref();
        for source in &rs.sources {
            work.charge(1)?;
            let package = nearest_package(snapshot, &source.path);
            let owned = match &source.scope {
                OverlayScope::Root => package == Some(snapshot.root.as_path()),
                OverlayScope::PathDependency { package_root } => {
                    snapshot.dependency_roots_complete
                        && deps.contains(package_root)
                        && package == Some(package_root.as_path())
                }
            };
            let origin_matches = source.origin == CapturedSourceOrigin::SavedDisk
                || match view.open.get(source.path.as_path()) {
                    Some(open) if open.scope == source.scope => {
                        same_text(work, Some(open.text.as_ref()), Some(source.text.as_ref()))?
                    }
                    _ => false,
                };
            if !source.path.is_absolute()
                || Url::from_file_path(&source.path).is_err()
                || !owned
                || !origin_matches
                || view
                    .sources
                    .insert(&source.path, (&source.scope, &source.text))
                    .is_some()
            {
                return Ok(invalid(
                    "Deep diagnostics incomplete: inconsistent captured read set.",
                ));
            }
        }
        if let Some(anchor) = view.anchor {
            let (path, consistent) = match anchor {
                ProjectAnchor::Manifest { path, text } => (
                    path,
                    match view.sources.get(path.as_path()) {
                        Some((scope, saved)) => {
                            **scope == OverlayScope::Root
                                && same_text(work, Some(*saved), Some(text.as_ref()))?
                        }
                        None => true,
                    },
                ),
                ProjectAnchor::UnreadManifest { path } => {
                    (path, !view.sources.contains_key(path.as_path()))
                }
            };
            if *path != snapshot.root.join("mesh.toml")
                || Url::from_file_path(path).is_err()
                || !consistent
            {
                return Ok(invalid(ANCHOR));
            }
        }
    } else {
        view.sources.extend(
            view.open
                .iter()
                .map(|(&path, source)| (path, (&source.scope, source.text.as_ref()))),
        );
    }
    let mut phases = BTreeMap::new();
    for phase in &validation.phases {
        if matches!(&phase.phase, DeepPhase::PrepareTest(path) if nearest_package(snapshot, path) != Some(snapshot.root.as_path()))
            || phases.insert(phase.phase.clone(), phase).is_some()
        {
            return Ok(invalid(
                "Deep diagnostics incomplete: inconsistent diagnostic phases.",
            ));
        }
    }

    let mut result = incomplete(validation.coverage);
    let mut first_incomplete = None;
    for (key, phase) in phases {
        let mut mapped = DeepPhaseDiagnostics {
            coverage: Some(phase.coverage),
            ..Default::default()
        };
        if matches!(
            phase.coverage,
            SourceCoverage::DeadlineExpired(_) | SourceCoverage::BudgetExceeded(_)
        ) {
            first_incomplete.get_or_insert(phase.coverage);
        } else {
            match map_group(&view, &phase.diagnostics) {
                Ok((original, targets)) => {
                    mapped.by_uri = original;
                    result.open_primary_uris.extend(targets.open_primaries);
                    result.closed_targets.extend(targets.closed);
                    if !phase.continuation.is_empty() {
                        match map_group(&view, &phase.continuation) {
                            Ok((additional, targets)) => {
                                merge_group(&mut mapped.by_uri, additional, work)?;
                                result.open_primary_uris.extend(targets.open_primaries);
                                result.closed_targets.extend(targets.closed);
                            }
                            Err(MappingError::Unpublishable(message)) => {
                                let coverage = SourceCoverage::Partial(message);
                                mapped.coverage = Some(coverage);
                                first_incomplete.get_or_insert(coverage);
                            }
                            Err(MappingError::Stopped(reason)) => return Err(reason),
                        }
                    }
                }
                Err(MappingError::Unpublishable(message)) => {
                    let coverage = SourceCoverage::Partial(message);
                    mapped.coverage = Some(coverage);
                    first_incomplete.get_or_insert(coverage);
                }
                Err(MappingError::Stopped(reason)) => return Err(reason),
            }
        }
        result.phases.insert(key, mapped);
    }
    if let Some(coverage) = first_incomplete {
        result.coverage = coverage;
    }
    work.checkpoint()?;
    Ok(result)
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
    fn validate_snapshot_charges_same_ledger_for_multi_diagnostic_mapping() {
        use mesh_diagnostics::{Applicability, Code};
        use tower_lsp::lsp_types::{Position, Range};

        struct Findings(DeepValidation);
        impl DeepValidator for Findings {
            fn validate(
                &self,
                _: &DeepSnapshot,
                work: &WorkControl<'_>,
            ) -> Result<DeepValidation, WorkStopped> {
                work.charge(32)?;
                Ok(self.0.clone())
            }
        }

        let root = std::env::temp_dir().join("mapping-ledger");
        let path = root.join("main.mpl");
        let uri = Url::from_file_path(&path).unwrap();
        let text = "fn answer() -> Int do\n  \"one\"\nend\nfn main() do\n  answr()\nend\n";
        let snapshot = DeepSnapshot {
            root,
            generation: 1,
            dependency_roots: vec![],
            dependency_roots_complete: true,
            overlays: vec![OpenSource {
                uri: uri.clone(),
                path: path.clone(),
                version: 1,
                text_generation: 1,
                kind: DocumentKind::Mesh,
                scope: OverlayScope::Root,
                text: Arc::from(text),
            }],
        };
        // Independently held but equal source texts, as in parent restoration.
        let file = SourceFile::new(&path, text);
        let span = |needle: &str| {
            let start = text.find(needle).unwrap() as u32;
            Span::new(start, start + needle.len() as u32)
        };
        let findings = vec![
            Diagnostic::in_file(Code::TypeMismatch, &file, "expected Int, found String")
                .at(span("\"one\""), "returns String")
                .with_label(span("Int"), "return type declared as Int"),
            Diagnostic::in_file(Code::UnboundVariable, &file, "undefined answr")
                .at(span("answr"), "not found")
                .with_edit(span("answr"), "answer", Applicability::MachineApplicable),
        ];
        let coverage = SourceCoverage::Partial("ordinary frontend findings");
        let validation = DeepValidation {
            read_set: Some(DeepReadSet {
                project_anchor: None,
                sources: vec![CapturedSource {
                    path,
                    scope: OverlayScope::Root,
                    origin: CapturedSourceOrigin::Overlay,
                    text: Arc::from(text),
                }],
                revalidated: true,
            }),
            phases: vec![DeepPhaseOutcome {
                phase: DeepPhase::PrepareProject,
                diagnostics: findings,
                continuation: Vec::new(),
                coverage,
            }],
            coverage,
        };
        let range =
            |line, start, end| Range::new(Position::new(line, start), Position::new(line, end));
        let cancelled = AtomicBool::new(false);
        let allowance = 4096;
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(3),
            allowance,
        );
        let result = validate_snapshot(&snapshot, &Findings(validation.clone()), &work).unwrap();
        let published = &result.phases[&DeepPhase::PrepareProject].by_uri[&uri];
        assert_eq!(result.coverage, coverage);
        assert_eq!(published.len(), 2);
        assert_eq!(published[0].lsp.range, range(1, 2, 7));
        let related = &published[0].lsp.related_information.as_ref().unwrap()[0];
        assert_eq!(related.location.uri, uri);
        assert_eq!(related.location.range, range(0, 15, 18));
        assert_eq!(published[1].lsp.range, range(4, 2, 7));
        let changes = published[1]
            .quick_fix()
            .unwrap()
            .edit
            .unwrap()
            .changes
            .unwrap();
        assert_eq!(changes[&uri][0].range, range(4, 2, 7));
        assert_eq!(changes[&uri][0].new_text, "answer");
        let spent_all = allowance - work.remaining_allowance().unwrap();

        let mut first_only = validation.clone();
        first_only.phases[0].diagnostics.truncate(1);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(3),
            allowance,
        );
        let first = validate_snapshot(&snapshot, &Findings(first_only), &work).unwrap();
        assert_eq!(
            first.phases[&DeepPhase::PrepareProject].by_uri[&uri].len(),
            1
        );
        let spent_first = allowance - work.remaining_allowance().unwrap();
        // Both findings must pay for their equal source comparisons and projections.
        assert!(spent_first >= 32 + 7 * text.len());
        assert!(spent_all - spent_first >= 6 * text.len());
        // Enough to enter the second finding, not enough to map its source.
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(3),
            spent_first + 4,
        );
        assert!(matches!(
            validate_snapshot(&snapshot, &Findings(validation), &work),
            Err(WorkStopped::Allowance)
        ));
        assert_eq!(work.checkpoint(), Err(WorkStopped::Allowance));
    }

    #[test]
    fn continuation_mapping_deferral_retains_original_findings() {
        use mesh_diagnostics::Code;

        struct Findings(DeepValidation);
        impl DeepValidator for Findings {
            fn validate(
                &self,
                _: &DeepSnapshot,
                _: &WorkControl<'_>,
            ) -> Result<DeepValidation, WorkStopped> {
                Ok(self.0.clone())
            }
        }
        let root = std::env::temp_dir().join("ordinary-continuation-mapping");
        let path = root.join("main.mpl");
        let uri = Url::from_file_path(&path).unwrap();
        let text = "fn label(0) -> Int = 0\nfn label(n) -> Int = n\nfn main() do nil end\n";
        let file = SourceFile::new(&path, text);
        let snapshot = DeepSnapshot {
            root,
            generation: 1,
            dependency_roots: vec![],
            dependency_roots_complete: true,
            overlays: vec![OpenSource {
                uri: uri.clone(),
                path,
                version: 1,
                text_generation: 1,
                kind: DocumentKind::Mesh,
                scope: OverlayScope::Root,
                text: Arc::from(text),
            }],
        };
        let coverage = SourceCoverage::Partial("ordinary diagnostic stages, no proof verdict");
        let original = Diagnostic::in_file(
            Code::NonFirstClauseAnnotation,
            &file,
            "later clause annotation is ignored",
        )
        .at(Span::new(3, 9), "");
        let additional = Diagnostic::in_file(
            Code::ClusterDeclarationInvalid,
            &file,
            "additional preparation finding",
        )
        .at(Span::new(3, 9), "");
        // The existing mapper deliberately does not publish line-only diagnostics.
        let unavailable = Diagnostic::at_line(
            Code::ClusterDeclarationInvalid,
            file,
            1,
            "line-only preparation finding",
        );
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(3), 4096);
        let result = validate_snapshot(
            &snapshot,
            &Findings(DeepValidation {
                read_set: None,
                phases: vec![DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics: vec![original],
                    continuation: vec![additional, unavailable],
                    coverage,
                }],
                coverage,
            }),
            &work,
        )
        .unwrap();
        assert_eq!(result.coverage, SourceCoverage::Partial(SPAN));
        let published = &result.phases[&DeepPhase::PrepareProject].by_uri[&uri];
        assert_eq!(published.len(), 1);
        assert!(published[0]
            .lsp
            .message
            .contains("later clause annotation is ignored"));
        assert_eq!(result.open_primary_uris, BTreeSet::from([uri]));
        assert!(result.closed_targets.is_empty());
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
            ) -> Result<DeepValidation, WorkStopped> {
                Ok(DeepValidation {
                    read_set: None,
                    phases: vec![DeepPhaseOutcome {
                        phase: DeepPhase::PrepareProject,
                        diagnostics: self.0.clone(),
                        continuation: Vec::new(),
                        coverage: SourceCoverage::Partial("fake diagnostic-only phase"),
                    }],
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
        assert_eq!(accepted.phases[&DeepPhase::PrepareProject].by_uri.len(), 1);
        let diagnostic =
            &accepted.phases[&DeepPhase::PrepareProject].by_uri[&snapshot.overlays[0].uri][0].lsp;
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
            assert!(result.phases.values().all(|phase| phase.by_uri.is_empty()));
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
        assert!(alias.phases.is_empty());
    }

    #[test]
    fn validate_snapshot_admits_phase_scoped_root_closed_related_and_manifest_anchor_and_fails_closed_dep_primary(
    ) {
        use mesh_diagnostics::{Applicability, Code};
        use tower_lsp::lsp_types::{Position, Range};

        struct Findings(DeepValidation);
        impl DeepValidator for Findings {
            fn validate(
                &self,
                _: &DeepSnapshot,
                _: &WorkControl<'_>,
            ) -> Result<DeepValidation, WorkStopped> {
                Ok(self.0.clone())
            }
        }
        const NOTICE: SourceCoverage = SourceCoverage::Partial("fake ordinary phase");
        let base = std::env::temp_dir().join("deep-read-view");
        let app = base.join("app");
        let dep = base.join("dep");
        let sub = app.join("libs/sub");
        let law_text = "# note 😃\nlaw identity(n :: Int) -> Int do n end\n";
        let module_text = "# note 😃\npub fn identity(n :: Int) -> Int do n end\n";
        let manifest_text = "# proj 😀\n[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
        let law = SourceFile::new(app.join("keep.law"), law_text);
        let flags = SourceFile::new(app.join("flags.mpl"), module_text);
        let helper = SourceFile::new(dep.join("helper.mpl"), module_text);
        let closed = SourceFile::new(dep.join("closed.mpl"), module_text);
        let nested = SourceFile::new(sub.join("util.mpl"), module_text);
        let manifest = SourceFile::new(app.join("mesh.toml"), manifest_text);
        let parent_module = SourceFile::new(base.join("shared.mpl"), module_text);
        let uri = |f: &SourceFile| Url::from_file_path(f.path()).unwrap();
        let scope = |root: &Path| OverlayScope::PathDependency {
            package_root: root.to_path_buf(),
        };
        let source = |file: &SourceFile, scope, origin| CapturedSource {
            path: file.path().to_path_buf(),
            scope,
            origin,
            text: file.text().unwrap().into(),
        };
        let overlay = |file: &SourceFile, scope, kind| OpenSource {
            uri: uri(file),
            path: file.path().to_path_buf(),
            scope,
            kind,
            version: 1,
            text_generation: 1,
            text: file.text().unwrap().into(),
        };
        let mut snapshot = DeepSnapshot {
            root: app.clone(),
            generation: 1,
            dependency_roots: vec![base.clone(), dep.clone(), sub.clone()],
            dependency_roots_complete: true,
            overlays: vec![
                overlay(&law, OverlayScope::Root, DocumentKind::Law),
                overlay(&helper, scope(&dep), DocumentKind::Mesh),
            ],
        };
        let read_set = DeepReadSet {
            project_anchor: Some(ProjectAnchor::Manifest {
                path: manifest.path().to_path_buf(),
                text: manifest_text.into(),
            }),
            sources: vec![
                source(&law, OverlayScope::Root, CapturedSourceOrigin::Overlay),
                source(&flags, OverlayScope::Root, CapturedSourceOrigin::SavedDisk),
                source(
                    &manifest,
                    OverlayScope::Root,
                    CapturedSourceOrigin::SavedDisk,
                ),
                source(&helper, scope(&dep), CapturedSourceOrigin::Overlay),
                source(&closed, scope(&dep), CapturedSourceOrigin::SavedDisk),
                source(&nested, scope(&sub), CapturedSourceOrigin::SavedDisk),
                source(
                    &parent_module,
                    scope(&base),
                    CapturedSourceOrigin::SavedDisk,
                ),
            ],
            revalidated: true,
        };
        let span = Span::new(7, 11);
        let range = Range::new(Position::new(0, 7), Position::new(0, 9));
        let fileless = Diagnostic::new(Code::ArtifactEntryMissing, "fake artifact finding");
        let manifest_finding =
            Diagnostic::in_file(Code::ArtifactEntryMissing, &manifest, fileless.message());
        let other_fileless =
            Diagnostic::new(Code::ArtifactEntryMissing, "different project finding");
        let flags_finding =
            Diagnostic::in_file(Code::LawFalsified, &flags, "fake flags finding").at(span, "");
        let law_finding = Diagnostic::in_file(Code::LawFalsified, &law, "fake law finding")
            .at(span, "")
            .with_label_in(&flags, span, "root")
            .with_label_in(&closed, span, "dependency")
            .with_label_in(&helper, span, "open dependency")
            .with_label_in(&parent_module, span, "parent package")
            .with_edit(span, "🙂", Applicability::MachineApplicable);
        let prepare = DeepPhase::PrepareProject;
        let verify = DeepPhase::StandaloneNativeVerify;
        let phase = |phase, diagnostics| DeepPhaseOutcome {
            phase,
            diagnostics,
            continuation: Vec::new(),
            coverage: NOTICE,
        };
        let validation = DeepValidation {
            read_set: Some(read_set.clone()),
            phases: vec![
                phase(verify.clone(), vec![law_finding.clone()]),
                phase(
                    prepare.clone(),
                    vec![
                        fileless.clone(),
                        flags_finding.clone(),
                        fileless.clone(),
                        manifest_finding,
                        other_fileless,
                    ],
                ),
            ],
            coverage: NOTICE,
        };
        let run = |snapshot: &DeepSnapshot, validation: DeepValidation| {
            let cancel = AtomicBool::new(false);
            let work = WorkControl::editor(&cancel, Instant::now() + Duration::from_secs(3), 4096);
            validate_snapshot(snapshot, &Findings(validation), &work).unwrap()
        };
        let result = run(&snapshot, validation.clone());
        assert_eq!(result.coverage, NOTICE);
        assert_eq!(
            result.phases.keys().cloned().collect::<Vec<_>>(),
            [prepare.clone(), verify.clone()]
        );
        let primary = &result.phases[&prepare].by_uri;
        let manifest_findings = &primary[&uri(&manifest)];
        assert_eq!(manifest_findings.len(), 3);
        let foundation = crate::diagnostics::by_uri(
            std::slice::from_ref(&fileless),
            &SourceFile::unread(manifest.path()),
            &|path| Url::from_file_path(path).ok(),
        );
        assert_eq!(manifest_findings[0].lsp, foundation[&uri(&manifest)][0].lsp);
        assert_eq!(manifest_findings[0].lsp.range, Range::default());
        assert_eq!(
            manifest_findings[1].lsp.message,
            manifest_findings[0].lsp.message
        );
        assert_eq!(
            manifest_findings[1].lsp.range,
            Range::new(Position::new(0, 0), Position::new(0, 9))
        );
        assert_eq!(manifest_findings[2].lsp.range, Range::default());
        assert!(manifest_findings[2]
            .lsp
            .message
            .contains("different project finding"));
        assert_eq!(primary[&uri(&flags)][0].lsp.range, range);
        let law_published = &result.phases[&verify].by_uri[&uri(&law)][0];
        assert_eq!(law_published.lsp.range, range);
        assert!(law_published.quick_fix().is_some());
        let labels = law_published.lsp.related_information.as_ref().unwrap();
        assert_eq!(
            labels
                .iter()
                .map(|l| (l.location.uri.clone(), l.location.range))
                .collect::<Vec<_>>(),
            [&flags, &closed, &helper, &parent_module].map(|f| (uri(f), range))
        );
        assert_eq!(result.open_primary_uris, BTreeSet::from([uri(&law)]));
        assert_eq!(
            result.closed_targets,
            [&manifest, &flags, &closed, &parent_module]
                .into_iter()
                .map(|f| (uri(f), f.path().to_path_buf()))
                .collect::<BTreeMap<_, _>>()
        );

        for dependency in [&helper, &closed, &nested] {
            let mut v = validation.clone();
            v.phases[0].diagnostics.push(Diagnostic::in_file(
                Code::LawFalsified,
                dependency,
                "fake dependency finding",
            ));
            let result = run(&snapshot, v);
            assert_eq!(result.coverage, SourceCoverage::Partial(DEP_PRIMARY));
            assert_eq!(
                result.phases[&verify].coverage,
                Some(SourceCoverage::Partial(DEP_PRIMARY))
            );
            assert!(result.phases[&verify].by_uri.is_empty());
            assert_eq!(result.phases[&prepare].by_uri.len(), 2);
            assert!(result.open_primary_uris.is_empty());
            assert_eq!(result.closed_targets.len(), 2);
        }
        for coverage in [
            SourceCoverage::DeadlineExpired("fake deadline"),
            SourceCoverage::BudgetExceeded("fake allowance"),
        ] {
            let mut v = validation.clone();
            v.phases[0].coverage = coverage;
            let result = run(&snapshot, v);
            assert_eq!(result.coverage, coverage);
            assert_eq!(result.phases[&verify].coverage, Some(coverage));
            assert!(result.phases[&verify].by_uri.is_empty());
            assert_eq!(result.phases[&prepare].by_uri.len(), 2);
            let mut late = result;
            late.deadline = Some(Instant::now());
            let late = late.before_publication();
            assert_eq!(late.coverage, coverage);
            assert!(
                late.phases.is_empty()
                    && late.open_primary_uris.is_empty()
                    && late.closed_targets.is_empty()
            );
        }
        let mut selected = validation.clone();
        let test = DeepPhase::PrepareTest(app.join("tests/one.test.mpl"));
        selected.phases.push(phase(test.clone(), vec![]));
        let selected = run(&snapshot, selected);
        assert_eq!(
            selected.phases.keys().cloned().collect::<Vec<_>>(),
            [prepare.clone(), test, verify.clone()]
        );
        let mut cancelled = validation.clone();
        cancelled.phases[0].coverage = SourceCoverage::Cancelled;
        let result = run(&snapshot, cancelled);
        assert_eq!(result.coverage, SourceCoverage::Cancelled);
        assert!(result.phases.is_empty());

        // Each ordinary incomplete view rejects the corresponding phase, not its sibling.
        let one = |read_set, diagnostic| DeepValidation {
            read_set: Some(read_set),
            phases: vec![phase(prepare.clone(), vec![diagnostic])],
            coverage: NOTICE,
        };
        let rejected = |snapshot: &DeepSnapshot, validation| {
            let result = run(snapshot, validation);
            assert!(
                matches!(result.coverage, SourceCoverage::Partial(message) if message != NOTICE.notice().unwrap())
            );
            assert!(result.phases.values().all(|p| p.by_uri.is_empty()));
        };
        let mut rs = read_set.clone();
        rs.revalidated = false;
        rejected(&snapshot, one(rs.clone(), flags_finding.clone()));
        rejected(&snapshot, one(rs, fileless.clone()));
        let mut rs = read_set.clone();
        rs.project_anchor = None;
        rejected(&snapshot, one(rs, fileless.clone()));
        for file in [&flags, &helper] {
            rejected(
                &snapshot,
                one(
                    read_set.clone(),
                    law_finding.clone().with_edit_in(
                        file,
                        span,
                        "🙂",
                        Applicability::MachineApplicable,
                    ),
                ),
            );
        }
        rejected(
            &snapshot,
            one(
                read_set.clone(),
                Diagnostic::at_line(Code::LawFalsified, law.clone(), 1, "line finding"),
            ),
        );
        let mut rs = read_set.clone();
        rs.sources[5].scope = OverlayScope::Root;
        rejected(&snapshot, one(rs, flags_finding.clone()));
        let mut rs = read_set.clone();
        rs.sources.push(rs.sources[0].clone());
        rejected(&snapshot, one(rs, flags_finding.clone()));
        let mut rs = read_set.clone();
        rs.sources[0].text = "# changed 😃\nlaw identity(n :: Int) -> Int do n end\n".into();
        rejected(&snapshot, one(rs, flags_finding.clone()));
        let mut v = validation.clone();
        v.phases.push(v.phases[0].clone());
        rejected(&snapshot, v);

        let mut rs = read_set.clone();
        rs.sources.retain(|s| s.path != manifest.path());
        rs.project_anchor = Some(ProjectAnchor::UnreadManifest {
            path: manifest.path().to_path_buf(),
        });
        let unread = run(&snapshot, one(rs.clone(), fileless.clone()));
        assert_eq!(
            unread.phases[&prepare].by_uri[&uri(&manifest)][0].lsp.range,
            Range::default()
        );
        snapshot
            .overlays
            .push(overlay(&manifest, OverlayScope::Root, DocumentKind::Mesh));
        let identical = run(&snapshot, one(read_set.clone(), fileless.clone()));
        assert_eq!(
            identical.open_primary_uris,
            BTreeSet::from([uri(&manifest)])
        );
        assert!(identical.closed_targets.is_empty());
        rejected(&snapshot, one(rs, fileless.clone()));
        snapshot.overlays.last_mut().unwrap().text = format!("# unsaved\n{manifest_text}").into();
        let dirty = run(&snapshot, one(read_set, fileless));
        assert_eq!(dirty.coverage, SourceCoverage::Partial(DIRTY_OPEN));
        assert!(dirty.phases[&prepare].by_uri.is_empty());
    }

    #[test]
    fn a_completed_job_past_its_publication_deadline_reports_incomplete() {
        let mut result = partial();
        result.deadline = Some(Instant::now());
        let late = result.before_publication();
        assert!(matches!(late.coverage, SourceCoverage::DeadlineExpired(_)));
        assert!(late.phases.is_empty());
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
