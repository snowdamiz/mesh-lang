//! Experimental dependent-kernel verdict for concrete list proof artifacts.
//! The translation is deliberately narrower than the list proof language.
use crate::dependent::{
    self as d, Constructor, Declaration, Elimination, Expr, GlobalId, InductiveFamily, Node,
    Primitive as P,
};
use crate::list_proof::{Definition, Evidence, Goal, Term, Type};
use crate::scalar::{BinaryOp, UnaryOp};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndependentListError {
    Kernel(d::CheckError),
    TranslationLimit,
    TypeMismatch,
    UnknownVariable(u32),
    UnknownDefinition(u32),
    UnknownAssumption(u32),
    UnsupportedRecursion,
    UnavailableVariable(u32),
    DependentAssumption,
}
impl From<d::CheckError> for IndependentListError {
    fn from(error: d::CheckError) -> Self {
        Self::Kernel(error)
    }
}
impl std::fmt::Display for IndependentListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for IndependentListError {}
use IndependentListError as Error;
type Result<T> = std::result::Result<T, Error>;

const fn id(ordinal: u32) -> GlobalId {
    GlobalId {
        owner: [0x4c; 32],
        ordinal,
    }
}
const LIST: GlobalId = id(0);
const NIL: GlobalId = id(1);
const CONS: GlobalId = id(2);
const UNIT: GlobalId = id(3);
const UNIT_VALUE: GlobalId = id(4);
const APPEND: GlobalId = id(5);
fn definition_id(i: usize) -> GlobalId {
    id(6 + i as u32)
}
fn e(node: Node) -> Result<Expr> {
    Ok(Expr::new(node)?)
}
fn local(index: u32) -> Result<Expr> {
    e(Node::Local(index))
}
fn global(id: GlobalId) -> Result<Expr> {
    e(Node::Global(id))
}
fn app(f: Expr, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    args.into_iter().try_fold(f, |f, a| e(Node::App(f, a)))
}
fn call(id: GlobalId, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    app(global(id)?, args)
}
fn lam(a: Expr, b: Expr) -> Result<Expr> {
    e(Node::Lam(a, b))
}
fn pi(a: Expr, b: Expr) -> Result<Expr> {
    e(Node::Pi(a, b))
}
fn list(a: Expr) -> Result<Expr> {
    call(LIST, [a])
}
fn eliminate(
    kind: Elimination,
    sort: u8,
    motive: Expr,
    subject: Expr,
    nil: Expr,
    cons: Expr,
) -> Result<Expr> {
    e(Node::Eliminate {
        family: LIST,
        kind,
        motive_sort: sort,
        motive,
        subject,
        branches: vec![nil, cons],
    })
}

// No declarations are injected as axioms. Even the generic append operation
// is a definition expressed using the checked list induction eliminator.
fn prelude() -> Result<Vec<Declaration>> {
    let list_decl = Declaration::Inductive(InductiveFamily {
        id: LIST,
        parameters: vec![e(Node::Sort(1))?],
        indices: vec![],
        sort: 1,
        constructors: vec![
            Constructor {
                id: NIL,
                fields: vec![],
                result: list(local(0)?)?,
            },
            Constructor {
                id: CONS,
                fields: vec![local(0)?, list(local(1)?)?],
                result: list(local(2)?)?,
            },
        ],
    });
    let unit_decl = Declaration::Inductive(InductiveFamily {
        id: UNIT,
        parameters: vec![],
        indices: vec![],
        sort: 1,
        constructors: vec![Constructor {
            id: UNIT_VALUE,
            fields: vec![],
            result: global(UNIT)?,
        }],
    });
    // A, xs, ys, [h, t, ih]. Return ys at nil; cons A h ih otherwise.
    let ty = pi(
        e(Node::Sort(1))?,
        pi(list(local(0)?)?, pi(list(local(1)?)?, list(local(2)?)?)?)?,
    )?;
    let motive = lam(list(local(2)?)?, list(local(3)?)?)?;
    let step = lam(
        local(2)?,
        lam(
            list(local(3)?)?,
            lam(
                list(local(4)?)?,
                call(CONS, [local(5)?, local(2)?, local(0)?])?,
            )?,
        )?,
    )?;
    let body = lam(
        e(Node::Sort(1))?,
        lam(
            list(local(0)?)?,
            lam(
                list(local(1)?)?,
                eliminate(
                    Elimination::Induction,
                    1,
                    motive,
                    local(1)?,
                    local(0)?,
                    step,
                )?,
            )?,
        )?,
    )?;
    Ok(vec![
        list_decl,
        unit_decl,
        Declaration::Definition {
            id: APPEND,
            ty,
            body,
        },
    ])
}

