//! Experimental, bounded list result-law checker. See the list-proof judgments
//! document for the admitted fragment and extraction trust boundary.
//! Serde traits encode raw syntax only; untrusted replay bytes must be
//! decoded through the bounded, checked list replay API.
use crate::scalar::{BinaryOp, UnaryOp};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Type {
    Bool,
    Int,
    Unit,
    List(Box<Type>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Term {
    Bool(bool),
    Int(i64),
    Unit,
    Var(u32),
    Unary(UnaryOp, Box<Term>),
    Binary(BinaryOp, Box<Term>, Box<Term>),
    If(Box<Term>, Box<Term>, Box<Term>),
    Let {
        value: Box<Term>,
        body: Box<Term>,
    },
    Nil(Type),
    Cons(Box<Term>, Box<Term>),
    Concat(Box<Term>, Box<Term>),
    MatchList {
        subject: Box<Term>,
        nil: Box<Term>,
        cons: Box<Term>,
    },
    Call {
        definition: u32,
        args: Vec<Term>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub params: Vec<Type>,
    pub result: Type,
    pub body: Term,
    pub decreasing: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub params: Vec<Type>,
    pub actual: Term,
    pub expected: Term,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Evidence {
    Refl,
    Assumption(u32),
    ConsCongruence {
        head: Term,
        hypothesis: u32,
    },
    CasesBool {
        variable: u32,
        on_false: Box<Evidence>,
        on_true: Box<Evidence>,
    },
    InductionList {
        variable: u32,
        nil: Box<Evidence>,
        cons: Box<Evidence>,
    },
}

pub const MAX_DEPTH: usize = 128;
const MAX_CONTEXT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    InvalidLimits,
    StepLimit,
    DepthLimit,
    ContextLimit,
    UnboundVariable(u32),
    UnknownDefinition(u32),
    InvalidDecreasingArgument,
    NondecreasingCall(u32),
    ArityMismatch,
    TypeMismatch,
    UnsupportedScalarType,
    UnboundAssumption(u32),
    GoalMismatch,
    AlreadySpecialized(u32),
    DependentAssumption(u32),
}
impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for CheckError {}
type Result<T> = std::result::Result<T, CheckError>;

struct Budget {
    steps: u64,
    depth: usize,
}
impl Budget {
    fn visit(&mut self, depth: usize) -> Result<()> {
        if depth > self.depth {
            return Err(CheckError::DepthLimit);
        }
        self.steps = self.steps.checked_sub(1).ok_or(CheckError::StepLimit)?;
        Ok(())
    }
    fn ty(&mut self, ty: &Type, depth: usize) -> Result<()> {
        self.visit(depth)?;
        if let Type::List(element) = ty {
            self.ty(element, depth + 1)?;
        }
        Ok(())
    }
    fn types(&mut self, types: &[Type]) -> Result<()> {
        if types.len() > MAX_CONTEXT {
            return Err(CheckError::ContextLimit);
        }
        for ty in types {
            self.ty(ty, 0)?;
        }
        Ok(())
    }
}

// A provenance judgment relative to the current definition's designated
// parameter. Unknown values never become strict solely through their type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Unknown,
    Root,
    Strict,
}
impl Origin {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Strict, Self::Strict) => Self::Strict,
            (Self::Root | Self::Strict, Self::Root | Self::Strict) => Self::Root,
            _ => Self::Unknown,
        }
    }
    fn tail(self) -> Self {
        match self {
            Self::Unknown => Self::Unknown,
            _ => Self::Strict,
        }
    }
}

fn require(actual: &Type, expected: &Type) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(CheckError::TypeMismatch)
    }
}
fn element(ty: &Type) -> Result<&Type> {
    match ty {
        Type::List(inner) => Ok(inner),
        _ => Err(CheckError::TypeMismatch),
    }
}

