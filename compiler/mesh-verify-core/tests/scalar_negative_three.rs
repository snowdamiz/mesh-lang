use mesh_verify_core::scalar::{BinaryOp, Model, Node, Sort, Value};
use mesh_verify_core::scalar_decision::{decide, Decision};
use mesh_verify_core::{scalar_certificate, scalar_independent};

fn zero_comparison(commuted: bool, expected_is_zero: bool) -> Model {
    let (lhs, rhs) = if commuted { (1, 0) } else { (0, 1) };
    Model {
        inputs: vec![Sort::Int],
        nodes: vec![
            Node::Input { index: 0 },
            Node::Int(-3),
            Node::Binary {
                op: BinaryOp::Mul,
                lhs,
                rhs,
            },
            Node::Int(0),
            Node::Binary {
                op: BinaryOp::Eq,
                lhs: 2,
                rhs: 3,
            },
            Node::Binary {
                op: BinaryOp::Eq,
                lhs: 0,
                rhs: 3,
            },
            Node::Bool(false),
        ],
        actual: 4,
        expected: if expected_is_zero { 5 } else { 6 },
    }
}

#[test]
fn negative_three_zero_comparison_fits_native_budget() {
    for commuted in [false, true] {
        let model = zero_comparison(commuted, true);
        let Decision::Equivalent(cert) = decide(&model).unwrap() else {
            panic!("multiplication by odd -3 is invertible modulo 2^64");
        };
        assert!(cert.nodes.len() > 64);
        assert!(cert.gate_roots.len() > 64);
        scalar_certificate::check(&model, &cert).unwrap();
        scalar_independent::check(&model, &cert).unwrap();
        println!(
            "commuted={commuted}: {} BDD nodes, {} gate roots",
            cert.nodes.len(),
            cert.gate_roots.len()
        );

        let model = zero_comparison(commuted, false);
        let Decision::Different {
            inputs,
            actual,
            expected,
        } = decide(&model).unwrap()
        else {
            panic!("zero is a witness");
        };
        assert_eq!(inputs, vec![Value::Int(0)]);
        assert_eq!((actual, expected), (Value::Bool(true), Value::Bool(false)));
        assert_eq!(model.evaluate(&inputs).unwrap(), (actual, expected));
    }
}

// Actual project-bound artifact issued by meshc at 9845c371c2fb5e77e6e399e22bafff8015fdb5fc.
// scaled(a,b) = ((if a then 1 else 2) + (if b then 4 else 8)) * -3 < -15;
// its law is !a || !b. Keep the original canonical bytes, including positions.
#[test]
fn historical_v2_negative_three_artifact_and_current_issuance() {
    use mesh_verify_core::replay::Artifact;
    use mesh_verify_core::scalar_circuit::CircuitProfile;
    use mesh_verify_core::scalar_decision::decide_for_profile;

    let bytes = include_bytes!("fixtures/scalar-v2-negative-three.json");
    let old = Artifact::decode(bytes).unwrap();
    assert_eq!(old.circuit_profile().unwrap(), CircuitProfile::V2);
    assert_eq!(old.encode().unwrap(), bytes);
    assert_eq!(old.certificate.nodes.len(), 6);
    assert_eq!(old.certificate.gate_roots.len(), 655);
    scalar_certificate::check_for_profile(&old.model, &old.certificate, CircuitProfile::V2)
        .unwrap();
    scalar_independent::check_for_profile(&old.model, &old.certificate, CircuitProfile::V2)
        .unwrap();
    let Decision::Equivalent(legacy) = decide_for_profile(&old.model, CircuitProfile::V2).unwrap()
    else {
        panic!("historical ordinary proof");
    };
    assert_eq!(legacy, old.certificate);

    let Decision::Equivalent(current) = decide(&old.model).unwrap() else {
        panic!("current ordinary proof");
    };
    assert_ne!(current.gate_roots.len(), legacy.gate_roots.len());
    scalar_independent::check(&old.model, &current).unwrap();
    let artifact = Artifact::new_bound(
        old.requirement.clone(),
        old.model.clone(),
        current,
        old.bindings.clone().unwrap(),
    )
    .unwrap();
    assert_eq!(artifact.circuit_profile().unwrap(), CircuitProfile::V3);
    assert_eq!(artifact.obligation_digest, old.obligation_digest);
    let encoded = artifact.encode().unwrap();
    let header: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(header["evidence_version"], 3);
    assert_eq!(header["verifier_version"], 3);
    assert_eq!(
        Artifact::decode(&encoded).unwrap().encode().unwrap(),
        encoded
    );
    assert_eq!(
        decide(&old.model).unwrap(),
        Decision::Equivalent(artifact.certificate)
    );
}
