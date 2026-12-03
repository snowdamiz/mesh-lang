//! Experimental second checker for the ordinary proof AST. No calls to the
//! primary checker, its conversion helpers, or its checked environment.
//! See docs/native-verification/proof-independent-verdict.md.

use crate::ground_literal::{GroundStringEquality, StringLiteral};
use crate::proof::{
    Declaration, DeclarationId, Evidence, Limits, Proposition, Sort, Term, MAX_DEPTH,
};
use crate::scalar::{BinaryOp, UnaryOp};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IndependentProofError {
    InvalidLimits,
    InternalInvariant,
    StepLimit,
    DepthLimit,
    DuplicateDeclaration(DeclarationId),
    UnknownDeclaration(DeclarationId),
    WrongDeclarationKind(DeclarationId),
    UnboundVariable(u32),
    UnboundAssumption(u32),
    TypeMismatch,
    InvalidGroundString,
    RuleMismatch,
    GoalMismatch,
    InDeclaration {
        id: DeclarationId,
        cause: Box<IndependentProofError>,
    },
}

impl std::fmt::Display for IndependentProofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for IndependentProofError {}

use IndependentProofError as Error;
type Result<T> = std::result::Result<T, Error>;

/// Verify the entire ordered declaration sequence from an empty environment.
/// No partially checked facts are returned on failure.
pub fn check_declarations(decls: &[Declaration], limits: Limits) -> Result<()> {
    if limits.depth > MAX_DEPTH {
        return Err(Error::InvalidLimits);
    }
    let mut verifier = Verifier {
        fuel: limits.steps,
        max_depth: limits.depth,
        terms: Vec::new(),
        props: Vec::new(),
        ground_strings: Vec::new(),
        string_literals: Vec::new(),
        globals: BTreeMap::new(),
        variables: Vec::new(),
        assumptions: Vec::new(),
    };
    for d in decls {
        let id = match d {
            Declaration::Definition { id, .. } | Declaration::Theorem { id, .. } => *id,
        };
        verifier
            .declaration(id, d)
            .map_err(|cause| Error::InDeclaration {
                id,
                cause: Box::new(cause),
            })?;
    }
    Ok(())
}

// Flat arena handles for semantic nodes. Every binder has its own unique
// variable handle. Neither binder weakening nor renumbering is needed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct T(usize);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct P(usize);

#[derive(Clone, Copy)]
enum Value {
    Bool(bool),
    Word(u64),
    Nat(u64),
    StringLiteral(usize),
    Variable,
    Select(T, T, T),
    Unary(UnaryOp, T),
    Binary(BinaryOp, T, T),
}

#[derive(Clone, Copy)]
struct Typed {
    sort: Sort,
    value: Value,
    height: usize,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Connective {
    Implies,
    And,
    Or,
}

#[derive(Clone, Copy)]
enum Formula {
    True,
    False,
    Equal(T, T),
    GroundStringEqual(usize),
    // true = universal, false = existential
    Quantified(bool, T, P),
    Connect(Connective, P, P),
}

#[derive(Clone, Copy)]
enum Global {
    Definition(T),
    Theorem(P),
}

struct Verifier {
    fuel: u64,
    max_depth: usize,
    terms: Vec<Typed>,
    props: Vec<(Formula, usize)>,
    ground_strings: Vec<GroundStringEquality>,
    string_literals: Vec<StringLiteral>,
    globals: BTreeMap<DeclarationId, Global>,
    variables: Vec<T>,
    assumptions: Vec<P>,
}

impl Verifier {
    fn visit(&mut self, depth: usize) -> Result<()> {
        if depth > self.max_depth {
            return Err(Error::DepthLimit);
        }
        self.charge(1)
    }

    fn charge(&mut self, cost: u64) -> Result<()> {
        self.fuel = self.fuel.checked_sub(cost).ok_or(Error::StepLimit)?;
        Ok(())
    }

    fn t(&self, t: T) -> Typed {
        self.terms[t.0]
    }

    fn p(&self, p: P) -> Formula {
        self.props[p.0].0
    }

    fn alloc_term(&mut self, sort: Sort, value: Value) -> Result<T> {
        let height = match value {
            Value::Select(c, a, b) => {
                1 + self.t(c).height.max(self.t(a).height).max(self.t(b).height)
            }
            Value::Unary(_, a) => 1 + self.t(a).height,
            Value::Binary(_, a, b) => 1 + self.t(a).height.max(self.t(b).height),
            _ => 0,
        };
        self.visit(height)?;
        let handle = T(self.terms.len());
        self.terms.push(Typed {
            sort,
            value,
            height,
        });
        Ok(handle)
    }

    fn alloc_prop(&mut self, shape: Formula) -> Result<P> {
        let height = match shape {
            Formula::True | Formula::False => 0,
            Formula::Equal(a, b) => 1 + self.t(a).height.max(self.t(b).height),
            Formula::GroundStringEqual(_) => 1,
            Formula::Quantified(_, _, body) => 1 + self.props[body.0].1,
            Formula::Connect(_, a, b) => 1 + self.props[a.0].1.max(self.props[b.0].1),
        };
        self.visit(height)?;
        let handle = P(self.props.len());
        self.props.push((shape, height));
        Ok(handle)
    }

    fn require(&self, t: T, sort: Sort) -> Result<()> {
        if self.t(t).sort == sort {
            Ok(())
        } else {
            Err(Error::TypeMismatch)
        }
    }

    fn select(&mut self, c: T, a: T, b: T) -> Result<T> {
        self.require(c, Sort::Bool)?;
        self.require(b, self.t(a).sort)?;
        match self.t(c).value {
            Value::Bool(true) => Ok(a),
            Value::Bool(false) => Ok(b),
            _ => self.alloc_term(self.t(a).sort, Value::Select(c, a, b)),
        }
    }

    fn unary(&mut self, op: UnaryOp, a: T) -> Result<T> {
        let sort = match op {
            UnaryOp::Neg => Sort::Int,
            UnaryOp::Not => Sort::Bool,
        };
        self.require(a, sort)?;
        let value = match (op, self.t(a).value) {
            (UnaryOp::Neg, Value::Word(n)) => Value::Word(0u64.wrapping_sub(n)),
            (UnaryOp::Not, Value::Bool(b)) => Value::Bool(!b),
            _ => Value::Unary(op, a),
        };
        self.alloc_term(sort, value)
    }

