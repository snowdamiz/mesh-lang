use mesh_verify_core::adjacent_replay::{AdjacentArtifact, Error};
use mesh_verify_core::replay::{
    self, BindingFrame, BindingRole, BindingSort, BindingTrace, ReplayError, Requirement,
};
use mesh_verify_core::scalar::{BinaryOp, DivisionOp, Model, Node, Sort};
use mesh_verify_core::scalar_divmod_checkpoint as checkpoint;

// Synthetic direct-root model for the wire/API tests only. The compiler
// source control separately extracts the genuine checked source obligation.
fn fixture() -> (Requirement, Model, BindingTrace, [u8; 32]) {
    use BinaryOp::*;
    use DivisionOp::*;
    let b = |op, lhs, rhs| Node::Binary { op, lhs, rhs };
    let d = |op, lhs, rhs| Node::Division { op, lhs, rhs };
    let s = |condition, yes, no| Node::Select { condition, yes, no };
    let model = Model {
        inputs: vec![Sort::Int, Sort::Int],
        nodes: vec![
            Node::Input { index: 0 },
            Node::Input { index: 1 },
            Node::Int(0),
            Node::Int(1),
            b(LtEq, 0, 2),
            b(LtEq, 1, 2),
            b(Or, 4, 5),
            b(Sub, 0, 3),
            d(Quotient, 7, 1),
            b(Add, 3, 8),
            s(6, 2, 9),
            Node::Int(0),
            Node::Int(1),
            b(LtEq, 0, 11),
            b(LtEq, 1, 11),
            b(Or, 13, 14),
            d(Remainder, 0, 1),
            b(Eq, 16, 11),
            d(Quotient, 0, 1),
            d(Quotient, 0, 1),
            b(Add, 19, 12),
            s(17, 18, 20),
            s(15, 11, 21),
        ],
        actual: 10,
        expected: 22,
    };
    let frame = |role, symbol: &str, start, end, result_node| BindingFrame {
        role,
        parent: None,
        symbol: symbol.into(),
        source_name: symbol.into(),
        parameters: vec![BindingSort::Int, BindingSort::Int],
        result: BindingSort::Int,
        arguments: vec![Some(0), Some(1)],
        result_node: Some(result_node),
        start,
        end,
    };
    let bindings = BindingTrace {
        frames: vec![
            frame(BindingRole::Actual, "Meter.cover", 2, 11, 10),
            frame(BindingRole::Expected, "cover", 11, 23, 22),
        ],
    };
    let req = Requirement {
        package: "example".into(),
        module: "Meter".into(),
        function: "cover".into(),
        arity: 2,
        signature: "(Int, Int) -> Int".into(),
        access: "public".into(),
        requirement_digest: "a".repeat(64),
    };
    bindings.validate(&model).unwrap();
    (req, model, bindings, [17; 32])
}
fn issued() -> AdjacentArtifact {
    let (r, m, b, s) = fixture();
    AdjacentArtifact::prove_bound(r, m, b, s).unwrap()
}

#[test]
fn canonical_bound_adjacent_artifact_and_both_validators() {
    let (r, m, b, s) = fixture();
    let artifact = issued();
    let bytes = artifact.encode().unwrap();
    assert!(bytes.len() <= replay::MAX_ARTIFACT_BYTES);
    let decoded = AdjacentArtifact::decode(&bytes).unwrap();
    assert_eq!(decoded, artifact);
    assert_eq!(decoded.encode().unwrap(), bytes);
    decoded.check_project_bound(&r, &m, &b, &s).unwrap();
    decoded.check_independent().unwrap();
    assert!(replay::Artifact::decode(&bytes).is_err());
    let mut noncanonical = bytes.clone();
    noncanonical.push(b'\n');
    assert!(matches!(
        AdjacentArtifact::decode(&noncanonical),
        Err(Error::Replay(ReplayError::NonCanonical))
    ));
    let mut wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    wire["artifact_version"] = 2.into();
    let bad: AdjacentArtifact = serde_json::from_value(wire.clone()).unwrap();
    assert!(matches!(
        AdjacentArtifact::decode(&serde_json::to_vec(&bad).unwrap()),
        Err(Error::Replay(ReplayError::UnsupportedHeader(
            "artifact_version"
        )))
    ));
    wire["unknown_field"] = true.into();
    assert!(serde_json::from_value::<AdjacentArtifact>(wire).is_err());
}

