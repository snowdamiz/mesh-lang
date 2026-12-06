//! Separate, bounded named-variable checker for the experimental dependent syntax.
//! No primary kernel judgments, reductions, or checked handles are used.
use crate::dependent::{
    Declaration, Elimination, Expr, GlobalId, InductiveFamily, Node, Primitive,
    MAX_CERTIFICATE_ELEMENTS, MAX_ENV_CERTIFICATE_ELEMENTS,
};
use crate::scalar::{self, BinaryOp, Model, Node as ScalarNode, NodeId, Sort, UnaryOp};
use crate::scalar_certificate::{Certificate, MAX_BDD_NODES, MAX_GATE_ROOTS};
use crate::{scalar_circuit, scalar_independent};
use std::{collections::BTreeMap, sync::Arc};

const FUEL: usize = 2_000_000;
const ARENA_LIMIT: usize = 300_000;
const DEPTH: usize = 128;
const SORT_LIMIT: u8 = 8;
const GLOBAL_LIMIT: usize = 16_384;
const TELESCOPE_LIMIT: usize = 64;
const CONSTRUCTOR_LIMIT: usize = 256;

// Separate from named-arena fuel: reserve the full circuit builder,
// polynomial normalizer and secondary BDD checker ceilings on every request.
// This allowance admits the two signed library lemmas without weakening the
// ordinary syntax/normalization budget or permitting unbounded replay.
const SCALAR_REQUEST_LIMIT: usize = 2;
const SCALAR_CHECK_COST: usize = scalar_circuit::MAX_BUILD_STEPS
    + scalar_circuit::MAX_POLYNOMIAL_WORK
    + scalar_independent::MAX_INDEPENDENT_STEPS;
const SCALAR_LINEAR_COST: usize =
    MAX_BDD_NODES + MAX_GATE_ROOTS + scalar::MAX_NODES + 64 * scalar::MAX_INPUTS;
const SCALAR_FUEL: usize = SCALAR_REQUEST_LIMIT * (SCALAR_CHECK_COST + SCALAR_LINEAR_COST);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndependentDependentError {
    Limit,
    Allocation,
    Universe,
    Scope,
    UnknownGlobal(GlobalId),
    DuplicateGlobal(GlobalId),
    ExpectedSort,
    ExpectedFunction,
    ExpectedProposition,
    TypeMismatch,
    PrimitiveArity,
    NaturalOverflow,
    InvalidFamily,
    NonPositive,
    NonUniform,
    FieldUniverse,
    PropElimination,
    BranchCount,
    UnsupportedScalarProof,
    InvalidScalarCertificate,
    InDeclaration(GlobalId, Box<IndependentDependentError>),
}

impl std::fmt::Display for IndependentDependentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for IndependentDependentError {}

type Error = IndependentDependentError;
type Result<T> = std::result::Result<T, Error>;
type Term = usize;
type Name = usize;
type Context = Vec<(Name, Term)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Head {
    Sort(u8),
    Var(Name),
    Global(GlobalId),
    Pi(Name),
    Lam(Name),
    Let(Name),
    App,
    Bool,
    Int,
    Nat,
    B(bool),
    I(u64),
    N(u64),
    Op(Primitive),
    Eq,
    Refl,
    Transport,
    ScalarProof(usize),
    BoolCase(u8),
    NatCase(Elimination, u8),
    Elim(GlobalId, Elimination, u8),
}

#[derive(Clone)]
struct Tree {
    head: Head,
    args: Vec<Term>,
    depth: usize,
    certificate_elements: usize,
}

#[derive(Clone, Copy)]
struct Entry {
    ty: Term,
    body: Option<Term>,
}

#[derive(Clone)]
struct Ctor {
    id: GlobalId,
    fields: usize,
    recursive: Vec<usize>,
}

#[derive(Clone)]
struct Family {
    params: usize,
    indices: usize,
    sort: u8,
    ctors: Vec<Ctor>,
}

struct Checker {
    terms: Vec<Tree>,
    names: Name,
    fuel: usize,
    certificates: Vec<Arc<Certificate>>,
    imported_certificate_elements: usize,
    retained_certificate_elements: usize,
    scalar_requests: usize,
    scalar_fuel: usize,
    globals: BTreeMap<GlobalId, Entry>,
    families: BTreeMap<GlobalId, Family>,
}

/// Recheck a complete, ordered public syntax environment from scratch.
/// A limit or unsupported form is a rejection, never a provisional verdict.
pub fn check_declarations(
    declarations: &[Declaration],
) -> std::result::Result<(), IndependentDependentError> {
    if declarations.len() > GLOBAL_LIMIT {
        return Err(Error::Limit);
    }
    let mut c = Checker::new();
    for declaration in declarations {
        let (id, result) = match declaration {
            Declaration::Definition { id, ty, body } => (*id, c.definition(*id, ty, body, false)),
            Declaration::Theorem {
                id,
                proposition,
                evidence,
            } => (*id, c.definition(*id, proposition, evidence, true)),
            Declaration::Inductive(f) => (f.id, c.family(f)),
        };
        result.map_err(|e| Error::InDeclaration(id, Box::new(e)))?;
    }
    Ok(())
}

impl Checker {
    fn new() -> Self {
        Self {
            terms: Vec::new(),
            names: 0,
            fuel: FUEL,
            certificates: Vec::new(),
            imported_certificate_elements: 0,
            retained_certificate_elements: 0,
            scalar_requests: 0,
            scalar_fuel: SCALAR_FUEL,
            globals: BTreeMap::new(),
            families: BTreeMap::new(),
        }
    }

    fn tick(&mut self, depth: usize) -> Result<()> {
        if depth > DEPTH || self.fuel == 0 {
            return Err(Error::Limit);
        }
        self.charge(1)
    }

    fn charge(&mut self, amount: usize) -> Result<()> {
        self.fuel = self.fuel.checked_sub(amount).ok_or(Error::Limit)?;
        Ok(())
    }

    fn add(&mut self, head: Head, args: Vec<Term>) -> Result<Term> {
        self.charge(1 + args.len())?;
        let depth = 1 + args.iter().map(|&t| self.terms[t].depth).max().unwrap_or(0);
        if depth > DEPTH || self.terms.len() >= ARENA_LIMIT {
            return Err(Error::Limit);
        }
        // The arena is a DAG, but each child edge counts its full expanded
        // certificate payload. This also bounds reconstructed expressions
        // (substitution, reductions and signatures), not just raw imports.
        let mut certificate_elements = match head {
            Head::ScalarProof(index) => {
                let c = &self.certificates[index];
                c.nodes.len() + c.gate_roots.len()
            }
            _ => 0,
        };
        for &child in &args {
            certificate_elements =
                certificate_elements.saturating_add(self.terms[child].certificate_elements);
        }
        if certificate_elements > MAX_CERTIFICATE_ELEMENTS {
            return Err(Error::Limit);
        }
        let t = self.terms.len();
        self.terms.push(Tree {
            head,
            args,
            depth,
            certificate_elements,
        });
        Ok(t)
    }

    fn leaf(&mut self, head: Head) -> Result<Term> {
        self.add(head, vec![])
    }

    fn fresh(&mut self) -> Result<Name> {
        self.tick(0)?;
        self.names += 1; // bounded by fuel
        Ok(self.names)
    }

    fn import(&mut self, e: &Expr, scope: &mut Vec<Name>, d: usize) -> Result<Term> {
        self.tick(d)?;
        use Node::*;
        let (head, children): (Head, Vec<&Expr>) = match e.node() {
            Sort(i) => (Head::Sort(*i), vec![]),
            Local(i) => {
                let offset = (*i as usize).checked_add(1).ok_or(Error::Scope)?;
                let pos = scope.len().checked_sub(offset).ok_or(Error::Scope)?;
                (Head::Var(scope[pos]), vec![])
            }
            Global(id) => (Head::Global(*id), vec![]),
            Pi(a, b) | Lam(a, b) => {
                let name = self.fresh()?;
                let domain = self.import(a, scope, d + 1)?;
                scope.push(name);
                let body = self.import(b, scope, d + 1)?;
                scope.pop();
                let h = if matches!(e.node(), Pi(..)) {
                    Head::Pi(name)
                } else {
                    Head::Lam(name)
                };
                return self.add(h, vec![domain, body]);
            }
            Let(a, v, b) => {
                let domain = self.import(a, scope, d + 1)?;
                let val = self.import(v, scope, d + 1)?;
                let name = self.fresh()?;
                scope.push(name);
                let body = self.import(b, scope, d + 1)?;
                scope.pop();
                return self.add(Head::Let(name), vec![domain, val, body]);
            }
            App(a, b) => (Head::App, vec![a, b]),
            Bool => (Head::Bool, vec![]),
            Int => (Head::Int, vec![]),
            Nat => (Head::Nat, vec![]),
            BoolLit(b) => (Head::B(*b), vec![]),
            IntLit(n) => (Head::I(*n), vec![]),
            NatLit(n) => (Head::N(*n), vec![]),
            Prim(p, args) => (Head::Op(*p), args.iter().collect()),
            Eq(a, x, y) => (Head::Eq, vec![a, x, y]),
            Refl(a, x) => (Head::Refl, vec![a, x]),
            Transport(a, x, y, m, q, v) => (Head::Transport, vec![a, x, y, m, q, v]),
            ScalarProof {
                proposition,
                certificate,
            } => {
                if certificate.nodes.len() > MAX_BDD_NODES
                    || certificate.gate_roots.len() > MAX_GATE_ROOTS
                    || self.certificates.len() >= ARENA_LIMIT
                {
                    return Err(Error::Limit);
                }
                // Account each import occurrence, even when the certificate
                // Arc was already imported. No deduplication by pointer.
                self.imported_certificate_elements = self
                    .imported_certificate_elements
                    .saturating_add(certificate.nodes.len() + certificate.gate_roots.len());
                if self.imported_certificate_elements > MAX_ENV_CERTIFICATE_ELEMENTS {
                    return Err(Error::Limit);
                }
                // Evidence is for a closed proposition even under a binder.
                let prop = self.import(proposition, &mut vec![], d + 1)?;
                let index = self.certificates.len();
                self.certificates.push(Arc::clone(certificate));
                return self.add(Head::ScalarProof(index), vec![prop]);
            }
            BoolEliminate {
                motive_sort,
                motive,
                subject,
                on_false,
                on_true,
            } => (
                Head::BoolCase(*motive_sort),
                vec![motive, subject, on_false, on_true],
            ),
            NatEliminate {
                kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } => (
                Head::NatCase(*kind, *motive_sort),
                vec![motive, subject, zero, succ],
            ),
            Eliminate {
                family,
                kind,
                motive_sort,
                motive,
                subject,
                branches,
            } => (
                Head::Elim(*family, *kind, *motive_sort),
                [motive, subject]
                    .into_iter()
                    .chain(branches.iter())
                    .collect(),
            ),
        };
        let mut args = Vec::with_capacity(children.len());
        for child in children {
            args.push(self.import(child, scope, d + 1)?);
        }
        self.add(head, args)
    }

