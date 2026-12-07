//! Deterministic, bounded bit-blasting of validated scalar models.
//!
//! Words are little-endian vectors of Boolean gates. The only assertion is
//! that the two results differ; no constraint is placed on input variables.
//! Gate IDs are topological positions, not hashes or BDD node IDs.

use crate::scalar::{BinaryOp, Model, ModelError, Node, Sort, UnaryOp};
use mesh_common::work_control::{WorkControl, WorkStopped};
use std::collections::HashMap;
use std::fmt;

#[path = "scalar_polynomial.rs"]
mod scalar_polynomial;
use scalar_polynomial::Normalizer;

/// Positional scalar circuit conventions. V2 is frozen for historical
/// standalone replay and the dependent V2 scalar proof rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitProfile {
    V2,
    V3,
}

pub type GateId = u32;

pub const MAX_INPUT_BITS: usize = 4_096;
pub const MAX_GATES: usize = 250_000;
/// Charge every primitive gate request, including requests simplified away.
pub const MAX_BUILD_STEPS: usize = 8_000_000;
/// Work ceiling of the circuit's polynomial normalizer.
pub const MAX_POLYNOMIAL_WORK: usize = scalar_polynomial::MAX_WORK;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gate {
    Const(bool),
    Input(u32),
    Not(GateId),
    And(GateId, GateId),
    Xor(GateId, GateId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputBit {
    pub input: u32,
    pub bit: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Circuit {
    pub input_bits: Vec<InputBit>,
    pub gates: Vec<Gate>,
    pub disagreement: GateId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CircuitError {
    Stopped(WorkStopped),
    Model(ModelError),
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Allocation,
    InvalidTranslation,
}

impl From<WorkStopped> for CircuitError {
    fn from(stop: WorkStopped) -> Self {
        Self::Stopped(stop)
    }
}

impl fmt::Display for CircuitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped(stop) => stop.fmt(f),
            Self::Model(error) => write!(f, "invalid scalar model: {error}"),
            Self::LimitExceeded { resource, limit } => {
                write!(f, "scalar circuit {resource} limit exceeded ({limit})")
            }
            Self::Allocation => write!(f, "scalar circuit allocation failed"),
            Self::InvalidTranslation => write!(f, "inconsistent scalar circuit translation"),
        }
    }
}

impl std::error::Error for CircuitError {}

// Internal IDs before compaction; public gate IDs need not retain these.
const ZERO: GateId = 0;
const ONE: GateId = 1;
const WIDTH: usize = 64;
type Word = [GateId; WIDTH];

#[derive(Clone, Copy)]
enum Bits {
    Bool(GateId),
    Int(Word),
}

impl Bits {
    fn from_sort(sort: Sort) -> Self {
        match sort {
            Sort::Bool => Self::Bool(ZERO),
            Sort::Int => Self::Int([ZERO; WIDTH]),
        }
    }

    fn int_constant(value: i64) -> Self {
        Self::Int(std::array::from_fn(|bit| {
            ((value as u64 >> bit) & 1) as GateId
        }))
    }
}

fn reserved<T>(size: usize) -> Result<Vec<T>, CircuitError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(size)
        .map_err(|_| CircuitError::Allocation)?;
    Ok(vec)
}

fn limit(resource: &'static str, limit: usize) -> CircuitError {
    CircuitError::LimitExceeded { resource, limit }
}

impl Circuit {
    pub fn build(model: &Model) -> Result<Self, CircuitError> {
        Self::build_with_work(model, &WorkControl::cli())
    }

    pub fn build_for_profile(model: &Model, profile: CircuitProfile) -> Result<Self, CircuitError> {
        Self::build_for_profile_with_work(model, profile, &WorkControl::cli())
    }

    pub(crate) fn build_with_work(
        model: &Model,
        work: &WorkControl<'_>,
    ) -> Result<Self, CircuitError> {
        Self::build_for_profile_with_work(model, CircuitProfile::V3, work)
    }

    pub(crate) fn build_for_profile_with_work(
        model: &Model,
        profile: CircuitProfile,
        work: &WorkControl<'_>,
    ) -> Result<Self, CircuitError> {
        Self::build_with_normalization(model, true, profile, work)
    }