#[test]
fn fresh_identity_and_corrupted_evidence_fail_closed() {
    let (mut r, mut m, mut b, mut s) = fixture();
    let artifact = issued();
    s[0] ^= 1;
    assert!(matches!(
        artifact.check_project_bound(&r, &m, &b, &s),
        Err(Error::ProjectSourceMismatch)
    ));
    s[0] ^= 1;
    b.frames[0].source_name = "Different.cover".into();
    assert!(matches!(
        artifact.check_project_bound(&r, &m, &b, &s),
        Err(Error::Replay(ReplayError::ProjectBindingMismatch))
    ));
    b = artifact.bindings.clone();
    m.nodes[9] = Node::Binary {
        op: BinaryOp::Sub,
        lhs: 3,
        rhs: 8,
    };
    assert!(matches!(
        artifact.check_project_bound(&r, &m, &b, &s),
        Err(Error::Replay(ReplayError::ProjectModelMismatch))
    ));
    m = artifact.model.clone();
    r.requirement_digest = "b".repeat(64);
    assert!(matches!(
        artifact.check_project_bound(&r, &m, &b, &s),
        Err(Error::Replay(ReplayError::ProjectRequirementMismatch))
    ));
    let mut changed = artifact.clone();
    changed.source_digest[0] ^= 1;
    assert!(matches!(
        changed.check(),
        Err(Error::Replay(ReplayError::ObligationDigestMismatch))
    ));
    assert!(matches!(
        changed.check_independent(),
        Err(Error::Replay(ReplayError::ObligationDigestMismatch))
    ));
    let mut wire = serde_json::to_value(&artifact).unwrap();
    wire["evidence"]["certificate"]["gate_roots"][0] = (u32::MAX).into();
    let bad: AdjacentArtifact = serde_json::from_value(wire).unwrap();
    assert!(matches!(
        bad.check(),
        Err(Error::Checkpoint(checkpoint::Error::Certificate(_)))
    ));
    assert!(matches!(
        bad.check_independent(),
        Err(Error::Checkpoint(checkpoint::Error::Independent(_)))
    ));
    assert!(AdjacentArtifact::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
}

#[test]
fn issuance_refuses_non_equivalence_undefinedness_and_invalid_bindings() {
    let (r, mut m, b, s) = fixture();
    m.nodes[9] = Node::Binary {
        op: BinaryOp::Sub,
        lhs: 3,
        rhs: 8,
    };
    assert!(matches!(
        AdjacentArtifact::prove_bound(r.clone(), m, b.clone(), s),
        Err(Error::Checkpoint(checkpoint::Error::Unverified))
    ));
    let (_, mut m, _, _) = fixture();
    m.nodes[5] = Node::Binary {
        op: BinaryOp::Lt,
        lhs: 1,
        rhs: 2,
    };
    assert!(matches!(
        AdjacentArtifact::prove_bound(r.clone(), m, b.clone(), s),
        Err(Error::Checkpoint(checkpoint::Error::Ineligible(_)))
    ));
    let (_, m, mut b, _) = fixture();
    b.frames[0].result_node = Some(1);
    assert!(matches!(
        AdjacentArtifact::prove_bound(r, m, b, s),
        Err(Error::Replay(ReplayError::InvalidBinding(_)))
    ));
}

#[test]
fn adjacent_wire_rejects_over_limit_before_parsing() {
    let oversized = vec![0; replay::MAX_ARTIFACT_BYTES + 1];
    assert!(matches!(
        AdjacentArtifact::decode(&oversized),
        Err(Error::Replay(ReplayError::LimitExceeded {
            resource: "artifact bytes",
            ..
        }))
    ));
}

#[test]
fn standalone_cli_reports_detached_identity_and_actual_independent_verdict() {
    use std::{fs, process::Command};
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "mesh-adjacent-replay-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let artifact = issued();
    let path = dir.join("proof.mesh-proof.json");
    let bytes = artifact.encode().unwrap();
    fs::write(&path, &bytes).unwrap();
    // Optional local receipt of this synthetic test artifact, never a
    // source-qualified production proof or an ordinary compiler emission.
    if let Some(receipt) = std::env::var_os("MESH_ADJACENT_REPLAY_TEST_RECEIPT_DIR") {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        let receipt =
            std::path::PathBuf::from(receipt).join("synthetic-adjacent-standalone.mesh-proof.json");
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(receipt)
            .unwrap();
        out.write_all(&bytes).unwrap();
        eprintln!(
            "synthetic adjacent artifact: obligation={} bytes={} sha256={:x}",
            artifact.obligation_digest,
            bytes.len(),
            Sha256::digest(&bytes)
        );
    }
    for independent in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mesh-proof-replay"));
        cmd.arg(&path);
        if independent {
            cmd.arg("--verdict");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["status"], "verified");
        assert_eq!(report["project_match"], "not_checked");
        assert_eq!(report["independent_verdict"], independent);
        assert_eq!(
            report["assurance"],
            if independent {
                "native_second_checker"
            } else {
                "native_replay"
            }
        );
        assert_eq!(report["obligation_digest"], artifact.obligation_digest);
        assert_eq!(report["model_digest"], artifact.model.digest().unwrap());
        assert_eq!(report["source_digest"], artifact.source_digest_hex());
        assert_eq!(
            report["requirement"],
            serde_json::to_value(&artifact.requirement).unwrap()
        );
    }
    let mut bad = artifact.clone();
    bad.source_digest[0] ^= 1;
    fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mesh-proof-replay"))
        .arg(&path)
        .arg("--verdict")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    // Corrupt the certificate while retaining the full obligation identity.
    // Re-serialize the typed artifact so the wire remains canonical.
    let mut wire = serde_json::to_value(&artifact).unwrap();
    wire["evidence"]["certificate"]["gate_roots"][0] = (u32::MAX).into();
    let bad: AdjacentArtifact = serde_json::from_value(wire).unwrap();
    fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
    for independent in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mesh-proof-replay"));
        cmd.arg(&path);
        if independent {
            cmd.arg("--verdict");
        }
        let out = cmd.output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("certificate"),
            "{:?}",
            out
        );
    }
}

