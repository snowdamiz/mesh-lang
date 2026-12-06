use super::*;
use std::{path::Path, sync::atomic::Ordering, time::Duration};

const BUILD: BuildIdentity = BuildIdentity([7; 32]);
const JOB: JobId = JobId(1);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/library")
        .canonicalize()
        .unwrap()
}

fn capture(
    overlays: &BTreeMap<PathBuf, Arc<str>>,
    work: &WorkControl<'_>,
) -> (FrozenProject, usize) {
    let before = work.remaining_allowance().unwrap();
    let frozen = FrozenProject::capture(&fixture(), overlays, work).unwrap();
    (frozen, before - work.remaining_allowance().unwrap())
}

#[test]
fn original_registration_roundtrip_retains_parent_ledger_and_revalidates() {
    let cancelled = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let work = WorkControl::editor(&cancelled, deadline, MAX_GRANT);
    let overlays = BTreeMap::new();
    let (frozen, capture_units) = capture(&overlays, &work);
    let after_capture = work.remaining_allowance().unwrap();
    let (attempt, request) =
        RegistrationAttempt::prepare(&frozen, &work, BUILD, JOB, capture_units).unwrap();
    let after_projection = work.remaining_allowance().unwrap();
    assert!(after_projection < after_capture);
    let decoded = request.decode().unwrap();
    let reserve = ParentReserve::derive(
        after_projection + request.len(),
        capture_units,
        decoded.bundle.membership().len(),
    )
    .unwrap();
    assert_eq!(
        decoded.grant.get() as usize + reserve.total(),
        after_projection + request.len()
    );
    let reply =
        register_once(request, attempt.identity, &AtomicBool::new(false), deadline).unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        RegistrationStatus::Registered
    ));
    let child_work = reply.decode().unwrap().charged as usize;
    let reply_bytes = reply.len();
    assert!(child_work > 0);
    assert_eq!(
        attempt.accept(reply, &overlays).unwrap(),
        RegistrationObservation::Registered
    );
    // The parent spent its own work on recapture, in addition to the actual
    // controlled child units. It neither reset the budget nor spent the grant.
    let remaining = work.remaining_allowance().unwrap();
    assert!(remaining < after_projection - child_work - reply_bytes);
    assert!(remaining > 0);
}

#[test]
fn ordinary_overlay_edit_supersedes_registration() {
    let root = fixture();
    let path = root.join("main.mpl");
    let original: Arc<str> = std::fs::read_to_string(&path).unwrap().into();
    let overlays = BTreeMap::from([(path.clone(), original.clone())]);
    let edited = BTreeMap::from([(path, Arc::from(format!("# ordinary edit\n{original}")))]);
    let cancelled = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let work = WorkControl::editor(&cancelled, deadline, MAX_GRANT);
    let (frozen, capture_units) = capture(&overlays, &work);
    let (attempt, request) =
        RegistrationAttempt::prepare(&frozen, &work, BUILD, JOB, capture_units).unwrap();
    let reply =
        register_once(request, attempt.identity, &AtomicBool::new(false), deadline).unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        RegistrationStatus::Registered
    ));
    assert!(matches!(
        attempt.accept(reply, &edited),
        Err(AttemptError::Revalidation(CaptureError::Changed))
    ));
}

#[test]
fn ordinary_cancellation_discards_completed_registration() {
    let cancelled = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    let work = WorkControl::editor(&cancelled, deadline, MAX_GRANT);
    let overlays = BTreeMap::new();
    let (frozen, capture_units) = capture(&overlays, &work);
    let (attempt, request) =
        RegistrationAttempt::prepare(&frozen, &work, BUILD, JOB, capture_units).unwrap();
    let reply =
        register_once(request, attempt.identity, &AtomicBool::new(false), deadline).unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        RegistrationStatus::Registered
    ));
    cancelled.store(true, Ordering::Release);
    assert!(matches!(
        attempt.accept(reply, &overlays),
        Err(AttemptError::Stopped(WorkStopped::Cancelled))
    ));
}
