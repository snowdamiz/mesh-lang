//! Experimental dependent verification core. Not a compiler admission path.
//! See docs/native-verification/dependent-core-judgments.md.
use crate::scalar_certificate;
use std::{collections::BTreeMap, sync::Arc};

pub const MAX_DEPTH: usize = 128;
pub const MAX_NODES: usize = 262_144;
pub const MAX_SORT: u8 = 8;
pub const MAX_DECLARATIONS: usize = 16_384;
pub const MAX_ENV_NODES: usize = 1_048_576;
/// Cumulative BDD records plus gate roots, counted per expanded occurrence.
pub const MAX_CERTIFICATE_ELEMENTS: usize = 1_000_000;
pub const MAX_ENV_CERTIFICATE_ELEMENTS: usize = 4_000_000;
pub const MAX_TELESCOPE: usize = 64;
pub const MAX_CONSTRUCTORS: usize = 256;

/// Exact model-assigned owner and declaration identity. The adapter must
/// establish correspondence with the checked source; names are not lookup keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GlobalId {
    pub owner: [u8; 32],
    pub ordinal: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    BoolNot,
    BoolAnd,
    BoolOr,
    BoolEq,
    IntNeg,
    IntAdd,
    IntSub,
    IntMul,
    IntEq,
    IntLt,
    IntLe,
    NatSucc,
    NatAdd,
    NatSub,
    NatMul,
    NatEq,
    NatLt,
    NatLe,
}

/// Untrusted syntax. All children are immutable, bounded expressions; even
/// clients constructing syntax directly cannot build cyclic/deep trees.
#[derive(Clone, Debug)]
pub enum Node {
    /// 0 = Prop, 1 = Type(0), etc.
    Sort(u8),
    /// Relative de Bruijn index, zero is the innermost binder.
    Local(u32),
    Global(GlobalId),
    Pi(Expr, Expr),
    Lam(Expr, Expr),
    App(Expr, Expr),
    Let(Expr, Expr, Expr),
    Bool,
    Int,
    Nat,
    BoolLit(bool),
    /// Dependent Bool case split. All children are in the ambient scope;
    /// the explicit motive has type Pi(Bool, Sort(motive_sort)).
    BoolEliminate {
        motive_sort: u8,
        motive: Expr,
        subject: Expr,
        on_false: Expr,
        on_true: Expr,
    },
    /// Bit pattern of a signed 64-bit machine integer.
    IntLit(u64),
    NatLit(u64),
    /// Dependent Nat case or structural induction. All children are in the
    /// ambient scope. The successor branch takes the predecessor and, for
    /// induction, the hypothesis at that predecessor.
    NatEliminate {
        kind: Elimination,
        motive_sort: u8,
        motive: Expr,
        subject: Expr,
        zero: Expr,
        succ: Expr,
    },
    Prim(Primitive, Vec<Expr>),
    Eq(Expr, Expr, Expr),
    Refl(Expr, Expr),
    /// Evidence for a closed finite scalar proposition, checked by replay.
    ScalarProof {
        proposition: Expr,
        certificate: Arc<scalar_certificate::Certificate>,
    },
    /// Carrier, left, right, family, equality, evidence/value at left.
    Transport(Expr, Expr, Expr, Expr, Expr, Expr),
    /// Motive is an explicit function over indices, then the subject.
    /// Branches follow checked constructor declaration order.
    Eliminate {
        family: GlobalId,
        kind: Elimination,
        motive_sort: u8,
        motive: Expr,
        subject: Expr,
        branches: Vec<Expr>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elimination {
    Case,
    Induction,
}

#[derive(Clone)]
pub struct Expr(Arc<Expression>);

struct Expression {
    node: Node,
    depth: usize,
    size: usize,
    certificate_elements: usize,
}

impl std::fmt::Debug for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Do not recursively expand a shared expression in diagnostics.
        f.debug_struct("Expr")
            .field("depth", &self.0.depth)
            .field("size", &self.0.size)
            .field("certificate_elements", &self.0.certificate_elements)
            .finish_non_exhaustive()
    }
}

impl Expr {
    pub fn new(node: Node) -> Result<Self, CheckError> {
        if matches!(&node, Node::Prim(_, args) if args.len() > 2) {
            return Err(CheckError::PrimitiveArity);
        }
        if matches!(&node, Node::Eliminate { branches, .. } if branches.len() > MAX_CONSTRUCTORS) {
            return Err(CheckError::SizeLimit);
        }
        let mut certificate_elements = 0usize;
        if let Node::ScalarProof { certificate, .. } = &node {
            if certificate.nodes.len() > scalar_certificate::MAX_BDD_NODES
                || certificate.gate_roots.len() > scalar_certificate::MAX_GATE_ROOTS
            {
                return Err(CheckError::SizeLimit);
            }
            certificate_elements = certificate
                .nodes
                .len()
                .saturating_add(certificate.gate_roots.len());
        }
        let mut depth = 1;
        let mut size = 1usize;
        for child in node.children() {
            depth = depth.max(child.0.depth + 1);
            size = size.saturating_add(child.0.size);
            certificate_elements =
                certificate_elements.saturating_add(child.0.certificate_elements);
        }
        if depth > MAX_DEPTH {
            return Err(CheckError::DepthLimit);
        }
        if size > MAX_NODES || certificate_elements > MAX_CERTIFICATE_ELEMENTS {
            return Err(CheckError::SizeLimit);
        }
        Ok(Self(Arc::new(Expression {
            node,
            depth,
            size,
            certificate_elements,
        })))
    }

