#[path = "support/contextual_definedness.rs"]
#[allow(dead_code)]
mod contextual;
use contextual::*;
use mesh_verify_core::scalar::{BinaryOp, DivisionOp, Sort, Value as Scalar};

const INT: Shape = Shape::Scalar(Sort::Int);
const BOOL: Shape = Shape::Scalar(Sort::Bool);
fn int(n: i64) -> Expr {
    Expr::Literal(Scalar::Int(n))
}
fn value(n: i64) -> Value {
    Value::Scalar(Scalar::Int(n))
}
fn pair(a: Expr, b: Expr) -> Expr {
    Expr::Tuple(vec![a, b])
}
fn parameter(i: usize) -> Expr {
    Expr::Local(Local::Parameter(i))
}
fn local(i: usize) -> Expr {
    Expr::Local(Local::Generated(i))
}
fn get(tuple: Expr, i: usize) -> Expr {
    Expr::TupleField(Box::new(tuple), i)
}
fn div(n: i64) -> Expr {
    Expr::Binary(
        Op::Division(DivisionOp::Quotient),
        Box::new(int(n)),
        Box::new(parameter(1)),
    )
}
fn add(a: Expr, b: Expr) -> Expr {
    Expr::Binary(Op::Binary(BinaryOp::Add), Box::new(a), Box::new(b))
}
fn bind(i: usize, value: Expr, body: Flow) -> Flow {
    Flow::Let(Local::Generated(i), Box::new(value), Box::new(body))
}
fn flow(body: Flow) -> Expr {
    Expr::FunctionFlow(Box::new(body))
}
fn select(yes: Flow, no: Flow) -> Flow {
    Flow::Select(Box::new(parameter(0)), Box::new(yes), Box::new(no))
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
        requirement: "tuple-flow-fixture".into(),
        model: [3; 32],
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
fn args(flag: bool, d: i64) -> [Value; 2] {
    [Value::Scalar(Scalar::Bool(flag)), value(d)]
}
fn compared(a: Value, b: Value) -> Observation {
    Observation::Compared {
        actual: a,
        expected: b,
    }
}

#[test]
fn tuple_capture_eager_even_for_discarded_field_and_selected_continuation() {
    // The checked match lowering is one eager subject and ordered projections.
    let actual = flow(bind(
        0,
        pair(int(17), div(58)),
        bind(
            1,
            get(local(0), 0),
            Flow::Block(vec![
                select(Flow::Return(local(1)), Flow::Unit),
                Flow::Value(get(local(0), 1)),
            ]),
        ),
    ));
    let model = model(actual, int(29), INT).unwrap();
    for flag in [true, false] {
        assert_eq!(
            model.observe(model.identity(), &args(flag, 0)),
            Err(Error::Undefined(Root::Actual))
        );
    }
    assert_eq!(
        model.observe(model.identity(), &args(true, 2)),
        Ok(compared(value(17), value(29)))
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 2)),
        Ok(compared(value(29), value(29)))
    );
}

#[test]
fn tuple_is_lazy_only_when_entire_subject_is_unselected_or_unreachable() {
    let later = || bind(0, pair(div(58), int(17)), Flow::Return(get(local(0), 0)));
    let actual = flow(Flow::Block(vec![
        select(Flow::Return(int(17)), Flow::Unit),
        later(),
    ]));
    let m = model(actual, int(17), INT).unwrap();
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(value(17), value(17)))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    let m = model(flow(select(Flow::Return(int(17)), later())), int(17), INT).unwrap();
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(value(17), value(17)))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    // Even a wildcard-only destructure cannot erase the capture.
    let m = model(
        flow(bind(0, pair(div(1), int(17)), Flow::Return(int(17)))),
        int(17),
        INT,
    )
    .unwrap();
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Err(Error::Undefined(Root::Actual))
    );
}

#[test]
fn tuple_return_from_helper_is_a_value_and_caller_keeps_running() {
    let tuple_shape = Shape::Tuple(vec![INT, INT]);
    let helper = def(
        vec![BOOL, INT],
        tuple_shape,
        flow(Flow::Block(vec![
            select(Flow::Return(pair(int(7), int(11))), Flow::Unit),
            Flow::Value(pair(div(20), int(13))),
        ])),
    );
    let caller = flow(bind(
        0,
        Expr::Call(0, vec![parameter(0), parameter(1)]),
        bind(
            1,
            get(local(0), 0),
            bind(
                2,
                get(local(0), 1),
                Flow::Return(add(local(1), add(local(2), int(10)))),
            ),
        ),
    ));
    let m = Model::new(
        identity(),
        vec![
            helper,
            def(vec![BOOL, INT], INT, caller),
            def(vec![BOOL, INT], INT, int(28)),
        ],
        1,
        2,
        None,
    )
    .unwrap();
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(value(28), value(28)))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    assert_eq!(
        m.observe(m.identity(), &args(false, 2)),
        Ok(compared(value(33), value(28)))
    );
}

#[test]
fn invalid_arity_order_projection_and_scope_are_refused_even_after_return() {
    let invalid = [
        Flow::Value(Expr::Tuple(vec![int(1)])),
        Flow::Value(pair(pair(int(1), int(2)), int(3))),
        Flow::Value(get(pair(int(1), int(2)), 2)),
        Flow::Value(get(int(1), 0)),
        Flow::Value(local(0)),
        Flow::Block(vec![
            bind(0, pair(int(1), int(2)), Flow::Value(get(local(0), 0))),
            Flow::Value(get(local(0), 0)),
        ]),
        bind(
            0,
            pair(int(1), int(2)),
            bind(0, int(1), Flow::Return(int(1))),
        ),
    ];
    for step in invalid {
        let body = flow(Flow::Block(vec![Flow::Return(int(17)), step]));
        assert_eq!(model(body, int(17), INT).err(), Some(Error::InvalidModel));
    }
    let result = Shape::Tuple(vec![INT, BOOL]);
    let reversed = flow(select(
        Flow::Return(pair(int(1), parameter(0))),
        Flow::Return(pair(parameter(0), int(1))),
    ));
    assert_eq!(
        model(reversed, pair(int(1), parameter(0)), result).err(),
        Some(Error::InvalidModel)
    );
}

#[test]
fn tuple_record_identity_is_not_just_native_shape_and_stale_identity_refuses() {
    let owner = Record {
        package: "fixture".into(),
        module: "Actual".into(),
        name: "Reading".into(),
        fields: vec![("n".into(), Sort::Int)],
    };
    let result = Shape::Tuple(vec![Shape::Record(owner.clone()), INT]);
    let expected = || pair(Expr::Record(owner.clone(), vec![int(7)]), int(11));
    let mut wrong = owner.clone();
    wrong.module = "Other".into();
    assert_eq!(
        model(
            flow(Flow::Return(pair(
                Expr::Record(wrong, vec![int(7)]),
                int(11)
            ))),
            expected(),
            result.clone()
        )
        .err(),
        Some(Error::InvalidModel)
    );
    let m = model(flow(Flow::Return(expected())), expected(), result).unwrap();
    let payload = Value::Tuple(vec![Value::Record(owner, vec![Scalar::Int(7)]), value(11)]);
    assert_eq!(
        m.observe(m.identity(), &args(true, 0)),
        Ok(compared(payload.clone(), payload))
    );
    let stale = Identity {
        model: [0; 32],
        ..identity()
    };
    assert_eq!(m.observe(&stale, &args(true, 0)), Err(Error::StaleIdentity));
}
