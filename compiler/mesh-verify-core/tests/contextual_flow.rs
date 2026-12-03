#[path = "support/contextual_definedness.rs"]
#[allow(dead_code)] // shares the return-free evaluator test support
mod contextual;

use contextual::*;
use mesh_verify_core::scalar::{BinaryOp, DivisionOp, Sort, Value as Scalar};

const INT: Shape = Shape::Scalar(Sort::Int);
const BOOL: Shape = Shape::Scalar(Sort::Bool);

fn identity() -> Identity {
    Identity {
        requirement: "flow-fixture-only".into(),
        model: [2; 32],
    }
}
fn int(n: i64) -> Expr {
    Expr::Literal(Scalar::Int(n))
}
fn flag() -> Expr {
    Expr::Local(Local::Parameter(0))
}
fn denominator() -> Expr {
    Expr::Local(Local::Parameter(1))
}
fn divide(n: i64) -> Expr {
    Expr::Binary(
        Op::Division(DivisionOp::Quotient),
        Box::new(int(n)),
        Box::new(denominator()),
    )
}
fn branch(cond: Expr, yes: Flow, no: Flow) -> Flow {
    Flow::Select(Box::new(cond), Box::new(yes), Box::new(no))
}
fn definition(params: Vec<Shape>, result: Shape, body: Expr) -> Definition {
    Definition {
        params,
        result,
        body,
    }
}
fn flow(body: Flow) -> Expr {
    Expr::FunctionFlow(Box::new(body))
}
fn flow_model(body: Flow, expected: Expr) -> Model {
    Model::new(
        identity(),
        vec![
            definition(vec![BOOL, INT], INT, flow(body)),
            definition(vec![BOOL, INT], INT, expected),
        ],
        0,
        1,
        None,
    )
    .unwrap()
}
fn args(b: bool, d: i64) -> [Value; 2] {
    [
        Value::Scalar(Scalar::Bool(b)),
        Value::Scalar(Scalar::Int(d)),
    ]
}
fn compared(actual: i64, expected: i64) -> Observation {
    Observation::Compared {
        actual: Value::Scalar(Scalar::Int(actual)),
        expected: Value::Scalar(Scalar::Int(expected)),
    }
}

