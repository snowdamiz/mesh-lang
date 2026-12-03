//! Model-level positive proof checkpoint for guarded adjacent Int division.
//!
//! The model-level checkpoint supplies positive evidence only. Ordinary
//! native dispatch and the separate adjacent replay artifact additionally
//! require checked source authority; the original model is never replaced
//! by the derived obligation.

use crate::scalar::{
    BinaryOp, DivisionOp, Model, ModelError, Node, NodeId, Sort, UnaryOp, MAX_INPUTS, MAX_NODES,
};
use crate::scalar_certificate::{self, Certificate, CertificateError};
use crate::scalar_circuit::{CircuitMode, MAX_BUILD_STEPS, MAX_INPUT_BITS};
use crate::scalar_decision::{self, Decision, DecisionError};
use crate::scalar_independent::{self, IndependentError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

pub const CHECKPOINT_FORMAT: &str = "mesh-scalar-adjacent-divmod-checkpoint";
pub const CHECKPOINT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    // Exact original DAG positions, not new inputs or assumed facts.
    pub numerator: NodeId,
    pub divisor: NodeId,
    pub predecessor: NodeId,
    pub quotient: NodeId,
    pub remainder: NodeId,
    pub predecessor_quotient: NodeId,
    pub actual_guard: NodeId,
    pub expected_guard: NodeId,
    pub active_when: bool,
    pub actual_active: NodeId,
    pub expected_active: NodeId,
    pub actual_inactive: NodeId,
    pub expected_inactive: NodeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    format: String,
    version: u32,
    original_model_digest: String,
    plan: Plan,
    certificate: Certificate,
}

impl Evidence {
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn original_model_digest(&self) -> &str {
        &self.original_model_digest
    }
    pub fn certificate(&self) -> &Certificate {
        &self.certificate
    }
}

#[derive(Debug)]
pub enum Error {
    Model(ModelError),
    Ineligible(&'static str),
    Limit(&'static str),
    Allocation,
    Identity,
    Unverified,
    Decision(DecisionError),
    Certificate(CertificateError),
    Independent(IndependentError),
    Wire(serde_json::Error),
    NonCanonical,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "original/derived scalar model: {e}"),
            Self::Ineligible(why) => write!(f, "adjacent divmod checkpoint ineligible: {why}"),
            Self::Limit(resource) => {
                write!(f, "adjacent divmod checkpoint {resource} limit exceeded")
            }
            Self::Allocation => write!(f, "adjacent divmod checkpoint allocation failed"),
            Self::Identity => write!(
                f,
                "adjacent divmod checkpoint original model or plan mismatch"
            ),
            Self::Unverified => write!(f, "adjacent divmod checkpoint obligation did not verify"),
            Self::Decision(e) => write!(f, "adjacent divmod checkpoint decision: {e}"),
            Self::Certificate(e) => write!(f, "adjacent divmod checkpoint certificate: {e}"),
            Self::Independent(e) => write!(f, "adjacent divmod checkpoint independent check: {e}"),
            Self::Wire(e) => write!(f, "adjacent divmod checkpoint JSON: {e}"),
            Self::NonCanonical => write!(f, "noncanonical adjacent divmod checkpoint"),
        }
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;

struct Fuel(usize);
impl Fuel {
    fn charge(&mut self, amount: usize) -> Result<()> {
        self.0 = self
            .0
            .checked_sub(amount)
            .ok_or(Error::Limit("build steps"))?;
        Ok(())
    }
}

fn reserved<T>(len: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| Error::Allocation)?;
    Ok(v)
}

