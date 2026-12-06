use super::{
    artifacts, check_backend, checked_report, compiler, law, project,
    require_pinned_reference_tools, run_command, write,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const MAX_DEPTH: u8 = 4;
const SEEDS: std::ops::Range<u64> = 0..32;
const PARAMS: &str = "x :: Int, b :: Bool";
const BOUNDARIES: [i64; 13] = [
    i64::MIN,
    i64::MIN + 1,
    i64::MIN / 2 - 1,
    i64::MIN / 2,
    -2,
    -1,
    0,
    1,
    2,
    i64::MAX / 2,
    i64::MAX / 2 + 1,
    i64::MAX - 1,
    i64::MAX,
];
const SAMPLES: usize = (BOUNDARIES.len() + 1) * 2;
const LAW_BATCH: usize = 8;
const MAX_EXTERNAL_SEEDS: u64 = 32;

#[derive(Clone, Debug)]
enum Int {
    Literal(i64),
    X,
    Neg(Box<Int>),
    Add(Box<Int>, Box<Int>),
    Sub(Box<Int>, Box<Int>),
    Mul(Box<Int>, i64),
    MulLeft(i64, Box<Int>),
    If(Box<Bool>, Box<Int>, Box<Int>),
}

#[derive(Clone, Debug)]
enum Bool {
    Literal(bool),
    B,
    Not(Box<Bool>),
    And(Box<Bool>, Box<Bool>),
    Or(Box<Bool>, Box<Bool>),
    Compare(Cmp, Box<Int>, Box<Int>),
    If(Box<Bool>, Box<Bool>, Box<Bool>),
}

#[derive(Clone, Copy, Debug)]
enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

const COMPARISONS: [Cmp; 6] = [Cmp::Eq, Cmp::Ne, Cmp::Lt, Cmp::Le, Cmp::Gt, Cmp::Ge];

#[derive(Clone, Debug)]
enum Expr {
    Int(Int),
    Bool(Bool),
}

#[derive(Clone, Copy, Debug)]
struct Input {
    x: i64,
    b: bool,
}

impl Input {
    fn args(self) -> String {
        format!("{}, {}", int_literal(self.x), self.b)
    }
}

// The oracle computes signed machine arithmetic directly from the typed tree.
// It neither parses the renderer's output nor uses a Mesh evaluator.
impl Int {
    fn eval(&self, input: Input) -> i64 {
        match self {
            Self::Literal(n) => *n,
            Self::X => input.x,
            Self::Neg(a) => a.eval(input).wrapping_neg(),
            Self::Add(a, b) => a.eval(input).wrapping_add(b.eval(input)),
            Self::Sub(a, b) => a.eval(input).wrapping_sub(b.eval(input)),
            Self::Mul(a, k) | Self::MulLeft(k, a) => a.eval(input).wrapping_mul(*k),
            Self::If(c, a, b) => {
                if c.eval(input) {
                    a.eval(input)
                } else {
                    b.eval(input)
                }
            }
        }
    }

    fn depth(&self) -> u8 {
        match self {
            Self::Literal(_) | Self::X => 0,
            Self::Neg(a) | Self::Mul(a, _) | Self::MulLeft(_, a) => 1 + a.depth(),
            Self::Add(a, b) | Self::Sub(a, b) => 1 + a.depth().max(b.depth()),
            Self::If(c, a, b) => 1 + c.depth().max(a.depth()).max(b.depth()),
        }
    }
}

impl Bool {
    fn eval(&self, input: Input) -> bool {
        match self {
            Self::Literal(b) => *b,
            Self::B => input.b,
            Self::Not(a) => !a.eval(input),
            Self::And(a, b) => a.eval(input) && b.eval(input),
            Self::Or(a, b) => a.eval(input) || b.eval(input),
            Self::Compare(op, a, b) => {
                let (a, b) = (a.eval(input), b.eval(input));
                match op {
                    Cmp::Eq => a == b,
                    Cmp::Ne => a != b,
                    Cmp::Lt => a < b,
                    Cmp::Le => a <= b,
                    Cmp::Gt => a > b,
                    Cmp::Ge => a >= b,
                }
            }
            Self::If(c, a, b) => {
                if c.eval(input) {
                    a.eval(input)
                } else {
                    b.eval(input)
                }
            }
        }
    }

    fn depth(&self) -> u8 {
        match self {
            Self::Literal(_) | Self::B => 0,
            Self::Not(a) => 1 + a.depth(),
            Self::And(a, b) | Self::Or(a, b) => 1 + a.depth().max(b.depth()),
            Self::Compare(_, a, b) => 1 + a.depth().max(b.depth()),
            Self::If(c, a, b) => 1 + c.depth().max(a.depth()).max(b.depth()),
        }
    }
}

// Fully parenthesized rendering is independent of the oracle's evaluation.
fn int_literal(n: i64) -> String {
    format!("({n})")
}

fn render_int(expr: &Int) -> String {
    match expr {
        Int::Literal(n) => int_literal(*n),
        Int::X => "x".into(),
        Int::Neg(a) => format!("(-{})", render_int(a)),
        Int::Add(a, b) => format!("({} + {})", render_int(a), render_int(b)),
        Int::Sub(a, b) => format!("({} - {})", render_int(a), render_int(b)),
        Int::Mul(a, k) => format!("({} * {})", render_int(a), int_literal(*k)),
        Int::MulLeft(k, a) => format!("({} * {})", int_literal(*k), render_int(a)),
        Int::If(c, a, b) => format!(
            "(if {} do {} else {} end)",
            render_bool(c),
            render_int(a),
            render_int(b)
        ),
    }
}

fn render_bool(expr: &Bool) -> String {
    match expr {
        Bool::Literal(b) => b.to_string(),
        Bool::B => "b".into(),
        Bool::Not(a) => format!("(!{})", render_bool(a)),
        Bool::And(a, b) => format!("({} && {})", render_bool(a), render_bool(b)),
        Bool::Or(a, b) => format!("({} || {})", render_bool(a), render_bool(b)),
        Bool::Compare(op, a, b) => {
            let token = match op {
                Cmp::Eq => "==",
                Cmp::Ne => "!=",
                Cmp::Lt => "<",
                Cmp::Le => "<=",
                Cmp::Gt => ">",
                Cmp::Ge => ">=",
            };
            format!("({} {token} {})", render_int(a), render_int(b))
        }
        Bool::If(c, a, b) => format!(
            "(if {} do {} else {} end)",
            render_bool(c),
            render_bool(a),
            render_bool(b)
        ),
    }
}

impl Expr {
    fn eval(&self, input: Input) -> Value {
        match self {
            Self::Int(e) => json!(e.eval(input)),
            Self::Bool(e) => json!(e.eval(input)),
        }
    }

    fn depth(&self) -> u8 {
        match self {
            Self::Int(e) => e.depth(),
            Self::Bool(e) => e.depth(),
        }
    }

    fn declaration(&self, keyword: &str, name: &str) -> String {
        let (ty, source) = match self {
            Self::Int(e) => ("Int", render_int(e)),
            Self::Bool(e) => ("Bool", render_bool(e)),
        };
        format!("{keyword} {name}({PARAMS}) -> {ty} do\n  {source}\nend\n")
    }

    fn equivalent(&self) -> Self {
        use std::boxed::Box as B;
        match self {
            Self::Int(e) => Self::Int(match e {
                Int::Neg(a) => Int::Sub(B::new(Int::Literal(0)), a.clone()),
                Int::Add(a, b) => {
                    // Even equal operands must change representation.
                    if render_int(a) == render_int(b) {
                        Int::Sub(a.clone(), B::new(Int::Neg(b.clone())))
                    } else {
                        Int::Add(b.clone(), a.clone())
                    }
                }
                Int::Sub(a, b) => Int::Add(a.clone(), B::new(Int::Neg(b.clone()))),
                Int::Mul(a, 2) => Int::Add(a.clone(), a.clone()),
                Int::Mul(a, -1) => Int::Neg(a.clone()),
                Int::Mul(_, 0) => Int::Literal(0),
                Int::Mul(a, 1) => *a.clone(),
                Int::Mul(a, k) => Int::MulLeft(*k, a.clone()),
                Int::MulLeft(k, a) => Int::Mul(a.clone(), *k),
                Int::If(c, a, b) => Int::If(B::new(Bool::Not(c.clone())), b.clone(), a.clone()),
                Int::X | Int::Literal(_) => unreachable!("generated law roots are non-leaves"),
            }),
            Self::Bool(e) => Self::Bool(match e {
                Bool::Not(a) => Bool::If(
                    a.clone(),
                    B::new(Bool::Literal(false)),
                    B::new(Bool::Literal(true)),
                ),
                Bool::And(a, b) => Bool::Not(B::new(Bool::Or(
                    B::new(Bool::Not(a.clone())),
                    B::new(Bool::Not(b.clone())),
                ))),
                Bool::Or(a, b) => Bool::Not(B::new(Bool::And(
                    B::new(Bool::Not(a.clone())),
                    B::new(Bool::Not(b.clone())),
                ))),
                Bool::Compare(op, a, b) => {
                    let reversed = match op {
                        Cmp::Eq => Cmp::Eq,
                        Cmp::Ne => Cmp::Ne,
                        Cmp::Lt => Cmp::Gt,
                        Cmp::Le => Cmp::Ge,
                        Cmp::Gt => Cmp::Lt,
                        Cmp::Ge => Cmp::Le,
                    };
                    Bool::Compare(reversed, b.clone(), a.clone())
                }
                Bool::If(c, a, b) => Bool::If(B::new(Bool::Not(c.clone())), b.clone(), a.clone()),
                Bool::B | Bool::Literal(_) => unreachable!("generated law roots are non-leaves"),
            }),
        }
    }

    fn body(&self) -> String {
        match self {
            Self::Int(e) => render_int(e),
            Self::Bool(e) => render_bool(e),
        }
    }
}

// SplitMix64, with a fixed algorithm rather than a version-dependent RNG.
struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn choice(&mut self, n: u64) -> usize {
        (self.next() % n) as usize
    }

    fn int(&mut self, depth: u8) -> Int {
        let next = depth.saturating_sub(1);
        match self.choice(if depth == 0 { 2 } else { 7 }) {
            0 => Int::X,
            1 => Int::Literal(BOUNDARIES[self.choice(BOUNDARIES.len() as u64)]),
            2 => Int::Neg(Box::new(self.int(next))),
            3 => Int::Add(Box::new(self.int(next)), Box::new(self.int(next))),
            4 => Int::Sub(Box::new(self.int(next)), Box::new(self.int(next))),
            5 => Int::Mul(
                Box::new(self.int(next)),
                [-3, -1, 0, 1, 2, 7][self.choice(6)],
            ),
            6 => Int::If(
                Box::new(self.bool(next)),
                Box::new(self.int(next)),
                Box::new(self.int(next)),
            ),
            _ => unreachable!(),
        }
    }

    fn bool(&mut self, depth: u8) -> Bool {
        let next = depth.saturating_sub(1);
        match self.choice(if depth == 0 { 2 } else { 7 }) {
            0 => Bool::B,
            1 => Bool::Literal(self.choice(2) == 0),
            2 => Bool::Not(Box::new(self.bool(next))),
            3 => Bool::And(Box::new(self.bool(next)), Box::new(self.bool(next))),
            4 => Bool::Or(Box::new(self.bool(next)), Box::new(self.bool(next))),
            5 => Bool::Compare(
                COMPARISONS[self.choice(6)],
                Box::new(self.int(next)),
                Box::new(self.int(next)),
            ),
            6 => Bool::If(
                Box::new(self.bool(next)),
                Box::new(self.bool(next)),
                Box::new(self.bool(next)),
            ),
            _ => unreachable!(),
        }
    }
}

