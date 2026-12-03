//! A small, verification-only evidence checker. See
//! `docs/native-verification/core-judgments.md` for judgments and limits.
//!
//! This module does not elaborate Mesh programs or certify model extraction.
//! Serde implementations describe raw, untrusted syntax, not checked facts.
//! Use the bounded replay decoder for the corresponding wire domain
//! (legacy or held symbolic String), not direct generic deserialization.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::ground_literal::{GroundStringEquality, GroundValue, StringLiteral, StringValue};
use crate::scalar::{BinaryOp, UnaryOp};
use serde::{Deserialize, Serialize};

/// Structural identity assigned by the admitted model, not a display name.
/// The caller must bind this identity to the actual checked declaration.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclarationId {
    pub module: [u8; 32],
    pub ordinal: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Sort {
    Bool,
    /// Signed 64-bit machine integers.
    Int,
    /// Mathematical naturals; this fragment admits u64 literals, not a
    /// finite-domain interpretation of the sort.
    Nat,
    /// Exact Unicode scalar sequences, represented by canonical UTF-8.
    /// Legacy Serde excludes it; only the held symbolic replay domain encodes it.
    #[serde(skip)]
    String,
}

// Serde syntax is raw, untrusted syntax, not checked evidence. Recursive
// deserialization of externally supplied bytes must go through the bounded
// preflight in proof_replay::ProofArtifact::decode, not directly through Serde.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Term {
    Bool(bool),
    Int(i64),
    Nat(u64),
    /// Absolute binder level, counting from the outermost term binder (0).
    Var(u32),
    Definition(DeclarationId),
    If(Box<Term>, Box<Term>, Box<Term>),
    Unary(UnaryOp, Box<Term>),
    Binary(BinaryOp, Box<Term>, Box<Term>),
    /// Bounded untrusted literal, independently validated by both checkers.
    #[serde(skip)]
    StringLiteral(StringLiteral),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Proposition {
    True,
    False,
    Equal(Term, Term),
    Forall(Sort, Box<Proposition>),
    Exists(Sort, Box<Proposition>),
    Implies(Box<Proposition>, Box<Proposition>),
    And(Box<Proposition>, Box<Proposition>),
    Or(Box<Proposition>, Box<Proposition>),
    /// Closed typed literal equality, excluded from the legacy
    /// first-order artifact format. The admitted closed source and
    /// replay fragment is kept distinct from symbolic String syntax.
    #[serde(skip)]
    GroundStringEqual(GroundStringEquality),
}

