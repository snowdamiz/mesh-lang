//! Typed, finite scalar obligations over Bool and signed 64-bit machine Int.
//!
//! The model is a flat, topologically ordered DAG. Node IDs are positions in
//! its node vector, and input indices are positions in the input sort vector.
//! Neither identity depends on source-level names or diagnostic locations.
//! All nodes, including those not reachable from either result, must be valid.
//! Deserialization bounds the vectors but does not confer validity:
//! consumers must validate before interpretation or evidence checking.

use serde::{de, Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::marker::PhantomData;

pub type NodeId = u32;

pub const MAX_NODES: usize = 60_000;
pub const MAX_INPUTS: usize = 20_000;
pub const MODEL_VERSION: u32 = 1;
pub const MODEL_DOMAIN: &[u8] = b"mesh-scalar-model-v1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sort {
    Int,
    Bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BinaryOp {
    Eq,
    NotEq,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Lt,
    Gt,
    LtEq,
    GtEq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DivisionOp {
    Quotient,
    Remainder,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Node {
    Input {
        index: u32,
    },
    Int(i64),
    Bool(bool),
    Unary {
        op: UnaryOp,
        arg: NodeId,
    },
    Binary {
        op: BinaryOp,
        lhs: NodeId,
        rhs: NodeId,
    },
    Division {
        op: DivisionOp,
        lhs: NodeId,
        rhs: NodeId,
    },
    Select {
        condition: NodeId,
        yes: NodeId,
        no: NodeId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Value {
    Int(i64),
    Bool(bool),
}

impl Value {
    pub fn sort(self) -> Sort {
        match self {
            Self::Int(_) => Sort::Int,
            Self::Bool(_) => Sort::Bool,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    #[serde(deserialize_with = "deserialize_inputs")]
    pub inputs: Vec<Sort>,
    #[serde(deserialize_with = "deserialize_nodes")]
    pub nodes: Vec<Node>,
    pub actual: NodeId,
    pub expected: NodeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    LimitExceeded {
        resource: &'static str,
        limit: usize,
        found: usize,
    },
    InvalidNode {
        node: NodeId,
        reason: String,
    },
    InvalidOutput {
        result: &'static str,
        node: NodeId,
    },
    OutputSortMismatch {
        actual: Sort,
        expected: Sort,
    },
    UndefinedDivision {
        node: NodeId,
    },
    InputCount {
        expected: usize,
        found: usize,
    },
    InputSort {
        index: usize,
        expected: Sort,
        found: Sort,
    },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded {
                resource,
                limit,
                found,
            } => write!(f, "{resource} limit exceeded: {found} > {limit}"),
            Self::InvalidNode { node, reason } => write!(f, "node {node}: {reason}"),
            Self::InvalidOutput { result, node } => {
                write!(f, "{result} result refers to nonexistent node {node}")
            }
            Self::OutputSortMismatch { actual, expected } => {
                write!(
                    f,
                    "result sort mismatch: actual {actual:?}, expected {expected:?}"
                )
            }
            Self::UndefinedDivision { node } => {
                write!(f, "node {node}: integer division or remainder by zero")
            }
            Self::InputCount { expected, found } => {
                write!(f, "expected {expected} inputs, found {found}")
            }
            Self::InputSort {
                index,
                expected,
                found,
            } => write!(f, "input {index}: expected {expected:?}, found {found:?}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Immutable, type-checked view of a model. Cannot be constructed without
/// validating the DAG, and the borrow prevents changes during its use.
#[derive(Debug)]
pub struct Validated<'a> {
    model: &'a Model,
    sorts: Vec<Sort>,
    result_sort: Sort,
}

impl<'a> Validated<'a> {
    pub fn sort(&self, id: NodeId) -> Option<Sort> {
        self.sorts.get(id as usize).copied()
    }

    pub fn result_sort(&self) -> Sort {
        self.result_sort
    }

    pub fn model(&self) -> &'a Model {
        self.model
    }
}

fn invalid_node(node: NodeId, reason: impl Into<String>) -> ModelError {
    ModelError::InvalidNode {
        node,
        reason: reason.into(),
    }
}

fn check_limit(resource: &'static str, found: usize, limit: usize) -> Result<(), ModelError> {
    if found > limit {
        Err(ModelError::LimitExceeded {
            resource,
            limit,
            found,
        })
    } else {
        Ok(())
    }
}

// Limit allocations during deserialization as well as validation. Do not trust
// a format's size hint to request more than the permitted amount of memory.
// For stream formats without a length, at most one extra element is decoded.
fn deserialize_bounded<'de, D, T, const LIMIT: usize>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Bounded<T, const LIMIT: usize>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>, const LIMIT: usize> de::Visitor<'de> for Bounded<T, LIMIT> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a sequence of at most {LIMIT} elements")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > LIMIT {
                return Err(de::Error::custom(format!(
                    "sequence limit exceeded: {hint} > {LIMIT}"
                )));
            }
            let mut values = Vec::with_capacity(hint);
            while let Some(value) = seq.next_element()? {
                if values.len() == LIMIT {
                    return Err(de::Error::custom(format!(
                        "sequence limit exceeded: > {LIMIT}"
                    )));
                }
                values.push(value);
            }
            Ok(values)
        }
    }

    deserializer.deserialize_seq(Bounded::<T, LIMIT>(PhantomData))
}

fn deserialize_inputs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Sort>, D::Error> {
    deserialize_bounded::<D, Sort, MAX_INPUTS>(d)
}

fn deserialize_nodes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Node>, D::Error> {
    deserialize_bounded::<D, Node, MAX_NODES>(d)
}

fn binary_sort(op: BinaryOp, lhs: Sort, rhs: Sort) -> Option<Sort> {
    use BinaryOp::*;
    use Sort::*;
    match (op, lhs, rhs) {
        (Eq | NotEq, Int, Int) | (Eq | NotEq, Bool, Bool) => Some(Bool),
        (And | Or, Bool, Bool) => Some(Bool),
        (Add | Sub | Mul, Int, Int) => Some(Int),
        (Lt | Gt | LtEq | GtEq, Int, Int) => Some(Bool),
        _ => None,
    }
}

impl Model {
    /// Validate limits, references and typing in a single, iterative pass.
    /// Runtime and auxiliary storage are linear in the bounded model size;
    /// even a maximum-length chain uses no recursive traversal.
    pub fn validate(&self) -> Result<Validated<'_>, ModelError> {
        check_limit("inputs", self.inputs.len(), MAX_INPUTS)?;
        check_limit("nodes", self.nodes.len(), MAX_NODES)?;

        let mut sorts = Vec::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            let id = index as NodeId;
            // Only earlier nodes have entries in `sorts`. Self references,
            // forward references, cycles and nonexistent IDs all fail here.
            let previous = |reference: NodeId| {
                sorts.get(reference as usize).copied().ok_or_else(|| {
                    invalid_node(id, format!("reference {reference} is not an earlier node"))
                })
            };

            let sort = match *node {
                Node::Input { index } => {
                    self.inputs.get(index as usize).copied().ok_or_else(|| {
                        invalid_node(id, format!("input index {index} is out of range"))
                    })?
                }
                Node::Int(_) => Sort::Int,
                Node::Bool(_) => Sort::Bool,
                Node::Unary { op, arg } => match (op, previous(arg)?) {
                    (UnaryOp::Neg, Sort::Int) => Sort::Int,
                    (UnaryOp::Not, Sort::Bool) => Sort::Bool,
                    (op, sort) => {
                        return Err(invalid_node(
                            id,
                            format!("invalid operand {sort:?} for {op:?}"),
                        ));
                    }
                },
                Node::Binary { op, lhs, rhs } => {
                    let lhs = previous(lhs)?;
                    let rhs = previous(rhs)?;
                    binary_sort(op, lhs, rhs).ok_or_else(|| {
                        invalid_node(id, format!("invalid operands {lhs:?}, {rhs:?} for {op:?}"))
                    })?
                }
                Node::Division { lhs, rhs, .. } => {
                    if previous(lhs)? != Sort::Int || previous(rhs)? != Sort::Int {
                        return Err(invalid_node(id, "division operands must be Int"));
                    }
                    Sort::Int
                }
                Node::Select { condition, yes, no } => {
                    let condition = previous(condition)?;
                    let yes = previous(yes)?;
                    let no = previous(no)?;
                    if condition != Sort::Bool {
                        return Err(invalid_node(id, "select condition must be Bool"));
                    }
                    if yes != no {
                        return Err(invalid_node(id, "select arms must have the same sort"));
                    }
                    yes
                }
            };
            sorts.push(sort);
        }

        let output = |name, node| {
            sorts
                .get(node as usize)
                .copied()
                .ok_or(ModelError::InvalidOutput { result: name, node })
        };
        let actual = output("actual", self.actual)?;
        let expected = output("expected", self.expected)?;
        if actual != expected {
            return Err(ModelError::OutputSortMismatch { actual, expected });
        }
        Ok(Validated {
            model: self,
            sorts,
            result_sort: actual,
        })
    }

    /// Independently interpret the actual and expected terms on a concrete
    /// typed input, without a decision engine or a simplification pass.
    /// Arithmetic is modulo 2^64; comparisons use signed interpretation.
    pub fn evaluate(&self, inputs: &[Value]) -> Result<(Value, Value), ModelError> {
        let validated = self.validate()?;
        if inputs.len() != self.inputs.len() {
            return Err(ModelError::InputCount {
                expected: self.inputs.len(),
                found: inputs.len(),
            });
        }
        for (index, (&value, &expected)) in inputs.iter().zip(&self.inputs).enumerate() {
            if value.sort() != expected {
                return Err(ModelError::InputSort {
                    index,
                    expected,
                    found: value.sort(),
                });
            }
        }

        let mut values: Vec<Result<Value, NodeId>> = Vec::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            // Undefined terms are recorded, not raised eagerly: only a
            // selected arm is evaluated. Ordinary unary/binary nodes are
            // strict, even if the result would mask an undefined operand.
            let id = index as NodeId;
            let typed = |value: Option<Value>| {
                value
                    .filter(|v| Some(v.sort()) == validated.sort(id))
                    .ok_or_else(|| invalid_node(id, "evaluation does not match validated sort"))
            };
            let value = match *node {
                Node::Input { index } => Ok(inputs[index as usize]),
                Node::Int(value) => Ok(Value::Int(value)),
                Node::Bool(value) => Ok(Value::Bool(value)),
                Node::Unary { op, arg } => match values[arg as usize] {
                    Err(origin) => Err(origin),
                    Ok(value) => Ok(typed(match (op, value) {
                        (UnaryOp::Neg, Value::Int(x)) => Some(Value::Int(x.wrapping_neg())),
                        (UnaryOp::Not, Value::Bool(x)) => Some(Value::Bool(!x)),
                        _ => None,
                    })?),
                },
                Node::Binary { op, lhs, rhs } => match (values[lhs as usize], values[rhs as usize])
                {
                    (Ok(lhs), Ok(rhs)) => Ok(typed(eval_binary(op, lhs, rhs))?),
                    (Err(origin), _) | (_, Err(origin)) => Err(origin),
                },
                Node::Division { op, lhs, rhs } => {
                    match (values[lhs as usize], values[rhs as usize]) {
                        (Ok(Value::Int(_)), Ok(Value::Int(0))) => Err(id),
                        (Ok(Value::Int(x)), Ok(Value::Int(y))) => Ok(Value::Int(match op {
                            DivisionOp::Quotient => x.wrapping_div(y),
                            DivisionOp::Remainder => x.wrapping_rem(y),
                        })),
                        (Err(origin), _) | (_, Err(origin)) => Err(origin),
                        _ => return Err(invalid_node(id, "invalid division operands")),
                    }
                }
                Node::Select { condition, yes, no } => match values[condition as usize] {
                    Ok(Value::Bool(true)) => values[yes as usize],
                    Ok(Value::Bool(false)) => values[no as usize],
                    Err(origin) => Err(origin),
                    _ => return Err(invalid_node(id, "invalid select condition")),
                },
            };
            values.push(value);
        }
        let output =
            |id: NodeId| values[id as usize].map_err(|node| ModelError::UndefinedDivision { node });
        Ok((output(self.actual)?, output(self.expected)?))
    }

    pub fn has_division(&self) -> bool {
        self.nodes
            .iter()
            .any(|node| matches!(node, Node::Division { .. }))
    }

    /// Deterministic structural identity, not a quotient by semantic equality.
    ///
    /// v1 encoding: domain bytes (including NUL), u32 input count, one byte
    /// per input sort (Int=0, Bool=1), u32 node count, ordered nodes, then actual
    /// and expected u32 IDs. All integers and IDs are little-endian; i64
    /// literals are two's-complement, and booleans are one byte (0 or 1).
    /// Node/op tags below are explicit, not Rust or Serde enum discriminants.
    /// Serde is a transport representation only; digest identity is based on
    /// this encoding. An incompatible semantic or encoding change must use a
    /// new version domain. Tag 6 extends v1 without changing the identity
    /// or interpretation of any previously admitted model.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ModelError> {
        self.validate()?;
        let mut bytes = MODEL_DOMAIN.to_vec();
        bytes.extend_from_slice(&(self.inputs.len() as u32).to_le_bytes());
        for sort in &self.inputs {
            bytes.push(match sort {
                Sort::Int => 0,
                Sort::Bool => 1,
            });
        }
        bytes.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        for node in &self.nodes {
            match *node {
                Node::Input { index } => {
                    bytes.push(0);
                    bytes.extend_from_slice(&index.to_le_bytes());
                }
                Node::Int(value) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                Node::Bool(value) => bytes.extend_from_slice(&[2, u8::from(value)]),
                Node::Unary { op, arg } => {
                    bytes.extend_from_slice(&[
                        3,
                        match op {
                            UnaryOp::Neg => 0,
                            UnaryOp::Not => 1,
                        },
                    ]);
                    bytes.extend_from_slice(&arg.to_le_bytes());
                }
                Node::Binary { op, lhs, rhs } => {
                    bytes.extend_from_slice(&[4, binary_tag(op)]);
                    bytes.extend_from_slice(&lhs.to_le_bytes());
                    bytes.extend_from_slice(&rhs.to_le_bytes());
                }
                Node::Division { op, lhs, rhs } => {
                    bytes.extend_from_slice(&[
                        6,
                        match op {
                            DivisionOp::Quotient => 0,
                            DivisionOp::Remainder => 1,
                        },
                    ]);
                    bytes.extend_from_slice(&lhs.to_le_bytes());
                    bytes.extend_from_slice(&rhs.to_le_bytes());
                }
                Node::Select { condition, yes, no } => {
                    bytes.push(5);
                    bytes.extend_from_slice(&condition.to_le_bytes());
                    bytes.extend_from_slice(&yes.to_le_bytes());
                    bytes.extend_from_slice(&no.to_le_bytes());
                }
            }
        }
        bytes.extend_from_slice(&self.actual.to_le_bytes());
        bytes.extend_from_slice(&self.expected.to_le_bytes());
        Ok(bytes)
    }

    /// Lowercase hexadecimal SHA-256 of the versioned canonical bytes.
    pub fn digest(&self) -> Result<String, ModelError> {
        Ok(format!("{:x}", Sha256::digest(self.canonical_bytes()?)))
    }
}