#[test]
fn adjacent_dispatch_shape_is_not_a_positive_decision() {
    let (_, mut model, _, _) = fixture();
    assert!(checkpoint::eligible(&model).unwrap());
    // A different result with identical plan is still selected, but must
    // never receive a positive certificate or go to an alternate search.
    model.nodes[9] = Node::Binary {
        op: BinaryOp::Sub,
        lhs: 3,
        rhs: 8,
    };
    assert!(checkpoint::eligible(&model).unwrap());
    assert!(checkpoint::prove(&model).is_err());
    // The original guard equality is a structural prerequisite.
    model.nodes[15] = Node::Binary {
        op: BinaryOp::And,
        lhs: 13,
        rhs: 14,
    };
    assert!(!checkpoint::eligible(&model).unwrap());
    // Invalid node IDs are an error, not an ineligible route selection.
    model.actual = u32::MAX;
    assert!(matches!(
        checkpoint::eligible(&model),
        Err(checkpoint::Error::Model(_))
    ));
}

#[test]
fn reference_adjacent_request_binds_exact_original_source_model_and_queries() {
    use mesh_verify_core::adjacent_reference::{Error as ReferenceError, Request};
    let (requirement, model, bindings, source) = fixture();
    let bind = |requirement, model, bindings, source| {
        Request::new(requirement, model, bindings, source).unwrap()
    };
    let request = bind(requirement.clone(), model.clone(), bindings.clone(), source);
    let fresh = bind(requirement.clone(), model.clone(), bindings.clone(), source);
    request.check_fresh(&fresh).unwrap();
    assert_eq!(request.identity(), fresh.identity());
    assert_eq!(request.identity().len(), 64);
    let [product, signed] = request.queries();
    // Optional receipt of the actual generated synthetic obligations,
    // not an accepted solver result or source-bound compiler artifact.
    if let Some(directory) = std::env::var_os("MESH_REFERENCE_ADJACENT_QUERY_RECEIPT_DIR") {
        use std::io::Write as _;
        let directory = std::path::PathBuf::from(directory);
        for (name, text) in [
            ("product-bounds.smt2", product.as_str()),
            ("signed-adjacent.smt2", signed.as_str()),
            ("synthetic-request-identity.txt", request.identity()),
        ] {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(directory.join(name))
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
        }
    }
    assert!(product.starts_with("(set-logic QF_NRA)\n"));
    assert!(signed.starts_with("(set-logic QF_LIA)\n"));
    assert!(product.contains("(define-fun w () Real (* q d))"));
    assert!(signed.contains("(define-fun n () Int arg0)"));
    assert!(signed.contains("(define-fun d () Int arg1)"));
    // Ensure the *same* product implications proved over Reals appear
    // in the guarded linear integer overapproximation.
    let bridge = product
        .split_once("(assert (not ")
        .unwrap()
        .1
        .strip_suffix("))\n(check-sat)\n")
        .unwrap();
    assert!(signed.contains(bridge));
    assert!(signed.contains("(assert (or (not actual_defined) (not expected_defined)"));
    assert!(signed.contains("(and (not inactive) (distinct p (ite (= r 0) (- q 1) q)))"));
    for query in request.queries() {
        let mut depth = 0;
        for byte in query.bytes() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    assert!(depth >= 0);
                }
                _ => {}
            }
        }
        assert_eq!(depth, 0);
        assert!(query.ends_with("(check-sat)\n"));
    }
    let mut changed_source = source;
    changed_source[0] ^= 1;
    let source_mutant = bind(
        requirement.clone(),
        model.clone(),
        bindings.clone(),
        changed_source,
    );
    let mut changed_req = requirement.clone();
    changed_req.requirement_digest = "c".repeat(64);
    let req_mutant = bind(changed_req, model.clone(), bindings.clone(), source);
    let mut changed_bindings = bindings.clone();
    changed_bindings.frames[0].source_name.push_str("_changed");
    let binding_mutant = bind(requirement.clone(), model.clone(), changed_bindings, source);
    for mutant in [source_mutant, req_mutant, binding_mutant] {
        assert_ne!(mutant.identity(), request.identity());
        assert!(matches!(
            request.check_fresh(&mutant),
            Err(ReferenceError::ProjectMismatch)
        ));
    }

    // Parameter identities are structural, not names or fixed positions.
    let mut swapped = model.clone();
    let swap = |id: &mut u32| {
        if *id < 2 {
            *id = 1 - *id;
        }
    };
    for node in swapped.nodes.iter_mut().skip(2) {
        match node {
            Node::Unary { arg, .. } => swap(arg),
            Node::Binary { lhs, rhs, .. } | Node::Division { lhs, rhs, .. } => {
                swap(lhs);
                swap(rhs);
            }
            Node::Select { condition, yes, no } => {
                swap(condition);
                swap(yes);
                swap(no);
            }
            _ => {}
        }
    }
    let swapped = bind(requirement, swapped, bindings, source);
    assert!(swapped.queries()[1].contains("(define-fun n () Int arg1)"));
    assert_ne!(swapped.identity(), request.identity());
    assert!(matches!(
        request.check_fresh(&swapped),
        Err(ReferenceError::ProjectMismatch)
    ));
}