/// Evidence is checked against a requested proposition. Annotations in
/// elimination rules are themselves checked; they are not assertions.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Evidence {
    Truth,
    Refl,
    /// Absolute level in the separate implication/branch assumption context.
    Assumption(u32),
    Theorem(DeclarationId),
    ForallIntro(Box<Evidence>),
    ImpliesIntro(Box<Evidence>),
    AndIntro(Box<Evidence>, Box<Evidence>),
    OrLeft(Box<Evidence>),
    OrRight(Box<Evidence>),
    ExistsIntro {
        witness: Term,
        evidence: Box<Evidence>,
    },
    Apply {
        premise: Proposition,
        implication: Box<Evidence>,
        argument: Box<Evidence>,
    },
    Instantiate {
        sort: Sort,
        body: Proposition,
        universal: Box<Evidence>,
        witness: Term,
    },
    AndLeft {
        right: Proposition,
        conjunction: Box<Evidence>,
    },
    AndRight {
        left: Proposition,
        conjunction: Box<Evidence>,
    },
    OrElim {
        left: Proposition,
        right: Proposition,
        disjunction: Box<Evidence>,
        left_case: Box<Evidence>,
        right_case: Box<Evidence>,
    },
    FalseElim(Box<Evidence>),
    /// Equality transport along a predicate whose last binder has `sort`.
    Transport {
        sort: Sort,
        from: Term,
        to: Term,
        predicate: Proposition,
        equality: Box<Evidence>,
        evidence: Box<Evidence>,
    },
    /// Eliminate a Bool binder. Both branches use the original term
    /// context with this binder removed, all later levels shifted down,
    /// and the corresponding literal substituted in goal and assumptions.
    BoolCases {
        variable: u32,
        on_false: Box<Evidence>,
        on_true: Box<Evidence>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Declaration {
    Definition {
        id: DeclarationId,
        sort: Sort,
        body: Term,
    },
    Theorem {
        id: DeclarationId,
        proposition: Proposition,
        evidence: Evidence,
    },
}

impl Declaration {
    fn id(&self) -> DeclarationId {
        match self {
            Self::Definition { id, .. } | Self::Theorem { id, .. } => *id,
        }
    }
}

pub const MAX_DEPTH: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub steps: u64,
    pub depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 100_000,
            depth: MAX_DEPTH,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckError {
    InvalidLimits,
    StepLimit,
    DepthLimit,
    DuplicateDeclaration(DeclarationId),
    UnknownDeclaration(DeclarationId),
    WrongDeclarationKind(DeclarationId),
    UnboundVariable(u32),
    UnboundAssumption(u32),
    SortMismatch {
        expected: Sort,
        actual: Sort,
    },
    /// Executable scalar equality/inequality accepts only Bool or Int.
    UnsupportedScalarSort(Sort),
    RuleMismatch,
    GoalMismatch,
    InvalidGroundString,
    InDeclaration {
        id: DeclarationId,
        cause: Box<CheckError>,
    },
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for CheckError {}

type Result<T> = std::result::Result<T, CheckError>;

struct Budget {
    remaining: u64,
    depth: usize,
}

impl Budget {
    fn new(limits: Limits) -> Result<Self> {
        if limits.depth > MAX_DEPTH {
            return Err(CheckError::InvalidLimits);
        }
        Ok(Self {
            remaining: limits.steps,
            depth: limits.depth,
        })
    }

    fn visit(&mut self, depth: usize) -> Result<()> {
        if depth > self.depth {
            return Err(CheckError::DepthLimit);
        }
        self.charge(1)
    }

    fn charge(&mut self, cost: u64) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(cost)
            .ok_or(CheckError::StepLimit)?;
        Ok(())
    }
}

enum CheckedDeclaration {
    Definition(Sort, Term),
    Theorem(Proposition),
}

/// Only successfully checked, dependency-ordered declarations can enter this
/// environment. There is no public constructor for unchecked theorem facts.
#[derive(Default)]
pub struct CheckedEnvironment {
    declarations: BTreeMap<DeclarationId, CheckedDeclaration>,
}

impl CheckedEnvironment {
    /// Check a whole environment, with one shared budget. A declaration can
    /// reference only earlier declarations: forward, cyclic and self references
    /// fail rather than becoming assumptions.
    pub fn check_declarations(declarations: &[Declaration], limits: Limits) -> Result<Self> {
        let mut env = Self::default();
        let mut budget = Budget::new(limits)?;
        for declaration in declarations {
            let id = declaration.id();
            let checked = (|| {
                budget.visit(0)?;
                if env.declarations.contains_key(&id) {
                    return Err(CheckError::DuplicateDeclaration(id));
                }
                let mut checker = Checker::new(&env, &mut budget);
                match declaration {
                    Declaration::Definition { sort, body, .. } => Ok(
                        CheckedDeclaration::Definition(*sort, checker.typed_term(body, *sort, 0)?),
                    ),
                    Declaration::Theorem {
                        proposition,
                        evidence,
                        ..
                    } => {
                        let goal = checker.proposition(proposition, 0)?;
                        checker.evidence(&goal, evidence, 0)?;
                        Ok(CheckedDeclaration::Theorem(goal))
                    }
                }
            })()
            .map_err(|cause| CheckError::InDeclaration {
                id,
                cause: Box::new(cause),
            })?;
            env.declarations.insert(id, checked);
        }
        Ok(env)
    }

    /// Validate a closed requested proposition and check evidence against it.
    /// Both variable and assumption contexts start empty on every call.
    pub fn check(
        &self,
        proposition: &Proposition,
        evidence: &Evidence,
        limits: Limits,
    ) -> Result<()> {
        let mut budget = Budget::new(limits)?;
        let mut checker = Checker::new(self, &mut budget);
        let goal = checker.proposition(proposition, 0)?;
        checker.evidence(&goal, evidence, 0)
    }
}

struct Checker<'a> {
    env: &'a CheckedEnvironment,
    budget: &'a mut Budget,
    variables: Vec<Sort>,
    // Assumptions retain the term-context size in which they were formed.
    assumptions: Assumptions,
}