    pub fn node(&self) -> &Node {
        &self.0.node
    }
}

impl Node {
    fn children(&self) -> Vec<&Expr> {
        use Node::*;
        match self {
            Pi(a, b) | Lam(a, b) | App(a, b) | Refl(a, b) => vec![a, b],
            Let(a, b, c) | Eq(a, b, c) => vec![a, b, c],
            Transport(a, b, c, d, e, f) => vec![a, b, c, d, e, f],
            Prim(_, args) => args.iter().collect(),
            ScalarProof { proposition, .. } => vec![proposition],
            BoolEliminate {
                motive,
                subject,
                on_false,
                on_true,
                ..
            } => vec![motive, subject, on_false, on_true],
            NatEliminate {
                motive,
                subject,
                zero,
                succ,
                ..
            } => vec![motive, subject, zero, succ],
            Eliminate {
                motive,
                subject,
                branches,
                ..
            } => [motive, subject]
                .into_iter()
                .chain(branches.iter())
                .collect(),
            _ => vec![],
        }
    }

    /// The bool marks the only child positions under a new binder.
    fn map_children(
        &self,
        mut f: impl FnMut(&Expr, bool) -> Result<Expr, CheckError>,
    ) -> Result<Node, CheckError> {
        use Node::*;
        Ok(match self {
            Pi(a, b) => Pi(f(a, false)?, f(b, true)?),
            Lam(a, b) => Lam(f(a, false)?, f(b, true)?),
            App(a, b) => App(f(a, false)?, f(b, false)?),
            Let(a, b, c) => Let(f(a, false)?, f(b, false)?, f(c, true)?),
            Eq(a, b, c) => Eq(f(a, false)?, f(b, false)?, f(c, false)?),
            Refl(a, b) => Refl(f(a, false)?, f(b, false)?),
            ScalarProof {
                proposition,
                certificate,
            } => ScalarProof {
                proposition: f(proposition, false)?,
                certificate: certificate.clone(),
            },
            Transport(a, b, c, d, e, g) => Transport(
                f(a, false)?,
                f(b, false)?,
                f(c, false)?,
                f(d, false)?,
                f(e, false)?,
                f(g, false)?,
            ),
            Prim(op, args) => Prim(
                *op,
                args.iter()
                    .map(|arg| f(arg, false))
                    .collect::<Result<_, _>>()?,
            ),
            BoolEliminate {
                motive_sort,
                motive,
                subject,
                on_false,
                on_true,
            } => BoolEliminate {
                motive_sort: *motive_sort,
                motive: f(motive, false)?,
                subject: f(subject, false)?,
                on_false: f(on_false, false)?,
                on_true: f(on_true, false)?,
            },
            NatEliminate {
                kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } => NatEliminate {
                kind: *kind,
                motive_sort: *motive_sort,
                motive: f(motive, false)?,
                subject: f(subject, false)?,
                zero: f(zero, false)?,
                succ: f(succ, false)?,
            },
            Eliminate {
                family,
                kind,
                motive_sort,
                motive,
                subject,
                branches,
            } => Eliminate {
                family: *family,
                kind: *kind,
                motive_sort: *motive_sort,
                motive: f(motive, false)?,
                subject: f(subject, false)?,
                branches: branches
                    .iter()
                    .map(|b| f(b, false))
                    .collect::<Result<_, _>>()?,
            },
            leaf => leaf.clone(),
        })
    }

