use super::{artifacts, checked_report, compiler, law, pinned_solver_available, project, write};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

const MAX_DEPTH: u8 = 4;
const SEEDS: std::ops::Range<u64> = 0..32;
const PARAMS: &str = "x :: Int, b :: Bool";
const ENDPOINTS: [i64; 5] = [i64::MIN, i64::MAX, -1, 0, 1];

#[derive(Clone, Debug)]
enum Int {
    Literal(i64),
    X,
    Neg(Box<Int>),
    Add(Box<Int>, Box<Int>),
    Sub(Box<Int>, Box<Int>),
    Mul(Box<Int>, i64),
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
            Self::Mul(a, k) => a.eval(input).wrapping_mul(*k),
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
            Self::Neg(a) | Self::Mul(a, _) => 1 + a.depth(),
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
        match self {
            Self::Int(e) => Self::Int(Int::Add(Box::new(e.clone()), Box::new(Int::Literal(0)))),
            Self::Bool(e) => Self::Bool(Bool::Or(
                Box::new(e.clone()),
                Box::new(Bool::Literal(false)),
            )),
        }
    }

    fn mutant(&self) -> Self {
        match self {
            Self::Int(e) => Self::Int(Int::Add(Box::new(e.clone()), Box::new(Int::Literal(1)))),
            Self::Bool(e) => Self::Bool(Bool::Not(Box::new(e.clone()))),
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
            1 => Int::Literal(ENDPOINTS[self.choice(ENDPOINTS.len() as u64)]),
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
    fn law_pair(&self) -> (Expr, Expr) {
        // The successor comparison has exactly one counterexample input (x
        // at the signed maximum), independent of the Boolean parameter.
        if self.name == "seed_00_successor_order" {
            return (
                Expr::Bool(Bool::Compare(
                    Cmp::Lt,
                    Box::new(Int::X),
                    Box::new(Int::Literal(i64::MAX)),
                )),
                Expr::Bool(Bool::Literal(true)),
            );
        }
        (self.expr.equivalent(), self.expr.mutant())
    }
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
    add("int", Expr::Int(generator.int(MAX_DEPTH)));
    add("bool", Expr::Bool(generator.bool(MAX_DEPTH)));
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
    ENDPOINTS
        .into_iter()
        .chain([random])
        .flat_map(|x| [false, true].map(|b| Input { x, b }))
}

#[test]
fn seeded_scalar_evaluator_controls() {
    assert_eq!(corpus().len(), 80);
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
    for seed in SEEDS {
        assert_eq!(samples(seed).count(), 12);
        let cases = seeded_cases(seed);
        let again = seeded_cases(seed);
        assert_eq!(cases.len(), again.len());
        for (case, replay) in cases.iter().zip(&again) {
            assert!(case.expr.depth() <= MAX_DEPTH, "{}", case.name);
            assert_eq!(
                case.expr.declaration("pub fn", &case.name),
                replay.expr.declaration("pub fn", &replay.name)
            );
            for input in samples(seed) {
                assert_eq!(case.expr.eval(input), replay.expr.eval(input));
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

fn append_call(main: &mut String, expected: &mut String, name: &str, expr: &Expr, input: Input) {
    let args = input.args();
    writeln!(main, "  println(\"{name}({args}) => #{{{name}({args})}}\")").unwrap();
    writeln!(expected, "{name}({args}) => {}", expr.eval(input)).unwrap();
}

fn compile_and_compare(root: &Path, backend: &str, main: &str, expected: &str) {
    write(root, "main.mpl", main);
    println!("{backend} main.mpl:\n{main}\nexpected stdout:\n{expected}");
    for level in ["0", "2"] {
        let binary = root.join(if cfg!(windows) {
            format!("runner-{level}.exe")
        } else {
            format!("runner-{level}")
        });
        let mut command = compiler("build", root, backend);
        command
            .args(["--opt-level", level, "--output"])
            .arg(&binary);
        println!("build: {command:?}");
        let built = command.output().unwrap();
        println!("{}", artifacts::command_output_text(&built));
        assert!(built.status.success(), "{backend} O{level} build failed");
        let executed = Command::new(&binary).output().unwrap();
        println!(
            "{backend} O{level} run {binary:?}:\n{}",
            artifacts::command_output_text(&executed)
        );
        assert!(
            executed.status.success(),
            "{backend} O{level} runner failed"
        );
        let stdout = String::from_utf8(executed.stdout).unwrap();
        assert_eq!(
            stdout.lines().count(),
            expected.lines().count(),
            "{backend} O{level} line count"
        );
        for (actual, expected) in stdout.lines().zip(expected.lines()) {
            assert_eq!(actual, expected, "{backend} O{level} stdout mismatch");
        }
        assert_eq!(stdout, expected, "{backend} O{level} stdout bytes");
    }
}

#[test]
fn native_seeded_scalar_expressions_match_independent_evaluator() {
    seeded_scalar_evaluator_controls();
    artifacts::ensure_mesh_rt_staticlib();
    let cases = corpus();
    let dir = project();
    let source = policy(&cases);
    println!("seeds 0..32, depth <= {MAX_DEPTH}; policy.mpl:\n{source}");
    write(dir.path(), "policy.mpl", &source);
    let mut main = runner(&cases);
    main.push_str("fn main() do\n");
    let mut expected = String::new();
    for c in &cases {
        for input in samples(c.seed) {
            append_call(&mut main, &mut expected, &c.name, &c.expr, input);
        }
    }
    main.push_str("end\n");
    compile_and_compare(dir.path(), "native", &main, &expected);
    println!(
        "{} expressions, {} inputs, 2 optimization levels",
        cases.len(),
        expected.lines().count()
    );
}

// A fixed common proof budget: the complete 32-seed corpus is native-executed;
// these named expressions (two mandatory controls, four parameter-dependent
// random trees) are additionally checked by both proof backends. Other cases
// are native-only for this pilot, not classified as unsupported obligations.
const LAW_CASES: &[&str] = &[
    "seed_00_successor_order",
    "seed_00_nested_int",
    "seed_01_int",
    "seed_06_bool",
    "seed_13_int",
    "seed_27_bool",
];

#[test]
fn native_seeded_scalar_laws_replay_against_independent_evaluator() {
    run_law_audit("native");
}

#[test]
fn reference_seeded_scalar_laws_replay_against_independent_evaluator() {
    if pinned_solver_available() {
        run_law_audit("reference");
    }
}

fn run_law_audit(backend: &str) {
    seeded_scalar_evaluator_controls();
    artifacts::ensure_mesh_rt_staticlib();
    let cases: Vec<_> = corpus()
        .into_iter()
        .filter(|c| LAW_CASES.contains(&c.name.as_str()))
        .collect();
    assert_eq!(cases.len(), LAW_CASES.len());
    let dir = project();
    let root = dir.path();
    let source = policy(&cases);
    write(root, "policy.mpl", &source);
    println!("{backend} law subset {LAW_CASES:?}; policy.mpl:\n{source}");
    let verify = |success| {
        let mut command = compiler("verify", root, backend);
        command.arg("--json");
        if backend == "native" {
            command
                .env("MESH_VERIFY_Z3", root.join("missing-z3"))
                .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
        }
        println!("verify: {command:?}");
        let output = command.output().unwrap();
        println!("{}", artifacts::command_output_text(&output));
        let report = checked_report(output, success);
        if backend == "native" {
            for verdict in report["laws"].as_array().unwrap() {
                assert_eq!(verdict["backend"], "native", "{verdict}");
            }
        }
        report
    };
    let mut main = runner(&cases);
    for c in &cases {
        let (equivalent, mutant) = c.law_pair();
        for input in samples(c.seed) {
            assert_eq!(
                c.expr.eval(input),
                equivalent.eval(input),
                "{} {input:?}",
                c.name
            );
        }
        // For every pair, the independently evaluated maximum/true input is
        // known to contradict the mutant, even when the solver picks another.
        let known = Input {
            x: i64::MAX,
            b: true,
        };
        let actual = c.expr.eval(known);
        let changed = mutant.eval(known);
        assert_ne!(actual, changed, "{} {known:?}", c.name);
        println!(
            "{} known difference at {known:?}: actual={actual}, mutant={changed}",
            c.name
        );
        let source = format!(
            "from Policy import {}\n{}",
            c.name,
            equivalent.declaration("law", &c.name)
        );
        println!("true {}.law:\n{source}", c.name);
        write(root, &format!("{}.law", c.name), &source);
        main.push_str(&equivalent.declaration("fn", &format!("expected_{}", c.name)));
        main.push_str(&mutant.declaration("fn", &format!("mutant_{}", c.name)));
    }
    let true_report = verify(true);
    assert_eq!(true_report["laws"].as_array().unwrap().len(), cases.len());
    for c in &cases {
        assert_eq!(
            law(&true_report, &c.name)["status"],
            "verified",
            "{}: {true_report}",
            c.name
        );
    }
    for c in &cases {
        let source = format!(
            "from Policy import {}\n{}",
            c.name,
            c.law_pair().1.declaration("law", &c.name)
        );
        println!("false {}.law:\n{source}", c.name);
        write(root, &format!("{}.law", c.name), &source);
    }
    let false_report = verify(false);
    assert_eq!(false_report["laws"].as_array().unwrap().len(), cases.len());
    main.push_str("fn main() do\n");
    let mut expected = String::new();
    for c in &cases {
        let verdict = law(&false_report, &c.name);
        assert_eq!(verdict["status"], "falsified", "{}: {verdict}", c.name);
        let inputs = verdict["inputs"].as_object().unwrap();
        assert_eq!(inputs.len(), 2, "{verdict}");
        let input = Input {
            x: inputs["x"].as_i64().unwrap(),
            b: inputs["b"].as_bool().unwrap(),
        };
        let actual = c.expr.eval(input);
        let (equivalent, mutant) = c.law_pair();
        let changed = mutant.eval(input);
        assert_ne!(actual, changed, "{}: {input:?}", c.name);
        assert_eq!(verdict["actual"], actual, "{}: {verdict}", c.name);
        assert_eq!(verdict["expected"], changed, "{}: {verdict}", c.name);
        append_call(&mut main, &mut expected, &c.name, &c.expr, input);
        append_call(
            &mut main,
            &mut expected,
            &format!("mutant_{}", c.name),
            &mutant,
            input,
        );
        for sample in samples(c.seed) {
            append_call(&mut main, &mut expected, &c.name, &c.expr, sample);
            append_call(
                &mut main,
                &mut expected,
                &format!("expected_{}", c.name),
                &equivalent,
                sample,
            );
        }
    }
    main.push_str("end\n");
    compile_and_compare(root, backend, &main, &expected);
    println!(
        "{backend}: {} verified, {} falsified and independently replayed witnesses, {} calls per O0/O2 executable",
        cases.len(),
        cases.len(),
        expected.lines().count()
    );
}
