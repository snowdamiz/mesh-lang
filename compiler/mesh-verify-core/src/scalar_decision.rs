//! Bounded, deterministic reduced ordered BDD search for scalar obligations.
//!
//! This is a search procedure, not the evidence checker. Gate-by-gate BDD
//! construction produces candidate evidence for equivalence, and a satisfying
//! assignment to the disagreement gate produces a candidate counterexample.
//! Both kinds of result must pass their respective independent checks before
//! being returned. Exhaustion is an error, never a successful decision.

use crate::scalar::{Model, ModelError, Sort, Value};
use crate::scalar_certificate::{
    self, BddNode, Certificate, CertificateError, FALSE, MAX_BDD_NODES, TRUE,
};
use crate::scalar_circuit::{Circuit, CircuitError, CircuitProfile, Gate};
use mesh_common::work_control::{WorkControl, WorkStopped};
use std::collections::HashMap;
use std::fmt;

/// Counts gate processing and each visit/completion of a Shannon apply
/// frame, including cache hits and simplifications. It also bounds the number
/// of memo table entries independently of the certificate's node limit.
pub const MAX_SEARCH_STEPS: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Equivalent(Certificate),
    Different {
        inputs: Vec<Value>,
        actual: Value,
        expected: Value,
    },
}

#[derive(Debug)]
pub enum DecisionError {
    Stopped(WorkStopped),
    Circuit(CircuitError),
    Certificate(CertificateError),
    Evaluation(ModelError),
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Allocation,
    InvalidCandidate,
}

impl From<WorkStopped> for DecisionError {
    fn from(stop: WorkStopped) -> Self {
        Self::Stopped(stop)
    }
}

impl fmt::Display for DecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped(stop) => stop.fmt(f),
            Self::Circuit(e) => write!(f, "scalar circuit: {e}"),
            Self::Certificate(e) => write!(f, "scalar certificate: {e}"),
            Self::Evaluation(e) => write!(f, "scalar counterexample evaluation: {e}"),
            Self::LimitExceeded { resource, limit } => {
                write!(f, "scalar decision {resource} limit exceeded ({limit})")
            }
            Self::Allocation => write!(f, "scalar decision allocation failed"),
            Self::InvalidCandidate => write!(f, "scalar decision produced an invalid candidate"),
        }
    }
}