// Topological remapping preserves structure, not algebraic equivalence.
fn remap(node: &Node, ids: &[NodeId]) -> Node {
    let at = |id: NodeId| ids[id as usize];
    match *node {
        Node::Input { index } => Node::Input { index },
        Node::Int(value) => Node::Int(value),
        Node::Bool(value) => Node::Bool(value),
        Node::Unary { op, arg } => Node::Unary { op, arg: at(arg) },
        Node::Binary { op, lhs, rhs } => Node::Binary {
            op,
            lhs: at(lhs),
            rhs: at(rhs),
        },
        Node::Division { op, lhs, rhs } => Node::Division {
            op,
            lhs: at(lhs),
            rhs: at(rhs),
        },
        Node::Select { condition, yes, no } => Node::Select {
            condition: at(condition),
            yes: at(yes),
            no: at(no),
        },
    }
}

struct Canonical {
    ids: Vec<NodeId>,
    nodes: Vec<Node>,
    reps: Vec<NodeId>,
    partial: Vec<bool>,
}

impl Canonical {
    fn build(model: &Model, fuel: &mut Fuel) -> Result<Self> {
        let count = model.nodes.len();
        let mut this = Self {
            ids: reserved(count)?,
            nodes: reserved(count)?,
            reps: reserved(count)?,
            partial: reserved(count)?,
        };
        let mut unique = HashMap::<Node, NodeId>::new();
        unique.try_reserve(count).map_err(|_| Error::Allocation)?;
        for (id, node) in model.nodes.iter().enumerate() {
            fuel.charge(1)?;
            let node = remap(node, &this.ids);
            if let Some(&prior) = unique.get(&node) {
                this.ids.push(prior);
                continue;
            }
            let canonical = this.nodes.len() as NodeId;
            let partial = |id: NodeId| this.partial[id as usize];
            let has_division = match node {
                Node::Division { .. } => true,
                Node::Unary { arg, .. } => partial(arg),
                Node::Binary { lhs, rhs, .. } => partial(lhs) || partial(rhs),
                Node::Select { condition, yes, no } => {
                    partial(condition) || partial(yes) || partial(no)
                }
                _ => false,
            };
            unique.insert(node.clone(), canonical);
            this.nodes.push(node);
            this.reps.push(id as NodeId);
            this.partial.push(has_division);
            this.ids.push(canonical);
        }
        Ok(this)
    }
    fn id(&self, original: NodeId) -> NodeId {
        self.ids[original as usize]
    }
    fn is_partial(&self, original: NodeId) -> bool {
        self.partial[self.id(original) as usize]
    }
}