#[test]
fn selected_return_skips_only_its_continuation() {
    let model = flow_model(
        Flow::Block(vec![
            branch(flag(), Flow::Return(int(17)), Flow::Unit),
            Flow::Value(divide(58)),
        ]),
        int(29),
    );
    assert_eq!(
        model.observe(model.identity(), &args(true, 0)),
        Ok(compared(17, 29))
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 2)),
        Ok(compared(29, 29))
    );
    assert_eq!(
        model.observe(model.identity(), &args(true, 2)),
        Ok(compared(17, 29))
    );

    let model = flow_model(
        branch(flag(), Flow::Return(divide(-7)), Flow::Value(int(29))),
        int(29),
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 0)),
        Ok(compared(29, 29))
    );
    assert_eq!(
        model.observe(model.identity(), &args(true, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    assert_eq!(
        model.observe(model.identity(), &args(true, 3)),
        Ok(compared(-2, 29))
    );
}

#[test]
fn reached_eager_initializer_argument_and_statement_are_not_erased() {
    let helper = || definition(vec![INT], INT, flow(Flow::Return(int(7))));
    for body in [
        Flow::Let(
            Local::Generated(0),
            Box::new(divide(1)),
            Box::new(Flow::Return(int(17))),
        ),
        Flow::Block(vec![
            Flow::Value(Expr::Call(0, vec![divide(1)])),
            Flow::Return(int(17)),
        ]),
        Flow::Block(vec![Flow::Value(divide(1)), Flow::Return(int(17))]),
    ] {
        let model = Model::new(
            identity(),
            vec![
                helper(),
                definition(vec![BOOL, INT], INT, flow(body)),
                definition(vec![BOOL, INT], INT, int(17)),
            ],
            1,
            2,
            None,
        )
        .unwrap();
        assert_eq!(
            model.observe(model.identity(), &args(true, 0)),
            Err(Error::Undefined(Root::Actual))
        );
        assert_eq!(
            model.observe(model.identity(), &args(true, 1)),
            Ok(compared(17, 17))
        );
    }
}

#[test]
fn callee_exit_is_consumed_and_caller_continues() {
    let helper = definition(
        vec![BOOL, INT],
        INT,
        flow(Flow::Block(vec![
            branch(flag(), Flow::Return(int(7)), Flow::Unit),
            Flow::Value(divide(20)),
        ])),
    );
    let body = Flow::Let(
        Local::Generated(0),
        Box::new(Expr::Call(0, vec![flag(), denominator()])),
        Box::new(Flow::Return(Expr::Binary(
            Op::Binary(BinaryOp::Add),
            Box::new(Expr::Local(Local::Generated(0))),
            Box::new(int(10)),
        ))),
    );
    let model = Model::new(
        identity(),
        vec![
            helper,
            definition(vec![BOOL, INT], INT, flow(body)),
            definition(vec![BOOL, INT], INT, int(17)),
        ],
        1,
        2,
        None,
    )
    .unwrap();
    assert_eq!(
        model.observe(model.identity(), &args(true, 0)),
        Ok(compared(17, 17))
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    assert_eq!(
        model.observe(model.identity(), &args(false, 2)),
        Ok(compared(20, 17))
    );
}

#[test]
fn structural_validation_does_not_skip_unreachable_or_unselected_subtrees() {
    let invalid = |body| {
        Model::new(
            identity(),
            vec![
                definition(vec![BOOL, INT], INT, flow(body)),
                definition(vec![BOOL, INT], INT, int(17)),
            ],
            0,
            1,
            None,
        )
        .err()
    };
    for body in [
        Flow::Block(vec![
            Flow::Return(int(17)),
            Flow::Value(Expr::Local(Local::Generated(99))),
        ]),
        Flow::Block(vec![
            Flow::Return(int(17)),
            Flow::Return(Expr::Literal(Scalar::Bool(false))),
        ]),
        branch(
            Expr::Literal(Scalar::Bool(true)),
            Flow::Return(int(17)),
            Flow::Return(Expr::Literal(Scalar::Bool(false))),
        ),
        branch(flag(), Flow::Value(int(1)), Flow::Unit),
        Flow::Unit,
        Flow::Return(flow(Flow::Return(int(1)))),
        Flow::Block(vec![]),
    ] {
        assert_eq!(invalid(body), Some(Error::InvalidModel));
    }
}

#[test]
fn selected_record_return_keeps_exact_owner_and_eager_fields() {
    let record = Record {
        package: "fixture".into(),
        module: "Selected".into(),
        name: "Reading".into(),
        fields: vec![("value".into(), Sort::Int), ("other".into(), Sort::Int)],
    };
    let mut wrong = record.clone();
    wrong.module = "Other".into();
    for candidate in [record.clone(), wrong] {
        let body = Flow::Return(Expr::Record(candidate.clone(), vec![int(7), divide(1)]));
        let model = Model::new(
            identity(),
            vec![
                definition(vec![BOOL, INT], Shape::Record(record.clone()), flow(body)),
                definition(
                    vec![BOOL, INT],
                    Shape::Record(record.clone()),
                    Expr::Record(record.clone(), vec![int(7), int(1)]),
                ),
            ],
            0,
            1,
            None,
        );
        if candidate == record {
            let model = model.unwrap();
            assert_eq!(
                model.observe(model.identity(), &args(true, 0)),
                Err(Error::Undefined(Root::Actual))
            );
            let value = Value::Record(record.clone(), vec![Scalar::Int(7), Scalar::Int(1)]);
            assert_eq!(
                model.observe(model.identity(), &args(true, 1)),
                Ok(Observation::Compared {
                    actual: value.clone(),
                    expected: value
                })
            );
        } else {
            assert_eq!(model.err(), Some(Error::InvalidModel));
        }
    }
}

#[test]
fn flow_keeps_premise_and_stale_identity_guards() {
    let build = |premise| {
        Model::new(
            identity(),
            vec![
                definition(vec![BOOL, INT], BOOL, premise),
                definition(vec![BOOL, INT], INT, flow(Flow::Return(divide(1)))),
                definition(vec![BOOL, INT], INT, int(1)),
            ],
            1,
            2,
            Some(0),
        )
    };
    assert_eq!(
        build(flow(Flow::Return(flag()))).err(),
        Some(Error::InvalidModel)
    );
    let model = build(flag()).unwrap();
    assert_eq!(
        model.observe(model.identity(), &args(false, 0)),
        Ok(Observation::OutsideDomain)
    );
    assert_eq!(
        model.observe(model.identity(), &args(true, 0)),
        Err(Error::Undefined(Root::Actual))
    );
    let eager_premise = build(Expr::Block(vec![
        divide(1),
        Expr::Literal(Scalar::Bool(false)),
    ]))
    .unwrap();
    assert_eq!(
        eager_premise.observe(eager_premise.identity(), &args(false, 0)),
        Err(Error::Undefined(Root::Premise))
    );
    assert_eq!(
        eager_premise.observe(eager_premise.identity(), &args(true, 1)),
        Ok(Observation::OutsideDomain)
    );
    let stale = Identity {
        model: [0; 32],
        ..identity()
    };
    assert_eq!(
        model.observe(&stale, &args(false, 0)),
        Err(Error::StaleIdentity)
    );
}