struct Checker<'a> {
    defs: &'a [Definition],
    budget: Budget,
}
impl Checker<'_> {
    // Validate independently of evaluation, including every inactive arm.
    // `visible` is exclusive except that the current definition may call
    // itself with a checked, strictly decreasing argument.
    fn infer(
        &mut self,
        t: &Term,
        ctx: &mut Vec<(Type, Origin)>,
        visible: usize,
        current: Option<usize>,
        depth: usize,
    ) -> Result<(Type, Origin)> {
        self.budget.visit(depth)?;
        if ctx.len() > MAX_CONTEXT {
            return Err(CheckError::ContextLimit);
        }
        use Term::*;
        let unknown = Origin::Unknown;
        let result = match t {
            Bool(_) => (Type::Bool, unknown),
            Int(_) => (Type::Int, unknown),
            Unit => (Type::Unit, unknown),
            Var(i) => {
                let (ty, origin) = ctx
                    .get(*i as usize)
                    .ok_or(CheckError::UnboundVariable(*i))?;
                self.budget.ty(ty, 0)?;
                (ty.clone(), *origin)
            }
            Unary(op, a) => {
                let ty = match op {
                    UnaryOp::Neg => Type::Int,
                    UnaryOp::Not => Type::Bool,
                };
                require(&self.infer(a, ctx, visible, current, depth + 1)?.0, &ty)?;
                (ty, unknown)
            }
            Binary(op, a, b) => {
                use BinaryOp::*;
                let (lhs, _) = self.infer(a, ctx, visible, current, depth + 1)?;
                let (rhs, _) = self.infer(b, ctx, visible, current, depth + 1)?;
                require(&lhs, &rhs)?;
                let out = match op {
                    Eq | NotEq if matches!(lhs, Type::Int | Type::Bool) => Type::Bool,
                    And | Or if lhs == Type::Bool => Type::Bool,
                    Add | Sub | Mul if lhs == Type::Int => Type::Int,
                    Lt | Gt | LtEq | GtEq if lhs == Type::Int => Type::Bool,
                    _ => return Err(CheckError::UnsupportedScalarType),
                };
                (out, unknown)
            }
            If(c, a, b) => {
                require(
                    &self.infer(c, ctx, visible, current, depth + 1)?.0,
                    &Type::Bool,
                )?;
                let (a, oa) = self.infer(a, ctx, visible, current, depth + 1)?;
                let (b, ob) = self.infer(b, ctx, visible, current, depth + 1)?;
                require(&a, &b)?;
                (a, oa.join(ob))
            }
            Let { value, body } => {
                let v = self.infer(value, ctx, visible, current, depth + 1)?;
                ctx.push(v);
                let result = self.infer(body, ctx, visible, current, depth + 1);
                ctx.pop();
                result?
            }
            Nil(ty) => {
                self.budget.ty(ty, 1)?;
                (Type::List(Box::new(ty.clone())), unknown)
            }
            Cons(h, t) => {
                let (h, _) = self.infer(h, ctx, visible, current, depth + 1)?;
                let (t, _) = self.infer(t, ctx, visible, current, depth + 1)?;
                require(&h, element(&t)?)?;
                (t, unknown)
            }
            Concat(a, b) => {
                let (a, _) = self.infer(a, ctx, visible, current, depth + 1)?;
                let (b, _) = self.infer(b, ctx, visible, current, depth + 1)?;
                element(&a)?;
                require(&a, &b)?;
                (a, unknown)
            }
            MatchList { subject, nil, cons } => {
                let (list, origin) = self.infer(subject, ctx, visible, current, depth + 1)?;
                let head = element(&list)?.clone();
                let (base, ob) = self.infer(nil, ctx, visible, current, depth + 1)?;
                ctx.push((head, unknown));
                ctx.push((list, origin.tail()));
                let step = self.infer(cons, ctx, visible, current, depth + 1);
                ctx.pop();
                ctx.pop();
                let (step, os) = step?;
                require(&base, &step)?;
                (base, ob.join(os))
            }
            Call { definition, args } => {
                let id = *definition as usize;
                let recursive = current == Some(id);
                if id >= visible && !recursive {
                    return Err(CheckError::UnknownDefinition(*definition));
                }
                let def = self
                    .defs
                    .get(id)
                    .ok_or(CheckError::UnknownDefinition(*definition))?;
                if args.len() != def.params.len() {
                    return Err(CheckError::ArityMismatch);
                }
                let decreasing = if recursive {
                    Some(
                        def.decreasing
                            .ok_or(CheckError::NondecreasingCall(*definition))?
                            as usize,
                    )
                } else {
                    None
                };
                for (i, (arg, ty)) in args.iter().zip(&def.params).enumerate() {
                    let (actual, origin) = self.infer(arg, ctx, visible, current, depth + 1)?;
                    require(&actual, ty)?;
                    if decreasing == Some(i) && origin != Origin::Strict {
                        return Err(CheckError::NondecreasingCall(*definition));
                    }
                }
                self.budget.ty(&def.result, 0)?;
                (def.result.clone(), unknown)
            }
        };
        self.budget.ty(&result.0, 0)?;
        Ok(result)
    }
}

