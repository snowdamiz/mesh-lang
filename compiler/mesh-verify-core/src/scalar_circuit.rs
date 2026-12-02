//! Deterministic, bounded bit-blasting of validated scalar models.
//!
//! Words are little-endian vectors of Boolean gates. The only assertion is
//! that either result is undefined or the two results differ; no constraint
//! is placed on input variables.
//! Gate IDs are topological positions, not hashes or BDD node IDs.

use crate::scalar::{BinaryOp, DivisionOp, Model, ModelError, Node, Sort, UnaryOp};
use std::collections::HashMap;
use std::fmt;

#[path = "scalar_polynomial.rs"]
mod scalar_polynomial;
use scalar_polynomial::Normalizer;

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

/// Circuit identity is part of scalar evidence, not model semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitMode {
    Legacy,
    Factored,
}

#[derive(Clone, Copy)]
enum BuildMode {
    Exact(CircuitMode),
    PreferFactored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CircuitError {
    Model(ModelError),
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Allocation,
    InvalidTranslation,
    IneligibleFactoring,
}

impl fmt::Display for CircuitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(error) => write!(f, "invalid scalar model: {error}"),
            Self::LimitExceeded { resource, limit } => {
                write!(f, "scalar circuit {resource} limit exceeded ({limit})")
            }
            Self::Allocation => write!(f, "scalar circuit allocation failed"),
            Self::InvalidTranslation => write!(f, "inconsistent scalar circuit translation"),
            Self::IneligibleFactoring => {
                write!(f, "model is not a total common-terminal-pair result choice")
            }
        }
    }
}

impl std::error::Error for CircuitError {}

// Internal IDs before compaction; public gate IDs need not retain these.
const ZERO: GateId = 0;
const ONE: GateId = 1;
const WIDTH: usize = 64;
type Word = [GateId; WIDTH];