// Source absolute levels map to semantic slots identified by absolute kernel
// binder levels, not by relative indices. A specialized slot retains its
// original source index, but denotes a constructor made of fresh slots.
#[derive(Clone)]
enum Value {
    Binder(u32),
    Bool(bool),
    Nil,
    Cons(Rc<Value>, Rc<Value>),
}
impl Value {
    fn replace(&self, target: u32, value: &Value) -> Self {
        match self {
            Self::Binder(i) if *i == target => value.clone(),
            Self::Cons(h, t) => Self::Cons(
                Rc::new(h.replace(target, value)),
                Rc::new(t.replace(target, value)),
            ),
            _ => self.clone(),
        }
    }
    fn contains(&self, target: u32) -> bool {
        match self {
            Self::Binder(i) => *i == target,
            Self::Cons(h, t) => h.contains(target) || t.contains(target),
            _ => false,
        }
    }
}
#[derive(Clone)]
struct Slot {
    ty: Type,
    value: Value,
    available: bool,
}
#[derive(Clone)]
struct Hypothesis {
    // A frozen instantiation of the goal's original parameter telescope.
    slots: Vec<Slot>,
    binder: u32,
}
#[derive(Clone)]
struct Scope {
    depth: u32,
    slots: Vec<Slot>,
    hypotheses: Vec<Hypothesis>,
}
impl Scope {
    fn empty() -> Self {
        Self {
            depth: 0,
            slots: vec![],
            hypotheses: vec![],
        }
    }
    fn binder(&mut self) -> Result<u32> {
        if self.depth as usize >= d::MAX_TELESCOPE {
            return Err(Error::TranslationLimit);
        }
        let level = self.depth;
        self.depth += 1;
        Ok(level)
    }
    fn push(&mut self, ty: Type) -> Result<u32> {
        let level = self.binder()?;
        self.slots.push(Slot {
            ty,
            value: Value::Binder(level),
            available: true,
        });
        Ok(level)
    }
    fn at(&self, index: u32) -> Result<&Slot> {
        self.slots
            .get(index as usize)
            .ok_or(Error::UnknownVariable(index))
    }
    fn available(&self, index: u32) -> Result<(&Type, u32)> {
        let slot = self.at(index)?;
        match slot.value {
            Value::Binder(level) if slot.available => Ok((&slot.ty, level)),
            _ => Err(Error::UnavailableVariable(index)),
        }
    }
    fn relative(&self, level: u32) -> Result<Expr> {
        local(
            self.depth
                .checked_sub(level + 1)
                .ok_or(Error::TranslationLimit)?,
        )
    }
    fn replace(&mut self, source: u32, target: u32, value: Value) {
        for slot in self
            .slots
            .iter_mut()
            .chain(self.hypotheses.iter_mut().flat_map(|h| h.slots.iter_mut()))
        {
            slot.value = slot.value.replace(target, &value);
        }
        self.slots[source as usize].available = false;
    }
    // Bind fresh kernel arguments in the original source parameter slots.
    // Unlike push(), this must not shift the source levels of match fields
    // or nested lets. Only used in definition branches (no hypotheses).
    fn rebind_parameters(&mut self, count: usize, decreasing: usize) -> Result<()> {
        for j in 0..count {
            if j != decreasing {
                let fresh = self.binder()?;
                self.slots[j].value = Value::Binder(fresh);
            }
        }
        Ok(())
    }
}

struct Recursion {
    definition: usize,
    decreasing: usize,
    tail: u32,
    ih: u32,
}