// Rename/free-variable substitution on well-typed terms. Absolute levels >=
// `old` are local binders. A replacement is expressed in the destination
// outer context of length `new`; weaken its local binders on insertion below
// other binders. The same visitor meters copies, including replacements.
fn remap<'a>(
    b: &mut Budget,
    t: &Term,
    old: usize,
    new: usize,
    inner: usize,
    lookup: &dyn Fn(u32) -> Option<&'a Term>,
    depth: usize,
) -> Result<Term> {
    b.visit(depth)?;
    use Term::*;
    let mut sub =
        |t: &Term, extra| remap(b, t, old, new, inner + extra, lookup, depth + 1).map(Box::new);
    Ok(match t {
        Bool(x) => Bool(*x),
        Int(x) => Int(*x),
        Unit => Unit,
        Var(i) if (*i as usize) >= old => Var((new + (*i as usize - old)) as u32),
        Var(i) => match lookup(*i) {
            Some(value) => remap(b, value, new, new + inner, 0, &|_| None, depth)?,
            None => Var(*i),
        },
        Unary(op, a) => Unary(*op, sub(a, 0)?),
        Binary(op, a, c) => Binary(*op, sub(a, 0)?, sub(c, 0)?),
        If(c, a, d) => If(sub(c, 0)?, sub(a, 0)?, sub(d, 0)?),
        Let { value, body } => Let {
            value: sub(value, 0)?,
            body: sub(body, 1)?,
        },
        Nil(ty) => {
            b.ty(ty, depth + 1)?;
            Nil(ty.clone())
        }
        Cons(h, t) => Cons(sub(h, 0)?, sub(t, 0)?),
        Concat(a, c) => Concat(sub(a, 0)?, sub(c, 0)?),
        MatchList { subject, nil, cons } => MatchList {
            subject: sub(subject, 0)?,
            nil: sub(nil, 0)?,
            cons: sub(cons, 2)?,
        },
        Call { definition, args } => Call {
            definition: *definition,
            args: args
                .iter()
                .map(|a| sub(a, 0).map(|a| *a))
                .collect::<Result<_>>()?,
        },
    })
}

// Meter the entire normal form before retaining a newly built tree or using
// structural equality. In particular, concatenation and substitution can
// increase output depth even when all input terms were shallow.
fn measure(b: &mut Budget, t: &Term, depth: usize) -> Result<()> {
    b.visit(depth)?;
    use Term::*;
    match t {
        Bool(_) | Int(_) | Unit | Var(_) => Ok(()),
        Nil(ty) => b.ty(ty, depth + 1),
        Unary(_, a) => measure(b, a, depth + 1),
        Binary(_, a, c) | Cons(a, c) | Concat(a, c) | Let { value: a, body: c } => {
            measure(b, a, depth + 1)?;
            measure(b, c, depth + 1)
        }
        If(a, c, d)
        | MatchList {
            subject: a,
            nil: c,
            cons: d,
        } => {
            measure(b, a, depth + 1)?;
            measure(b, c, depth + 1)?;
            measure(b, d, depth + 1)
        }
        Call { args, .. } => {
            for a in args {
                measure(b, a, depth + 1)?;
            }
            Ok(())
        }
    }
}

fn reduce_binary(op: BinaryOp, a: Term, b: Term) -> Term {
    use BinaryOp::*;
    use Term::{Bool, Int};
    match (op, a, b) {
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
        (_, a, b) => Term::Binary(op, Box::new(a), Box::new(b)),
    }
}
fn concat(b: &mut Budget, a: Term, c: Term, depth: usize) -> Result<Term> {
    b.visit(depth)?;
    Ok(match a {
        Term::Nil(_) => c,
        Term::Cons(h, t) => Term::Cons(h, Box::new(concat(b, *t, c, depth + 1)?)),
        _ => Term::Concat(Box::new(a), Box::new(c)),
    })
}