// A pending goal is either a borrowed subtree of the initial checked
// proposition or a view into a shared, checker-generated proposition. Child
// views retain the root without cloning any proposition nodes (or charging
// extra budget visits). Paths are bounded by the checked proof depth.
#[derive(Clone)]
enum Goal<'g> {
    Borrowed(&'g Proposition),
    Owned {
        root: Rc<Proposition>,
        path: Vec<GoalChild>,
    },
}

#[derive(Clone, Copy)]
enum GoalChild {
    Body,
    Left,
    Right,
}

impl GoalChild {
    fn select(self, prop: &Proposition) -> &Proposition {
        match (self, prop) {
            (Self::Body, Proposition::Forall(_, body) | Proposition::Exists(_, body)) => body,
            (
                Self::Left,
                Proposition::Implies(a, _) | Proposition::And(a, _) | Proposition::Or(a, _),
            )
            | (
                Self::Right,
                Proposition::Implies(_, a) | Proposition::And(_, a) | Proposition::Or(_, a),
            ) => a,
            _ => unreachable!("child of a matched goal"),
        }
    }
}

impl<'g> Goal<'g> {
    fn owned(prop: Proposition) -> Self {
        Self::Owned {
            root: Rc::new(prop),
            path: Vec::new(),
        }
    }

    fn get(&self) -> &Proposition {
        match self {
            Self::Borrowed(prop) => prop,
            Self::Owned { root, path } => {
                path.iter().fold(root.as_ref(), |p, child| child.select(p))
            }
        }
    }

    fn child(&self, child: GoalChild) -> Self {
        match self {
            Self::Borrowed(prop) => Self::Borrowed(child.select(prop)),
            Self::Owned { root, path } => {
                let mut path = path.clone();
                path.push(child);
                Self::Owned {
                    root: Rc::clone(root),
                    path,
                }
            }
        }
    }
}

type Assumptions = Vec<(usize, Proposition)>;

// LIFO continuations preserve depth-first, left-to-right judgment order.
// Scope entries are queued only when they are actually entered, and are
// unwound on failure as well as on success.
enum Continuation<'g, 'p> {
    Check(Goal<'g>, &'p Evidence, usize),
    UnderAssumption(Proposition, Goal<'g>, &'p Evidence, usize),
    BoolCase(u32, bool, Goal<'g>, &'p Evidence, usize),
    PopVariable,
    PopAssumption,
    RestoreContexts(Vec<Sort>, Assumptions),
}

fn expect_sort(actual: Sort, expected: Sort) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(CheckError::SortMismatch { expected, actual })
    }
}

fn reduce_if(condition: Term, yes: Term, no: Term) -> Term {
    match condition {
        Term::Bool(true) => yes,
        Term::Bool(false) => no,
        _ => Term::If(Box::new(condition), Box::new(yes), Box::new(no)),
    }
}

// These reductions apply only to well-typed normal forms. No algebraic
// rewriting or short-circuit erasure of open operands is performed.
fn reduce_unary(op: UnaryOp, arg: Term) -> Term {
    match (op, arg) {
        (UnaryOp::Neg, Term::Int(n)) => Term::Int(n.wrapping_neg()),
        (UnaryOp::Not, Term::Bool(b)) => Term::Bool(!b),
        (_, arg) => Term::Unary(op, Box::new(arg)),
    }
}

fn reduce_binary(op: BinaryOp, lhs: Term, rhs: Term) -> Term {
    use BinaryOp::*;
    use Term::{Bool, Int};
    match (op, lhs, rhs) {
        (Eq, Int(a), Int(b)) => Bool(a == b),
        (Eq, Bool(a), Bool(b)) => Bool(a == b),
        (NotEq, Int(a), Int(b)) => Bool(a != b),
        (NotEq, Bool(a), Bool(b)) => Bool(a != b),
        (And, Bool(a), Bool(b)) => Bool(a && b),
        (Or, Bool(a), Bool(b)) => Bool(a || b),
        (Add, Int(a), Int(b)) => Int(a.wrapping_add(b)),
        (Sub, Int(a), Int(b)) => Int(a.wrapping_sub(b)),
        (Mul, Int(a), Int(b)) => Int(a.wrapping_mul(b)),
        (Lt, Int(a), Int(b)) => Bool(a < b),
        (Gt, Int(a), Int(b)) => Bool(a > b),
        (LtEq, Int(a), Int(b)) => Bool(a <= b),
        (GtEq, Int(a), Int(b)) => Bool(a >= b),
        (_, lhs, rhs) => Term::Binary(op, Box::new(lhs), Box::new(rhs)),
    }
}