    fn binary(&mut self, op: BinaryOp, a: T, b: T) -> Result<T> {
        use BinaryOp::*;
        let input = self.t(a).sort;
        self.require(b, input)?;
        let output = match op {
            Eq | NotEq if matches!(input, Sort::Bool | Sort::Int) => Sort::Bool,
            And | Or if input == Sort::Bool => Sort::Bool,
            Add | Sub | Mul if input == Sort::Int => Sort::Int,
            Lt | Gt | LtEq | GtEq if input == Sort::Int => Sort::Bool,
            _ => return Err(Error::TypeMismatch),
        };
        // Use unsigned words for arithmetic; signed ordering is unsigned
        // ordering after flipping the sign bit.
        let sign = 1u64 << 63;
        let value = match (self.t(a).value, self.t(b).value) {
            (Value::Word(x), Value::Word(y)) => match op {
                Add => Value::Word(x.wrapping_add(y)),
                Sub => Value::Word(x.wrapping_sub(y)),
                Mul => Value::Word(x.wrapping_mul(y)),
                Eq => Value::Bool(x == y),
                NotEq => Value::Bool(x != y),
                Lt => Value::Bool((x ^ sign) < (y ^ sign)),
                Gt => Value::Bool((x ^ sign) > (y ^ sign)),
                LtEq => Value::Bool((x ^ sign) <= (y ^ sign)),
                GtEq => Value::Bool((x ^ sign) >= (y ^ sign)),
                And | Or => return Err(Error::TypeMismatch),
            },
            (Value::Bool(x), Value::Bool(y)) => match op {
                Eq => Value::Bool(x == y),
                NotEq => Value::Bool(x != y),
                And => Value::Bool(x & y),
                Or => Value::Bool(x | y),
                _ => return Err(Error::TypeMismatch),
            },
            _ => Value::Binary(op, a, b),
        };
        self.alloc_term(output, value)
    }

    fn term(&mut self, raw: &Term, depth: usize) -> Result<T> {
        self.visit(depth)?;
        match raw {
            Term::Bool(b) => self.alloc_term(Sort::Bool, Value::Bool(*b)),
            Term::Int(n) => self.alloc_term(Sort::Int, Value::Word(*n as u64)),
            Term::Nat(n) => self.alloc_term(Sort::Nat, Value::Nat(*n)),
            Term::StringLiteral(value) => {
                let bytes = value.bytes();
                self.charge(bytes.len() as u64)?;
                // Independent of the primary StringValue decoder.
                std::str::from_utf8(bytes).map_err(|_| Error::InvalidGroundString)?;
                let slot = self.string_literals.len();
                self.string_literals.push(value.clone());
                self.alloc_term(Sort::String, Value::StringLiteral(slot))
            }
            Term::Var(i) => self
                .variables
                .get(*i as usize)
                .copied()
                .ok_or(Error::UnboundVariable(*i)),
            Term::Definition(id) => match self.globals.get(id) {
                Some(Global::Definition(t)) => Ok(*t),
                Some(_) => Err(Error::WrongDeclarationKind(*id)),
                None => Err(Error::UnknownDeclaration(*id)),
            },
            Term::If(c, a, b) => {
                let c = self.term(c, depth + 1)?;
                let a = self.term(a, depth + 1)?;
                let b = self.term(b, depth + 1)?;
                self.select(c, a, b)
            }
            Term::Unary(op, a) => {
                let a = self.term(a, depth + 1)?;
                self.unary(*op, a)
            }
            Term::Binary(op, a, b) => {
                let a = self.term(a, depth + 1)?;
                let b = self.term(b, depth + 1)?;
                self.binary(*op, a, b)
            }
        }
    }

    fn binder(&mut self, sort: Sort, body: &Proposition, depth: usize) -> Result<(T, P)> {
        let variable = self.alloc_term(sort, Value::Variable)?;
        self.variables.push(variable);
        let result = self.proposition(body, depth);
        self.variables.pop();
        Ok((variable, result?))
    }

    fn proposition(&mut self, raw: &Proposition, depth: usize) -> Result<P> {
        self.visit(depth)?;
        let shape = match raw {
            Proposition::True => Formula::True,
            Proposition::False => Formula::False,
            Proposition::GroundStringEqual(eq) => {
                self.visit(depth + 1)?;
                self.visit(depth + 1)?;
                let (left, right) = eq.operands();
                self.charge((left.len() + right.len()) as u64)?;
                // Independent checker does not call the value-level decoder
                // or primary equality decision.
                std::str::from_utf8(left).map_err(|_| Error::InvalidGroundString)?;
                std::str::from_utf8(right).map_err(|_| Error::InvalidGroundString)?;
                let slot = self.ground_strings.len();
                self.ground_strings.push(eq.clone());
                Formula::GroundStringEqual(slot)
            }
            Proposition::Equal(a, b) => {
                let a = self.term(a, depth + 1)?;
                let b = self.term(b, depth + 1)?;
                self.require(b, self.t(a).sort)?;
                Formula::Equal(a, b)
            }
            Proposition::Forall(sort, body) | Proposition::Exists(sort, body) => {
                let (variable, body) = self.binder(*sort, body, depth + 1)?;
                Formula::Quantified(matches!(raw, Proposition::Forall(..)), variable, body)
            }
            Proposition::Implies(a, b) | Proposition::And(a, b) | Proposition::Or(a, b) => {
                let op = match raw {
                    Proposition::Implies(..) => Connective::Implies,
                    Proposition::And(..) => Connective::And,
                    Proposition::Or(..) => Connective::Or,
                    _ => return Err(Error::RuleMismatch),
                };
                let a = self.proposition(a, depth + 1)?;
                let b = self.proposition(b, depth + 1)?;
                Formula::Connect(op, a, b)
            }
        };
        self.alloc_prop(shape)
    }

    // Replace one unique variable identity, not an integer binder level.
    // All other free and bound identities are preserved. Witnesses have
    // already been typed in the outer context, so insertion cannot capture.
    fn substitute_term(&mut self, t: T, variable: T, replacement: T, depth: usize) -> Result<T> {
        self.visit(depth)?;
        if t == variable {
            self.require(replacement, self.t(t).sort)?;
            // Account for the replacement's full semantic depth at insertion.
            if depth + self.t(replacement).height > self.max_depth {
                return Err(Error::DepthLimit);
            }
            return Ok(replacement);
        }
        match self.t(t).value {
            Value::Select(c, a, b) => {
                let c = self.substitute_term(c, variable, replacement, depth + 1)?;
                let a = self.substitute_term(a, variable, replacement, depth + 1)?;
                let b = self.substitute_term(b, variable, replacement, depth + 1)?;
                self.select(c, a, b)
            }
            Value::Unary(op, a) => {
                let a = self.substitute_term(a, variable, replacement, depth + 1)?;
                self.unary(op, a)
            }
            Value::Binary(op, a, b) => {
                let a = self.substitute_term(a, variable, replacement, depth + 1)?;
                let b = self.substitute_term(b, variable, replacement, depth + 1)?;
                self.binary(op, a, b)
            }
            _ => Ok(t),
        }
    }