    fn same_head(&self, other: &Self) -> bool {
        use Node::*;
        match (self, other) {
            (Sort(a), Sort(b)) => a == b,
            (Local(a), Local(b)) => a == b,
            (Global(a), Global(b)) => a == b,
            (BoolLit(a), BoolLit(b)) => a == b,
            (BoolEliminate { motive_sort: a, .. }, BoolEliminate { motive_sort: b, .. }) => a == b,
            (
                NatEliminate {
                    kind: a,
                    motive_sort: s,
                    ..
                },
                NatEliminate {
                    kind: b,
                    motive_sort: t,
                    ..
                },
            ) => a == b && s == t,
            (IntLit(a), IntLit(b)) | (NatLit(a), NatLit(b)) => a == b,
            (Prim(a, xs), Prim(b, ys)) => a == b && xs.len() == ys.len(),
            (ScalarProof { certificate: a, .. }, ScalarProof { certificate: b, .. }) => a == b,
            (
                Eliminate {
                    family: a,
                    kind: k,
                    motive_sort: s,
                    branches: xs,
                    ..
                },
                Eliminate {
                    family: b,
                    kind: l,
                    motive_sort: t,
                    branches: ys,
                    ..
                },
            ) => a == b && k == l && s == t && xs.len() == ys.len(),
            (Pi(..), Pi(..))
            | (Lam(..), Lam(..))
            | (App(..), App(..))
            | (Let(..), Let(..))
            | (Eq(..), Eq(..))
            | (Refl(..), Refl(..))
            | (Transport(..), Transport(..))
            | (Bool, Bool)
            | (Int, Int)
            | (Nat, Nat) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Declaration {
    Definition {
        id: GlobalId,
        ty: Expr,
        body: Expr,
    },
    /// An ordered, single inductive family, checked atomically.
    Inductive(InductiveFamily),
    Theorem {
        id: GlobalId,
        proposition: Expr,
        evidence: Expr,
    },
}

/// Parameter domains are scoped over earlier parameters; index domains
/// over parameters and earlier indices. The family ends in Sort(sort).
#[derive(Clone, Debug)]
pub struct InductiveFamily {
    pub id: GlobalId,
    pub parameters: Vec<Expr>,
    pub indices: Vec<Expr>,
    pub sort: u8,
    pub constructors: Vec<Constructor>,
}

/// Fields are scoped over parameters and earlier fields (not index binders).
/// Result must be the full family application in the scope of all fields.
#[derive(Clone, Debug)]
pub struct Constructor {
    pub id: GlobalId,
    pub fields: Vec<Expr>,
    pub result: Expr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    InvalidLimits,
    StepLimit,
    DepthLimit,
    SizeLimit,
    Allocation,
    UniverseLimit,
    NaturalLimit,
    UnboundLocal(u32),
    UnknownGlobal(GlobalId),
    DuplicateGlobal(GlobalId),
    ExpectedSort,
    ExpectedFunction,
    ExpectedProposition,
    TypeMismatch,
    EnvironmentMismatch,
    PrimitiveArity,
    UnsupportedScalarProposition,
    InvalidScalarCertificate,
    UnknownFamily(GlobalId),
    InvalidFamilyApplication,
    NonUniformParameters,
    NonPositiveOccurrence,
    FieldUniverse,
    PropElimination,
    BranchCount,
    InDeclaration(GlobalId, Box<CheckError>),
}

#[derive(Clone, Copy, Debug)]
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

/// Shared, non-resetting work allowance for a request. All recursive kernel
/// operations charge it, including work on failed checks.
pub struct Budget {
    remaining: u64,
    depth: usize,
}

impl Budget {
    pub fn new(limits: Limits) -> Result<Self, CheckError> {
        if limits.depth == 0 || limits.depth > MAX_DEPTH {
            return Err(CheckError::InvalidLimits);
        }
        Ok(Self {
            remaining: limits.steps,
            depth: limits.depth,
        })
    }

    pub fn remaining(&self) -> u64 {
        self.remaining
    }

    fn tick(&mut self, depth: usize) -> Result<(), CheckError> {
        if depth >= self.depth {
            return Err(CheckError::DepthLimit);
        }
        self.charge(1)
    }

    fn charge(&mut self, cost: u64) -> Result<(), CheckError> {
        match self.remaining.checked_sub(cost) {
            Some(left) => {
                self.remaining = left;
                Ok(())
            }
            None => {
                self.remaining = 0;
                Err(CheckError::StepLimit)
            }
        }
    }

    fn build(&mut self, node: Node, depth: usize) -> Result<Expr, CheckError> {
        self.tick(depth)?;
        let expr = Expr::new(node)?;
        if expr.0.depth > self.depth {
            return Err(CheckError::DepthLimit);
        }
        Ok(expr)
    }

    /// Lift free indices across newly inserted binders.
    fn shift(
        &mut self,
        expr: &Expr,
        amount: u32,
        cutoff: u32,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        self.tick(depth)?;
        if amount == 0 {
            return Ok(expr.clone());
        }
        if let Node::Local(index) = expr.node() {
            return if *index < cutoff {
                Ok(expr.clone())
            } else {
                self.build(
                    Node::Local(index.checked_add(amount).ok_or(CheckError::SizeLimit)?),
                    depth,
                )
            };
        }
        let node = expr.node().map_children(|e, binder| {
            self.shift(
                e,
                amount,
                cutoff
                    .checked_add(u32::from(binder))
                    .ok_or(CheckError::SizeLimit)?,
                depth + 1,
            )
        })?;
        self.build(node, depth)
    }

    /// Remove the binder at cutoff, replacing its occurrences by a weakened
    /// argument. Other free indices decrease by one; inner locals stay fixed.
    fn subst(
        &mut self,
        expr: &Expr,
        arg: &Expr,
        cutoff: u32,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        self.tick(depth)?;
        if let Node::Local(index) = expr.node() {
            return match index.cmp(&cutoff) {
                std::cmp::Ordering::Less => Ok(expr.clone()),
                std::cmp::Ordering::Equal => self.shift(arg, cutoff, 0, depth + 1),
                std::cmp::Ordering::Greater => self.build(Node::Local(index - 1), depth),
            };
        }
        let node = expr.node().map_children(|e, binder| {
            self.subst(
                e,
                arg,
                cutoff
                    .checked_add(u32::from(binder))
                    .ok_or(CheckError::SizeLimit)?,
                depth + 1,
            )
        })?;
        self.build(node, depth)
    }
}

/// Lift indices at or above the cutoff by amount, respecting nested binders.
/// This is a budgeted syntax transform, not a scope or typing judgment.
pub fn shift(
    expr: &Expr,
    amount: u32,
    cutoff: u32,
    budget: &mut Budget,
) -> Result<Expr, CheckError> {
    if expr.0.depth > budget.depth {
        return Err(CheckError::DepthLimit);
    }
    budget.shift(expr, amount, cutoff, 0)
}

/// Remove the binder at cutoff, replacing its occurrences with arg and
/// avoiding capture. The argument is in the scope outside that binder and
/// the cutoff intervening binders. This returns untrusted syntax only.
pub fn substitute(
    expr: &Expr,
    arg: &Expr,
    cutoff: u32,
    budget: &mut Budget,
) -> Result<Expr, CheckError> {
    if expr.0.depth > budget.depth || arg.0.depth > budget.depth {
        return Err(CheckError::DepthLimit);
    }
    budget.subst(expr, arg, cutoff, 0)
}

struct Entry {
    ty: Expr,
    body: Option<Expr>,
}

/// A checked environment, extendable only by checking declarations in
/// dependency order. No unchecked insertion or external assumptions.
pub struct CheckedEnv {
    globals: BTreeMap<GlobalId, Entry>,
    families: BTreeMap<GlobalId, inductive::FamilyInfo>,
    nodes: usize,
    certificate_elements: usize,
    checked: CheckedDeclarations,
}

/// The exact ordered declaration syntax accepted by a checked environment,
/// including evidence, and the cumulative metered work of successful appends.
///
/// Only consuming a checked environment can expose this token. It cannot be
/// constructed from raw declarations or used to append to an environment.
/// It does not establish frontend source/model correspondence or compliance
/// with a particular artifact format's (possibly stricter) limits.
///
/// ```compile_fail
/// use mesh_verify_core::dependent::CheckedDeclarations;
/// let forged = CheckedDeclarations { declarations: vec![], steps: 0 };
/// ```
pub struct CheckedDeclarations {
    declarations: Vec<Declaration>,
    // At most MAX_DECLARATIONS successful appends, each spending <= u64::MAX.
    // Keep an exact sum even if callers use fresh, very large budgets.
    steps: u128,
}

impl CheckedDeclarations {
    pub fn as_slice(&self) -> &[Declaration] {
        &self.declarations
    }

    pub(crate) fn into_parts(self) -> (Vec<Declaration>, u128) {
        (self.declarations, self.steps)
    }
}

/// Account a retained signature/body, including every expanded occurrence.
/// Callers use prospective local counters, never the committed counters.
fn account_env_expr(
    nodes: &mut usize,
    certificate_elements: &mut usize,
    expr: &Expr,
) -> Result<(), CheckError> {
    *nodes = nodes.saturating_add(expr.0.size);
    *certificate_elements = certificate_elements.saturating_add(expr.0.certificate_elements);
    if *nodes > MAX_ENV_NODES || *certificate_elements > MAX_ENV_CERTIFICATE_ELEMENTS {
        return Err(CheckError::SizeLimit);
    }
    Ok(())
}

/// A checked closed proposition/evidence pair tied to its exact environment.
/// This is not yet a canonical replay identity or a compiler verdict.
pub struct CheckedProof<'env> {
    env: &'env CheckedEnv,
    proposition: Expr,
    evidence: Expr,
}

impl<'env> CheckedProof<'env> {
    pub fn environment(&self) -> &'env CheckedEnv {
        self.env
    }
    pub fn proposition(&self) -> &Expr {
        &self.proposition
    }
    pub fn evidence(&self) -> &Expr {
        &self.evidence
    }
}

/// Closed, inferred term tied to the environment that checked it.
pub struct CheckedTerm<'env> {
    env: &'env CheckedEnv,
    expr: Expr,
    ty: Expr,
}

