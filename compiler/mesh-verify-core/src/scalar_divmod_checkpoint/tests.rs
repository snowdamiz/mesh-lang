//! Source-only checkpoint regressions. No fixture law or source is changed.
//! The compact DAG is the same exact expression model used by the prior
//! signed-division core test, not a source-built compiler extraction.

use super::*;
use crate::scalar::Value;
use crate::scalar_circuit::{Circuit, CircuitError};

fn bin(op: BinaryOp, lhs: NodeId, rhs: NodeId) -> Node {
    Node::Binary { op, lhs, rhs }
}

fn select(condition: NodeId, yes: NodeId, no: NodeId) -> Node {
    Node::Select { condition, yes, no }
}

fn div(op: DivisionOp, lhs: NodeId, rhs: NodeId) -> Node {
    Node::Division { op, lhs, rhs }
}

fn round_up() -> Model {
    use BinaryOp::*;
    use DivisionOp::*;
    // Both exact Bind bodies and the unchanged source guard:
    // if n<=0 || d<=0 then 0 else 1+(n-1)/d
    // if n<=0 || d<=0 then 0 else if n%d==0 then n/d else n/d+1
    Model {
        inputs: vec![Sort::Int, Sort::Int],
        nodes: vec![
            Node::Input { index: 0 }, // 0: n
            Node::Input { index: 1 }, // 1: d
            Node::Int(0),             // 2
            Node::Int(1),             // 3
            bin(LtEq, 0, 2),          // 4
            bin(LtEq, 1, 2),          // 5
            bin(Or, 4, 5),            // 6: guard
            bin(Sub, 0, 3),           // 7: predecessor
            div(Quotient, 7, 1),      // 8
            bin(Add, 3, 8),           // 9: actual active
            select(6, 2, 9),          // 10: actual
            div(Remainder, 0, 1),     // 11
            bin(Eq, 11, 2),           // 12
            div(Quotient, 0, 1),      // 13
            bin(Add, 13, 3),          // 14
            select(12, 13, 14),       // 15: expected active
            select(6, 2, 15),         // 16: expected
        ],
        actual: 10,
        expected: 16,
    }
}

fn variable_values(n: i64, d: i64, q: i64, r: i64, previous: i64) -> [Value; 5] {
    [n, d, q, r, previous].map(Value::Int)
}

fn violated(derived: &Derived, index: usize, inputs: &[Value]) -> bool {
    let mut obligation = derived.model.clone();
    obligation.actual = derived.violations[index];
    match obligation.evaluate(inputs).unwrap() {
        (Value::Bool(value), Value::Bool(false)) => value,
        other => panic!("not a Boolean violation: {other:?}"),
    }
}

fn assert_unverified(model: &Model) {
    assert!(matches!(prove(model), Err(Error::Unverified)));
}