    // Simultaneous, nonrecursive-in-the-range substitution. Freshen EVERY
    // traversed binder; substitutions into the binder domain use the old map.
    // In particular a reused closed global cannot capture a free variable.
    fn substitute(&mut self, t: Term, map: &mut Vec<(Name, Term)>, d: usize) -> Result<Term> {
        self.tick(d)?;
        let Tree { mut head, args, .. } = self.terms[t].clone();
        if let Head::Var(x) = head {
            return Ok(map
                .iter()
                .rev()
                .find(|(n, _)| *n == x)
                .map_or(t, |&(_, v)| v));
        }
        if args.is_empty() {
            return Ok(t);
        }
        let binder = match head {
            Head::Pi(x) | Head::Lam(x) | Head::Let(x) => Some(x),
            _ => None,
        };
        let mut out = Vec::with_capacity(args.len());
        let body_pos = args.len() - 1;
        for (i, child) in args.into_iter().enumerate() {
            if let Some(x) = binder.filter(|_| i == body_pos) {
                let y = self.fresh()?;
                let var = self.leaf(Head::Var(y))?;
                map.push((x, var));
                out.push(self.substitute(child, map, d + 1)?);
                map.pop();
                head = match head {
                    Head::Pi(_) => Head::Pi(y),
                    Head::Lam(_) => Head::Lam(y),
                    Head::Let(_) => Head::Let(y),
                    _ => unreachable!(),
                };
            } else {
                out.push(self.substitute(child, map, d + 1)?);
            }
        }
        self.add(head, out)
    }

    fn replace(&mut self, t: Term, name: Name, with: Term, d: usize) -> Result<Term> {
        self.substitute(t, &mut vec![(name, with)], d)
    }

    fn app(&mut self, f: Term, a: Term) -> Result<Term> {
        self.add(Head::App, vec![f, a])
    }

    fn apply(&mut self, mut f: Term, args: &[Term]) -> Result<Term> {
        for &a in args {
            f = self.app(f, a)?;
        }
        Ok(f)
    }

    fn pi_over(&mut self, domains: &Context, mut target: Term) -> Result<Term> {
        for &(n, ty) in domains.iter().rev() {
            target = self.add(Head::Pi(n), vec![ty, target])?;
        }
        Ok(target)
    }

    fn sort(&mut self, t: Term, ctx: &mut Context, d: usize) -> Result<u8> {
        let ty = self.infer(t, ctx, d + 1)?;
        let ty = self.head(ty, d + 1)?;
        match self.terms[ty].head {
            Head::Sort(i) => Ok(i),
            _ => Err(Error::ExpectedSort),
        }
    }

    fn check(&mut self, t: Term, expected: Term, ctx: &mut Context, d: usize) -> Result<()> {
        let actual = self.infer(t, ctx, d + 1)?;
        if self.equal(actual, expected, d + 1)? {
            Ok(())
        } else {
            Err(Error::TypeMismatch)
        }
    }

    // Open a binder at a globally fresh atom even when inspecting a reused
    // signature under another binder. Local types never need index shifting.
    fn open(&mut self, name: Name, body: Term, d: usize) -> Result<(Name, Term, Term)> {
        let n = self.fresh()?;
        let var = self.leaf(Head::Var(n))?;
        let b = self.replace(body, name, var, d + 1)?;
        Ok((n, var, b))
    }

    fn infer(&mut self, t: Term, ctx: &mut Context, d: usize) -> Result<Term> {
        self.tick(d)?;
        use Head::*;
        let Tree { head, args: a, .. } = self.terms[t].clone();
        match head {
            Sort(i) if i < SORT_LIMIT => self.leaf(Sort(i + 1)),
            Sort(_) => Err(Error::Universe),
            Var(n) => ctx
                .iter()
                .rev()
                .find(|(x, _)| *x == n)
                .map(|&(_, ty)| ty)
                .ok_or(Error::Scope),
            Global(id) => Ok(self.entry(id)?.ty),
            Bool | Int | Nat => self.leaf(Sort(1)),
            B(_) => self.leaf(Bool),
            I(_) => self.leaf(Int),
            N(_) => self.leaf(Nat),
            Pi(n) | Lam(n) | Let(n) => {
                let domain_sort = self.sort(a[0], ctx, d + 1)?;
                if matches!(head, Let(_)) {
                    self.check(a[1], a[0], ctx, d + 1)?;
                }
                let (name, _, body) = self.open(n, *a.last().unwrap(), d + 1)?;
                ctx.push((name, a[0]));
                let ty = match head {
                    Pi(_) => {
                        let s = self.sort(body, ctx, d + 1)?;
                        self.leaf(Sort(if s == 0 { 0 } else { domain_sort.max(s) }))?
                    }
                    Lam(_) => {
                        let b = self.infer(body, ctx, d + 1)?;
                        self.sort(b, ctx, d + 1)?;
                        self.add(Pi(name), vec![a[0], b])?
                    }
                    Let(_) => {
                        let b = self.infer(body, ctx, d + 1)?;
                        self.replace(b, name, a[1], d + 1)?
                    }
                    _ => unreachable!(),
                };
                ctx.pop();
                Ok(ty)
            }
            App => {
                let ty = self.infer(a[0], ctx, d + 1)?;
                let (name, dom, body) = self.function(ty, d + 1)?;
                self.check(a[1], dom, ctx, d + 1)?;
                self.replace(body, name, a[1], d + 1)
            }
            Op(p) => {
                let (input, output, arity) = signature(p);
                if a.len() != arity {
                    return Err(Error::PrimitiveArity);
                }
                let ty = self.leaf(input)?;
                for arg in a {
                    self.check(arg, ty, ctx, d + 1)?;
                }
                self.leaf(output)
            }
            Eq | Refl => {
                self.sort(a[0], ctx, d + 1)?;
                self.check(a[1], a[0], ctx, d + 1)?;
                if head == Eq {
                    self.check(a[2], a[0], ctx, d + 1)?;
                    self.leaf(Sort(0))
                } else {
                    self.add(Eq, vec![a[0], a[1], a[1]])
                }
            }
            ScalarProof(index) => {
                self.check_scalar_proof(a[0], index, d + 1)?;
                Ok(a[0])
            }
            Transport => {
                self.sort(a[0], ctx, d + 1)?;
                self.check(a[1], a[0], ctx, d + 1)?;
                self.check(a[2], a[0], ctx, d + 1)?;
                let ty = self.infer(a[3], ctx, d + 1)?;
                let (n, dom, body) = self.function(ty, d + 1)?;
                if !self.equal(dom, a[0], d + 1)? {
                    return Err(Error::TypeMismatch);
                }
                let (_, _, b) = self.open(n, body, d + 1)?;
                let b = self.head(b, d + 1)?;
                if !matches!(self.terms[b].head, Sort(_)) {
                    return Err(Error::ExpectedSort);
                }
                let eq = self.add(Eq, vec![a[0], a[1], a[2]])?;
                self.check(a[4], eq, ctx, d + 1)?;
                let from = self.app(a[3], a[1])?;
                self.check(a[5], from, ctx, d + 1)?;
                self.app(a[3], a[2])
            }
            BoolCase(s) => self.primitive_elim(None, s, &a, ctx, d + 1),
            NatCase(k, s) => self.primitive_elim(Some(k), s, &a, ctx, d + 1),
            Elim(f, k, s) => self.elimination(f, k, s, &a, ctx, d + 1),
        }
    }

    fn function(&mut self, t: Term, d: usize) -> Result<(Name, Term, Term)> {
        let t = self.head(t, d + 1)?;
        let tree = &self.terms[t];
        match tree.head {
            Head::Pi(n) => Ok((n, tree.args[0], tree.args[1])),
            _ => Err(Error::ExpectedFunction),
        }
    }

    fn primitive_elim(
        &mut self,
        kind: Option<Elimination>,
        s: u8,
        a: &[Term],
        ctx: &mut Context,
        d: usize,
    ) -> Result<Term> {
        if s >= SORT_LIMIT {
            return Err(Error::Universe);
        }
        let subject_ty = self.leaf(if kind.is_some() {
            Head::Nat
        } else {
            Head::Bool
        })?;
        let sort = self.leaf(Head::Sort(s))?;
        let n = self.fresh()?;
        let motive_ty = self.add(Head::Pi(n), vec![subject_ty, sort])?;
        self.sort(motive_ty, ctx, d + 1)?;
        self.check(a[0], motive_ty, ctx, d + 1)?;
        self.check(a[1], subject_ty, ctx, d + 1)?;
        let zero = self.leaf(if kind.is_some() {
            Head::N(0)
        } else {
            Head::B(false)
        })?;
        let zty = self.app(a[0], zero)?;
        self.check(a[2], zty, ctx, d + 1)?;
        let other = if let Some(k) = kind {
            let p = self.fresh()?;
            let pred = self.leaf(Head::Var(p))?;
            let succ = self.add(Head::Op(Primitive::NatSucc), vec![pred])?;
            let mut target = self.app(a[0], succ)?;
            let mut domains = vec![(p, subject_ty)];
            if k == Elimination::Induction {
                let h = self.fresh()?;
                let ih = self.app(a[0], pred)?;
                domains.push((h, ih));
            }
            target = self.pi_over(&domains, target)?;
            self.sort(target, ctx, d + 1)?;
            target
        } else {
            let b = self.leaf(Head::B(true))?;
            self.app(a[0], b)?
        };
        self.check(a[3], other, ctx, d + 1)?;
        self.app(a[0], a[1])
    }

    fn entry(&self, id: GlobalId) -> Result<Entry> {
        self.globals
            .get(&id)
            .copied()
            .ok_or(Error::UnknownGlobal(id))
    }

    fn unused(&self, id: GlobalId) -> Result<()> {
        if self.globals.contains_key(&id) {
            Err(Error::DuplicateGlobal(id))
        } else {
            Ok(())
        }
    }

