//! Independent replay of ordered BDD certificates for scalar equivalence.
//!
//! No search, BDD construction, or solver-reported status is used here.
//! Rebuild the circuit, validate the entire certificate, and check each
//! gate's Boolean relation by synchronized Shannon decomposition.

use crate::scalar::Model;
use crate::scalar_circuit::{Circuit, CircuitError, CircuitProfile, Gate, MAX_GATES};
use mesh_common::work_control::{WorkControl, WorkStopped};
use serde::{de, Deserialize, Deserializer, Serialize};
use std::{collections::HashSet, fmt, marker::PhantomData};

pub const FALSE: u32 = 0;
pub const TRUE: u32 = 1;
pub const MAX_BDD_NODES: usize = 500_000;
pub const MAX_CHECK_STEPS: usize = 25_000_000;
// Apply the same gate ceiling to untrusted certificate transport.
pub const MAX_GATE_ROOTS: usize = MAX_GATES;
// Caching is optional for correctness. Bound temporary storage independently
// of the work budget, and continue without adding entries when it is full.
const MAX_RELATION_CACHE: usize = 500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BddNode {
    pub var: u32,
    pub low: u32,
    pub high: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    #[serde(deserialize_with = "deserialize_nodes")]
    pub nodes: Vec<BddNode>,
    #[serde(deserialize_with = "deserialize_roots")]
    pub gate_roots: Vec<u32>,
}

#[derive(Debug)]
pub enum CertificateError {
    Stopped(WorkStopped),
    Circuit(CircuitError),
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Allocation,
    InvalidNode {
        id: u32,
        reason: &'static str,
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

impl From<WorkStopped> for CertificateError {
    fn from(stop: WorkStopped) -> Self {
        Self::Stopped(stop)
    }
}

impl fmt::Display for CertificateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped(stop) => stop.fmt(f),
            Self::Circuit(error) => write!(f, "cannot rebuild scalar circuit: {error}"),
            Self::LimitExceeded { resource, limit } => {
                write!(f, "certificate {resource} limit exceeded ({limit})")
            }
            Self::Allocation => write!(f, "certificate checker allocation failed"),
            Self::InvalidNode { id, reason } => write!(f, "BDD node {id}: {reason}"),
            Self::RootCount { expected, found } => {
                write!(f, "expected {expected} gate roots, found {found}")
            }
            Self::InvalidRoot { gate, root } => write!(f, "gate {gate}: invalid BDD root {root}"),
            Self::InvalidGate { gate } => write!(f, "invalid reconstructed gate {gate}"),
            Self::GateRelation { gate } => write!(f, "BDD root does not establish gate {gate}"),
            Self::Disagreement => write!(f, "disagreement root is not FALSE"),
        }
    }
}

impl std::error::Error for CertificateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Circuit(error) => Some(error),
            _ => None,
        }
    }
}

// Cap vectors during decoding too; do not trust a deserializer's size hint.
fn deserialize_bounded<'de, D, T, const LIMIT: usize>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Bounded<T, const LIMIT: usize>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const LIMIT: usize> de::Visitor<'de> for Bounded<T, LIMIT> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "at most {LIMIT} elements")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > LIMIT {
                return Err(de::Error::custom("certificate sequence exceeds limit"));
            }
            let mut values = Vec::new();
            values.try_reserve_exact(hint).map_err(de::Error::custom)?;
            while let Some(value) = seq.next_element()? {
                if values.len() == LIMIT {
                    return Err(de::Error::custom("certificate sequence exceeds limit"));
                }
                // Geometric growth, capped at the transport limit.
                if values.len() == values.capacity() {
                    let capacity = (values.len().max(4) * 2).min(LIMIT);
                    values
                        .try_reserve_exact(capacity - values.len())
                        .map_err(de::Error::custom)?;
                }
                values.push(value);
            }
            Ok(values)
        }
    }
    d.deserialize_seq(Bounded::<T, LIMIT>(PhantomData))
}

fn deserialize_nodes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<BddNode>, D::Error> {
    deserialize_bounded::<D, BddNode, MAX_BDD_NODES>(d)
}

fn deserialize_roots<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u32>, D::Error> {
    deserialize_bounded::<D, u32, MAX_GATE_ROOTS>(d)
}

