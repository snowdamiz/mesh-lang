//! Experimental, fixed numerical equivalence cases. The optional reference
//! lane uses Z3 only as a development-time oracle.
use mesh_verify_core::scalar::{
    BinaryOp as B, DivisionOp as D, Model, Node, NodeId, Sort, UnaryOp as U, Value,
};
use mesh_verify_core::scalar_certificate;
use mesh_verify_core::scalar_decision::{decide, Decision};
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};
use Sort::{Bool, Int};
use Value::{Bool as VBool, Int as VInt};

#[path = "support/reserve_budget_model.rs"]
mod reserve_fixture;

struct Builder {
    inputs: Vec<Sort>,
    nodes: Vec<Node>,
}

impl Builder {
    fn new(inputs: &[Sort]) -> Self {
        Self {
            inputs: inputs.to_vec(),
            nodes: (0..inputs.len())
                .map(|index| Node::Input {
                    index: index as u32,
                })
                .collect(),
        }
    }
    fn node(&mut self, node: Node) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(node);
        id
    }
    fn int(&mut self, n: i64) -> NodeId {
        self.node(Node::Int(n))
    }
    fn bool(&mut self, b: bool) -> NodeId {
        self.node(Node::Bool(b))
    }
    fn bin(&mut self, op: B, lhs: NodeId, rhs: NodeId) -> NodeId {
        self.node(Node::Binary { op, lhs, rhs })
    }
    fn div(&mut self, op: D, lhs: NodeId, rhs: NodeId) -> NodeId {
        self.node(Node::Division { op, lhs, rhs })
    }
    fn unary(&mut self, op: U, arg: NodeId) -> NodeId {
        self.node(Node::Unary { op, arg })
    }
    fn select(&mut self, condition: NodeId, yes: NodeId, no: NodeId) -> NodeId {
        self.node(Node::Select { condition, yes, no })
    }
    fn case(
        self,
        name: &'static str,
        actual: NodeId,
        expected: NodeId,
        equivalent: bool,
        samples: Vec<Sample>,
    ) -> Case {
        Case {
            name,
            model: Model {
                inputs: self.inputs,
                nodes: self.nodes,
                actual,
                expected,
            },
            equivalent,
            samples,
        }
    }
}

struct Sample {
    inputs: Vec<Value>,
    results: (Value, Value),
}

fn sample(inputs: &[Value], actual: Value, expected: Value) -> Sample {
    Sample {
        inputs: inputs.to_vec(),
        results: (actual, expected),
    }
}

fn same(inputs: &[Value], value: Value) -> Sample {
    sample(inputs, value, value)
}

struct Case {
    name: &'static str,
    model: Model,
    equivalent: bool,
    samples: Vec<Sample>,
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let min = i64::MIN;
    let max = i64::MAX;

    let mut b = Builder::new(&[Int]);
    let one = b.int(1);
    let increment = b.bin(B::Add, 0, one);
    let decrement = b.bin(B::Sub, increment, one);
    cases.push(b.case(
        "increment_then_decrement",
        decrement,
        0,
        true,
        vec![
            same(&[VInt(min)], VInt(min)),
            same(&[VInt(max)], VInt(max)),
            same(&[VInt(0)], VInt(0)),
        ],
    ));

    let mut b = Builder::new(&[Int]);
    let one = b.int(1);
    let neg_one = b.int(-1);
    let sub = b.bin(B::Sub, 0, one);
    let add = b.bin(B::Add, 0, neg_one);
    cases.push(b.case(
        "subtract_one",
        sub,
        add,
        true,
        vec![
            same(&[VInt(min)], VInt(max)),
            same(&[VInt(0)], VInt(-1)),
            same(&[VInt(max)], VInt(max - 1)),
        ],
    ));

    let mut b = Builder::new(&[Int, Int]);
    let ab = b.bin(B::Add, 0, 1);
    let ba = b.bin(B::Add, 1, 0);
    cases.push(b.case(
        "addition_commutes",
        ab,
        ba,
        true,
        vec![
            same(&[VInt(max), VInt(1)], VInt(min)),
            same(&[VInt(min), VInt(-1)], VInt(max)),
            same(&[VInt(min), VInt(min)], VInt(0)),
        ],
    ));