    // Count every retained signature/body, including copies of parameter
    // domains in each constructed constructor signature. A shared arena
    // index is not a discount. On failure the entire checker is discarded.
    fn account_retained(&mut self, term: Term) -> Result<()> {
        self.retained_certificate_elements = self
            .retained_certificate_elements
            .saturating_add(self.terms[term].certificate_elements);
        if self.retained_certificate_elements > MAX_ENV_CERTIFICATE_ELEMENTS {
            return Err(Error::Limit);
        }
        Ok(())
    }

    fn definition(&mut self, id: GlobalId, ty: &Expr, body: &Expr, theorem: bool) -> Result<()> {
        self.unused(id)?;
        if self.globals.len() >= GLOBAL_LIMIT {
            return Err(Error::Limit);
        }
        let ty = self.import(ty, &mut vec![], 0)?;
        let body = self.import(body, &mut vec![], 0)?;
        self.account_retained(ty)?;
        self.account_retained(body)?;
        let mut ctx = vec![];
        let s = self.sort(ty, &mut ctx, 0)?;
        if theorem && s != 0 {
            return Err(Error::ExpectedProposition);
        }
        self.check(body, ty, &mut ctx, 0)?;
        self.globals.insert(
            id,
            Entry {
                ty,
                body: Some(body),
            },
        );
        Ok(())
    }

    fn telescope(
        &mut self,
        expressions: &[Expr],
        ctx: &mut Context,
        scope: &mut Vec<Name>,
    ) -> Result<()> {
        for e in expressions {
            let ty = self.import(e, scope, 0)?;
            self.sort(ty, ctx, 0)?;
            let n = self.fresh()?;
            scope.push(n);
            ctx.push((n, ty));
        }
        Ok(())
    }

    fn family(&mut self, f: &InductiveFamily) -> Result<()> {
        let p = f.parameters.len();
        let i = f.indices.len();
        if p.saturating_add(i) > TELESCOPE_LIMIT
            || f.constructors.len() > CONSTRUCTOR_LIMIT
            || self.globals.len() + 1 + f.constructors.len() > GLOBAL_LIMIT
        {
            return Err(Error::Limit);
        }
        self.unused(f.id)?;
        if f.sort >= SORT_LIMIT {
            return Err(Error::Universe);
        }
        let mut params = vec![];
        let mut names = vec![];
        self.telescope(&f.parameters, &mut params, &mut names)?;
        let mut arity_ctx = params.clone();
        let mut all_names = names.clone();
        self.telescope(&f.indices, &mut arity_ctx, &mut all_names)?;
        let end = self.leaf(Head::Sort(f.sort))?;
        let ty = self.pi_over(&arity_ctx, end)?;
        self.account_retained(ty)?;
        self.sort(ty, &mut vec![], 0)?;
        self.globals.insert(f.id, Entry { ty, body: None });
        let mut info = Family {
            params: p,
            indices: i,
            sort: f.sort,
            ctors: vec![],
        };
        let mut pending = BTreeMap::new();
        for ctor in &f.constructors {
            self.tick(0)?;
            self.unused(ctor.id)?;
            if pending.contains_key(&ctor.id) {
                return Err(Error::DuplicateGlobal(ctor.id));
            }
            if p.saturating_add(ctor.fields.len()) > TELESCOPE_LIMIT {
                return Err(Error::Limit);
            }
            let mut ctx = params.clone();
            let mut scope = names.clone();
            let mut recursive = vec![];
            for (j, e) in ctor.fields.iter().enumerate() {
                let field = self.import(e, &mut scope, 0)?;
                // Check raw (unreduced) syntax, including annotations and erased
                // subterms. Only a direct, saturated, uniform recursive field.
                if self.mentions(field, f.id, 0)? {
                    let args = self.family_args(field, f.id, p + i).map_err(|e| {
                        if e == Error::InvalidFamily {
                            Error::NonPositive
                        } else {
                            e
                        }
                    })?;
                    self.uniform(&args, &names, f.id)?;
                    recursive.push(j);
                }
                let s = self.sort(field, &mut ctx, 0)?;
                if f.sort != 0 && s > f.sort {
                    return Err(Error::FieldUniverse);
                }
                let name = self.fresh()?;
                ctx.push((name, field));
                scope.push(name);
            }
            let result = self.import(&ctor.result, &mut scope, 0)?;
            let args = self.family_args(result, f.id, p + i)?;
            self.uniform(&args, &names, f.id)?;
            if self.sort(result, &mut ctx, 0)? != f.sort {
                return Err(Error::InvalidFamily);
            }
            let ty = self.pi_over(&ctx, result)?;
            self.account_retained(ty)?;
            self.sort(ty, &mut vec![], 0)?;
            pending.insert(ctor.id, Entry { ty, body: None });
            info.ctors.push(Ctor {
                id: ctor.id,
                fields: ctor.fields.len(),
                recursive,
            });
        }
        self.globals.extend(pending);
        self.families.insert(f.id, info);
        Ok(())
    }