    fn substitute(&mut self, p: P, variable: T, replacement: T, depth: usize) -> Result<P> {
        self.visit(depth)?;
        let shape = match self.p(p) {
            Formula::True | Formula::False | Formula::GroundStringEqual(_) => return Ok(p),
            Formula::Equal(a, b) => Formula::Equal(
                self.substitute_term(a, variable, replacement, depth + 1)?,
                self.substitute_term(b, variable, replacement, depth + 1)?,
            ),
            Formula::Quantified(_, bound, _) if bound == variable => return Ok(p),
            Formula::Quantified(q, bound, body) => Formula::Quantified(
                q,
                bound,
                self.substitute(body, variable, replacement, depth + 1)?,
            ),
            Formula::Connect(op, a, b) => Formula::Connect(
                op,
                self.substitute(a, variable, replacement, depth + 1)?,
                self.substitute(b, variable, replacement, depth + 1)?,
            ),
        };
        self.alloc_prop(shape)
    }

    // Alpha equivalence by pairing identities at matching quantifiers.
    // In particular, a free symbol must never compare equal to a bound one,
    // even when both happen to refer to the same arena entry.
    fn same_term(&mut self, a: T, b: T, binders: &[(T, T)], depth: usize) -> Result<()> {
        self.visit(depth)?;
        self.require(b, self.t(a).sort)?;
        match (self.t(a).value, self.t(b).value) {
            (Value::Bool(x), Value::Bool(y)) if x == y => Ok(()),
            (Value::Word(x), Value::Word(y)) | (Value::Nat(x), Value::Nat(y)) if x == y => Ok(()),
            (Value::StringLiteral(x), Value::StringLiteral(y)) => {
                // Valid UTF-8 has unique scalar encoding. Compare scalar
                // streams, not the primary checker's byte equality. Charge
                // both validation and traversal before touching the bytes.
                let cost =
                    self.string_literals[x].bytes().len() + self.string_literals[y].bytes().len();
                self.charge((cost as u64) * 2)?;
                Self::same_ground_string(
                    self.string_literals[x].bytes(),
                    self.string_literals[y].bytes(),
                )
            }
            (Value::Variable, Value::Variable) => {
                let mut left = None;
                let mut right = None;
                for (i, &(x, y)) in binders.iter().enumerate().rev() {
                    self.visit(depth)?;
                    if left.is_none() && x == a {
                        left = Some(i);
                    }
                    if right.is_none() && y == b {
                        right = Some(i);
                    }
                }
                if (left.is_some() && left == right)
                    || (left.is_none() && right.is_none() && a == b)
                {
                    Ok(())
                } else {
                    Err(Error::GoalMismatch)
                }
            }
            (Value::Select(c, a, b), Value::Select(d, x, y)) => {
                self.same_term(c, d, binders, depth + 1)?;
                self.same_term(a, x, binders, depth + 1)?;
                self.same_term(b, y, binders, depth + 1)
            }
            (Value::Unary(op, a), Value::Unary(other, b)) if op == other => {
                self.same_term(a, b, binders, depth + 1)
            }
            (Value::Binary(op, a, b), Value::Binary(other, x, y)) if op == other => {
                self.same_term(a, x, binders, depth + 1)?;
                self.same_term(b, y, binders, depth + 1)
            }
            _ => Err(Error::GoalMismatch),
        }
    }

    // Compare independently decoded scalar streams, not the primary checker's
    // byte equality. Charge both operands before validating or comparing.
    fn same_ground_string(a: &[u8], b: &[u8]) -> Result<()> {
        let a = std::str::from_utf8(a).map_err(|_| Error::InvalidGroundString)?;
        let b = std::str::from_utf8(b).map_err(|_| Error::InvalidGroundString)?;
        if a.chars().eq(b.chars()) {
            Ok(())
        } else {
            Err(Error::GoalMismatch)
        }
    }

    fn ground_reflexive(&mut self, slot: usize) -> Result<()> {
        let cost = self.ground_strings[slot].byte_cost();
        self.charge(cost * 2)?;
        let (left, right) = self.ground_strings[slot].operands();
        Self::same_ground_string(left, right)
    }

    fn same_ground_prop(&mut self, a: usize, b: usize) -> Result<()> {
        let cost = self.ground_strings[a].byte_cost() + self.ground_strings[b].byte_cost();
        self.charge(cost * 2)?;
        let (left, right) = self.ground_strings[a].operands();
        let (other_left, other_right) = self.ground_strings[b].operands();
        Self::same_ground_string(left, other_left)?;
        Self::same_ground_string(right, other_right)
    }

    fn same_prop(&mut self, a: P, b: P, binders: &mut Vec<(T, T)>, depth: usize) -> Result<()> {
        self.visit(depth)?;
        match (self.p(a), self.p(b)) {
            (Formula::True, Formula::True) | (Formula::False, Formula::False) => Ok(()),
            (Formula::GroundStringEqual(a), Formula::GroundStringEqual(b)) => {
                self.same_ground_prop(a, b)
            }
            (Formula::Equal(a, b), Formula::Equal(x, y)) => {
                self.same_term(a, x, binders, depth + 1)?;
                self.same_term(b, y, binders, depth + 1)
            }
            (Formula::Quantified(q, v, a), Formula::Quantified(r, w, b)) if q == r => {
                self.require(w, self.t(v).sort)?;
                binders.push((v, w));
                let result = self.same_prop(a, b, binders, depth + 1);
                binders.pop();
                result
            }
            (Formula::Connect(op, a, b), Formula::Connect(other, x, y)) if op == other => {
                self.same_prop(a, x, binders, depth + 1)?;
                self.same_prop(b, y, binders, depth + 1)
            }
            _ => Err(Error::GoalMismatch),
        }
    }

    fn compare(&mut self, a: P, b: P) -> Result<()> {
        self.same_prop(a, b, &mut Vec::new(), 0)
    }

    fn under_assumption(
        &mut self,
        premise: P,
        goal: P,
        proof: &Evidence,
        depth: usize,
    ) -> Result<()> {
        self.assumptions.push(premise);
        let result = self.evidence(goal, proof, depth);
        self.assumptions.pop();
        result
    }