// Transform only validated, definition-free normal forms. Levels in a
// replacement term refer solely to outer binders, so insertion needs no lift.
#[derive(Clone, Copy)]
enum Transform<'a> {
    Copy,
    Weaken { at: u32, by: u32 },
    Substitute { at: u32, with: &'a Term },
}

fn transform_term(
    budget: &mut Budget,
    term: &Term,
    transform: Transform<'_>,
    depth: usize,
) -> Result<Term> {
    budget.visit(depth)?;
    Ok(match term {
        Term::Bool(value) => Term::Bool(*value),
        Term::Int(value) => Term::Int(*value),
        Term::Nat(value) => Term::Nat(*value),
        Term::StringLiteral(value) => {
            // Normal forms are already validated. Charge literal bytes
            // before copying because later structural comparison scans them.
            budget.charge(value.byte_cost())?;
            Term::StringLiteral(value.clone())
        }
        Term::Var(level) => match transform {
            Transform::Weaken { at, by } if *level >= at => Term::Var(level + by),
            Transform::Substitute { at, with } if *level == at => {
                transform_term(budget, with, Transform::Copy, depth)?
            }
            Transform::Substitute { at, .. } if *level > at => Term::Var(level - 1),
            _ => Term::Var(*level),
        },
        // Only normalized, checked terms may reach this helper.
        Term::Definition(id) => return Err(CheckError::UnknownDeclaration(*id)),
        Term::If(c, a, b) => reduce_if(
            transform_term(budget, c, transform, depth + 1)?,
            transform_term(budget, a, transform, depth + 1)?,
            transform_term(budget, b, transform, depth + 1)?,
        ),
        Term::Unary(op, arg) => {
            reduce_unary(*op, transform_term(budget, arg, transform, depth + 1)?)
        }
        Term::Binary(op, lhs, rhs) => reduce_binary(
            *op,
            transform_term(budget, lhs, transform, depth + 1)?,
            transform_term(budget, rhs, transform, depth + 1)?,
        ),
    })
}

// Closed literals are unaffected by weakening/substitution. Charge bytes
// even for shallow copies because same_prop compares the resulting normal
// form. Keep literal work out of the recursive proposition frames.
fn copy_ground_string(
    budget: &mut Budget,
    eq: &GroundStringEquality,
    depth: usize,
) -> Result<Proposition> {
    budget.visit(depth + 1)?;
    budget.visit(depth + 1)?;
    budget.charge(eq.byte_cost())?;
    Ok(Proposition::GroundStringEqual(eq.clone()))
}

fn transform_prop(
    budget: &mut Budget,
    proposition: &Proposition,
    transform: Transform<'_>,
    depth: usize,
) -> Result<Proposition> {
    budget.visit(depth)?;
    let mut sub = |p: &Proposition| transform_prop(budget, p, transform, depth + 1).map(Box::new);
    Ok(match proposition {
        Proposition::True => Proposition::True,
        Proposition::False => Proposition::False,
        Proposition::GroundStringEqual(eq) => return copy_ground_string(budget, eq, depth),
        Proposition::Equal(a, b) => Proposition::Equal(
            transform_term(budget, a, transform, depth + 1)?,
            transform_term(budget, b, transform, depth + 1)?,
        ),
        Proposition::Forall(sort, body) => Proposition::Forall(*sort, sub(body)?),
        Proposition::Exists(sort, body) => Proposition::Exists(*sort, sub(body)?),
        Proposition::Implies(a, b) => Proposition::Implies(sub(a)?, sub(b)?),
        Proposition::And(a, b) => Proposition::And(sub(a)?, sub(b)?),
        Proposition::Or(a, b) => Proposition::Or(sub(a)?, sub(b)?),
    })
}