    fn build_with_normalization(
        model: &Model,
        normalize: bool,
        profile: CircuitProfile,
        work: &WorkControl<'_>,
    ) -> Result<Self, CircuitError> {
        let validated = model
            .validate_with_work(work)
            .map_err(|error| match error {
                ModelError::Stopped(stop) => CircuitError::Stopped(stop),
                other => CircuitError::Model(other),
            })?;
        let bit_count = model.inputs.iter().try_fold(0usize, |total, sort| {
            work.charge(1)?;
            let width = match sort {
                Sort::Bool => 1,
                Sort::Int => WIDTH,
            };
            total
                .checked_add(width)
                .filter(|n| *n <= MAX_INPUT_BITS)
                .ok_or_else(|| limit("input bits", MAX_INPUT_BITS))
        })?;

        let mut builder = Builder::new(MAX_GATES, MAX_BUILD_STEPS, work)?;
        let mut input_bits = reserved(bit_count)?;
        let mut inputs = reserved(model.inputs.len())?;
        for sort in &model.inputs {
            work.charge(1)?;
            inputs.push(Bits::from_sort(*sort));
        }
        // Bit-major variable ordering: low bits of every input, then the next
        // bits. Bool contributes only bit zero. Arithmetic carries can then
        // be processed in bit order by an ordered BDD.
        for bit in 0..WIDTH {
            for (input, value) in inputs.iter_mut().enumerate() {
                work.charge(1)?;
                let slot = match value {
                    Bits::Int(bits) => &mut bits[bit],
                    Bits::Bool(gate) if bit == 0 => gate,
                    Bits::Bool(_) => continue,
                };
                *slot = builder.intern(Gate::Input(input_bits.len() as u32))?;
                input_bits.push(InputBit {
                    input: input as u32,
                    bit: bit as u8,
                });
            }
        }

        let mut values = reserved(model.nodes.len())?;
        // Model validation established all references and sorts before any
        // indexing here. Translation mismatches still return an error.
        let mut normalizer = normalize
            .then(|| Normalizer::new(model.nodes.len(), work))
            .transpose()?;
        for (id, node) in model.nodes.iter().enumerate() {
            work.charge(1)?;
            if let Some(normalizer) = &mut normalizer {
                let sort = validated
                    .sort(id as u32)
                    .ok_or(CircuitError::InvalidTranslation)?;
                if let Some(prior) = normalizer.observe(node, sort)? {
                    // A full modular polynomial match proves word equality
                    // independently of any search result or concrete input.
                    let Bits::Int(word) = values[prior] else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    values.push(Bits::Int(word));
                    continue;
                }
            }
            let bits = match *node {
                Node::Input { index } => inputs[index as usize],
                Node::Int(value) => Bits::int_constant(value),
                Node::Bool(value) => Bits::Bool(GateId::from(value)),
                Node::Unary { op, arg } => match (op, values[arg as usize]) {
                    (UnaryOp::Not, Bits::Bool(x)) => Bits::Bool(builder.not(x)?),
                    (UnaryOp::Neg, Bits::Int(x)) => Bits::Int(builder.neg(x)?),
                    _ => return Err(CircuitError::InvalidTranslation),
                },
                Node::Binary { op, lhs, rhs } => {
                    builder.binary(op, values[lhs as usize], values[rhs as usize], profile)?
                }
                Node::Select { condition, yes, no } => {
                    let Bits::Bool(c) = values[condition as usize] else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    builder.select(c, values[yes as usize], values[no as usize])?
                }
            };
            values.push(bits);
        }
        let disagreement = builder.different(
            values[model.actual as usize],
            values[model.expected as usize],
        )?;
        // Discard unused gates before certificate generation. Admission and
        // translation above still processed the entire model; all operations
        // are total, so removing gates outside the disagreement cone is safe.
        let (gates, disagreement) = builder.finish(disagreement)?;
        work.checkpoint()?;
        Ok(Self {
            input_bits,
            gates,
            disagreement,
        })
    }
}

struct Builder<'a> {
    work: &'a WorkControl<'a>,
    gates: Vec<Gate>,
    unique: HashMap<Gate, GateId>,
    gate_limit: usize,
    steps_left: usize,
    step_limit: usize,
}

impl<'a> Builder<'a> {
    fn new(
        gate_limit: usize,
        step_limit: usize,
        work: &'a WorkControl<'a>,
    ) -> Result<Self, CircuitError> {
        let mut builder = Self {
            work,
            gates: Vec::new(),
            unique: HashMap::new(),
            gate_limit,
            steps_left: step_limit,
            step_limit,
        };
        builder.intern(Gate::Const(false))?;
        builder.intern(Gate::Const(true))?;
        Ok(builder)
    }

    fn charge(&mut self) -> Result<(), CircuitError> {
        self.work.charge(1)?;
        self.steps_left = self
            .steps_left
            .checked_sub(1)
            .ok_or_else(|| limit("build steps", self.step_limit))?;
        Ok(())
    }

    fn intern(&mut self, gate: Gate) -> Result<GateId, CircuitError> {
        self.charge()?;
        if let Some(&id) = self.unique.get(&gate) {
            return Ok(id);
        }
        if self.gates.len() >= self.gate_limit {
            return Err(limit("gates", self.gate_limit));
        }
        let id = self.gates.len() as GateId;
        self.gates
            .try_reserve(1)
            .map_err(|_| CircuitError::Allocation)?;
        self.unique
            .try_reserve(1)
            .map_err(|_| CircuitError::Allocation)?;
        self.gates.push(gate);
        self.unique.insert(gate, id);
        Ok(id)
    }

    fn complements(&self, a: GateId, b: GateId) -> bool {
        self.gates[a as usize] == Gate::Not(b) || self.gates[b as usize] == Gate::Not(a)
    }

    fn not(&mut self, x: GateId) -> Result<GateId, CircuitError> {
        self.charge()?;
        match self.gates[x as usize] {
            Gate::Const(value) => Ok(GateId::from(!value)),
            Gate::Not(arg) => Ok(arg),
            _ => self.intern(Gate::Not(x)),
        }
    }