    fn bool_branch(
        &mut self,
        index: usize,
        goal: P,
        value: bool,
        proof: &Evidence,
        depth: usize,
    ) -> Result<()> {
        let variable = self.variables[index];
        let replacement = self.alloc_term(Sort::Bool, Value::Bool(value))?;
        let goal = self.substitute(goal, variable, replacement, 0)?;
        let mut specialized = Vec::new();
        for i in 0..self.assumptions.len() {
            // A premise predating the variable cannot mention its unique
            // identity, even if it contains a quantifier at the same AST level.
            specialized.push(self.substitute(self.assumptions[i], variable, replacement, 0)?);
        }
        // Charge linear context movement, independent of the AST traversal.
        for _ in index..self.variables.len() {
            self.visit(0)?;
        }
        let saved = std::mem::replace(&mut self.assumptions, specialized);
        self.variables.remove(index);
        let result = self.evidence(goal, proof, depth);
        self.variables.insert(index, variable);
        self.assumptions = saved;
        result
    }

    fn evidence(&mut self, goal: P, proof: &Evidence, depth: usize) -> Result<()> {
        self.visit(depth)?;
        let next = depth + 1;
        match (proof, self.p(goal)) {
            (Evidence::Truth, Formula::True) => Ok(()),
            (Evidence::Refl, Formula::Equal(a, b)) => self.same_term(a, b, &[], 0),
            (Evidence::Refl, Formula::GroundStringEqual(slot)) => self.ground_reflexive(slot),
            (Evidence::Assumption(i), _) => {
                let premise = self
                    .assumptions
                    .get(*i as usize)
                    .copied()
                    .ok_or(Error::UnboundAssumption(*i))?;
                self.compare(premise, goal)
            }
            (Evidence::Theorem(id), _) => match self.globals.get(id).copied() {
                Some(Global::Theorem(p)) => self.compare(p, goal),
                Some(_) => Err(Error::WrongDeclarationKind(*id)),
                None => Err(Error::UnknownDeclaration(*id)),
            },
            (Evidence::ForallIntro(e), Formula::Quantified(true, v, body)) => {
                self.variables.push(v);
                let result = self.evidence(body, e, next);
                self.variables.pop();
                result
            }
            (Evidence::ImpliesIntro(e), Formula::Connect(Connective::Implies, a, b)) => {
                self.under_assumption(a, b, e, next)
            }
            (Evidence::AndIntro(e, f), Formula::Connect(Connective::And, a, b)) => {
                self.evidence(a, e, next)?;
                self.evidence(b, f, next)
            }
            (Evidence::OrLeft(e), Formula::Connect(Connective::Or, a, _)) => {
                self.evidence(a, e, next)
            }
            (Evidence::OrRight(e), Formula::Connect(Connective::Or, _, b)) => {
                self.evidence(b, e, next)
            }
            (Evidence::ExistsIntro { witness, evidence }, Formula::Quantified(false, v, body)) => {
                let t = self.term(witness, 0)?;
                self.require(t, self.t(v).sort)?;
                let instance = self.substitute(body, v, t, 0)?;
                self.evidence(instance, evidence, next)
            }
            (
                Evidence::Apply {
                    premise,
                    implication,
                    argument,
                },
                _,
            ) => {
                let premise = self.proposition(premise, 1)?;
                let function =
                    self.alloc_prop(Formula::Connect(Connective::Implies, premise, goal))?;
                self.evidence(function, implication, next)?;
                self.evidence(premise, argument, next)
            }
            (
                Evidence::Instantiate {
                    sort,
                    body,
                    universal,
                    witness,
                },
                _,
            ) => {
                let (v, body) = self.binder(*sort, body, 1)?;
                let witness = self.term(witness, 0)?;
                self.require(witness, *sort)?;
                let instance = self.substitute(body, v, witness, 0)?;
                self.compare(instance, goal)?;
                let quantified = self.alloc_prop(Formula::Quantified(true, v, body))?;
                self.evidence(quantified, universal, next)
            }
            (Evidence::AndLeft { right, conjunction }, _) => {
                let right = self.proposition(right, 1)?;
                let both = self.alloc_prop(Formula::Connect(Connective::And, goal, right))?;
                self.evidence(both, conjunction, next)
            }
            (Evidence::AndRight { left, conjunction }, _) => {
                let left = self.proposition(left, 1)?;
                let both = self.alloc_prop(Formula::Connect(Connective::And, left, goal))?;
                self.evidence(both, conjunction, next)
            }
            (
                Evidence::OrElim {
                    left,
                    right,
                    disjunction,
                    left_case,
                    right_case,
                },
                _,
            ) => {
                let left = self.proposition(left, 1)?;
                let right = self.proposition(right, 1)?;
                let either = self.alloc_prop(Formula::Connect(Connective::Or, left, right))?;
                self.evidence(either, disjunction, next)?;
                self.under_assumption(left, goal, left_case, next)?;
                self.under_assumption(right, goal, right_case, next)
            }
            (Evidence::FalseElim(e), _) => {
                let falsehood = self.alloc_prop(Formula::False)?;
                self.evidence(falsehood, e, next)
            }
            (
                Evidence::Transport {
                    sort,
                    from,
                    to,
                    predicate,
                    equality,
                    evidence,
                },
                _,
            ) => {
                let from = self.term(from, 1)?;
                let to = self.term(to, 1)?;
                self.require(from, *sort)?;
                self.require(to, *sort)?;
                let (v, predicate) = self.binder(*sort, predicate, 0)?;
                let at_from = self.substitute(predicate, v, from, 0)?;
                let at_to = self.substitute(predicate, v, to, 0)?;
                self.compare(at_to, goal)?;
                let equal = self.alloc_prop(Formula::Equal(from, to))?;
                self.evidence(equal, equality, next)?;
                self.evidence(at_from, evidence, next)
            }
            (
                Evidence::BoolCases {
                    variable,
                    on_false,
                    on_true,
                },
                _,
            ) => {
                let index = *variable as usize;
                let v = self
                    .variables
                    .get(index)
                    .copied()
                    .ok_or(Error::UnboundVariable(*variable))?;
                self.require(v, Sort::Bool)?;
                self.bool_branch(index, goal, false, on_false, next)?;
                self.bool_branch(index, goal, true, on_true, next)
            }
            _ => Err(Error::RuleMismatch),
        }
    }