    fn mentions(&mut self, t: Term, family: GlobalId, d: usize) -> Result<bool> {
        self.tick(d)?;
        let tree = self.terms[t].clone();
        if matches!(tree.head,Head::Global(f)|Head::Elim(f,..) if f==family) {
            return Ok(true);
        }
        for arg in tree.args {
            if self.mentions(arg, family, d + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn uniform(&mut self, args: &[Term], names: &[Name], f: GlobalId) -> Result<()> {
        for (&a, &n) in args.iter().zip(names) {
            if self.terms[a].head != Head::Var(n) {
                return Err(Error::NonUniform);
            }
        }
        for &a in &args[names.len()..] {
            if self.mentions(a, f, 0)? {
                return Err(Error::NonPositive);
            }
        }
        Ok(())
    }

    fn spine(&mut self, mut t: Term) -> Result<(Head, Vec<Term>)> {
        let mut args = vec![];
        while self.terms[t].head == Head::App {
            self.tick(0)?;
            args.push(self.terms[t].args[1]);
            t = self.terms[t].args[0];
        }
        args.reverse();
        Ok((self.terms[t].head, args))
    }

    fn family_args(&mut self, t: Term, f: GlobalId, arity: usize) -> Result<Vec<Term>> {
        let (h, args) = self.spine(t)?;
        if h != Head::Global(f) || args.len() != arity {
            return Err(Error::InvalidFamily);
        }
        Ok(args)
    }

    // Instantiate parameter binders using checked arguments; open remaining
    // telescope at fresh atoms. Their domains retain the actual dependencies.
    fn unpack(
        &mut self,
        id: GlobalId,
        params: &[Term],
        count: usize,
        d: usize,
    ) -> Result<(Context, Vec<Term>, Term)> {
        let mut ty = self.entry(id)?.ty;
        for &arg in params {
            let (n, _, body) = self.function(ty, d + 1)?;
            ty = self.replace(body, n, arg, d + 1)?;
        }
        let mut domains = vec![];
        let mut vars = vec![];
        for _ in 0..count {
            let (n, dom, body) = self.function(ty, d + 1)?;
            let (name, var, b) = self.open(n, body, d + 1)?;
            domains.push((name, dom));
            vars.push(var);
            ty = b;
        }
        Ok((domains, vars, ty))
    }

    fn motive_at(&mut self, motive: Term, indices: &[Term], subject: Term) -> Result<Term> {
        let m = self.apply(motive, indices)?;
        self.app(m, subject)
    }

    fn elimination(
        &mut self,
        f: GlobalId,
        k: Elimination,
        s: u8,
        a: &[Term],
        ctx: &mut Context,
        d: usize,
    ) -> Result<Term> {
        let info = self.families.get(&f).cloned().ok_or(Error::InvalidFamily)?;
        if s >= SORT_LIMIT {
            return Err(Error::Universe);
        }
        if info.sort == 0 && s != 0 && !info.ctors.is_empty() {
            return Err(Error::PropElimination);
        }
        if a.len() != 2 + info.ctors.len() {
            return Err(Error::BranchCount);
        }
        let ty = self.infer(a[1], ctx, d + 1)?;
        let ty = self.head(ty, d + 1)?;
        let args = self.family_args(ty, f, info.params + info.indices)?;
        let (p, i) = args.split_at(info.params);

        let (mut ds, vars, _) = self.unpack(f, p, info.indices, d + 1)?;
        let family = self.leaf(Head::Global(f))?;
        let family = self.apply(family, p)?;
        let subject_ty = self.apply(family, &vars)?;
        ds.push((self.fresh()?, subject_ty));
        let sort = self.leaf(Head::Sort(s))?;
        let motive_ty = self.pi_over(&ds, sort)?;
        self.sort(motive_ty, ctx, d + 1)?;
        self.check(a[0], motive_ty, ctx, d + 1)?;

        for (ctor, &branch) in info.ctors.iter().zip(&a[2..]) {
            let (mut fields, vars, result) = self.unpack(ctor.id, p, ctor.fields, d + 1)?;
            let args = self.family_args(result, f, info.params + info.indices)?;
            let c = self.leaf(Head::Global(ctor.id))?;
            let c = self.apply(c, p)?;
            let c = self.apply(c, &vars)?;
            let target = self.motive_at(a[0], &args[info.params..], c)?;
            if k == Elimination::Induction {
                for &j in &ctor.recursive {
                    let field_args =
                        self.family_args(fields[j].1, f, info.params + info.indices)?;
                    let ih = self.motive_at(a[0], &field_args[info.params..], vars[j])?;
                    fields.push((self.fresh()?, ih));
                }
            }
            let branch_ty = self.pi_over(&fields, target)?;
            self.sort(branch_ty, ctx, d + 1)?;
            self.check(branch, branch_ty, ctx, d + 1)?;
        }
        self.motive_at(a[0], i, a[1])
    }

    // Evaluate only enough to expose the head. Recursion of induction is
    // represented by syntax, so ignored induction hypotheses are not forced.
    fn head(&mut self, mut t: Term, d: usize) -> Result<Term> {
        use Head::*;
        loop {
            self.tick(d)?;
            let Tree {
                head, args: mut a, ..
            } = self.terms[t].clone();
            t = match head {
                Global(id) => match self.entry(id)?.body {
                    Some(b) => b,
                    None => return Ok(t),
                },
                App => {
                    let f = self.head(a[0], d + 1)?;
                    if let Lam(n) = self.terms[f].head {
                        self.replace(self.terms[f].args[1], n, a[1], d + 1)?
                    } else {
                        if f == a[0] {
                            return Ok(t);
                        }
                        a[0] = f;
                        return self.add(head, a);
                    }
                }
                Let(n) => self.replace(a[2], n, a[1], d + 1)?,
                Transport => {
                    let q = self.head(a[4], d + 1)?;
                    if self.terms[q].head == Refl {
                        a[5]
                    } else {
                        a[4] = q;
                        return self.add(head, a);
                    }
                }
                Op(op) => {
                    for arg in &mut a {
                        *arg = self.head(*arg, d + 1)?;
                    }
                    let heads: Vec<_> = a.iter().map(|&x| self.terms[x].head).collect();
                    match compute(op, &heads)? {
                        Some(h) => self.leaf(h)?,
                        None => return self.add(head, a),
                    }
                }
                BoolCase(_) => {
                    a[1] = self.head(a[1], d + 1)?;
                    match self.terms[a[1]].head {
                        B(false) => a[2],
                        B(true) => a[3],
                        _ => return self.add(head, a),
                    }
                }
                NatCase(k, _) => {
                    a[1] = self.head(a[1], d + 1)?;
                    if self.terms[a[1]].head == N(0) {
                        a[2]
                    } else {
                        let pred = match self.terms[a[1]].head {
                            N(n) => self.leaf(N(n - 1))?,
                            Op(Primitive::NatSucc) if self.terms[a[1]].args.len() == 1 => {
                                self.terms[a[1]].args[0]
                            }
                            _ => return self.add(head, a),
                        };
                        let b = self.app(a[3], pred)?;
                        if k == Elimination::Induction {
                            a[1] = pred;
                            let ih = self.add(head, a)?;
                            self.app(b, ih)?
                        } else {
                            b
                        }
                    }
                }
                Elim(f, k, _) => {
                    a[1] = self.head(a[1], d + 1)?;
                    let (h, args) = self.spine(a[1])?;
                    let info = self.families.get(&f).ok_or(Error::InvalidFamily)?;
                    let count = info.ctors.len();
                    let params = info.params;
                    let selected = info
                        .ctors
                        .iter()
                        .enumerate()
                        .find(|(_, c)| h == Global(c.id) && args.len() == params + c.fields)
                        .map(|(j, c)| (j, c.recursive.clone()));
                    self.charge(count)?;
                    let Some((j, recursive)) = selected else {
                        return self.add(head, a);
                    };
                    let fields = &args[params..];
                    let mut b = self.apply(a[2 + j], fields)?;
                    if k == Elimination::Induction {
                        for r in recursive {
                            let mut child = a.clone();
                            child[1] = fields[r];
                            let ih = self.add(head, child)?;
                            b = self.app(b, ih)?;
                        }
                    }
                    b
                }
                _ => return Ok(t),
            };
        }
    }

    // Full normalization in the named arena, including under binders. Do
    // not use the primary normalizer or inspect a producer-supplied model.
    fn normalize(&mut self, t: Term, d: usize) -> Result<Term> {
        self.tick(d)?;
        let t = self.head(t, d + 1)?;
        let Tree { head, mut args, .. } = self.terms[t].clone();
        for arg in &mut args {
            *arg = self.normalize(*arg, d + 1)?;
        }
        self.add(head, args)
    }

    fn scalar_obligation(&mut self, proposition: Term, d: usize) -> Result<Model> {
        // Check the original syntax first, in EMPTY context, so reduction
        // cannot erase malformed, unbound or otherwise unchecked terms.
        if self.sort(proposition, &mut vec![], d + 1)? != 0 {
            return Err(Error::ExpectedProposition);
        }
        let normalized = self.normalize(proposition, d + 1)?;
        let mut lower = ScalarLowering {
            checker: self,
            inputs: vec![],
            nodes: vec![],
            locals: vec![],
            input_bits: 0,
        };
        let actual = lower.proposition(normalized, true, d + 1)?;
        let expected = lower.push(ScalarNode::Bool(true), d)?;
        let model = Model {
            inputs: lower.inputs,
            nodes: lower.nodes,
            actual,
            expected,
        };
        self.charge(model.inputs.len() + model.nodes.len())?;
        let valid = model.validate().map_err(|error| match error {
            scalar::ModelError::LimitExceeded { .. } => Error::Limit,
            _ => Error::UnsupportedScalarProof,
        })?;
        if valid.result_sort() != Sort::Bool {
            return Err(Error::UnsupportedScalarProof);
        }
        Ok(model)
    }

    fn charge_scalar(&mut self, cost: usize) -> Result<()> {
        self.scalar_fuel = self.scalar_fuel.checked_sub(cost).ok_or(Error::Limit)?;
        Ok(())
    }

    fn check_scalar_proof(&mut self, proposition: Term, index: usize, d: usize) -> Result<()> {
        if self.scalar_requests >= SCALAR_REQUEST_LIMIT {
            return Err(Error::Limit);
        }
        self.scalar_requests += 1;
        // Reserve before typing/normalizing (which may encounter more
        // evidence), and never refund or memoize by certificate identity.
        self.charge_scalar(SCALAR_CHECK_COST)?;
        let certificate = Arc::clone(&self.certificates[index]);
        let model = self.scalar_obligation(proposition, d + 1)?;
        self.charge_scalar(
            certificate.nodes.len()
                + certificate.gate_roots.len()
                + model.nodes.len()
                + 64 * model.inputs.len(),
        )?;
        scalar_independent::check_for_profile(
            &model,
            &certificate,
            scalar_circuit::CircuitProfile::V2,
        )
        .map_err(scalar_replay_error)
    }

    // Compare head normal forms, recursively under all remaining children.
    // Binder comparison opens both bodies with the SAME fresh atom.
    fn equal(&mut self, a: Term, b: Term, d: usize) -> Result<bool> {
        self.tick(d)?;
        let a = self.head(a, d + 1)?;
        let b = self.head(b, d + 1)?;
        let x = self.terms[a].clone();
        let y = self.terms[b].clone();
        match (x.head, y.head) {
            (Head::Pi(m), Head::Pi(n)) | (Head::Lam(m), Head::Lam(n)) => {
                if !self.equal(x.args[0], y.args[0], d + 1)? {
                    return Ok(false);
                }
                let v = self.fresh()?;
                let var = self.leaf(Head::Var(v))?;
                let left = self.replace(x.args[1], m, var, d + 1)?;
                let right = self.replace(y.args[1], n, var, d + 1)?;
                self.equal(left, right, d + 1)
            }
            (Head::ScalarProof(i), Head::ScalarProof(j)) => {
                // Indices are storage handles, not term identities. Compare
                // certificate contents even for the same index, and compare
                // propositions with ordinary typed structural conversion.
                let a = Arc::clone(&self.certificates[i]);
                let b = Arc::clone(&self.certificates[j]);
                self.charge(
                    a.nodes.len() + a.gate_roots.len() + b.nodes.len() + b.gate_roots.len(),
                )?;
                Ok(*a == *b && self.equal(x.args[0], y.args[0], d + 1)?)
            }
            (h, k) if h == k && x.args.len() == y.args.len() => {
                for (&l, &r) in x.args.iter().zip(&y.args) {
                    if !self.equal(l, r, d + 1)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

// Resource failures are not evidence of an invalid scalar certificate.
fn scalar_replay_error(error: scalar_independent::IndependentError) -> Error {
    use scalar_circuit::CircuitError as Circuit;
    use scalar_independent::IndependentError as Replay;
    match error {
        Replay::LimitExceeded { .. }
        | Replay::Circuit(
            Circuit::LimitExceeded { .. }
            | Circuit::Model(scalar::ModelError::LimitExceeded { .. }),
        ) => Error::Limit,
        Replay::Allocation | Replay::Circuit(Circuit::Allocation) => Error::Allocation,
        _ => Error::InvalidScalarCertificate,
    }
}

// Canonical traversal of a checked, normalized named proposition. Scalar
// inputs are allocated in binder order; expressions are emitted left to
// right, postorder, without deduplication. A proof binder has no scalar slot.
struct ScalarLowering<'a> {
    checker: &'a mut Checker,
    inputs: Vec<Sort>,
    nodes: Vec<ScalarNode>,
    locals: Vec<(Name, Option<(Sort, NodeId)>)>,
    input_bits: usize,
}

fn scalar_sort(head: Head) -> Option<Sort> {
    match head {
        Head::Bool => Some(Sort::Bool),
        Head::Int => Some(Sort::Int),
        _ => None,
    }
}

impl ScalarLowering<'_> {
    fn push(&mut self, node: ScalarNode, d: usize) -> Result<NodeId> {
        self.checker.tick(d)?;
        if self.nodes.len() >= scalar::MAX_NODES {
            return Err(Error::Limit);
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.push(node);
        Ok(id)
    }

    fn proposition(&mut self, t: Term, positive: bool, d: usize) -> Result<NodeId> {
        self.checker.tick(d)?;
        let Tree { head, args, .. } = self.checker.terms[t].clone();
        match head {
            Head::Pi(name) => {
                if let Some(sort) = scalar_sort(self.checker.terms[args[0]].head) {
                    if !positive {
                        return Err(Error::UnsupportedScalarProof);
                    }
                    self.input_bits += if sort == Sort::Int { 64 } else { 1 };
                    if self.inputs.len() >= scalar::MAX_INPUTS
                        || self.input_bits > scalar_circuit::MAX_INPUT_BITS
                    {
                        return Err(Error::Limit);
                    }
                    let index = self.inputs.len() as u32;
                    self.inputs.push(sort);
                    let input = self.push(ScalarNode::Input { index }, d)?;
                    self.locals.push((name, Some((sort, input))));
                    let result = self.proposition(args[1], true, d + 1);
                    self.locals.pop();
                    result
                } else {
                    // Never lift universals from anywhere inside a premise.
                    let premise = self.proposition(args[0], false, d + 1)?;
                    self.locals.push((name, None));
                    let conclusion = self.proposition(args[1], positive, d + 1);
                    self.locals.pop();
                    let rhs = conclusion?;
                    let lhs = self.push(
                        ScalarNode::Unary {
                            op: UnaryOp::Not,
                            arg: premise,
                        },
                        d,
                    )?;
                    self.push(
                        ScalarNode::Binary {
                            op: BinaryOp::Or,
                            lhs,
                            rhs,
                        },
                        d,
                    )
                }
            }
            Head::Eq => {
                let sort = scalar_sort(self.checker.terms[args[0]].head)
                    .ok_or(Error::UnsupportedScalarProof)?;
                let lhs = self.value(args[1], sort, d + 1)?;
                let rhs = self.value(args[2], sort, d + 1)?;
                self.push(
                    ScalarNode::Binary {
                        op: BinaryOp::Eq,
                        lhs,
                        rhs,
                    },
                    d,
                )
            }
            Head::Global(id)
                if self.checker.families.get(&id).is_some_and(|f| {
                    f.params == 0 && f.indices == 0 && f.sort == 0 && f.ctors.is_empty()
                }) =>
            {
                self.push(ScalarNode::Bool(false), d)
            }
            _ => Err(Error::UnsupportedScalarProof),
        }
    }

    fn value(&mut self, t: Term, sort: Sort, d: usize) -> Result<NodeId> {
        self.checker.tick(d)?;
        let Tree { head, args, .. } = self.checker.terms[t].clone();
        match head {
            Head::Var(name) => match self.locals.iter().rev().find(|(n, _)| *n == name) {
                Some((_, Some((actual, id)))) if *actual == sort => Ok(*id),
                _ => Err(Error::UnsupportedScalarProof),
            },
            Head::B(b) if sort == Sort::Bool => self.push(ScalarNode::Bool(b), d),
            Head::I(i) if sort == Sort::Int => self.push(ScalarNode::Int(i as i64), d),
            Head::Op(op) => {
                let (input, output, arity) = signature(op);
                let input = scalar_sort(input).ok_or(Error::UnsupportedScalarProof)?;
                if scalar_sort(output) != Some(sort) || arity != args.len() {
                    return Err(Error::UnsupportedScalarProof);
                }
                use Primitive::*;
                let node = match op {
                    BoolNot | IntNeg => ScalarNode::Unary {
                        op: if op == BoolNot {
                            UnaryOp::Not
                        } else {
                            UnaryOp::Neg
                        },
                        arg: self.value(args[0], input, d + 1)?,
                    },
                    _ => {
                        let op = match op {
                            BoolAnd => BinaryOp::And,
                            BoolOr => BinaryOp::Or,
                            BoolEq | IntEq => BinaryOp::Eq,
                            IntAdd => BinaryOp::Add,
                            IntSub => BinaryOp::Sub,
                            IntMul => BinaryOp::Mul,
                            IntLt => BinaryOp::Lt,
                            IntLe => BinaryOp::LtEq,
                            _ => return Err(Error::UnsupportedScalarProof),
                        };
                        let lhs = self.value(args[0], input, d + 1)?;
                        let rhs = self.value(args[1], input, d + 1)?;
                        ScalarNode::Binary { op, lhs, rhs }
                    }
                };
                self.push(node, d)
            }
            _ => Err(Error::UnsupportedScalarProof),
        }
    }
}

fn signature(p: Primitive) -> (Head, Head, usize) {
    use Head::{Bool, Int, Nat};
    use Primitive::*;
    match p {
        BoolNot => (Bool, Bool, 1),
        BoolAnd | BoolOr | BoolEq => (Bool, Bool, 2),
        IntNeg => (Int, Int, 1),
        IntAdd | IntSub | IntMul => (Int, Int, 2),
        IntEq | IntLt | IntLe => (Int, Bool, 2),
        NatSucc => (Nat, Nat, 1),
        NatAdd | NatSub | NatMul => (Nat, Nat, 2),
        NatEq | NatLt | NatLe => (Nat, Bool, 2),
    }
}

fn compute(p: Primitive, args: &[Head]) -> Result<Option<Head>> {
    use Head::{B, I, N};
    use Primitive::*;
    Ok(Some(match (p, args) {
        (BoolNot, [B(a)]) => B(!a),
        (BoolAnd, [B(a), B(b)]) => B(*a && *b),
        (BoolOr, [B(a), B(b)]) => B(*a || *b),
        (BoolEq, [B(a), B(b)]) => B(a == b),
        (IntNeg, [I(a)]) => I(0u64.wrapping_sub(*a)),
        (IntAdd, [I(a), I(b)]) => I(a.wrapping_add(*b)),
        (IntSub, [I(a), I(b)]) => I(a.wrapping_sub(*b)),
        (IntMul, [I(a), I(b)]) => I(a.wrapping_mul(*b)),
        (IntEq, [I(a), I(b)]) => B(a == b),
        (IntLt, [I(a), I(b)]) => B((*a as i64) < (*b as i64)),
        (IntLe, [I(a), I(b)]) => B((*a as i64) <= (*b as i64)),
        (NatSucc, [N(a)]) => N(a.checked_add(1).ok_or(Error::NaturalOverflow)?),
        (NatAdd, [N(a), N(b)]) => N(a.checked_add(*b).ok_or(Error::NaturalOverflow)?),
        (NatSub, [N(a), N(b)]) => N(a.saturating_sub(*b)),
        (NatMul, [N(a), N(b)]) => N(a.checked_mul(*b).ok_or(Error::NaturalOverflow)?),
        (NatEq, [N(a), N(b)]) => B(a == b),
        (NatLt, [N(a), N(b)]) => B(a < b),
        (NatLe, [N(a), N(b)]) => B(a <= b),
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dependent::Constructor;
    use Node::*;

    fn e(n: Node) -> Expr {
        Expr::new(n).unwrap()
    }
    fn id(n: u32) -> GlobalId {
        GlobalId {
            owner: [1; 32],
            ordinal: n,
        }
    }
    fn local(n: u32) -> Expr {
        e(Local(n))
    }
    fn sort(n: u8) -> Expr {
        e(Sort(n))
    }
    fn nat(n: u64) -> Expr {
        e(NatLit(n))
    }
    fn pi(a: Expr, b: Expr) -> Expr {
        e(Pi(a, b))
    }
    fn lam(a: Expr, b: Expr) -> Expr {
        e(Lam(a, b))
    }
    fn app(f: Expr, a: Expr) -> Expr {
        e(App(f, a))
    }
    fn g(n: u32) -> Expr {
        e(Global(id(n)))
    }
    fn apps(f: Expr, args: impl IntoIterator<Item = Expr>) -> Expr {
        args.into_iter().fold(f, app)
    }
    fn eq(a: Expr, x: Expr, y: Expr) -> Expr {
        e(Eq(a, x, y))
    }
    fn refl(a: Expr, x: Expr) -> Expr {
        e(Refl(a, x))
    }
    fn prim(p: Primitive, args: Vec<Expr>) -> Expr {
        e(Prim(p, args))
    }
    fn succ(x: Expr) -> Expr {
        prim(Primitive::NatSucc, vec![x])
    }
    fn def(n: u32, ty: Expr, body: Expr) -> Declaration {
        Declaration::Definition {
            id: id(n),
            ty,
            body,
        }
    }
    fn thm(n: u32, proposition: Expr, evidence: Expr) -> Declaration {
        Declaration::Theorem {
            id: id(n),
            proposition,
            evidence,
        }
    }
    fn verdict(ds: &[Declaration]) -> std::result::Result<(), Error> {
        check_declarations(ds).map_err(|err| match err {
            Error::InDeclaration(_, cause) => *cause,
            e => e,
        })
    }

    // Compare the two public acceptance APIs on the exact same ordered
    // declarations, including the very same evidence. A semantic negative
    // fixture must not pass merely because the primary ran out of resources.
    fn primary_verdict(
        ds: &[Declaration],
        steps: u64,
    ) -> std::result::Result<(), crate::dependent::CheckError> {
        use crate::dependent::{check_environment, Budget, Limits};
        check_environment(
            ds,
            &mut Budget::new(Limits {
                steps,
                depth: DEPTH,
            })
            .unwrap(),
        )
        .map(|_| ())
    }

    fn dual_verdict(ds: &[Declaration]) -> std::result::Result<(), Error> {
        use crate::dependent::CheckError;
        let secondary = verdict(ds);
        let primary = primary_verdict(ds, crate::dependent_replay::CHECK_STEPS);
        assert_eq!(
            primary.is_ok(),
            secondary.is_ok(),
            "primary: {primary:?}, secondary: {secondary:?}"
        );
        if let Err(ref error) = primary {
            let mut cause = error;
            while let CheckError::InDeclaration(_, inner) = cause {
                cause = inner;
            }
            assert!(
                !matches!(
                    cause,
                    CheckError::StepLimit
                        | CheckError::DepthLimit
                        | CheckError::SizeLimit
                        | CheckError::Allocation
                ),
                "semantic rejection expected, got {error:?}"
            );
        }
        secondary
    }

    #[test]
    fn universes_scope_and_order() {
        let identity = def(
            0,
            pi(sort(1), pi(local(0), local(1))),
            lam(sort(1), lam(local(0), local(0))),
        );
        let computed = apps(g(0), [e(Nat), nat(5)]);
        let proof = thm(1, eq(e(Nat), computed, nat(5)), refl(e(Nat), nat(5)));
        assert_eq!(dual_verdict(&[identity.clone(), proof.clone()]), Ok(()));
        assert_eq!(
            dual_verdict(&[proof, identity.clone()]),
            Err(Error::UnknownGlobal(id(0)))
        );
        assert_eq!(
            dual_verdict(&[identity.clone(), identity]),
            Err(Error::DuplicateGlobal(id(0)))
        );
        assert_eq!(
            dual_verdict(&[def(0, e(Nat), g(0))]),
            Err(Error::UnknownGlobal(id(0)))
        );
        assert_eq!(dual_verdict(&[def(0, e(Nat), local(0))]), Err(Error::Scope));
        assert_eq!(
            dual_verdict(&[def(0, sort(1), sort(1))]),
            Err(Error::TypeMismatch)
        );
        assert_eq!(
            dual_verdict(&[def(0, sort(8), sort(7))]),
            Err(Error::Universe)
        );
        assert_eq!(
            dual_verdict(&[def(0, sort(2), e(Nat))]),
            Err(Error::TypeMismatch)
        );
        assert_eq!(
            dual_verdict(&[thm(0, e(Nat), nat(2))]),
            Err(Error::ExpectedProposition)
        );
        let prop = pi(sort(0), pi(local(0), local(1)));
        assert_eq!(
            dual_verdict(&[thm(0, prop, lam(sort(0), lam(local(0), local(0))))]),
            Ok(())
        );
    }

    #[test]
    fn beta_zeta_and_alpha_distinguish_free_from_bound() {
        // f : Nat -> Nat -> Nat returns its first argument. Open substitution
        // under the second lambda must NOT capture the first argument.
        let f = def(
            0,
            pi(e(Nat), pi(e(Nat), e(Nat))),
            lam(e(Nat), lam(e(Nat), local(1))),
        );
        let body = lam(
            e(Nat),
            e(Let(e(Nat), local(0), apps(g(0), [local(0), nat(99)]))),
        );
        let expected = lam(e(Nat), local(0));
        let ty = pi(e(Nat), e(Nat));
        let theorem = thm(
            1,
            eq(ty.clone(), body.clone(), expected.clone()),
            refl(ty.clone(), expected),
        );
        assert_eq!(dual_verdict(&[f.clone(), theorem]), Ok(()));
        let wrong = lam(e(Nat), nat(99));
        assert_eq!(
            dual_verdict(&[
                f,
                thm(1, eq(ty.clone(), body, wrong.clone()), refl(ty, wrong))
            ]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn equality_transport_checks_carrier_motive_endpoints_and_value() {
        let prop = eq(e(Nat), nat(3), nat(3));
        let motive = lam(e(Nat), eq(e(Nat), local(0), local(0)));
        let good = e(Transport(
            e(Nat),
            nat(3),
            nat(3),
            motive.clone(),
            refl(e(Nat), nat(3)),
            refl(e(Nat), nat(3)),
        ));
        assert_eq!(dual_verdict(&[thm(0, prop.clone(), good)]), Ok(()));
        let wrong = e(Transport(
            e(Nat),
            nat(2),
            nat(3),
            motive,
            refl(e(Nat), nat(3)),
            refl(e(Nat), nat(2)),
        ));
        assert_eq!(
            dual_verdict(&[thm(0, prop, wrong)]),
            Err(Error::TypeMismatch)
        );
        let assumption = eq(e(Nat), local(1), local(0));
        let target = pi(
            e(Nat),
            pi(
                e(Nat),
                pi(assumption.clone(), eq(e(Nat), local(2), local(1))),
            ),
        );
        let fake = lam(e(Nat), lam(e(Nat), lam(assumption, refl(e(Nat), local(2)))));
        assert_eq!(
            dual_verdict(&[thm(0, target, fake)]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn primitive_semantics_and_overflow() {
        let add = prim(Primitive::IntAdd, vec![e(IntLit(u64::MAX)), e(IntLit(1))]);
        let signed = prim(Primitive::IntLt, vec![e(IntLit(u64::MAX)), e(IntLit(0))]);
        let sub = prim(Primitive::NatSub, vec![nat(1), nat(5)]);
        assert_eq!(
            verdict(&[
                thm(0, eq(e(Int), add, e(IntLit(0))), refl(e(Int), e(IntLit(0)))),
                thm(
                    1,
                    eq(e(Bool), signed, e(BoolLit(true))),
                    refl(e(Bool), e(BoolLit(true)))
                ),
                thm(2, eq(e(Nat), sub, nat(0)), refl(e(Nat), nat(0))),
            ]),
            Ok(())
        );
        assert_eq!(
            verdict(&[thm(
                0,
                eq(e(Nat), succ(nat(u64::MAX)), nat(0)),
                refl(e(Nat), nat(0))
            )]),
            Err(Error::NaturalOverflow)
        );
        assert_eq!(
            verdict(&[def(
                0,
                e(Bool),
                prim(Primitive::BoolAnd, vec![e(BoolLit(false)), nat(0)])
            )]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn bool_and_nat_eliminate_validate_all_branches() {
        let bcase = |b| {
            e(BoolEliminate {
                motive_sort: 1,
                motive: lam(e(Bool), e(Nat)),
                subject: e(BoolLit(false)),
                on_false: nat(4),
                on_true: b,
            })
        };
        assert_eq!(
            dual_verdict(&[thm(
                0,
                eq(e(Nat), bcase(nat(9)), nat(4)),
                refl(e(Nat), nat(4))
            )]),
            Ok(())
        );
        assert_eq!(
            dual_verdict(&[def(0, e(Nat), bcase(e(BoolLit(true))))]),
            Err(Error::TypeMismatch)
        );
        let induction = |s| {
            e(NatEliminate {
                kind: Elimination::Induction,
                motive_sort: 1,
                motive: lam(e(Nat), e(Nat)),
                subject: nat(3),
                zero: nat(0),
                succ: s,
            })
        };
        let step = lam(e(Nat), lam(e(Nat), succ(local(0))));
        assert_eq!(
            dual_verdict(&[thm(
                0,
                eq(e(Nat), induction(step), nat(3)),
                refl(e(Nat), nat(3))
            )]),
            Ok(())
        );
        assert_eq!(
            dual_verdict(&[def(0, e(Nat), induction(lam(e(Nat), nat(1))))]),
            Err(Error::TypeMismatch)
        );
        let motive = lam(e(Nat), eq(e(Nat), local(0), local(0)));
        let hypothesis = eq(e(Nat), local(0), local(0));
        let step = lam(e(Nat), lam(hypothesis, refl(e(Nat), succ(local(1)))));
        let proof = lam(
            e(Nat),
            e(NatEliminate {
                kind: Elimination::Induction,
                motive_sort: 0,
                motive,
                subject: local(0),
                zero: refl(e(Nat), nat(0)),
                succ: step,
            }),
        );
        assert_eq!(
            dual_verdict(&[thm(0, pi(e(Nat), eq(e(Nat), local(0), local(0))), proof)]),
            Ok(())
        );
    }

    fn vec_family() -> InductiveFamily {
        InductiveFamily {
            id: id(0),
            parameters: vec![sort(1)],
            indices: vec![e(Nat)],
            sort: 1,
            constructors: vec![
                Constructor {
                    id: id(1),
                    fields: vec![],
                    result: apps(g(0), [local(0), nat(0)]),
                },
                Constructor {
                    id: id(2),
                    fields: vec![e(Nat), local(1), apps(g(0), [local(2), local(1)])],
                    result: apps(g(0), [local(3), succ(local(2))]),
                },
            ],
        }
    }

    #[test]
    fn indexed_induction_reconstructs_exact_hypothesis_and_computes() {
        let family = Declaration::Inductive(vec_family());
        let at = |n| apps(g(0), [e(Nat), n]);
        let nil = app(g(1), e(Nat));
        let one = apps(g(2), [e(Nat), nat(0), nat(3), nil.clone()]);
        let two = apps(g(2), [e(Nat), nat(1), nat(4), one]);
        let motive = lam(
            e(Nat),
            lam(at(local(0)), eq(at(local(1)), local(0), local(0))),
        );
        let nil_branch = refl(at(nat(0)), nil);
        let built = apps(g(2), [e(Nat), local(3), local(2), local(1)]);
        let ih = eq(at(local(2)), local(0), local(0));
        let branch = |h| {
            lam(
                e(Nat),
                lam(
                    e(Nat),
                    lam(
                        at(local(1)),
                        lam(h, refl(at(succ(local(3))), built.clone())),
                    ),
                ),
            )
        };
        let proof = |b| {
            e(Eliminate {
                family: id(0),
                kind: Elimination::Induction,
                motive_sort: 0,
                motive: motive.clone(),
                subject: two.clone(),
                branches: vec![nil_branch.clone(), b],
            })
        };
        let goal = eq(at(nat(2)), two.clone(), two.clone());
        assert_eq!(
            dual_verdict(&[family.clone(), thm(3, goal.clone(), proof(branch(ih)))]),
            Ok(())
        );
        let wrong = eq(e(Nat), local(2), local(2));
        assert_eq!(
            dual_verdict(&[family.clone(), thm(3, goal, proof(branch(wrong)))]),
            Err(Error::TypeMismatch)
        );
        let length = e(Eliminate {
            family: id(0),
            kind: Elimination::Induction,
            motive_sort: 1,
            motive: lam(e(Nat), lam(at(local(0)), e(Nat))),
            subject: two,
            branches: vec![
                nat(0),
                lam(
                    e(Nat),
                    lam(e(Nat), lam(at(local(1)), lam(e(Nat), succ(local(0))))),
                ),
            ],
        });
        assert_eq!(
            dual_verdict(&[
                family,
                thm(3, eq(e(Nat), length, nat(2)), refl(e(Nat), nat(2)))
            ]),
            Ok(())
        );
    }

    #[test]
    fn strict_positivity_and_universe_rejections() {
        let mut f = vec_family();
        f.constructors[1].fields[2] = pi(apps(g(0), [local(2), local(1)]), e(Nat));
        assert_eq!(
            verdict(&[Declaration::Inductive(f)]),
            Err(Error::NonPositive)
        );
        let mut f = vec_family();
        f.constructors[1].fields[2] = apps(g(0), [e(Nat), local(1)]);
        assert_eq!(
            verdict(&[Declaration::Inductive(f)]),
            Err(Error::NonUniform)
        );
        let mut f = vec_family();
        f.constructors[1].fields[1] = sort(1);
        assert_eq!(
            verdict(&[Declaration::Inductive(f)]),
            Err(Error::FieldUniverse)
        );
        let mut f = vec_family();
        f.constructors[1].id = f.constructors[0].id;
        assert_eq!(
            verdict(&[Declaration::Inductive(f)]),
            Err(Error::DuplicateGlobal(id(1)))
        );
        let mut f = vec_family();
        // Hidden self-reference in an erased let annotation still violates
        // the syntactic positivity rule.
        f.constructors[1].fields[2] = e(Let(sort(1), apps(g(0), [local(2), local(1)]), e(Nat)));
        assert_eq!(
            verdict(&[Declaration::Inductive(f)]),
            Err(Error::NonPositive)
        );
    }

    #[test]
    fn prop_elimination_only_empty_family_allows_data() {
        let mut family = InductiveFamily {
            id: id(0),
            parameters: vec![],
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: id(1),
                fields: vec![],
                result: g(0),
            }],
        };
        let elim = |subject, branches| {
            e(Eliminate {
                family: id(0),
                kind: Elimination::Case,
                motive_sort: 1,
                motive: lam(g(0), e(Nat)),
                subject,
                branches,
            })
        };
        assert_eq!(
            verdict(&[
                Declaration::Inductive(family.clone()),
                def(2, e(Nat), elim(g(1), vec![nat(0)]))
            ]),
            Err(Error::PropElimination)
        );
        family.constructors.clear();
        let empty = Declaration::Inductive(family);
        assert_eq!(
            verdict(&[
                empty.clone(),
                def(2, pi(g(0), e(Nat)), lam(g(0), elim(local(0), vec![])))
            ]),
            Ok(())
        );
        assert_eq!(
            verdict(&[empty, def(2, e(Nat), elim(nat(0), vec![]))]),
            Err(Error::InvalidFamily)
        );
    }

    fn asserted(value: Expr) -> Expr {
        eq(e(Bool), value, e(BoolLit(true)))
    }

    fn le(a: u32, b: u32) -> Expr {
        prim(Primitive::IntLe, vec![local(a), local(b)])
    }

    fn scalar_proof(proposition: Expr, certificate: Arc<Certificate>) -> Expr {
        e(ScalarProof {
            proposition,
            certificate,
        })
    }

    // Test-only model comparison and evidence production. The verdict itself
    // neither calls the primary dependent checker nor searches for evidence.
    fn parity_model(declarations: &[Declaration], proposition: &Expr) -> Model {
        use crate::dependent::{check_environment, Budget, Limits};
        let mut independent = Checker::new();
        for declaration in declarations {
            match declaration {
                Declaration::Definition { id, ty, body } => {
                    independent.definition(*id, ty, body, false).unwrap()
                }
                Declaration::Inductive(f) => independent.family(f).unwrap(),
                _ => panic!("unexpected setup declaration"),
            }
        }
        let t = independent.import(proposition, &mut vec![], 0).unwrap();
        let model = independent.scalar_obligation(t, 0).unwrap();
        let mut budget = Budget::new(Limits::default()).unwrap();
        let env = check_environment(declarations, &mut budget).unwrap();
        assert_eq!(
            model,
            env.scalar_obligation(proposition, &mut budget).unwrap()
        );
        model
    }

    fn candidate(model: &Model) -> Arc<Certificate> {
        use crate::scalar_decision::{decide_for_profile, Decision};
        let Decision::Equivalent(cert) =
            decide_for_profile(model, crate::scalar_circuit::CircuitProfile::V2).unwrap()
        else {
            panic!("expected scalar equivalence");
        };
        Arc::new(cert)
    }

    #[test]
    fn scalar_signed_transitivity_totality_and_reused_evidence() {
        let trans = pi(
            e(Int),
            pi(
                e(Int),
                pi(
                    e(Int),
                    pi(
                        asserted(le(2, 1)),
                        pi(asserted(le(2, 1)), asserted(le(4, 2))),
                    ),
                ),
            ),
        );
        let total = pi(
            e(Int),
            pi(
                e(Int),
                asserted(prim(Primitive::BoolOr, vec![le(1, 0), le(0, 1)])),
            ),
        );
        let trans_cert = candidate(&parity_model(&[], &trans));
        let total_cert = candidate(&parity_model(&[], &total));
        let first = thm(0, trans.clone(), scalar_proof(trans, trans_cert));
        let second = thm(
            1,
            total.clone(),
            scalar_proof(total.clone(), total_cert.clone()),
        );
        assert_eq!(
            dual_verdict(&[
                first.clone(),
                second.clone(),
                thm(2, total.clone(), g(1)),
                thm(3, total.clone(), g(2)),
            ]),
            Ok(())
        );
        // The library's other scalar obligation uses equality-to-false,
        // embedded in ordinary proof terms for the checked Not lemma.
        let reversal = pi(
            e(Int),
            pi(
                e(Int),
                pi(eq(e(Bool), le(1, 0), e(BoolLit(false))), asserted(le(1, 2))),
            ),
        );
        let reversal_cert = candidate(&parity_model(&[], &reversal));
        assert_eq!(
            dual_verdict(&[
                first.clone(),
                thm(1, reversal.clone(), scalar_proof(reversal, reversal_cert)),
            ]),
            Ok(())
        );
        // Even an identical Arc and identical proposition consume another
        // request; two completed checks do not grant a reusable verdict cache.
        let repeated = [
            first,
            second,
            thm(2, total.clone(), scalar_proof(total, total_cert.clone())),
        ];
        // A test-local larger primary allowance isolates the secondary
        // request cap from primary scalar fuel exhaustion.
        assert_eq!(
            primary_verdict(&repeated, 2 * crate::dependent_replay::CHECK_STEPS),
            Ok(())
        );
        assert_eq!(verdict(&repeated), Err(Error::Limit));

        let wrong = pi(e(Int), pi(e(Int), asserted(le(1, 0))));
        assert_eq!(
            dual_verdict(&[thm(0, wrong.clone(), scalar_proof(wrong, total_cert))]),
            Err(Error::InvalidScalarCertificate)
        );
    }

    #[test]
    fn scalar_normalization_implications_and_positive_quantifier_order() {
        let setup = vec![
            Declaration::Inductive(InductiveFamily {
                id: id(0),
                parameters: vec![],
                indices: vec![],
                sort: 0,
                constructors: vec![],
            }),
            def(1, pi(sort(0), sort(0)), lam(sort(0), pi(local(0), g(0)))),
        ];
        let reversal = pi(
            e(Int),
            pi(
                e(Int),
                pi(app(g(1), asserted(le(1, 0))), asserted(le(1, 2))),
            ),
        );
        let cert = candidate(&parity_model(&setup, &reversal));
        // Includes an input introduced after an implication hypothesis,
        // beta/zeta reduction, and mixed input sorts.
        let mixed = pi(
            e(Bool),
            pi(
                asserted(local(0)),
                pi(
                    e(Int),
                    eq(
                        e(Int),
                        e(Let(e(Int), local(0), local(0))),
                        app(lam(e(Int), local(0)), local(0)),
                    ),
                ),
            ),
        );
        let mixed_cert = candidate(&parity_model(&setup, &mixed));
        let mut ds = setup;
        // Closed scalar evidence is permitted under unrelated binders,
        // but none of those binders are visible to its proposition.
        ds.push(thm(
            2,
            pi(e(Bool), reversal.clone()),
            lam(e(Bool), scalar_proof(reversal, cert)),
        ));
        ds.push(thm(3, mixed.clone(), scalar_proof(mixed, mixed_cert)));
        assert_eq!(dual_verdict(&ds), Ok(()));
    }

    #[test]
    fn scalar_unsupported_and_malformed_propositions_fail_closed() {
        let taut = asserted(e(BoolLit(true)));
        let cert = candidate(&parity_model(&[], &taut));
        let quantified_premise = pi(pi(e(Bool), asserted(local(0))), taut.clone());
        let proof_dependent = pi(
            taut.clone(),
            asserted(e(Transport(
                e(Bool),
                e(BoolLit(true)),
                e(BoolLit(true)),
                lam(e(Bool), e(Bool)),
                local(0),
                e(BoolLit(true)),
            ))),
        );
        for proposition in [
            eq(e(Nat), nat(0), nat(0)),
            quantified_premise,
            proof_dependent,
        ] {
            assert_eq!(
                dual_verdict(&[thm(
                    0,
                    proposition.clone(),
                    scalar_proof(proposition, cert.clone())
                )]),
                Err(Error::UnsupportedScalarProof)
            );
        }
        let malformed = asserted(app(lam(e(Nat), e(BoolLit(true))), e(BoolLit(true))));
        assert_eq!(
            dual_verdict(&[thm(0, taut.clone(), scalar_proof(malformed, cert.clone()))]),
            Err(Error::TypeMismatch)
        ); // ill-typed argument would disappear under beta
        assert_eq!(
            dual_verdict(&[thm(0, taut.clone(), scalar_proof(e(Bool), cert.clone()))]),
            Err(Error::ExpectedProposition)
        );
        assert_eq!(
            dual_verdict(&[thm(
                0,
                pi(e(Bool), asserted(local(0))),
                lam(e(Bool), scalar_proof(asserted(local(0)), cert.clone()))
            )]),
            Err(Error::Scope)
        );
        assert_eq!(
            dual_verdict(&[thm(
                0,
                taut.clone(),
                scalar_proof(
                    taut.clone(),
                    Arc::new(Certificate {
                        nodes: vec![],
                        gate_roots: vec![]
                    })
                )
            )]),
            Err(Error::InvalidScalarCertificate)
        );

        let nonempty = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![],
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: id(1),
                fields: vec![],
                result: g(0),
            }],
        });
        let indexed = Declaration::Inductive(InductiveFamily {
            id: id(2),
            parameters: vec![],
            indices: vec![e(Bool)],
            sort: 0,
            constructors: vec![],
        });
        let data = Declaration::Inductive(InductiveFamily {
            id: id(3),
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: vec![],
        });
        for proposition in [g(0), app(g(2), e(BoolLit(false))), pi(g(3), taut.clone())] {
            assert_eq!(
                dual_verdict(&[
                    nonempty.clone(),
                    indexed.clone(),
                    data.clone(),
                    thm(
                        4,
                        proposition.clone(),
                        scalar_proof(proposition, cert.clone())
                    )
                ]),
                Err(Error::UnsupportedScalarProof)
            );
        }
    }

    #[test]
    fn scalar_certificate_conversion_uses_contents_not_storage_indices() {
        let proposition = asserted(e(BoolLit(true)));
        let cert = candidate(&parity_model(&[], &proposition));
        let mut checker = Checker::new();
        let first = checker
            .import(
                &scalar_proof(proposition.clone(), cert.clone()),
                &mut vec![],
                0,
            )
            .unwrap();
        let second = checker
            .import(
                &scalar_proof(proposition.clone(), Arc::new((*cert).clone())),
                &mut vec![],
                0,
            )
            .unwrap();
        // Independently imported and checked equal evidence has distinct slots.
        assert_ne!(checker.terms[first].head, checker.terms[second].head);
        checker.infer(first, &mut vec![], 0).unwrap();
        checker.infer(second, &mut vec![], 0).unwrap();
        assert!(checker.equal(first, second, 0).unwrap());
        // Structural comparison also detects different certificates and
        // different propositions, irrespective of any storage identity.
        let different = checker
            .import(
                &scalar_proof(
                    proposition,
                    Arc::new(Certificate {
                        nodes: vec![],
                        gate_roots: vec![],
                    }),
                ),
                &mut vec![],
                0,
            )
            .unwrap();
        assert!(!checker.equal(first, different, 0).unwrap());
        let other = checker
            .import(&asserted(e(BoolLit(false))), &mut vec![], 0)
            .unwrap();
        let changed = checker.add(checker.terms[first].head, vec![other]).unwrap();
        assert!(!checker.equal(first, changed, 0).unwrap());
    }

    #[test]
    fn scalar_replay_failure_preserves_resource_cause() {
        use scalar_circuit::CircuitError as Circuit;
        use scalar_independent::IndependentError as Replay;
        for error in [
            Replay::LimitExceeded {
                resource: "checking steps",
                limit: 1,
            },
            Replay::Circuit(Circuit::LimitExceeded {
                resource: "build steps",
                limit: 1,
            }),
            Replay::Circuit(Circuit::Model(scalar::ModelError::LimitExceeded {
                resource: "nodes",
                limit: 1,
                found: 2,
            })),
        ] {
            assert_eq!(scalar_replay_error(error), Error::Limit);
        }
        for error in [Replay::Allocation, Replay::Circuit(Circuit::Allocation)] {
            assert_eq!(scalar_replay_error(error), Error::Allocation);
        }
        for error in [
            Replay::InvalidNode { id: 2 },
            Replay::InvalidRoot { gate: 0, root: 2 },
            Replay::Disagreement,
        ] {
            assert_eq!(scalar_replay_error(error), Error::InvalidScalarCertificate);
        }
        let proposition = asserted(e(BoolLit(true)));
        let good = candidate(&parity_model(&[], &proposition));
        let mut bad_root = (*good).clone();
        bad_root.gate_roots[0] = u32::MAX;
        let mut bad_node = (*good).clone();
        bad_node.nodes.push(crate::scalar_certificate::BddNode {
            var: u32::MAX,
            low: 0,
            high: 0,
        });
        for malformed in [bad_root, bad_node] {
            assert_eq!(
                dual_verdict(&[thm(
                    0,
                    proposition.clone(),
                    scalar_proof(proposition.clone(), Arc::new(malformed))
                )]),
                Err(Error::InvalidScalarCertificate)
            );
        }
    }

    #[test]
    fn certificate_occurrence_limits_count_shared_edges_and_signatures() {
        // Payload is intentionally not valid evidence. Test structural
        // accounting without trying to replay it or allocate at host limits.
        let cert = Arc::new(Certificate {
            nodes: vec![],
            gate_roots: vec![0; MAX_GATE_ROOTS],
        });
        let expr = scalar_proof(asserted(e(BoolLit(true))), cert);
        let mut c = Checker::new();
        let term = c.import(&expr, &mut vec![], 0).unwrap();
        let end = c.leaf(Head::Sort(0)).unwrap();
        let per_term = MAX_CERTIFICATE_ELEMENTS / MAX_GATE_ROOTS;
        let domains: Context = (0..per_term).map(|i| (i, term)).collect();
        let signature = c.pi_over(&domains, end).unwrap();
        assert_eq!(
            c.terms[signature].certificate_elements,
            per_term * MAX_GATE_ROOTS
        );
        // Constructed signature repeats the same imported arena handle.
        assert_eq!(
            c.add(Head::Pi(per_term), vec![term, signature]),
            Err(Error::Limit)
        );
        let retained = MAX_ENV_CERTIFICATE_ELEMENTS / c.terms[signature].certificate_elements;
        for _ in 0..retained {
            c.account_retained(signature).unwrap();
        }
        assert_eq!(c.account_retained(signature), Err(Error::Limit));

        // A distinct check on cumulative raw imports also counts repeated Arcs.
        for _ in 1..MAX_ENV_CERTIFICATE_ELEMENTS / MAX_GATE_ROOTS {
            c.import(&expr, &mut vec![], 0).unwrap();
        }
        assert_eq!(c.import(&expr, &mut vec![], 0), Err(Error::Limit));
    }

    #[test]
    fn certificate_requests_in_type_formation_are_not_memoized() {
        let p = asserted(e(BoolLit(true)));
        let cert = candidate(&parity_model(&[], &p));
        // One raw certificate-bearing parameter domain is re-formed
        // while checking the telescope, the arity and the constructor
        // signature. Even on the same arena handle there is no replay cache.
        let domain = eq(
            p.clone(),
            scalar_proof(p, cert),
            refl(e(Bool), e(BoolLit(true))),
        );
        let ds = [Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![domain],
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: id(1),
                fields: vec![],
                result: app(g(0), local(0)),
            }],
        })];
        assert_eq!(
            primary_verdict(&ds, crate::dependent_replay::CHECK_STEPS),
            Ok(())
        );
        assert_eq!(verdict(&ds), Err(Error::Limit));
    }

    #[test]
    fn resource_limits_fail_closed() {
        // Induction is well typed, but eager comparison beneath successive
        // applications eventually exhausts the independent depth limit.
        let big = e(NatEliminate {
            kind: Elimination::Induction,
            motive_sort: 1,
            motive: lam(e(Nat), e(Nat)),
            subject: nat(u64::MAX),
            zero: nat(0),
            succ: lam(e(Nat), lam(e(Nat), succ(local(0)))),
        });
        let ds = [thm(0, eq(e(Nat), big, nat(0)), refl(e(Nat), nat(0)))];
        assert_eq!(verdict(&ds), Err(Error::Limit));
        assert_eq!(verdict(&ds), Err(Error::Limit));
    }

    #[test]
    fn binder_conversion_does_not_admit_axioms_or_proof_irrelevance() {
        let actual = lam(e(Nat), app(lam(e(Nat), lam(e(Nat), local(1))), local(0)));
        let intended = lam(e(Nat), lam(e(Nat), local(1)));
        let captured = lam(e(Nat), lam(e(Nat), local(0)));
        let ty = pi(e(Nat), pi(e(Nat), e(Nat)));
        assert_eq!(
            verdict(&[thm(
                0,
                eq(ty.clone(), actual.clone(), intended.clone()),
                refl(ty.clone(), intended)
            )]),
            Ok(())
        );
        assert_eq!(
            verdict(&[thm(
                0,
                eq(ty.clone(), actual, captured.clone()),
                refl(ty, captured)
            )]),
            Err(Error::TypeMismatch)
        );
        assert_eq!(
            verdict(&[thm(0, pi(sort(0), local(0)), lam(sort(0), local(0)))]),
            Err(Error::TypeMismatch)
        );
        let p = eq(e(Nat), nat(0), nat(0));
        let goal = pi(p.clone(), pi(p.clone(), eq(p.clone(), local(1), local(0))));
        assert_eq!(
            verdict(&[thm(
                0,
                goal,
                lam(p.clone(), lam(p.clone(), refl(p, local(1))))
            )]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn dependent_parameter_and_index_telescope() {
        let family = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![sort(1), local(0)],
            indices: vec![e(Nat), eq(e(Nat), local(0), local(0))],
            sort: 1,
            constructors: vec![Constructor {
                id: id(1),
                fields: vec![e(Nat), eq(e(Nat), local(0), local(0))],
                result: apps(g(0), [local(3), local(2), local(1), local(0)]),
            }],
        });
        let at = |n, p| apps(g(0), [e(Nat), nat(8), n, p]);
        let subject = apps(g(1), [e(Nat), nat(8), nat(5), refl(e(Nat), nat(5))]);
        let motive = lam(
            e(Nat),
            lam(
                eq(e(Nat), local(0), local(0)),
                lam(at(local(1), local(0)), e(Nat)),
            ),
        );
        let case = |b| {
            e(Eliminate {
                family: id(0),
                kind: Elimination::Case,
                motive_sort: 1,
                motive: motive.clone(),
                subject: subject.clone(),
                branches: vec![b],
            })
        };
        let branch = lam(e(Nat), lam(eq(e(Nat), local(0), local(0)), local(1)));
        assert_eq!(
            verdict(&[
                family.clone(),
                thm(2, eq(e(Nat), case(branch), nat(5)), refl(e(Nat), nat(5)))
            ]),
            Ok(())
        );
        let wrong = lam(e(Nat), lam(eq(e(Nat), nat(0), nat(0)), local(1)));
        assert_eq!(
            verdict(&[family.clone(), def(2, e(Nat), case(wrong))]),
            Err(Error::TypeMismatch)
        );
        assert_eq!(
            verdict(&[family, def(2, at(nat(5), refl(e(Nat), nat(4))), subject)]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn recursive_hypotheses_are_in_field_order() {
        let at = |a| app(g(0), a);
        let family = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![sort(1)],
            indices: vec![],
            sort: 1,
            constructors: vec![
                Constructor {
                    id: id(1),
                    fields: vec![local(0)],
                    result: at(local(1)),
                },
                Constructor {
                    id: id(2),
                    fields: vec![at(local(0)), at(local(1))],
                    result: at(local(2)),
                },
            ],
        });
        let leaf = |n| apps(g(1), [e(Nat), nat(n)]);
        let fork = |a, b| apps(g(2), [e(Nat), a, b]);
        let ty = at(e(Nat));
        let branch = lam(
            ty.clone(),
            lam(
                ty.clone(),
                lam(
                    e(Nat),
                    lam(e(Nat), prim(Primitive::NatSub, vec![local(1), local(0)])),
                ),
            ),
        );
        let result = e(Eliminate {
            family: id(0),
            kind: Elimination::Induction,
            motive_sort: 1,
            motive: lam(ty, e(Nat)),
            subject: fork(leaf(9), fork(leaf(5), leaf(3))),
            branches: vec![lam(e(Nat), local(0)), branch],
        });
        assert_eq!(
            verdict(&[
                family.clone(),
                thm(3, eq(e(Nat), result.clone(), nat(7)), refl(e(Nat), nat(7)))
            ]),
            Ok(())
        );
        assert_eq!(
            verdict(&[
                family,
                thm(3, eq(e(Nat), result, nat(0)), refl(e(Nat), nat(0)))
            ]),
            Err(Error::TypeMismatch)
        );
    }

    #[test]
    fn symbolic_nat_discrimination_can_derive_empty_evidence() {
        let family = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![],
            indices: vec![],
            sort: 0,
            constructors: vec![],
        });
        let discriminator = lam(
            e(Nat),
            e(NatEliminate {
                kind: Elimination::Case,
                motive_sort: 1,
                motive: lam(e(Nat), sort(0)),
                subject: local(0),
                zero: eq(e(Nat), nat(0), nat(0)),
                succ: lam(e(Nat), g(0)),
            }),
        );
        let contradiction = e(Transport(
            e(Nat),
            nat(0),
            succ(local(1)),
            discriminator,
            local(0),
            refl(e(Nat), nat(0)),
        ));
        let impossible = e(Eliminate {
            family: id(0),
            kind: Elimination::Case,
            motive_sort: 1,
            motive: lam(g(0), e(Nat)),
            subject: contradiction,
            branches: vec![],
        });
        let assumption = eq(e(Nat), nat(0), succ(local(0)));
        let declaration = def(
            1,
            pi(e(Nat), pi(assumption.clone(), e(Nat))),
            lam(e(Nat), lam(assumption, impossible)),
        );
        assert_eq!(verdict(&[family, declaration]), Ok(()));
    }
}