    let mut b = Builder::new(&[Int, Int]);
    let diff = b.bin(B::Sub, 0, 1);
    let neg = b.unary(U::Neg, 1);
    let sum = b.bin(B::Add, 0, neg);
    cases.push(b.case(
        "subtraction_as_addition",
        diff,
        sum,
        true,
        vec![
            same(&[VInt(min), VInt(1)], VInt(max)),
            same(&[VInt(0), VInt(min)], VInt(min)),
            same(&[VInt(-5), VInt(-7)], VInt(2)),
        ],
    ));

    for (name, multiplier, answers) in [
        ("multiply_by_two", 2, [0, -2, -2, 0, 2, 2]),
        ("multiply_by_three", 3, [min, max - 2, -3, 0, 3, min + 3]),
    ] {
        let mut b = Builder::new(&[Int]);
        let constant = b.int(multiplier);
        let mul = b.bin(B::Mul, 0, constant);
        let twice = b.bin(B::Add, 0, 0);
        let expected = if multiplier == 2 {
            twice
        } else {
            b.bin(B::Add, twice, 0)
        };
        cases.push(
            b.case(
                name,
                mul,
                expected,
                true,
                [min, max, -1, 0, 1, min + 1]
                    .into_iter()
                    .zip(answers)
                    .map(|(input, result)| same(&[VInt(input)], VInt(result)))
                    .collect(),
            ),
        );
    }

    let mut b = Builder::new(&[Int]);
    let neg_one = b.int(-1);
    let mul = b.bin(B::Mul, 0, neg_one);
    let neg = b.unary(U::Neg, 0);
    cases.push(b.case(
        "multiply_by_negative_one",
        mul,
        neg,
        true,
        vec![
            same(&[VInt(min)], VInt(min)),
            same(&[VInt(max)], VInt(-max)),
            same(&[VInt(-1)], VInt(1)),
        ],
    ));

    let mut b = Builder::new(&[Int, Int]);
    let ab = b.bin(B::Mul, 0, 1);
    let ba = b.bin(B::Mul, 1, 0);
    cases.push(b.case(
        "word_multiplication_commutes",
        ab,
        ba,
        true,
        vec![
            same(&[VInt(min), VInt(-1)], VInt(min)),
            same(&[VInt(max), VInt(2)], VInt(-2)),
            same(&[VInt(7), VInt(-3)], VInt(-21)),
        ],
    ));

    let mut b = Builder::new(&[Int, Int, Int]);
    let sum = b.bin(B::Add, 1, 2);
    let product = b.bin(B::Mul, 0, sum);
    let ab = b.bin(B::Mul, 0, 1);
    let ac = b.bin(B::Mul, 0, 2);
    let distributed = b.bin(B::Add, ab, ac);
    cases.push(b.case(
        "word_multiplication_distributes",
        product,
        distributed,
        true,
        vec![
            same(&[VInt(max), VInt(1), VInt(1)], VInt(-2)),
            same(&[VInt(min), VInt(-1), VInt(2)], VInt(min)),
            same(&[VInt(3), VInt(-4), VInt(7)], VInt(9)),
        ],
    ));

    let mut b = Builder::new(&[Int, Int]);
    let two = b.int(2);
    let left = b.bin(B::Mul, 0, two);
    let right = b.bin(B::Mul, 1, two);
    let actual = b.bin(B::Eq, left, right);
    let expected = b.bin(B::Eq, 0, 1);
    cases.push(b.case(
        "word_multiplication_cannot_cancel_two",
        actual,
        expected,
        false,
        vec![
            sample(&[VInt(0), VInt(min)], VBool(true), VBool(false)),
            same(&[VInt(max), VInt(max)], VBool(true)),
            same(&[VInt(1), VInt(2)], VBool(false)),
        ],
    ));

    for (name, factor, offset) in [
        ("generated_affine_0", 7i64, -2i64),
        ("generated_affine_1", -19, i64::MAX),
        ("generated_affine_2", i64::MIN, 3),
        ("generated_affine_3", 0, i64::MIN),
    ] {
        let mut b = Builder::new(&[Int]);
        let factor_node = b.int(factor);
        let offset_node = b.int(offset);
        let product = b.bin(B::Mul, 0, factor_node);
        let added = b.bin(B::Add, product, offset_node);
        let actual = b.bin(B::Sub, added, offset_node);
        cases.push(
            b.case(
                name,
                actual,
                product,
                true,
                [min, max, -1, 0, 1]
                    .into_iter()
                    .map(|x| same(&[VInt(x)], VInt(x.wrapping_mul(factor))))
                    .collect(),
            ),
        );
    }