impl Checker<'_> {
    // Called only on checked terms (or typed substitutions of checked terms).
    fn normalize(&mut self, t: &Term, scope: usize, depth: usize) -> Result<Term> {
        self.budget.visit(depth)?;
        use Term::*;
        let result = match t {
            Bool(x) => Bool(*x),
            Int(x) => Int(*x),
            Unit => Unit,
            Var(x) => Var(*x),
            Nil(ty) => {
                self.budget.ty(ty, depth + 1)?;
                Nil(ty.clone())
            }
            Unary(op, a) => match (op, self.normalize(a, scope, depth + 1)?) {
                (UnaryOp::Neg, Int(x)) => Int(x.wrapping_neg()),
                (UnaryOp::Not, Bool(x)) => Bool(!x),
                (_, a) => Unary(*op, Box::new(a)),
            },
            Binary(op, a, b) => reduce_binary(
                *op,
                self.normalize(a, scope, depth + 1)?,
                self.normalize(b, scope, depth + 1)?,
            ),
            If(c, a, b) => match self.normalize(c, scope, depth + 1)? {
                Bool(true) => self.normalize(a, scope, depth + 1)?,
                Bool(false) => self.normalize(b, scope, depth + 1)?,
                c => If(
                    Box::new(c),
                    Box::new(self.normalize(a, scope, depth + 1)?),
                    Box::new(self.normalize(b, scope, depth + 1)?),
                ),
            },
            Let { value, body } => {
                let value = self.normalize(value, scope, depth + 1)?;
                let body = remap(
                    &mut self.budget,
                    body,
                    scope + 1,
                    scope,
                    0,
                    &|i| (i as usize == scope).then_some(&value),
                    depth + 1,
                )?;
                self.normalize(&body, scope, depth + 1)?
            }
            Cons(h, t) => Cons(
                Box::new(self.normalize(h, scope, depth + 1)?),
                Box::new(self.normalize(t, scope, depth + 1)?),
            ),
            Concat(a, c) => {
                let a = self.normalize(a, scope, depth + 1)?;
                let c = self.normalize(c, scope, depth + 1)?;
                concat(&mut self.budget, a, c, depth + 1)?
            }
            MatchList { subject, nil, cons } => match self.normalize(subject, scope, depth + 1)? {
                Nil(_) => self.normalize(nil, scope, depth + 1)?,
                Cons(h, t) => {
                    let body = remap(
                        &mut self.budget,
                        cons,
                        scope + 2,
                        scope,
                        0,
                        &|i| {
                            if i as usize == scope {
                                Some(h.as_ref())
                            } else if i as usize == scope + 1 {
                                Some(t.as_ref())
                            } else {
                                None
                            }
                        },
                        depth + 1,
                    )?;
                    self.normalize(&body, scope, depth + 1)?
                }
                subject => MatchList {
                    subject: Box::new(subject),
                    nil: Box::new(self.normalize(nil, scope, depth + 1)?),
                    cons: Box::new(self.normalize(cons, scope + 2, depth + 1)?),
                },
            },
            Call { definition, args } => {
                let args = args
                    .iter()
                    .map(|a| self.normalize(a, scope, depth + 1))
                    .collect::<Result<Vec<_>>>()?;
                let def = &self.defs[*definition as usize];
                let unfold = def
                    .decreasing
                    .is_none_or(|i| matches!(args[i as usize], Nil(_) | Cons(_, _)));
                if unfold {
                    let body = remap(
                        &mut self.budget,
                        &def.body,
                        args.len(),
                        scope,
                        0,
                        &|i| args.get(i as usize),
                        depth + 1,
                    )?;
                    self.normalize(&body, scope, depth + 1)?
                } else {
                    Call {
                        definition: *definition,
                        args,
                    }
                }
            }
        };
        measure(&mut self.budget, &result, depth)?;
        Ok(result)
    }
}