#[test]
fn reference_adjacent_exact_shape_refuses_mutated_or_unaccounted_nodes() {
    use mesh_verify_core::adjacent_reference::{Error as ReferenceError, Request};
    let (requirement, model, bindings, source) = fixture();
    for (index, replacement) in [
        (
            9,
            Node::Binary {
                op: BinaryOp::Sub,
                lhs: 3,
                rhs: 8,
            },
        ),
        (
            5,
            Node::Binary {
                op: BinaryOp::Lt,
                lhs: 1,
                rhs: 2,
            },
        ),
        (
            20,
            Node::Binary {
                op: BinaryOp::Sub,
                lhs: 19,
                rhs: 12,
            },
        ),
    ] {
        let mut mutant = model.clone();
        mutant.nodes[index] = replacement;
        assert!(mutant.validate().is_ok());
        assert!(matches!(
            Request::new(requirement.clone(), mutant, bindings.clone(), source),
            Err(ReferenceError::Ineligible)
        ));
    }
    let mut extra = model;
    extra.nodes.push(Node::Int(7));
    let mut trace = bindings;
    trace.frames[1].end += 1;
    assert!(extra.validate().is_ok());
    trace.validate(&extra).unwrap();
    assert!(matches!(
        Request::new(requirement, extra, trace, source),
        Err(ReferenceError::Ineligible)
    ));
}