    let mut b = Builder::new(&[Int]);
    let two = b.int(2);
    let double = b.bin(B::Mul, 0, two);
    let greater = b.bin(B::Gt, double, 0);
    let zero = b.int(0);
    let positive = b.bin(B::Gt, 0, zero);
    cases.push(b.case(
        "doubling_does_not_preserve_positive_order",
        greater,
        positive,
        false,
        vec![
            sample(&[VInt(max)], VBool(false), VBool(true)),
            sample(&[VInt(min)], VBool(true), VBool(false)),
            same(&[VInt(1)], VBool(true)),
        ],
    ));

    for (name, add, compare, bound) in [
        ("successor_order_at_max", true, B::Gt, max),
        ("predecessor_order_at_min", false, B::Lt, min),
    ] {
        let mut b = Builder::new(&[Int]);
        let one = b.int(1);
        let step = b.bin(if add { B::Add } else { B::Sub }, 0, one);
        let actual = b.bin(compare, step, 0);
        let limit = b.int(bound);
        let expected = b.bin(B::NotEq, 0, limit);
        cases.push(b.case(
            name,
            actual,
            expected,
            true,
            vec![
                same(&[VInt(bound)], VBool(false)),
                same(&[VInt(if add { min } else { max })], VBool(true)),
                same(&[VInt(0)], VBool(true)),
            ],
        ));
    }

    let mut b = Builder::new(&[Int]);
    let one = b.int(1);
    let increment = b.bin(B::Add, 0, one);
    let greater = b.bin(B::Gt, increment, 0);
    let yes = b.bool(true);
    cases.push(b.case(
        "successor_not_always_greater",
        greater,
        yes,
        false,
        vec![
            sample(&[VInt(max)], VBool(false), VBool(true)),
            same(&[VInt(min)], VBool(true)),
        ],
    ));

    for (name, actual_op, complement, values) in [
        ("signed_less", B::Lt, B::GtEq, [true, false, false]),
        ("signed_less_equal", B::LtEq, B::Gt, [true, false, true]),
        ("signed_greater", B::Gt, B::LtEq, [false, true, false]),
        ("signed_greater_equal", B::GtEq, B::Lt, [false, true, true]),
    ] {
        let mut b = Builder::new(&[Int, Int]);
        let actual = b.bin(actual_op, 0, 1);
        let opposite = b.bin(complement, 0, 1);
        let expected = b.unary(U::Not, opposite);
        cases.push(
            b.case(
                name,
                actual,
                expected,
                true,
                [(min, max), (max, min), (-1, -1)]
                    .into_iter()
                    .zip(values)
                    .map(|((x, y), value)| same(&[VInt(x), VInt(y)], VBool(value)))
                    .collect(),
            ),
        );
    }

    let mut b = Builder::new(&[Int]);
    let lo = b.int(min);
    let hi = b.int(max);
    let above = b.bin(B::GtEq, 0, lo);
    let below = b.bin(B::LtEq, 0, hi);
    let both = b.bin(B::And, above, below);
    let yes = b.bool(true);
    cases.push(b.case(
        "inclusive_signed_bounds",
        both,
        yes,
        true,
        vec![
            same(&[VInt(min)], VBool(true)),
            same(&[VInt(max)], VBool(true)),
            same(&[VInt(0)], VBool(true)),
        ],
    ));

    let mut b = Builder::new(&[Int]);
    let zero = b.int(0);
    let negative = b.bin(B::Lt, 0, zero);
    let nonnegative = b.bin(B::GtEq, 0, zero);
    let neg = b.unary(U::Neg, 0);
    let actual = b.select(negative, neg, 0);
    let expected = b.select(nonnegative, 0, neg);
    cases.push(b.case(
        "conditional_wrapping_magnitude",
        actual,
        expected,
        true,
        vec![
            same(&[VInt(min)], VInt(min)),
            same(&[VInt(-7)], VInt(7)),
            same(&[VInt(0)], VInt(0)),
            same(&[VInt(max)], VInt(max)),
        ],
    ));