struct Fuel<'a>(usize, &'a WorkControl<'a>);
impl Fuel<'_> {
    fn step(&mut self) -> Result<(), CertificateError> {
        self.1.charge(1)?;
        self.0 = self
            .0
            .checked_sub(1)
            .ok_or(CertificateError::LimitExceeded {
                resource: "checking steps",
                limit: MAX_CHECK_STEPS,
            })?;
        Ok(())
    }
}

fn limit(resource: &'static str, found: usize, limit: usize) -> Result<(), CertificateError> {
    if found > limit {
        Err(CertificateError::LimitExceeded { resource, limit })
    } else {
        Ok(())
    }
}

fn node(nodes: &[BddNode], id: u32) -> Option<&BddNode> {
    id.checked_sub(2)
        .and_then(|index| nodes.get(index as usize))
}

fn validate_nodes(
    nodes: &[BddNode],
    variables: usize,
    fuel: &mut Fuel<'_>,
) -> Result<(), CertificateError> {
    limit("BDD nodes", nodes.len(), MAX_BDD_NODES)?;
    for (index, n) in nodes.iter().enumerate() {
        fuel.step()?;
        let id = index as u32 + 2;
        let invalid = |reason| CertificateError::InvalidNode { id, reason };
        if n.var as usize >= variables {
            return Err(invalid("variable is out of range"));
        }
        for child in [n.low, n.high] {
            if child >= id {
                return Err(invalid("child is not an earlier node or terminal"));
            }
            if let Some(child_node) = node(nodes, child) {
                if child_node.var <= n.var {
                    return Err(invalid("variables must strictly increase along edges"));
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Relation {
    Not,
    And,
    Xor,
}

// The three roots represent the two operands (second unused for Not) and
// proposed result. The nodes have already passed reference/order validation.
fn check_relation(
    nodes: &[BddNode],
    relation: Relation,
    roots: [u32; 3],
    variables: usize,
    fuel: &mut Fuel<'_>,
) -> Result<bool, CertificateError> {
    let mut pending = Vec::new();
    pending
        .try_reserve_exact(1)
        .map_err(|_| CertificateError::Allocation)?;
    pending.push(roots);
    let mut visited = HashSet::new();
    let stack_limit = variables
        .checked_add(1)
        .ok_or(CertificateError::LimitExceeded {
            resource: "Shannon traversal depth",
            limit: variables,
        })?;

    while let Some(state) = pending.pop() {
        fuel.step()?;
        let bdds = state.map(|id| node(nodes, id));
        let Some(var) = bdds.iter().flatten().map(|n| n.var).min() else {
            // All three functions are constant on this subcube.
            let [lhs, rhs, output] = state.map(|id| id == TRUE);
            let expected = match relation {
                Relation::Not => !lhs,
                Relation::And => lhs && rhs,
                Relation::Xor => lhs ^ rhs,
            };
            if output != expected {
                return Ok(false);
            }
            continue;
        };
        if visited.contains(&state) {
            continue;
        }
        if visited.len() < MAX_RELATION_CACHE {
            visited
                .try_reserve(1)
                .map_err(|_| CertificateError::Allocation)?;
            visited.insert(state);
        }
        // Split on the earliest variable present in any function. An operand
        // that skips this variable is identical in both cofactors.
        let mut low = state;
        let mut high = state;
        for (i, n) in bdds.iter().enumerate() {
            if let Some(n) = n.filter(|n| n.var == var) {
                low[i] = n.low;
                high[i] = n.high;
            }
        }
        // Depth-first traversal: at most one deferred sibling per variable.
        // Every nonterminal child state strictly advances the minimum var.
        limit("Shannon traversal depth", pending.len() + 2, stack_limit)?;
        pending
            .try_reserve(2)
            .map_err(|_| CertificateError::Allocation)?;
        pending.push(high);
        pending.push(low);
    }
    Ok(true)
}

fn check_circuit(
    circuit: &Circuit,
    cert: &Certificate,
    fuel: &mut Fuel<'_>,
) -> Result<(), CertificateError> {
    limit("gate roots", cert.gate_roots.len(), MAX_GATE_ROOTS)?;
    if cert.gate_roots.len() != circuit.gates.len() {
        return Err(CertificateError::RootCount {
            expected: circuit.gates.len(),
            found: cert.gate_roots.len(),
        });
    }
    let variables = circuit.input_bits.len();
    validate_nodes(&cert.nodes, variables, fuel)?;
    let nodes = &cert.nodes;
    for (gate, &root) in cert.gate_roots.iter().enumerate() {
        fuel.step()?;
        if root > TRUE && node(nodes, root).is_none() {
            return Err(CertificateError::InvalidRoot { gate, root });
        }
    }
    for (gate, primitive) in circuit.gates.iter().enumerate() {
        fuel.step()?;
        let root = cert.gate_roots[gate];
        let previous = |id: u32| {
            cert.gate_roots[..gate]
                .get(id as usize)
                .copied()
                .ok_or(CertificateError::InvalidGate { gate })
        };
        let valid = match *primitive {
            Gate::Const(value) => root == u32::from(value),
            Gate::Input(var) => {
                if var as usize >= variables {
                    return Err(CertificateError::InvalidGate { gate });
                }
                node(nodes, root)
                    == Some(&BddNode {
                        var,
                        low: FALSE,
                        high: TRUE,
                    })
            }
            Gate::Not(arg) => check_relation(
                nodes,
                Relation::Not,
                [previous(arg)?, FALSE, root],
                variables,
                fuel,
            )?,
            Gate::And(lhs, rhs) => check_relation(
                nodes,
                Relation::And,
                [previous(lhs)?, previous(rhs)?, root],
                variables,
                fuel,
            )?,
            Gate::Xor(lhs, rhs) => check_relation(
                nodes,
                Relation::Xor,
                [previous(lhs)?, previous(rhs)?, root],
                variables,
                fuel,
            )?,
        };
        if !valid {
            return Err(CertificateError::GateRelation { gate });
        }
    }
    match cert.gate_roots.get(circuit.disagreement as usize) {
        Some(&FALSE) => Ok(()),
        Some(_) => Err(CertificateError::Disagreement),
        None => Err(CertificateError::InvalidGate {
            gate: circuit.disagreement as usize,
        }),
    }
}

/// Check the exact model; every error means that equivalence is unestablished.
/// Circuit reconstruction and model validation have their own resource limits.
/// The checker additionally limits BDD size, gate roots, and replay work.
pub fn check(model: &Model, cert: &Certificate) -> Result<(), CertificateError> {
    check_with_work(model, cert, &WorkControl::cli())
}

pub fn check_for_profile(
    model: &Model,
    cert: &Certificate,
    profile: CircuitProfile,
) -> Result<(), CertificateError> {
    check_for_profile_with_work(model, cert, profile, &WorkControl::cli())
}

pub(crate) fn check_with_work(
    model: &Model,
    cert: &Certificate,
    work: &WorkControl<'_>,
) -> Result<(), CertificateError> {
    check_for_profile_with_work(model, cert, CircuitProfile::V3, work)
}

pub(crate) fn check_for_profile_with_work(
    model: &Model,
    cert: &Certificate,
    profile: CircuitProfile,
    work: &WorkControl<'_>,
) -> Result<(), CertificateError> {
    work.checkpoint()?;
    limit("BDD nodes", cert.nodes.len(), MAX_BDD_NODES)?;
    limit("gate roots", cert.gate_roots.len(), MAX_GATE_ROOTS)?;
    let circuit =
        Circuit::build_for_profile_with_work(model, profile, work).map_err(
            |error| match error {
                CircuitError::Stopped(stop) => CertificateError::Stopped(stop),
                other => CertificateError::Circuit(other),
            },
        )?;
    check_circuit(&circuit, cert, &mut Fuel(MAX_CHECK_STEPS, work))?;
    work.checkpoint()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::{Node, Sort};
    use crate::scalar_circuit::InputBit;

    fn bdd(var: u32, low: u32, high: u32) -> BddNode {
        BddNode { var, low, high }
    }

    // Handwritten, independent of both circuit construction and BDD search.
    // The nonterminal IDs are y=2, x=3, !x=4, x&y=5, !y=6,
    // x^y=7, !(x^y)=8. The identical XOR operands prove disagreement false.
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
        let cert = Certificate {
            nodes: vec![
                bdd(1, FALSE, TRUE),
                bdd(0, FALSE, TRUE),
                bdd(0, TRUE, FALSE),
                bdd(0, FALSE, 2),
                bdd(1, TRUE, FALSE),
                bdd(0, 2, 6),
                bdd(0, 6, 2),
            ],
            gate_roots: vec![FALSE, TRUE, 3, 2, 4, 5, 7, 8, FALSE],
        };
        (circuit, cert)
    }

    #[test]
    fn handwritten_certificate_and_each_gate_checked() {
        let (circuit, cert) = fixture();
        check_circuit(
            &circuit,
            &cert,
            &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli()),
        )
        .unwrap();
        for gate in 0..cert.gate_roots.len() {
            let mut forged = cert.clone();
            forged.gate_roots[gate] = if cert.gate_roots[gate] == FALSE {
                TRUE
            } else {
                FALSE
            };
            assert!(matches!(
                check_circuit(&circuit, &forged, &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())),
                Err(CertificateError::GateRelation { gate: rejected }) if rejected == gate
            ));
        }
    }

    #[test]
    fn rejects_malformed_complete_certificate() {
        let (circuit, cert) = fixture();
        // Unused trailing nodes must be validated, not merely those reachable
        // from the final (constant) disagreement root.
        for malformed in [
            bdd(2, FALSE, TRUE),    // out-of-range variable
            bdd(0, FALSE, 9),       // self reference
            bdd(0, 10, TRUE),       // forward reference
            bdd(0, u32::MAX, TRUE), // out-of-range reference
            bdd(0, 3, TRUE),        // equal child variable
            bdd(1, FALSE, 3),       // decreasing variable
        ] {
            let mut forged = cert.clone();
            forged.nodes.push(malformed);
            assert!(matches!(
                check_circuit(
                    &circuit,
                    &forged,
                    &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
                ),
                Err(CertificateError::InvalidNode { id: 9, .. })
            ));
        }
        let mut forged = cert.clone();
        forged.gate_roots[1] = u32::MAX;
        assert!(matches!(
            check_circuit(
                &circuit,
                &forged,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::InvalidRoot { gate: 1, .. })
        ));
        let mut forged = cert.clone();
        forged.gate_roots.pop();
        assert!(matches!(
            check_circuit(
                &circuit,
                &forged,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::RootCount { .. })
        ));
        let mut forged = cert.clone();
        forged.gate_roots.push(FALSE);
        assert!(matches!(
            check_circuit(
                &circuit,
                &forged,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::RootCount { .. })
        ));
    }

    #[test]
    fn rejects_valid_gate_relations_with_nonfalse_disagreement() {
        let (mut circuit, cert) = fixture();
        circuit.disagreement = 6;
        assert!(matches!(
            check_circuit(
                &circuit,
                &cert,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::Disagreement)
        ));
    }

    #[test]
    fn public_checker_rebuilds_exact_model_and_rejects_invalid_model() {
        let model = Model {
            inputs: vec![Sort::Bool],
            nodes: vec![Node::Input { index: 0 }],
            actual: 0,
            expected: 0,
        };
        let circuit = Circuit::build(&model).unwrap();
        // This identity needs only input variables and constants. Construct
        // their certificate explicitly against the emitted gate order.
        let cert = Certificate {
            nodes: vec![bdd(0, FALSE, TRUE)],
            gate_roots: circuit
                .gates
                .iter()
                .map(|gate| match gate {
                    Gate::Const(value) => u32::from(*value),
                    Gate::Input(0) => 2,
                    other => panic!("unexpected primitive in identity circuit: {other:?}"),
                })
                .collect(),
        };
        check(&model, &cert).unwrap();
        let mut changed = model.clone();
        changed.nodes.push(Node::Bool(false));
        changed.expected = 1;
        assert!(check(&changed, &cert).is_err());
        changed.expected = u32::MAX;
        assert!(matches!(
            check(&changed, &cert),
            Err(CertificateError::Circuit(_))
        ));
    }

    #[test]
    fn relation_matches_concrete_truth_tables_including_noncanonical_bdds() {
        let (_, cert) = fixture();
        let mut nodes = cert.nodes;
        // Non-reduced/duplicate representations are permitted; no semantic
        // conclusion may be drawn from different IDs denoting different bits.
        nodes.push(bdd(0, 2, 2));
        nodes.push(bdd(0, FALSE, TRUE));
        let end = nodes.len() as u32 + 2;
        let evaluate = |mut id, assignment: u32| {
            while let Some(n) = node(&nodes, id) {
                id = if assignment & (1 << n.var) == 0 {
                    n.low
                } else {
                    n.high
                };
            }
            id == TRUE
        };
        validate_nodes(&nodes, 2, &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())).unwrap();
        for relation in [Relation::Not, Relation::And, Relation::Xor] {
            for a in 0..end {
                for b in 0..end {
                    for c in 0..end {
                        let expected = (0..4).all(|input| {
                            let a = evaluate(a, input);
                            let b = evaluate(b, input);
                            let result = match relation {
                                Relation::Not => !a,
                                Relation::And => a && b,
                                Relation::Xor => a ^ b,
                            };
                            evaluate(c, input) == result
                        });
                        assert_eq!(
                            check_relation(
                                &nodes,
                                relation,
                                [a, b, c],
                                2,
                                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
                            )
                            .unwrap(),
                            expected
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn deep_ordered_relation_is_iterative() {
        const VARIABLES: usize = 4096;
        let mut nodes = Vec::new();
        let mut a = TRUE;
        let mut not_a = FALSE;
        for var in (0..VARIABLES as u32).rev() {
            nodes.push(bdd(var, a, FALSE));
            a = nodes.len() as u32 + 1;
            nodes.push(bdd(var, not_a, TRUE));
            not_a = nodes.len() as u32 + 1;
        }
        validate_nodes(
            &nodes,
            VARIABLES,
            &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli()),
        )
        .unwrap();
        assert!(check_relation(
            &nodes,
            Relation::Not,
            [a, FALSE, not_a],
            VARIABLES,
            &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
        )
        .unwrap());
    }

    #[test]
    fn replay_size_and_work_limits_fail_closed() {
        let (circuit, cert) = fixture();
        let work = WorkControl::cli();
        let mut fuel = Fuel(MAX_CHECK_STEPS, &work);
        check_circuit(&circuit, &cert, &mut fuel).unwrap();
        let required = MAX_CHECK_STEPS - fuel.0;
        check_circuit(&circuit, &cert, &mut Fuel(required, &work)).unwrap();
        for steps in [0, required - 1] {
            assert!(matches!(
                check_circuit(&circuit, &cert, &mut Fuel(steps, &work)),
                Err(CertificateError::LimitExceeded {
                    resource: "checking steps",
                    ..
                })
            ));
        }
        let mut oversized = cert.clone();
        oversized
            .nodes
            .resize(MAX_BDD_NODES + 1, bdd(0, FALSE, TRUE));
        assert!(matches!(
            check_circuit(
                &circuit,
                &oversized,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::LimitExceeded {
                resource: "BDD nodes",
                ..
            })
        ));
        let mut oversized = cert;
        oversized.gate_roots.resize(MAX_GATE_ROOTS + 1, FALSE);
        assert!(matches!(
            check_circuit(
                &circuit,
                &oversized,
                &mut Fuel(MAX_CHECK_STEPS, &WorkControl::cli())
            ),
            Err(CertificateError::LimitExceeded {
                resource: "gate roots",
                ..
            })
        ));
    }

    #[test]
    fn serde_roundtrip_and_bounded_decode() {
        let (_, cert) = fixture();
        let json = serde_json::to_string(&cert).unwrap();
        assert_eq!(serde_json::from_str::<Certificate>(&json).unwrap(), cert);
        assert!(
            serde_json::from_str::<Certificate>(r#"{"nodes":[],"gate_roots":[],"extra":0}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<Certificate>(
            r#"{"nodes":[{"var":0,"low":0,"high":1,"extra":0}],"gate_roots":[]}"#
        )
        .is_err());
        let mut d = serde_json::Deserializer::from_str("[0,1]");
        assert_eq!(
            deserialize_bounded::<_, u32, 2>(&mut d).unwrap(),
            vec![0, 1]
        );
        let mut d = serde_json::Deserializer::from_str("[0,1,2]");
        assert!(deserialize_bounded::<_, u32, 2>(&mut d).is_err());
    }
}