#[test]
fn reference_request_wire_is_canonical_bounded_and_never_proof_evidence() {
    use mesh_verify_core::adjacent_reference::{self, Error as ReferenceError, Request};
    let (requirement, model, bindings, source) = fixture();
    assert!(adjacent_reference::eligible(&model).unwrap());
    let request =
        Request::new(requirement.clone(), model.clone(), bindings.clone(), source).unwrap();
    let bytes = request.encode().unwrap();
    let fresh = Request::decode(&bytes).unwrap();
    request.check_fresh(&fresh).unwrap();
    assert_eq!(fresh.queries(), request.queries());
    assert_eq!(fresh.encode().unwrap(), bytes);
    // The v1 identity from the previously proved request is retained.
    assert_eq!(
        request.identity(),
        "e68fdb535641ff9ff854fab39bcfd5fa3a963276de2b379c08a9159c852c9c2d"
    );
    let report = request.report().unwrap();
    assert_eq!(report.requirement, requirement);
    assert_eq!(report.model_digest, model.digest().unwrap());
    assert_eq!(report.request_digest, request.identity());
    assert_eq!(report.solver_version, "4.15.7");
    assert!(!report.independent_verdict);
    assert!(AdjacentArtifact::decode(&bytes).is_err());
    assert!(replay::Artifact::decode(&bytes).is_err());
    // Actual standalone native proof dispatch must not treat even a
    // canonical, internally valid reference request as positive evidence.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "mesh-reference-request-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let path = directory.join("reference-request.json");
    std::fs::write(&path, &bytes).unwrap();
    for independent in [false, true] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_mesh-proof-replay"));
        command.arg(&path);
        if independent {
            command.arg("--verdict");
        }
        let output = command.output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr)
            .contains("unsupported native proof artifact format"));
    }

    let mut padded = bytes.clone();
    padded.push(b'\n');
    assert!(matches!(
        Request::decode(&padded),
        Err(ReferenceError::Replay(ReplayError::NonCanonical))
    ));
    let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for (field, value) in [
        ("request_version", serde_json::json!(2)),
        ("solver_version", serde_json::json!("unqualified")),
        ("request_digest", serde_json::json!("0".repeat(64))),
        ("queries", serde_json::json!(["(check-sat)", "(check-sat)"])),
        ("status", serde_json::json!("verified")),
        ("independent_verdict", serde_json::json!(true)),
    ] {
        let mut bad = wire.clone();
        bad[field] = value;
        assert!(Request::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    let mut oversized_requirement = requirement.clone();
    oversized_requirement.package = "a".repeat(adjacent_reference::MAX_REQUEST_BYTES);
    assert!(matches!(
        Request::new(
            oversized_requirement,
            model.clone(),
            bindings.clone(),
            source
        ),
        Err(ReferenceError::Replay(ReplayError::LimitExceeded {
            resource: "reference request bytes",
            ..
        }))
    ));
    let mut changed = source;
    changed[0] ^= 1;
    let mut bad = wire.clone();
    bad["source_digest"] = serde_json::json!(changed);
    assert!(matches!(
        Request::decode(&serde_json::to_vec(&bad).unwrap()),
        Err(ReferenceError::Replay(
            ReplayError::ObligationDigestMismatch
        ))
    ));
    // A correctly self-consistent changed source is still stale against
    // the original checked source. Decode does not confer authority.
    let changed = Request::new(requirement, model, bindings, changed).unwrap();
    let changed = Request::decode(&changed.encode().unwrap()).unwrap();
    assert!(matches!(
        request.check_fresh(&changed),
        Err(ReferenceError::ProjectMismatch)
    ));
    assert!(matches!(
        Request::decode(&vec![b' '; adjacent_reference::MAX_REQUEST_BYTES + 1]),
        Err(ReferenceError::Replay(ReplayError::LimitExceeded {
            resource: "reference request bytes",
            ..
        }))
    ));
    if let Some(directory) = std::env::var_os("MESH_REFERENCE_REQUEST_WIRE_RECEIPT_DIR") {
        use std::io::Write as _;
        let directory = std::path::PathBuf::from(directory);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join("synthetic-adjacent-reference-request.json"))
            .unwrap();
        file.write_all(&bytes).unwrap();
    }
}