struct Translator<'a> {
    defs: &'a [Definition],
    // Separate bounded work allowance for the syntax adapter.
    fuel: u64,
    transforms: d::Budget,
    goal_references: Vec<bool>,
}
impl Translator<'_> {
    fn visit(&mut self, depth: usize) -> Result<()> {
        if depth >= d::MAX_DEPTH {
            return Err(Error::TranslationLimit);
        }
        self.fuel = self.fuel.checked_sub(1).ok_or(Error::TranslationLimit)?;
        Ok(())
    }
    fn ty(&mut self, ty: &Type, depth: usize) -> Result<Expr> {
        self.visit(depth)?;
        match ty {
            Type::Bool => e(Node::Bool),
            Type::Int => e(Node::Int),
            Type::Unit => global(UNIT),
            Type::List(a) => list(self.ty(a, depth + 1)?),
        }
    }
    fn value(&mut self, scope: &Scope, value: &Value, ty: &Type, depth: usize) -> Result<Expr> {
        self.visit(depth)?;
        match value {
            Value::Binder(level) => scope.relative(*level),
            Value::Bool(v) => e(Node::BoolLit(*v)),
            Value::Nil => call(NIL, [self.ty(element(ty)?, 0)?]),
            Value::Cons(h, t) => {
                let a = element(ty)?;
                call(
                    CONS,
                    [
                        self.ty(a, 0)?,
                        self.value(scope, h, a, depth + 1)?,
                        self.value(scope, t, ty, depth + 1)?,
                    ],
                )
            }
        }
    }
    // Synthesize annotations for explicit dependent syntax. The kernel, not
    // this synthesis, makes the final typing and conversion judgments.
    fn term(
        &mut self,
        scope: &Scope,
        term: &Term,
        visible: usize,
        rec: Option<&Recursion>,
        depth: usize,
    ) -> Result<(Expr, Type)> {
        self.visit(depth)?;
        let sub = |this: &mut Self, t| this.term(scope, t, visible, rec, depth + 1);
        Ok(match term {
            Term::Bool(v) => (e(Node::BoolLit(*v))?, Type::Bool),
            Term::Int(v) => (e(Node::IntLit(*v as u64))?, Type::Int),
            Term::Unit => (global(UNIT_VALUE)?, Type::Unit),
            Term::Var(i) => {
                let slot = scope.at(*i)?;
                (
                    self.value(scope, &slot.value, &slot.ty, 0)?,
                    slot.ty.clone(),
                )
            }
            Term::Unary(op, a) => {
                let (a, ty) = sub(self, a)?;
                let (prim, expected) = match op {
                    UnaryOp::Neg => (P::IntNeg, Type::Int),
                    UnaryOp::Not => (P::BoolNot, Type::Bool),
                };
                require(&ty, &expected)?;
                (e(Node::Prim(prim, vec![a]))?, expected)
            }
            Term::Binary(op, a, b) => {
                let (mut a, ty) = sub(self, a)?;
                let (mut b, other) = sub(self, b)?;
                require(&ty, &other)?;
                use BinaryOp::*;
                let (prim, result) = match (op, &ty) {
                    (Eq | NotEq, Type::Bool) => (P::BoolEq, Type::Bool),
                    (Eq | NotEq, Type::Int) => (P::IntEq, Type::Bool),
                    (And, Type::Bool) => (P::BoolAnd, Type::Bool),
                    (Or, Type::Bool) => (P::BoolOr, Type::Bool),
                    (Add, Type::Int) => (P::IntAdd, Type::Int),
                    (Sub, Type::Int) => (P::IntSub, Type::Int),
                    (Mul, Type::Int) => (P::IntMul, Type::Int),
                    (Lt | Gt, Type::Int) => (P::IntLt, Type::Bool),
                    (LtEq | GtEq, Type::Int) => (P::IntLe, Type::Bool),
                    _ => return Err(Error::TypeMismatch),
                };
                if matches!(op, Gt | GtEq) {
                    std::mem::swap(&mut a, &mut b);
                }
                let mut expr = e(Node::Prim(prim, vec![a, b]))?;
                if *op == NotEq {
                    expr = e(Node::Prim(P::BoolNot, vec![expr]))?;
                }
                (expr, result)
            }
            Term::If(c, a, b) => {
                let (c, ct) = sub(self, c)?;
                require(&ct, &Type::Bool)?;
                let (a, ty) = sub(self, a)?;
                let (b, bt) = sub(self, b)?;
                require(&ty, &bt)?;
                (
                    e(Node::BoolEliminate {
                        motive_sort: 1,
                        motive: lam(e(Node::Bool)?, self.ty(&ty, 0)?)?,
                        subject: c,
                        on_false: b,
                        on_true: a,
                    })?,
                    ty,
                )
            }
            Term::Let { value, body } => {
                let (value, ty) = sub(self, value)?;
                let mut child = scope.clone();
                child.push(ty.clone())?;
                let (body, result) = self.term(&child, body, visible, rec, depth + 1)?;
                (e(Node::Let(self.ty(&ty, 0)?, value, body))?, result)
            }
            Term::Nil(ty) => (
                call(NIL, [self.ty(ty, 0)?])?,
                Type::List(Box::new(ty.clone())),
            ),
            Term::Cons(h, t) => {
                let (h, ht) = sub(self, h)?;
                let (t, ty) = sub(self, t)?;
                require(&ht, element(&ty)?)?;
                (call(CONS, [self.ty(&ht, 0)?, h, t])?, ty)
            }
            Term::Concat(a, b) => {
                let (a, ty) = sub(self, a)?;
                let (b, bt) = sub(self, b)?;
                require(&ty, &bt)?;
                (call(APPEND, [self.ty(element(&ty)?, 0)?, a, b])?, ty)
            }
            Term::MatchList { subject, nil, cons } => {
                let (subject, ty) = sub(self, subject)?;
                let a = element(&ty)?;
                let (nil, result) = sub(self, nil)?;
                let mut child = scope.clone();
                child.push(a.clone())?;
                child.push(ty.clone())?;
                let (cons, ct) = self.term(&child, cons, visible, rec, depth + 1)?;
                require(&ct, &result)?;
                let lt = self.ty(&ty, 0)?;
                (
                    eliminate(
                        Elimination::Case,
                        1,
                        lam(lt.clone(), self.ty(&result, 0)?)?,
                        subject,
                        nil,
                        lam(self.ty(a, 0)?, lam(lt, cons)?)?,
                    )?,
                    result,
                )
            }
            Term::Call { definition, args } => {
                let i = *definition as usize;
                if i == visible {
                    let r = rec
                        .filter(|r| r.definition == i)
                        .ok_or(Error::UnsupportedRecursion)?;
                    let def = &self.defs[i];
                    // The IH is for exactly this constructor's tail. Its
                    // remaining arguments are generalized in parameter order.
                    if args.len() != def.params.len()
                        || !matches!(&args[r.decreasing], Term::Var(v) if *v == r.tail)
                    {
                        return Err(Error::UnsupportedRecursion);
                    }
                    let mut translated = Vec::with_capacity(args.len() - 1);
                    for (j, (arg, expected)) in args.iter().zip(&def.params).enumerate() {
                        let (arg, actual) = sub(self, arg)?;
                        require(&actual, expected)?;
                        // Only the checked direct tail is implicit in the IH.
                        if j != r.decreasing {
                            translated.push(arg);
                        }
                    }
                    (app(scope.relative(r.ih)?, translated)?, def.result.clone())
                } else {
                    if i >= visible {
                        return Err(Error::UnknownDefinition(*definition));
                    }
                    let def = &self.defs[i];
                    if args.len() != def.params.len() {
                        return Err(Error::TypeMismatch);
                    }
                    let mut translated = Vec::with_capacity(args.len());
                    for (arg, expected) in args.iter().zip(&def.params) {
                        let (arg, actual) = sub(self, arg)?;
                        require(&actual, expected)?;
                        translated.push(arg);
                    }
                    (call(definition_id(i), translated)?, def.result.clone())
                }
            }
        })
    }
    fn record_goal_references(&mut self, term: &Term, depth: usize) -> Result<()> {
        self.visit(depth)?;
        match term {
            Term::Var(i) => {
                if let Some(used) = self.goal_references.get_mut(*i as usize) {
                    *used = true;
                }
            }
            Term::Unary(_, a) => self.record_goal_references(a, depth + 1)?,
            Term::Binary(_, a, b)
            | Term::Cons(a, b)
            | Term::Concat(a, b)
            | Term::Let { value: a, body: b } => {
                self.record_goal_references(a, depth + 1)?;
                self.record_goal_references(b, depth + 1)?;
            }
            Term::If(a, b, c)
            | Term::MatchList {
                subject: a,
                nil: b,
                cons: c,
            } => {
                self.record_goal_references(a, depth + 1)?;
                self.record_goal_references(b, depth + 1)?;
                self.record_goal_references(c, depth + 1)?;
            }
            Term::Call { args, .. } => {
                for a in args {
                    self.record_goal_references(a, depth + 1)?;
                }
            }
            Term::Bool(_) | Term::Int(_) | Term::Unit | Term::Nil(_) => {}
        }
        Ok(())
    }
    fn parameters(&mut self, params: &[Type]) -> Result<(Scope, Vec<Expr>)> {
        if params.len() > d::MAX_TELESCOPE {
            return Err(Error::TranslationLimit);
        }
        let mut scope = Scope::empty();
        let mut domains = vec![];
        for ty in params {
            domains.push(self.ty(ty, 0)?);
            scope.push(ty.clone())?;
        }
        Ok((scope, domains))
    }
    fn definition(&mut self, i: usize, def: &Definition) -> Result<Declaration> {
        let (scope, domains) = self.parameters(&def.params)?;
        let result = self.ty(&def.result, 0)?;
        let body = if let Some(dec) = def.decreasing {
            let (ty, level) = scope.available(dec)?;
            let a = element(ty)?;
            let Term::MatchList { subject, nil, cons } = &def.body else {
                return Err(Error::UnsupportedRecursion);
            };
            if !matches!(subject.as_ref(), Term::Var(v) if *v == dec) {
                return Err(Error::UnsupportedRecursion);
            }
            // Induct on x : List(A) with motive
            //   fun x => Π (all parameters except x), R.
            // In particular, the tail IH is a function, not a recursive
            // result specialized to the original values of those parameters.
            let other_domains: Vec<_> = domains
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != dec as usize)
                .map(|(_, ty)| ty.clone())
                .collect();
            let generalized = wrap(&other_domains, result.clone(), pi)?;
            let mut base = scope.clone();
            base.replace(dec, level, Value::Nil);
            base.rebind_parameters(def.params.len(), dec as usize)?;
            let (nil, nt) = self.term(&base, nil, i, None, 0)?;
            require(&nt, &def.result)?;
            let nil = wrap(&other_domains, nil, lam)?;
            let mut step = scope.clone();
            let h = step.push(a.clone())?;
            let t = step.push(ty.clone())?;
            let ih = step.binder()?;
            step.replace(
                dec,
                level,
                Value::Cons(Rc::new(Value::Binder(h)), Rc::new(Value::Binder(t))),
            );
            step.rebind_parameters(def.params.len(), dec as usize)?;
            let rec = Recursion {
                definition: i,
                decreasing: dec as usize,
                tail: (def.params.len() + 1) as u32,
                ih,
            };
            let (cons, ct) = self.term(&step, cons, i, Some(&rec), 0)?;
            require(&ct, &def.result)?;
            let cons = wrap(&other_domains, cons, lam)?;
            let lt = self.ty(ty, 0)?;
            let recursor = eliminate(
                Elimination::Induction,
                1,
                lam(lt.clone(), generalized.clone())?,
                scope.relative(level)?,
                nil,
                lam(self.ty(a, 0)?, lam(lt, lam(generalized, cons)?)?)?,
            )?;
            // Restore the exact original declaration's argument order.
            let other_args = (0..def.params.len())
                .filter(|j| *j != dec as usize)
                .map(|j| scope.relative(j as u32))
                .collect::<Result<Vec<_>>>()?;
            app(recursor, other_args)?
        } else {
            let (body, actual) = self.term(&scope, &def.body, i, None, 0)?;
            require(&actual, &def.result)?;
            body
        };
        Ok(Declaration::Definition {
            id: definition_id(i),
            ty: wrap(&domains, result, pi)?,
            body: wrap(&domains, body, lam)?,
        })
    }

    fn equality(
        &mut self,
        scope: &Scope,
        slots: &[Slot],
        goal: &Goal,
    ) -> Result<(Type, Expr, Expr)> {
        let ctx = Scope {
            depth: scope.depth,
            slots: slots.to_vec(),
            hypotheses: vec![],
        };
        let (left, ty) = self.term(&ctx, &goal.actual, self.defs.len(), None, 0)?;
        let (right, other) = self.term(&ctx, &goal.expected, self.defs.len(), None, 0)?;
        require(&ty, &other)?;
        Ok((ty, left, right))
    }
    fn goal_slots<'a>(&self, scope: &'a Scope, goal: &Goal) -> &'a [Slot] {
        &scope.slots[..goal.params.len()]
    }
    fn proposition(&mut self, scope: &Scope, slots: &[Slot], goal: &Goal) -> Result<Expr> {
        let (ty, l, r) = self.equality(scope, slots, goal)?;
        e(Node::Eq(self.ty(&ty, 0)?, l, r))
    }
    fn goal_prop(&mut self, scope: &Scope, goal: &Goal) -> Result<Expr> {
        self.proposition(scope, self.goal_slots(scope, goal), goal)
    }
    // Abstract all old hypotheses for a Bool elimination. The branch gets
    // fresh proof binders whose types are specialized along with the goal.
    fn abstract_hypotheses(&mut self, scope: &mut Scope, goal: &Goal) -> Result<Vec<Expr>> {
        let mut domains = vec![];
        for i in 0..scope.hypotheses.len() {
            domains.push(self.proposition(scope, &scope.hypotheses[i].slots, goal)?);
            scope.hypotheses[i].binder = scope.binder()?;
        }
        Ok(domains)
    }
    fn evidence(
        &mut self,
        scope: &Scope,
        goal: &Goal,
        proof: &Evidence,
        depth: usize,
    ) -> Result<Expr> {
        self.visit(depth)?;
        match proof {
            Evidence::Refl => {
                let (ty, left, _) = self.equality(scope, self.goal_slots(scope, goal), goal)?;
                e(Node::Refl(self.ty(&ty, 0)?, left))
            }
            Evidence::Assumption(i) => scope.relative(
                scope
                    .hypotheses
                    .get(*i as usize)
                    .ok_or(Error::UnknownAssumption(*i))?
                    .binder,
            ),
            Evidence::ConsCongruence { head, hypothesis } => {
                let hyp = scope
                    .hypotheses
                    .get(*hypothesis as usize)
                    .ok_or(Error::UnknownAssumption(*hypothesis))?;
                let (ty, left, right) = self.equality(scope, &hyp.slots, goal)?;
                let a = element(&ty)?;
                let (head, ht) = self.term(scope, head, self.defs.len(), None, 0)?;
                require(&ht, a)?;
                let carrier = self.ty(&ty, 0)?;
                let elem = self.ty(a, 0)?;
                let lhs = call(CONS, [elem.clone(), head.clone(), left.clone()])?;
                // D(t) = Cons(head,left) = Cons(head,t).
                let budget = &mut self.transforms;
                let lift = |x: &Expr, budget: &mut d::Budget| -> Result<Expr> {
                    Ok(d::shift(x, 1, 0, budget)?)
                };
                let rhs = call(CONS, [elem, lift(&head, budget)?, local(0)?])?;
                let family = lam(
                    carrier.clone(),
                    e(Node::Eq(carrier.clone(), lift(&lhs, budget)?, rhs))?,
                )?;
                e(Node::Transport(
                    carrier.clone(),
                    left,
                    right,
                    family,
                    scope.relative(hyp.binder)?,
                    e(Node::Refl(carrier, lhs))?,
                ))
            }
            Evidence::CasesBool {
                variable,
                on_false,
                on_true,
            } => {
                let (ty, level) = scope.available(*variable)?;
                require(ty, &Type::Bool)?;
                let mut motive = scope.clone();
                let fresh = motive.binder()?;
                motive.replace(*variable, level, Value::Binder(fresh));
                let domains = self.abstract_hypotheses(&mut motive, goal)?;
                let body = self.goal_prop(&motive, goal)?;
                let motive = lam(e(Node::Bool)?, wrap(&domains, body, pi)?)?;
                let mut branches = vec![];
                for (value, proof) in [(false, on_false), (true, on_true)] {
                    let mut child = scope.clone();
                    child.replace(*variable, level, Value::Bool(value));
                    let domains = self.abstract_hypotheses(&mut child, goal)?;
                    branches.push(wrap(
                        &domains,
                        self.evidence(&child, goal, proof, depth + 1)?,
                        lam,
                    )?);
                }
                let on_true = branches.pop().ok_or(Error::TranslationLimit)?;
                let on_false = branches.pop().ok_or(Error::TranslationLimit)?;
                let split = e(Node::BoolEliminate {
                    motive_sort: 0,
                    motive,
                    subject: scope.relative(level)?,
                    on_false,
                    on_true,
                })?;
                app(
                    split,
                    scope
                        .hypotheses
                        .iter()
                        .map(|h| scope.relative(h.binder))
                        .collect::<Result<Vec<_>>>()?,
                )
            }
            Evidence::InductionList {
                variable,
                nil,
                cons,
            } => {
                let (ty, level) = scope.available(*variable)?;
                let a = element(ty)?;
                // Every existing hypothesis must be syntactically independent
                // of the selected binder. Local binders inside the goal are not
                // parameter references, even if they share a proof-slot index.
                if scope.hypotheses.iter().any(|h| {
                    h.slots
                        .iter()
                        .zip(&self.goal_references)
                        .any(|(slot, used)| *used && slot.value.contains(level))
                }) {
                    return Err(Error::DependentAssumption);
                }
                let lt = self.ty(ty, 0)?;
                let mut motive = scope.clone();
                let fresh = motive.binder()?;
                motive.replace(*variable, level, Value::Binder(fresh));
                let motive = lam(lt.clone(), self.goal_prop(&motive, goal)?)?;
                let mut base = scope.clone();
                base.replace(*variable, level, Value::Nil);
                let base = self.evidence(&base, goal, nil, depth + 1)?;
                let mut fields = scope.clone();
                let h = fields.push(a.clone())?;
                let t = fields.push(ty.clone())?;
                let mut tail = fields.clone();
                tail.replace(*variable, level, Value::Binder(t));
                let ih_ty = self.goal_prop(&tail, goal)?;
                let mut step = fields;
                let ih = step.binder()?;
                step.replace(
                    *variable,
                    level,
                    Value::Cons(Rc::new(Value::Binder(h)), Rc::new(Value::Binder(t))),
                );
                step.hypotheses.push(Hypothesis {
                    slots: self.goal_slots(&tail, goal).to_vec(),
                    binder: ih,
                });
                let step = self.evidence(&step, goal, cons, depth + 1)?;
                eliminate(
                    Elimination::Induction,
                    0,
                    motive,
                    scope.relative(level)?,
                    base,
                    lam(self.ty(a, 0)?, lam(lt, lam(ih_ty, step)?)?)?,
                )
            }
        }
    }
}