impl<'a> Checker<'a> {
    fn new(env: &'a CheckedEnvironment, budget: &'a mut Budget) -> Self {
        Self {
            env,
            budget,
            variables: Vec::new(),
            assumptions: Vec::new(),
        }
    }

    fn typed_term(&mut self, term: &Term, sort: Sort, depth: usize) -> Result<Term> {
        let (actual, term) = self.term(term, depth)?;
        expect_sort(actual, sort)?;
        Ok(term)
    }

    fn term(&mut self, term: &Term, depth: usize) -> Result<(Sort, Term)> {
        self.budget.visit(depth)?;
        Ok(match term {
            Term::Bool(value) => (Sort::Bool, Term::Bool(*value)),
            Term::Int(value) => (Sort::Int, Term::Int(*value)),
            Term::Nat(value) => (Sort::Nat, Term::Nat(*value)),
            Term::StringLiteral(value) => {
                self.budget.charge(value.byte_cost())?;
                StringValue::from_utf8(value.bytes())
                    .map_err(|_| CheckError::InvalidGroundString)?;
                (Sort::String, Term::StringLiteral(value.clone()))
            }
            Term::Var(level) => (
                *self
                    .variables
                    .get(*level as usize)
                    .ok_or(CheckError::UnboundVariable(*level))?,
                Term::Var(*level),
            ),
            Term::Definition(id) => match self.env.declarations.get(id) {
                Some(CheckedDeclaration::Definition(sort, value)) => (
                    *sort,
                    transform_term(self.budget, value, Transform::Copy, depth)?,
                ),
                Some(_) => return Err(CheckError::WrongDeclarationKind(*id)),
                None => return Err(CheckError::UnknownDeclaration(*id)),
            },
            // Check both branches, even when the condition is constant.
            Term::If(c, a, b) => {
                let c = self.typed_term(c, Sort::Bool, depth + 1)?;
                let (sort, a) = self.term(a, depth + 1)?;
                let b = self.typed_term(b, sort, depth + 1)?;
                (sort, reduce_if(c, a, b))
            }
            Term::Unary(op, arg) => {
                let sort = match op {
                    UnaryOp::Neg => Sort::Int,
                    UnaryOp::Not => Sort::Bool,
                };
                let arg = self.typed_term(arg, sort, depth + 1)?;
                (sort, reduce_unary(*op, arg))
            }
            Term::Binary(op, lhs, rhs) => {
                use BinaryOp::*;
                let (lhs_sort, lhs) = self.term(lhs, depth + 1)?;
                let output = match op {
                    Eq | NotEq => {
                        if !matches!(lhs_sort, Sort::Bool | Sort::Int) {
                            return Err(CheckError::UnsupportedScalarSort(lhs_sort));
                        }
                        Sort::Bool
                    }
                    And | Or => {
                        expect_sort(lhs_sort, Sort::Bool)?;
                        Sort::Bool
                    }
                    Add | Sub | Mul => {
                        expect_sort(lhs_sort, Sort::Int)?;
                        Sort::Int
                    }
                    Lt | Gt | LtEq | GtEq => {
                        expect_sort(lhs_sort, Sort::Int)?;
                        Sort::Bool
                    }
                };
                let rhs = self.typed_term(rhs, lhs_sort, depth + 1)?;
                (output, reduce_binary(*op, lhs, rhs))
            }
        })
    }

    fn quantified_body(
        &mut self,
        sort: Sort,
        body: &Proposition,
        depth: usize,
    ) -> Result<Proposition> {
        self.variables.push(sort);
        let result = self.proposition(body, depth);
        self.variables.pop();
        result
    }

    fn ground_string_proposition(
        &mut self,
        eq: &GroundStringEquality,
        depth: usize,
    ) -> Result<Proposition> {
        self.budget.visit(depth + 1)?;
        self.budget.visit(depth + 1)?;
        self.budget.charge(eq.byte_cost())?;
        let (a, b) = eq.operands();
        StringValue::from_utf8(a).map_err(|_| CheckError::InvalidGroundString)?;
        StringValue::from_utf8(b).map_err(|_| CheckError::InvalidGroundString)?;
        Ok(Proposition::GroundStringEqual(eq.clone()))
    }