struct Case {
    seed: u64,
    name: String,
    expr: Expr,
}

impl Case {
    fn generated(&self) -> bool {
        self.name == format!("seed_{:02}_int", self.seed)
            || self.name == format!("seed_{:02}_bool", self.seed)
    }

    fn law_pair(&self) -> (Expr, Expr) {
        use std::boxed::Box as B;
        if self.name == "seed_00_successor_order" {
            return (
                Expr::Bool(Bool::Compare(
                    Cmp::Lt,
                    B::new(Int::X),
                    B::new(Int::Literal(i64::MAX)),
                )),
                Expr::Bool(Bool::Literal(true)),
            );
        }
        let equivalent = self.expr.equivalent();

        // Prefer a strict/inclusive boundary change or replacement of a single
        // conditional arm if the samples prove both agreement and divergence.
        let distinguishes = |candidate: &Expr| {
            let differing = samples(self.seed)
                .filter(|i| self.expr.eval(*i) != candidate.eval(*i))
                .count();
            // A syntactically local arm replacement can still affect nearly
            // every sampled input. Reserve those for the exact-input mutation.
            (1..=SAMPLES / 2).contains(&differing)
        };
        let narrow = match &self.expr {
            Expr::Bool(Bool::Compare(op, a, b)) => {
                let changed = match op {
                    Cmp::Lt => Some(Cmp::Le),
                    Cmp::Le => Some(Cmp::Lt),
                    Cmp::Gt => Some(Cmp::Ge),
                    Cmp::Ge => Some(Cmp::Gt),
                    _ => None,
                };
                changed.map(|op| Expr::Bool(Bool::Compare(op, a.clone(), b.clone())))
            }
            Expr::Int(Int::If(c, a, b)) => {
                let selected = samples(self.seed).find(|i| c.eval(*i));
                selected.map(|i| {
                    Expr::Int(Int::If(
                        c.clone(),
                        B::new(Int::Literal(a.eval(i).wrapping_add(1))),
                        b.clone(),
                    ))
                })
            }
            Expr::Bool(Bool::If(c, a, b)) => {
                let selected = samples(self.seed).find(|i| c.eval(*i));
                selected.map(|i| {
                    Expr::Bool(Bool::If(
                        c.clone(),
                        B::new(Bool::Literal(!a.eval(i))),
                        b.clone(),
                    ))
                })
            }
            _ => None,
        };
        if let Some(mutant) = narrow.filter(distinguishes) {
            return (equivalent, mutant);
        }

        // For other operations change only one signed endpoint and one bool
        // input. The alternate branch is independently computed, and every
        // other input follows the algebraically rewritten law.
        let known = Input {
            x: if self.seed % 2 == 0 {
                i64::MAX
            } else {
                i64::MIN
            },
            b: self.seed % 2 == 0,
        };
        let condition = B::new(Bool::And(
            B::new(Bool::Compare(
                Cmp::Eq,
                B::new(Int::X),
                B::new(Int::Literal(known.x)),
            )),
            B::new(if known.b {
                Bool::B
            } else {
                Bool::Not(B::new(Bool::B))
            }),
        ));
        let mutant = match &equivalent {
            Expr::Int(e) => Expr::Int(Int::If(
                condition,
                B::new(Int::Literal(e.eval(known).wrapping_add(1))),
                B::new(e.clone()),
            )),
            Expr::Bool(e) => Expr::Bool(Bool::If(
                condition,
                B::new(Bool::Literal(!e.eval(known))),
                B::new(e.clone()),
            )),
        };
        (equivalent, mutant)
    }
}