    fn and(&mut self, a: GateId, b: GateId) -> Result<GateId, CircuitError> {
        self.charge()?;
        if a == ZERO || b == ZERO || self.complements(a, b) {
            return Ok(ZERO);
        }
        if a == ONE || a == b {
            return Ok(b);
        }
        if b == ONE {
            return Ok(a);
        }
        self.intern(Gate::And(a.min(b), a.max(b)))
    }

    fn xor(&mut self, a: GateId, b: GateId) -> Result<GateId, CircuitError> {
        self.charge()?;
        if a == b {
            return Ok(ZERO);
        }
        if self.complements(a, b) {
            return Ok(ONE);
        }
        if a == ZERO {
            return Ok(b);
        }
        if b == ZERO {
            return Ok(a);
        }
        if a == ONE {
            return self.not(b);
        }
        if b == ONE {
            return self.not(a);
        }
        self.intern(Gate::Xor(a.min(b), a.max(b)))
    }

    fn or(&mut self, a: GateId, b: GateId) -> Result<GateId, CircuitError> {
        // De Morgan: a OR b = NOT(NOT a AND NOT b).
        let a = self.not(a)?;
        let b = self.not(b)?;
        let both = self.and(a, b)?;
        self.not(both)
    }

    fn mux(&mut self, c: GateId, yes: GateId, no: GateId) -> Result<GateId, CircuitError> {
        self.charge()?;
        if c == ONE || yes == no {
            return Ok(yes);
        }
        if c == ZERO {
            return Ok(no);
        }
        // The two arms are disjoint, so XOR equals OR. This also
        // reduces directly to AND/OR for constant Boolean arms.
        let on = self.and(c, yes)?;
        let neg = self.not(c)?;
        let off = self.and(neg, no)?;
        self.xor(on, off)
    }

    fn different(&mut self, a: Bits, b: Bits) -> Result<GateId, CircuitError> {
        match (a, b) {
            (Bits::Bool(a), Bits::Bool(b)) => self.xor(a, b),
            (Bits::Int(a), Bits::Int(b)) => {
                let mut different = ZERO;
                for (x, y) in a.into_iter().zip(b) {
                    let bit = self.xor(x, y)?;
                    different = self.or(different, bit)?;
                }
                Ok(different)
            }
            _ => Err(CircuitError::InvalidTranslation),
        }
    }

    fn select(&mut self, c: GateId, yes: Bits, no: Bits) -> Result<Bits, CircuitError> {
        match (yes, no) {
            (Bits::Bool(y), Bits::Bool(n)) => Ok(Bits::Bool(self.mux(c, y, n)?)),
            (Bits::Int(y), Bits::Int(n)) => {
                let mut result = [ZERO; WIDTH];
                for i in 0..WIDTH {
                    result[i] = self.mux(c, y[i], n[i])?;
                }
                Ok(Bits::Int(result))
            }
            _ => Err(CircuitError::InvalidTranslation),
        }
    }

    fn binary(
        &mut self,
        op: BinaryOp,
        a: Bits,
        b: Bits,
        profile: CircuitProfile,
    ) -> Result<Bits, CircuitError> {
        use BinaryOp::*;
        if matches!(op, Eq | NotEq) {
            let different = self.different(a, b)?;
            return Ok(Bits::Bool(if op == Eq {
                self.not(different)?
            } else {
                different
            }));
        }
        Ok(match (op, a, b) {
            (And, Bits::Bool(a), Bits::Bool(b)) => Bits::Bool(self.and(a, b)?),
            (Or, Bits::Bool(a), Bits::Bool(b)) => Bits::Bool(self.or(a, b)?),
            (Add, Bits::Int(a), Bits::Int(b)) => Bits::Int(self.add(a, b, ZERO)?),
            (Sub, Bits::Int(a), Bits::Int(b)) => Bits::Int(self.sub(a, b)?),
            (Mul, Bits::Int(a), Bits::Int(b)) => Bits::Int(self.mul(a, b, profile)?),
            (Lt, Bits::Int(a), Bits::Int(b)) => Bits::Bool(self.lt(a, b)?),
            (Gt, Bits::Int(a), Bits::Int(b)) => Bits::Bool(self.lt(b, a)?),
            (LtEq, Bits::Int(a), Bits::Int(b)) => {
                let lt = self.lt(b, a)?;
                Bits::Bool(self.not(lt)?)
            }
            (GtEq, Bits::Int(a), Bits::Int(b)) => {
                let lt = self.lt(a, b)?;
                Bits::Bool(self.not(lt)?)
            }
            _ => return Err(CircuitError::InvalidTranslation),
        })
    }

    /// Ripple carry addition; the final carry is discarded modulo 2^64.
    /// Generate and propagate-carried terms are mutually exclusive.
    fn add(&mut self, a: Word, b: Word, mut carry: GateId) -> Result<Word, CircuitError> {
        let mut result = [ZERO; WIDTH];
        for i in 0..WIDTH {
            let x = a[i];
            let y = b[i];
            let propagate = self.xor(x, y)?;
            result[i] = self.xor(propagate, carry)?;
            if i + 1 < WIDTH {
                let generate = self.and(x, y)?;
                let propagated = self.and(propagate, carry)?;
                carry = self.xor(generate, propagated)?;
            }
        }
        Ok(result)
    }

