//! Experimental second implementation of scalar certificate checking.
//!
//! The typed circuit translation and certificate format are shared. Unlike
//! triple-root relation traversal, this checker canonicalizes the supplied
//! BDDs and computes each primitive's canonical function from its operands.
//! Replay cannot add BDD nodes: each required cofactor must already be
//! represented by the supplied evidence.

use crate::scalar::Model;
use crate::scalar_certificate::{BddNode, Certificate, FALSE, MAX_BDD_NODES, MAX_GATE_ROOTS, TRUE};
use crate::scalar_circuit::{
    Circuit, CircuitError, CircuitMode, Gate, MAX_BUILD_STEPS, MAX_INPUT_BITS,
};
use std::{collections::HashMap, fmt};

pub const MAX_INDEPENDENT_STEPS: usize = 25_000_000;
pub const MAX_INDEPENDENT_PAIRS: usize = 500_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndependentError {
    Circuit(CircuitError),
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Allocation,
    InvalidNode {
        id: u32,
    },
    RootCount {
        expected: usize,
        found: usize,
    },
    InvalidRoot {
        gate: usize,
        root: u32,
    },
    InvalidGate {
        gate: usize,
    },
    GateRelation {
        gate: usize,
    },
    Disagreement,
}

impl fmt::Display for IndependentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Circuit(e) => write!(f, "independent circuit reconstruction: {e}"),
            Self::LimitExceeded { resource, limit } => {
                write!(
                    f,
                    "independent certificate {resource} limit exceeded ({limit})"
                )
            }
            Self::Allocation => write!(f, "independent certificate allocation failed"),
            Self::InvalidNode { id } => write!(f, "invalid independent BDD node {id}"),
            Self::RootCount { expected, found } => {
                write!(
                    f,
                    "expected {expected} independent gate roots, found {found}"
                )
            }
            Self::InvalidRoot { gate, root } => write!(f, "gate {gate}: invalid BDD root {root}"),
            Self::InvalidGate { gate } => write!(f, "invalid reconstructed gate {gate}"),
            Self::GateRelation { gate } => {
                write!(f, "independent BDD relation failed at gate {gate}")
            }
            Self::Disagreement => write!(f, "independent disagreement root is not FALSE"),
        }
    }
}

impl std::error::Error for IndependentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Circuit(e) => Some(e),
            _ => None,
        }
    }
}

type CheckResult<T> = Result<T, IndependentError>;

fn limit(resource: &'static str, limit: usize) -> IndependentError {
    IndependentError::LimitExceeded { resource, limit }
}

fn bound(size: usize, ceiling: usize, resource: &'static str) -> CheckResult<()> {
    if size > ceiling {
        Err(limit(resource, ceiling))
    } else {
        Ok(())
    }
}

fn size_checks(cert: &Certificate) -> CheckResult<()> {
    bound(cert.nodes.len(), MAX_BDD_NODES, "BDD nodes")?;
    bound(cert.gate_roots.len(), MAX_GATE_ROOTS, "gate roots")
}

struct Budget {
    remaining: usize,
    step_limit: usize,
    pair_limit: usize,
}

impl Budget {
    fn new(step_limit: usize, pair_limit: usize) -> Self {
        Self {
            remaining: step_limit,
            step_limit,
            pair_limit,
        }
    }

    fn charge(&mut self) -> CheckResult<()> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| limit("checking steps", self.step_limit))?;
        Ok(())
    }
}

type Triple = (u32, u32, u32);
type Pair = (u32, u32);

fn node_at(nodes: &[BddNode], id: u32) -> Option<&BddNode> {
    id.checked_sub(2).and_then(|i| nodes.get(i as usize))
}

// Canonical IDs are entirely local to this checker. First two are terminals;
// every other ID refers to a unique reduced ordered node.
struct Functions {
    nodes: Vec<BddNode>,
    by_children: HashMap<Triple, u32>,
    supplied: Vec<u32>,
}