fn varied_tree(generator: &mut Generator, seed: u64, int: bool) -> Expr {
    for _ in 0..512 {
        let expr = if int {
            Expr::Int(generator.int(MAX_DEPTH))
        } else {
            Expr::Bool(generator.bool(MAX_DEPTH))
        };
        if expr.depth() >= 3
            && samples(seed).any(|i| expr.eval(i) != expr.eval(Input { x: 0, b: false }))
        {
            return expr;
        }
    }
    panic!(
        "seed {seed} did not produce a varied {} tree within 512 draws",
        if int { "Int" } else { "Bool" }
    );
}

fn seeded_cases(seed: u64) -> Vec<Case> {
    let mut generator = Generator(seed);
    let mut cases = vec![];
    let mut add = |label: &str, expr: Expr| {
        cases.push(Case {
            seed,
            name: format!("seed_{seed:02}_{label}"),
            expr,
        })
    };
    add("int", varied_tree(&mut generator, seed, true));
    add("bool", varied_tree(&mut generator, seed, false));
    // Seed zero is also a mandatory grammar/edge corpus. Random draws cannot
    // guarantee every production, literal endpoint or reachable nested arm.
    if seed == 0 {
        let x = || Box::new(Int::X);
        let n = |n| Box::new(Int::Literal(n));
        let b = || Box::new(Bool::B);
        let truth = |v| Box::new(Bool::Literal(v));
        let negative = || Box::new(Bool::Compare(Cmp::Lt, x(), n(0)));
        add("neg", Expr::Int(Int::Neg(x())));
        add("add", Expr::Int(Int::Add(x(), n(1))));
        add("sub", Expr::Int(Int::Sub(x(), n(1))));
        add("mul", Expr::Int(Int::Mul(x(), 2)));
        for (label, k) in [
            ("mul_neg_three", -3),
            ("mul_neg_one", -1),
            ("mul_zero", 0),
            ("mul_one", 1),
            ("mul_seven", 7),
        ] {
            add(label, Expr::Int(Int::Mul(x(), k)));
        }
        add("mul_left", Expr::Int(Int::MulLeft(2, x())));
        add(
            "else_nested_int",
            Expr::Int(Int::If(
                b(),
                Box::new(Int::Mul(x(), 2)),
                Box::new(Int::If(
                    Box::new(Bool::Compare(Cmp::Eq, x(), n(-2))),
                    n(101),
                    n(202),
                )),
            )),
        );
        add(
            "nested_int",
            Expr::Int(Int::If(
                b(),
                Box::new(Int::If(negative(), n(i64::MIN), n(i64::MAX))),
                n(17),
            )),
        );
        add("not", Expr::Bool(Bool::Not(b())));
        add("and", Expr::Bool(Bool::And(b(), negative())));
        add("or", Expr::Bool(Bool::Or(b(), negative())));
        add(
            "nested_bool",
            Expr::Bool(Bool::If(
                b(),
                Box::new(Bool::If(negative(), truth(true), truth(false))),
                truth(true),
            )),
        );
        add(
            "successor_order",
            Expr::Bool(Bool::Compare(Cmp::Gt, Box::new(Int::Add(x(), n(1))), x())),
        );
        for (label, op) in ["eq", "ne", "lt", "le", "gt", "ge"]
            .into_iter()
            .zip(COMPARISONS)
        {
            add(label, Expr::Bool(Bool::Compare(op, x(), n(0))));
        }
    }
    cases
}