    fn ground_string_refl(&mut self, eq: &GroundStringEquality) -> Result<()> {
        // Revalidate and compare; charge both traversals before doing work.
        self.budget.charge(eq.byte_cost() * 2)?;
        let (a, b) = eq.operands();
        let a = GroundValue::String(
            StringValue::from_utf8(a).map_err(|_| CheckError::InvalidGroundString)?,
        );
        let b = GroundValue::String(
            StringValue::from_utf8(b).map_err(|_| CheckError::InvalidGroundString)?,
        );
        match a.checked_eq(b) {
            Ok(true) => Ok(()),
            _ => Err(CheckError::GoalMismatch),
        }
    }

    fn proposition(&mut self, prop: &Proposition, depth: usize) -> Result<Proposition> {
        self.budget.visit(depth)?;
        Ok(match prop {
            Proposition::True => Proposition::True,
            Proposition::False => Proposition::False,
            Proposition::GroundStringEqual(eq) => return self.ground_string_proposition(eq, depth),
            Proposition::Equal(a, b) => {
                let (sort, a) = self.term(a, depth + 1)?;
                Proposition::Equal(a, self.typed_term(b, sort, depth + 1)?)
            }
            Proposition::Forall(sort, body) => Proposition::Forall(
                *sort,
                Box::new(self.quantified_body(*sort, body, depth + 1)?),
            ),
            Proposition::Exists(sort, body) => Proposition::Exists(
                *sort,
                Box::new(self.quantified_body(*sort, body, depth + 1)?),
            ),
            Proposition::Implies(a, b) => Proposition::Implies(
                Box::new(self.proposition(a, depth + 1)?),
                Box::new(self.proposition(b, depth + 1)?),
            ),
            Proposition::And(a, b) => Proposition::And(
                Box::new(self.proposition(a, depth + 1)?),
                Box::new(self.proposition(b, depth + 1)?),
            ),
            Proposition::Or(a, b) => Proposition::Or(
                Box::new(self.proposition(a, depth + 1)?),
                Box::new(self.proposition(b, depth + 1)?),
            ),
        })
    }

    fn copy_prop(&mut self, prop: &Proposition, depth: usize) -> Result<Proposition> {
        transform_prop(self.budget, prop, Transform::Copy, depth)
    }

    fn instantiate(
        &mut self,
        body: &Proposition,
        witness: &Term,
        depth: usize,
    ) -> Result<Proposition> {
        transform_prop(
            self.budget,
            body,
            Transform::Substitute {
                at: self.variables.len() as u32,
                with: witness,
            },
            depth,
        )
    }

    // The traversal charges structural comparison against the budget before
    // invoking derived Eq on the bounded normal forms. No unchecked tree is
    // compared or cloned.
    fn same_prop(&mut self, actual: &Proposition, goal: &Proposition) -> Result<()> {
        let _ = self.copy_prop(actual, 0)?;
        if actual == goal {
            Ok(())
        } else {
            Err(CheckError::GoalMismatch)
        }
    }

    fn bool_case<'g, 'p>(
        &mut self,
        variable: u32,
        value: bool,
        goal: Goal<'g>,
        proof: &'p Evidence,
        depth: usize,
        stack: &mut Vec<Continuation<'g, 'p>>,
    ) -> Result<()> {
        let literal = Term::Bool(value);
        let specialize = Transform::Substitute {
            at: variable,
            with: &literal,
        };
        let goal = transform_prop(self.budget, goal.get(), specialize, 0)?;
        let mut variables = self.variables.clone();
        variables.remove(variable as usize);
        let mut assumptions = Vec::with_capacity(self.assumptions.len());
        for (at, prop) in &self.assumptions {
            // A premise formed before this binder was introduced may
            // contain its own quantified variable at the same level.
            // Such a variable is not the split variable.
            let (at, transform) = if *at > variable as usize {
                (at - 1, specialize)
            } else {
                (*at, Transform::Copy)
            };
            assumptions.push((at, transform_prop(self.budget, prop, transform, 0)?));
        }
        // Enter the specialized contexts only after all transformations
        // succeed. Save the original contexts for the sibling/enclosing proof.
        stack.push(Continuation::RestoreContexts(
            std::mem::replace(&mut self.variables, variables),
            std::mem::replace(&mut self.assumptions, assumptions),
        ));
        stack.push(Continuation::Check(Goal::owned(goal), proof, depth));
        Ok(())
    }