    let mut b = Builder::new(&[Bool, Int]);
    let one = b.int(1);
    let zero = b.int(0);
    let delta = b.select(0, one, zero);
    let actual = b.bin(B::Add, 1, delta);
    let incremented = b.bin(B::Add, 1, one);
    let expected = b.select(0, incremented, 1);
    cases.push(b.case(
        "conditional_increment",
        actual,
        expected,
        true,
        vec![
            same(&[VBool(false), VInt(max)], VInt(max)),
            same(&[VBool(true), VInt(max)], VInt(min)),
            same(&[VBool(true), VInt(-1)], VInt(0)),
        ],
    ));

    let mut b = Builder::new(&[Bool, Bool]);
    let no = b.bool(false);
    let actual = b.select(0, 1, no);
    let expected = b.bin(B::And, 0, 1);
    cases.push(
        b.case(
            "boolean_conditional",
            actual,
            expected,
            true,
            [false, true]
                .into_iter()
                .flat_map(|p| {
                    [false, true]
                        .into_iter()
                        .map(move |q| same(&[VBool(p), VBool(q)], VBool(p && q)))
                })
                .collect(),
        ),
    );

    let mut b = Builder::new(&[Bool, Bool]);
    let actual = b.bin(B::Eq, 0, 1);
    let expected = b.bin(B::Or, 0, 1);
    cases.push(
        b.case(
            "boolean_equality_is_not_or",
            actual,
            expected,
            false,
            [false, true]
                .into_iter()
                .flat_map(|p| {
                    [false, true]
                        .into_iter()
                        .map(move |q| sample(&[VBool(p), VBool(q)], VBool(p == q), VBool(p || q)))
                })
                .collect(),
        ),
    );

    // Actual Bind quota utc_day: unix_ms / millis_per_day(), and the
    // unchanged law unix_ms / 86400000. The nullary helper is inlined.
    let mut b = Builder::new(&[Int]);
    let day = b.int(86_400_000);
    let actual = b.div(D::Quotient, 0, day);
    let law_day = b.int(86_400_000);
    let expected = b.div(D::Quotient, 0, law_day);
    cases.push(b.case(
        "bind_utc_day",
        actual,
        expected,
        true,
        vec![
            same(&[VInt(-86_400_001)], VInt(-1)),
            same(&[VInt(-86_399_999)], VInt(0)),
            same(&[VInt(86_400_001)], VInt(1)),
            same(&[VInt(min)], VInt(-106751991167)),
            same(&[VInt(max)], VInt(106751991167)),
        ],
    ));

    let mut b = Builder::new(&[Int]);
    let zero = b.int(0);
    let is_zero = b.bin(B::Eq, 0, zero);
    let div = b.div(D::Quotient, 0, 0);
    let actual = b.select(is_zero, zero, div);
    let one = b.int(1);
    let expected = b.select(is_zero, zero, one);
    cases.push(b.case(
        "guarded_self_division",
        actual,
        expected,
        true,
        vec![
            same(&[VInt(0)], VInt(0)),
            same(&[VInt(min)], VInt(1)),
            same(&[VInt(-1)], VInt(1)),
            same(&[VInt(max)], VInt(1)),
        ],
    ));

    for (name, op, results) in [
        (
            "guarded_variable_division",
            D::Quotient,
            [-2, -2, 2, min, 0, 0],
        ),
        (
            "guarded_variable_remainder",
            D::Remainder,
            [-1, 1, -1, 0, 0, 0],
        ),
    ] {
        let mut b = Builder::new(&[Int, Int]);
        let zero = b.int(0);
        let guard = b.bin(B::Eq, 1, zero);
        let value = b.div(op, 0, 1);
        let actual = b.select(guard, zero, value);
        let ref_value = b.div(op, 0, 1);
        let expected = b.select(guard, zero, ref_value);
        let samples = [(-7, 3), (7, -3), (-7, -3), (min, -1), (7, 0), (0, min)]
            .into_iter()
            .zip(results)
            .map(|((x, y), result)| same(&[VInt(x), VInt(y)], VInt(result)))
            .collect();
        cases.push(b.case(name, actual, expected, true, samples));
    }