#[test]
fn exact_bind_round_up_model_checkpoint_and_independent_replay() {
    use sha2::{Digest, Sha256};
    // Tie the hand-built expression model to the exact retained source
    // fixture bytes. This is not a substitute for compiler extraction.
    for (bytes, expected_hash) in [
        (
            include_bytes!("../../../meshc/tests/fixtures/laws/bind-quota-arithmetic/round_up.mpl")
                .as_slice(),
            "d653af6ba1de738f7bb4214a88371aa9f365e4f6268a78f4c6e20800598552f1",
        ),
        (
            include_bytes!("../../../meshc/tests/fixtures/laws/bind-quota-arithmetic/round_up.law")
                .as_slice(),
            "382fab92444062c329da7bfb5bd8ce0320be5931f6c9e64858c041eaca0d3e98",
        ),
        (
            include_bytes!(
                "../../../meshc/tests/fixtures/laws/bind-quota-arithmetic/round_up.test.mpl"
            )
            .as_slice(),
            "27a97326fb4009556aeebc88a5c5070bef7f9fe4d45f10fb1898b3cf4f6eeade",
        ),
    ] {
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected_hash);
    }
    let model = round_up();
    let original_digest = model.digest().unwrap();
    for (n, d) in [
        (0, 0),
        (-1, 1),
        (1, -1),
        (1, 1),
        (1, i64::MAX),
        (1000, 1000),
        (1001, 1000),
        (i64::MAX, 1),
        (i64::MAX, i64::MAX),
        (i64::MAX, 1_000_000_000),
        (i64::MIN, -1),
    ] {
        let expected = if n <= 0 || d <= 0 {
            0
        } else {
            ((n as i128 + d as i128 - 1) / d as i128) as i64
        };
        let values = [Value::Int(n), Value::Int(d)];
        assert_eq!(
            model.evaluate(&values).unwrap(),
            (Value::Int(expected), Value::Int(expected))
        );
    }
    let evidence = prove(&model).unwrap();
    assert_eq!(evidence.original_model_digest(), original_digest.as_str());
    assert_eq!(
        evidence.plan(),
        &Plan {
            numerator: 0,
            divisor: 1,
            predecessor: 7,
            quotient: 13,
            remainder: 11,
            predecessor_quotient: 8,
            actual_guard: 6,
            expected_guard: 6,
            active_when: false,
            actual_active: 9,
            expected_active: 15,
            actual_inactive: 2,
            expected_inactive: 2,
        }
    );
    let derived = derive(&model).unwrap();
    assert!(!derived.model.has_division());
    assert!(model.nodes.len() + derived.model.nodes.len() <= MAX_NODES);
    assert!(derived.build_steps < MAX_BUILD_STEPS);
    check(&model, &evidence).unwrap();
    check_independent(&model, &evidence).unwrap();
    let bytes = encode(&model, &evidence).unwrap();
    let decoded = decode(&model, &bytes).unwrap();
    assert_eq!(decoded, evidence);
    check_independent(&model, &decoded).unwrap();
    // A checkpoint is deliberately not a v2/v3 native proof artifact.
    assert!(crate::replay::Artifact::decode(&bytes).is_err());
    assert_eq!(model.digest().unwrap(), original_digest);
    // The real law's extraction and project binding are NOT exercised here.
    // When the hosted test is authorized, an existing receipt directory
    // can retain the original model and checkpoint bytes independently.
    if let Some(dir) = std::env::var_os("MESH_DIVMOD_CHECKPOINT_RECEIPT_DIR") {
        let dir = std::path::PathBuf::from(dir);
        let original_bytes = serde_json::to_vec(&model).unwrap();
        std::fs::write(dir.join("round_up-original-model.json"), &original_bytes).unwrap();
        std::fs::write(dir.join("round_up-model-checkpoint-v1.json"), &bytes).unwrap();
        eprintln!(
            "original_model_sha256={:x} checkpoint_sha256={:x}",
            Sha256::digest(&original_bytes),
            Sha256::digest(&bytes)
        );
    }
    eprintln!(
        "round_up model-only checkpoint: digest={} nodes={} gate_roots={} evidence_bytes={}",
        evidence.original_model_digest(),
        evidence.certificate().nodes.len(),
        evidence.certificate().gate_roots.len(),
        bytes.len()
    );
}

#[test]
fn structural_identity_checks_duplicate_guards_and_active_polarity() {
    let mut model = round_up();
    // Separate nodes, like independently lowered actual/expected roots.
    model.nodes.push(Node::Int(0)); // 17
    model.nodes.push(bin(BinaryOp::LtEq, 0, 17)); // 18
    model.nodes.push(bin(BinaryOp::LtEq, 1, 17)); // 19
    model.nodes.push(bin(BinaryOp::Or, 18, 19)); // 20
    model.nodes.push(div(DivisionOp::Quotient, 0, 1)); // 21: duplicate q
    model.nodes.push(bin(BinaryOp::Add, 21, 3)); // 22
    model.nodes.push(select(12, 13, 22)); // 23
    model.nodes.push(select(20, 17, 23)); // 24
    model.expected = 24;
    let evidence = prove(&model).unwrap();
    assert_eq!(
        (evidence.plan().actual_guard, evidence.plan().expected_guard),
        (6, 20)
    );
    check_independent(&model, &evidence).unwrap();

    // The theorem may be used on the yes branch of the negated guard.
    model.nodes.push(Node::Unary {
        op: UnaryOp::Not,
        arg: 6,
    }); // 25
    model.nodes.push(Node::Unary {
        op: UnaryOp::Not,
        arg: 20,
    }); // 26
    model.nodes.push(select(25, 9, 2)); // 27
    model.nodes.push(select(26, 23, 17)); // 28
    model.actual = 27;
    model.expected = 28;
    let evidence = prove(&model).unwrap();
    assert!(evidence.plan().active_when);
    check_independent(&model, &evidence).unwrap();
}