impl<'env> CheckedTerm<'env> {
    pub fn environment(&self) -> &'env CheckedEnv {
        self.env
    }
    pub fn expression(&self) -> &Expr {
        &self.expr
    }
    pub fn ty(&self) -> &Expr {
        &self.ty
    }

    /// Conversion of closed, checked terms. Cross-environment comparison is
    /// deliberately disallowed, even if all referenced IDs happen to match.
    pub fn convertible(&self, other: &Self, budget: &mut Budget) -> Result<bool, CheckError> {
        if !std::ptr::eq(self.env, other.env) {
            return Err(CheckError::EnvironmentMismatch);
        }
        let mut kernel = Kernel {
            env: self.env,
            budget,
        };
        if !kernel.convert(&self.ty, &other.ty, 0)? {
            return Err(CheckError::TypeMismatch);
        }
        kernel.convert(&self.expr, &other.expr, 0)
    }

    pub fn normalize(&self, budget: &mut Budget) -> Result<Expr, CheckError> {
        Kernel {
            env: self.env,
            budget,
        }
        .normalize(&self.expr, 0)
    }
}

pub fn check_environment(
    declarations: &[Declaration],
    budget: &mut Budget,
) -> Result<CheckedEnv, CheckError> {
    if declarations.len() > MAX_DECLARATIONS {
        return Err(CheckError::SizeLimit);
    }
    let mut env = CheckedEnv {
        globals: BTreeMap::new(),
        families: BTreeMap::new(),
        nodes: 0,
        certificate_elements: 0,
        checked: CheckedDeclarations {
            declarations: Vec::new(),
            steps: 0,
        },
    };
    for decl in declarations {
        env.append(decl, budget)?;
    }
    Ok(env)
}