    let mut b = Builder::new(&[Int]);
    let minus_one = b.int(-1);
    let actual = b.div(D::Quotient, 0, minus_one);
    let expected = b.unary(U::Neg, 0);
    cases.push(b.case(
        "divide_minus_one_wraps",
        actual,
        expected,
        true,
        vec![
            same(&[VInt(min)], VInt(min)),
            same(&[VInt(max)], VInt(-max)),
            same(&[VInt(-7)], VInt(7)),
        ],
    ));

    let mut b = Builder::new(&[Int]);
    let minus_one = b.int(-1);
    let actual = b.div(D::Remainder, 0, minus_one);
    let expected = b.int(1);
    cases.push(b.case(
        "false_remainder_law",
        actual,
        expected,
        false,
        vec![
            sample(&[VInt(min)], VInt(0), VInt(1)),
            sample(&[VInt(7)], VInt(0), VInt(1)),
        ],
    ));

    cases
}

fn check_samples(case: &Case) {
    for s in &case.samples {
        assert_eq!(
            case.model.evaluate(&s.inputs).unwrap(),
            s.results,
            "{}: {:?}",
            case.name,
            s.inputs
        );
    }
}

fn check_native(case: &Case) {
    match decide(&case.model) {
        Ok(Decision::Equivalent(cert)) => {
            assert!(case.equivalent, "{}: expected different", case.name);
            scalar_certificate::check(&case.model, &cert).unwrap();
            println!("{}: native equivalent", case.name);
        }
        Ok(Decision::Different {
            inputs,
            actual,
            expected,
        }) => {
            assert!(!case.equivalent, "{}: expected equivalent", case.name);
            assert_eq!(case.model.evaluate(&inputs).unwrap(), (actual, expected));
            assert_ne!(actual, expected, "{}: equal witness results", case.name);
            println!("{}: native different", case.name);
        }
        Err(err) => panic!("{}: native decision: {err}", case.name),
    }
}

#[test]
fn fixed_scalar_examples() {
    for case in cases() {
        check_samples(&case);
        check_native(&case);
    }
}

fn smt_sort(sort: Sort) -> &'static str {
    match sort {
        Int => "(_ BitVec 64)",
        Bool => "Bool",
    }
}

fn literal(value: Value) -> String {
    match value {
        VInt(n) => format!("#x{:016x}", n as u64),
        VBool(b) => b.to_string(),
    }
}

