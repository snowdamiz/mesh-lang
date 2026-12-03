#[path = "support/contextual_definedness.rs"]
#[allow(dead_code)]
mod contextual;
use contextual::*;
use mesh_verify_core::scalar::{DivisionOp, Sort, Value as Scalar};

const INT: Shape = Shape::Scalar(Sort::Int);
const BOOL: Shape = Shape::Scalar(Sort::Bool);
fn family() -> Sum {
    Sum {
        package: "fixture".into(),
        module: "Actual".into(),
        name: "Decision".into(),
        variants: vec![
            Variant {
                name: "Accepted".into(),
                fields: vec![],
            },
            Variant {
                name: "Delay".into(),
                fields: vec![
                    (Some("secs".into()), Sort::Int),
                    (Some("flag".into()), Sort::Bool),
                ],
            },
            Variant {
                name: "Other".into(),
                fields: vec![
                    (Some("secs".into()), Sort::Int),
                    (Some("flag".into()), Sort::Bool),
                ],
            },
        ],
    }
}
fn int(n: i64) -> Expr {
    Expr::Literal(Scalar::Int(n))
}
fn flag() -> Expr {
    Expr::Local(Local::Parameter(0))
}
fn bool_(b: bool) -> Expr {
    Expr::Literal(Scalar::Bool(b))
}
fn divide(n: i64) -> Expr {
    Expr::Binary(
        Op::Division(DivisionOp::Quotient),
        Box::new(int(n)),
        Box::new(Expr::Local(Local::Parameter(1))),
    )
}
fn variant(tag: usize, payload: Vec<Expr>) -> Expr {
    Expr::ConstructSum(family(), tag, payload)
}
fn accepted() -> Expr {
    variant(0, vec![])
}
fn delayed(tag: usize, n: i64, b: bool) -> Expr {
    variant(tag, vec![int(n), bool_(b)])
}
fn sum(tag: usize, payload: Vec<Scalar>) -> Value {
    Value::Sum(family(), tag, payload)
}
fn flow(body: Flow) -> Expr {
    Expr::FunctionFlow(Box::new(body))
}
fn branch(yes: Flow, no: Flow) -> Flow {
    Flow::Select(Box::new(flag()), Box::new(yes), Box::new(no))
}
fn def(params: Vec<Shape>, result: Shape, body: Expr) -> Definition {
    Definition {
        params,
        result,
        body,
    }
}
fn identity() -> Identity {
    Identity {
        requirement: "sum-flow-fixture".into(),
        model: [4; 32],
    }
}
fn model(actual: Expr, expected: Expr, result: Shape) -> Result<Model, Error> {
    Model::new(
        identity(),
        vec![
            def(vec![BOOL, INT], result.clone(), actual),
            def(vec![BOOL, INT], result, expected),
        ],
        0,
        1,
        None,
    )
}
fn args(b: bool, d: i64) -> [Value; 2] {
    [
        Value::Scalar(Scalar::Bool(b)),
        Value::Scalar(Scalar::Int(d)),
    ]
}
fn compared(actual: Value, expected: Value) -> Observation {
    Observation::Compared { actual, expected }
}

#[test]
fn selected_constructor_keeps_tag_and_ordered_payload() {
    let m = model(
        flow(branch(
            Flow::Return(delayed(1, 7, true)),
            Flow::Value(delayed(2, 7, true)),
        )),
        delayed(1, 7, true),
        Shape::Sum(family()),
    )
    .unwrap();
    let a = sum(1, vec![Scalar::Int(7), Scalar::Bool(true)]);
    let b = sum(2, vec![Scalar::Int(7), Scalar::Bool(true)]);
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(a.clone(), a.clone()))
    );
    assert_eq!(m.observe(m.identity(), &args(false, 0)), Ok(compared(b, a)));
    let m = model(accepted(), accepted(), Shape::Sum(family())).unwrap();
    let a = sum(0, vec![]);
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(a.clone(), a))
    );
}

#[test]
fn eager_payload_and_discarded_constructor_are_not_erased() {
    let partial = || variant(1, vec![divide(7), bool_(true)]);
    let m = model(
        flow(branch(Flow::Return(accepted()), Flow::Value(partial()))),
        accepted(),
        Shape::Sum(family()),
    )
    .unwrap();
    let a = sum(0, vec![]);
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(a.clone(), a.clone()))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 2)),
        Ok(compared(
            sum(1, vec![Scalar::Int(3), Scalar::Bool(true)]),
            a.clone()
        ))
    );
    for body in [
        Flow::Block(vec![Flow::Value(partial()), Flow::Return(accepted())]),
        Flow::Let(
            Local::Generated(0),
            Box::new(partial()),
            Box::new(Flow::Return(accepted())),
        ),
    ] {
        let m = model(flow(body), accepted(), Shape::Sum(family())).unwrap();
        assert_eq!(
            m.observe(m.identity(), &args(true, 0)),
            Err(Error::Undefined(Root::Actual))
        );
    }
    let m = model(
        flow(Flow::Block(vec![
            Flow::Return(accepted()),
            Flow::Value(partial()),
        ])),
        accepted(),
        Shape::Sum(family()),
    )
    .unwrap();
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(a.clone(), a))
    );
}