    fn declaration(&mut self, id: DeclarationId, raw: &Declaration) -> Result<()> {
        self.visit(0)?;
        if !self.variables.is_empty() || !self.assumptions.is_empty() {
            return Err(Error::InternalInvariant);
        }
        if self.globals.contains_key(&id) {
            return Err(Error::DuplicateDeclaration(id));
        }
        // Every declaration starts with the same empty local contexts; a
        // failed proof cannot populate globals.
        let checked = match raw {
            Declaration::Definition { sort, body, .. } => {
                let t = self.term(body, 0)?;
                self.require(t, *sort)?;
                Global::Definition(t)
            }
            Declaration::Theorem {
                proposition,
                evidence,
                ..
            } => {
                let p = self.proposition(proposition, 0)?;
                self.evidence(p, evidence, 0)?;
                Global::Theorem(p)
            }
        };
        if !self.variables.is_empty() || !self.assumptions.is_empty() {
            return Err(Error::InternalInvariant);
        }
        self.globals.insert(id, checked);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proof::CheckedEnvironment;
    use Evidence as E;
    use Proposition as F;
    use Term as V;

    fn b<T>(x: T) -> Box<T> {
        Box::new(x)
    }
    fn id(n: u32) -> DeclarationId {
        DeclarationId {
            module: [17; 32],
            ordinal: n,
        }
    }
    fn theorem(n: u32, proposition: F, evidence: E) -> Declaration {
        Declaration::Theorem {
            id: id(n),
            proposition,
            evidence,
        }
    }
    fn def(n: u32, sort: Sort, body: V) -> Declaration {
        Declaration::Definition {
            id: id(n),
            sort,
            body,
        }
    }
    fn all(sort: Sort, p: F) -> F {
        F::Forall(sort, b(p))
    }
    fn exists(sort: Sort, p: F) -> F {
        F::Exists(sort, b(p))
    }
    fn imp(a: F, c: F) -> F {
        F::Implies(b(a), b(c))
    }
    fn and(a: F, c: F) -> F {
        F::And(b(a), b(c))
    }
    fn or(a: F, c: F) -> F {
        F::Or(b(a), b(c))
    }
    fn all_intro(e: E) -> E {
        E::ForallIntro(b(e))
    }
    fn assume(e: E) -> E {
        E::ImpliesIntro(b(e))
    }
    fn bin(op: BinaryOp, a: V, c: V) -> V {
        V::Binary(op, b(a), b(c))
    }
    fn cases(variable: u32, on_false: E, on_true: E) -> E {
        E::BoolCases {
            variable,
            on_false: b(on_false),
            on_true: b(on_true),
        }
    }
    // Expected outcomes are specified separately, not obtained by trusting
    // the primary checker. A disagreement fails the test on either side.
    fn agree(decls: &[Declaration], expected: bool) {
        let independent = check_declarations(decls, Limits::default());
        let primary = CheckedEnvironment::check_declarations(decls, Limits::default());
        assert_eq!(
            independent.is_ok(),
            expected,
            "independent: {independent:?}; {decls:?}"
        );
        assert_eq!(
            primary.is_ok(),
            expected,
            "primary: {:?}; {decls:?}",
            primary.err()
        );
    }
    fn check(p: F, e: E, expected: bool) {
        agree(&[theorem(0, p, e)], expected);
    }

    #[test]
    fn every_scalar_operator_and_sort_pair() {
        use BinaryOp::*;
        let values = [
            (Sort::Bool, V::Bool(true)),
            (Sort::Int, V::Int(-1)),
            (Sort::Nat, V::Nat(0)),
            (
                Sort::String,
                V::StringLiteral(StringLiteral::from_bytes(b"0").unwrap()),
            ),
        ];
        for op in [Eq, NotEq, And, Or, Add, Sub, Mul, Lt, Gt, LtEq, GtEq] {
            for (s, a) in &values {
                for (t, c) in &values {
                    let accepted = s == t
                        && match op {
                            Eq | NotEq => matches!(s, Sort::Bool | Sort::Int),
                            And | Or => *s == Sort::Bool,
                            _ => *s == Sort::Int,
                        };
                    let expr = bin(op, a.clone(), c.clone());
                    check(F::Equal(expr.clone(), expr.clone()), E::Refl, accepted);
                    if accepted {
                        let wrong = if matches!(op, Add | Sub | Mul) {
                            V::Bool(true)
                        } else {
                            V::Int(0)
                        };
                        check(F::Equal(expr, wrong), E::Refl, false);
                    }
                }
            }
        }
        for op in [UnaryOp::Neg, UnaryOp::Not] {
            for (s, a) in &values {
                let expr = V::Unary(op, b(a.clone()));
                check(
                    F::Equal(expr.clone(), expr),
                    E::Refl,
                    *s == if op == UnaryOp::Neg {
                        Sort::Int
                    } else {
                        Sort::Bool
                    },
                );
            }
        }
        for (op, a, c, result) in [
            (Add, i64::MAX, 1, V::Int(i64::MIN)),
            (Sub, i64::MIN, 1, V::Int(i64::MAX)),
            (Mul, i64::MIN, -1, V::Int(i64::MIN)),
            (Mul, i64::MAX, 2, V::Int(-2)),
            (Lt, i64::MIN, i64::MAX, V::Bool(true)),
            (Gt, i64::MIN, i64::MAX, V::Bool(false)),
            (LtEq, i64::MIN, i64::MIN, V::Bool(true)),
            (GtEq, -1, 0, V::Bool(false)),
            (Eq, -1, -1, V::Bool(true)),
            (NotEq, -1, 0, V::Bool(true)),
        ] {
            let expr = bin(op, V::Int(a), V::Int(c));
            let wrong = match result {
                V::Int(n) => V::Int(n.wrapping_add(1)),
                V::Bool(x) => V::Bool(!x),
                _ => unreachable!(),
            };
            check(F::Equal(expr.clone(), result), E::Refl, true);
            check(F::Equal(expr, wrong), E::Refl, false);
        }
        for a in [false, true] {
            for c in [false, true] {
                for (op, result) in [(And, a && c), (Or, a || c), (Eq, a == c), (NotEq, a != c)] {
                    let expr = bin(op, V::Bool(a), V::Bool(c));
                    check(F::Equal(expr.clone(), V::Bool(result)), E::Refl, true);
                    check(F::Equal(expr, V::Bool(!result)), E::Refl, false);
                }
            }
            check(
                F::Equal(V::Unary(UnaryOp::Not, b(V::Bool(a))), V::Bool(!a)),
                E::Refl,
                true,
            );
        }
        check(
            F::Equal(
                V::Unary(UnaryOp::Neg, b(V::Int(i64::MIN))),
                V::Int(i64::MIN),
            ),
            E::Refl,
            true,
        );
        let expr = bin(Add, V::Var(0), V::Int(0));
        check(
            all(Sort::Int, F::Equal(expr.clone(), expr.clone())),
            all_intro(E::Refl),
            true,
        );
        check(
            all(Sort::Int, F::Equal(expr, V::Var(0))),
            all_intro(E::Refl),
            false,
        );
        // No reduction exempts a dead operand from scope or typing checks.
        check(
            F::Equal(
                V::If(b(V::Bool(true)), b(V::Int(1)), b(V::Var(0))),
                V::Int(1),
            ),
            E::Refl,
            false,
        );
        check(
            F::Equal(bin(And, V::Bool(false), V::Int(0)), V::Bool(false)),
            E::Refl,
            false,
        );
        check(
            F::Equal(V::If(b(V::Int(1)), b(V::Int(1)), b(V::Int(1))), V::Int(1)),
            E::Refl,
            false,
        );
        check(
            F::Equal(
                V::If(b(V::Bool(true)), b(V::Int(1)), b(V::Nat(1))),
                V::Int(1),
            ),
            E::Refl,
            false,
        );
    }

    #[test]
    fn logical_introductions_and_eliminations() {
        check(F::True, E::Truth, true);
        check(F::False, E::Truth, false);
        check(imp(F::False, F::False), assume(E::Assumption(0)), true);
        check(imp(F::True, F::False), assume(E::Assumption(0)), false);
        check(F::True, E::Assumption(0), false);
        check(
            imp(F::False, F::True),
            assume(E::FalseElim(b(E::Assumption(0)))),
            true,
        );
        check(F::False, E::FalseElim(b(E::Truth)), false);
        let both = E::AndIntro(b(E::Truth), b(E::Refl));
        let reflexive = F::Equal(V::Nat(0), V::Nat(0));
        check(and(F::True, reflexive.clone()), both.clone(), true);
        check(and(F::True, F::False), both.clone(), false);
        for (p, expected) in [(reflexive.clone(), true), (F::False, false)] {
            check(
                F::True,
                E::AndLeft {
                    right: p,
                    conjunction: b(both.clone()),
                },
                expected,
            );
        }
        check(
            reflexive.clone(),
            E::AndRight {
                left: F::True,
                conjunction: b(both.clone()),
            },
            true,
        );
        check(
            F::False,
            E::AndRight {
                left: F::True,
                conjunction: b(both),
            },
            false,
        );
        check(or(F::True, F::False), E::OrLeft(b(E::Truth)), true);
        check(or(F::False, F::True), E::OrLeft(b(E::Truth)), false);
        check(or(F::False, F::True), E::OrRight(b(E::Truth)), true);
        check(or(F::True, F::False), E::OrRight(b(E::Truth)), false);
        let eliminate = |right, right_case| E::OrElim {
            left: F::True,
            right,
            disjunction: b(E::OrLeft(b(E::Truth))),
            left_case: b(E::Assumption(0)),
            right_case: b(right_case),
        };
        check(F::True, eliminate(F::True, E::Assumption(0)), true);
        check(F::True, eliminate(F::False, E::Assumption(0)), false);
        check(F::True, eliminate(F::True, E::Assumption(1)), false);
        let apply = |argument| E::Apply {
            premise: F::True,
            implication: b(assume(E::Assumption(0))),
            argument: b(argument),
        };
        check(F::True, apply(E::Truth), true);
        check(F::True, apply(E::Refl), false);
        check(F::False, apply(E::Truth), false);
        check(
            and(imp(F::True, F::True), F::True),
            E::AndIntro(b(assume(E::Assumption(0))), b(E::Assumption(0))),
            false,
        );
    }

    #[test]
    fn quantifier_substitution_and_alpha_comparison() {
        let universal = all(Sort::Nat, F::Equal(V::Var(0), V::Var(0)));
        check(universal.clone(), all_intro(E::Refl), true);
        check(
            all(Sort::Nat, F::Equal(V::Var(0), V::Var(1))),
            all_intro(E::Refl),
            false,
        );
        let proof = assume(all_intro(E::Assumption(0)));
        check(
            imp(
                universal.clone(),
                all(Sort::Nat, all(Sort::Nat, F::Equal(V::Var(1), V::Var(1)))),
            ),
            proof.clone(),
            true,
        );
        // Bound versus free variable of the same sort must not compare equal.
        check(
            imp(
                universal.clone(),
                all(Sort::Nat, all(Sort::Nat, F::Equal(V::Var(0), V::Var(0)))),
            ),
            proof,
            false,
        );
        let exists_intro = |witness| E::ExistsIntro {
            witness,
            evidence: b(E::Refl),
        };
        check(
            all(Sort::Nat, exists(Sort::Nat, F::Equal(V::Var(0), V::Var(1)))),
            all_intro(exists_intro(V::Var(0))),
            true,
        );
        check(
            exists(Sort::Nat, F::Equal(V::Var(0), V::Nat(5))),
            exists_intro(V::Nat(4)),
            false,
        );
        check(
            exists(Sort::Nat, F::Equal(V::Var(0), V::Nat(5))),
            exists_intro(V::Int(5)),
            false,
        );
        check(
            exists(Sort::Nat, F::Equal(V::Var(0), V::Nat(5))),
            exists_intro(V::Var(0)),
            false,
        );
        let body = all(Sort::Int, F::Equal(V::Var(0), V::Var(0)));
        let inst = |witness| E::Instantiate {
            sort: Sort::Int,
            body: body.clone(),
            universal: b(all_intro(all_intro(E::Refl))),
            witness,
        };
        check(
            all(Sort::Int, F::Equal(V::Int(9), V::Int(9))),
            inst(V::Int(9)),
            true,
        );
        check(
            all(Sort::Int, F::Equal(V::Var(0), V::Var(0))),
            inst(V::Int(9)),
            false,
        );
        check(
            all(Sort::Int, F::Equal(V::Int(9), V::Int(9))),
            inst(V::Nat(9)),
            false,
        );
        let nested = all(Sort::Nat, all(Sort::Nat, F::Equal(V::Var(1), V::Var(1))));
        agree(
            &[
                theorem(0, universal, all_intro(E::Refl)),
                theorem(1, nested, all_intro(E::Theorem(id(0)))),
            ],
            true,
        );
    }

    #[test]
    fn bool_cases_specialize_only_the_selected_identity() {
        let p = F::Equal(V::Var(0), V::Var(0));
        let formula = all(
            Sort::Bool,
            or(
                F::Equal(V::Var(0), V::Bool(false)),
                F::Equal(V::Var(0), V::Bool(true)),
            ),
        );
        let positive = all_intro(cases(0, E::OrLeft(b(E::Refl)), E::OrRight(b(E::Refl))));
        check(formula.clone(), positive, true);
        check(
            formula,
            all_intro(cases(0, E::OrLeft(b(E::Refl)), E::OrLeft(b(E::Refl)))),
            false,
        );
        // The premise was formed before the Boolean binder, and has its own
        // unrelated quantifier at the same raw level.
        check(
            imp(
                all(Sort::Nat, p.clone()),
                all(Sort::Bool, all(Sort::Nat, F::Equal(V::Var(1), V::Var(1)))),
            ),
            assume(all_intro(cases(0, E::Assumption(0), E::Assumption(0)))),
            true,
        );
        check(
            imp(
                all(Sort::Nat, p.clone()),
                all(Sort::Bool, all(Sort::Bool, F::Equal(V::Var(1), V::Var(1)))),
            ),
            assume(all_intro(cases(0, E::Assumption(0), E::Assumption(0)))),
            false,
        );
        // A later binder survives the split, as do quantified assumptions
        // capturing it. The selected Boolean controls an open conditional.
        let selected = V::If(b(V::Var(0)), b(V::Var(1)), b(V::Nat(0)));
        let premise = all(Sort::Nat, F::Equal(selected.clone(), V::Var(2)));
        let specialized = |yes| {
            all(
                Sort::Nat,
                F::Equal(if yes { V::Var(0) } else { V::Nat(0) }, V::Var(1)),
            )
        };
        let branch = |_| E::OrLeft(b(E::Assumption(0)));
        // Use False for the goal's other disjunct to guard
        // against merely recognizing the shape of the assumption.
        let goal = all(
            Sort::Bool,
            all(Sort::Nat, imp(premise.clone(), or(premise, F::False))),
        );
        check(
            goal,
            all_intro(all_intro(assume(cases(0, branch(false), branch(true))))),
            true,
        );
        // A fresh branch annotation must resolve raw levels in the compacted
        // context. Here both branches instantiate a premise after the split.
        let premise = all(Sort::Nat, F::Equal(selected.clone(), V::Var(2)));
        let goal = all(
            Sort::Bool,
            all(Sort::Nat, imp(premise, F::Equal(selected, V::Nat(4)))),
        );
        let inst = |yes| E::Instantiate {
            sort: Sort::Nat,
            body: match specialized(yes) {
                F::Forall(_, body) => *body,
                _ => unreachable!(),
            },
            universal: b(E::Assumption(0)),
            witness: V::Nat(4),
        };
        check(
            goal.clone(),
            all_intro(all_intro(assume(cases(0, inst(false), inst(true))))),
            true,
        );
        check(
            goal,
            all_intro(all_intro(assume(cases(0, inst(false), inst(false))))),
            false,
        );
        check(
            all(Sort::Nat, p),
            all_intro(cases(0, E::Refl, E::Refl)),
            false,
        );
        check(F::True, cases(0, E::Truth, E::Truth), false);
        let open = all(
            Sort::Bool,
            and(
                F::Equal(V::Var(0), V::Var(0)),
                F::Equal(V::Var(0), V::Bool(true)),
            ),
        );
        check(
            open,
            all_intro(E::AndIntro(b(cases(0, E::Refl, E::Refl)), b(E::Refl))),
            false,
        );
    }

    #[test]
    fn transport_requires_exact_predicate_equality_and_source() {
        let goal = all(
            Sort::Int,
            all(
                Sort::Int,
                imp(
                    F::Equal(V::Var(0), V::Var(1)),
                    imp(
                        F::Equal(V::Var(0), V::Int(7)),
                        F::Equal(V::Var(1), V::Int(7)),
                    ),
                ),
            ),
        );
        let transport = |predicate, equality, evidence| {
            all_intro(all_intro(assume(assume(E::Transport {
                sort: Sort::Int,
                from: V::Var(0),
                to: V::Var(1),
                predicate,
                equality: b(equality),
                evidence: b(evidence),
            }))))
        };
        let predicate = F::Equal(V::Var(2), V::Int(7));
        check(
            goal.clone(),
            transport(predicate.clone(), E::Assumption(0), E::Assumption(1)),
            true,
        );
        check(
            goal.clone(),
            transport(predicate.clone(), E::Refl, E::Assumption(1)),
            false,
        );
        check(
            goal.clone(),
            transport(predicate, E::Assumption(0), E::Assumption(0)),
            false,
        );
        check(
            goal,
            transport(
                F::Equal(V::Var(0), V::Int(7)),
                E::Assumption(0),
                E::Assumption(1),
            ),
            false,
        );
        // Nested quantifier must survive transport without capturing the
        // inserted term. Source and target compare independently.
        let transport = E::Transport {
            sort: Sort::Nat,
            from: V::Var(0),
            to: V::Var(1),
            predicate: all(Sort::Nat, F::Equal(V::Var(2), V::Var(3))),
            equality: b(E::Assumption(0)),
            evidence: b(E::Assumption(1)),
        };
        let goal = all(
            Sort::Nat,
            all(
                Sort::Nat,
                imp(
                    F::Equal(V::Var(0), V::Var(1)),
                    imp(
                        all(Sort::Nat, F::Equal(V::Var(0), V::Var(2))),
                        all(Sort::Nat, F::Equal(V::Var(1), V::Var(2))),
                    ),
                ),
            ),
        );
        check(goal, all_intro(all_intro(assume(assume(transport)))), true);
    }

    #[test]
    fn declarations_require_closed_ordered_checked_facts() {
        let d = def(
            0,
            Sort::Int,
            bin(BinaryOp::Add, V::Int(i64::MAX), V::Int(1)),
        );
        let p = F::Equal(V::Definition(id(0)), V::Int(i64::MIN));
        let t = theorem(1, p.clone(), E::Refl);
        agree(
            &[
                d.clone(),
                t.clone(),
                theorem(2, p.clone(), E::Theorem(id(1))),
            ],
            true,
        );
        agree(&[t.clone(), d.clone()], false);
        agree(&[d.clone(), theorem(0, F::True, E::Truth)], false);
        agree(&[d.clone(), theorem(1, F::True, E::Theorem(id(0)))], false);
        agree(
            &[
                theorem(0, F::True, E::Truth),
                def(1, Sort::Int, V::Definition(id(0))),
            ],
            false,
        );
        agree(&[def(0, Sort::Int, V::Definition(id(0)))], false);
        agree(
            &[
                def(0, Sort::Int, V::Definition(id(1))),
                def(1, Sort::Int, V::Definition(id(0))),
            ],
            false,
        );
        agree(&[def(0, Sort::Nat, V::Var(0))], false);
        agree(&[def(0, Sort::Nat, V::Int(0))], false);
        agree(&[theorem(0, F::False, E::Theorem(id(0)))], false);
        agree(
            &[
                theorem(0, F::False, E::Truth),
                theorem(1, F::False, E::Theorem(id(0))),
            ],
            false,
        );
        agree(
            &[
                theorem(0, F::True, E::Truth),
                theorem(
                    1,
                    F::True,
                    E::Theorem(DeclarationId {
                        module: [18; 32],
                        ordinal: 0,
                    }),
                ),
            ],
            false,
        );
        agree(&[d, t, theorem(2, F::True, E::Theorem(id(1)))], false);
    }

    #[test]
    fn bounded_deterministic_failure() {
        let decls = [theorem(0, F::True, E::Truth)];
        assert_eq!(
            check_declarations(
                &decls,
                Limits {
                    steps: 100,
                    depth: MAX_DEPTH + 1
                }
            ),
            Err(Error::InvalidLimits)
        );
        for _ in 0..2 {
            assert!(
                matches!(check_declarations(&decls,Limits { steps:1,depth:MAX_DEPTH }),
                Err(Error::InDeclaration {cause,..}) if *cause == Error::StepLimit)
            );
        }
        let deep = (0..MAX_DEPTH + 1).fold(F::True, |p, _| all(Sort::Nat, p));
        assert!(
            matches!(check_declarations(&[theorem(0,deep,E::Truth)],Limits::default()),
            Err(Error::InDeclaration {cause,..}) if *cause == Error::DepthLimit)
        );
        let deep = (0..MAX_DEPTH + 1).fold(E::Truth, |e, _| E::FalseElim(b(e)));
        assert!(
            matches!(check_declarations(&[theorem(0,F::True,deep)],Limits::default()),
            Err(Error::InDeclaration {cause,..}) if *cause == Error::DepthLimit)
        );
        let goal = all(Sort::Bool, F::Equal(V::Bool(true), V::Bool(true)));
        let proof = all_intro(cases(0, E::Refl, E::Refl));
        let decls = [theorem(0, goal, proof)];
        assert!(check_declarations(&decls, Limits::default()).is_ok());
        assert!(check_declarations(
            &decls,
            Limits {
                steps: 10,
                depth: MAX_DEPTH
            }
        )
        .is_err());
    }
    #[test]
    fn substitutions_and_global_budget_are_bounded() {
        let nested = |n, tail| (0..n).fold(tail, |a, _| V::If(b(V::Var(0)), b(a), b(V::Int(0))));
        let body = F::Equal(nested(5, V::Var(1)), nested(5, V::Var(1)));
        let witness = nested(5, V::Int(0));
        let instance = nested(5, witness.clone());
        let goal = all(Sort::Bool, F::Equal(instance.clone(), instance));
        let proof = all_intro(E::Instantiate {
            sort: Sort::Int,
            body,
            witness,
            universal: b(all_intro(E::Refl)),
        });
        check(goal.clone(), proof.clone(), true);
        assert!(check_declarations(
            &[theorem(0, goal, proof)],
            Limits {
                steps: 10000,
                depth: 8
            }
        )
        .is_err());

        // Inputs fit the depth bound; the substitution would create a term
        // too deep even though the requested goal itself is shallow.
        let goal = all(Sort::Bool, F::True);
        let witness = nested(5, V::Int(0));
        let body = and(
            F::Equal(nested(5, V::Var(1)), nested(5, V::Var(1))),
            F::True,
        );
        let proof = all_intro(E::AndRight {
            left: F::Equal(V::Int(0), V::Int(0)),
            conjunction: b(E::Instantiate {
                sort: Sort::Int,
                body,
                witness,
                universal: b(all_intro(E::AndIntro(b(E::Refl), b(E::Truth)))),
            }),
        });
        let decls = [theorem(0, goal, proof)];
        let limits = Limits {
            steps: 10000,
            depth: 9,
        };
        assert!(
            matches!(check_declarations(&decls,limits),Err(Error::InDeclaration {cause,..}) if *cause == Error::DepthLimit)
        );
        assert!(CheckedEnvironment::check_declarations(&decls, limits).is_err());

        // One budget for all declarations, never one allocation/search
        // allowance per theorem.
        let ds = [theorem(0, F::True, E::Truth), theorem(1, F::True, E::Truth)];
        let limits = Limits {
            steps: 4,
            depth: MAX_DEPTH,
        };
        assert!(check_declarations(&ds[..1], limits).is_ok());
        assert!(check_declarations(&ds, limits).is_err());
    }
    #[test]
    fn nested_cases_and_theorem_application() {
        let selected = V::If(
            b(V::Var(0)),
            b(V::Var(1)),
            b(V::Unary(UnaryOp::Not, b(V::Var(1)))),
        );
        let goal = all(
            Sort::Bool,
            all(
                Sort::Bool,
                F::Equal(selected, bin(BinaryOp::Eq, V::Var(0), V::Var(1))),
            ),
        );
        let proof = all_intro(all_intro(cases(
            0,
            cases(0, E::Refl, E::Refl),
            cases(0, E::Refl, E::Refl),
        )));
        check(goal, proof, true);

        let body = imp(
            F::Equal(V::Var(0), V::Int(3)),
            F::Equal(V::Var(0), V::Int(3)),
        );
        let generic = theorem(
            0,
            all(Sort::Int, body.clone()),
            all_intro(assume(E::Assumption(0))),
        );
        let instance = E::Instantiate {
            sort: Sort::Int,
            body,
            universal: b(E::Theorem(id(0))),
            witness: V::Int(3),
        };
        let apply = E::Apply {
            premise: F::Equal(V::Int(3), V::Int(3)),
            implication: b(instance),
            argument: b(E::Refl),
        };
        agree(
            &[
                generic.clone(),
                theorem(1, F::Equal(V::Int(3), V::Int(3)), apply.clone()),
            ],
            true,
        );
        agree(
            &[generic, theorem(1, F::Equal(V::Int(3), V::Int(4)), apply)],
            false,
        );
    }
}