impl Functions {
    fn read(cert: &Certificate, variables: usize, budget: &mut Budget) -> CheckResult<Self> {
        let mut this = Self {
            nodes: Vec::new(),
            by_children: HashMap::new(),
            supplied: Vec::new(),
        };
        this.supplied
            .try_reserve_exact(cert.nodes.len() + 2)
            .map_err(|_| IndependentError::Allocation)?;
        this.supplied.extend([FALSE, TRUE]);
        for (index, raw) in cert.nodes.iter().enumerate() {
            budget.charge()?;
            // The input length ceiling is far below the u32 ID space.
            let id = index as u32 + 2;
            let invalid = IndependentError::InvalidNode { id };
            if raw.var as usize >= variables {
                return Err(invalid);
            }
            // Check the ORIGINAL edges before any reduction. Even an
            // unreferenced or semantically redundant malformed node fails.
            for child in [raw.low, raw.high] {
                if child >= id {
                    return Err(invalid);
                }
                if child > TRUE {
                    let child_node = node_at(&cert.nodes, child).ok_or(invalid.clone())?;
                    if child_node.var <= raw.var {
                        return Err(invalid);
                    }
                }
            }
            let low = this.supplied[raw.low as usize];
            let high = this.supplied[raw.high as usize];
            let canonical = if low == high {
                low
            } else if let Some(&existing) = this.by_children.get(&(raw.var, low, high)) {
                existing
            } else {
                this.nodes
                    .try_reserve(1)
                    .map_err(|_| IndependentError::Allocation)?;
                this.by_children
                    .try_reserve(1)
                    .map_err(|_| IndependentError::Allocation)?;
                let fresh = this.nodes.len() as u32 + 2;
                this.nodes.push(BddNode {
                    var: raw.var,
                    low,
                    high,
                });
                this.by_children.insert((raw.var, low, high), fresh);
                fresh
            };
            this.supplied.push(canonical);
        }
        Ok(this)
    }

    // Terminal sentinel is later than every admitted variable.
    fn variable(&self, id: u32) -> u32 {
        node_at(&self.nodes, id).map_or(u32::MAX, |n| n.var)
    }

    fn cofactors(&self, id: u32, var: u32) -> Pair {
        match node_at(&self.nodes, id) {
            Some(n) if n.var == var => (n.low, n.high),
            _ => (id, id),
        }
    }

    fn lookup(&self, var: u32, low: u32, high: u32) -> Option<u32> {
        if low == high {
            Some(low)
        } else {
            self.by_children.get(&(var, low, high)).copied()
        }
    }