    fn sub(&mut self, a: Word, mut b: Word) -> Result<Word, CircuitError> {
        // a - b = a + (~b) + 1 in Z/(2^64). For constant b, calculate its
        // inverse directly so a - c shares exactly with a + (-c).
        if a == b {
            self.charge()?;
            return Ok([ZERO; WIDTH]);
        }
        if let Some(b) = constant(&b) {
            let Bits::Int(inverse) = Bits::int_constant(b.wrapping_neg()) else {
                return Err(CircuitError::InvalidTranslation);
            };
            return self.add(a, inverse, ZERO);
        }
        for bit in &mut b {
            *bit = self.not(*bit)?;
        }
        self.add(a, b, ONE)
    }

    fn neg(&mut self, a: Word) -> Result<Word, CircuitError> {
        self.sub([ZERO; WIDTH], a)
    }

    /// Schoolbook low-word multiplication. Row j represents (a AND b[j])
    /// shifted left by j; bits >= 64 cannot contribute to a low-word sum.
    fn mul(
        &mut self,
        mut a: Word,
        mut b: Word,
        profile: CircuitProfile,
    ) -> Result<Word, CircuitError> {
        self.charge()?;
        if profile == CircuitProfile::V3 {
            let other = if constant(&a) == Some(-3) {
                Some(b)
            } else if constant(&b) == Some(-3) {
                Some(a)
            } else {
                None
            };
            if let Some(word) = other {
                // In Z/(2^64), -3*x = x - 4*x. Shift the existing wires,
                // zero-fill the low two bits, and discard the high two.
                let mut shifted = [ZERO; WIDTH];
                shifted[2..].copy_from_slice(&word[..WIDTH - 2]);
                return self.sub(word, shifted);
            }
        }
        // Multiplication is commutative modulo 2^64. Choose a deterministic
        // sparse row operand to skip zero rows, with full IDs as a tiebreak.
        let key = |word: &Word| (word.iter().filter(|&&bit| bit != ZERO).count(), *word);
        if key(&a) < key(&b) {
            std::mem::swap(&mut a, &mut b);
        }
        let mut result = [ZERO; WIDTH];
        if constant(&b) == Some(-1) {
            return self.neg(a);
        }
        for j in 0..WIDTH {
            self.charge()?;
            if b[j] == ZERO {
                continue;
            }
            let mut row = [ZERO; WIDTH];
            for i in j..WIDTH {
                row[i] = self.and(a[i - j], b[j])?;
            }
            result = self.add(result, row, ZERO)?;
        }
        Ok(result)
    }

    /// Signed lexicographic comparison: flip just the sign bit, then compare
    /// the resulting unsigned words from least to most significant. At each
    /// bit an unequal pair overrides all less significant bits.
    fn lt(&mut self, a: Word, b: Word) -> Result<GateId, CircuitError> {
        let mut less = ZERO;
        for i in 0..WIDTH {
            let mut x = a[i];
            let mut y = b[i];
            if i + 1 == WIDTH {
                x = self.not(x)?;
                y = self.not(y)?;
            }
            let differs = self.xor(x, y)?;
            less = self.mux(differs, y, less)?;
        }
        Ok(less)
    }

    /// Mark and compact the backwards slice in linear, iterative passes.
    /// Keeping original relative order preserves topological references.
    fn finish(self, root: GateId) -> Result<(Vec<Gate>, GateId), CircuitError> {
        let Self {
            mut gates,
            unique,
            work,
            ..
        } = self;
        drop(unique);
        let mut live = reserved(gates.len())?;
        work.charge(gates.len())?;
        live.resize(gates.len(), false);
        live[root as usize] = true;
        for id in (0..gates.len()).rev() {
            work.charge(1)?;
            if !live[id] {
                continue;
            }
            match gates[id] {
                Gate::Const(_) | Gate::Input(_) => {}
                Gate::Not(x) => live[x as usize] = true,
                Gate::And(a, b) | Gate::Xor(a, b) => {
                    live[a as usize] = true;
                    live[b as usize] = true;
                }
            }
        }
        let mut remap = reserved(gates.len())?;
        work.charge(gates.len())?;
        remap.resize(gates.len(), 0);
        let mut next = 0;
        for id in 0..gates.len() {
            work.charge(1)?;
            if !live[id] {
                continue;
            }
            let new_id = |old: GateId| remap[old as usize];
            gates[next] = match gates[id] {
                Gate::Not(a) => Gate::Not(new_id(a)),
                Gate::And(a, b) => Gate::And(new_id(a), new_id(b)),
                Gate::Xor(a, b) => Gate::Xor(new_id(a), new_id(b)),
                gate => gate,
            };
            remap[id] = next as GateId;
            next += 1;
        }
        gates.truncate(next);
        Ok((gates, remap[root as usize]))
    }
}