fn element(ty: &Type) -> Result<&Type> {
    match ty {
        Type::List(a) => Ok(a),
        _ => Err(Error::TypeMismatch),
    }
}
fn require(a: &Type, b: &Type) -> Result<()> {
    if a == b {
        Ok(())
    } else {
        Err(Error::TypeMismatch)
    }
}
fn wrap(domains: &[Expr], body: Expr, binder: fn(Expr, Expr) -> Result<Expr>) -> Result<Expr> {
    domains
        .iter()
        .rev()
        .try_fold(body, |b, a| binder(a.clone(), b))
}

/// Independently translate and check the entire ordered concrete definition
/// closure and the exact requested equality with the supplied evidence.
pub fn check(definitions: &[Definition], goal: &Goal, evidence: &Evidence) -> Result<()> {
    if definitions.len() > d::MAX_DECLARATIONS - 6 {
        return Err(Error::TranslationLimit);
    }
    let mut translator = Translator {
        defs: definitions,
        fuel: 100_000,
        transforms: d::Budget::new(d::Limits::default())?,
        goal_references: vec![],
    };
    let mut declarations = prelude()?;
    for (i, def) in definitions.iter().enumerate() {
        declarations.push(translator.definition(i, def)?);
    }
    let mut budget = d::Budget::new(d::Limits::default())?;
    let env = d::check_environment(&declarations, &mut budget)?;
    let (scope, domains) = translator.parameters(&goal.params)?;
    translator.goal_references = vec![false; goal.params.len()];
    translator.record_goal_references(&goal.actual, 0)?;
    translator.record_goal_references(&goal.expected, 0)?;
    let proposition = wrap(&domains, translator.goal_prop(&scope, goal)?, pi)?;
    let evidence = wrap(
        &domains,
        translator.evidence(&scope, goal, evidence, 0)?,
        lam,
    )?;
    env.check_proof(&proposition, &evidence, &mut budget)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Evidence::*;
    use Term::*;
    fn b<T>(x: T) -> Box<T> {
        Box::new(x)
    }
    fn list_of(t: Type) -> Type {
        Type::List(b(t))
    }
    fn cons(h: Term, t: Term) -> Term {
        Cons(b(h), b(t))
    }
    fn concat(a: Term, c: Term) -> Term {
        Concat(b(a), b(c))
    }
    fn call(definition: u32, args: Vec<Term>) -> Term {
        Call { definition, args }
    }
    fn cases(subject: Term, nil: Term, cons: Term) -> Term {
        MatchList {
            subject: b(subject),
            nil: b(nil),
            cons: b(cons),
        }
    }
    fn cond(c: Term, a: Term, z: Term) -> Term {
        If(b(c), b(a), b(z))
    }
    fn induct(variable: u32, nil: Evidence, cons: Evidence) -> Evidence {
        InductionList {
            variable,
            nil: b(nil),
            cons: b(cons),
        }
    }
    fn bool_cases(variable: u32, f: Evidence, t: Evidence) -> Evidence {
        CasesBool {
            variable,
            on_false: b(f),
            on_true: b(t),
        }
    }
    fn reflexive() -> Goal {
        Goal {
            params: vec![],
            actual: Unit,
            expected: Unit,
        }
    }
    fn flags() -> (Vec<Definition>, Goal, Evidence) {
        let list = list_of(Type::Bool);
        let def = |cons| Definition {
            params: vec![list.clone()],
            result: list.clone(),
            decreasing: Some(0),
            body: cases(Var(0), Nil(Type::Bool), cons),
        };
        let defs = vec![
            def(cond(Var(1), Var(0), call(0, vec![Var(2)]))),
            def(cond(
                Unary(UnaryOp::Not, b(Var(1))),
                call(1, vec![Var(2)]),
                Var(0),
            )),
        ];
        let goal = Goal {
            params: vec![list],
            actual: call(0, vec![Var(0)]),
            expected: call(1, vec![Var(0)]),
        };
        (
            defs,
            goal,
            induct(0, Refl, bool_cases(1, Assumption(0), Refl)),
        )
    }
    fn append() -> (Vec<Definition>, Goal, Evidence) {
        let list = list_of(Type::Int);
        let params = vec![list.clone(), list.clone()];
        let defs = vec![
            Definition {
                params: params.clone(),
                result: list.clone(),
                decreasing: Some(0),
                body: cases(
                    Var(0),
                    Var(1),
                    concat(cons(Var(2), Nil(Type::Int)), call(0, vec![Var(3), Var(1)])),
                ),
            },
            Definition {
                params: params.clone(),
                result: list,
                decreasing: None,
                body: concat(Var(0), Var(1)),
            },
        ];
        let goal = Goal {
            params,
            actual: call(0, vec![Var(0), Var(1)]),
            expected: call(1, vec![Var(0), Var(1)]),
        };
        (
            defs,
            goal,
            induct(
                0,
                Refl,
                ConsCongruence {
                    head: Var(2),
                    hypothesis: 0,
                },
            ),
        )
    }
    #[test]
    fn exact_flags_fixture_and_mutations() {
        let (mut defs, goal, ev) = flags();
        assert_eq!(check(&defs, &goal, &ev), Ok(()));
        for wrong in [
            Refl,
            induct(0, Assumption(0), Refl),
            induct(0, Refl, bool_cases(1, Assumption(1), Refl)),
            induct(0, Refl, bool_cases(1, Refl, Assumption(0))),
            induct(0, Refl, induct(0, Refl, Refl)),
        ] {
            assert!(check(&defs, &goal, &wrong).is_err(), "{wrong:?}");
        }
        defs[0].body = cases(
            Var(0),
            Nil(Type::Bool),
            cond(Var(1), Nil(Type::Bool), call(0, vec![Var(2)])),
        );
        assert!(check(&defs, &goal, &ev).is_err());
    }
    #[test]
    fn exact_append_fixture_and_mutations() {
        let (mut defs, goal, ev) = append();
        assert_eq!(check(&defs, &goal, &ev), Ok(()));
        for head in [Int(0), Bool(false), Var(3), Var(4)] {
            let wrong = induct(
                0,
                Refl,
                ConsCongruence {
                    head,
                    hypothesis: 0,
                },
            );
            assert!(check(&defs, &goal, &wrong).is_err(), "{wrong:?}");
        }
        defs[0].body = cases(Var(0), Var(1), call(0, vec![Var(3), Var(1)]));
        assert!(check(&defs, &goal, &ev).is_err());
    }
    #[test]
    fn only_direct_strict_tail_and_well_typed_other_arguments() {
        let (defs, _, _) = append();
        for body in [
            cases(Var(0), Var(1), call(0, vec![Var(0), Var(1)])),
            cases(Var(0), Var(1), call(0, vec![Var(3), Var(2)])),
            cases(Var(0), Var(1), call(0, vec![Var(3), Var(4)])),
            cases(Var(0), Var(1), call(0, vec![Var(3)])),
            cases(Var(0), Var(1), call(0, vec![Var(3), Var(1), Var(1)])),
            cases(Var(0), Var(1), call(0, vec![cons(Var(2), Var(3)), Var(1)])),
            cases(
                Var(0),
                Var(1),
                call(0, vec![Var(3), cond(Bool(true), Var(1), Int(0))]),
            ),
            cases(
                Var(0),
                Var(1),
                call(0, vec![Var(3), call(0, vec![Var(0), Var(1)])]),
            ),
            // Aliased or deeper tails remain outside this direct-tail adapter.
            cases(
                Var(0),
                Var(1),
                Let {
                    value: b(Var(3)),
                    body: b(call(0, vec![Var(4), Var(1)])),
                },
            ),
            cases(
                Var(0),
                Var(1),
                cases(Var(3), Var(1), call(0, vec![Var(5), Var(1)])),
            ),
            cases(Var(0), call(0, vec![Var(0), Var(1)]), Var(3)),
            cases(Var(1), Var(0), call(0, vec![Var(3), Var(1)])),
            cases(
                Var(0),
                Var(1),
                cond(Bool(true), Var(3), call(0, vec![Var(0), Var(1)])),
            ),
            call(0, vec![Var(0), Var(1)]),
        ] {
            let mut def = defs[0].clone();
            def.body = body;
            assert!(check(&[def], &reflexive(), &Refl).is_err());
        }
        // The second parameter may be designated (not just parameter zero).
        let ty = list_of(Type::Int);
        let def = Definition {
            params: vec![ty.clone(), ty.clone()],
            result: ty,
            decreasing: Some(1),
            body: cases(Var(1), Var(0), cons(Var(2), call(0, vec![Var(0), Var(3)]))),
        };
        let goal = Goal {
            params: vec![],
            actual: call(0, vec![Nil(Type::Int), cons(Int(7), Nil(Type::Int))]),
            expected: cons(Int(7), Nil(Type::Int)),
        };
        assert_eq!(check(&[def], &goal, &Refl), Ok(()));
    }
    #[test]
    fn exact_reverse_acc_sample_with_changing_accumulator() {
        let ty = list_of(Type::Int);
        let defs = vec![
            Definition {
                params: vec![ty.clone(), ty.clone()],
                result: ty.clone(),
                decreasing: Some(0),
                body: cases(
                    Var(0),
                    Var(1),
                    call(
                        0,
                        vec![Var(3), concat(cons(Var(2), Nil(Type::Int)), Var(1))],
                    ),
                ),
            },
            Definition {
                params: vec![],
                result: ty,
                decreasing: None,
                body: call(
                    0,
                    vec![cons(Int(1), cons(Int(2), Nil(Type::Int))), Nil(Type::Int)],
                ),
            },
        ];
        let mut goal = Goal {
            params: vec![],
            actual: call(1, vec![]),
            expected: cons(Int(2), cons(Int(1), Nil(Type::Int))),
        };
        assert_eq!(
            crate::list_proof::check(&defs, &goal, &Refl, crate::list_proof::Limits::default()),
            Ok(())
        );
        assert_eq!(check(&defs, &goal, &Refl), Ok(()));
        goal.expected = cons(Int(1), cons(Int(2), Nil(Type::Int)));
        assert!(check(&defs, &goal, &Refl).is_err());
    }
    #[test]
    fn changing_arguments_on_both_sides_of_decreasing_parameter() {
        // Distinct scalar arguments before and after the decreasing list;
        // the source let still binds at level 5, not at a kernel IH or
        // one of the generalized parameter binder levels.
        let def = Definition {
            params: vec![Type::Int, list_of(Type::Int), Type::Int],
            result: Type::Int,
            decreasing: Some(1),
            body: cases(
                Var(1),
                Binary(BinaryOp::Sub, b(Var(0)), b(Var(2))),
                call(
                    0,
                    vec![
                        Let {
                            value: b(Binary(BinaryOp::Add, b(Var(0)), b(Var(3)))),
                            body: b(Var(5)),
                        },
                        Var(4),
                        Binary(BinaryOp::Add, b(Var(2)), b(Int(1))),
                    ],
                ),
            ),
        };
        let goal = Goal {
            params: vec![],
            actual: call(
                0,
                vec![Int(10), cons(Int(3), cons(Int(5), Nil(Type::Int))), Int(2)],
            ),
            expected: Int(14),
        };
        assert_eq!(
            crate::list_proof::check(
                std::slice::from_ref(&def),
                &goal,
                &Refl,
                crate::list_proof::Limits::default()
            ),
            Ok(())
        );
        assert_eq!(check(&[def], &goal, &Refl), Ok(()));
    }
    #[test]
    fn changed_argument_can_use_specialized_list_and_nested_strict_call() {
        let ty = list_of(Type::Int);
        let mut def = Definition {
            params: vec![ty.clone(), ty.clone()],
            result: ty,
            decreasing: Some(0),
            body: cases(Var(0), Var(1), call(0, vec![Var(3), Var(0)])),
        };
        let mut goal = Goal {
            params: vec![],
            actual: call(
                0,
                vec![cons(Int(1), cons(Int(2), Nil(Type::Int))), Nil(Type::Int)],
            ),
            expected: cons(Int(2), Nil(Type::Int)),
        };
        assert_eq!(check(std::slice::from_ref(&def), &goal, &Refl), Ok(()));
        // Both calls decrease on the exact same tail. The inner result
        // becomes the outer call's accumulator rather than being erased.
        def.body = cases(
            Var(0),
            Var(1),
            call(0, vec![Var(3), call(0, vec![Var(3), cons(Var(2), Var(1))])]),
        );
        goal.expected = cons(Int(2), cons(Int(2), cons(Int(1), Nil(Type::Int))));
        assert_eq!(check(&[def], &goal, &Refl), Ok(()));
    }
    #[test]
    fn every_definition_and_inactive_branch_is_checked() {
        let malformed = [
            Definition {
                params: vec![],
                result: Type::Int,
                body: Bool(false),
                decreasing: None,
            },
            Definition {
                params: vec![],
                result: Type::Int,
                body: cond(Bool(true), Int(0), Unit),
                decreasing: None,
            },
            Definition {
                params: vec![],
                result: Type::Int,
                body: call(1, vec![]),
                decreasing: None,
            },
            Definition {
                params: vec![],
                result: Type::Int,
                body: call(0, vec![]),
                decreasing: None,
            },
            Definition {
                params: vec![Type::Int],
                result: Type::Int,
                body: Var(0),
                decreasing: Some(0),
            },
            Definition {
                params: vec![],
                result: Type::Int,
                body: Var(0),
                decreasing: None,
            },
        ];
        for def in malformed {
            assert!(check(&[def], &reflexive(), &Refl).is_err());
        }
        let goal = Goal {
            params: vec![],
            actual: Int(1),
            expected: Bool(true),
        };
        assert!(check(&[], &goal, &Refl).is_err());
        let goal = Goal {
            params: vec![],
            actual: Int(1),
            expected: Int(2),
        };
        assert!(check(&[], &goal, &Refl).is_err());
        assert!(check(&[], &reflexive(), &Assumption(0)).is_err());
    }
    #[test]
    fn typed_lets_nested_lists_and_cases_preserve_scope() {
        let nested = list_of(list_of(Type::Unit));
        let goal = Goal {
            params: vec![nested.clone(), Type::Bool],
            actual: Term::Let {
                value: b(Var(0)),
                body: b(cases(
                    Var(2),
                    Nil(list_of(Type::Unit)),
                    cond(Var(1), cons(Var(3), Var(4)), Var(2)),
                )),
            },
            expected: Var(0),
        };
        let ev = induct(0, Refl, bool_cases(1, Refl, Refl));
        assert_eq!(check(&[], &goal, &ev), Ok(()));
        // Prior IH depends on the tail. Induction under that hypothesis must
        // not silently reuse it at a different list value.
        assert_eq!(
            check(&[], &goal, &induct(0, Refl, induct(3, Refl, Refl))),
            Err(Error::DependentAssumption)
        );
    }
    #[test]
    fn bool_case_specializes_dependent_hypothesis_and_independent_nested_induction() {
        let ty = list_of(Type::Int);
        let selected = cond(Var(1), Var(0), Nil(Type::Int));
        let goal = Goal {
            params: vec![ty.clone(), Type::Bool],
            actual: selected.clone(),
            expected: selected,
        };
        let ev = induct(
            0,
            Refl,
            bool_cases(
                1,
                Refl,
                ConsCongruence {
                    head: Var(2),
                    hypothesis: 0,
                },
            ),
        );
        assert_eq!(check(&[], &goal, &ev), Ok(()));
        // The second parameter is unused by the existing induction hypothesis.
        let goal = Goal {
            params: vec![ty.clone(), ty],
            actual: Var(0),
            expected: Var(0),
        };
        assert_eq!(
            check(&[], &goal, &induct(0, Refl, induct(1, Refl, Refl))),
            Ok(())
        );
    }
}