fn plan(model: &Model, c: &Canonical, fuel: &mut Fuel) -> Result<Plan> {
    let select = |id: NodeId| match model.nodes[id as usize] {
        Node::Select { condition, yes, no } => Ok((condition, yes, no)),
        _ => Err(Error::Ineligible("both roots must be selects")),
    };
    let (ag, ay, an) = select(model.actual)?;
    let (eg, ey, en) = select(model.expected)?;
    if c.is_partial(ag) || c.is_partial(eg) || c.id(ag) != c.id(eg) {
        return Err(Error::Ineligible(
            "guards must be the same total expression",
        ));
    }
    let yes_partial = c.is_partial(ay) || c.is_partial(ey);
    let no_partial = c.is_partial(an) || c.is_partial(en);
    let (active_when, aa, ea, ai, ei) = match (yes_partial, no_partial) {
        (true, false) => (true, ay, ey, an, en),
        (false, true) => (false, an, en, ay, ey),
        _ => {
            return Err(Error::Ineligible(
                "exactly one side of the common guard may contain divisions",
            ))
        }
    };

    let mut divisions = reserved(3)?;
    for (id, node) in c.nodes.iter().enumerate() {
        fuel.charge(1)?;
        if matches!(node, Node::Division { .. }) {
            if divisions.len() == 3 {
                return Err(Error::Ineligible(
                    "unexpected fourth distinct division term",
                ));
            }
            divisions.push(id as NodeId);
        }
    }
    if divisions.len() != 3 {
        return Err(Error::Ineligible(
            "requires quotient, remainder and predecessor quotient",
        ));
    }
    let mut remainder = None;
    for &id in &divisions {
        if let Node::Division {
            op: DivisionOp::Remainder,
            lhs,
            rhs,
        } = c.nodes[id as usize]
        {
            if remainder.is_some() {
                return Err(Error::Ineligible("multiple distinct remainder terms"));
            }
            remainder = Some((id, lhs, rhs));
        }
    }
    let (rem, n, d) = remainder.ok_or(Error::Ineligible("missing remainder"))?;
    if c.partial[n as usize] || c.partial[d as usize] {
        return Err(Error::Ineligible("numerator and divisor must be total"));
    }
    let quotient = divisions
        .iter()
        .copied()
        .find(|&id| {
            c.nodes[id as usize]
                == Node::Division {
                    op: DivisionOp::Quotient,
                    lhs: n,
                    rhs: d,
                }
        })
        .ok_or(Error::Ineligible(
            "missing quotient with exact remainder operands",
        ))?;
    let previous = divisions
        .iter()
        .copied()
        .find(|&id| id != rem && id != quotient)
        .ok_or(Error::Ineligible("missing predecessor quotient"))?;
    let predecessor = match c.nodes[previous as usize] {
        Node::Division {
            op: DivisionOp::Quotient,
            lhs,
            rhs,
        } if rhs == d => lhs,
        _ => {
            return Err(Error::Ineligible(
                "predecessor quotient must use the exact same divisor",
            ))
        }
    };
    match c.nodes[predecessor as usize] {
        Node::Binary {
            op: BinaryOp::Sub,
            lhs,
            rhs,
        } if lhs == n && c.nodes[rhs as usize] == Node::Int(1) => {}
        _ => {
            return Err(Error::Ineligible(
                "predecessor must be exact numerator minus literal one",
            ))
        }
    }

    let rem_original = c.reps[rem as usize];
    let previous_original = c.reps[previous as usize];
    let Node::Division {
        lhs: numerator,
        rhs: divisor,
        ..
    } = model.nodes[rem_original as usize]
    else {
        return Err(Error::Identity);
    };
    let Node::Division {
        lhs: predecessor, ..
    } = model.nodes[previous_original as usize]
    else {
        return Err(Error::Identity);
    };
    Ok(Plan {
        numerator,
        divisor,
        predecessor,
        quotient: c.reps[quotient as usize],
        remainder: rem_original,
        predecessor_quotient: previous_original,
        actual_guard: ag,
        expected_guard: eg,
        active_when,
        actual_active: aa,
        expected_active: ea,
        actual_inactive: ai,
        expected_inactive: ei,
    })
}