#[test]
fn malformed_and_unmodeled_arithmetic_is_not_admitted() {
    let original = round_up();
    let mut wrong_decrement = original.clone();
    wrong_decrement.nodes[3] = Node::Int(2);
    let mut wrong_divisor = original.clone();
    wrong_divisor.nodes[8] = div(DivisionOp::Quotient, 7, 3);
    let mut wrong_numerator = original.clone();
    wrong_numerator.nodes[13] = div(DivisionOp::Quotient, 3, 1);
    let mut mismatched_guard = original.clone();
    mismatched_guard.nodes[16] = select(4, 2, 15);
    let mut partial_guard = original.clone();
    partial_guard.nodes[16] = select(12, 2, 15);
    let mut fourth_division = original.clone();
    fourth_division.nodes.push(div(DivisionOp::Quotient, 0, 3));
    let mut both_sides_partial = original.clone();
    both_sides_partial.nodes[16] = select(6, 13, 15);
    for invalid in [
        wrong_decrement,
        wrong_divisor,
        wrong_numerator,
        mismatched_guard,
        partial_guard,
        fourth_division,
        both_sides_partial,
    ] {
        invalid.validate().unwrap();
        assert!(matches!(prove(&invalid), Err(Error::Ineligible(_))));
    }
    let mut malformed = original;
    malformed.nodes.push(div(DivisionOp::Remainder, 999, 1));
    assert!(matches!(prove(&malformed), Err(Error::Model(_))));
}

#[test]
fn exact_positivity_nonwrap_and_both_root_definedness_are_required() {
    use BinaryOp::*;
    let mut zero_divisor = round_up();
    zero_divisor.nodes[5] = bin(Lt, 1, 2); // d=0 now reaches both divisions.
    assert!(zero_divisor
        .evaluate(&[Value::Int(1), Value::Int(0)])
        .is_err());
    let derived = derive(&zero_divisor).unwrap();
    for abstract_value in [i64::MIN, 0, 1, i64::MAX] {
        let values = variable_values(1, 0, abstract_value, abstract_value, abstract_value);
        assert!(violated(&derived, 0, &values));
        assert!(violated(&derived, 1, &values));
        assert!(violated(&derived, 3, &values));
        assert!(!violated(&derived, 5, &values)); // residual alone would pass
    }
    assert_unverified(&zero_divisor);

    // Totality of one root must not hide undefinedness of the other.
    let mut only_expected = zero_divisor.clone();
    only_expected.nodes[10] = select(6, 2, 2);
    let mut only_actual = zero_divisor.clone();
    only_actual.nodes[16] = select(6, 2, 2);
    for (model, actual, expected) in [(only_expected, false, true), (only_actual, true, false)] {
        let derived = derive(&model).unwrap();
        let values = variable_values(1, 0, 0, 0, 0);
        assert_eq!(violated(&derived, 0, &values), actual);
        assert_eq!(violated(&derived, 1, &values), expected);
        assert_unverified(&model);
    }

    let mut zero_numerator = round_up();
    zero_numerator.nodes[4] = bin(Lt, 0, 2);
    assert!(violated(
        &derive(&zero_numerator).unwrap(),
        3,
        &variable_values(0, 1, 0, 0, 0)
    ));
    assert_unverified(&zero_numerator);

    let mut negative_numerator = round_up();
    negative_numerator.nodes[4] = bin(Eq, 0, 2);
    assert!(violated(
        &derive(&negative_numerator).unwrap(),
        3,
        &variable_values(-6, 3, -2, 0, -2)
    ));
    assert_unverified(&negative_numerator);

    let mut negative_divisor = round_up();
    negative_divisor.nodes[5] = bin(Eq, 1, 2);
    assert!(violated(
        &derive(&negative_divisor).unwrap(),
        3,
        &variable_values(6, -3, -2, 0, -1)
    ));
    assert_unverified(&negative_divisor);

    let mut signed_wrap = negative_numerator;
    signed_wrap.nodes[5] = bin(Eq, 1, 2);
    let (actual, expected) = signed_wrap
        .evaluate(&[Value::Int(i64::MIN), Value::Int(-1)])
        .unwrap();
    assert_eq!(expected, Value::Int(i64::MIN)); // real wrapping quotient
    assert_ne!(actual, expected);
    assert!(violated(
        &derive(&signed_wrap).unwrap(),
        3,
        &variable_values(i64::MIN, -1, i64::MIN, 0, -i64::MAX)
    ));
    assert_unverified(&signed_wrap);
}

