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
    let (attempt, request) = WorkerAttempt::prepare(
        &frozen,
        &work,
        BUILD,
        JOB,
        Stage::RegisterOriginal,
        capture_units,
    )
    .unwrap();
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
    let reply = run_once(
        request,
        attempt.identity,
        &AtomicBool::new(false),
        deadline,
        WorkerLocation::InProcess,
    )
    .unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        WorkerStatus::Registered
    ));
    let child_work = reply.decode().unwrap().charged as usize;
    let reply_bytes = reply.len();
    assert!(child_work > 0);
    assert_eq!(
        attempt.accept(reply, &overlays).unwrap().original,
        WorkerObservation::Registered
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
    let (attempt, request) = WorkerAttempt::prepare(
        &frozen,
        &work,
        BUILD,
        JOB,
        Stage::RegisterOriginal,
        capture_units,
    )
    .unwrap();
    let reply = run_once(
        request,
        attempt.identity,
        &AtomicBool::new(false),
        deadline,
        WorkerLocation::InProcess,
    )
    .unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        WorkerStatus::Registered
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
    let (attempt, request) = WorkerAttempt::prepare(
        &frozen,
        &work,
        BUILD,
        JOB,
        Stage::RegisterOriginal,
        capture_units,
    )
    .unwrap();
    let reply = run_once(
        request,
        attempt.identity,
        &AtomicBool::new(false),
        deadline,
        WorkerLocation::InProcess,
    )
    .unwrap();
    assert!(matches!(
        reply.decode().unwrap().status,
        WorkerStatus::Registered
    ));
    cancelled.store(true, Ordering::Release);
    assert!(matches!(
        attempt.accept(reply, &overlays),
        Err(AttemptError::Stopped(WorkStopped::Cancelled))
    ));
}

#[test]
fn original_frontend_roundtrip_restores_ordered_diagnostics_and_sources() {
    use mesh_pkg::frontend::{check_frozen, FrozenTarget};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("main.mpl");
    let valid = "pub fn answer() -> Int do 1 end\nfn main() do nil end\n";
    let invalid = "pub fn answer() -> Int do\n  \"one\"\nend\nfn main() do nil end\n";
    std::fs::write(
        root.join("mesh.toml"),
        "[package]\nname = \"worker-frontend\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(&path, valid).unwrap();
    // Include a second ordinary diagnostic from a different captured source.
    let helper = root.join("helper.mpl");
    let valid_helper = "pub fn two() -> Int do 2 end\n";
    let invalid_helper = "pub fn two() -> Int do\n  \"two\"\nend\n";
    std::fs::write(&helper, valid_helper).unwrap();
    let cancelled = AtomicBool::new(false);
    let edited = BTreeMap::from([
        (path.clone(), Arc::from(invalid)),
        (helper.clone(), Arc::from(invalid_helper)),
    ]);
    for (generation, (stage, overlays)) in [
        (Stage::CheckOriginalFrontend, BTreeMap::new()),
        // The same ordinary type errors do not turn registration into checking.
        (Stage::RegisterOriginal, edited.clone()),
        (Stage::CheckOriginalFrontend, edited.clone()),
        (Stage::CheckOriginalAndPrepareOrdinary, edited),
        (Stage::CheckOriginalFrontend, BTreeMap::new()),
        (Stage::CheckOriginalAndPrepareOrdinary, BTreeMap::new()),
    ]
    .into_iter()
    .enumerate()
    {
        let deadline = Instant::now() + Duration::from_secs(30);
        let work = WorkControl::editor(&cancelled, deadline, MAX_GRANT);
        let before = work.remaining_allowance().unwrap();
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        let capture_units = before - work.remaining_allowance().unwrap();
        let expected = check_frozen(&frozen, FrozenTarget::Original, &WorkControl::cli()).unwrap();
        assert_eq!(
            expected.diagnostics.len(),
            if overlays.is_empty() { 0 } else { 2 }
        );
        let (attempt, request) = WorkerAttempt::prepare(
            &frozen,
            &work,
            BUILD,
            JobId(generation as u64 + 1),
            stage,
            capture_units,
        )
        .unwrap();
        let after_projection = work.remaining_allowance().unwrap();
        let reply = run_once(
            request,
            attempt.identity,
            &AtomicBool::new(false),
            deadline,
            WorkerLocation::InProcess,
        )
        .unwrap();
        let decoded = reply.decode().unwrap();
        assert_eq!(decoded.identity, attempt.identity);
        let child_work = decoded.charged as usize;
        let reply_bytes = reply.len();
        let observation = attempt.accept(reply, &overlays).unwrap().original;
        assert!(work.remaining_allowance().unwrap() < after_projection - child_work - reply_bytes);
        if stage == Stage::RegisterOriginal {
            assert_eq!(observation, WorkerObservation::Registered);
            continue;
        }
        let diagnostics = match observation {
            WorkerObservation::FrontendFinished(diagnostics) if overlays.is_empty() => diagnostics,
            WorkerObservation::FrontendBlocked(diagnostics) if !overlays.is_empty() => diagnostics,
            WorkerObservation::OriginalPreparation {
                frontend,
                preparation:
                    PreparationOutcome::Deferred(
                        proof_free_preparation::DeferredReason::AmbiguousArtifactIntent,
                    ),
            } if overlays.is_empty() && stage == Stage::CheckOriginalAndPrepareOrdinary => frontend,
            other => panic!("unexpected original frontend observation: {other:?}"),
        };
        assert_eq!(diagnostics, expected.diagnostics);
        for (actual, expected) in diagnostics.iter().zip(&expected.diagnostics) {
            assert_eq!(actual.code(), mesh_diagnostics::Code::TypeMismatch);
            assert_eq!(
                actual.file().unwrap().text(),
                expected.file().unwrap().text()
            );
            for (actual, expected) in actual.labels().iter().zip(expected.labels()) {
                assert_eq!(
                    actual.file().and_then(SourceFile::text),
                    expected.file().and_then(SourceFile::text)
                );
            }
            for (actual, expected) in actual.edits().iter().zip(expected.edits()) {
                assert_eq!(
                    actual.file().and_then(SourceFile::text),
                    expected.file().and_then(SourceFile::text)
                );
            }
        }
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), valid);
    assert_eq!(std::fs::read_to_string(helper).unwrap(), valid_helper);
}