#[derive(Clone, Copy, PartialEq, Eq)]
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
        Self::build_with_normalization(model, true)
    }

    pub fn build_mode(model: &Model, mode: CircuitMode) -> Result<Self, CircuitError> {
        Self::build_mode_with_fuel(model, mode, MAX_BUILD_STEPS)
    }

    // A checked derivation can spend part of the existing construction
    // allowance before building its single aggregate scalar obligation.
    pub(crate) fn build_mode_with_fuel(
        model: &Model,
        mode: CircuitMode,
        steps: usize,
    ) -> Result<Self, CircuitError> {
        if steps > MAX_BUILD_STEPS {
            return Err(limit("build steps", MAX_BUILD_STEPS));
        }
        Self::build_internal(model, true, BuildMode::Exact(mode), steps).map(|(_, circuit)| circuit)
    }

    /// Select one circuit before BDD search, without retrying on exhaustion.
    /// This is only for direct automatic scalar result laws.
    pub(crate) fn build_result(model: &Model) -> Result<(CircuitMode, Self), CircuitError> {
        Self::build_internal(model, true, BuildMode::PreferFactored, MAX_BUILD_STEPS)
    }

    fn build_with_normalization(model: &Model, normalize: bool) -> Result<Self, CircuitError> {
        Self::build_internal(
            model,
            normalize,
            BuildMode::Exact(CircuitMode::Legacy),
            MAX_BUILD_STEPS,
        )
        .map(|(_, circuit)| circuit)
    }

    fn build_internal(
        model: &Model,
        normalize: bool,
        mode: BuildMode,
        build_steps: usize,
    ) -> Result<(CircuitMode, Self), CircuitError> {
        let validated = model.validate().map_err(CircuitError::Model)?;
        let bit_count = model.inputs.iter().try_fold(0usize, |total, sort| {
            let width = match sort {
                Sort::Bool => 1,
                Sort::Int => WIDTH,
            };
            total
                .checked_add(width)
                .filter(|n| *n <= MAX_INPUT_BITS)
                .ok_or_else(|| limit("input bits", MAX_INPUT_BITS))
        })?;

        let mut builder = Builder::new(MAX_GATES, build_steps)?;
        let mut input_bits = reserved(bit_count)?;
        let mut inputs = reserved(model.inputs.len())?;
        inputs.extend(model.inputs.iter().copied().map(Bits::from_sort));
        // Bit-major variable ordering: low bits of every input, then the next
        // bits. Bool contributes only bit zero. Arithmetic carries can then
        // be processed in bit order by an ordered BDD.
        for bit in 0..WIDTH {
            for (input, value) in inputs.iter_mut().enumerate() {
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
        let partial = model.has_division();
        let mut defined = reserved(if partial { model.nodes.len() } else { 0 })?;
        // Polynomial identities may erase strict operands. Keep the existing
        // normalizer unchanged for total models; partial models are translated
        // directly, with validity in a separate circuit.
        let mut normalizer = (normalize && !partial)
            .then(|| Normalizer::new(model.nodes.len()))
            .transpose()?;
        for (id, node) in model.nodes.iter().enumerate() {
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
                    builder.binary(op, values[lhs as usize], values[rhs as usize])?
                }
                Node::Division { op, lhs, rhs } => {
                    let (Bits::Int(a), Bits::Int(b)) = (values[lhs as usize], values[rhs as usize])
                    else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    Bits::Int(builder.division(op, a, b)?)
                }
                Node::Select { condition, yes, no } => {
                    let Bits::Bool(c) = values[condition as usize] else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    builder.select(c, values[yes as usize], values[no as usize])?
                }
            };
            if partial {
                let valid = match *node {
                    Node::Input { .. } | Node::Int(_) | Node::Bool(_) => ONE,
                    Node::Unary { arg, .. } => defined[arg as usize],
                    Node::Binary { lhs, rhs, .. } => {
                        builder.and(defined[lhs as usize], defined[rhs as usize])?
                    }
                    Node::Division { lhs, rhs, .. } => {
                        let operands = builder.and(defined[lhs as usize], defined[rhs as usize])?;
                        let nonzero =
                            builder.different(values[rhs as usize], Bits::Int([ZERO; WIDTH]))?;
                        builder.and(operands, nonzero)?
                    }
                    Node::Select { condition, yes, no } => {
                        let Bits::Bool(c) = values[condition as usize] else {
                            return Err(CircuitError::InvalidTranslation);
                        };
                        let arm = builder.mux(c, defined[yes as usize], defined[no as usize])?;
                        builder.and(defined[condition as usize], arm)?
                    }
                };
                defined.push(valid);
            }
            values.push(bits);
        }
        let factored = if !partial && !matches!(mode, BuildMode::Exact(CircuitMode::Legacy)) {
            builder.factored_disagreement(model, &values)?
        } else {
            None
        };
        let (selected_mode, mut disagreement) = match factored {
            Some(root) => (CircuitMode::Factored, root),
            None if matches!(mode, BuildMode::Exact(CircuitMode::Factored)) => {
                return Err(CircuitError::IneligibleFactoring);
            }
            None => (
                CircuitMode::Legacy,
                builder.different(
                    values[model.actual as usize],
                    values[model.expected as usize],
                )?,
            ),
        };
        if partial {
            let both_defined = builder.and(
                defined[model.actual as usize],
                defined[model.expected as usize],
            )?;
            let undefined = builder.not(both_defined)?;
            disagreement = builder.or(undefined, disagreement)?;
        }
        // Slice only after including both roots' definedness in disagreement.
        // In particular, equality or a constant result cannot hide a panic.
        let (gates, disagreement) = builder.finish(disagreement)?;
        Ok((
            selected_mode,
            Self {
                input_bits,
                gates,
                disagreement,
            },
        ))
    }
}

struct Builder {
    gates: Vec<Gate>,
    unique: HashMap<Gate, GateId>,
    gate_limit: usize,
    steps_left: usize,
    step_limit: usize,
}

