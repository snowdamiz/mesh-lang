//! Core-only translation of both exact Bind quota expression trees.
//! The compiler fixture retains the source and law; this hand-built model
//! and detached artifact do not claim checked project source identity.
use mesh_verify_core::replay::{Artifact, Requirement};
use mesh_verify_core::scalar::Value;
use mesh_verify_core::scalar_circuit::CircuitMode;
use mesh_verify_core::scalar_decision::{decide_result, Decision};
use mesh_verify_core::scalar_independent;
use sha2::{Digest, Sha256};

#[path = "support/reserve_budget_model.rs"]
mod reserve_fixture;
use reserve_fixture::reserve_budget;

fn requirement() -> Requirement {
    // Exact isolated-package law inventory identity from the retained old-pin
    // native receipt. For detached evidence this is only an opaque identity.
    Requirement {
        package: "m17-reserve-budget".into(),
        module: "IngestQuota".into(),
        function: "reserve_budget".into(),
        arity: 3,
        signature: "(Int, Int, Int) -> Int".into(),
        access: "public".into(),
        requirement_digest: "f248e4a2456d3a06854eeb1dba3efdeaab22138d60946e6a0cb558f50a63a0f4"
            .into(),
    }
}

#[test]
fn exact_bind_reserve_budget_model_and_detached_replay() {
    let model = reserve_budget(false);
    for (limit, used, bytes, result) in [
        (10, 4, 6, 10),
        (10, 4, 7, -1),
        (i64::MAX, i64::MAX, 1, -1),
        (i64::MAX, i64::MAX - 1, 1, i64::MAX),
        (i64::MIN, 0, 0, -1),
        (10, 11, 0, -1),
        (0, 0, 0, 0),
    ] {
        let args = [Value::Int(limit), Value::Int(used), Value::Int(bytes)];
        assert_eq!(
            model.evaluate(&args).unwrap(),
            (Value::Int(result), Value::Int(result))
        );
    }

    let (mode, decision) = decide_result(&model).unwrap();
    assert_eq!(mode, CircuitMode::Factored);
    let Decision::Equivalent(cert) = decision else {
        panic!("exact reserve_budget model must prove equivalence");
    };
    // Search has already checked the primary certificate against the model.
    println!(
        "reserve_budget mode={mode:?} bdd_nodes={} gate_roots={} model_digest={}",
        cert.nodes.len(),
        cert.gate_roots.len(),
        model.digest().unwrap()
    );
    let artifact = Artifact::new_with_mode(requirement(), model.clone(), cert, mode).unwrap();
    let bytes = artifact.encode().unwrap();
    let decoded = Artifact::decode(&bytes).unwrap();
    assert_eq!(decoded.evidence_mode().unwrap(), mode);
    assert_eq!(decoded.model, model);
    assert_eq!(decoded.requirement, requirement());
    assert!(decoded.bindings.is_none());
    // This is detached equivalence, not a regenerated compiler binding.
    scalar_independent::check_mode(
        &decoded.model,
        &decoded.certificate,
        decoded.evidence_mode().unwrap(),
    )
    .unwrap();
    println!(
        "reserve_budget detached artifact bytes={} sha256={:x} obligation_digest={}",
        bytes.len(),
        Sha256::digest(&bytes),
        decoded.obligation_digest
    );
    if let Some(dir) = std::env::var_os("MESH_FACTORING_RECEIPT_DIR") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("reserve_budget-model-v3.mesh-proof.json"),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn exact_bind_reserve_budget_false_boundary_has_concrete_witness() {
    let model = reserve_budget(true);
    let (mode, decision) = decide_result(&model).unwrap();
    assert_eq!(mode, CircuitMode::Factored);
    let Decision::Different {
        inputs,
        actual,
        expected,
    } = decision
    else {
        panic!("inclusive comparison must reject the exact admission boundary");
    };
    assert_eq!(model.evaluate(&inputs).unwrap(), (actual, expected));
    let [Value::Int(limit), Value::Int(used), Value::Int(bytes)] = inputs.as_slice() else {
        panic!("wrong witness sorts");
    };
    assert!(*limit >= 0 && *used >= 0 && *bytes >= 0);
    assert_eq!(*limit as i128, *used as i128 + *bytes as i128);
    assert_eq!(actual, Value::Int(-1));
    assert_eq!(expected, Value::Int(*limit));
    println!(
        "reserve_budget false boundary witness={inputs:?} actual={actual:?} expected={expected:?}"
    );
}