fn forged_residual_only(model: &Model) -> Evidence {
    // An actually checked certificate of the weakened, residual-only model
    // must not be accepted as evidence of the original aggregate obligation.
    let derived = derive(model).unwrap();
    let mut weakened = derived.model.clone();
    weakened.actual = derived.violations[5];
    let Decision::Equivalent(certificate) =
        scalar_decision::decide_with_fuel(&weakened, derived.build_steps).unwrap()
    else {
        panic!("residual alone should be equivalent")
    };
    Evidence {
        format: CHECKPOINT_FORMAT.into(),
        version: CHECKPOINT_VERSION,
        original_model_digest: derived.digest,
        plan: derived.plan,
        certificate,
    }
}

#[test]
fn forged_omitted_definedness_premises_or_inactive_branch_fails_both_replays() {
    let mut undefined = round_up();
    undefined.nodes[5] = bin(BinaryOp::Lt, 1, 2);
    let mut negative = round_up();
    negative.nodes[4] = bin(BinaryOp::Eq, 0, 2);
    let mut wrong_inactive = round_up();
    wrong_inactive.nodes[16] = select(6, 3, 15);
    assert!(violated(
        &derive(&wrong_inactive).unwrap(),
        4,
        &variable_values(0, 1, 0, 0, 0)
    ));
    for invalid in [undefined, negative, wrong_inactive] {
        assert_unverified(&invalid);
        let forged = forged_residual_only(&invalid);
        assert!(check(&invalid, &forged).is_err());
        assert!(check_independent(&invalid, &forged).is_err());
    }
}