    fn restore(&mut self, continuation: Continuation<'_, '_>) {
        match continuation {
            Continuation::PopVariable => {
                self.variables.pop();
            }
            Continuation::PopAssumption => {
                self.assumptions.pop();
            }
            Continuation::RestoreContexts(variables, assumptions) => {
                self.variables = variables;
                self.assumptions = assumptions;
            }
            // Pending subjudgments have not entered a scope.
            Continuation::Check(..)
            | Continuation::UnderAssumption(..)
            | Continuation::BoolCase(..) => {}
        }
    }

    fn evidence(&mut self, goal: &Proposition, proof: &Evidence, depth: usize) -> Result<()> {
        let mut stack = vec![Continuation::Check(Goal::Borrowed(goal), proof, depth)];
        let result = self.run_evidence(&mut stack);
        // A failed judgment must not leave any entered scope in the checker.
        while let Some(continuation) = stack.pop() {
            self.restore(continuation);
        }
        result
    }

    fn run_evidence<'g, 'p>(&mut self, stack: &mut Vec<Continuation<'g, 'p>>) -> Result<()> {
        while let Some(continuation) = stack.pop() {
            match continuation {
                Continuation::Check(goal, proof, depth) => {
                    self.evidence_step(goal, proof, depth, stack)?;
                }
                Continuation::UnderAssumption(premise, goal, proof, depth) => {
                    self.assumptions.push((self.variables.len(), premise));
                    stack.push(Continuation::PopAssumption);
                    stack.push(Continuation::Check(goal, proof, depth));
                }
                Continuation::BoolCase(variable, value, goal, proof, depth) => {
                    self.bool_case(variable, value, goal, proof, depth, stack)?;
                }
                restore => self.restore(restore),
            }
        }
        Ok(())
    }