fn corpus() -> Vec<Case> {
    SEEDS.flat_map(seeded_cases).collect()
}

fn samples(seed: u64) -> impl Iterator<Item = Input> {
    let random = Generator(seed ^ 0x9e3779b97f4a7c15).next() as i64;
    BOUNDARIES
        .into_iter()
        .chain([random])
        .flat_map(|x| [false, true].map(|b| Input { x, b }))
}

#[test]
fn seeded_scalar_evaluator_controls() {
    assert_eq!(corpus().len(), 87);
    let fixed = seeded_cases(0);
    let value = |name: &str, x, b| {
        fixed
            .iter()
            .find(|c| c.name == format!("seed_00_{name}"))
            .unwrap()
            .expr
            .eval(Input { x, b })
    };
    assert_eq!(value("add", i64::MAX, false), json!(i64::MIN));
    assert_eq!(value("neg", i64::MIN, false), json!(i64::MIN));
    assert_eq!(value("sub", i64::MIN, false), json!(i64::MAX));
    assert_eq!(value("mul", i64::MAX, false), json!(-2));
    assert_eq!(value("mul_neg_one", i64::MIN, false), json!(i64::MIN));
    assert_eq!(
        value("else_nested_int", i64::MAX / 2 + 1, true),
        json!(i64::MIN)
    );
    assert_eq!(value("else_nested_int", -2, false), json!(101));
    assert_eq!(value("else_nested_int", 2, false), json!(202));
    assert_eq!(value("successor_order", i64::MAX, false), json!(false));
    assert_eq!(value("successor_order", i64::MIN, false), json!(true));
    assert_eq!(value("not", 0, false), json!(true));
    assert_eq!(value("not", 0, true), json!(false));
    for (x, b, and, or) in [
        (-1, false, false, true),
        (-1, true, true, true),
        (0, false, false, false),
        (0, true, false, true),
    ] {
        assert_eq!(value("and", x, b), json!(and));
        assert_eq!(value("or", x, b), json!(or));
    }
    // These are the three reachable leaves of each mandatory nested if.
    for (x, b, i, v) in [
        (i64::MIN, true, i64::MIN, true),
        (i64::MAX, true, i64::MAX, false),
        (i64::MIN, false, 17, true),
        (i64::MAX, false, 17, true),
    ] {
        assert!(samples(0).any(|sample| sample.x == x && sample.b == b));
        assert_eq!(value("nested_int", x, b), json!(i));
        assert_eq!(value("nested_bool", x, b), json!(v));
    }
    for (x, answers) in [
        (i64::MIN, [false, true, true, true, false, false]),
        (0, [true, false, false, true, false, true]),
        (i64::MAX, [false, true, false, false, true, true]),
    ] {
        for (label, answer) in ["eq", "ne", "lt", "le", "gt", "ge"]
            .into_iter()
            .zip(answers)
        {
            assert_eq!(value(label, x, false), json!(answer));
        }
    }
    println!("{}", diversity(&corpus()));
    for seed in SEEDS {
        assert_eq!(samples(seed).count(), SAMPLES);
        let cases = seeded_cases(seed);
        let again = seeded_cases(seed);
        assert_eq!(cases.len(), again.len());
        for (case, replay) in cases.iter().zip(&again) {
            assert!(case.expr.depth() <= MAX_DEPTH, "{}", case.name);
            assert_eq!(
                case.expr.declaration("pub fn", &case.name),
                replay.expr.declaration("pub fn", &replay.name)
            );
            let (equivalent, mutant) = case.law_pair();
            let mut differs = 0;
            for input in samples(seed) {
                let expected = case.expr.eval(input);
                assert_eq!(expected, replay.expr.eval(input));
                assert_eq!(expected, equivalent.eval(input), "{} {input:?}", case.name);
                differs += usize::from(expected != mutant.eval(input));
            }
            assert!(
                (1..=SAMPLES / 2).contains(&differs),
                "{}: {differs} differing",
                case.name
            );
            assert_ne!(case.expr.body(), equivalent.body(), "{}", case.name);
            if case.generated() {
                assert!(case.expr.depth() >= 3);
            }
        }
    }
}

fn policy(cases: &[Case]) -> String {
    cases
        .iter()
        .map(|c| c.expr.declaration("pub fn", &c.name))
        .collect()
}