impl Builder {
    fn new(gate_limit: usize, step_limit: usize) -> Result<Self, CircuitError> {
        let mut builder = Self {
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

    /// For two total Select DAGs with the same two terminal words, replace
    /// the result muxes by (p XOR q) AND different(leaves). The predicates
    /// are built from the original conditions; no assumptions are supplied
    /// by search or evidence. Equal terminal *values* on some inputs are
    /// significant: omitting the second conjunct could falsely reject a law.
    ///
    /// Backwards marking and forwards memoization are iterative. Each pass
    /// visits each model position once and spends construction fuel, even
    /// on shared subtrees or an ineligible pair.
    fn factored_disagreement(
        &mut self,
        model: &Model,
        values: &[Bits],
    ) -> Result<Option<GateId>, CircuitError> {
        if !matches!(model.nodes[model.actual as usize], Node::Select { .. })
            || !matches!(model.nodes[model.expected as usize], Node::Select { .. })
        {
            return Ok(None);
        }

        let mut live = reserved(model.nodes.len())?;
        live.resize(model.nodes.len(), false);
        live[model.actual as usize] = true;
        live[model.expected as usize] = true;
        let mut first = None;
        let mut second = None;
        for (id, node) in model.nodes.iter().enumerate().rev() {
            self.charge()?;
            if !live[id] {
                continue;
            }
            match *node {
                Node::Select { yes, no, .. } => {
                    live[yes as usize] = true;
                    live[no as usize] = true;
                }
                _ => {
                    let terminal = values[id];
                    if first.is_none() {
                        first = Some(terminal);
                    } else if first != Some(terminal) && second != Some(terminal) {
                        if second.is_some() {
                            return Ok(None);
                        }
                        second = Some(terminal);
                    }
                }
            }
        }
        let (Some(first), Some(second)) = (first, second) else {
            return Ok(None);
        };

        // Check both roots have the common pair before constructing any
        // additional predicates. A select's condition is not a result arm.
        let mut outcomes = reserved(model.nodes.len())?;
        outcomes.resize(model.nodes.len(), 0u8);
        for (id, node) in model.nodes.iter().enumerate() {
            self.charge()?;
            if live[id] {
                outcomes[id] = match *node {
                    Node::Select { yes, no, .. } => outcomes[yes as usize] | outcomes[no as usize],
                    _ if values[id] == first => 1,
                    _ if values[id] == second => 2,
                    _ => return Err(CircuitError::InvalidTranslation),
                };
            }
        }
        if outcomes[model.actual as usize] != 3 || outcomes[model.expected as usize] != 3 {
            return Ok(None);
        }

        let mut predicates = reserved(model.nodes.len())?;
        predicates.resize(model.nodes.len(), ZERO);
        for (id, node) in model.nodes.iter().enumerate() {
            self.charge()?;
            if !live[id] {
                continue;
            }
            predicates[id] = match outcomes[id] {
                1 => ZERO,
                2 => ONE,
                3 => {
                    let Node::Select { condition, yes, no } = *node else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    let Bits::Bool(condition) = values[condition as usize] else {
                        return Err(CircuitError::InvalidTranslation);
                    };
                    let yes = predicates[yes as usize];
                    let no = predicates[no as usize];
                    // Constant arms arise frequently in nested choices.
                    // Express them directly as conjunctions/disjunctions.
                    match (yes, no) {
                        (ONE, _) => self.or(condition, no)?,
                        (_, ZERO) => self.and(condition, yes)?,
                        (ZERO, _) => {
                            let other = self.not(condition)?;
                            self.and(other, no)?
                        }
                        (_, ONE) => {
                            let other = self.not(condition)?;
                            self.or(other, yes)?
                        }
                        _ => self.mux(condition, yes, no)?,
                    }
                }
                _ => return Err(CircuitError::InvalidTranslation),
            };
        }
        let flags_differ = self.xor(
            predicates[model.actual as usize],
            predicates[model.expected as usize],
        )?;
        let terminals_differ = self.different(first, second)?;
        Ok(Some(self.and(flags_differ, terminals_differ)?))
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

    fn binary(&mut self, op: BinaryOp, a: Bits, b: Bits) -> Result<Bits, CircuitError> {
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
            (Mul, Bits::Int(a), Bits::Int(b)) => Bits::Int(self.mul(a, b)?),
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
    fn mul(&mut self, mut a: Word, mut b: Word) -> Result<Word, CircuitError> {
        self.charge()?;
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

    /// Signed div/rem using unsigned magnitudes and restoring division. The
    /// magnitude of MIN is 2^63; the unsigned remainder before each shift is
    /// less than the (nonzero) divisor, hence the next shift fits in 64 bits.
    /// Negating the quotient in the low word implements MIN / -1 wrapping.
    /// Values at zero divisors are immaterial: definedness rejects them.
    fn division(&mut self, op: DivisionOp, a: Word, b: Word) -> Result<Word, CircuitError> {
        if a == [ZERO; WIDTH] {
            return Ok([ZERO; WIDTH]);
        }
        if a == b {
            return Ok(match op {
                DivisionOp::Quotient => {
                    let mut one = [ZERO; WIDTH];
                    one[0] = ONE;
                    one
                }
                DivisionOp::Remainder => [ZERO; WIDTH],
            });
        }
        if let Some(divisor) = constant(&b) {
            match (op, divisor) {
                (_, 0) | (DivisionOp::Remainder, 1 | -1) => return Ok([ZERO; WIDTH]),
                (DivisionOp::Quotient, 1) => return Ok(a),
                (DivisionOp::Quotient, -1) => return self.neg(a),
                _ => {}
            }
        }
        let a_sign = a[WIDTH - 1];
        let b_sign = b[WIDTH - 1];
        let a_neg = self.neg(a)?;
        let b_neg = self.neg(b)?;
        let Bits::Int(numerator) = self.select(a_sign, Bits::Int(a_neg), Bits::Int(a))? else {
            return Err(CircuitError::InvalidTranslation);
        };
        let Bits::Int(divisor) = self.select(b_sign, Bits::Int(b_neg), Bits::Int(b))? else {
            return Err(CircuitError::InvalidTranslation);
        };
        let mut remainder = [ZERO; WIDTH];
        let mut quotient = [ZERO; WIDTH];
        for i in (0..WIDTH).rev() {
            remainder.copy_within(..WIDTH - 1, 1);
            remainder[0] = numerator[i];
            // Unsigned comparison via the signed comparator's sign transform.
            let mut x = remainder;
            let mut y = divisor;
            x[WIDTH - 1] = self.not(x[WIDTH - 1])?;
            y[WIDTH - 1] = self.not(y[WIDTH - 1])?;
            let less = self.lt(x, y)?;
            let fits = self.not(less)?;
            quotient[i] = fits;
            let difference = self.sub(remainder, divisor)?;
            let Bits::Int(next) = self.select(fits, Bits::Int(difference), Bits::Int(remainder))?
            else {
                return Err(CircuitError::InvalidTranslation);
            };
            remainder = next;
        }
        let (magnitude, sign) = match op {
            DivisionOp::Quotient => (quotient, self.xor(a_sign, b_sign)?),
            DivisionOp::Remainder => (remainder, a_sign),
        };
        let negated = self.neg(magnitude)?;
        let Bits::Int(result) = self.select(sign, Bits::Int(negated), Bits::Int(magnitude))? else {
            return Err(CircuitError::InvalidTranslation);
        };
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
            mut gates, unique, ..
        } = self;
        drop(unique);
        let mut live = reserved(gates.len())?;
        live.resize(gates.len(), false);
        live[root as usize] = true;
        for id in (0..gates.len()).rev() {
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
        remap.resize(gates.len(), 0);
        let mut next = 0;
        for id in 0..gates.len() {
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

    fn nested_choice_model() -> Model {
        // actual = if p then x else if q then y else x
        // expected = if !p && q then y else x
        Model {
            inputs: vec![Sort::Bool, Sort::Bool, Sort::Int, Sort::Int],
            nodes: vec![
                input(0),
                input(1),
                input(2),
                input(3),
                Node::Select {
                    condition: 1,
                    yes: 3,
                    no: 2,
                },
                Node::Select {
                    condition: 0,
                    yes: 2,
                    no: 4,
                },
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 0,
                },
                bin(BinaryOp::And, 6, 1),
                Node::Select {
                    condition: 7,
                    yes: 3,
                    no: 2,
                },
            ],
            actual: 5,
            expected: 8,
        }
    }

    #[test]
    fn exact_factored_disagreement_matches_original_values() {
        let mut model = nested_choice_model();
        let oracle_expected = model.expected;
        for expected in [
            Node::Select {
                condition: 7,
                yes: 3,
                no: 2,
            },
            Node::Select {
                condition: 7,
                yes: 2,
                no: 3,
            },
            Node::Select {
                condition: 1,
                yes: 3,
                no: 2,
            },
        ] {
            model.nodes[oracle_expected as usize] = expected;
            let (mode, circuit) = Circuit::build_result(&model).unwrap();
            assert_eq!(mode, CircuitMode::Factored);
            assert_eq!(circuit, Circuit::build_mode(&model, mode).unwrap());
            let legacy = Circuit::build(&model).unwrap();
            for p in [false, true] {
                for q in [false, true] {
                    for x in [i64::MIN, -1, 0, 1, i64::MAX] {
                        for y in [i64::MIN, -1, 0, 1, i64::MAX] {
                            let args =
                                [Value::Bool(p), Value::Bool(q), Value::Int(x), Value::Int(y)];
                            check(&model, &circuit, &args);
                            assert_eq!(evaluate(&legacy, &args), evaluate(&circuit, &args));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn factoring_requires_both_total_trees_to_have_the_common_pair() {
        let mut model = nested_choice_model();
        // One root has a singleton terminal set; a third terminal; a
        // non-select result; even an unreachable partial node.
        for extra in [
            Node::Select {
                condition: 0,
                yes: 2,
                no: 2,
            },
            Node::Select {
                condition: 0,
                yes: 2,
                no: 9,
            },
            Node::Int(0),
        ] {
            let mut changed = model.clone();
            changed.nodes.push(Node::Int(0));
            changed.nodes.push(extra);
            changed.expected = 10;
            assert_eq!(
                Circuit::build_mode(&changed, CircuitMode::Factored),
                Err(CircuitError::IneligibleFactoring)
            );
            let (mode, circuit) = Circuit::build_result(&changed).unwrap();
            assert_eq!(mode, CircuitMode::Legacy);
            assert_eq!(circuit, Circuit::build(&changed).unwrap());
        }
        model.nodes.push(Node::Division {
            op: DivisionOp::Quotient,
            lhs: 2,
            rhs: 3,
        });
        assert_eq!(
            Circuit::build_mode(&model, CircuitMode::Factored),
            Err(CircuitError::IneligibleFactoring)
        );
        let (mode, circuit) = Circuit::build_result(&model).unwrap();
        assert_eq!(mode, CircuitMode::Legacy);
        assert_eq!(circuit, Circuit::build(&model).unwrap());
        // Admission still checks even a malformed unreachable node.
        model.nodes.push(Node::Select {
            condition: 0,
            yes: 2,
            no: 99,
        });
        assert!(matches!(
            Circuit::build_mode(&model, CircuitMode::Factored),
            Err(CircuitError::Model(_))
        ));
    }

    #[test]
    fn identical_terminal_words_and_boolean_choices() {
        let mut model = nested_choice_model();
        // x+0 normalizes to the same exact word as x; a singleton outcome
        // must not manufacture a pair by counting distinct node IDs.
        model.nodes.push(Node::Int(0));
        model.nodes.push(bin(BinaryOp::Add, 2, 9));
        model.nodes.push(Node::Select {
            condition: 0,
            yes: 2,
            no: 10,
        });
        model.nodes.push(Node::Select {
            condition: 1,
            yes: 10,
            no: 2,
        });
        model.actual = 11;
        model.expected = 12;
        let (mode, circuit) = Circuit::build_result(&model).unwrap();
        assert_eq!(mode, CircuitMode::Legacy);
        assert_eq!(circuit, Circuit::build(&model).unwrap());

        let model = Model {
            inputs: vec![Sort::Bool; 3],
            nodes: vec![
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
            ],
            actual: 3,
            expected: 4,
        };
        let circuit = Circuit::build_mode(&model, CircuitMode::Factored).unwrap();
        for p in [false, true] {
            for x in [false, true] {
                for y in [false, true] {
                    check(
                        &model,
                        &circuit,
                        &[Value::Bool(p), Value::Bool(x), Value::Bool(y)],
                    );
                }
            }
        }
    }

    #[test]
    fn shared_choice_nodes_are_memoized_and_factoring_spends_construction_fuel() {
        // Traversing paths through this diamond chain would be exponential.
        let mut model = nested_choice_model();
        for _ in 0..20_000 {
            let prior = model.actual;
            model.actual = model.nodes.len() as u32;
            model.nodes.push(Node::Select {
                condition: 0,
                yes: prior,
                no: prior,
            });
        }
        model.validate().unwrap();
        let (mode, circuit) = Circuit::build_result(&model).unwrap();
        assert_eq!(mode, CircuitMode::Factored);
        assert!(!evaluate(
            &circuit,
            &[
                Value::Bool(true),
                Value::Bool(false),
                Value::Int(1),
                Value::Int(2)
            ]
        ));

        // The new traversal itself is bounded by the existing build budget.
        // Supply valid internal words for terminals and conditions; select
        // values are not used to compute choice predicates.
        let mut builder = Builder::new(100, 20).unwrap();
        let mut values = vec![Bits::int_constant(0); model.nodes.len()];
        values[0] = Bits::Bool(ONE);
        values[1] = Bits::Bool(ZERO);
        values[2] = Bits::int_constant(1);
        values[3] = Bits::int_constant(2);
        values[6] = Bits::Bool(ZERO);
        values[7] = Bits::Bool(ZERO);
        assert_eq!(
            builder.factored_disagreement(&model, &values),
            Err(CircuitError::LimitExceeded {
                resource: "build steps",
                limit: 20
            })
        );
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
    fn signed_division_and_remainder_match_widened_oracle() {
        use crate::scalar::ModelError;
        for op in [DivisionOp::Quotient, DivisionOp::Remainder] {
            let model = Model {
                inputs: vec![Sort::Int; 3],
                nodes: vec![
                    input(0),
                    input(1),
                    input(2),
                    Node::Division { op, lhs: 0, rhs: 1 },
                ],
                actual: 3,
                expected: 2,
            };
            let circuit = Circuit::build(&model).unwrap();
            for (x, y) in integer_pairs() {
                if y == 0 {
                    let args = [Value::Int(x), Value::Int(y), Value::Int(0)];
                    assert!(matches!(
                        model.evaluate(&args),
                        Err(ModelError::UndefinedDivision { node: 3 })
                    ));
                    assert!(evaluate(&circuit, &args));
                    continue;
                }
                let result = match op {
                    DivisionOp::Quotient => (x as i128 / y as i128) as i64,
                    DivisionOp::Remainder => (x as i128 % y as i128) as i64,
                };
                let args = [Value::Int(x), Value::Int(y), Value::Int(result)];
                assert_eq!(
                    model.evaluate(&args).unwrap(),
                    (Value::Int(result), Value::Int(result))
                );
                assert!(!evaluate(&circuit, &args), "{op:?} {x} {y}");
                let wrong = [args[0], args[1], Value::Int(result.wrapping_add(1))];
                assert!(evaluate(&circuit, &wrong), "{op:?} {x} {y}");
            }
        }
    }

    #[test]
    fn select_definedness_is_lazy_but_operands_are_strict() {
        let mut model = Model {
            inputs: vec![Sort::Bool, Sort::Int],
            nodes: vec![
                input(0),
                input(1),
                Node::Int(0),
                Node::Division {
                    op: DivisionOp::Quotient,
                    lhs: 1,
                    rhs: 2,
                },
                Node::Select {
                    condition: 0,
                    yes: 3,
                    no: 2,
                },
                Node::Binary {
                    op: BinaryOp::Sub,
                    lhs: 3,
                    rhs: 3,
                },
                Node::Binary {
                    op: BinaryOp::Eq,
                    lhs: 3,
                    rhs: 3,
                },
                Node::Select {
                    condition: 6,
                    yes: 2,
                    no: 2,
                },
            ],
            actual: 4,
            expected: 2,
        };
        let dead = [Value::Bool(false), Value::Int(i64::MIN)];
        let live = [Value::Bool(true), Value::Int(i64::MIN)];
        let circuit = Circuit::build(&model).unwrap();
        assert_eq!(
            model.evaluate(&dead).unwrap(),
            (Value::Int(0), Value::Int(0))
        );
        assert!(!evaluate(&circuit, &dead));
        assert!(model.evaluate(&live).is_err());
        assert!(evaluate(&circuit, &live));

        for root in [3, 5, 7] {
            for (actual, expected) in [(root, 2), (2, root), (root, root)] {
                model.actual = actual;
                model.expected = expected;
                let circuit = Circuit::build(&model).unwrap();
                assert!(model.evaluate(&dead).is_err(), "{actual} {expected}");
                assert!(evaluate(&circuit, &dead), "{actual} {expected}");
            }
        }
    }

    #[test]
    fn bind_round_up_exact_scalar_model_and_bounded_decision() {
        use crate::scalar_decision::{decide, Decision, DecisionError};
        use BinaryOp::*;
        use DivisionOp::*;
        // Exact actual and expected expression trees from the Bind round_up
        // law (including the original guard and quotient/remainder law).
        let model = Model {
            inputs: vec![Sort::Int, Sort::Int],
            nodes: vec![
                input(0),
                input(1),
                Node::Int(0),
                Node::Int(1),
                bin(LtEq, 0, 2),
                bin(LtEq, 1, 2),
                bin(Or, 4, 5),
                bin(Sub, 0, 3),
                Node::Division {
                    op: Quotient,
                    lhs: 7,
                    rhs: 1,
                },
                bin(Add, 3, 8),
                Node::Select {
                    condition: 6,
                    yes: 2,
                    no: 9,
                },
                Node::Division {
                    op: Remainder,
                    lhs: 0,
                    rhs: 1,
                },
                bin(Eq, 11, 2),
                Node::Division {
                    op: Quotient,
                    lhs: 0,
                    rhs: 1,
                },
                bin(Add, 13, 3),
                Node::Select {
                    condition: 12,
                    yes: 13,
                    no: 14,
                },
                Node::Select {
                    condition: 6,
                    yes: 2,
                    no: 15,
                },
            ],
            actual: 10,
            expected: 16,
        };
        let circuit = Circuit::build(&model).unwrap();
        for (value, unit) in
            integer_pairs()
                .into_iter()
                .chain([(1, 1000), (1001, 1000), (1000, 1000)])
        {
            let result = if value <= 0 || unit <= 0 {
                0
            } else {
                ((value as i128 + unit as i128 - 1) / unit as i128) as i64
            };
            let args = [Value::Int(value), Value::Int(unit)];
            assert_eq!(
                model.evaluate(&args).unwrap(),
                (Value::Int(result), Value::Int(result))
            );
            assert!(!evaluate(&circuit, &args));
        }
        // This is not a qualification based on samples. A limit refusal is
        // acceptable until a subsequent checker stage solves the real law.
        match decide(&model) {
            Ok(Decision::Equivalent(cert)) => {
                crate::scalar_independent::check(&model, &cert).unwrap();
                eprintln!("round_up: independently checked equivalence");
            }
            Err(error @ DecisionError::LimitExceeded { .. }) => {
                eprintln!("round_up: {error}");
            }
            other => panic!("unexpected round_up decision: {other:?}"),
        }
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
            let plain = Circuit::build_with_normalization(&model, false).unwrap();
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
            let plain = Circuit::build_with_normalization(&model, false).unwrap();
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
        let plain = Circuit::build_with_normalization(&model, false).unwrap();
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
            Builder::new(1, 100),
            Err(CircuitError::LimitExceeded {
                resource: "gates",
                limit: 1
            })
        ));
        let mut builder = Builder::new(3, 100).unwrap();
        let x = builder.intern(Gate::Input(0)).unwrap();
        assert_eq!(builder.intern(Gate::Input(0)), Ok(x));
        assert_eq!(builder.not(x), Err(limit("gates", 3)));
        let mut builder = Builder::new(100, 3).unwrap();
        assert_eq!(builder.and(ZERO, ZERO), Ok(ZERO));
        assert_eq!(builder.and(ZERO, ZERO), Err(limit("build steps", 3)));
    }
}