impl CheckedEnv {
    /// Consume the checked environment, retaining its exact accepted
    /// declarations in dependency order, including their checked evidence.
    pub fn into_checked_declarations(self) -> CheckedDeclarations {
        self.checked
    }

    /// Check and append one declaration against the already checked prefix.
    /// The environment (including its cumulative resource counts) is unchanged
    /// on error, but work spent from the caller's budget is not refunded.
    /// Live checked handles borrow this environment, preventing extension
    /// during their use.
    pub fn append(
        &mut self,
        declaration: &Declaration,
        budget: &mut Budget,
    ) -> Result<(), CheckError> {
        let before = budget.remaining();
        self.append_checked(declaration, budget)?;
        // Only successful declaration checking counts toward the cost of
        // replaying the retained model. Failed checks and unrelated queries
        // still spend caller fuel but cannot affect a later artifact.
        self.checked.steps += u128::from(before - budget.remaining());
        self.checked.declarations.push(declaration.clone());
        Ok(())
    }

    fn append_checked(
        &mut self,
        declaration: &Declaration,
        budget: &mut Budget,
    ) -> Result<(), CheckError> {
        budget.tick(0)?;
        let mut nodes = self.nodes;
        let mut certificate_elements = self.certificate_elements;
        if let Declaration::Inductive(family) = declaration {
            inductive::check_family(self, family, budget, &mut nodes, &mut certificate_elements)
                .map_err(|cause| CheckError::InDeclaration(family.id, Box::new(cause)))?;
            self.nodes = nodes;
            self.certificate_elements = certificate_elements;
            return Ok(());
        }
        if self.globals.len() >= MAX_DECLARATIONS {
            return Err(CheckError::SizeLimit);
        }
        let (id, ty, body, theorem) = match declaration {
            Declaration::Definition { id, ty, body } => (*id, ty, body, false),
            Declaration::Theorem {
                id,
                proposition,
                evidence,
            } => (*id, proposition, evidence, true),
            Declaration::Inductive(_) => unreachable!(),
        };
        account_env_expr(&mut nodes, &mut certificate_elements, ty)?;
        account_env_expr(&mut nodes, &mut certificate_elements, body)?;
        if self.globals.contains_key(&id) {
            return Err(CheckError::DuplicateGlobal(id));
        }
        let result = (|| {
            let mut kernel = Kernel { env: self, budget };
            let mut context = Vec::new();
            let sort = kernel.sort_of(ty, &mut context, 0)?;
            if theorem && sort != 0 {
                return Err(CheckError::ExpectedProposition);
            }
            kernel.check(body, ty, &mut context, 0)
        })();
        result.map_err(|cause| CheckError::InDeclaration(id, Box::new(cause)))?;
        self.globals.insert(
            id,
            Entry {
                ty: ty.clone(),
                body: Some(body.clone()),
            },
        );
        self.nodes = nodes;
        self.certificate_elements = certificate_elements;
        Ok(())
    }

    pub fn infer(&self, expr: &Expr, budget: &mut Budget) -> Result<CheckedTerm<'_>, CheckError> {
        let ty = Kernel { env: self, budget }.infer(expr, &mut Vec::new(), 0)?;
        Ok(CheckedTerm {
            env: self,
            expr: expr.clone(),
            ty,
        })
    }

    pub fn check_term(
        &self,
        expr: &Expr,
        expected: &Expr,
        budget: &mut Budget,
    ) -> Result<CheckedTerm<'_>, CheckError> {
        let mut kernel = Kernel { env: self, budget };
        let mut context = Vec::new();
        kernel.sort_of(expected, &mut context, 0)?;
        kernel.check(expr, expected, &mut context, 0)?;
        Ok(CheckedTerm {
            env: self,
            expr: expr.clone(),
            ty: expected.clone(),
        })
    }

    pub fn check_proof(
        &self,
        proposition: &Expr,
        evidence: &Expr,
        budget: &mut Budget,
    ) -> Result<CheckedProof<'_>, CheckError> {
        let mut kernel = Kernel { env: self, budget };
        let mut context = Vec::new();
        if kernel.sort_of(proposition, &mut context, 0)? != 0 {
            return Err(CheckError::ExpectedProposition);
        }
        kernel.check(evidence, proposition, &mut context, 0)?;
        Ok(CheckedProof {
            env: self,
            proposition: proposition.clone(),
            evidence: evidence.clone(),
        })
    }
}

type Context = Vec<Expr>;

struct Kernel<'a> {
    env: &'a CheckedEnv,
    budget: &'a mut Budget,
}