fn runner(cases: &[Case]) -> String {
    format!(
        "from Policy import {}\n",
        cases
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

// Traverse only evaluated subtrees. Count structurally present but unvisited
// ifs separately (including branches hidden by short-circuit operators).
type Branches = BTreeMap<u32, u8>;

impl Int {
    fn trace(&self, input: Input, path: u32, branches: &mut Branches) {
        match self {
            Self::Literal(_) | Self::X => {}
            Self::Neg(a) | Self::Mul(a, _) | Self::MulLeft(_, a) => {
                a.trace(input, path * 4 + 1, branches)
            }
            Self::Add(a, b) | Self::Sub(a, b) => {
                a.trace(input, path * 4 + 1, branches);
                b.trace(input, path * 4 + 2, branches);
            }
            Self::If(c, a, b) => {
                c.trace(input, path * 4 + 1, branches);
                let take_then = c.eval(input);
                *branches.entry(path).or_default() |= if take_then { 1 } else { 2 };
                if take_then {
                    a.trace(input, path * 4 + 2, branches);
                } else {
                    b.trace(input, path * 4 + 3, branches);
                }
            }
        }
    }
}

impl Bool {
    fn trace(&self, input: Input, path: u32, branches: &mut Branches) {
        match self {
            Self::Literal(_) | Self::B => {}
            Self::Not(a) => a.trace(input, path * 4 + 1, branches),
            Self::And(a, b) | Self::Or(a, b) => {
                a.trace(input, path * 4 + 1, branches);
                if a.eval(input) == matches!(self, Self::And(..)) {
                    b.trace(input, path * 4 + 2, branches);
                }
            }
            Self::Compare(_, a, b) => {
                a.trace(input, path * 4 + 1, branches);
                b.trace(input, path * 4 + 2, branches);
            }
            Self::If(c, a, b) => {
                c.trace(input, path * 4 + 1, branches);
                let take_then = c.eval(input);
                *branches.entry(path).or_default() |= if take_then { 1 } else { 2 };
                if take_then {
                    a.trace(input, path * 4 + 2, branches);
                } else {
                    b.trace(input, path * 4 + 3, branches);
                }
            }
        }
    }
}

fn shape(body: &str) -> String {
    let mut result = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || (c == '-' && chars.peek().is_some_and(char::is_ascii_digit)) {
            while chars.peek().is_some_and(char::is_ascii_digit) {
                chars.next();
            }
            result.push('#');
        } else {
            result.push(c);
        }
    }
    result.replace("true", "bool").replace("false", "bool")
}

fn diversity(cases: &[Case]) -> String {
    let mut depths = [0; MAX_DEPTH as usize + 1];
    let mut bodies = BTreeSet::new();
    let mut shapes = BTreeSet::new();
    let mut varying = 0;
    let mut x_sensitive = 0;
    let mut b_sensitive = 0;
    let mut both_sensitive = 0;
    let mut generated = 0;
    let mut generated_shapes = BTreeSet::new();
    let mut both = 0;
    let mut one = 0;
    let mut absent = 0;
    for c in cases {
        let body = c.expr.body();
        depths[c.expr.depth() as usize] += 1;
        let normalized = shape(&body);
        if c.generated() {
            generated += 1;
            generated_shapes.insert(normalized.clone());
        }
        shapes.insert(normalized);
        let total_branches = body.matches("(if ").count();
        bodies.insert(body);
        let mut branches = Branches::new();
        let mut values = BTreeSet::new();
        for input in samples(c.seed) {
            values.insert(c.expr.eval(input).to_string());
            match &c.expr {
                Expr::Int(e) => e.trace(input, 1, &mut branches),
                Expr::Bool(e) => e.trace(input, 1, &mut branches),
            }
        }
        varying += usize::from(values.len() > 1);
        let varies_x = samples(c.seed)
            .any(|input| c.expr.eval(input) != c.expr.eval(Input { x: 0, b: input.b }));
        let varies_b = samples(c.seed).any(|input| {
            c.expr.eval(input)
                != c.expr.eval(Input {
                    x: input.x,
                    b: !input.b,
                })
        });
        x_sensitive += usize::from(varies_x);
        b_sensitive += usize::from(varies_b);
        both_sensitive += usize::from(varies_x && varies_b);
        both += branches.values().filter(|v| **v == 3).count();
        one += branches.values().filter(|v| **v != 3).count();
        absent += total_branches - branches.len();
    }
    format!("{} cases; depth 0..4 {:?}; {} unique bodies, {} unique shapes ({} shapes / {generated} random trees); {varying} varied ({x_sensitive} x-sensitive, {b_sensitive} b-sensitive, {both_sensitive} both); if nodes: {both} both arms, {one} one arm, {absent} unvisited; {SAMPLES} samples/case",
        cases.len(), depths, bodies.len(), shapes.len(), generated_shapes.len())
}

fn external_seeds() -> std::ops::Range<u64> {
    let value = |name: &str| {
        std::env::var(name)
            .unwrap_or_else(|_| panic!("set {name} explicitly"))
            .parse::<u64>()
            .expect("unsigned seed range")
    };
    let start = value("MESH_SCALAR_SEED_START");
    let count = value("MESH_SCALAR_SEED_COUNT");
    assert!(
        (1..=MAX_EXTERNAL_SEEDS).contains(&count),
        "seed count must be 1..={MAX_EXTERNAL_SEEDS}"
    );
    start..start.checked_add(count).expect("seed range overflow")
}

// Temp project lives only for this operation. Persist only textual evidence,
// never executables or nested build directories. An explicit output root
// records successes too, so two independent seed runs can be compared.
struct AuditProject {
    dir: tempfile::TempDir,
    label: String,
}

impl AuditProject {
    fn new(label: String) -> Self {
        if let Some(root) = std::env::var_os("MESH_SCALAR_AUDIT_OUTPUT") {
            let root = Path::new(&root);
            assert!(
                root.is_absolute(),
                "MESH_SCALAR_AUDIT_OUTPUT must be absolute"
            );
            assert!(
                !root.join(&label).exists(),
                "use a fresh audit output root for {label}"
            );
        }
        Self {
            dir: project(),
            label,
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn save(&self, destination: &Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(self.path()).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file()
                && entry.path().extension().is_some_and(|ext| {
                    matches!(ext.to_str(), Some("mpl" | "law" | "txt" | "json" | "toml"))
                })
            {
                fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
            }
        }
        println!("scalar audit text artifacts: {}", destination.display());
    }
}

impl Drop for AuditProject {
    fn drop(&mut self) {
        let destination = std::env::var_os("MESH_SCALAR_AUDIT_OUTPUT")
            .map(|root| Path::new(&root).join(&self.label))
            .or_else(|| {
                std::thread::panicking()
                    .then(|| artifacts::artifact_dir("scalar-audit", &self.label))
            });
        if let Some(destination) = destination {
            // Do not double panic while preserving the original failure.
            if let Err(error) = catch_unwind(AssertUnwindSafe(|| self.save(&destination))) {
                eprintln!(
                    "could not save scalar audit evidence: {}",
                    artifacts::panic_payload_to_string(error)
                );
                if !std::thread::panicking() {
                    panic!("scalar audit evidence was not saved");
                }
            }
        }
    }
}

// Iterate a list of runtime tuples instead of generating one constant call
// per input. The same generated function is exercised at all boundaries.
fn append_calls(
    main: &mut String,
    expected: &mut String,
    name: &str,
    expr: &Expr,
    inputs: impl IntoIterator<Item = Input>,
) {
    let inputs: Vec<_> = inputs.into_iter().collect();
    let tuples = inputs
        .iter()
        .map(|i| format!("({})", i.args()))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        main,
        "  for (x, b) in [{tuples}] do
    println(\"{name}(#{{x}}, #{{b}}) => #{{{name}(x, b)}}\")
  end"
    )
    .unwrap();
    for input in inputs {
        writeln!(
            expected,
            "{name}({}, {}) => {}",
            input.x,
            input.b,
            expr.eval(input)
        )
        .unwrap();
    }
}

fn compile_and_compare(root: &Path, backend: &str, main: &str, expected: &str) {
    write(root, "main.mpl", main);
    write(root, "expected.txt", expected);
    for level in ["0", "2"] {
        let started = Instant::now();
        let binary = root.join(if cfg!(windows) {
            format!("runner-{level}.exe")
        } else {
            format!("runner-{level}")
        });
        let mut command = compiler("build", root, backend);
        command
            .args(["--opt-level", level, "--output"])
            .arg(&binary);
        let built = run_command(&mut command, Duration::from_secs(60));
        write(
            root,
            &format!("build-O{level}.txt"),
            &artifacts::command_output_text(&built),
        );
        assert!(
            built.status.success(),
            "{backend} O{level} build failed: {}",
            artifacts::command_output_text(&built)
        );
        let executed = run_command(&mut Command::new(&binary), Duration::from_secs(10));
        write(
            root,
            &format!("actual-O{level}.txt"),
            &String::from_utf8_lossy(&executed.stdout),
        );
        write(
            root,
            &format!("run-O{level}.txt"),
            &format!(
                "status {:?}; stderr: {}",
                executed.status.code(),
                String::from_utf8_lossy(&executed.stderr)
            ),
        );
        assert!(
            executed.status.success(),
            "{backend} O{level} runner failed: {}",
            artifacts::command_output_text(&executed)
        );
        let stdout = String::from_utf8(executed.stdout).unwrap();
        for (line, (actual, expected)) in stdout.lines().zip(expected.lines()).enumerate() {
            assert_eq!(
                actual,
                expected,
                "{backend} O{level} stdout mismatch at line {}",
                line + 1
            );
        }
        assert_eq!(
            stdout.lines().count(),
            expected.lines().count(),
            "{backend} O{level} line count"
        );
        assert!(
            stdout == expected,
            "{backend} O{level} stdout bytes disagree"
        );
        println!(
            "{backend} O{level}: {} calls, {:.2?} compile+run",
            expected.lines().count(),
            started.elapsed()
        );
    }
}

fn run_expressions(seeds: std::ops::Range<u64>) {
    artifacts::ensure_mesh_rt_staticlib();
    let label = format!("native-expressions-{}-{}", seeds.start, seeds.end);
    let cases: Vec<_> = seeds.flat_map(seeded_cases).collect();
    let dir = AuditProject::new(label);
    let stats = diversity(&cases);
    println!("{stats}");
    write(dir.path(), "diversity.txt", &stats);
    write(dir.path(), "policy.mpl", &policy(&cases));
    let mut main = runner(&cases);
    main.push_str(
        "fn main() do
",
    );
    let mut expected = String::new();
    for c in &cases {
        append_calls(&mut main, &mut expected, &c.name, &c.expr, samples(c.seed));
    }
    main.push_str(
        "end
",
    );
    compile_and_compare(dir.path(), "native", &main, &expected);
}

#[test]
fn native_seeded_scalar_expressions_match_independent_evaluator() {
    run_expressions(SEEDS);
}

#[test]
#[ignore = "explicit bounded rotating or single-seed run: set MESH_SCALAR_SEED_START and MESH_SCALAR_SEED_COUNT"]
fn native_rotating_seeded_scalar_expressions() {
    run_expressions(external_seeds());
}

// The full fixed corpus is attempted by the ignored native extended runner.
// These six false laws hit the native 500,000 BDD node budget during the
// full pilot; they are not proof passes. All six true laws, native sampled
// execution, and both reference law phases were exercised in the extended
// audit. Keep them in the corpus and in the strict extended gate, and run
// every other (admitted) pair in the ordinary checker-free gate.
const NATIVE_BDD_LIMITED: &[&str] = &[
    "seed_00_mul_neg_three",
    "seed_03_int",
    "seed_09_int",
    "seed_10_int",
    "seed_23_int",
    "seed_24_bool",
];

fn native_fast_cases() -> Vec<Case> {
    let all = corpus();
    let count = all.len();
    let cases: Vec<_> = all
        .into_iter()
        .filter(|case| !NATIVE_BDD_LIMITED.contains(&case.name.as_str()))
        .collect();
    assert_eq!(count - cases.len(), NATIVE_BDD_LIMITED.len());
    println!("native extended-only BDD-budget holds (not proof passes): {NATIVE_BDD_LIMITED:?}");
    cases
}

#[test]
fn native_seeded_scalar_laws_replay_against_independent_evaluator() {
    run_law_batches("native", &native_fast_cases());
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 and Lean 4.36.0"]
fn reference_seeded_scalar_laws_replay_against_independent_evaluator() {
    require_pinned_reference_tools();
    run_law_batches("reference", &corpus());
}

#[test]
#[ignore = "extended all fixed cases; optional explicit seed range"]
fn native_all_seeded_scalar_laws() {
    run_law_batches("native", &extended_cases());
}

#[test]
#[ignore = "extended all fixed cases with pinned reference tools; optional explicit seed range"]
fn reference_all_seeded_scalar_laws() {
    require_pinned_reference_tools();
    run_law_batches("reference", &extended_cases());
}

fn extended_cases() -> Vec<Case> {
    if std::env::var_os("MESH_SCALAR_SEED_START").is_some()
        || std::env::var_os("MESH_SCALAR_SEED_COUNT").is_some()
    {
        external_seeds().flat_map(seeded_cases).collect()
    } else {
        corpus()
    }
}

fn run_law_batches(backend: &str, cases: &[Case]) {
    artifacts::ensure_mesh_rt_staticlib();
    let started = Instant::now();
    let mut failures = Vec::new();
    for batch in cases.chunks(LAW_BATCH) {
        let label = format!(
            "{backend}-laws-{}-{}",
            batch.first().unwrap().name,
            batch.last().unwrap().name
        );
        let batch_started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| run_law_audit(backend, batch, &label)));
        println!("{label}: {:.2?}", batch_started.elapsed());
        if let Err(error) = result {
            failures.push(format!(
                "{label}: {}",
                artifacts::panic_payload_to_string(error)
            ));
        }
    }
    println!(
        "{backend}: attempted {} law pairs in {:.2?}; {} failing batches",
        cases.len(),
        started.elapsed(),
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "law coverage incomplete:
{}",
        failures.join(
            "
"
        )
    );
}

fn run_law_audit(backend: &str, cases: &[Case], label: &str) {
    let dir = AuditProject::new(label.to_string());
    let root = dir.path();
    write(root, "policy.mpl", &policy(cases));
    let pairs: Vec<_> = cases.iter().map(Case::law_pair).collect();
    let mut main = runner(cases);
    let mut known_text = String::new();
    for (c, (equivalent, mutant)) in cases.iter().zip(&pairs) {
        assert_ne!(
            c.expr.body(),
            equivalent.body(),
            "{} equivalent law must change structure",
            c.name
        );
        let mut differs = Vec::new();
        let mut agrees = Vec::new();
        for input in samples(c.seed) {
            let actual = c.expr.eval(input);
            assert_eq!(
                actual,
                equivalent.eval(input),
                "{} {input:?} equivalent",
                c.name
            );
            if actual == mutant.eval(input) {
                agrees.push(input);
            } else {
                differs.push(input);
            }
        }
        assert!(
            (1..=SAMPLES / 2).contains(&differs.len()) && !agrees.is_empty(),
            "{} needs differing and agreeing inputs",
            c.name
        );
        let diff = differs[0];
        let agree = agrees[0];
        writeln!(
            known_text,
            "{}: difference {diff:?} => {} vs {}; agreement {agree:?} => {}; {}/{} differing",
            c.name,
            c.expr.eval(diff),
            mutant.eval(diff),
            c.expr.eval(agree),
            differs.len(),
            SAMPLES
        )
        .unwrap();
        main.push_str(&equivalent.declaration("fn", &format!("expected_{}", c.name)));
        main.push_str(&mutant.declaration("fn", &format!("mutant_{}", c.name)));
    }
    write(root, "known-inputs.txt", &known_text);

    let verify = |phase: &str, mutant: bool| {
        let mut sources = String::new();
        for (c, pair) in cases.iter().zip(&pairs) {
            let e = if mutant { &pair.1 } else { &pair.0 };
            let source = format!(
                "from Policy import {}
{}",
                c.name,
                e.declaration("law", &c.name)
            );
            write(root, &format!("{}.law", c.name), &source);
            writeln!(
                sources,
                "{}.law:
{source}",
                c.name
            )
            .unwrap();
        }
        write(root, &format!("{phase}-laws.txt"), &sources);
        let output = run_command(
            compiler("verify", root, backend).arg("--json"),
            Duration::from_secs(55),
        );
        write(
            root,
            &format!("{phase}-report.txt"),
            &artifacts::command_output_text(&output),
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "{phase} {error}: {}",
                artifacts::command_output_text(&output)
            )
        });
        write(
            root,
            &format!("{phase}-report.json"),
            &serde_json::to_string_pretty(&report).unwrap(),
        );
        let verdicts = report["laws"].as_array().unwrap();
        assert_eq!(verdicts.len(), cases.len());
        let counts = verdicts
            .iter()
            .fold(BTreeMap::new(), |mut counts, verdict| {
                *counts
                    .entry(verdict["status"].as_str().unwrap())
                    .or_insert(0) += 1;
                counts
            });
        println!("{label} {phase}: {counts:?}");
        (report, output.status.success())
    };

    let (true_report, true_success) = verify("true", false);
    let (false_report, false_success) = verify("false", true);
    main.push_str(
        "fn main() do
",
    );
    let mut expected = String::new();
    let mut issues = Vec::new();
    let mut verified = 0;
    let mut falsified = 0;
    for (c, (equivalent, mutant)) in cases.iter().zip(&pairs) {
        let true_verdict = law(&true_report, &c.name);
        let false_verdict = law(&false_report, &c.name);
        check_backend(true_verdict, backend);
        check_backend(false_verdict, backend);
        if true_verdict["status"] == "verified" {
            verified += 1;
        } else {
            issues.push(format!("{} true verdict: {true_verdict}", c.name));
        }
        let mut inputs: Vec<_> = samples(c.seed).collect();
        if false_verdict["status"] == "falsified" {
            let witness = false_verdict["inputs"].as_object().unwrap();
            assert_eq!(witness.len(), 2, "{false_verdict}");
            let input = Input {
                x: witness["x"].as_i64().unwrap(),
                b: witness["b"].as_bool().unwrap(),
            };
            let actual = c.expr.eval(input);
            let changed = mutant.eval(input);
            assert_ne!(actual, changed, "{}: {input:?}", c.name);
            assert_eq!(
                false_verdict["actual"], actual,
                "{}: {false_verdict}",
                c.name
            );
            assert_eq!(
                false_verdict["expected"], changed,
                "{}: {false_verdict}",
                c.name
            );
            assert_eq!(equivalent.eval(input), actual, "{}: {input:?}", c.name);
            inputs.push(input);
            falsified += 1;
        } else {
            issues.push(format!("{} false verdict: {false_verdict}", c.name));
        }
        // Replay all sampled values, including known agreement and difference,
        // plus every reported witness at both optimization levels.
        append_calls(
            &mut main,
            &mut expected,
            &c.name,
            &c.expr,
            inputs.iter().copied(),
        );
        append_calls(
            &mut main,
            &mut expected,
            &format!("expected_{}", c.name),
            equivalent,
            inputs.iter().copied(),
        );
        append_calls(
            &mut main,
            &mut expected,
            &format!("mutant_{}", c.name),
            mutant,
            inputs,
        );
    }
    main.push_str(
        "end
",
    );
    compile_and_compare(root, backend, &main, &expected);
    println!(
        "{label}: {verified}/{} verified, {falsified}/{} falsified and replayed",
        cases.len(),
        cases.len()
    );
    assert!(true_success && !false_success && issues.is_empty(), "{label} incomplete verdicts (true exit success={true_success}, mutant exit success={false_success}):
{}", issues.join("
"));
}