impl std::error::Error for DecisionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Circuit(e) => Some(e),
            Self::Certificate(e) => Some(e),
            Self::Evaluation(e) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Op {
    And,
    Xor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Apply {
    op: Op,
    lhs: u32,
    rhs: u32,
}

impl Apply {
    fn new(op: Op, a: u32, b: u32) -> Self {
        // Both operators commute; this is only a memoization key, not a
        // change to the circuit being certified.
        Self {
            op,
            lhs: a.min(b),
            rhs: a.max(b),
        }
    }

    fn trivial(self) -> Option<u32> {
        match self.op {
            Op::And if self.lhs == FALSE => Some(FALSE),
            Op::And if self.lhs == TRUE || self.lhs == self.rhs => Some(self.rhs),
            Op::Xor if self.lhs == FALSE => Some(self.rhs),
            Op::Xor if self.lhs == self.rhs => Some(FALSE),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Frame {
    Visit(Apply),
    // The two child values are on the result stack, low followed by high.
    Finish { key: Apply, var: u32 },
}

type Result<T> = std::result::Result<T, DecisionError>;

struct Search<'a> {
    work: &'a WorkControl<'a>,
    nodes: Vec<BddNode>,
    unique: HashMap<(u32, u32, u32), u32>,
    memo: HashMap<Apply, u32>,
    steps: usize,
    step_limit: usize,
    node_limit: usize,
    frames: Vec<Frame>,
    results: Vec<u32>,
}

impl<'a> Search<'a> {
    fn new(step_limit: usize, node_limit: usize, work: &'a WorkControl<'a>) -> Self {
        Self {
            work,
            nodes: Vec::new(),
            unique: HashMap::new(),
            memo: HashMap::new(),
            steps: 0,
            step_limit,
            node_limit,
            frames: Vec::new(),
            results: Vec::new(),
        }
    }

    fn tick(&mut self) -> Result<()> {
        self.work.charge(1)?;
        if self.steps >= self.step_limit {
            return Err(DecisionError::LimitExceeded {
                resource: "search steps",
                limit: self.step_limit,
            });
        }
        self.steps += 1;
        Ok(())
    }

    fn node(&self, id: u32) -> Option<&BddNode> {
        id.checked_sub(2).and_then(|i| self.nodes.get(i as usize))
    }

    fn var(&self, id: u32) -> Result<u32> {
        if id <= TRUE {
            Ok(u32::MAX)
        } else {
            self.node(id)
                .map(|n| n.var)
                .ok_or(DecisionError::InvalidCandidate)
        }
    }

    fn split(&self, id: u32, var: u32) -> Result<(u32, u32)> {
        match self.var(id)? {
            v if v == var => self
                .node(id)
                .map(|n| (n.low, n.high))
                .ok_or(DecisionError::InvalidCandidate),
            v if v > var => Ok((id, id)),
            _ => Err(DecisionError::InvalidCandidate),
        }
    }

    fn intern(&mut self, var: u32, low: u32, high: u32) -> Result<u32> {
        // Shannon reduction and full-key uniqueness give the canonical BDD
        // for a fixed variable order. Children already exist and have strictly
        // greater variables (terminals use the sentinel MAX).
        if var >= self.var(low)? || var >= self.var(high)? {
            return Err(DecisionError::InvalidCandidate);
        }
        if low == high {
            return Ok(low);
        }
        let key = (var, low, high);
        if let Some(&id) = self.unique.get(&key) {
            return Ok(id);
        }
        if self.nodes.len() >= self.node_limit {
            return Err(DecisionError::LimitExceeded {
                resource: "BDD nodes",
                limit: self.node_limit,
            });
        }
        let id = u32::try_from(self.nodes.len())
            .ok()
            .and_then(|n| n.checked_add(2))
            .ok_or(DecisionError::InvalidCandidate)?;
        self.nodes
            .try_reserve(1)
            .map_err(|_| DecisionError::Allocation)?;
        self.unique
            .try_reserve(1)
            .map_err(|_| DecisionError::Allocation)?;
        self.nodes.push(BddNode { var, low, high });
        self.unique.insert(key, id);
        Ok(id)
    }

    fn push_result(&mut self, root: u32) -> Result<()> {
        self.results
            .try_reserve(1)
            .map_err(|_| DecisionError::Allocation)?;
        self.results.push(root);
        Ok(())
    }

    fn apply(&mut self, key: Apply) -> Result<u32> {
        // Explicit postorder traversal, rather than recursion on variable
        // depth. A frame expands at most two strictly later variables, and
        // every expansion and every completion spends finite global fuel.
        self.frames
            .try_reserve(1)
            .map_err(|_| DecisionError::Allocation)?;
        self.frames.push(Frame::Visit(key));
        while let Some(frame) = self.frames.pop() {
            self.tick()?;
            match frame {
                Frame::Visit(key) => {
                    if let Some(root) = key.trivial().or_else(|| self.memo.get(&key).copied()) {
                        self.push_result(root)?;
                        continue;
                    }
                    let var = self.var(key.lhs)?.min(self.var(key.rhs)?);
                    if var == u32::MAX {
                        // Every terminal/terminal combination is covered by
                        // the trivial cases above.
                        return Err(DecisionError::InvalidCandidate);
                    }
                    let (al, ah) = self.split(key.lhs, var)?;
                    let (bl, bh) = self.split(key.rhs, var)?;
                    self.frames
                        .try_reserve(3)
                        .map_err(|_| DecisionError::Allocation)?;
                    self.frames.push(Frame::Finish { key, var });
                    self.frames.push(Frame::Visit(Apply::new(key.op, ah, bh)));
                    self.frames.push(Frame::Visit(Apply::new(key.op, al, bl)));
                }
                Frame::Finish { key, var } => {
                    let high = self.results.pop().ok_or(DecisionError::InvalidCandidate)?;
                    let low = self.results.pop().ok_or(DecisionError::InvalidCandidate)?;
                    let root = self.intern(var, low, high)?;
                    self.memo
                        .try_reserve(1)
                        .map_err(|_| DecisionError::Allocation)?;
                    self.memo.insert(key, root);
                    self.push_result(root)?;
                }
            }
        }
        let root = self.results.pop().ok_or(DecisionError::InvalidCandidate)?;
        if !self.results.is_empty() {
            return Err(DecisionError::InvalidCandidate);
        }
        Ok(root)
    }

    fn witness(&mut self, model: &Model, circuit: &Circuit, mut root: u32) -> Result<Decision> {
        let mut inputs = Vec::new();
        inputs
            .try_reserve_exact(model.inputs.len())
            .map_err(|_| DecisionError::Allocation)?;
        for sort in &model.inputs {
            self.work.charge(1)?;
            inputs.push(match sort {
                Sort::Bool => Value::Bool(false),
                Sort::Int => Value::Int(0),
            });
        }
        // For a reduced ordered BDD, every non-false node has some satisfying
        // completion. Prefer the low edge when it is non-false; all unassigned
        // bits remain zero. This fixes a deterministic witness, not a claim
        // that it is numerically minimal in signed order.
        while root > TRUE {
            self.tick()?;
            let node = self.node(root).ok_or(DecisionError::InvalidCandidate)?;
            if node.low != FALSE {
                root = node.low;
            } else {
                let bit = circuit
                    .input_bits
                    .get(node.var as usize)
                    .ok_or(DecisionError::InvalidCandidate)?;
                let value = inputs
                    .get_mut(bit.input as usize)
                    .ok_or(DecisionError::InvalidCandidate)?;
                match value {
                    Value::Bool(v) if bit.bit == 0 => *v = true,
                    Value::Int(v) if bit.bit < 64 => *v |= (1u64 << bit.bit) as i64,
                    _ => return Err(DecisionError::InvalidCandidate),
                }
                root = node.high;
            }
        }
        if root != TRUE {
            return Err(DecisionError::InvalidCandidate);
        }
        let (actual, expected) = model
            .evaluate_with_work(&inputs, self.work)
            .map_err(|error| match error {
                ModelError::Stopped(stop) => DecisionError::Stopped(stop),
                other => DecisionError::Evaluation(other),
            })?;
        if actual == expected {
            return Err(DecisionError::InvalidCandidate);
        }
        Ok(Decision::Different {
            inputs,
            actual,
            expected,
        })
    }
}

/// Decide the exact finite scalar obligation, subject to deterministic
/// construction, evidence and checker limits. A successful equivalence is
/// returned only after checking the complete certificate against the model.
pub fn decide(model: &Model) -> std::result::Result<Decision, DecisionError> {
    decide_with_work(model, &WorkControl::cli())
}

pub fn decide_for_profile(
    model: &Model,
    profile: CircuitProfile,
) -> std::result::Result<Decision, DecisionError> {
    decide_for_profile_with_work(model, profile, &WorkControl::cli())
}

/// Run the same scalar decision with additional cooperative caller limits.
/// A stopped decision establishes neither equivalence nor a counterexample.
pub fn decide_with_work(
    model: &Model,
    work: &WorkControl<'_>,
) -> std::result::Result<Decision, DecisionError> {
    decide_for_profile_with_work(model, CircuitProfile::V3, work)
}

fn decide_for_profile_with_work(
    model: &Model,
    profile: CircuitProfile,
    work: &WorkControl<'_>,
) -> std::result::Result<Decision, DecisionError> {
    let circuit =
        Circuit::build_for_profile_with_work(model, profile, work).map_err(
            |error| match error {
                CircuitError::Stopped(stop) => DecisionError::Stopped(stop),
                other => DecisionError::Circuit(other),
            },
        )?;
    let mut search = Search::new(MAX_SEARCH_STEPS, MAX_BDD_NODES, work);
    let mut gate_roots = Vec::new();
    gate_roots
        .try_reserve_exact(circuit.gates.len())
        .map_err(|_| DecisionError::Allocation)?;
    for gate in &circuit.gates {
        search.tick()?;
        let get = |id: u32| {
            gate_roots
                .get(id as usize)
                .copied()
                .ok_or(DecisionError::InvalidCandidate)
        };
        let root = match *gate {
            Gate::Const(value) => {
                if value {
                    TRUE
                } else {
                    FALSE
                }
            }
            Gate::Input(var) => {
                if var as usize >= circuit.input_bits.len() {
                    return Err(DecisionError::InvalidCandidate);
                }
                search.intern(var, FALSE, TRUE)?
            }
            Gate::Not(arg) => search.apply(Apply::new(Op::Xor, TRUE, get(arg)?))?,
            Gate::And(lhs, rhs) => search.apply(Apply::new(Op::And, get(lhs)?, get(rhs)?))?,
            Gate::Xor(lhs, rhs) => search.apply(Apply::new(Op::Xor, get(lhs)?, get(rhs)?))?,
        };
        gate_roots.push(root);
    }
    let disagreement = *gate_roots
        .get(circuit.disagreement as usize)
        .ok_or(DecisionError::InvalidCandidate)?;
    if disagreement != FALSE {
        let decision = search.witness(model, &circuit, disagreement)?;
        drop(search);
        work.checkpoint()?;
        return Ok(decision);
    }
    let cert = Certificate {
        nodes: search.nodes,
        gate_roots,
    };
    // Release search-only data structures before the checker builds its own
    // independent traversal state.
    drop(search.unique);
    drop(search.memo);
    drop(search.frames);
    drop(search.results);
    scalar_certificate::check_for_profile_with_work(model, &cert, profile, work).map_err(
        |error| match error {
            CertificateError::Stopped(stop) => DecisionError::Stopped(stop),
            other => DecisionError::Certificate(other),
        },
    )?;
    work.checkpoint()?;
    Ok(Decision::Equivalent(cert))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::{BinaryOp as B, Node, NodeId, UnaryOp as U};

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

        fn add(&mut self, node: Node) -> NodeId {
            let id = self.nodes.len() as NodeId;
            self.nodes.push(node);
            id
        }

        fn binary(&mut self, op: B, lhs: NodeId, rhs: NodeId) -> NodeId {
            self.add(Node::Binary { op, lhs, rhs })
        }

        fn unary(&mut self, op: U, arg: NodeId) -> NodeId {
            self.add(Node::Unary { op, arg })
        }

        fn select(&mut self, condition: NodeId, yes: NodeId, no: NodeId) -> NodeId {
            self.add(Node::Select { condition, yes, no })
        }

        fn model(self, actual: NodeId, expected: NodeId) -> Model {
            Model {
                inputs: self.inputs,
                nodes: self.nodes,
                actual,
                expected,
            }
        }
    }

    fn equivalent(model: &Model) -> Certificate {
        match decide(model).unwrap() {
            Decision::Equivalent(cert) => {
                scalar_certificate::check(model, &cert).unwrap();
                cert
            }
            other => panic!("expected checked equivalence, got {other:?}"),
        }
    }

    fn different(model: &Model) -> (Vec<Value>, Value, Value) {
        match decide(model).unwrap() {
            Decision::Different {
                inputs,
                actual,
                expected,
            } => {
                assert_ne!(actual, expected);
                assert_eq!(model.evaluate(&inputs).unwrap(), (actual, expected));
                (inputs, actual, expected)
            }
            _ => panic!("expected a counterexample"),
        }
    }

    fn boolean_law(equivalent: bool) -> Model {
        let mut b = Builder::new(&[Sort::Bool]);
        let yes = b.add(Node::Bool(true));
        let actual = b.binary(B::And, 0, yes);
        let expected = if equivalent { 0 } else { b.unary(U::Not, 0) };
        b.model(actual, expected)
    }

    #[test]
    fn cooperative_scalar_decision_preserves_ordinary_outcomes() {
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        // Each tiny law takes the ordinary circuit, search and checking path.
        // A completed run also gives the actual cumulative editor charge.
        for equivalent in [true, false] {
            let model = boolean_law(equivalent);
            let allowance = 4096;
            let work = WorkControl::editor(&cancelled, deadline, allowance);
            let decision = decide_with_work(&model, &work).unwrap();
            assert_eq!(decision, decide(&model).unwrap());
            match decision {
                Decision::Equivalent(_) => assert!(equivalent),
                Decision::Different {
                    inputs,
                    actual,
                    expected,
                } => {
                    assert!(!equivalent);
                    assert_eq!((actual, expected), model.evaluate(&inputs).unwrap());
                    assert_ne!(actual, expected);
                }
            }

            let charged = allowance - work.remaining_allowance().unwrap();
            assert!(charged > 1);
            let limited = WorkControl::editor(&cancelled, deadline, charged - 1);
            assert!(matches!(
                decide_with_work(&model, &limited),
                Err(DecisionError::Stopped(WorkStopped::Allowance))
            ));
            assert!(matches!(limited.checkpoint(), Err(WorkStopped::Allowance)));

            let expired = WorkControl::editor(&cancelled, Instant::now(), allowance);
            assert!(matches!(
                decide_with_work(&model, &expired),
                Err(DecisionError::Stopped(WorkStopped::Deadline))
            ));
        }
    }

    #[test]
    fn cooperative_integer_law_uses_the_same_normalization_and_checking() {
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let mut b = Builder::new(&[Sort::Int]);
        let zero = b.add(Node::Int(0));
        let actual = b.binary(B::Add, 0, zero);
        let model = b.model(actual, 0);
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), 4096);
        let decision = decide_with_work(&model, &work).unwrap();
        assert!(matches!(decision, Decision::Equivalent(_)));
        assert_eq!(decision, decide(&model).unwrap());
    }

    #[test]
    fn cooperative_scalar_stops_inside_search_and_certificate() {
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let model = boolean_law(true);
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        let allowance = 4096;
        let measured = WorkControl::editor(&cancelled, deadline, allowance);
        let circuit = Circuit::build_with_work(&model, &measured).unwrap();
        assert!(!circuit.gates.is_empty());
        let circuit_work = allowance - measured.remaining_allowance().unwrap();

        // Exactly enough for construction, not for the first search tick.
        let limited = WorkControl::editor(&cancelled, deadline, circuit_work);
        assert!(matches!(
            decide_with_work(&model, &limited),
            Err(DecisionError::Stopped(WorkStopped::Allowance))
        ));
        assert_eq!(limited.remaining_allowance(), Some(0));

        // Use only an ordinary certificate generated by the real decision.
        // Exactly enough for reconstruction, not for checking its gate root.
        let Decision::Equivalent(cert) = decide(&model).unwrap() else {
            panic!("ordinary law should be equivalent");
        };
        let limited = WorkControl::editor(&cancelled, deadline, circuit_work);
        assert!(matches!(
            scalar_certificate::check_with_work(&model, &cert, &limited),
            Err(CertificateError::Stopped(WorkStopped::Allowance))
        ));
        assert_eq!(limited.remaining_allowance(), Some(0));
    }

    #[test]
    fn cooperative_cancellation_between_real_scalar_stages() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Barrier;
        use std::time::{Duration, Instant};

        let model = boolean_law(false);
        let cancelled = AtomicBool::new(false);
        let entered = Barrier::new(2);
        let resume = Barrier::new(2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let work =
                    WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), 4096);
                Circuit::build_with_work(&model, &work).unwrap();
                let mut search = Search::new(MAX_SEARCH_STEPS, MAX_BDD_NODES, &work);
                entered.wait();
                resume.wait();
                search.apply(Apply::new(Op::And, TRUE, TRUE))
            });
            entered.wait();
            cancelled.store(true, Ordering::Release);
            resume.wait();
            assert!(matches!(
                worker.join().unwrap(),
                Err(DecisionError::Stopped(WorkStopped::Cancelled))
            ));
        });
    }

    #[test]
    fn retry_policy_and_capped_counterexample() {
        for capped in [false, true] {
            let mut b = Builder::new(&[Sort::Int, Sort::Int]);
            let zero = b.add(Node::Int(0));
            let eight = b.add(Node::Int(8));
            let denied = b.add(Node::Bool(false));
            let n429 = b.add(Node::Int(429));
            let n503 = b.add(Node::Int(503));
            let is429 = b.binary(B::Eq, 0, n429);
            let is503 = b.binary(B::Eq, 0, n503);
            let has_budget = b.binary(B::Gt, 1, zero);
            let actual_budget = if capped {
                let cap = b.binary(B::LtEq, 1, eight);
                b.binary(B::And, has_budget, cap)
            } else {
                has_budget
            };
            let case503 = b.select(is503, actual_budget, denied);
            let actual = b.select(is429, actual_budget, case503);
            let retriable = b.binary(B::Or, is429, is503);
            let expected = b.binary(B::And, retriable, has_budget);
            let model = b.model(actual, expected);
            if capped {
                let (inputs, actual, expected) = different(&model);
                assert!(matches!(inputs[0], Value::Int(429 | 503)));
                assert!(matches!(inputs[1], Value::Int(n) if n > 8));
                assert_eq!((actual, expected), (Value::Bool(false), Value::Bool(true)));
            } else {
                let cert = equivalent(&model);
                assert_eq!(cert, equivalent(&model));
            }
        }
    }

    #[test]
    fn signed_overflow_is_not_unbounded_arithmetic() {
        let mut b = Builder::new(&[Sort::Bool, Sort::Int]);
        let one = b.add(Node::Int(1));
        let max = b.add(Node::Int(i64::MAX));
        let increment = b.binary(B::Add, 1, one);
        let less = b.binary(B::Lt, increment, 1);
        let actual = b.binary(B::And, 0, less);
        let overflows = b.binary(B::Eq, 1, max);
        let expected = b.binary(B::And, 0, overflows);
        equivalent(&b.model(actual, expected));

        let mut b = Builder::new(&[Sort::Int]);
        let one = b.add(Node::Int(1));
        let increment = b.binary(B::Add, 0, one);
        let greater = b.binary(B::Gt, increment, 0);
        let yes = b.add(Node::Bool(true));
        let (inputs, actual, expected) = different(&b.model(greater, yes));
        assert_eq!(inputs, vec![Value::Int(i64::MAX)]);
        assert_eq!((actual, expected), (Value::Bool(false), Value::Bool(true)));
    }

    #[test]
    fn modular_algebra_and_signed_counterexample() {
        let mut b = Builder::new(&[Sort::Int, Sort::Int]);
        let one = b.add(Node::Int(1));
        let minus_one = b.add(Node::Int(-1));
        let actual = b.binary(B::Sub, 0, one);
        let expected = b.binary(B::Add, 0, minus_one);
        equivalent(&b.model(actual, expected));

        let mut b = Builder::new(&[Sort::Int, Sort::Int]);
        let actual = b.binary(B::Add, 0, 1);
        let expected = b.binary(B::Add, 1, 0);
        equivalent(&b.model(actual, expected));

        let mut b = Builder::new(&[Sort::Int]);
        let one = b.add(Node::Int(1));
        let increment = b.binary(B::Add, 0, one);
        let actual = b.binary(B::Sub, increment, 0);
        equivalent(&b.model(actual, one));

        let mut b = Builder::new(&[Sort::Int]);
        let minus_one = b.add(Node::Int(-1));
        let actual = b.binary(B::Mul, 0, minus_one);
        let expected = b.unary(U::Neg, 0);
        equivalent(&b.model(actual, expected));

        let mut b = Builder::new(&[Sort::Int]);
        let zero = b.add(Node::Int(0));
        let actual = b.binary(B::Lt, 0, zero);
        let expected = b.add(Node::Bool(false));
        let (inputs, actual, expected) = different(&b.model(actual, expected));
        assert!(matches!(inputs[0], Value::Int(n) if n < 0));
        assert_eq!((actual, expected), (Value::Bool(true), Value::Bool(false)));
    }

    #[test]
    fn generated_boolean_obligations_match_exhaustive_evaluation() {
        let mut rng = 0x5a17_8db3u32;
        let mut next = |n: u32| {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            (rng >> 8) % n
        };
        let mut equal_count = 0;
        let mut different_count = 0;
        for trial in 0..100 {
            let mut b = Builder::new(&[Sort::Bool, Sort::Bool, Sort::Bool]);
            b.add(Node::Bool(false));
            b.add(Node::Bool(true));
            for _ in 0..24 {
                let n = b.nodes.len() as u32;
                let lhs = next(n);
                let rhs = next(n);
                match next(6) {
                    0 => b.binary(B::And, lhs, rhs),
                    1 => b.binary(B::Or, lhs, rhs),
                    2 => b.binary(B::Eq, lhs, rhs),
                    3 => b.binary(B::NotEq, lhs, rhs),
                    4 => b.unary(U::Not, lhs),
                    _ => b.select(lhs, rhs, next(n)),
                };
            }
            let actual = next(b.nodes.len() as u32);
            let expected = if trial % 3 == 0 {
                let neg = b.unary(U::Not, actual);
                b.unary(U::Not, neg)
            } else {
                next(b.nodes.len() as u32)
            };
            let model = b.model(actual, expected);
            let same = (0..8).all(|pattern| {
                let inputs: Vec<_> = (0..3)
                    .map(|bit| Value::Bool(pattern & (1 << bit) != 0))
                    .collect();
                let (a, e) = model.evaluate(&inputs).unwrap();
                a == e
            });
            if same {
                equal_count += 1;
                equivalent(&model);
            } else {
                different_count += 1;
                different(&model);
            }
        }
        assert!(equal_count > 0 && different_count > 0);
    }

    #[test]
    fn generated_wrapping_integer_obligations_match_exhaustive_evaluation() {
        // Two independent Boolean inputs select arbitrary signed boundary
        // words. Enumerating their four assignments is exhaustive, including
        // the overflow, signed comparisons, multiplication, and select cases.
        let mut rng = 0x384f_b20du32;
        let mut next = |n: usize| {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            ((rng >> 8) as usize) % n
        };
        let mut outcomes = [0, 0];
        for trial in 0..60 {
            let mut b = Builder::new(&[Sort::Bool, Sort::Bool]);
            let mut bools = vec![0, 1];
            let mut ints: Vec<_> = [i64::MIN, i64::MAX, -1, 0, 1, 2]
                .into_iter()
                .map(|value| b.add(Node::Int(value)))
                .collect();
            ints.push(b.select(0, ints[0], ints[1]));
            ints.push(b.select(1, ints[2], ints[5]));
            for _ in 0..16 {
                let lhs = ints[next(ints.len())];
                let rhs = ints[next(ints.len())];
                match next(10) {
                    0 => ints.push(b.binary(B::Add, lhs, rhs)),
                    1 => ints.push(b.binary(B::Sub, lhs, rhs)),
                    2 => ints.push(b.binary(B::Mul, lhs, rhs)),
                    3 => ints.push(b.unary(U::Neg, lhs)),
                    4 => ints.push(b.select(bools[next(bools.len())], lhs, rhs)),
                    5 => bools.push(b.binary(B::Lt, lhs, rhs)),
                    6 => bools.push(b.binary(B::Gt, lhs, rhs)),
                    7 => bools.push(b.binary(B::LtEq, lhs, rhs)),
                    8 => bools.push(b.binary(B::GtEq, lhs, rhs)),
                    _ => bools.push(b.binary(B::Eq, lhs, rhs)),
                }
            }
            let (actual, expected) = if trial % 3 == 0 {
                let x = ints[next(ints.len())];
                let y = ints[next(ints.len())];
                let sum = b.binary(B::Add, x, y);
                (b.binary(B::Sub, sum, y), x)
            } else if trial % 3 == 1 {
                (ints[next(ints.len())], ints[next(ints.len())])
            } else {
                (bools[next(bools.len())], bools[next(bools.len())])
            };
            let model = b.model(actual, expected);
            let same = (0..4).all(|pattern| {
                let inputs = [Value::Bool(pattern & 1 != 0), Value::Bool(pattern & 2 != 0)];
                let (a, e) = model.evaluate(&inputs).unwrap();
                a == e
            });
            outcomes[usize::from(same)] += 1;
            if same {
                equivalent(&model);
            } else {
                different(&model);
            }
        }
        assert!(outcomes.into_iter().all(|n| n > 0));
    }

    #[test]
    fn apply_uses_an_explicit_stack_at_max_input_depth() {
        let depth = crate::scalar_circuit::MAX_INPUT_BITS as u32;
        let work = WorkControl::cli();
        let mut search = Search::new(MAX_SEARCH_STEPS, MAX_BDD_NODES, &work);
        let mut chain = TRUE;
        for var in (0..depth).rev() {
            chain = search.intern(var, FALSE, chain).unwrap();
        }
        let complement = search.apply(Apply::new(Op::Xor, TRUE, chain)).unwrap();
        assert_eq!(
            search
                .apply(Apply::new(Op::And, chain, complement))
                .unwrap(),
            FALSE
        );
        assert_eq!(
            search.apply(Apply::new(Op::Xor, TRUE, complement)).unwrap(),
            chain
        );
    }

    #[test]
    fn invalid_models_and_search_limits_fail_closed() {
        let malformed = Model {
            inputs: vec![],
            nodes: vec![Node::Input { index: 0 }],
            actual: 0,
            expected: 0,
        };
        assert!(decide(&malformed).is_err());
        let work = WorkControl::cli();
        let mut search = Search::new(0, 1, &work);
        assert!(matches!(
            search.apply(Apply::new(Op::And, TRUE, FALSE)),
            Err(DecisionError::LimitExceeded {
                resource: "search steps",
                ..
            })
        ));
        let mut search = Search::new(100, 1, &work);
        assert_eq!(search.intern(0, FALSE, TRUE).unwrap(), 2);
        assert_eq!(search.intern(0, FALSE, TRUE).unwrap(), 2);
        assert!(matches!(
            search.intern(1, FALSE, TRUE),
            Err(DecisionError::LimitExceeded {
                resource: "BDD nodes",
                ..
            })
        ));
    }
}