impl Kernel<'_> {
    fn build(&mut self, node: Node, depth: usize) -> Result<Expr, CheckError> {
        self.budget.build(node, depth)
    }

    fn shift(
        &mut self,
        expr: &Expr,
        amount: u32,
        cutoff: u32,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        self.budget.shift(expr, amount, cutoff, depth)
    }

    fn subst(
        &mut self,
        expr: &Expr,
        arg: &Expr,
        cutoff: u32,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        self.budget.subst(expr, arg, cutoff, depth)
    }

    fn sort_of(&mut self, expr: &Expr, ctx: &mut Context, depth: usize) -> Result<u8, CheckError> {
        self.budget.tick(depth)?;
        let ty = self.infer(expr, ctx, depth + 1)?;
        match self.whnf(&ty, depth + 1)?.node() {
            Node::Sort(level) => Ok(*level),
            _ => Err(CheckError::ExpectedSort),
        }
    }

    /// All callers have already established that the expected type has a sort,
    /// either directly or by instantiation of a checked function/family.
    fn check(
        &mut self,
        expr: &Expr,
        expected: &Expr,
        ctx: &mut Context,
        depth: usize,
    ) -> Result<(), CheckError> {
        self.budget.tick(depth)?;
        let actual = self.infer(expr, ctx, depth + 1)?;
        if self.convert(&actual, expected, depth + 1)? {
            Ok(())
        } else {
            Err(CheckError::TypeMismatch)
        }
    }

    fn infer(&mut self, expr: &Expr, ctx: &mut Context, depth: usize) -> Result<Expr, CheckError> {
        self.budget.tick(depth)?;
        if expr.0.depth > self.budget.depth {
            return Err(CheckError::DepthLimit);
        }
        use Node::*;
        match expr.node() {
            Sort(level) if *level < MAX_SORT => self.build(Sort(level + 1), depth),
            Sort(_) => Err(CheckError::UniverseLimit),
            Local(index) => {
                let offset =
                    usize::try_from(*index).map_err(|_| CheckError::UnboundLocal(*index))?;
                let domain = offset
                    .checked_add(1)
                    .and_then(|n| ctx.len().checked_sub(n))
                    .and_then(|i| ctx.get(i))
                    .ok_or(CheckError::UnboundLocal(*index))?;
                self.shift(domain, index + 1, 0, depth + 1)
            }
            Global(id) => self
                .env
                .globals
                .get(id)
                .map(|entry| entry.ty.clone())
                .ok_or(CheckError::UnknownGlobal(*id)),
            Pi(domain, codomain) => {
                let a = self.sort_of(domain, ctx, depth + 1)?;
                ctx.push(domain.clone());
                let b = self.sort_of(codomain, ctx, depth + 1);
                ctx.pop();
                let b = b?;
                self.build(Sort(if b == 0 { 0 } else { a.max(b) }), depth)
            }
            Lam(domain, body) => {
                self.sort_of(domain, ctx, depth + 1)?;
                ctx.push(domain.clone());
                let result = (|| {
                    let ty = self.infer(body, ctx, depth + 1)?;
                    self.sort_of(&ty, ctx, depth + 1)?;
                    Ok(ty)
                })();
                ctx.pop();
                self.build(Pi(domain.clone(), result?), depth)
            }
            App(fun, arg) => {
                let ty = self.infer(fun, ctx, depth + 1)?;
                let head = self.whnf(&ty, depth + 1)?;
                let Pi(domain, codomain) = head.node() else {
                    return Err(CheckError::ExpectedFunction);
                };
                self.check(arg, domain, ctx, depth + 1)?;
                self.subst(codomain, arg, 0, depth + 1)
            }
            Let(domain, value, body) => {
                self.sort_of(domain, ctx, depth + 1)?;
                self.check(value, domain, ctx, depth + 1)?;
                ctx.push(domain.clone());
                let result = self.infer(body, ctx, depth + 1);
                ctx.pop();
                self.subst(&result?, value, 0, depth + 1)
            }
            Eliminate {
                family,
                kind,
                motive_sort,
                motive,
                subject,
                branches,
            } => self.infer_elimination(
                *family,
                *kind,
                *motive_sort,
                motive,
                subject,
                branches,
                ctx,
                depth + 1,
            ),
            BoolEliminate {
                motive_sort,
                motive,
                subject,
                on_false,
                on_true,
            } => {
                if *motive_sort >= MAX_SORT {
                    return Err(CheckError::UniverseLimit);
                }
                let bool_ty = self.build(Bool, depth)?;
                let sort = self.build(Sort(*motive_sort), depth)?;
                let motive_ty = self.build(Pi(bool_ty.clone(), sort), depth)?;
                self.sort_of(&motive_ty, ctx, depth + 1)?;
                self.check(motive, &motive_ty, ctx, depth + 1)?;
                self.check(subject, &bool_ty, ctx, depth + 1)?;
                // Check both branches even if the subject is already a literal.
                let false_lit = self.build(BoolLit(false), depth)?;
                let false_ty = self.build(App(motive.clone(), false_lit), depth)?;
                self.check(on_false, &false_ty, ctx, depth + 1)?;
                let true_lit = self.build(BoolLit(true), depth)?;
                let true_ty = self.build(App(motive.clone(), true_lit), depth)?;
                self.check(on_true, &true_ty, ctx, depth + 1)?;
                self.build(App(motive.clone(), subject.clone()), depth)
            }
            NatEliminate {
                kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } => self.infer_nat_elimination(
                *kind,
                *motive_sort,
                motive,
                subject,
                zero,
                succ,
                ctx,
                depth,
            ),
            Bool | Int | Nat => self.build(Sort(1), depth),
            BoolLit(_) => self.build(Bool, depth),
            IntLit(_) => self.build(Int, depth),
            NatLit(_) => self.build(Nat, depth),
            Prim(op, args) => {
                let (input, output, arity) = op.signature();
                if args.len() != arity {
                    return Err(CheckError::PrimitiveArity);
                }
                let input = self.build(input, depth)?;
                for arg in args {
                    self.check(arg, &input, ctx, depth + 1)?;
                }
                self.build(output, depth)
            }
            Eq(carrier, left, right) => {
                self.sort_of(carrier, ctx, depth + 1)?;
                self.check(left, carrier, ctx, depth + 1)?;
                self.check(right, carrier, ctx, depth + 1)?;
                self.build(Sort(0), depth)
            }
            ScalarProof {
                proposition,
                certificate,
            } => {
                self.check_scalar_proof(proposition, certificate, depth + 1)?;
                Ok(proposition.clone())
            }
            Refl(carrier, value) => {
                self.sort_of(carrier, ctx, depth + 1)?;
                self.check(value, carrier, ctx, depth + 1)?;
                self.build(Eq(carrier.clone(), value.clone(), value.clone()), depth)
            }
            Transport(carrier, left, right, family, equality, value) => {
                self.sort_of(carrier, ctx, depth + 1)?;
                self.check(left, carrier, ctx, depth + 1)?;
                self.check(right, carrier, ctx, depth + 1)?;
                let motive_ty = self.infer(family, ctx, depth + 1)?;
                let motive_ty = self.whnf(&motive_ty, depth + 1)?;
                let Pi(domain, codomain) = motive_ty.node() else {
                    return Err(CheckError::ExpectedFunction);
                };
                if !self.convert(domain, carrier, depth + 1)? {
                    return Err(CheckError::TypeMismatch);
                }
                if !matches!(self.whnf(codomain, depth + 1)?.node(), Sort(_)) {
                    return Err(CheckError::ExpectedSort);
                }
                let eq = self.build(Eq(carrier.clone(), left.clone(), right.clone()), depth)?;
                self.check(equality, &eq, ctx, depth + 1)?;
                let from = self.build(App(family.clone(), left.clone()), depth)?;
                self.check(value, &from, ctx, depth + 1)?;
                self.build(App(family.clone(), right.clone()), depth)
            }
        }
    }

    fn whnf(&mut self, expr: &Expr, depth: usize) -> Result<Expr, CheckError> {
        use Node::*;
        self.budget.tick(depth)?;
        let mut current = expr.clone();
        loop {
            self.budget.tick(depth)?;
            current = match current.node() {
                Global(id) => match &self
                    .env
                    .globals
                    .get(id)
                    .ok_or(CheckError::UnknownGlobal(*id))?
                    .body
                {
                    Some(body) => body.clone(),
                    None => return Ok(current),
                },
                Eliminate {
                    family,
                    kind,
                    motive_sort,
                    motive,
                    subject,
                    branches,
                } => {
                    match self.reduce_elimination(
                        *family,
                        *kind,
                        *motive_sort,
                        motive,
                        subject,
                        branches,
                        depth + 1,
                    )? {
                        (true, reduced) => reduced,
                        (false, neutral) => return Ok(neutral),
                    }
                }
                BoolEliminate {
                    motive_sort,
                    motive,
                    subject,
                    on_false,
                    on_true,
                } => {
                    let subject = self.whnf(subject, depth + 1)?;
                    match subject.node() {
                        BoolLit(false) => on_false.clone(),
                        BoolLit(true) => on_true.clone(),
                        _ => {
                            return self.build(
                                BoolEliminate {
                                    motive_sort: *motive_sort,
                                    motive: motive.clone(),
                                    subject,
                                    on_false: on_false.clone(),
                                    on_true: on_true.clone(),
                                },
                                depth,
                            )
                        }
                    }
                }
                NatEliminate {
                    kind,
                    motive_sort,
                    motive,
                    subject,
                    zero,
                    succ,
                } => match self.reduce_nat_elimination(
                    *kind,
                    *motive_sort,
                    motive,
                    subject,
                    zero,
                    succ,
                    depth,
                )? {
                    (true, reduced) => reduced,
                    (false, neutral) => return Ok(neutral),
                },
                App(fun, arg) => {
                    let head = self.whnf(fun, depth + 1)?;
                    if let Lam(_, body) = head.node() {
                        self.subst(body, arg, 0, depth + 1)?
                    } else {
                        return self.build(App(head, arg.clone()), depth);
                    }
                }
                Let(_, value, body) => self.subst(body, value, 0, depth + 1)?,
                Transport(a, b, c, d, proof, value) => {
                    let proof = self.whnf(proof, depth + 1)?;
                    if matches!(proof.node(), Refl(..)) {
                        value.clone()
                    } else {
                        return self.build(
                            Transport(
                                a.clone(),
                                b.clone(),
                                c.clone(),
                                d.clone(),
                                proof,
                                value.clone(),
                            ),
                            depth,
                        );
                    }
                }
                Prim(op, args) => {
                    let args = args
                        .iter()
                        .map(|arg| self.whnf(arg, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    if let Some(node) = op.reduce(&args)? {
                        self.build(node, depth)?
                    } else {
                        return self.build(Prim(*op, args), depth);
                    }
                }
                _ => return Ok(current),
            };
        }
    }

    /// Structural conversion on previously typed terms. No eta, cumulativity,
    /// proof irrelevance or equality reflection.
    fn convert(&mut self, a: &Expr, b: &Expr, depth: usize) -> Result<bool, CheckError> {
        self.budget.tick(depth)?;
        // Even identical handles take the same metered reduction and traversal
        // path as separately allocated syntax. Sharing must not change limits.
        let a = self.whnf(a, depth + 1)?;
        let b = self.whnf(b, depth + 1)?;
        if let (
            Node::ScalarProof { certificate: a, .. },
            Node::ScalarProof { certificate: b, .. },
        ) = (a.node(), b.node())
        {
            // Charge even for shared Arcs and mismatching certificates.
            self.budget.charge(
                (a.nodes.len() + a.gate_roots.len() + b.nodes.len() + b.gate_roots.len()) as u64,
            )?;
        }
        if !a.node().same_head(b.node()) {
            return Ok(false);
        }
        for (x, y) in a.node().children().into_iter().zip(b.node().children()) {
            if !self.convert(x, y, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn normalize(&mut self, expr: &Expr, depth: usize) -> Result<Expr, CheckError> {
        self.budget.tick(depth)?;
        let head = self.whnf(expr, depth + 1)?;
        let node = head
            .node()
            .map_children(|child, _| self.normalize(child, depth + 1))?;
        self.build(node, depth)
    }
}

impl Primitive {
    fn signature(self) -> (Node, Node, usize) {
        use Primitive::*;
        match self {
            BoolNot => (Node::Bool, Node::Bool, 1),
            BoolAnd | BoolOr | BoolEq => (Node::Bool, Node::Bool, 2),
            IntNeg => (Node::Int, Node::Int, 1),
            IntAdd | IntSub | IntMul => (Node::Int, Node::Int, 2),
            IntEq | IntLt | IntLe => (Node::Int, Node::Bool, 2),
            NatSucc => (Node::Nat, Node::Nat, 1),
            NatAdd | NatSub | NatMul => (Node::Nat, Node::Nat, 2),
            NatEq | NatLt | NatLe => (Node::Nat, Node::Bool, 2),
        }
    }

    fn reduce(self, args: &[Expr]) -> Result<Option<Node>, CheckError> {
        use Node::{BoolLit, IntLit, NatLit};
        use Primitive::*;
        let nodes: Vec<_> = args.iter().map(Expr::node).collect();
        let n = match (self, nodes.as_slice()) {
            (BoolNot, [BoolLit(a)]) => BoolLit(!a),
            (BoolAnd, [BoolLit(a), BoolLit(b)]) => BoolLit(*a && *b),
            (BoolOr, [BoolLit(a), BoolLit(b)]) => BoolLit(*a || *b),
            (BoolEq, [BoolLit(a), BoolLit(b)]) => BoolLit(a == b),
            (IntNeg, [IntLit(a)]) => IntLit(a.wrapping_neg()),
            (IntAdd, [IntLit(a), IntLit(b)]) => IntLit(a.wrapping_add(*b)),
            (IntSub, [IntLit(a), IntLit(b)]) => IntLit(a.wrapping_sub(*b)),
            (IntMul, [IntLit(a), IntLit(b)]) => IntLit(a.wrapping_mul(*b)),
            (IntEq, [IntLit(a), IntLit(b)]) => BoolLit(a == b),
            (IntLt, [IntLit(a), IntLit(b)]) => BoolLit((*a as i64) < (*b as i64)),
            (IntLe, [IntLit(a), IntLit(b)]) => BoolLit((*a as i64) <= (*b as i64)),
            (NatSucc, [NatLit(a)]) => NatLit(a.checked_add(1).ok_or(CheckError::NaturalLimit)?),
            (NatAdd, [NatLit(a), NatLit(b)]) => {
                NatLit(a.checked_add(*b).ok_or(CheckError::NaturalLimit)?)
            }
            (NatSub, [NatLit(a), NatLit(b)]) => NatLit(a.saturating_sub(*b)),
            (NatMul, [NatLit(a), NatLit(b)]) => {
                NatLit(a.checked_mul(*b).ok_or(CheckError::NaturalLimit)?)
            }
            (NatEq, [NatLit(a), NatLit(b)]) => BoolLit(a == b),
            (NatLt, [NatLit(a), NatLit(b)]) => BoolLit(a < b),
            (NatLe, [NatLit(a), NatLit(b)]) => BoolLit(a <= b),
            _ => return Ok(None),
        };
        Ok(Some(n))
    }
}

#[path = "dependent/scalar.rs"]
mod scalar;
pub use scalar::SCALAR_PROOF_CHECK_COST;

#[path = "dependent/nat.rs"]
mod nat;

#[path = "dependent/inductive.rs"]
mod inductive;

#[cfg(test)]
#[path = "dependent/tests.rs"]
mod tests;