#[test]
fn invalid_sum_inventory_owner_tag_and_payload_refuse_even_unreachable() {
    let mut wrong_owner = family();
    wrong_owner.module = "Other".into();
    let mut wrong_name = family();
    wrong_name.name = "OtherDecision".into();
    let mut wrong_layout = family();
    wrong_layout.variants[1].fields.swap(0, 1);
    let mut wrong_order = family();
    wrong_order.variants.swap(1, 2);
    let mut duplicate = family();
    duplicate.variants[2].name = duplicate.variants[1].name.clone();
    for bad in [
        Expr::ConstructSum(wrong_owner, 0, vec![]),
        Expr::ConstructSum(wrong_name, 0, vec![]),
        Expr::ConstructSum(wrong_layout, 0, vec![]),
        Expr::ConstructSum(wrong_order, 0, vec![]),
        Expr::ConstructSum(duplicate, 0, vec![]),
        variant(3, vec![]),
        variant(0, vec![int(1)]),
        variant(1, vec![int(1)]),
        variant(1, vec![bool_(true), int(1)]),
    ] {
        // A different, otherwise valid family cannot serve as this function's result.
        let body = flow(branch(Flow::Return(accepted()), Flow::Return(bad)));
        assert_eq!(
            model(body, accepted(), Shape::Sum(family())).err(),
            Some(Error::InvalidModel)
        );
    }
    let bad = flow(Flow::Block(vec![
        Flow::Return(accepted()),
        Flow::Value(variant(99, vec![])),
    ]));
    assert_eq!(
        model(bad, accepted(), Shape::Sum(family())).err(),
        Some(Error::InvalidModel)
    );
}

#[test]
fn sum_input_checks_complete_nominal_shape_and_variant_payload() {
    let m = Model::new(
        identity(),
        vec![
            def(
                vec![Shape::Sum(family())],
                Shape::Sum(family()),
                Expr::Local(Local::Parameter(0)),
            ),
            def(
                vec![Shape::Sum(family())],
                Shape::Sum(family()),
                Expr::Local(Local::Parameter(0)),
            ),
        ],
        0,
        1,
        None,
    )
    .unwrap();
    let a = sum(2, vec![Scalar::Int(7), Scalar::Bool(false)]);
    assert_eq!(
        m.observe(m.identity(), &[a.clone()]),
        Ok(compared(a.clone(), a))
    );
    let mut wrong = family();
    wrong.package = "other".into();
    let mut layout = family();
    layout.variants[1].fields[0].0 = Some("renamed".into());
    for input in [
        Value::Sum(wrong, 0, vec![]),
        Value::Sum(layout, 0, vec![]),
        sum(3, vec![]),
        sum(1, vec![Scalar::Int(7)]),
        sum(1, vec![Scalar::Bool(false), Scalar::Int(7)]),
    ] {
        assert_eq!(m.observe(m.identity(), &[input]), Err(Error::InvalidModel));
    }
}

#[test]
fn helper_sum_return_flows_through_tuple_and_stale_identity() {
    let pair_shape = Shape::Tuple(vec![INT, Shape::Sum(family())]);
    let helper = def(
        vec![BOOL, INT],
        Shape::Sum(family()),
        flow(branch(
            Flow::Return(accepted()),
            Flow::Value(variant(1, vec![divide(7), bool_(false)])),
        )),
    );
    let caller = def(
        vec![BOOL, INT],
        pair_shape.clone(),
        Expr::Tuple(vec![
            int(29),
            Expr::Call(0, vec![flag(), Expr::Local(Local::Parameter(1))]),
        ]),
    );
    let expected = def(
        vec![BOOL, INT],
        pair_shape,
        Expr::Tuple(vec![int(29), accepted()]),
    );
    let m = Model::new(identity(), vec![helper, caller, expected], 1, 2, None).unwrap();
    let a = Value::Tuple(vec![Value::Scalar(Scalar::Int(29)), sum(0, vec![])]);
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(a.clone(), a))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    let stale = Identity {
        model: [0; 32],
        ..identity()
    };
    assert_eq!(m.observe(&stale, &args(true, 0)), Err(Error::StaleIdentity));
}
