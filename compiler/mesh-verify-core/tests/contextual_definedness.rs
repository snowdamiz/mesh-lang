#[path = "support/contextual_definedness.rs"]
mod contextual;

use contextual::*;
use mesh_verify_core::scalar::{BinaryOp, DivisionOp, Sort, UnaryOp, Value as Scalar};

const INT: Shape = Shape::Scalar(Sort::Int);
const BOOL: Shape = Shape::Scalar(Sort::Bool);

fn identity() -> Identity {
    Identity {
        requirement: "fixture-only".into(),
        model: [1; 32],
    }
}
fn int(n: i64) -> Expr {
    Expr::Literal(Scalar::Int(n))
}
fn boolean(b: bool) -> Expr {
    Expr::Literal(Scalar::Bool(b))
}
fn parameter(i: usize) -> Expr {
    Expr::Local(Local::Parameter(i))
}
fn div(op: DivisionOp, left: Expr, right: Expr) -> Expr {
    Expr::Binary(Op::Division(op), Box::new(left), Box::new(right))
}
fn binary(op: BinaryOp, left: Expr, right: Expr) -> Expr {
    Expr::Binary(Op::Binary(op), Box::new(left), Box::new(right))
}
fn select(cond: Expr, yes: Expr, no: Expr) -> Expr {
    Expr::Select(Box::new(cond), Box::new(yes), Box::new(no))
}
fn definition(params: Vec<Shape>, result: Shape, body: Expr) -> Definition {
    Definition {
        params,
        result,
        body,
    }
}
fn simple(actual: Expr, expected: Expr) -> Model {
    Model::new(
        identity(),
        vec![
            definition(vec![], INT, actual),
            definition(vec![], INT, expected),
        ],
        0,
        1,
        None,
    )
    .unwrap()
}
fn same(n: i64) -> Observation {
    let value = Value::Scalar(Scalar::Int(n));
    Observation::Compared {
        actual: value.clone(),
        expected: value,
    }
}

#[test]
fn signed_edges_delegate_to_q2_scalar_semantics() {
    for (n, d, q, r) in [
        (-7, 3, -2, -1),
        (7, -3, -2, 1),
        (-7, -3, 2, -1),
        (i64::MIN, -1, i64::MIN, 0),
        (i64::MIN, i64::MIN, 1, 0),
        (i64::MAX, i64::MIN, 0, i64::MAX),
    ] {
        for (op, expected) in [(DivisionOp::Quotient, q), (DivisionOp::Remainder, r)] {
            let model = simple(div(op, int(n), int(d)), int(expected));
            assert_eq!(model.observe(model.identity(), &[]), Ok(same(expected)));
        }
    }
}

#[test]
fn eager_ignored_arguments_bindings_and_discarded_statements_are_not_erased() {
    for op in [DivisionOp::Quotient, DivisionOp::Remainder] {
        let bad = || div(op, int(1), int(0));
        let model = Model::new(
            identity(),
            vec![
                definition(vec![INT], INT, int(7)),
                definition(vec![], INT, Expr::Call(0, vec![bad()])),
                definition(vec![], INT, int(7)),
            ],
            1,
            2,
            None,
        )
        .unwrap();
        assert_eq!(
            model.observe(model.identity(), &[]),
            Err(Error::Undefined(Root::Actual))
        );
        for expr in [
            Expr::Let(Local::Generated(0), Box::new(bad()), Box::new(int(7))),
            Expr::Block(vec![bad(), int(7)]),
        ] {
            let model = simple(expr, int(7));
            assert_eq!(
                model.observe(model.identity(), &[]),
                Err(Error::Undefined(Root::Actual))
            );
        }

        let model = simple(select(boolean(false), bad(), int(7)), int(7));
        assert_eq!(model.observe(model.identity(), &[]), Ok(same(7)));
        let model = simple(select(boolean(true), int(7), bad()), int(7));
        assert_eq!(model.observe(model.identity(), &[]), Ok(same(7)));
        let model = simple(int(7), bad());
        assert_eq!(
            model.observe(model.identity(), &[]),
            Err(Error::Undefined(Root::Expected))
        );
    }
}

#[test]
fn premise_checked_before_selecting_domain_and_guards_check_actual_denominator() {
    let nonzero = || binary(BinaryOp::NotEq, parameter(0), int(0));
    let actual = || div(DivisionOp::Quotient, int(7), parameter(0));
    let build = |pred, target| {
        Model::new(
            identity(),
            vec![
                definition(vec![INT], BOOL, pred),
                definition(vec![INT], INT, target),
                definition(vec![INT], INT, int(3)),
            ],
            1,
            2,
            Some(0),
        )
        .unwrap()
    };
    let model = build(nonzero(), actual());
    let zero = [Value::Scalar(Scalar::Int(0))];
    let two = [Value::Scalar(Scalar::Int(2))];
    assert_eq!(
        model.observe(model.identity(), &zero),
        Ok(Observation::OutsideDomain)
    );
    assert_eq!(model.observe(model.identity(), &two), Ok(same(3)));
    let model = build(binary(BinaryOp::Eq, parameter(0), int(0)), actual());
    assert_eq!(
        model.observe(model.identity(), &zero),
        Err(Error::Undefined(Root::Actual))
    );
    let model = build(
        nonzero(),
        div(
            DivisionOp::Quotient,
            int(7),
            binary(BinaryOp::Sub, parameter(0), int(2)),
        ),
    );
    assert_eq!(
        model.observe(model.identity(), &two),
        Err(Error::Undefined(Root::Actual))
    );
    // A false *value* cannot exempt an undefined eager premise.
    let bad_premise = Expr::Block(vec![actual(), boolean(false)]);
    let model = build(bad_premise, int(3));
    assert_eq!(
        model.observe(model.identity(), &zero),
        Err(Error::Undefined(Root::Premise))
    );
    let model = build(
        select(
            nonzero(),
            binary(BinaryOp::Eq, actual(), int(3)),
            boolean(false),
        ),
        int(3),
    );
    assert_eq!(
        model.observe(model.identity(), &zero),
        Ok(Observation::OutsideDomain)
    );
    assert_eq!(model.observe(model.identity(), &two), Ok(same(3)));
}