#[test]
fn false_result_stale_model_and_forged_plan_or_certificate_refuse() {
    let model = round_up();
    let evidence = prove(&model).unwrap();
    let mut semantically_same = model.clone();
    semantically_same.nodes.push(Node::Bool(true)); // exact model changed, unused node
    assert!(matches!(
        check(&semantically_same, &evidence),
        Err(Error::Identity)
    ));
    assert!(matches!(
        check_independent(&semantically_same, &evidence),
        Err(Error::Identity)
    ));
    let mut false_result = model.clone();
    false_result.nodes[14] = bin(BinaryOp::Add, 13, 2); // q+0, not q+1
    assert_eq!(
        false_result
            .evaluate(&[Value::Int(1), Value::Int(2)])
            .unwrap(),
        (Value::Int(1), Value::Int(0))
    );
    assert_unverified(&false_result);
    assert!(matches!(
        check(&false_result, &evidence),
        Err(Error::Identity)
    ));
    assert!(matches!(
        check_independent(&false_result, &evidence),
        Err(Error::Identity)
    ));

    let mutations: [fn(&mut Evidence); 8] = [
        |e: &mut Evidence| e.plan.numerator = 1,
        |e: &mut Evidence| e.plan.divisor = 0,
        |e: &mut Evidence| e.plan.predecessor = 0,
        |e: &mut Evidence| e.plan.active_when = true,
        |e: &mut Evidence| e.plan.actual_inactive = e.plan.actual_active,
        |e: &mut Evidence| e.original_model_digest = "0".repeat(64),
        |e: &mut Evidence| e.version = CHECKPOINT_VERSION + 1,
        |e: &mut Evidence| e.format = "mesh-native-replay".into(),
    ];
    for mutation in mutations {
        let mut forged = evidence.clone();
        mutation(&mut forged);
        assert!(matches!(check(&model, &forged), Err(Error::Identity)));
        assert!(matches!(
            check_independent(&model, &forged),
            Err(Error::Identity)
        ));
    }

    let mut forged = evidence.clone();
    forged.certificate.gate_roots[0] = u32::MAX;
    assert!(check(&model, &forged).is_err());
    assert!(check_independent(&model, &forged).is_err());
    let mut forged = evidence.clone();
    forged.certificate.nodes.push(scalar_certificate::BddNode {
        var: 0,
        low: u32::MAX,
        high: 0,
    });
    assert!(check(&model, &forged).is_err());
    assert!(check_independent(&model, &forged).is_err());
    let mut forged = evidence.clone();
    forged.certificate.gate_roots.pop();
    assert!(check(&model, &forged).is_err());
    assert!(check_independent(&model, &forged).is_err());
    let mut forged = evidence.clone();
    *forged.certificate.gate_roots.last_mut().unwrap() = scalar_certificate::TRUE;
    assert!(check(&model, &forged).is_err());
    assert!(check_independent(&model, &forged).is_err());

    let bytes = encode(&model, &evidence).unwrap();
    let mut noncanonical = bytes.clone();
    noncanonical.push(b' ');
    assert!(matches!(
        decode(&model, &noncanonical),
        Err(Error::NonCanonical)
    ));
    assert!(decode(&model, b"{").is_err());
    let mut unknown = serde_json::to_value(&evidence).unwrap();
    unknown
        .as_object_mut()
        .unwrap()
        .insert("assumed_premise".into(), serde_json::Value::Bool(true));
    assert!(decode(&model, &serde_json::to_vec(&unknown).unwrap()).is_err());
    assert!(decode(&false_result, &bytes).is_err());
}

#[test]
fn single_aggregate_construction_budget_and_limits_fail_closed() {
    let model = round_up();
    assert!(matches!(
        derive_with_fuel(&model, Fuel(0)),
        Err(Error::Limit("build steps"))
    ));
    let derived = derive(&model).unwrap();
    let spent = MAX_BUILD_STEPS - derived.build_steps;
    let exhausted = derive_with_fuel(&model, Fuel(spent)).unwrap();
    assert_eq!(exhausted.build_steps, 0);
    assert_eq!(exhausted.model, derived.model);
    assert!(matches!(
        scalar_decision::decide_with_fuel(&exhausted.model, exhausted.build_steps),
        Err(DecisionError::Circuit(CircuitError::LimitExceeded { .. }))
    ));
    let evidence = prove(&model).unwrap();
    assert!(scalar_certificate::check_mode_with_fuel(
        &exhausted.model,
        evidence.certificate(),
        CircuitMode::Legacy,
        0
    )
    .is_err());
    assert!(scalar_independent::check_mode_with_fuel(
        &exhausted.model,
        evidence.certificate(),
        CircuitMode::Legacy,
        0
    )
    .is_err());
    assert!(Circuit::build_mode_with_fuel(
        &derived.model,
        CircuitMode::Legacy,
        MAX_BUILD_STEPS + 1
    )
    .is_err());

    let mut too_many_inputs = model.clone();
    too_many_inputs
        .inputs
        .resize(MAX_INPUT_BITS / 64, Sort::Int);
    too_many_inputs.validate().unwrap();
    assert!(matches!(
        derive(&too_many_inputs),
        Err(Error::Limit("aggregate input bits"))
    ));
    let mut too_many_nodes = model;
    too_many_nodes.nodes.resize(MAX_NODES, Node::Int(0));
    too_many_nodes.validate().unwrap();
    assert!(matches!(
        derive(&too_many_nodes),
        Err(Error::Limit("aggregate model nodes"))
    ));
}