// Local reference rendering, using SMT-LIB's standard 64-bit operations;
// no native circuit, search or evaluation code is used to compute Z3 answers.
fn reference_query(case: &Case) -> String {
    let model = &case.model;
    let validated = model.validate().unwrap();
    let mut out = String::from("(set-logic QF_BV)\n(set-option :produce-models true)\n");
    for (i, &sort) in model.inputs.iter().enumerate() {
        writeln!(out, "(declare-fun x{i} () {})", smt_sort(sort)).unwrap();
    }
    for (i, node) in model.nodes.iter().enumerate() {
        let expr = match *node {
            Node::Input { index } => format!("x{index}"),
            Node::Int(n) => literal(VInt(n)),
            Node::Bool(b) => literal(VBool(b)),
            Node::Unary { op, arg } => {
                let op = match op {
                    U::Neg => "bvneg",
                    U::Not => "not",
                };
                format!("({op} n{arg})")
            }
            Node::Binary { op, lhs, rhs } => {
                let op = match op {
                    B::Eq => "=",
                    B::NotEq => "distinct",
                    B::And => "and",
                    B::Or => "or",
                    B::Add => "bvadd",
                    B::Sub => "bvsub",
                    B::Mul => "bvmul",
                    B::Lt => "bvslt",
                    B::Gt => "bvsgt",
                    B::LtEq => "bvsle",
                    B::GtEq => "bvsge",
                };
                format!("({op} n{lhs} n{rhs})")
            }
            Node::Division { op, lhs, rhs } => {
                let op = match op {
                    D::Quotient => "bvsdiv",
                    D::Remainder => "bvsrem",
                };
                format!("({op} n{lhs} n{rhs})")
            }
            Node::Select { condition, yes, no } => format!("(ite n{condition} n{yes} n{no})"),
        };
        writeln!(
            out,
            "(define-fun n{i} () {} {expr})",
            smt_sort(validated.sort(i as NodeId).unwrap())
        )
        .unwrap();
        let valid = match *node {
            Node::Input { .. } | Node::Int(_) | Node::Bool(_) => "true".into(),
            Node::Unary { arg, .. } => format!("d{arg}"),
            Node::Binary { lhs, rhs, .. } => format!("(and d{lhs} d{rhs})"),
            Node::Division { lhs, rhs, .. } => {
                format!("(and d{lhs} d{rhs} (not (= n{rhs} #x0000000000000000)))")
            }
            Node::Select { condition, yes, no } => {
                format!("(and d{condition} (=> n{condition} d{yes}) (=> (not n{condition}) d{no}))")
            }
        };
        writeln!(out, "(define-fun d{i} () Bool {valid})").unwrap();
    }
    let sort = smt_sort(validated.result_sort());
    writeln!(out, "(define-fun actual () {sort} n{})", model.actual).unwrap();
    writeln!(out, "(define-fun expected () {sort} n{})", model.expected).unwrap();
    let undefined = format!("(or (not d{}) (not d{}))", model.actual, model.expected);
    // Each concrete result pair must match its hand-written numerical
    // expectation. An unsatisfiable disagreement under the fixed assignment
    // checks both values, not just that they happen to be equal.
    for s in &case.samples {
        writeln!(out, "(push)").unwrap();
        for (i, &value) in s.inputs.iter().enumerate() {
            writeln!(out, "(assert (= x{i} {}))", literal(value)).unwrap();
        }
        writeln!(
            out,
            "(assert (or {undefined} (distinct actual {}) (distinct expected {})))",
            literal(s.results.0),
            literal(s.results.1)
        )
        .unwrap();
        writeln!(out, "(check-sat)\n(pop)").unwrap();
    }
    writeln!(
        out,
        "(assert (or {undefined} (distinct actual expected)))\n(check-sat)"
    )
    .unwrap();
    if !case.equivalent {
        write!(out, "(get-value (").unwrap();
        for i in 0..model.inputs.len() {
            write!(out, "x{i} ").unwrap();
        }
        writeln!(out, "actual expected))").unwrap();
    }
    writeln!(out, "(exit)").unwrap();
    out
}

fn parse_value(token: &str, sort: Sort) -> Value {
    match sort {
        Bool => VBool(token.parse().expect("Z3 Boolean")),
        Int => {
            let (digits, radix, width) = if let Some(digits) = token.strip_prefix("#x") {
                (digits, 16, 16)
            } else {
                (token.strip_prefix("#b").expect("Z3 bitvector"), 2, 64)
            };
            assert_eq!(digits.len(), width, "Z3 bitvector width");
            VInt(u64::from_str_radix(digits, radix).unwrap() as i64)
        }
    }
}