struct TotalBuilder {
    nodes: Vec<Node>,
    unique: HashMap<Node, NodeId>,
    max_nodes: usize,
    fuel: Fuel,
}
impl TotalBuilder {
    fn node(&mut self, node: Node) -> Result<NodeId> {
        self.fuel.charge(1)?;
        if let Some(&id) = self.unique.get(&node) {
            return Ok(id);
        }
        if self.nodes.len() >= self.max_nodes {
            return Err(Error::Limit("aggregate model nodes"));
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.try_reserve(1).map_err(|_| Error::Allocation)?;
        self.unique.try_reserve(1).map_err(|_| Error::Allocation)?;
        self.unique.insert(node.clone(), id);
        self.nodes.push(node);
        Ok(id)
    }
    fn bin(&mut self, op: BinaryOp, lhs: NodeId, rhs: NodeId) -> Result<NodeId> {
        self.node(Node::Binary { op, lhs, rhs })
    }
    fn not(&mut self, arg: NodeId) -> Result<NodeId> {
        self.node(Node::Unary {
            op: UnaryOp::Not,
            arg,
        })
    }
    fn choose(&mut self, condition: NodeId, yes: NodeId, no: NodeId) -> Result<NodeId> {
        self.node(Node::Select { condition, yes, no })
    }
}

// Retain the separate roots only in tests. Item-level cfg keeps this
// parseable by the diagnostics witness/emitter scanner; production retains
// a zero-sized unit rather than any additional proof state.
#[cfg(test)]
type RetainedViolations = [NodeId; 6];
#[cfg(not(test))]
type RetainedViolations = ();

struct Derived {
    digest: String,
    plan: Plan,
    model: Model,
    build_steps: usize,
    // These separate roots are combined by an OR into one checked certificate.
    // Keeping them explicit lets tests detect omitted obligations.
    #[cfg_attr(not(test), allow(dead_code))]
    violations: RetainedViolations,
}

fn derive_with_fuel(original: &Model, mut fuel: Fuel) -> Result<Derived> {
    use BinaryOp::*;
    // Bound validation and digest work before allocating auxiliary tables.
    let original_size = original.inputs.len().saturating_add(original.nodes.len());
    fuel.charge(original_size)?;
    original.validate().map_err(Error::Model)?;
    // digest() validates again, encodes the bounded canonical nodes, and
    // hashes their fixed-width encoding.
    fuel.charge(original_size)?;
    fuel.charge(original_size)?;
    fuel.charge(original_size)?;
    let digest = original.digest().map_err(Error::Model)?;
    let canonical = Canonical::build(original, &mut fuel)?;
    let plan = plan(original, &canonical, &mut fuel)?;
    let input_count = original.inputs.len() + 3;
    if input_count > MAX_INPUTS {
        return Err(Error::Limit("aggregate inputs"));
    }
    fuel.charge(input_count)?;
    let mut inputs = reserved(input_count)?;
    inputs.extend_from_slice(&original.inputs);
    // The arbitrary predecessor value is used only for unrewritten
    // definedness. Quotient/remainder are shared exact structural terms.
    inputs.extend([Sort::Int, Sort::Int, Sort::Int]);
    fuel.charge(input_count)?;
    let input_bits: usize = inputs
        .iter()
        .map(|s| if *s == Sort::Int { 64 } else { 1 })
        .sum();
    if input_bits > MAX_INPUT_BITS {
        return Err(Error::Limit("aggregate input bits"));
    }
    let mut b = TotalBuilder {
        nodes: Vec::new(),
        unique: HashMap::new(),
        max_nodes: MAX_NODES - original.nodes.len(),
        fuel,
    };
    let mut input_nodes = reserved(inputs.len())?;
    for index in 0..inputs.len() {
        input_nodes.push(b.node(Node::Input {
            index: index as u32,
        })?);
    }
    let ninputs = original.inputs.len();
    let q = input_nodes[ninputs];
    let r = input_nodes[ninputs + 1];
    let arbitrary_previous = input_nodes[ninputs + 2];
    let zero = b.node(Node::Int(0))?;
    let one = b.node(Node::Int(1))?;
    let truth = b.node(Node::Bool(true))?;
    let falsity = b.node(Node::Bool(false))?;
    let exact = b.bin(Eq, r, zero)?;
    let q_minus_one = b.bin(Sub, q, one)?;
    // The only new arithmetic theorem:
    // for signed n>0,d>0, q=n/d and r=n%d satisfy n=q*d+r, 0<=r<d.
    // If r>0, n-1=q*d+(r-1). Otherwise q>=1 and
    // n-1=(q-1)*d+(d-1). Uniqueness of quotient/remainder implies
    // (n-1)/d is q or q-1 respectively. Both machine subtractions
    // are in range when this theorem is used.
    // The premise below is checked, not assumed by the derived model.
    let rewritten_previous = b.choose(exact, q_minus_one, q)?;

    let mut old = reserved(original.nodes.len())?;
    let mut rewritten = reserved(original.nodes.len())?;
    let mut defined = reserved(original.nodes.len())?;
    let q_key = canonical.id(plan.quotient);
    let r_key = canonical.id(plan.remainder);
    let prev_key = canonical.id(plan.predecessor_quotient);
    for (index, source) in original.nodes.iter().enumerate() {
        b.fuel.charge(1)?;
        let key = canonical.id(index as NodeId);
        let (old_value, new_value) = match *source {
            Node::Input { index } => (input_nodes[index as usize], input_nodes[index as usize]),
            Node::Division { .. } if key == q_key => (q, q),
            Node::Division { .. } if key == r_key => (r, r),
            Node::Division { .. } if key == prev_key => (arbitrary_previous, rewritten_previous),
            Node::Division { .. } => return Err(Error::Identity),
            _ => (
                b.node(remap(source, &old))?,
                b.node(remap(source, &rewritten))?,
            ),
        };
        // Absolutely no use of the predecessor rewrite for definedness.
        // Proving totality under all arbitrary division values is stronger
        // than proving it for the concrete quotient/remainder alone.
        let valid = if !canonical.is_partial(index as NodeId) {
            truth
        } else {
            match *source {
                Node::Unary { arg, .. } => defined[arg as usize],
                Node::Binary { lhs, rhs, .. } => {
                    b.bin(And, defined[lhs as usize], defined[rhs as usize])?
                }
                Node::Division { lhs, rhs, .. } => {
                    let operands = b.bin(And, defined[lhs as usize], defined[rhs as usize])?;
                    let nonzero = b.bin(NotEq, old[rhs as usize], zero)?;
                    b.bin(And, operands, nonzero)?
                }
                Node::Select { condition, yes, no } => {
                    let arm = b.choose(
                        old[condition as usize],
                        defined[yes as usize],
                        defined[no as usize],
                    )?;
                    b.bin(And, defined[condition as usize], arm)?
                }
                _ => return Err(Error::Identity),
            }
        };
        old.push(old_value);
        rewritten.push(new_value);
        defined.push(valid);
    }

    let actual_undefined = b.not(defined[original.actual as usize])?;
    let expected_undefined = b.not(defined[original.expected as usize])?;
    let actual_guard = old[plan.actual_guard as usize];
    let expected_guard = old[plan.expected_guard as usize];
    let guard_difference = b.bin(NotEq, actual_guard, expected_guard)?;
    let active = if plan.active_when {
        actual_guard
    } else {
        b.not(actual_guard)?
    };
    let inactive = b.not(active)?;

    let n = old[plan.numerator as usize];
    let d = old[plan.divisor as usize];
    let pred = old[plan.predecessor as usize];
    let n_positive = b.bin(Gt, n, zero)?;
    let d_positive = b.bin(Gt, d, zero)?;
    let pred_nonnegative = b.bin(GtEq, pred, zero)?;
    let pred_less = b.bin(Lt, pred, n)?;
    let positive = b.bin(And, n_positive, d_positive)?;
    let no_wrap = b.bin(And, pred_nonnegative, pred_less)?;
    let premises = b.bin(And, positive, no_wrap)?;
    let premise_failure = b.not(premises)?;
    let premise_violation = b.bin(And, active, premise_failure)?;

    let inactive_difference = b.bin(
        NotEq,
        old[plan.actual_inactive as usize],
        old[plan.expected_inactive as usize],
    )?;
    let inactive_violation = b.bin(And, inactive, inactive_difference)?;
    let active_difference = b.bin(
        NotEq,
        rewritten[plan.actual_active as usize],
        rewritten[plan.expected_active as usize],
    )?;
    let active_violation = b.bin(And, active, active_difference)?;

    // Each separately derived violation is false for ALL original inputs
    // and arbitrary symbolic values iff their disjunction is false. The
    // single BDD certificate spends one aggregate search/replay budget.
    let violations = [
        actual_undefined,
        expected_undefined,
        guard_difference,
        premise_violation,
        inactive_violation,
        active_violation,
    ];
    let mut violation = falsity;
    for term in violations {
        violation = b.bin(Or, violation, term)?;
    }
    let model = Model {
        inputs,
        nodes: b.nodes,
        actual: violation,
        expected: falsity,
    };
    b.fuel.charge(model.inputs.len() + model.nodes.len())?;
    model.validate().map_err(Error::Model)?;
    #[cfg(not(test))]
    let violations = ();
    Ok(Derived {
        digest,
        plan,
        model,
        build_steps: b.fuel.0,
        violations,
    })
}

/// Structural dispatch only, not a proof or a decision. Nonmatching shapes
/// stay on their existing direct scalar route. Resource/validation failures
/// are errors, not permission to spend a second search budget.
pub fn eligible(original: &Model) -> Result<bool> {
    let mut fuel = Fuel(MAX_BUILD_STEPS);
    fuel.charge(original.inputs.len().saturating_add(original.nodes.len()))?;
    original.validate().map_err(Error::Model)?;
    let canonical = Canonical::build(original, &mut fuel)?;
    match plan(original, &canonical, &mut fuel) {
        Ok(_) => Ok(true),
        Err(Error::Ineligible(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

fn derive(original: &Model) -> Result<Derived> {
    derive_with_fuel(original, Fuel(MAX_BUILD_STEPS))
}

pub fn prove(original: &Model) -> Result<Evidence> {
    let derived = derive(original)?;
    let decision = scalar_decision::decide_with_fuel(&derived.model, derived.build_steps)
        .map_err(Error::Decision)?;
    let Decision::Equivalent(certificate) = decision else {
        // A witness in a stronger abstract obligation need not be a witness
        // against the original machine program. Never publish it as one.
        return Err(Error::Unverified);
    };
    Ok(Evidence {
        format: CHECKPOINT_FORMAT.into(),
        version: CHECKPOINT_VERSION,
        original_model_digest: derived.digest,
        plan: derived.plan,
        certificate,
    })
}

fn reconstruct(original: &Model, evidence: &Evidence) -> Result<Derived> {
    if evidence.format != CHECKPOINT_FORMAT || evidence.version != CHECKPOINT_VERSION {
        return Err(Error::Identity);
    }
    let derived = derive(original)?;
    if derived.digest != evidence.original_model_digest || derived.plan != evidence.plan {
        return Err(Error::Identity);
    }
    Ok(derived)
}

pub fn check(original: &Model, evidence: &Evidence) -> Result<()> {
    let derived = reconstruct(original, evidence)?;
    scalar_certificate::check_mode_with_fuel(
        &derived.model,
        &evidence.certificate,
        CircuitMode::Legacy,
        derived.build_steps,
    )
    .map_err(Error::Certificate)
}

pub fn check_independent(original: &Model, evidence: &Evidence) -> Result<()> {
    let derived = reconstruct(original, evidence)?;
    scalar_independent::check_mode_with_fuel(
        &derived.model,
        &evidence.certificate,
        CircuitMode::Legacy,
        derived.build_steps,
    )
    .map_err(Error::Independent)
}

/// Checkpoint bytes are not a mesh-native replay artifact. The caller must
/// supply the exact original model independently.
pub fn encode(original: &Model, evidence: &Evidence) -> Result<Vec<u8>> {
    check(original, evidence)?;
    let bytes = serde_json::to_vec(evidence).map_err(Error::Wire)?;
    if bytes.len() > crate::replay::MAX_ARTIFACT_BYTES {
        return Err(Error::Limit("checkpoint bytes"));
    }
    Ok(bytes)
}

pub fn decode(original: &Model, bytes: &[u8]) -> Result<Evidence> {
    if bytes.len() > crate::replay::MAX_ARTIFACT_BYTES {
        return Err(Error::Limit("checkpoint bytes"));
    }
    let evidence: Evidence = serde_json::from_slice(bytes).map_err(Error::Wire)?;
    if serde_json::to_vec(&evidence).map_err(Error::Wire)? != bytes {
        return Err(Error::NonCanonical);
    }
    check(original, &evidence)?;
    Ok(evidence)
}

#[cfg(test)]
mod tests;