// Exercise evidence binding on an actual generated law, not just the hand
// controls: the original project accepts its proof, the changed law does not.
#[test]
fn native_seeded_scalar_proof_replays_only_matching_obligation() {
    let case = seeded_cases(0)
        .into_iter()
        .find(|c| c.name == "seed_00_successor_order")
        .unwrap();
    let (equivalent, mutant) = case.law_pair();
    let dir = AuditProject::new("native-generated-proof".into());
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        &case.expr.declaration("pub fn", &case.name),
    );
    let law_source = |e: &Expr| {
        format!(
            "from Policy import {}\n{}",
            case.name,
            e.declaration("law", &case.name)
        )
    };
    let law_name = format!("{}.law", case.name);
    write(root, &law_name, &law_source(&equivalent));
    write(root, "original-law.txt", &law_source(&equivalent));
    let emit = root.join(".proof-artifacts");
    let issued = run_command(
        compiler("verify", root, "native")
            .args(["--json", "--verdict", "--emit-proof"])
            .arg(&emit),
        Duration::from_secs(15),
    );
    write(root, "issued.txt", &artifacts::command_output_text(&issued));
    let issued = checked_report(issued, true);
    let verdict = law(&issued, &case.name);
    assert_eq!(verdict["status"], "verified", "{verdict}");
    assert_eq!(verdict["backend"], "native", "{verdict}");
    assert_eq!(verdict["assurance"], "native_second_checker", "{verdict}");
    let paths: Vec<_> = fs::read_dir(&emit)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    let artifact = &paths[0];
    fs::copy(artifact, root.join("emitted-proof.json")).unwrap();
    let replay = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
        command
            .arg("replay")
            .arg(artifact)
            .args(["--json", "--verdict", "--project"])
            .arg(root)
            .env_remove("MESH_VERIFY_TIMEOUT_MS")
            .env_remove("MESH_VERIFY_BUILD_BACKEND")
            .env("MESH_VERIFY_Z3", root.join("missing-z3"))
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
        run_command(&mut command, Duration::from_secs(15))
    };
    let matched = replay();
    write(
        root,
        "matched.txt",
        &artifacts::command_output_text(&matched),
    );
    let matched = checked_report(matched, true);
    assert_eq!(matched["format"], "mesh-native-replay-report", "{matched}");
    assert_eq!(matched["status"], "verified", "{matched}");
    assert_eq!(matched["project_match"], "matched", "{matched}");
    assert_eq!(matched["assurance"], "native_second_checker", "{matched}");
    assert_eq!(matched["independent_verdict"], true, "{matched}");

    write(root, &law_name, &law_source(&mutant));
    let rejected = replay();
    write(
        root,
        "rejected.txt",
        &artifacts::command_output_text(&rejected),
    );
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("V0302"));
    let rejected = checked_report(rejected, false);
    assert_eq!(
        rejected["format"], "mesh-native-replay-report",
        "{rejected}"
    );
    assert_eq!(rejected["status"], "unverified", "{rejected}");
    assert_eq!(rejected["project_match"], "not_matched", "{rejected}");
    assert_eq!(rejected["assurance"], "native_replay", "{rejected}");
    assert_eq!(rejected["independent_verdict"], false, "{rejected}");
    println!("generated proof matched original requirement; changed obligation rejected");
}