    // Pair-only postorder dynamic programming. The result of a pair is its
    // canonical function ID, NOT a Boolean claim about a proposed output.
    // Missing canonical cofactors mean the evidence cannot establish the
    // operation. No new nodes or producer search state are used.
    fn apply(
        &self,
        op: Operation,
        root: Pair,
        variables: usize,
        budget: &mut Budget,
    ) -> CheckResult<Option<u32>> {
        let mut completed = HashMap::<Pair, u32>::new();
        let mut pending = Vec::new();
        pending
            .try_reserve_exact(1)
            .map_err(|_| IndependentError::Allocation)?;
        pending.push(root);

        while let Some(&pair @ (a, b)) = pending.last() {
            budget.charge()?;
            let var = self.variable(a).min(self.variable(b));
            let result = if var == u32::MAX {
                u32::from(op.eval(a == TRUE, b == TRUE))
            } else {
                let (al, ah) = self.cofactors(a, var);
                let (bl, bh) = self.cofactors(b, var);
                let low = (al, bl);
                let high = (ah, bh);
                match (completed.get(&low), completed.get(&high)) {
                    (Some(&l), Some(&h)) => match self.lookup(var, l, h) {
                        Some(id) => id,
                        None => return Ok(None),
                    },
                    (l, _) => {
                        // Expand only one child at a time. The minimum
                        // variable strictly increases along pending frames.
                        if pending.len() >= variables + 1 {
                            return Err(limit("pair traversal depth", variables + 1));
                        }
                        pending
                            .try_reserve(1)
                            .map_err(|_| IndependentError::Allocation)?;
                        pending.push(if l.is_none() { low } else { high });
                        continue;
                    }
                }
            };
            if completed.len() >= budget.pair_limit {
                return Err(limit("pair cache", budget.pair_limit));
            }
            completed
                .try_reserve(1)
                .map_err(|_| IndependentError::Allocation)?;
            completed.insert(pair, result);
            pending.pop();
        }
        Ok(completed.get(&root).copied())
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Not,
    And,
    Xor,
}

impl Operation {
    fn eval(self, a: bool, b: bool) -> bool {
        match self {
            Self::Not => !a,
            Self::And => a && b,
            Self::Xor => a != b,
        }
    }
}

fn check_circuit(circuit: &Circuit, cert: &Certificate, budget: &mut Budget) -> CheckResult<()> {
    size_checks(cert)?;
    let variables = circuit.input_bits.len();
    bound(variables, MAX_INPUT_BITS, "input bits")?;
    if circuit.gates.len() != cert.gate_roots.len() {
        return Err(IndependentError::RootCount {
            expected: circuit.gates.len(),
            found: cert.gate_roots.len(),
        });
    }
    let functions = Functions::read(cert, variables, budget)?;

    for (gate, &root) in cert.gate_roots.iter().enumerate() {
        budget.charge()?;
        if functions.supplied.get(root as usize).is_none() {
            return Err(IndependentError::InvalidRoot { gate, root });
        }
    }
    for (gate, primitive) in circuit.gates.iter().enumerate() {
        budget.charge()?;
        let raw = cert.gate_roots[gate];
        let claimed = functions.supplied[raw as usize];
        let operand = |id: u32| -> CheckResult<u32> {
            let raw = cert.gate_roots[..gate]
                .get(id as usize)
                .ok_or(IndependentError::InvalidGate { gate })?;
            Ok(functions.supplied[*raw as usize])
        };
        let matches = match *primitive {
            // Retain the certificate format's stricter literal root
            // requirements even when canonical functions would suffice.
            Gate::Const(b) => raw == u32::from(b),
            Gate::Input(var) => {
                if var as usize >= variables {
                    return Err(IndependentError::InvalidGate { gate });
                }
                node_at(&cert.nodes, raw)
                    == Some(&BddNode {
                        var,
                        low: FALSE,
                        high: TRUE,
                    })
            }
            Gate::Not(a) => {
                functions.apply(Operation::Not, (operand(a)?, FALSE), variables, budget)?
                    == Some(claimed)
            }
            Gate::And(a, b) => {
                functions.apply(
                    Operation::And,
                    (operand(a)?, operand(b)?),
                    variables,
                    budget,
                )? == Some(claimed)
            }
            Gate::Xor(a, b) => {
                functions.apply(
                    Operation::Xor,
                    (operand(a)?, operand(b)?),
                    variables,
                    budget,
                )? == Some(claimed)
            }
        };
        if !matches {
            return Err(IndependentError::GateRelation { gate });
        }
    }
    match cert.gate_roots.get(circuit.disagreement as usize) {
        Some(&FALSE) => Ok(()),
        Some(_) => Err(IndependentError::Disagreement),
        None => Err(IndependentError::InvalidGate {
            gate: circuit.disagreement as usize,
        }),
    }
}

/// Independently check positive equivalence evidence for the exact typed
/// model. Every error leaves equivalence unestablished. The circuit
/// translation is shared, not independently implemented.
pub fn check(model: &Model, cert: &Certificate) -> Result<(), IndependentError> {
    check_mode(model, cert, CircuitMode::Legacy)
}

pub fn check_mode(
    model: &Model,
    cert: &Certificate,
    mode: CircuitMode,
) -> Result<(), IndependentError> {
    check_mode_with_fuel(model, cert, mode, MAX_BUILD_STEPS)
}

pub(crate) fn check_mode_with_fuel(
    model: &Model,
    cert: &Certificate,
    mode: CircuitMode,
    build_steps: usize,
) -> Result<(), IndependentError> {
    size_checks(cert)?;
    let circuit = Circuit::build_mode_with_fuel(model, mode, build_steps)
        .map_err(IndependentError::Circuit)?;
    check_circuit(
        &circuit,
        cert,
        &mut Budget::new(MAX_INDEPENDENT_STEPS, MAX_INDEPENDENT_PAIRS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::{BinaryOp, Node, Sort, UnaryOp};
    use crate::scalar_circuit::InputBit;

    fn bdd(var: u32, low: u32, high: u32) -> BddNode {
        BddNode { var, low, high }
    }

    fn push(nodes: &mut Vec<BddNode>, var: u32, low: u32, high: u32) -> u32 {
        nodes.push(bdd(var, low, high));
        nodes.len() as u32 + 1
    }

    // Four truth-table rows with variable 0 changing slower than variable 1.
    // This tiny oracle does not use either checker or the search procedure.
    fn truth_root(nodes: &mut Vec<BddNode>, mask: u8) -> u32 {
        let mut half = |bits: u8| match bits & 3 {
            0 => FALSE,
            3 => TRUE,
            1 => push(nodes, 1, TRUE, FALSE),
            _ => push(nodes, 1, FALSE, TRUE),
        };
        let low = half(mask);
        let high = half(mask >> 2);
        if low == high {
            low
        } else {
            push(nodes, 0, low, high)
        }
    }

    fn truth_certificate(circuit: &Circuit) -> Certificate {
        assert_eq!(circuit.input_bits.len(), 2);
        let mut nodes = Vec::new();
        let mut gate_roots = Vec::new();
        let mut masks: Vec<u8> = Vec::new();
        for gate in &circuit.gates {
            let mask = match *gate {
                Gate::Const(false) => 0,
                Gate::Const(true) => 15,
                Gate::Input(0) => 12,
                Gate::Input(1) => 10,
                Gate::Input(_) => panic!("not a two-variable circuit"),
                Gate::Not(a) => 15 ^ masks[a as usize],
                Gate::And(a, b) => masks[a as usize] & masks[b as usize],
                Gate::Xor(a, b) => masks[a as usize] ^ masks[b as usize],
            };
            masks.push(mask);
            // The literal shape checks for input gates must hold even when
            // the truth-table oracle ordinarily emits a redundant node.
            gate_roots.push(match *gate {
                Gate::Input(var) => push(&mut nodes, var, FALSE, TRUE),
                _ => truth_root(&mut nodes, mask),
            });
        }
        Certificate { nodes, gate_roots }
    }

    fn fixture() -> (Circuit, Certificate) {
        let circuit = Circuit {
            input_bits: vec![InputBit { input: 0, bit: 0 }, InputBit { input: 1, bit: 0 }],
            gates: vec![
                Gate::Const(false),
                Gate::Const(true),
                Gate::Input(0),
                Gate::Input(1),
                Gate::Not(2),
                Gate::And(2, 3),
                Gate::Xor(2, 3),
                Gate::Not(6),
                Gate::Xor(6, 6),
            ],
            disagreement: 8,
        };
        let cert = truth_certificate(&circuit);
        (circuit, cert)
    }

    fn replay(circuit: &Circuit, cert: &Certificate) -> CheckResult<()> {
        check_circuit(
            circuit,
            cert,
            &mut Budget::new(MAX_INDEPENDENT_STEPS, MAX_INDEPENDENT_PAIRS),
        )
    }

    #[test]
    fn validates_all_primitive_relations_and_rejects_each_forged_root() {
        let (circuit, cert) = fixture();
        replay(&circuit, &cert).unwrap();
        for gate in 0..cert.gate_roots.len() {
            let mut forged = cert.clone();
            forged.gate_roots[gate] = if cert.gate_roots[gate] == FALSE {
                TRUE
            } else {
                FALSE
            };
            assert_eq!(
                replay(&circuit, &forged),
                Err(IndependentError::GateRelation { gate })
            );
        }
    }

    #[test]
    fn exhaustive_two_variable_functions_match_truth_table_oracle() {
        let mut nodes = Vec::new();
        let roots: Vec<_> = (0..16).map(|mask| truth_root(&mut nodes, mask)).collect();
        let cert = Certificate {
            nodes,
            gate_roots: vec![],
        };
        let mut budget = Budget::new(MAX_INDEPENDENT_STEPS, MAX_INDEPENDENT_PAIRS);
        let functions = Functions::read(&cert, 2, &mut budget).unwrap();
        let ids: Vec<_> = roots
            .iter()
            .map(|&r| functions.supplied[r as usize])
            .collect();
        for a in 0..16 {
            for b in 0..16 {
                for (op, mask) in [
                    (Operation::Not, 15 ^ a),
                    (Operation::And, a & b),
                    (Operation::Xor, a ^ b),
                ] {
                    assert_eq!(
                        functions
                            .apply(op, (ids[a], ids[b]), 2, &mut budget)
                            .unwrap(),
                        Some(ids[mask])
                    );
                }
            }
        }
        // All distinct truth tables must have distinct canonical IDs.
        for a in 0..16 {
            for b in 0..16 {
                assert_eq!(ids[a] == ids[b], a == b);
            }
        }
    }

    #[test]
    fn admits_valid_noncanonical_nodes_but_retains_literal_root_rules() {
        let (circuit, mut cert) = fixture();
        // Duplicate a valid input node and use another copy of x at the
        // input gate. This is still the prescribed input shape.
        cert.gate_roots[2] = push(&mut cert.nodes, 0, FALSE, TRUE);
        // Make a redundant function using two copies of !y.
        let not_y = push(&mut cert.nodes, 1, TRUE, FALSE);
        let another_not_y = push(&mut cert.nodes, 1, TRUE, FALSE);
        let redundant = push(&mut cert.nodes, 0, not_y, another_not_y);
        // An unreferenced redundant node must still be read and reduced.
        let functions = Functions::read(
            &cert,
            2,
            &mut Budget::new(MAX_INDEPENDENT_STEPS, MAX_INDEPENDENT_PAIRS),
        )
        .unwrap();
        assert_eq!(
            functions.supplied[redundant as usize],
            functions.supplied[not_y as usize]
        );
        // Make the AND output use a duplicate y node. This still denotes
        // x AND y, and has the same canonical reduced function.
        let y = push(&mut cert.nodes, 1, FALSE, TRUE);
        cert.gate_roots[5] = push(&mut cert.nodes, 0, FALSE, y);
        replay(&circuit, &cert).unwrap();

        let wrapped_false = push(&mut cert.nodes, 1, FALSE, FALSE);
        let wrapped_true = push(&mut cert.nodes, 1, TRUE, TRUE);
        let mut forged = cert.clone();
        forged.gate_roots[0] = wrapped_false;
        assert_eq!(
            replay(&circuit, &forged),
            Err(IndependentError::GateRelation { gate: 0 })
        );
        let mut forged = cert.clone();
        forged.gate_roots[2] = push(&mut forged.nodes, 0, wrapped_false, wrapped_true);
        assert_eq!(
            replay(&circuit, &forged),
            Err(IndependentError::GateRelation { gate: 2 })
        );
        cert.gate_roots[8] = wrapped_false;
        assert_eq!(replay(&circuit, &cert), Err(IndependentError::Disagreement));
    }

    #[test]
    fn malformed_unused_nodes_and_all_root_references_are_rejected() {
        let (circuit, cert) = fixture();
        let next = cert.nodes.len() as u32 + 2;
        for invalid in [
            bdd(2, FALSE, TRUE),
            bdd(0, next, TRUE),
            bdd(0, FALSE, next + 1),
            bdd(0, u32::MAX, TRUE),
            bdd(0, cert.gate_roots[2], cert.gate_roots[2]),
            bdd(1, FALSE, cert.gate_roots[2]),
        ] {
            let mut bad = cert.clone();
            bad.nodes.push(invalid);
            assert_eq!(
                replay(&circuit, &bad),
                Err(IndependentError::InvalidNode { id: next })
            );
        }
        let mut bad = cert.clone();
        bad.gate_roots[1] = u32::MAX;
        assert_eq!(
            replay(&circuit, &bad),
            Err(IndependentError::InvalidRoot {
                gate: 1,
                root: u32::MAX
            })
        );
        let mut bad = cert.clone();
        bad.gate_roots.pop();
        assert_eq!(
            replay(&circuit, &bad),
            Err(IndependentError::RootCount {
                expected: 9,
                found: 8
            })
        );
        let mut bad = cert;
        bad.gate_roots.push(FALSE);
        assert_eq!(
            replay(&circuit, &bad),
            Err(IndependentError::RootCount {
                expected: 9,
                found: 10
            })
        );
    }

    #[test]
    fn absent_required_function_and_invalid_gate_references_fail_closed() {
        let (mut circuit, mut cert) = fixture();
        circuit.gates = vec![Gate::Input(0), Gate::Input(1), Gate::And(0, 1)];
        circuit.disagreement = 2;
        cert.nodes = vec![bdd(0, FALSE, TRUE), bdd(1, FALSE, TRUE)];
        cert.gate_roots = vec![2, 3, FALSE];
        // No node representing x AND y exists.
        assert_eq!(
            replay(&circuit, &cert),
            Err(IndependentError::GateRelation { gate: 2 })
        );
        circuit.gates[2] = Gate::Not(2); // self-reference
        assert_eq!(
            replay(&circuit, &cert),
            Err(IndependentError::InvalidGate { gate: 2 })
        );
        circuit.gates[2] = Gate::And(0, u32::MAX);
        assert_eq!(
            replay(&circuit, &cert),
            Err(IndependentError::InvalidGate { gate: 2 })
        );
        circuit.gates[2] = Gate::Const(false);
        circuit.disagreement = u32::MAX;
        assert_eq!(
            replay(&circuit, &cert),
            Err(IndependentError::InvalidGate {
                gate: u32::MAX as usize
            })
        );
    }

    #[test]
    fn exact_model_is_rebuilt_and_true_disagreement_is_not_equivalence() {
        // (x AND y) OR (!x AND y) = y, deliberately a nontrivial
        // Boolean identity rather than just syntactically equal outputs.
        let model = Model {
            inputs: vec![Sort::Bool, Sort::Bool],
            nodes: vec![
                Node::Input { index: 0 },
                Node::Input { index: 1 },
                Node::Binary {
                    op: BinaryOp::And,
                    lhs: 0,
                    rhs: 1,
                },
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 0,
                },
                Node::Binary {
                    op: BinaryOp::And,
                    lhs: 3,
                    rhs: 1,
                },
                Node::Binary {
                    op: BinaryOp::Or,
                    lhs: 2,
                    rhs: 4,
                },
            ],
            actual: 5,
            expected: 1,
        };
        let cert = truth_certificate(&Circuit::build(&model).unwrap());
        check(&model, &cert).unwrap();

        let mut changed = model.clone();
        changed.expected = 0;
        assert!(check(&changed, &cert).is_err());
        // Even a completely accurate certificate for the changed model fails
        // when the disagreement function is not identically false.
        let different = truth_certificate(&Circuit::build(&changed).unwrap());
        assert_eq!(
            check(&changed, &different),
            Err(IndependentError::Disagreement)
        );
        changed.expected = u32::MAX;
        assert!(matches!(
            check(&changed, &cert),
            Err(IndependentError::Circuit(_))
        ));
    }

    #[test]
    fn wrapping_constant_int_model() {
        let model = Model {
            inputs: vec![],
            nodes: vec![
                Node::Int(i64::MAX),
                Node::Int(1),
                Node::Binary {
                    op: BinaryOp::Add,
                    lhs: 0,
                    rhs: 1,
                },
                Node::Int(i64::MIN),
            ],
            actual: 2,
            expected: 3,
        };
        let cert = Certificate {
            nodes: vec![],
            gate_roots: vec![FALSE],
        };
        check(&model, &cert).unwrap();
    }

    #[test]
    fn maximum_variable_depth_is_iterative() {
        let mut nodes = Vec::new();
        let mut all_false = TRUE;
        let mut any_true = FALSE;
        for var in (0..MAX_INPUT_BITS as u32).rev() {
            all_false = push(&mut nodes, var, all_false, FALSE);
            any_true = push(&mut nodes, var, any_true, TRUE);
        }
        let cert = Certificate {
            nodes,
            gate_roots: vec![],
        };
        let mut budget = Budget::new(MAX_INDEPENDENT_STEPS, MAX_INDEPENDENT_PAIRS);
        let functions = Functions::read(&cert, MAX_INPUT_BITS, &mut budget).unwrap();
        assert_eq!(
            functions
                .apply(
                    Operation::Not,
                    (functions.supplied[all_false as usize], FALSE),
                    MAX_INPUT_BITS,
                    &mut budget,
                )
                .unwrap(),
            Some(functions.supplied[any_true as usize])
        );
    }

    #[test]
    fn bounds_fail_closed_with_deterministic_step_accounting() {
        let (circuit, cert) = fixture();
        let steps = |max| {
            let mut budget = Budget::new(max, MAX_INDEPENDENT_PAIRS);
            check_circuit(&circuit, &cert, &mut budget).map(|_| max - budget.remaining)
        };
        let required = steps(MAX_INDEPENDENT_STEPS).unwrap();
        assert_eq!(steps(MAX_INDEPENDENT_STEPS), Ok(required));
        assert_eq!(steps(required), Ok(required));
        for max in [0, required - 1] {
            assert_eq!(steps(max), Err(limit("checking steps", max)));
        }
        assert_eq!(
            check_circuit(&circuit, &cert, &mut Budget::new(MAX_INDEPENDENT_STEPS, 1)),
            Err(limit("pair cache", 1))
        );
        let mut oversized = cert.clone();
        oversized
            .nodes
            .resize(MAX_BDD_NODES + 1, bdd(0, FALSE, TRUE));
        assert_eq!(
            replay(&circuit, &oversized),
            Err(limit("BDD nodes", MAX_BDD_NODES))
        );
        let mut oversized = cert;
        oversized.gate_roots.resize(MAX_GATE_ROOTS + 1, FALSE);
        assert_eq!(
            replay(&circuit, &oversized),
            Err(limit("gate roots", MAX_GATE_ROOTS))
        );
    }
}