fn record() -> Record {
    Record {
        package: "fixture".into(),
        module: "Example".into(),
        name: "Pair".into(),
        fields: vec![("left".into(), Sort::Int), ("right".into(), Sort::Int)],
    }
}

#[test]
fn exact_record_owner_and_field_order_and_eager_initializers() {
    let record = record();
    let project = |record: Record, index| Expr::Field(record, index, Box::new(parameter(0)));
    let shape = Shape::Record(record.clone());
    let model = Model::new(
        identity(),
        vec![
            definition(vec![shape.clone()], INT, project(record.clone(), 1)),
            definition(vec![shape.clone()], INT, int(7)),
        ],
        0,
        1,
        None,
    )
    .unwrap();
    let args = [Value::Record(
        record.clone(),
        vec![Scalar::Int(9), Scalar::Int(7)],
    )];
    assert_eq!(model.observe(model.identity(), &args), Ok(same(7)));

    for wrong in [
        Record {
            module: "Other".into(),
            ..record.clone()
        },
        Record {
            fields: record.fields.iter().rev().cloned().collect(),
            ..record.clone()
        },
    ] {
        assert_eq!(
            model.observe(
                model.identity(),
                &[Value::Record(
                    wrong.clone(),
                    vec![Scalar::Int(9), Scalar::Int(7)]
                )]
            ),
            Err(Error::InvalidModel),
        );
        assert!(matches!(
            Model::new(
                identity(),
                vec![
                    definition(vec![shape.clone()], INT, project(wrong, 1)),
                    definition(vec![shape.clone()], INT, int(7)),
                ],
                0,
                1,
                None,
            ),
            Err(Error::InvalidModel)
        ));
    }
    let object = Expr::Record(
        record.clone(),
        vec![int(9), div(DivisionOp::Remainder, int(1), int(0))],
    );
    let model = simple(Expr::Field(record, 0, Box::new(object)), int(9));
    assert_eq!(
        model.observe(model.identity(), &[]),
        Err(Error::Undefined(Root::Actual))
    );
}

#[test]
fn stale_identity_and_invalid_unselected_subtree_are_refused() {
    let model = simple(Expr::Unary(UnaryOp::Neg, Box::new(int(-7))), int(7));
    assert_eq!(model.observe(model.identity(), &[]), Ok(same(7)));
    for stale in [
        Identity {
            model: [0; 32],
            ..identity()
        },
        Identity {
            requirement: "changed-premise".into(),
            ..identity()
        },
    ] {
        assert_eq!(model.observe(&stale, &[]), Err(Error::StaleIdentity));
    }
    assert!(matches!(
        Model::new(
            identity(),
            vec![
                definition(vec![], INT, select(boolean(false), parameter(0), int(7))),
                definition(vec![], INT, int(7)),
            ],
            0,
            1,
            None,
        ),
        Err(Error::InvalidModel)
    ));
}

#[test]
fn selected_short_circuit_rhs_checks_definedness_and_branch_value() {
    for op in [DivisionOp::Quotient, DivisionOp::Remainder] {
        let rhs_true = match op {
            DivisionOp::Quotient => 4,
            DivisionOp::Remainder => 0,
        };
        for conjunction in [true, false] {
            let rhs = binary(BinaryOp::Eq, div(op, int(8), parameter(1)), int(rhs_true));
            let condition = if conjunction {
                select(parameter(0), rhs, boolean(false))
            } else {
                select(parameter(0), boolean(true), rhs)
            };
            let model = Model::new(
                identity(),
                vec![
                    definition(vec![BOOL, INT], INT, select(condition, int(17), int(29))),
                    definition(vec![BOOL, INT], INT, int(17)),
                ],
                0,
                1,
                None,
            )
            .unwrap();
            // Same zero denominator, but toggle the LHS to select or skip
            // the undefined RHS. Both defined RHS truth values are also
            // exercised, so a constant branch cannot satisfy the controls.
            let cases = if conjunction {
                [
                    (false, 0, Some(29)),
                    (true, 0, None),
                    (true, 2, Some(17)),
                    (false, 2, Some(29)),
                    (true, 3, Some(29)),
                ]
            } else {
                [
                    (true, 0, Some(17)),
                    (false, 0, None),
                    (false, 2, Some(17)),
                    (true, 3, Some(17)),
                    (false, 3, Some(29)),
                ]
            };
            for (lhs, divisor, expected_actual) in cases {
                let args = [
                    Value::Scalar(Scalar::Bool(lhs)),
                    Value::Scalar(Scalar::Int(divisor)),
                ];
                let expected = match expected_actual {
                    Some(n) => Ok(Observation::Compared {
                        actual: Value::Scalar(Scalar::Int(n)),
                        expected: Value::Scalar(Scalar::Int(17)),
                    }),
                    None => Err(Error::Undefined(Root::Actual)),
                };
                assert_eq!(model.observe(model.identity(), &args), expected);
            }
        }
    }
}