fn binary_tag(op: BinaryOp) -> u8 {
    use BinaryOp::*;
    match op {
        Eq => 0,
        NotEq => 1,
        And => 2,
        Or => 3,
        Add => 4,
        Sub => 5,
        Mul => 6,
        Lt => 7,
        Gt => 8,
        LtEq => 9,
        GtEq => 10,
    }
}

fn eval_binary(op: BinaryOp, lhs: Value, rhs: Value) -> Option<Value> {
    use BinaryOp::*;
    use Value::*;
    Some(match (op, lhs, rhs) {
        (Eq, Int(x), Int(y)) => Bool(x == y),
        (Eq, Bool(x), Bool(y)) => Bool(x == y),
        (NotEq, Int(x), Int(y)) => Bool(x != y),
        (NotEq, Bool(x), Bool(y)) => Bool(x != y),
        (And, Bool(x), Bool(y)) => Bool(x && y),
        (Or, Bool(x), Bool(y)) => Bool(x || y),
        (Add, Int(x), Int(y)) => Int(x.wrapping_add(y)),
        (Sub, Int(x), Int(y)) => Int(x.wrapping_sub(y)),
        (Mul, Int(x), Int(y)) => Int(x.wrapping_mul(y)),
        (Lt, Int(x), Int(y)) => Bool(x < y),
        (Gt, Int(x), Int(y)) => Bool(x > y),
        (LtEq, Int(x), Int(y)) => Bool(x <= y),
        (GtEq, Int(x), Int(y)) => Bool(x >= y),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_model(sorts: &[Sort], operation: Node) -> Model {
        let output = sorts.len() as NodeId;
        let mut nodes = (0..output)
            .map(|index| Node::Input { index })
            .collect::<Vec<_>>();
        nodes.push(operation);
        Model {
            inputs: sorts.to_vec(),
            nodes,
            actual: output,
            expected: output,
        }
    }

    fn binary_model(op: BinaryOp, lhs: Sort, rhs: Sort) -> Model {
        input_model(&[lhs, rhs], Node::Binary { op, lhs: 0, rhs: 1 })
    }

    fn assert_value(model: &Model, inputs: &[Value], value: Value) {
        let checked = model.validate().unwrap();
        assert_eq!(checked.result_sort(), value.sort());
        assert_eq!(checked.sort(model.actual), Some(value.sort()));
        assert_eq!(checked.model(), model);
        assert_eq!(model.evaluate(inputs), Ok((value, value)));
    }

    #[test]
    fn inputs_literals_and_distinct_results() {
        let model = Model {
            inputs: vec![Sort::Int, Sort::Bool, Sort::Int],
            nodes: vec![
                Node::Input { index: 2 },
                Node::Input { index: 0 },
                Node::Input { index: 2 },
                Node::Input { index: 1 },
                Node::Int(i64::MIN),
                Node::Bool(true),
                Node::Bool(false),
            ],
            actual: 0,
            expected: 1,
        };
        let checked = model.validate().unwrap();
        let sorts = [
            Sort::Int,
            Sort::Int,
            Sort::Int,
            Sort::Bool,
            Sort::Int,
            Sort::Bool,
            Sort::Bool,
        ];
        for (i, sort) in sorts.into_iter().enumerate() {
            assert_eq!(checked.sort(i as NodeId), Some(sort));
        }
        assert_eq!(checked.sort(7), None);
        assert_eq!(checked.sort(u32::MAX), None);
        let inputs = [Value::Int(42), Value::Bool(false), Value::Int(-7)];
        assert_eq!(
            model.evaluate(&inputs),
            Ok((Value::Int(-7), Value::Int(42)))
        );
        let literals = Model {
            actual: 5,
            expected: 6,
            ..model.clone()
        };
        assert_eq!(
            literals.evaluate(&inputs),
            Ok((Value::Bool(true), Value::Bool(false)))
        );
        let int_literal = Model {
            actual: 4,
            expected: 2,
            ..model
        };
        assert_eq!(
            int_literal.evaluate(&inputs),
            Ok((Value::Int(i64::MIN), Value::Int(-7)))
        );
    }

    #[test]
    fn unary_rules_and_wrapping_negation() {
        let neg = input_model(
            &[Sort::Int],
            Node::Unary {
                op: UnaryOp::Neg,
                arg: 0,
            },
        );
        for (x, result) in [
            (i64::MIN, i64::MIN),
            (i64::MAX, -i64::MAX),
            (-1, 1),
            (0, 0),
            (1, -1),
        ] {
            assert_value(&neg, &[Value::Int(x)], Value::Int(result));
        }
        let not = input_model(
            &[Sort::Bool],
            Node::Unary {
                op: UnaryOp::Not,
                arg: 0,
            },
        );
        assert_value(&not, &[Value::Bool(true)], Value::Bool(false));
        assert_value(&not, &[Value::Bool(false)], Value::Bool(true));
        assert!(input_model(
            &[Sort::Bool],
            Node::Unary {
                op: UnaryOp::Neg,
                arg: 0
            }
        )
        .validate()
        .is_err());
        assert!(input_model(
            &[Sort::Int],
            Node::Unary {
                op: UnaryOp::Not,
                arg: 0
            }
        )
        .validate()
        .is_err());
    }

    #[test]
    fn binary_typing_matrix() {
        use BinaryOp::*;
        use Sort::*;
        // Each row states the expected sort for (Int,Int), (Bool,Bool).
        // Mixed sorts are always rejected, including equality.
        let cases = [
            (Eq, Some(Bool), Some(Bool)),
            (NotEq, Some(Bool), Some(Bool)),
            (And, None, Some(Bool)),
            (Or, None, Some(Bool)),
            (Add, Some(Int), None),
            (Sub, Some(Int), None),
            (Mul, Some(Int), None),
            (Lt, Some(Bool), None),
            (Gt, Some(Bool), None),
            (LtEq, Some(Bool), None),
            (GtEq, Some(Bool), None),
        ];
        for (op, int_sort, bool_sort) in cases {
            for (lhs, rhs, expected) in [
                (Int, Int, int_sort),
                (Bool, Bool, bool_sort),
                (Int, Bool, None),
                (Bool, Int, None),
            ] {
                let model = binary_model(op, lhs, rhs);
                assert_eq!(
                    model.validate().ok().map(|m| m.result_sort()),
                    expected,
                    "{op:?} on {lhs:?}, {rhs:?}"
                );
            }
        }
    }

    #[test]
    fn boolean_binary_truth_tables() {
        use BinaryOp::*;
        for (op, table) in [
            (Eq, [true, false, false, true]),
            (NotEq, [false, true, true, false]),
            (And, [false, false, false, true]),
            (Or, [false, true, true, true]),
        ] {
            let model = binary_model(op, Sort::Bool, Sort::Bool);
            for (i, (lhs, rhs)) in [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .enumerate()
            {
                assert_value(
                    &model,
                    &[Value::Bool(lhs), Value::Bool(rhs)],
                    Value::Bool(table[i]),
                );
            }
        }
    }

    #[test]
    fn integer_binary_semantics_at_signed_boundaries() {
        use BinaryOp::*;
        let values = [
            i64::MIN,
            i64::MIN + 1,
            -3,
            -1,
            0,
            1,
            2,
            i64::MAX - 1,
            i64::MAX,
        ];
        for lhs in values {
            for rhs in values {
                // A wider integer independently computes the exact arithmetic
                // before truncating to the model's 64-bit width.
                let x = i128::from(lhs);
                let y = i128::from(rhs);
                let cases = [
                    (Add, Value::Int((x + y) as i64)),
                    (Sub, Value::Int((x - y) as i64)),
                    (Mul, Value::Int((x * y) as i64)),
                    (Eq, Value::Bool(x == y)),
                    (NotEq, Value::Bool(x != y)),
                    (Lt, Value::Bool(x < y)),
                    (Gt, Value::Bool(x > y)),
                    (LtEq, Value::Bool(x <= y)),
                    (GtEq, Value::Bool(x >= y)),
                ];
                for (op, expected) in cases {
                    assert_value(
                        &binary_model(op, Sort::Int, Sort::Int),
                        &[Value::Int(lhs), Value::Int(rhs)],
                        expected,
                    );
                }
            }
        }
    }

    #[test]
    fn select_types_and_both_arms() {
        let select = Node::Select {
            condition: 0,
            yes: 1,
            no: 2,
        };
        for (sort, yes, no) in [
            (Sort::Int, Value::Int(i64::MIN), Value::Int(i64::MAX)),
            (Sort::Bool, Value::Bool(false), Value::Bool(true)),
        ] {
            let model = input_model(&[Sort::Bool, sort, sort], select.clone());
            assert_value(&model, &[Value::Bool(true), yes, no], yes);
            assert_value(&model, &[Value::Bool(false), yes, no], no);
        }
        for condition in [Sort::Int, Sort::Bool] {
            for yes in [Sort::Int, Sort::Bool] {
                for no in [Sort::Int, Sort::Bool] {
                    let model = input_model(&[condition, yes, no], select.clone());
                    assert_eq!(
                        model.validate().is_ok(),
                        condition == Sort::Bool && yes == no
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_bad_references_even_in_unreachable_nodes() {
        let bad_nodes = [
            Node::Input { index: 0 },
            Node::Input { index: u32::MAX },
            Node::Unary {
                op: UnaryOp::Not,
                arg: 1,
            }, // self
            Node::Unary {
                op: UnaryOp::Not,
                arg: 2,
            }, // forward
            Node::Unary {
                op: UnaryOp::Not,
                arg: u32::MAX,
            },
            Node::Binary {
                op: BinaryOp::And,
                lhs: 2,
                rhs: 0,
            },
            Node::Binary {
                op: BinaryOp::Or,
                lhs: 0,
                rhs: 2,
            },
            Node::Select {
                condition: 2,
                yes: 0,
                no: 0,
            },
            Node::Select {
                condition: 0,
                yes: 2,
                no: 0,
            },
            Node::Select {
                condition: 0,
                yes: 0,
                no: 2,
            },
            Node::Unary {
                op: UnaryOp::Neg,
                arg: 0,
            }, // wrong type
        ];
        for node in bad_nodes {
            let model = Model {
                inputs: vec![],
                nodes: vec![Node::Bool(true), node, Node::Bool(false)],
                actual: 0,
                expected: 0,
            };
            assert!(
                matches!(
                    model.validate(),
                    Err(ModelError::InvalidNode { node: 1, .. })
                ),
                "{model:?}"
            );
            assert!(model.evaluate(&[]).is_err());
            assert!(model.canonical_bytes().is_err());
            assert!(model.digest().is_err());
        }
        let cyclic = Model {
            inputs: vec![],
            nodes: vec![
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 1,
                },
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 0,
                },
            ],
            actual: 0,
            expected: 1,
        };
        assert!(cyclic.validate().is_err());
    }

    #[test]
    fn rejects_missing_or_differently_typed_outputs() {
        let mut model = Model {
            inputs: vec![],
            nodes: vec![],
            actual: 0,
            expected: 0,
        };
        assert!(matches!(
            model.validate(),
            Err(ModelError::InvalidOutput {
                result: "actual",
                ..
            })
        ));
        model.nodes.extend([Node::Int(0), Node::Bool(false)]);
        model.actual = 2;
        assert!(matches!(
            model.validate(),
            Err(ModelError::InvalidOutput {
                result: "actual",
                ..
            })
        ));
        model.actual = 0;
        model.expected = u32::MAX;
        assert!(matches!(
            model.validate(),
            Err(ModelError::InvalidOutput {
                result: "expected",
                ..
            })
        ));
        model.expected = 1;
        assert_eq!(
            model.validate().unwrap_err(),
            ModelError::OutputSortMismatch {
                actual: Sort::Int,
                expected: Sort::Bool
            }
        );
    }

    #[test]
    fn rejects_wrong_witness_arity_and_sort_including_unused_inputs() {
        let model = Model {
            inputs: vec![Sort::Int, Sort::Bool],
            nodes: vec![Node::Int(1)],
            actual: 0,
            expected: 0,
        };
        for inputs in [
            vec![],
            vec![Value::Int(1)],
            vec![Value::Int(1), Value::Bool(false), Value::Int(0)],
        ] {
            assert!(matches!(
                model.evaluate(&inputs),
                Err(ModelError::InputCount { .. })
            ));
        }
        assert!(matches!(
            model.evaluate(&[Value::Bool(false), Value::Bool(false)]),
            Err(ModelError::InputSort { index: 0, .. })
        ));
        assert!(matches!(
            model.evaluate(&[Value::Int(1), Value::Int(1)]),
            Err(ModelError::InputSort { index: 1, .. })
        ));
    }

    #[test]
    fn bounded_iterative_validation_evaluation_and_deserialization() {
        let mut model = Model {
            inputs: vec![Sort::Int; MAX_INPUTS],
            nodes: vec![Node::Input {
                index: (MAX_INPUTS - 1) as u32,
            }],
            actual: (MAX_NODES - 1) as u32,
            expected: 0,
        };
        for i in 1..MAX_NODES {
            model.nodes.push(Node::Unary {
                op: UnaryOp::Neg,
                arg: (i - 1) as u32,
            });
        }
        let inputs = vec![Value::Int(17); MAX_INPUTS];
        let actual = if (MAX_NODES - 1) % 2 == 0 { 17 } else { -17 };
        assert_eq!(
            model.evaluate(&inputs),
            Ok((Value::Int(actual), Value::Int(17)))
        );
        let roundtrip: Model =
            serde_json::from_slice(&serde_json::to_vec(&model).unwrap()).unwrap();
        assert_eq!(model, roundtrip);

        model.nodes.push(Node::Int(0));
        assert!(matches!(
            model.validate(),
            Err(ModelError::LimitExceeded {
                resource: "nodes",
                ..
            })
        ));
        assert!(serde_json::from_slice::<Model>(&serde_json::to_vec(&model).unwrap()).is_err());
        model.nodes.pop();
        model.inputs.push(Sort::Bool);
        assert!(matches!(
            model.validate(),
            Err(ModelError::LimitExceeded {
                resource: "inputs",
                ..
            })
        ));
        assert!(serde_json::from_slice::<Model>(&serde_json::to_vec(&model).unwrap()).is_err());
    }

    #[test]
    fn canonical_encoding_and_digest_golden() {
        let model = Model {
            inputs: vec![Sort::Int],
            nodes: vec![
                Node::Input { index: 0 },
                Node::Int(-1),
                Node::Binary {
                    op: BinaryOp::Add,
                    lhs: 0,
                    rhs: 1,
                },
            ],
            actual: 2,
            expected: 0,
        };
        let golden = b"mesh-scalar-model-v1\0\x01\0\0\0\0\x03\0\0\0\0\0\0\0\0\x01\xff\xff\xff\xff\xff\xff\xff\xff\x04\x04\0\0\0\0\x01\0\0\0\x02\0\0\0\0\0\0\0";
        assert_eq!(model.canonical_bytes().unwrap(), golden);
        assert_eq!(
            model.digest().unwrap(),
            "09fb49648f7207af2ce414c15aa6c4f19c500e38c30b0095da0bfb321ad826f0"
        );
        let json = serde_json::to_vec(&model).unwrap();
        let decoded: Model = serde_json::from_slice(&json).unwrap();
        assert_eq!(decoded, model);
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), json);
        assert_eq!(decoded.canonical_bytes(), model.canonical_bytes());
        assert_eq!(decoded.digest(), model.digest());

        let mut changed = model.clone();
        changed.nodes[1] = Node::Int(-2);
        assert_ne!(changed.digest(), model.digest());
        changed = model.clone();
        std::mem::swap(&mut changed.actual, &mut changed.expected);
        assert_ne!(changed.digest(), model.digest());
        changed = model.clone();
        changed.inputs.push(Sort::Bool);
        assert_ne!(changed.digest(), model.digest());
        changed = model.clone();
        changed.nodes.push(Node::Bool(false));
        assert_ne!(changed.digest(), model.digest());
        changed = model.clone();
        changed.nodes[2] = Node::Binary {
            op: BinaryOp::Sub,
            lhs: 0,
            rhs: 1,
        };
        assert_ne!(changed.digest(), model.digest());
    }

    #[test]
    fn division_tags_validation_and_digest_distinguish_operators() {
        let mut model = input_model(
            &[Sort::Int, Sort::Int],
            Node::Division {
                op: DivisionOp::Quotient,
                lhs: 0,
                rhs: 1,
            },
        );
        let quotient = model.canonical_bytes().unwrap();
        let quotient_digest = model.digest().unwrap();
        model.nodes[2] = Node::Division {
            op: DivisionOp::Remainder,
            lhs: 0,
            rhs: 1,
        };
        let remainder = model.canonical_bytes().unwrap();
        let tag_offset = MODEL_DOMAIN.len() + 4 + 2 + 4 + 10;
        assert_eq!(&quotient[tag_offset..tag_offset + 2], &[6, 0]);
        assert_eq!(&remainder[tag_offset..tag_offset + 2], &[6, 1]);
        assert_ne!(model.digest().unwrap(), quotient_digest);
        assert_eq!(
            serde_json::from_str::<Model>(&serde_json::to_string(&model).unwrap()).unwrap(),
            model
        );
        model.nodes.push(Node::Bool(false));
        // A wrong sort in an otherwise unreachable division is invalid.
        model.nodes.push(Node::Division {
            op: DivisionOp::Quotient,
            lhs: 0,
            rhs: 3,
        });
        assert!(model.validate().is_err());
    }

    #[test]
    fn canonical_tags_cover_all_operations_and_node_shapes() {
        use BinaryOp::*;
        let mut model = Model {
            inputs: vec![Sort::Int, Sort::Bool],
            nodes: vec![
                Node::Input { index: 1 },
                Node::Int(2),
                Node::Bool(false),
                Node::Bool(true),
                Node::Unary {
                    op: UnaryOp::Neg,
                    arg: 1,
                },
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 0,
                },
            ],
            actual: 2,
            expected: 3,
        };
        let mut golden = MODEL_DOMAIN.to_vec();
        golden.extend_from_slice(&[2, 0, 0, 0, 0, 1, 18, 0, 0, 0]);
        golden.extend_from_slice(&[0, 1, 0, 0, 0]); // input
        golden.extend_from_slice(&[1, 2, 0, 0, 0, 0, 0, 0, 0]); // int
        golden.extend_from_slice(&[2, 0, 2, 1]); // bools
        golden.extend_from_slice(&[3, 0, 1, 0, 0, 0, 3, 1, 0, 0, 0, 0]); // unary
        for (tag, op) in [Eq, NotEq, And, Or, Add, Sub, Mul, Lt, Gt, LtEq, GtEq]
            .into_iter()
            .enumerate()
        {
            let (lhs, rhs) = if matches!(op, And | Or) {
                (0_u32, 2_u32)
            } else {
                (1, 4)
            };
            model.nodes.push(Node::Binary { op, lhs, rhs });
            golden.extend_from_slice(&[4, tag as u8]);
            golden.extend_from_slice(&lhs.to_le_bytes());
            golden.extend_from_slice(&rhs.to_le_bytes());
        }
        model.nodes.push(Node::Select {
            condition: 0,
            yes: 2,
            no: 3,
        });
        golden.extend_from_slice(&[5, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        golden.extend_from_slice(&[2, 0, 0, 0, 3, 0, 0, 0]);
        assert_eq!(model.canonical_bytes().unwrap(), golden);
        let decoded: Model = serde_json::from_str(&serde_json::to_string(&model).unwrap()).unwrap();
        assert_eq!(decoded.canonical_bytes().unwrap(), golden);
        for value in [
            Value::Int(i64::MIN),
            Value::Int(i64::MAX),
            Value::Bool(false),
            Value::Bool(true),
        ] {
            assert_eq!(
                serde_json::from_str::<Value>(&serde_json::to_string(&value).unwrap()).unwrap(),
                value
            );
        }
    }

    #[test]
    fn serde_rejects_unknown_or_invalid_wire_fields() {
        for json in [
            r#"{"inputs":[],"nodes":[{"Int":0}],"actual":0,"expected":0,"extra":true}"#,
            r#"{"inputs":[],"nodes":[{"Input":{"index":0,"extra":1}}],"actual":0,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Unary":{"op":"Fake","arg":0}}],"actual":0,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Unknown":0}],"actual":0,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Int":9223372036854775808}],"actual":0,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Int":0}],"actual":-1,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Int":0}],"actual":0,"actual":0,"expected":0}"#,
            r#"{"inputs":[],"nodes":[{"Int":0}],"actual":0}"#,
            r#"{"inputs":["String"],"nodes":[{"Int":0}],"actual":0,"expected":0}"#,
        ] {
            assert!(serde_json::from_str::<Model>(json).is_err(), "{json}");
        }
        // A successful parse is not a successful validation.
        let json = r#"{"inputs":[],"nodes":[{"Input":{"index":0}}],"actual":0,"expected":0}"#;
        let model: Model = serde_json::from_str(json).unwrap();
        assert!(model.validate().is_err());
    }
}