    fn evidence_step<'g, 'p>(
        &mut self,
        goal: Goal<'g>,
        proof: &'p Evidence,
        depth: usize,
        stack: &mut Vec<Continuation<'g, 'p>>,
    ) -> Result<()> {
        use Continuation::{Check, UnderAssumption};
        use GoalChild::{Body, Left, Right};
        self.budget.visit(depth)?;
        let next = depth + 1;
        match (proof, goal.get()) {
            (Evidence::Truth, Proposition::True) => Ok(()),
            (Evidence::Refl, Proposition::GroundStringEqual(eq)) => self.ground_string_refl(eq),
            (Evidence::Refl, Proposition::Equal(a, b)) => {
                let _ = transform_term(self.budget, a, Transform::Copy, 0)?;
                if a == b {
                    Ok(())
                } else {
                    Err(CheckError::GoalMismatch)
                }
            }
            (Evidence::Assumption(level), _) => {
                let (at, prop) = self
                    .assumptions
                    .get(*level as usize)
                    .ok_or(CheckError::UnboundAssumption(*level))?;
                let prop = transform_prop(
                    self.budget,
                    prop,
                    Transform::Weaken {
                        at: *at as u32,
                        by: (self.variables.len() - at) as u32,
                    },
                    0,
                )?;
                self.same_prop(&prop, goal.get())
            }
            (Evidence::Theorem(id), _) => {
                let prop = match self.env.declarations.get(id) {
                    Some(CheckedDeclaration::Theorem(prop)) => prop,
                    Some(_) => return Err(CheckError::WrongDeclarationKind(*id)),
                    None => return Err(CheckError::UnknownDeclaration(*id)),
                };
                let telescope = transform_prop(
                    self.budget,
                    prop,
                    Transform::Weaken {
                        at: 0,
                        by: self.variables.len() as u32,
                    },
                    0,
                )?;
                self.same_prop(&telescope, goal.get())
            }
            (Evidence::ForallIntro(body), Proposition::Forall(sort, _)) => {
                self.variables.push(*sort);
                stack.push(Continuation::PopVariable);
                stack.push(Check(goal.child(Body), body, next));
                Ok(())
            }
            (Evidence::ImpliesIntro(body), Proposition::Implies(premise, _)) => {
                let premise = self.copy_prop(premise, 0)?;
                stack.push(UnderAssumption(premise, goal.child(Right), body, next));
                Ok(())
            }
            (Evidence::AndIntro(a, b), Proposition::And(_, _)) => {
                stack.push(Check(goal.child(Right), b, next));
                stack.push(Check(goal.child(Left), a, next));
                Ok(())
            }
            (Evidence::OrLeft(body), Proposition::Or(_, _)) => {
                stack.push(Check(goal.child(Left), body, next));
                Ok(())
            }
            (Evidence::OrRight(body), Proposition::Or(_, _)) => {
                stack.push(Check(goal.child(Right), body, next));
                Ok(())
            }
            (Evidence::ExistsIntro { witness, evidence }, Proposition::Exists(sort, body)) => {
                let witness = self.typed_term(witness, *sort, 0)?;
                let body = self.instantiate(body, &witness, 0)?;
                stack.push(Check(Goal::owned(body), evidence, next));
                Ok(())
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
                let conclusion = self.copy_prop(goal.get(), 1)?;
                let implication_goal = Goal::owned(Proposition::Implies(
                    Box::new(premise),
                    Box::new(conclusion),
                ));
                stack.push(Check(implication_goal.child(Left), argument, next));
                stack.push(Check(implication_goal, implication, next));
                Ok(())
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
                let body = self.quantified_body(*sort, body, 1)?;
                let witness = self.typed_term(witness, *sort, 0)?;
                let instance = self.instantiate(&body, &witness, 0)?;
                self.same_prop(&instance, goal.get())?;
                stack.push(Check(
                    Goal::owned(Proposition::Forall(*sort, Box::new(body))),
                    universal,
                    next,
                ));
                Ok(())
            }
            (Evidence::AndLeft { right, conjunction }, _) => {
                let right = self.proposition(right, 1)?;
                let left = self.copy_prop(goal.get(), 1)?;
                stack.push(Check(
                    Goal::owned(Proposition::And(Box::new(left), Box::new(right))),
                    conjunction,
                    next,
                ));
                Ok(())
            }
            (Evidence::AndRight { left, conjunction }, _) => {
                let left = self.proposition(left, 1)?;
                let right = self.copy_prop(goal.get(), 1)?;
                stack.push(Check(
                    Goal::owned(Proposition::And(Box::new(left), Box::new(right))),
                    conjunction,
                    next,
                ));
                Ok(())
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
                let disjunction_goal = Proposition::Or(
                    Box::new(self.copy_prop(&left, 1)?),
                    Box::new(self.copy_prop(&right, 1)?),
                );
                stack.push(UnderAssumption(right, goal.clone(), right_case, next));
                stack.push(UnderAssumption(left, goal, left_case, next));
                stack.push(Check(Goal::owned(disjunction_goal), disjunction, next));
                Ok(())
            }
            (Evidence::FalseElim(evidence), _) => {
                stack.push(Check(Goal::Borrowed(&Proposition::False), evidence, next));
                Ok(())
            }
            (
                Evidence::BoolCases {
                    variable,
                    on_false,
                    on_true,
                },
                _,
            ) => {
                let sort = *self
                    .variables
                    .get(*variable as usize)
                    .ok_or(CheckError::UnboundVariable(*variable))?;
                expect_sort(sort, Sort::Bool)?;
                stack.push(Continuation::BoolCase(
                    *variable,
                    true,
                    goal.clone(),
                    on_true,
                    next,
                ));
                stack.push(Continuation::BoolCase(
                    *variable, false, goal, on_false, next,
                ));
                Ok(())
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
                let from = self.typed_term(from, *sort, 1)?;
                let to = self.typed_term(to, *sort, 1)?;
                let predicate = self.quantified_body(*sort, predicate, 0)?;
                let source = self.instantiate(&predicate, &from, 0)?;
                let target = self.instantiate(&predicate, &to, 0)?;
                self.same_prop(&target, goal.get())?;
                stack.push(Check(Goal::owned(source), evidence, next));
                stack.push(Check(
                    Goal::owned(Proposition::Equal(from, to)),
                    equality,
                    next,
                ));
                Ok(())
            }
            _ => Err(CheckError::RuleMismatch),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod symbolic_string_tests;