struct Equality(Term, Term);
struct Context {
    types: Vec<Type>,
    // Specialized slots are still present in types, but the annotation
    // interpretation replaces their values with the branch constructors.
    replacements: Vec<Option<Term>>,
    assumptions: Vec<Equality>,
}
impl Checker<'_> {
    fn specialize(
        &mut self,
        eq: &Equality,
        old: usize,
        new: usize,
        variable: u32,
        value: &Term,
    ) -> Result<Equality> {
        let replacement = |i| (i == variable).then_some(value);
        Ok(Equality(
            remap(&mut self.budget, &eq.0, old, new, 0, &replacement, 0)?,
            remap(&mut self.budget, &eq.1, old, new, 0, &replacement, 0)?,
        ))
    }
    fn branch(
        &mut self,
        ctx: &Context,
        variable: u32,
        value: Term,
        extra: &[Type],
    ) -> Result<Context> {
        let old = ctx.types.len();
        let new = old + extra.len();
        if new > MAX_CONTEXT {
            return Err(CheckError::ContextLimit);
        }
        self.budget.types(&ctx.types)?;
        self.budget.types(extra)?;
        let mut types = ctx.types.clone();
        types.extend_from_slice(extra);
        let mut replacements = Vec::with_capacity(new);
        for replacement in &ctx.replacements {
            self.budget.visit(0)?;
            replacements.push(
                replacement
                    .as_ref()
                    .map(|t| {
                        remap(
                            &mut self.budget,
                            t,
                            old,
                            new,
                            0,
                            &|i| (i == variable).then_some(&value),
                            0,
                        )
                    })
                    .transpose()?,
            );
        }
        replacements[variable as usize] = Some(value);
        replacements.extend((old..new).map(|_| None));
        let value = replacements[variable as usize]
            .as_ref()
            .ok_or(CheckError::AlreadySpecialized(variable))?;
        let assumptions = ctx
            .assumptions
            .iter()
            .map(|eq| self.specialize(eq, old, new, variable, value))
            .collect::<Result<_>>()?;
        Ok(Context {
            types,
            replacements,
            assumptions,
        })
    }
    fn normal_eq(&mut self, eq: &Equality, scope: usize) -> Result<Equality> {
        Ok(Equality(
            self.normalize(&eq.0, scope, 0)?,
            self.normalize(&eq.1, scope, 0)?,
        ))
    }
    fn same(&mut self, a: &Term, b: &Term) -> Result<()> {
        measure(&mut self.budget, a, 0)?;
        if a == b {
            Ok(())
        } else {
            Err(CheckError::GoalMismatch)
        }
    }
    fn hypothesis<'a>(&self, ctx: &'a Context, i: u32) -> Result<&'a Equality> {
        ctx.assumptions
            .get(i as usize)
            .ok_or(CheckError::UnboundAssumption(i))
    }
    fn available_type<'a>(&self, ctx: &'a Context, i: u32) -> Result<&'a Type> {
        let ty = ctx
            .types
            .get(i as usize)
            .ok_or(CheckError::UnboundVariable(i))?;
        if ctx.replacements[i as usize].is_some() {
            return Err(CheckError::AlreadySpecialized(i));
        }
        Ok(ty)
    }
    fn typing_context(&mut self, types: &[Type]) -> Result<Vec<(Type, Origin)>> {
        self.budget.types(types)?;
        Ok(types
            .iter()
            .cloned()
            .map(|t| (t, Origin::Unknown))
            .collect())
    }
    fn evidence(
        &mut self,
        ctx: &Context,
        goal: &Equality,
        proof: &Evidence,
        depth: usize,
    ) -> Result<()> {
        self.budget.visit(depth)?;
        let scope = ctx.types.len();
        match proof {
            Evidence::Refl => {
                let eq = self.normal_eq(goal, scope)?;
                self.same(&eq.0, &eq.1)
            }
            Evidence::Assumption(i) => {
                let hyp = self.normal_eq(self.hypothesis(ctx, *i)?, scope)?;
                let eq = self.normal_eq(goal, scope)?;
                self.same(&eq.0, &hyp.0)?;
                self.same(&eq.1, &hyp.1)
            }
            Evidence::ConsCongruence { head, hypothesis } => {
                let mut typing = self.typing_context(&ctx.types)?;
                self.infer(head, &mut typing, self.defs.len(), None, 0)?;
                let head = remap(
                    &mut self.budget,
                    head,
                    scope,
                    scope,
                    0,
                    &|i| ctx.replacements[i as usize].as_ref(),
                    0,
                )?;
                let head = self.normalize(&head, scope, 0)?;
                let hyp = self.normal_eq(self.hypothesis(ctx, *hypothesis)?, scope)?;
                let eq = self.normal_eq(goal, scope)?;
                if let (Term::Cons(a, b), Term::Cons(c, d)) = (&eq.0, &eq.1) {
                    self.same(&head, a)?;
                    self.same(&head, c)?;
                    self.same(b, &hyp.0)?;
                    self.same(d, &hyp.1)
                } else {
                    Err(CheckError::GoalMismatch)
                }
            }
            Evidence::CasesBool {
                variable,
                on_false,
                on_true,
            } => {
                require(self.available_type(ctx, *variable)?, &Type::Bool)?;
                for (value, proof) in [(false, on_false), (true, on_true)] {
                    let value = Term::Bool(value);
                    let branch = self.branch(ctx, *variable, value.clone(), &[])?;
                    let goal = self.specialize(goal, scope, scope, *variable, &value)?;
                    self.evidence(&branch, &goal, proof, depth + 1)?;
                }
                Ok(())
            }
            Evidence::InductionList {
                variable,
                nil,
                cons,
            } => {
                let list = self.available_type(ctx, *variable)?;
                let head = element(list)?.clone();
                // Induction under A(x) cannot assume P(tail) unless A(tail)
                // holds. Conservatively require every existing hypothesis
                // to be independent of x. (No generalized motive in this API.)
                for eq in &ctx.assumptions {
                    let found = std::cell::Cell::new(false);
                    let lookup = |i| {
                        if i == *variable {
                            found.set(true);
                        }
                        None
                    };
                    for t in [&eq.0, &eq.1] {
                        let _ = remap(&mut self.budget, t, scope, scope, 0, &lookup, 0)?;
                    }
                    if found.get() {
                        return Err(CheckError::DependentAssumption(*variable));
                    }
                }
                let value = Term::Nil(head.clone());
                let branch = self.branch(ctx, *variable, value.clone(), &[])?;
                let base = self.specialize(goal, scope, scope, *variable, &value)?;
                self.evidence(&branch, &base, nil, depth + 1)?;
                drop(branch);
                drop(base);
                let tail = Term::Var((scope + 1) as u32);
                let value = Term::Cons(Box::new(Term::Var(scope as u32)), Box::new(tail.clone()));
                let mut branch =
                    self.branch(ctx, *variable, value.clone(), &[head, list.clone()])?;
                let ih = self.specialize(goal, scope, scope + 2, *variable, &tail)?;
                let step = self.specialize(goal, scope, scope + 2, *variable, &value)?;
                branch.assumptions.push(ih);
                self.evidence(&branch, &step, cons, depth + 1)
            }
        }
    }
}