// Internal constant IDs correspond to their bit values, before compaction.
fn constant(word: &Word) -> Option<i64> {
    let mut result = 0u64;
    for (i, &bit) in word.iter().enumerate() {
        if bit > ONE {
            return None;
        }
        result |= u64::from(bit) << i;
    }
    Some(result as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::Value;

    fn evaluate(circuit: &Circuit, inputs: &[Value]) -> bool {
        let mut values: Vec<bool> = Vec::new();
        for (i, gate) in circuit.gates.iter().enumerate() {
            let at = |id: GateId| {
                assert!((id as usize) < i, "gate reference must precede its use");
                values[id as usize]
            };
            let value = match *gate {
                Gate::Const(x) => x,
                Gate::Input(var) => {
                    let bit = circuit.input_bits[var as usize];
                    match inputs[bit.input as usize] {
                        Value::Bool(value) => {
                            assert_eq!(bit.bit, 0);
                            value
                        }
                        Value::Int(value) => (value as u64 >> bit.bit) & 1 == 1,
                    }
                }
                Gate::Not(x) => !at(x),
                Gate::And(a, b) => at(a) & at(b),
                Gate::Xor(a, b) => at(a) ^ at(b),
            };
            values.push(value);
        }
        values[circuit.disagreement as usize]
    }

    fn check(model: &Model, circuit: &Circuit, inputs: &[Value]) {
        let (actual, expected) = model.evaluate(inputs).unwrap();
        assert_eq!(
            evaluate(circuit, inputs),
            actual != expected,
            "{model:?} {inputs:?}"
        );
    }

    fn input(index: u32) -> Node {
        Node::Input { index }
    }

    fn binary_model(op: BinaryOp, sort: Sort) -> Model {
        use BinaryOp::*;
        let result = if matches!(op, Add | Sub | Mul) {
            Sort::Int
        } else {
            Sort::Bool
        };
        Model {
            inputs: vec![sort, sort, result],
            nodes: vec![
                input(0),
                input(1),
                Node::Binary { op, lhs: 0, rhs: 1 },
                input(2),
            ],
            actual: 2,
            expected: 3,
        }
    }

    #[test]
    fn boolean_truth_tables() {
        use BinaryOp::*;
        for op in [Eq, NotEq, And, Or] {
            let model = binary_model(op, Sort::Bool);
            let circuit = Circuit::build(&model).unwrap();
            for a in [false, true] {
                for b in [false, true] {
                    for expected in [false, true] {
                        check(
                            &model,
                            &circuit,
                            &[Value::Bool(a), Value::Bool(b), Value::Bool(expected)],
                        );
                    }
                }
            }
        }
        let model = Model {
            inputs: vec![Sort::Bool; 4],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 2,
                },
                Node::Select {
                    condition: 0,
                    yes: 1,
                    no: 3,
                },
                input(3),
            ],
            actual: 4,
            expected: 5,
        };
        let circuit = Circuit::build(&model).unwrap();
        for bits in 0..16 {
            let inputs: Vec<_> = (0..4).map(|i| Value::Bool(bits & (1 << i) != 0)).collect();
            check(&model, &circuit, &inputs);
        }
    }

    fn integer_pairs() -> Vec<(i64, i64)> {
        let boundary = [
            i64::MIN,
            i64::MIN + 1,
            -1,
            0,
            1,
            i64::MAX - 1,
            i64::MAX,
            0x5555_5555_5555_5555,
            0xaaaa_aaaa_aaaa_aaaau64 as i64,
        ];
        let mut result = Vec::new();
        for a in boundary {
            for b in boundary {
                result.push((a, b));
            }
        }
        for shift in 0..64 {
            let bit = 1u64 << shift;
            result.push((bit as i64, (bit - 1) as i64));
            result.push(((bit - 1) as i64, 1));
        }
        let mut state = 0x42a1_779c_abcd_1234u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as i64
        };
        for _ in 0..64 {
            result.push((next(), next()));
        }
        // Every pair of signed four-bit values, interpreted at full width.
        for a in -8..8 {
            for b in -8..8 {
                result.push((a, b));
            }
        }
        result
    }

    #[test]
    fn integer_operators_match_independent_model_evaluation() {
        use BinaryOp::*;
        for op in [Add, Sub, Mul, Eq, NotEq, Lt, Gt, LtEq, GtEq] {
            let model = binary_model(op, Sort::Int);
            let circuit = Circuit::build(&model).unwrap();
            for (a, b) in integer_pairs() {
                // Ask the independent evaluator for the concrete output, then
                // check agreeing and deliberately disagreeing expectations.
                let placeholder = if matches!(op, Add | Sub | Mul) {
                    Value::Int(0)
                } else {
                    Value::Bool(false)
                };
                let (actual, _) = model
                    .evaluate(&[Value::Int(a), Value::Int(b), placeholder])
                    .unwrap();
                let wrong = match actual {
                    Value::Int(x) => Value::Int(x ^ (1i64 << ((a as u64 ^ b as u64) % 64))),
                    Value::Bool(x) => Value::Bool(!x),
                };
                for expected in [actual, wrong] {
                    check(&model, &circuit, &[Value::Int(a), Value::Int(b), expected]);
                }
            }
        }
    }

    #[test]
    fn negative_three_word_translation_matches_wrapping_arithmetic() {
        for constant in [i64::MIN, -3, -1, 0, 1, 2, 4, i64::MAX] {
            for commuted in [false, true] {
                let (lhs, rhs) = if commuted { (1, 0) } else { (0, 1) };
                let model = Model {
                    inputs: vec![Sort::Int, Sort::Int],
                    nodes: vec![
                        input(0),
                        Node::Int(constant),
                        Node::Binary {
                            op: BinaryOp::Mul,
                            lhs,
                            rhs,
                        },
                        input(1),
                    ],
                    actual: 2,
                    expected: 3,
                };
                let legacy = Circuit::build_for_profile(&model, CircuitProfile::V2).unwrap();
                let current = Circuit::build_for_profile(&model, CircuitProfile::V3).unwrap();
                if constant != -3 {
                    assert_eq!(legacy, current);
                } else {
                    assert!(current.gates.len() < legacy.gates.len());
                }
                for (x, _) in integer_pairs() {
                    let product = x.wrapping_mul(constant);
                    if constant == -3 {
                        assert_eq!(product, x.wrapping_sub(x.wrapping_shl(2)));
                    }
                    for expected in [product, product ^ 1] {
                        let values = [Value::Int(x), Value::Int(expected)];
                        assert_eq!(
                            model.evaluate(&values).unwrap(),
                            (Value::Int(product), Value::Int(expected))
                        );
                        assert_eq!(evaluate(&legacy, &values), product != expected);
                        assert_eq!(evaluate(&current, &values), product != expected);
                    }
                }
            }
        }
        let model = binary_model(BinaryOp::Mul, Sort::Int);
        assert_eq!(
            Circuit::build_for_profile(&model, CircuitProfile::V2).unwrap(),
            Circuit::build_for_profile(&model, CircuitProfile::V3).unwrap()
        );
    }

    #[test]
    fn mixed_select_negation_and_constant_arithmetic() {
        let model = Model {
            inputs: vec![Sort::Int, Sort::Bool, Sort::Int, Sort::Int],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                Node::Unary {
                    op: UnaryOp::Neg,
                    arg: 0,
                },
                Node::Int(i64::MIN),
                Node::Binary {
                    op: BinaryOp::Mul,
                    lhs: 2,
                    rhs: 4,
                },
                Node::Select {
                    condition: 1,
                    yes: 3,
                    no: 5,
                },
                input(3),
            ],
            actual: 6,
            expected: 7,
        };
        let circuit = Circuit::build(&model).unwrap();
        assert_eq!(
            &circuit.input_bits[..7],
            &[
                InputBit { input: 0, bit: 0 },
                InputBit { input: 1, bit: 0 },
                InputBit { input: 2, bit: 0 },
                InputBit { input: 3, bit: 0 },
                InputBit { input: 0, bit: 1 },
                InputBit { input: 2, bit: 1 },
                InputBit { input: 3, bit: 1 },
            ]
        );
        for (a, b) in integer_pairs() {
            for c in [false, true] {
                let (actual, _) = model
                    .evaluate(&[Value::Int(a), Value::Bool(c), Value::Int(b), Value::Int(0)])
                    .unwrap();
                let Value::Int(actual) = actual else {
                    unreachable!()
                };
                for expected in [actual, actual.wrapping_add(1)] {
                    check(
                        &model,
                        &circuit,
                        &[
                            Value::Int(a),
                            Value::Bool(c),
                            Value::Int(b),
                            Value::Int(expected),
                        ],
                    );
                }
            }
        }
    }

    #[test]
    fn exact_structural_identities_and_reproducibility() {
        for op in [BinaryOp::Add, BinaryOp::Mul, BinaryOp::Eq, BinaryOp::NotEq] {
            let model = Model {
                inputs: vec![Sort::Int, Sort::Int],
                nodes: vec![
                    input(0),
                    input(1),
                    Node::Binary { op, lhs: 0, rhs: 1 },
                    Node::Binary { op, lhs: 1, rhs: 0 },
                ],
                actual: 2,
                expected: 3,
            };
            let circuit = Circuit::build(&model).unwrap();
            assert_eq!(circuit.gates, vec![Gate::Const(false)]);
            assert_eq!(circuit, Circuit::build(&model).unwrap());
        }
        let model = Model {
            inputs: vec![Sort::Int],
            nodes: vec![
                input(0),
                Node::Int(1),
                Node::Int(-1),
                Node::Binary {
                    op: BinaryOp::Sub,
                    lhs: 0,
                    rhs: 1,
                },
                Node::Binary {
                    op: BinaryOp::Add,
                    lhs: 0,
                    rhs: 2,
                },
            ],
            actual: 3,
            expected: 4,
        };
        assert_eq!(
            Circuit::build(&model).unwrap().gates,
            vec![Gate::Const(false)]
        );
        let model = binary_model(BinaryOp::Add, Sort::Int);
        assert_eq!(
            Circuit::build(&model).unwrap(),
            Circuit::build(&model).unwrap()
        );
    }

    fn bin(op: BinaryOp, lhs: u32, rhs: u32) -> Node {
        Node::Binary { op, lhs, rhs }
    }

    fn neg(arg: u32) -> Node {
        Node::Unary {
            op: UnaryOp::Neg,
            arg,
        }
    }

    #[test]
    fn modular_polynomials_share_distributive_associative_and_commutative_words() {
        use BinaryOp::*;
        // x*(y+z) = z*x + y*x, using a second positional input node for x.
        let distributive = Model {
            inputs: vec![Sort::Int; 3],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                bin(Add, 1, 2),
                bin(Mul, 0, 3),
                input(0),
                bin(Mul, 2, 5),
                bin(Mul, 1, 5),
                bin(Add, 6, 7),
            ],
            actual: 4,
            expected: 8,
        };
        // (x+y)+z = x+(z+y).
        let associative = Model {
            inputs: vec![Sort::Int; 3],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                bin(Add, 0, 1),
                bin(Add, 3, 2),
                bin(Add, 2, 1),
                bin(Add, 0, 5),
            ],
            actual: 4,
            expected: 6,
        };
        // (x*y)*z = x*(z*y), changing both grouping and factor order.
        let multiplicative = Model {
            inputs: vec![Sort::Int; 3],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                bin(Mul, 0, 1),
                bin(Mul, 3, 2),
                bin(Mul, 2, 1),
                bin(Mul, 0, 5),
            ],
            actual: 4,
            expected: 6,
        };
        for model in [distributive, associative, multiplicative] {
            let circuit = Circuit::build(&model).unwrap();
            assert_eq!(circuit.gates, vec![Gate::Const(false)]);
            assert_eq!(circuit, Circuit::build(&model).unwrap());
            let crate::scalar_decision::Decision::Equivalent(cert) =
                crate::scalar_decision::decide(&model).unwrap()
            else {
                panic!("normalized identity was not proved");
            };
            crate::scalar_certificate::check(&model, &cert).unwrap();
            crate::scalar_independent::check(&model, &cert).unwrap();
            let plain = Circuit::build_with_normalization(
                &model,
                false,
                CircuitProfile::V3,
                &WorkControl::cli(),
            )
            .unwrap();
            assert_ne!(plain.gates, circuit.gates);
            for (a, b) in integer_pairs().into_iter().step_by(13) {
                let inputs = [Value::Int(a), Value::Int(b), Value::Int(a.wrapping_add(b))];
                check(&model, &circuit, &inputs);
                check(&model, &plain, &inputs);
            }
        }
    }

    #[test]
    fn modular_coefficients_wrap_and_zero_terms_disappear() {
        use BinaryOp::*;
        // x*MIN + x*MIN = 0 because the coefficient is 2^64.
        // Also MIN * -1 = MIN and -(-x) = x at every bit pattern.
        let base = vec![
            input(0),
            Node::Int(0),
            Node::Int(i64::MIN),
            Node::Int(-1),
            bin(Mul, 0, 2),
            bin(Add, 4, 4),
            bin(Mul, 2, 3),
            neg(0),
            neg(7),
            bin(Add, 0, 2),
            bin(Sub, 9, 2),
            bin(Mul, 4, 2),
        ];
        for (actual, expected) in [(5, 1), (6, 2), (8, 0), (10, 0), (11, 1)] {
            let model = Model {
                inputs: vec![Sort::Int],
                nodes: base.clone(),
                actual,
                expected,
            };
            let circuit = Circuit::build(&model).unwrap();
            assert_eq!(circuit.gates, vec![Gate::Const(false)]);
            for (a, _) in integer_pairs().into_iter().step_by(11) {
                check(&model, &circuit, &[Value::Int(a)]);
            }
        }
    }

    #[test]
    fn polynomial_reuse_does_not_cancel_nonunits_or_assume_signed_order() {
        use BinaryOp::*;
        // (2*x == 2*y) is not (x == y): 2 has a nontrivial kernel.
        let model = Model {
            inputs: vec![Sort::Int; 2],
            nodes: vec![
                input(0),
                input(1),
                Node::Int(2),
                bin(Mul, 0, 2),
                bin(Mul, 1, 2),
                bin(Eq, 3, 4),
                bin(Eq, 0, 1),
            ],
            actual: 5,
            expected: 6,
        };
        let circuit = Circuit::build(&model).unwrap();
        let witness = [Value::Int(0), Value::Int(i64::MIN)];
        assert!(evaluate(&circuit, &witness));
        check(&model, &circuit, &witness);
        let false_cert = crate::scalar_certificate::Certificate {
            nodes: vec![],
            gate_roots: vec![crate::scalar_certificate::FALSE],
        };
        assert!(crate::scalar_certificate::check(&model, &false_cert).is_err());
        assert!(crate::scalar_independent::check(&model, &false_cert).is_err());
        // Adding one to both sides does not preserve signed comparison.
        let model = Model {
            inputs: vec![Sort::Int; 2],
            nodes: vec![
                input(0),
                input(1),
                Node::Int(1),
                bin(Add, 0, 2),
                bin(Add, 1, 2),
                bin(Lt, 3, 4),
                bin(Lt, 0, 1),
            ],
            actual: 5,
            expected: 6,
        };
        let circuit = Circuit::build(&model).unwrap();
        let witness = [Value::Int(i64::MAX), Value::Int(0)];
        assert!(evaluate(&circuit, &witness));
        check(&model, &circuit, &witness);
    }

    #[test]
    fn opaque_integer_atoms_are_distinct_but_reusable_by_node() {
        use BinaryOp::*;
        let nodes = vec![
            input(0),
            input(1),
            input(2),
            Node::Select {
                condition: 0,
                yes: 1,
                no: 2,
            },
            Node::Select {
                condition: 0,
                yes: 2,
                no: 1,
            },
            Node::Int(1),
            bin(Add, 3, 5),
            bin(Sub, 6, 5),
            bin(Add, 4, 5),
        ];
        let mut model = Model {
            inputs: vec![Sort::Bool, Sort::Int, Sort::Int],
            nodes,
            actual: 7,
            expected: 3,
        };
        assert_eq!(
            Circuit::build(&model).unwrap().gates,
            vec![Gate::Const(false)]
        );
        model.actual = 6;
        model.expected = 8;
        let circuit = Circuit::build(&model).unwrap();
        let witness = [Value::Bool(true), Value::Int(7), Value::Int(11)];
        assert!(evaluate(&circuit, &witness));
        check(&model, &circuit, &witness);
    }

    #[test]
    fn generated_polynomial_circuits_match_plain_translation_and_model() {
        use BinaryOp::*;
        let mut state = 0xd2b7_4a61_918f_2857u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for iteration in 0..16 {
            // (x+c)*k - y = k*x + k*c - y, with arbitrary wrapping
            // literals. Mutate some outputs to require real disagreement.
            let c = next() as i64;
            let k = next() as i64;
            let model = Model {
                inputs: vec![Sort::Int; 2],
                nodes: vec![
                    input(0),
                    input(1),
                    Node::Int(c),
                    Node::Int(k),
                    bin(Add, 0, 2),
                    bin(Mul, 4, 3),
                    bin(Sub, 5, 1),
                    bin(Mul, 3, 0),
                    bin(Mul, 3, 2),
                    bin(Add, 7, 8),
                    bin(Sub, 9, 1),
                    neg(10),
                    Node::Int(1),
                    bin(Add, 10, 12),
                ],
                actual: 6,
                expected: match iteration % 3 {
                    0 => 10,
                    1 => 11,
                    _ => 13,
                },
            };
            let circuit = Circuit::build(&model).unwrap();
            let plain = Circuit::build_with_normalization(
                &model,
                false,
                CircuitProfile::V3,
                &WorkControl::cli(),
            )
            .unwrap();
            if iteration % 3 == 0 {
                assert_eq!(circuit.gates, vec![Gate::Const(false)]);
            }
            for _ in 0..16 {
                let inputs = [Value::Int(next() as i64), Value::Int(next() as i64)];
                check(&model, &circuit, &inputs);
                check(&model, &plain, &inputs);
            }
        }
    }

    #[test]
    fn normalization_degree_limit_uses_plain_bitblast() {
        use BinaryOp::*;
        // Opaque selects have formal degree one even when their actual words
        // are small constants. This exercises the degree ceiling without an
        // enormous multiplication circuit. Both high-degree descendants must
        // still be translated by the existing bitblaster.
        let mut nodes = vec![
            input(0),
            Node::Bool(true),
            Node::Int(2),
            Node::Int(3),
            Node::Select {
                condition: 1,
                yes: 2,
                no: 3,
            },
        ];
        let mut last = 0;
        for _ in 0..9 {
            nodes.push(bin(Mul, last, 4));
            last = nodes.len() as u32 - 1;
        }
        nodes.push(Node::Int(512));
        let factor = nodes.len() as u32 - 1;
        nodes.push(bin(Mul, 0, factor));
        let model = Model {
            inputs: vec![Sort::Int],
            actual: last,
            expected: nodes.len() as u32 - 1,
            nodes,
        };
        let circuit = Circuit::build(&model).unwrap();
        let plain = Circuit::build_with_normalization(
            &model,
            false,
            CircuitProfile::V3,
            &WorkControl::cli(),
        )
        .unwrap();
        assert_eq!(circuit, plain);
        for (a, _) in integer_pairs().into_iter().step_by(11) {
            check(&model, &circuit, &[Value::Int(a)]);
        }
    }

    #[test]
    fn fails_closed_on_malformed_models_and_budget_exhaustion() {
        let mut model = binary_model(BinaryOp::Add, Sort::Int);
        model.nodes[0] = input(99);
        assert!(matches!(
            Circuit::build(&model),
            Err(CircuitError::Model(_))
        ));
        model.nodes[0] = input(0);
        model.inputs.resize(MAX_INPUT_BITS / WIDTH + 1, Sort::Int);
        assert_eq!(
            Circuit::build(&model),
            Err(limit("input bits", MAX_INPUT_BITS))
        );

        assert!(matches!(
            Builder::new(1, 100, &WorkControl::cli()),
            Err(CircuitError::LimitExceeded {
                resource: "gates",
                limit: 1
            })
        ));
        let work = WorkControl::cli();
        let mut builder = Builder::new(3, 100, &work).unwrap();
        let x = builder.intern(Gate::Input(0)).unwrap();
        assert_eq!(builder.intern(Gate::Input(0)), Ok(x));
        assert_eq!(builder.not(x), Err(limit("gates", 3)));
        let mut builder = Builder::new(100, 3, &work).unwrap();
        assert_eq!(builder.and(ZERO, ZERO), Ok(ZERO));
        assert_eq!(builder.and(ZERO, ZERO), Err(limit("build steps", 3)));
    }
}