fn check_reference(case: &Case, z3: &std::ffi::OsStr) {
    // The inputs and commands are a small fixed suite. Z3's process time cap
    // applies to each case, including concrete and universal queries.
    let mut child = Command::new(z3)
        .args(["-in", "-smt2", "-T:15"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start pinned Z3");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(reference_query(case).as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(
        result.status.success() && result.stderr.is_empty(),
        "{}: Z3: {} {}",
        case.name,
        stdout,
        String::from_utf8_lossy(&result.stderr)
    );
    // get-value for these scalar sorts is a list of (name literal) pairs.
    // Preserve parentheses as tokens so incomplete or extra pairs fail.
    let tokens = stdout.replace('(', " ( ").replace(')', " ) ");
    let mut tokens = tokens.split_whitespace();
    for s in &case.samples {
        assert_eq!(
            tokens.next(),
            Some("unsat"),
            "{}: concrete {:?}",
            case.name,
            s.inputs
        );
    }
    let expected_status = if case.equivalent { "unsat" } else { "sat" };
    assert_eq!(
        tokens.next(),
        Some(expected_status),
        "{}: universal Z3 decision",
        case.name
    );
    if !case.equivalent {
        assert_eq!(tokens.next(), Some("("));
        let mut read_pair = |name: &str, sort: Sort| {
            assert_eq!(tokens.next(), Some("("));
            assert_eq!(tokens.next(), Some(name));
            let value = parse_value(tokens.next().unwrap(), sort);
            assert_eq!(tokens.next(), Some(")"));
            value
        };
        let mut inputs = Vec::new();
        for (i, &sort) in case.model.inputs.iter().enumerate() {
            inputs.push(read_pair(&format!("x{i}"), sort));
        }
        let sort = case.model.validate().unwrap().result_sort();
        let actual = read_pair("actual", sort);
        let expected = read_pair("expected", sort);
        assert_eq!(tokens.next(), Some(")"));
        assert_eq!(
            case.model.evaluate(&inputs).unwrap(),
            (actual, expected),
            "{}: Z3 witness",
            case.name
        );
        assert_ne!(actual, expected, "{}: Z3 witness", case.name);
    }
    assert_eq!(tokens.next(), None, "{}: trailing Z3 output", case.name);
    println!(
        "{}: Z3 {expected_status}, {} concrete pairs",
        case.name,
        case.samples.len()
    );
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 (MESH_VERIFY_Z3 or PATH)"]
fn pinned_z3_exact_reserve_budget_and_false_boundary() {
    let z3 = std::env::var_os("MESH_VERIFY_Z3").unwrap_or_else(|| "z3".into());
    let version = Command::new(&z3).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout)
            .unwrap()
            .split_whitespace()
            .nth(2),
        Some("4.15.7")
    );
    for mutation in [false, true] {
        let case = Case {
            name: if mutation {
                "bind_reserve_budget_false_boundary"
            } else {
                "bind_reserve_budget"
            },
            model: reserve_fixture::reserve_budget(mutation),
            equivalent: !mutation,
            samples: vec![
                sample(
                    &[VInt(0), VInt(0), VInt(0)],
                    VInt(if mutation { -1 } else { 0 }),
                    VInt(0),
                ),
                same(&[VInt(i64::MAX), VInt(i64::MAX), VInt(1)], VInt(-1)),
                same(
                    &[VInt(i64::MAX), VInt(i64::MAX - 2), VInt(1)],
                    VInt(i64::MAX - 1),
                ),
                same(&[VInt(i64::MIN), VInt(0), VInt(0)], VInt(-1)),
            ],
        };
        check_samples(&case);
        check_reference(&case, &z3);
    }
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 (MESH_VERIFY_Z3 or PATH)"]
fn pinned_z3_undefined_equal_roots_are_not_equivalent() {
    let z3 = std::env::var_os("MESH_VERIFY_Z3").unwrap_or_else(|| "z3".into());
    let version = Command::new(&z3).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout)
            .unwrap()
            .split_whitespace()
            .nth(2),
        Some("4.15.7")
    );
    for op in [D::Quotient, D::Remainder] {
        let mut b = Builder::new(&[Int]);
        let div = b.div(op, 0, 0);
        let case = b.case("undefined_equal_roots", div, div, false, vec![]);
        assert!(matches!(
            decide(&case.model),
            Err(mesh_verify_core::scalar_decision::DecisionError::Evaluation(_))
        ));
        let mut process = Command::new(&z3)
            .args(["-in", "-smt2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(reference_query(&case).as_bytes())
            .unwrap();
        let result = process.wait_with_output().unwrap();
        assert!(result.status.success());
        // Since actual and expected are syntactically identical, only the
        // undefinedness disjunct can make this query satisfiable.
        assert_eq!(
            String::from_utf8(result.stdout).unwrap().lines().next(),
            Some("sat")
        );
    }
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 (MESH_VERIFY_Z3 or PATH)"]
fn pinned_z3_fixed_scalar_reference() {
    let z3 = std::env::var_os("MESH_VERIFY_Z3").unwrap_or_else(|| "z3".into());
    let version = Command::new(&z3)
        .arg("--version")
        .output()
        .expect("start Z3 --version");
    assert!(version.status.success());
    let version = String::from_utf8(version.stdout).unwrap();
    assert_eq!(
        version.split_whitespace().nth(2),
        Some("4.15.7"),
        "expected Z3 4.15.7, got {version}"
    );
    for case in cases() {
        check_samples(&case);
        check_reference(&case, &z3);
        check_native(&case);
    }
}