/// Check all definitions and the supplied typed equality evidence. No
/// external assumptions are admitted. All errors mean unverified.
pub fn check(
    definitions: &[Definition],
    goal: &Goal,
    evidence: &Evidence,
    limits: Limits,
) -> Result<()> {
    if limits.depth > MAX_DEPTH {
        return Err(CheckError::InvalidLimits);
    }
    let mut checker = Checker {
        defs: definitions,
        budget: Budget {
            steps: limits.steps,
            depth: limits.depth,
        },
    };
    for (id, def) in definitions.iter().enumerate() {
        checker.budget.visit(0)?;
        let mut ctx = checker.typing_context(&def.params)?;
        checker.budget.ty(&def.result, 0)?;
        if let Some(i) = def.decreasing {
            let (ty, origin) = ctx
                .get_mut(i as usize)
                .ok_or(CheckError::InvalidDecreasingArgument)?;
            if !matches!(ty, Type::List(_)) {
                return Err(CheckError::InvalidDecreasingArgument);
            }
            *origin = Origin::Root;
        }
        let (actual, _) = checker.infer(&def.body, &mut ctx, id, Some(id), 0)?;
        require(&actual, &def.result)?;
    }
    let mut typing = checker.typing_context(&goal.params)?;
    let actual = checker
        .infer(&goal.actual, &mut typing, definitions.len(), None, 0)?
        .0;
    let expected = checker
        .infer(&goal.expected, &mut typing, definitions.len(), None, 0)?
        .0;
    require(&actual, &expected)?;
    let scope = goal.params.len();
    let eq = Equality(
        remap(
            &mut checker.budget,
            &goal.actual,
            scope,
            scope,
            0,
            &|_| None,
            0,
        )?,
        remap(
            &mut checker.budget,
            &goal.expected,
            scope,
            scope,
            0,
            &|_| None,
            0,
        )?,
    );
    let ctx = Context {
        types: goal.params.clone(),
        replacements: (0..scope).map(|_| None).collect(),
        assumptions: vec![],
    };
    checker.evidence(&ctx, &eq, evidence, 0)
}

#[cfg(test)]
mod tests;