#[test]
fn ordinary_preparation_worker_reports_pre_emission_diagnostic() {
    use mesh_diagnostics::Code;
    use mesh_pkg::frontend::{check_frozen, FrozenTarget};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("main.mpl");
    let router = root.join("router.mpl");
    let conflicting = "from Handler import serve\nfn main() do\n  let _ = HTTP.router() |> HTTP.on_get(\"/first\", HTTP.clustered(2, serve))\nend\n";
    let setup = "from Handler import serve\npub fn setup() do\n  HTTP.router() |> HTTP.on_get(\"/second\", HTTP.clustered(3, serve))\nend\n";
    for (path, text) in [
        (
            "mesh.toml",
            "[package]\nname = \"ordinary-prep\"\nversion = \"0.1.0\"\nentrypoint = \"main.mpl\"\n",
        ),
        ("main.mpl", conflicting),
        (
            "handler.mpl",
            "pub fn serve(_req :: Request) -> Response do\n  HTTP.response(200, \"ok\")\nend\n",
        ),
        ("router.mpl", setup),
    ] {
        std::fs::write(root.join(path), text).unwrap();
    }

    let cancelled = AtomicBool::new(false);
    let observe = |overlays: BTreeMap<PathBuf, Arc<str>>| {
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(30),
            MAX_GRANT,
        );
        let before = work.remaining_allowance().unwrap();
        let frozen = FrozenProject::capture(&root, &overlays, &work).unwrap();
        let capture_units = before - work.remaining_allowance().unwrap();
        let expected = check_frozen(&frozen, FrozenTarget::Original, &WorkControl::cli()).unwrap();
        assert!(!expected.has_errors(), "{:?}", expected.diagnostics);
        let observation = WorkerClient::in_process()
            .run(
                &frozen,
                &overlays,
                &work,
                1,
                Stage::CheckOriginalAndPrepareOrdinary,
                capture_units,
            )
            .unwrap()
            .original;
        let WorkerObservation::OriginalPreparation {
            frontend,
            preparation,
        } = observation
        else {
            panic!("expected original frontend and preparation observation");
        };
        assert_eq!(frontend, expected.diagnostics);
        (frontend, preparation)
    };

    let (_, PreparationOutcome::Blocked(diagnostics)) = observe(BTreeMap::new()) else {
        panic!("expected ordinary declaration diagnostic");
    };
    let [diagnostic] = diagnostics.as_slice() else {
        panic!("unexpected preparation findings: {diagnostics:?}");
    };
    assert_eq!(diagnostic.code(), Code::ClusterDeclarationInvalid);
    assert!(diagnostic.file().is_none());
    assert!(diagnostic.message().contains("replication counts"));
    assert!(diagnostic.message().contains("serve"));

    let clean_router: Arc<str> = "pub fn setup() do nil end\n".into();
    let simple_main: Arc<str> = "fn main() do nil end\n".into();
    assert_eq!(
        observe(BTreeMap::from([
            (main.clone(), simple_main),
            (router.clone(), clean_router.clone())
        ]))
        .1,
        PreparationOutcome::Prepared(vec![])
    );
    for (ambiguous, warning) in [
        ("fn label(0) -> Int = 0\nfn label(n) -> Int = n\n", true),
        ("@export(\"echo_bytes\")\npub fn echo(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\nfn main() do nil end\n", false),
    ] {
        let (frontend, preparation) = observe(BTreeMap::from([
            (main.clone(), Arc::from(ambiguous)),
            (router.clone(), clean_router.clone()),
        ]));
        assert_eq!(
            preparation,
            PreparationOutcome::Deferred(proof_free_preparation::DeferredReason::AmbiguousArtifactIntent)
        );
        if warning {
            assert!(frontend.iter().any(|d| d.code() == Code::NonFirstClauseAnnotation));
        }
    }
    assert_eq!(std::fs::read_to_string(&main).unwrap(), conflicting);
    assert_eq!(std::fs::read_to_string(&router).unwrap(), setup);
}
