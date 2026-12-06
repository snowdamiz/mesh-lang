//! Experimental adapter from the admitted executable model to dependent core.
//! No Lean text, new admission rules, or recursive global definitions.
use super::dependent_builtins as builtin;
use super::model::*;
use crate::verify::OwnerManifestSource;
use crate::verify_solver::EncodingError;
use mesh_codegen::mir::UnaryOp;
use mesh_typeck::ty::TyCon;
use mesh_verify_core::dependent::{
    self as core, Budget, Constructor, Declaration, Elimination, Expr, GlobalId, InductiveFamily,
    Node, Primitive,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, EncodingError>;
fn unsupported(message: &str) -> EncodingError {
    format!("dependent executable model: {message}").into()
}
fn checked_error(e: core::CheckError) -> EncodingError {
    format!("dependent executable model kernel: {e:?}").into()
}
fn node(n: Node) -> Result<Expr> {
    Expr::new(n).map_err(checked_error)
}
fn global(id: GlobalId) -> Result<Expr> {
    node(Node::Global(id))
}
fn local(index: usize) -> Result<Expr> {
    node(Node::Local(
        u32::try_from(index).map_err(|_| unsupported("local index overflow"))?,
    ))
}
fn apply(mut f: Expr, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    for a in args {
        f = node(Node::App(f, a))?;
    }
    Ok(f)
}
fn app(id: GlobalId, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    apply(global(id)?, args)
}
fn bind(domains: &[Expr], mut body: Expr, lambda: bool) -> Result<Expr> {
    for d in domains.iter().rev() {
        body = node(if lambda {
            Node::Lam(d.clone(), body)
        } else {
            Node::Pi(d.clone(), body)
        })?;
    }
    Ok(body)
}
fn prim(p: Primitive, args: Vec<Expr>) -> Result<Expr> {
    node(Node::Prim(p, args))
}
fn nat(n: u128) -> Result<Expr> {
    node(Node::NatLit(u64::try_from(n).map_err(|_| {
        unsupported("Nat literal exceeds core bound")
    })?))
}

// Only first-order types/indices and constructor applications are stored in
// scoped substitutions. No arbitrary executable expression is shifted here.
fn map_locals(e: &Expr, f: &impl Fn(usize) -> Result<Expr>) -> Result<Expr> {
    match e.node() {
        Node::Local(i) => f(*i as usize),
        Node::App(a, b) => node(Node::App(map_locals(a, f)?, map_locals(b, f)?)),
        Node::Prim(p, args) => prim(
            *p,
            args.iter()
                .map(|a| map_locals(a, f))
                .collect::<Result<_>>()?,
        ),
        Node::Global(_)
        | Node::Sort(_)
        | Node::Bool
        | Node::Int
        | Node::Nat
        | Node::BoolLit(_)
        | Node::IntLit(_)
        | Node::NatLit(_) => Ok(e.clone()),
        _ => Err(unsupported("unexpected binder in type substitution")),
    }
}
fn shift(e: &Expr, n: usize) -> Result<Expr> {
    if n == 0 {
        Ok(e.clone())
    } else {
        map_locals(e, &|i| local(i + n))
    }
}
fn instantiate(e: &Expr, args: &[Expr]) -> Result<Expr> {
    map_locals(e, &|i| {
        args.get(
            args.len()
                .checked_sub(i + 1)
                .ok_or_else(|| unsupported("signature local outside telescope"))?,
        )
        .cloned()
        .ok_or_else(|| unsupported("signature local outside telescope"))
    })
}
fn same(a: &Expr, b: &Expr) -> bool {
    match (a.node(), b.node()) {
        (Node::Local(a), Node::Local(b)) => a == b,
        (Node::Global(a), Node::Global(b)) => a == b,
        (Node::Sort(a), Node::Sort(b)) => a == b,
        (Node::Bool, Node::Bool) | (Node::Int, Node::Int) | (Node::Nat, Node::Nat) => true,
        (Node::NatLit(a), Node::NatLit(b)) => a == b,
        (Node::App(a, b), Node::App(c, d)) => same(a, c) && same(b, d),
        (Node::Prim(p, a), Node::Prim(q, b)) => {
            p == q && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => false,
    }
}
fn spine(e: &Expr) -> (Option<GlobalId>, Vec<Expr>) {
    let mut args = Vec::new();
    let mut h = e;
    while let Node::App(f, a) = h.node() {
        args.push(a.clone());
        h = f;
    }
    args.reverse();
    (
        if let Node::Global(id) = h.node() {
            Some(*id)
        } else {
            None
        },
        args,
    )
}
#[derive(Clone)]
struct Scoped {
    e: Expr,
    depth: usize,
}
impl Scoped {
    fn new(e: Expr, depth: usize) -> Self {
        Self { e, depth }
    }
    fn at(&self, depth: usize) -> Result<Expr> {
        shift(
            &self.e,
            depth
                .checked_sub(self.depth)
                .ok_or_else(|| unsupported("escaping scoped expression"))?,
        )
    }
}
#[derive(Clone, Default)]
struct Scope {
    depth: usize,
    types: Vec<Option<Scoped>>,
    indices: Vec<Option<Scoped>>,
    arms: Vec<(LocalId, Scoped)>,
    locals: Vec<(LocalId, Scoped)>,
    ihs: Vec<(Scoped, Scoped)>,
    refinement: Option<usize>,
}
impl Scope {
    fn push(&mut self) -> Result<Scoped> {
        self.depth += 1;
        if self.depth > core::MAX_DEPTH {
            return Err(unsupported("adapter telescope depth exceeded"));
        }
        Ok(Scoped::new(local(0)?, self.depth))
    }
    fn rigid(&self, i: usize, k: ParameterKind) -> Result<Expr> {
        let slots = match k {
            ParameterKind::Type => &self.types,
            ParameterKind::Nat => &self.indices,
        };
        slots
            .get(i)
            .and_then(Option::as_ref)
            .ok_or_else(|| unsupported("unbound rigid parameter"))?
            .at(self.depth)
    }
    fn set(&mut self, i: usize, k: ParameterKind, value: Scoped) {
        let slots = match k {
            ParameterKind::Type => &mut self.types,
            ParameterKind::Nat => &mut self.indices,
        };
        if slots.len() <= i {
            slots.resize(i + 1, None);
        }
        slots[i] = Some(value);
    }
    fn lookup(&self, id: LocalId) -> Result<Expr> {
        self.locals
            .iter()
            .rev()
            .find(|(l, _)| *l == id)
            .ok_or_else(|| unsupported("unbound executable local"))?
            .1
            .at(self.depth)
    }
    fn index(&self, index: ModelIndex) -> Result<Expr> {
        match index {
            ModelIndex::Ground(n) => nat(n),
            ModelIndex::Bound { binder, successors } => {
                let mut v = match binder {
                    IndexBinder::Parameter(i) => self.rigid(i, ParameterKind::Nat)?,
                    IndexBinder::Arm(id) => self
                        .arms
                        .iter()
                        .rev()
                        .find(|(l, _)| *l == id)
                        .ok_or_else(|| unsupported("unbound index witness"))?
                        .1
                        .at(self.depth)?,
                };
                if successors > 64 {
                    return Err(unsupported("index successor depth exceeded"));
                }
                for _ in 0..successors {
                    v = succ(v)?;
                }
                Ok(v)
            }
        }
    }
}
fn succ(e: Expr) -> Result<Expr> {
    if let Node::NatLit(n) = e.node() {
        nat(*n as u128 + 1)
    } else {
        prim(Primitive::NatSucc, vec![e])
    }
}

#[derive(Clone)]
pub(crate) struct FamilyIds {
    pub(crate) name: String,
    pub(crate) origin: Option<String>,
    pub(crate) id: GlobalId,
    pub(crate) constructors: Vec<GlobalId>,
}
pub(crate) struct DependentModel {
    pub(crate) declarations: Vec<Declaration>,
    pub(crate) definitions: Vec<GlobalId>,
    pub(crate) families: Vec<FamilyIds>,
}
impl DependentModel {
    pub(crate) fn family(&self, head: &TyCon) -> Result<&FamilyIds> {
        self.families
            .iter()
            .find(|f| f.name == head.name && f.origin.as_ref() == head.indexed_origin.as_deref())
            .ok_or_else(|| unsupported("unknown exact family identity"))
    }
    pub(crate) fn constructor(&self, c: &ConstructorRef) -> Result<GlobalId> {
        self.family(&c.family)?
            .constructors
            .get(c.ordinal)
            .copied()
            .ok_or_else(|| unsupported("unknown constructor ordinal"))
    }
    /// Arguments use the rigid parameter positions of the original model.
    /// Expressions are in the caller's scope; the returned syntax must be checked.
    pub(crate) fn model_type(
        &self,
        ty: &ModelType,
        types: &[Option<Expr>],
        indices: &[Option<Expr>],
    ) -> Result<Expr> {
        let s = Scope {
            types: types
                .iter()
                .map(|e| e.clone().map(|e| Scoped::new(e, 0)))
                .collect(),
            indices: indices
                .iter()
                .map(|e| e.clone().map(|e| Scoped::new(e, 0)))
                .collect(),
            ..Default::default()
        };
        self.ty(ty, &s)
    }
    fn ty(&self, ty: &ModelType, s: &Scope) -> Result<Expr> {
        match ty {
            ModelType::Bool => node(Node::Bool),
            ModelType::Int => node(Node::Int),
            ModelType::Unit => global(builtin::UNIT),
            ModelType::Parameter { index, .. } => s.rigid(*index, ParameterKind::Type),
            ModelType::List(t) => app(builtin::LIST, [self.ty(t, s)?]),
            ModelType::Tuple(ts) => {
                if ts.len() < 2 {
                    return Err(unsupported("invalid tuple arity"));
                }
                let mut args = ts.iter().rev();
                let mut tail = self.ty(args.next().unwrap(), s)?;
                for t in args {
                    tail = app(builtin::PROD, [self.ty(t, s)?, tail])?;
                }
                Ok(tail)
            }
            ModelType::Nominal(n) => app(
                self.family(&n.head)?.id,
                n.model_arguments
                    .iter()
                    .map(|a| match a {
                        ModelArgument::Type(t) => self.ty(t, s),
                        ModelArgument::Index(i) => s.index(*i),
                    })
                    .collect::<Result<Vec<_>>>()?,
            ),
        }
    }
    fn shell(&self, id: GlobalId) -> Result<&InductiveFamily> {
        self.declarations
            .iter()
            .find_map(|d| match d {
                Declaration::Inductive(f) if f.id == id => Some(f),
                _ => None,
            })
            .ok_or_else(|| unsupported("missing checked family declaration"))
    }
}

/// Source identity for a nominal declaration, not a rendered family label.
/// Displaced source families never unify with a synthetic test declaration,
/// even when both module and family names happen to coincide.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct FamilyOwner {
    package: String,
    module: String,
    path: PathBuf,
    name: String,
}

pub(crate) struct OwnedFamily {
    owner: FamilyOwner,
    private: bool,
    origin: Option<String>,
    kind: NominalKind,
    constructor_names: Vec<String>,
    field_names: Vec<Vec<Option<String>>>,
    index_positions: Vec<usize>,
}

pub(crate) fn checked_family_owners(
    project: &mesh_pkg::project::ProjectData,
    checked: &mesh_pkg::project::CheckedProject,
    package: &str,
    displaced: &[&Path],
    session: &ModelSession<'_>,
    model: &DependentModel,
) -> Result<BTreeMap<GlobalId, OwnedFamily>> {
    checked_family_owners_with_manifests(
        project,
        checked,
        package,
        displaced,
        session,
        model,
        OwnerManifestSource::Disk,
    )
}

pub(crate) fn checked_family_owners_with_manifests(
    project: &mesh_pkg::project::ProjectData,
    checked: &mesh_pkg::project::CheckedProject,
    package: &str,
    displaced: &[&Path],
    session: &ModelSession<'_>,
    model: &DependentModel,
    manifests: OwnerManifestSource<'_>,
) -> Result<BTreeMap<GlobalId, OwnedFamily>> {
    let declarations = super::nominal_declarations(project, checked);
    if model.families.len() != session.family_definitions().len() {
        return Err(unsupported("family ownership table disagrees with model"));
    }
    let mut owners = BTreeMap::new();
    for (family, ids) in session.family_definitions().iter().zip(&model.families) {
        if family.name != ids.name || family.origin != ids.origin {
            return Err(unsupported("family identity disagrees with model"));
        }
        // Only registries of actual declaring modules are candidates; copied
        // imported type definitions in other checked registries do not own it.
        let mut found = declarations.iter().filter(|decl| decl.name == family.name);
        let (Some(decl), None) = (found.next(), found.next()) else {
            return Err(unsupported("missing unique checked family owner"));
        };
        let mut found = project
            .graph
            .modules
            .iter()
            .zip(&checked.typeck)
            .filter(|(_, result)| std::ptr::eq(decl.registry, &result.type_registry));
        let (Some((module, _)), None) = (found.next(), found.next()) else {
            return Err(unsupported("missing declaring module for family owner"));
        };
        let (owner_package, path) = if let Some(root) = &module.dependency_root {
            let owner_package = manifests
                .package_name(root)
                .map_err(|error| crate::diagnostic_reason(&error))?;
            let path = module
                .path
                .strip_prefix(root)
                .map_err(|_| unsupported("dependency family outside its package"))?;
            (owner_package, path.to_owned())
        } else {
            (package.to_owned(), module.path.clone())
        };
        let owner = OwnedFamily {
            owner: FamilyOwner {
                package: owner_package,
                module: module.name.clone(),
                path,
                name: family.name.clone(),
            },
            private: displaced.contains(&module.path.as_path()),
            origin: family.origin.clone(),
            kind: family.kind,
            constructor_names: family.constructors.iter().map(|c| c.name.clone()).collect(),
            field_names: family
                .constructors
                .iter()
                .map(|c| c.fields.iter().map(|(name, _)| name.clone()).collect())
                .collect(),
            index_positions: family.index_positions.clone(),
        };
        if owners.insert(ids.id, owner).is_some() {
            return Err(unsupported("duplicate checked family owner ID"));
        }
    }
    Ok(owners)
}

fn declaration_id(declaration: &Declaration) -> GlobalId {
    match declaration {
        Declaration::Definition { id, .. } | Declaration::Theorem { id, .. } => *id,
        Declaration::Inductive(family) => family.id,
    }
}
fn declaration_ids(declaration: &Declaration) -> impl Iterator<Item = GlobalId> + '_ {
    std::iter::once(declaration_id(declaration)).chain(
        match declaration {
            Declaration::Inductive(family) => family.constructors.as_slice(),
            _ => &[],
        }
        .iter()
        .map(|constructor| constructor.id),
    )
}

pub(crate) fn remap_id(id: GlobalId, ids: &BTreeMap<GlobalId, GlobalId>) -> Result<GlobalId> {
    ids.get(&id)
        .copied()
        .ok_or_else(|| unsupported("unmapped staged global"))
}

/// Alpha-rename all staged globals, including elimination family metadata.
/// A remapped executable model cannot contain theorem or scalar evidence:
/// those are elaborated and kernel checked against the composed environment.
pub(crate) fn remap_expr(e: &Expr, ids: &BTreeMap<GlobalId, GlobalId>) -> Result<Expr> {
    let r = |e: &Expr| remap_expr(e, ids);
    let rs = |es: &[Expr]| es.iter().map(r).collect::<Result<Vec<_>>>();
    use Node::*;
    node(match e.node() {
        Global(id) => Global(remap_id(*id, ids)?),
        Pi(a, b) => Pi(r(a)?, r(b)?),
        Lam(a, b) => Lam(r(a)?, r(b)?),
        App(a, b) => App(r(a)?, r(b)?),
        Let(a, b, c) => Let(r(a)?, r(b)?, r(c)?),
        Prim(op, args) => Prim(*op, rs(args)?),
        BoolEliminate {
            motive_sort,
            motive,
            subject,
            on_false,
            on_true,
        } => BoolEliminate {
            motive_sort: *motive_sort,
            motive: r(motive)?,
            subject: r(subject)?,
            on_false: r(on_false)?,
            on_true: r(on_true)?,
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
            motive: r(motive)?,
            subject: r(subject)?,
            zero: r(zero)?,
            succ: r(succ)?,
        },
        Eliminate {
            family,
            kind,
            motive_sort,
            motive,
            subject,
            branches,
        } => Eliminate {
            family: remap_id(*family, ids)?,
            kind: *kind,
            motive_sort: *motive_sort,
            motive: r(motive)?,
            subject: r(subject)?,
            branches: rs(branches)?,
        },
        Sort(_) | Local(_) | Bool | Int | Nat | BoolLit(_) | IntLit(_) | NatLit(_) => {
            return Ok(e.clone())
        }
        Eq(..) | Refl(..) | Transport(..) | ScalarProof { .. } => {
            return Err(unsupported(
                "unexpected proof form in staged executable model",
            ));
        }
    })
}

fn remap_family(
    family: &InductiveFamily,
    ids: &BTreeMap<GlobalId, GlobalId>,
) -> Result<InductiveFamily> {
    let r = |e: &Expr| remap_expr(e, ids);
    let rs = |es: &[Expr]| es.iter().map(r).collect::<Result<Vec<_>>>();
    Ok(InductiveFamily {
        id: remap_id(family.id, ids)?,
        parameters: rs(&family.parameters)?,
        indices: rs(&family.indices)?,
        sort: family.sort,
        constructors: family
            .constructors
            .iter()
            .map(|c| {
                Ok(Constructor {
                    id: remap_id(c.id, ids)?,
                    fields: rs(&c.fields)?,
                    result: r(&c.result)?,
                })
            })
            .collect::<Result<Vec<_>>>()?,
    })
}

// Model family signatures use only first-order type/index syntax. If a
// future adapter produces anything else, this comparison rejects sharing
// rather than accepting a different inductive declaration under the same ID.
fn same_family(a: &InductiveFamily, b: &InductiveFamily) -> bool {
    let same_vec =
        |a: &[Expr], b: &[Expr]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b));
    a.id == b.id
        && a.sort == b.sort
        && same_vec(&a.parameters, &b.parameters)
        && same_vec(&a.indices, &b.indices)
        && a.constructors.len() == b.constructors.len()
        && a.constructors.iter().zip(&b.constructors).all(|(a, b)| {
            a.id == b.id && same_vec(&a.fields, &b.fields) && same(&a.result, &b.result)
        })
}

/// Compose independently kernel-checked original and staged executable
/// models. Only checked shared nominal owners with exactly matching
/// re-identified signatures are coalesced. Definitions remain distinct, even
/// if both sessions' canonical digests or display names happen to match.
/// The consumer must kernel-check the entire resulting declaration list.
pub(crate) fn compose_entry_models(
    original: &DependentModel,
    original_owners: &BTreeMap<GlobalId, OwnedFamily>,
    staged: &DependentModel,
    staged_owners: &BTreeMap<GlobalId, OwnedFamily>,
) -> Result<(Vec<Declaration>, BTreeMap<GlobalId, GlobalId>)> {
    let existing: BTreeSet<_> = original
        .declarations
        .iter()
        .flat_map(declaration_ids)
        .collect();
    let fresh_owner = [[2; 32], [3; 32]]
        .into_iter()
        .find(|owner| *owner != builtin::OWNER && !existing.iter().any(|id| id.owner == *owner))
        .ok_or_else(|| unsupported("no disjoint staged owner"))?;
    let mut ids = BTreeMap::new();
    let mut shared = BTreeMap::new();
    let mut originals = BTreeMap::new();
    for (id, owner) in original_owners.iter().filter(|(_, owner)| !owner.private) {
        if originals.insert(&owner.owner, (id, owner)).is_some() {
            return Err(unsupported("duplicate original nominal source owner"));
        }
    }
    for (id, owner) in staged_owners.iter().filter(|(_, owner)| !owner.private) {
        if let Some(&(old, original_owner)) = originals.get(&owner.owner) {
            if original_owner.origin != owner.origin
                || original_owner.kind != owner.kind
                || original_owner.constructor_names != owner.constructor_names
                || original_owner.field_names != owner.field_names
                || original_owner.index_positions != owner.index_positions
            {
                return Err(unsupported(
                    "conflicting shared nominal owner in original and staged models",
                ));
            }
            let a = original.shell(*old)?;
            let b = staged.shell(*id)?;
            if a.constructors.len() != b.constructors.len() {
                return Err(unsupported("conflicting shared nominal constructors"));
            }
            shared.insert(*id, *old);
            ids.insert(*id, *old);
            for (a, b) in a.constructors.iter().zip(&b.constructors) {
                ids.insert(b.id, a.id);
            }
        }
    }
    let mut ordinal = 0u32;
    for id in staged.declarations.iter().flat_map(declaration_ids) {
        if id.owner == builtin::OWNER {
            if !existing.contains(&id) {
                return Err(unsupported("staged builtin missing in original model"));
            }
            ids.insert(id, id);
        } else if let std::collections::btree_map::Entry::Vacant(entry) = ids.entry(id) {
            entry.insert(GlobalId {
                owner: fresh_owner,
                ordinal,
            });
            ordinal = ordinal
                .checked_add(1)
                .ok_or_else(|| unsupported("staged ID overflow"))?;
        }
    }
    let mut declarations = original.declarations.clone();
    for declaration in &staged.declarations {
        let id = declaration_id(declaration);
        if id.owner == builtin::OWNER {
            // Both translates generate the same versioned builtin declarations
            // and checked each complete environment before composition.
            continue;
        }
        match declaration {
            Declaration::Inductive(family) => {
                let remapped = remap_family(family, &ids)?;
                if let Some(old) = shared.get(&id) {
                    if !same_family(original.shell(*old)?, &remapped) {
                        return Err(unsupported("conflicting shared nominal signature"));
                    }
                } else {
                    declarations.push(Declaration::Inductive(remapped));
                }
            }
            Declaration::Definition { id, ty, body } => {
                declarations.push(Declaration::Definition {
                    id: remap_id(*id, &ids)?,
                    ty: remap_expr(ty, &ids)?,
                    body: remap_expr(body, &ids)?,
                })
            }
            Declaration::Theorem { .. } => {
                return Err(unsupported("unexpected theorem in staged executable model"))
            }
        }
    }
    Ok((declarations, ids))
}

pub(crate) fn translate(session: &ModelSession<'_>, budget: &mut Budget) -> Result<DependentModel> {
    translate_parts(session.family_definitions(), session.definitions(), budget)
}
fn translate_parts(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    budget: &mut Budget,
) -> Result<DependentModel> {
    // Canonical identity validates scope/order/kinds in the M1 session and
    // bounds input before recursion. This owner is not a stable replay key.
    let owner = canonical_model_digest(families, definitions, &[])?;
    if owner == builtin::OWNER {
        return Err(unsupported("model owner collides with builtin namespace"));
    }
    let mut ordinal = 0u32;
    let mut allocate = || -> Result<GlobalId> {
        let id = GlobalId { owner, ordinal };
        ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| unsupported("global identity overflow"))?;
        Ok(id)
    };
    let mut m = DependentModel {
        declarations: builtin::declarations().map_err(checked_error)?,
        definitions: Vec::new(),
        families: Vec::new(),
    };
    for f in families {
        if f.parameters.len() > core::MAX_TELESCOPE || f.constructors.len() > core::MAX_CONSTRUCTORS
        {
            return Err(unsupported(
                "family telescope or constructor bound exceeded",
            ));
        }
        m.families.push(FamilyIds {
            name: f.name.clone(),
            origin: f.origin.clone(),
            id: allocate()?,
            constructors: (0..f.constructors.len())
                .map(|_| allocate())
                .collect::<Result<_>>()?,
        });
    }
    for _ in definitions {
        m.definitions.push(allocate()?);
    }
    let builtin_ids: usize = m
        .declarations
        .iter()
        .map(|d| match d {
            Declaration::Inductive(f) => 1 + f.constructors.len(),
            _ => 1,
        })
        .sum();
    if (ordinal as usize).saturating_add(builtin_ids) > core::MAX_DECLARATIONS {
        return Err(unsupported("adapter declaration count exceeded"));
    }
    for (f, ids) in families.iter().zip(&m.families) {
        let parameters = f.parameters.len() - f.index_positions.len();
        let mut scope = Scope::default();
        let mut domains = Vec::new();
        for i in 0..parameters {
            domains.push(node(Node::Sort(1))?);
            let v = scope.push()?;
            scope.set(i, ParameterKind::Type, v);
        }
        let indices = (0..f.index_positions.len())
            .map(|_| node(Node::Nat))
            .collect::<Result<Vec<_>>>()?;
        let mut constructors = Vec::new();
        for (c, id) in f.constructors.iter().zip(&ids.constructors) {
            if parameters + c.index_parameters.len() + c.fields.len() > core::MAX_TELESCOPE {
                return Err(unsupported("constructor telescope bound exceeded"));
            }
            let mut s = scope.clone();
            let mut fields = Vec::new();
            for i in 0..c.index_parameters.len() {
                fields.push(node(Node::Nat)?);
                let v = s.push()?;
                s.set(i, ParameterKind::Nat, v);
            }
            for (_, ty) in &c.fields {
                fields.push(m.ty(ty, &s)?);
                s.push()?;
            }
            let result = if let Some(t) = &c.indexed_result {
                m.ty(t, &s)?
            } else {
                if !indices.is_empty() {
                    return Err(unsupported("missing indexed constructor result"));
                }
                app(
                    ids.id,
                    (0..parameters)
                        .map(|i| s.rigid(i, ParameterKind::Type))
                        .collect::<Result<Vec<_>>>()?,
                )?
            };
            constructors.push(Constructor {
                id: *id,
                fields,
                result,
            });
        }
        m.declarations.push(Declaration::Inductive(InductiveFamily {
            id: ids.id,
            parameters: domains,
            indices,
            sort: 1,
            constructors,
        }));
    }
    let remaining = Cell::new(200_000);
    for (i, d) in definitions.iter().enumerate() {
        let lower = Lower {
            model: &m,
            defs: definitions,
            current: i,
            remaining: &remaining,
        };
        let declaration = lower.definition(d)?;
        m.declarations.push(declaration);
    }
    core::check_environment(&m.declarations, budget).map_err(|e| {
        let location = match &e {
            core::CheckError::InDeclaration(id, _) => m
                .definitions
                .iter()
                .position(|d| d == id)
                .and_then(|i| definitions[i].body.location),
            _ => None,
        };
        let mut e = checked_error(e);
        e.location = location;
        e
    })?;
    Ok(m)
}

struct Lower<'a> {
    model: &'a DependentModel,
    defs: &'a [Definition],
    current: usize,
    remaining: &'a Cell<usize>,
}
impl Lower<'_> {
    fn charge(&self) -> Result<()> {
        self.charge_n(1)
    }
    fn charge_n(&self, n: usize) -> Result<()> {
        self.remaining.set(
            self.remaining
                .get()
                .checked_sub(n)
                .ok_or_else(|| unsupported("adapter expansion budget exhausted"))?,
        );
        Ok(())
    }
    fn definition(&self, d: &Definition) -> Result<Declaration> {
        let mut s = Scope::default();
        let mut domains = Vec::new();
        for (i, k) in d.rigid_kinds.iter().copied().enumerate() {
            domains.push(node(match k {
                ParameterKind::Type => Node::Sort(1),
                ParameterKind::Nat => Node::Nat,
            })?);
            let v = s.push()?;
            s.set(i, k, v);
        }
        for (i, t) in d.params.iter().enumerate() {
            domains.push(self.model.ty(t, &s)?);
            let v = s.push()?;
            s.locals.push((LocalId::Parameter(i), v));
        }
        let ty = bind(&domains, self.model.ty(&d.result, &s)?, false)?;
        let body = if let Some(i) = d.decreasing_parameter {
            self.induction_body(&d.body, i, &s)?
        } else {
            self.term(&d.body, &s)?
        };
        Ok(Declaration::Definition {
            id: self.model.definitions[self.current],
            ty,
            body: bind(&domains, body, true)?,
        })
    }
    fn induction_body(&self, t: &Term, i: usize, s: &Scope) -> Result<Expr> {
        self.charge()?;
        match &t.kind {
            TermKind::Block(steps) if steps.len() == 1 => self.induction_body(&steps[0], i, s),
            TermKind::Match(subject, arms) if matches!(subject.kind,TermKind::Local(LocalId::Parameter(j)) if i==j) => {
                self.match_terms(subject, arms, &t.ty, s, true)
            }
            TermKind::DependentMatch {
                subject,
                index,
                branches,
                ..
            } if matches!(subject.kind,TermKind::Local(LocalId::Parameter(j)) if i==j) => {
                self.dependent_match(subject, *index, branches, &t.ty, s, true)
            }
            _ => Err(unsupported(
                "structural recursion requires an outer match on the decreasing parameter",
            )),
        }
    }
    fn bool_case(&self, subject: Expr, ty: Expr, yes: Expr, no: Expr) -> Result<Expr> {
        node(Node::BoolEliminate {
            motive_sort: 1,
            motive: node(Node::Lam(node(Node::Bool)?, shift(&ty, 1)?))?,
            subject,
            on_false: no,
            on_true: yes,
        })
    }
    fn term(&self, t: &Term, s: &Scope) -> Result<Expr> {
        self.charge()?;
        self.term_inner(t, s).map_err(|mut e| {
            e.location = e.location.or(t.location);
            e
        })
    }
    fn term_inner(&self, t: &Term, s: &Scope) -> Result<Expr> {
        use TermKind::*;
        match &t.kind {
            Bool(v) => node(Node::BoolLit(*v)),
            Int(v) => node(Node::IntLit(*v as u64)),
            Unit => global(builtin::UNIT_INTRO),
            Local(l) => s.lookup(*l),
            Unary(op, v) => prim(
                match op {
                    UnaryOp::Neg => Primitive::IntNeg,
                    UnaryOp::Not => Primitive::BoolNot,
                },
                vec![self.term(v, s)?],
            ),
            Binary(op, l, r) => {
                use BinaryOperator::*;
                let mut args = vec![self.term(l, s)?, self.term(r, s)?];
                let p = match op {
                    Eq | NotEq => match l.ty {
                        ModelType::Bool => Primitive::BoolEq,
                        ModelType::Int => Primitive::IntEq,
                        _ => return Err(unsupported("non-scalar equality")),
                    },
                    And => Primitive::BoolAnd,
                    Or => Primitive::BoolOr,
                    Add => Primitive::IntAdd,
                    Sub => Primitive::IntSub,
                    Mul => Primitive::IntMul,
                    SignedLt => Primitive::IntLt,
                    SignedLe => Primitive::IntLe,
                    SignedGt => {
                        args.swap(0, 1);
                        Primitive::IntLt
                    }
                    SignedGe => {
                        args.swap(0, 1);
                        Primitive::IntLe
                    }
                };
                let v = prim(p, args)?;
                if *op == NotEq {
                    prim(Primitive::BoolNot, vec![v])
                } else {
                    Ok(v)
                }
            }
            If(c, y, n) => self.bool_case(
                self.term(c, s)?,
                self.model.ty(&t.ty, s)?,
                self.term(y, s)?,
                self.term(n, s)?,
            ),
            Let(l, v, b) => {
                let value = self.term(v, s)?;
                let ty = self.model.ty(&v.ty, s)?;
                let mut s = s.clone();
                let bound = s.push()?;
                s.locals.push((*l, bound));
                node(Node::Let(ty, value, self.term(b, &s)?))
            }
            Block(ts) => {
                let (last, rest) = ts.split_last().ok_or_else(|| unsupported("empty block"))?;
                let mut s = s.clone();
                let mut lets = Vec::new();
                for v in rest {
                    lets.push((self.model.ty(&v.ty, &s)?, self.term(v, &s)?));
                    s.push()?;
                }
                let mut b = self.term(last, &s)?;
                for (ty, v) in lets.into_iter().rev() {
                    b = node(Node::Let(ty, v, b))?;
                }
                Ok(b)
            }
            List(ts) => {
                let ModelType::List(ty) = &t.ty else {
                    return Err(unsupported("list type"));
                };
                let ty = self.model.ty(ty, s)?;
                let mut v = app(builtin::LIST_NIL, [ty.clone()])?;
                for x in ts.iter().rev() {
                    v = app(builtin::LIST_CONS, [ty.clone(), self.term(x, s)?, v])?;
                }
                Ok(v)
            }
            Concat(l, r) => {
                let ModelType::List(ty) = &t.ty else {
                    return Err(unsupported("concat type"));
                };
                app(
                    builtin::LIST_APPEND,
                    [self.model.ty(ty, s)?, self.term(l, s)?, self.term(r, s)?],
                )
            }
            Tuple(ts) => {
                let mut ts = ts.iter().rev();
                let last = ts.next().ok_or_else(|| unsupported("empty tuple"))?;
                let mut ty = self.model.ty(&last.ty, s)?;
                let mut v = self.term(last, s)?;
                for x in ts {
                    let a = self.model.ty(&x.ty, s)?;
                    v = app(
                        builtin::PROD_MK,
                        [a.clone(), ty.clone(), self.term(x, s)?, v],
                    )?;
                    ty = app(builtin::PROD, [a, ty])?;
                }
                Ok(v)
            }
            TupleSize(v, n) => node(Node::Let(
                self.model.ty(&v.ty, s)?,
                self.term(v, s)?,
                node(Node::IntLit(*n as u64))?,
            )),
            TupleField(v, i) => {
                let ModelType::Tuple(fields) = &v.ty else {
                    return Err(unsupported("tuple projection on nontuple"));
                };
                if *i >= fields.len() || fields.len() < 2 {
                    return Err(unsupported("tuple field out of bounds"));
                }
                let mut ty = self.model.ty(&v.ty, s)?;
                let mut value = self.term(v, s)?;
                // Only traverse the source tuple's spine; its last field may
                // itself be a product (and is not flattened).
                for _ in 0..*i {
                    let (id, args) = spine(&ty);
                    if id != Some(builtin::PROD) || args.len() != 2 {
                        return Err(unsupported("tuple projection shape"));
                    }
                    value = app(builtin::PROD_SND, [args[0].clone(), args[1].clone(), value])?;
                    ty = args[1].clone();
                }
                if *i + 1 == fields.len() {
                    Ok(value)
                } else {
                    let (id, args) = spine(&ty);
                    if id != Some(builtin::PROD) || args.len() != 2 {
                        return Err(unsupported("tuple projection shape"));
                    }
                    app(builtin::PROD_FST, [args[0].clone(), args[1].clone(), value])
                }
            }
            Construct(c, fields) => self.construct(c, fields, &t.ty, s),
            Struct {
                constructor,
                bindings,
                fields,
            } => {
                let mut s = s.clone();
                let mut lets = Vec::new();
                for (l, v) in bindings {
                    lets.push((self.model.ty(&v.ty, &s)?, self.term(v, &s)?));
                    let b = s.push()?;
                    s.locals.push((*l, b));
                }
                let mut b = self.construct(constructor, fields, &t.ty, &s)?;
                for (ty, v) in lets.into_iter().rev() {
                    b = node(Node::Let(ty, v, b))?;
                }
                Ok(b)
            }
            Field {
                object,
                constructor,
                field,
                arity,
                ..
            } => {
                let ty = self.model.ty(&object.ty, s)?;
                let (id, params) = spine(&ty);
                let fam = self
                    .model
                    .shell(id.ok_or_else(|| unsupported("field family"))?)?;
                if !fam.indices.is_empty()
                    || fam.constructors.len() != 1
                    || fam.constructors[0].id != self.model.constructor(constructor)?
                    || fam.constructors[0].fields.len() != *arity
                    || *field >= *arity
                {
                    return Err(unsupported("record field shape"));
                }
                let domains = self
                    .branch_domains(fam, &fam.constructors[0], &params, s, false, None)?
                    .0;
                let branch = bind(&domains, local(arity - 1 - field)?, true)?;
                node(Node::Eliminate {
                    family: fam.id,
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: node(Node::Lam(ty, shift(&self.model.ty(&t.ty, s)?, 1)?))?,
                    subject: self.term(object, s)?,
                    branches: vec![branch],
                })
            }
            Match(subject, arms) => self.match_terms(subject, arms, &t.ty, s, false),
            DependentMatch {
                subject,
                index,
                branches,
                ..
            } => self.dependent_match(subject, *index, branches, &t.ty, s, false),
            Call {
                definition,
                arguments,
                ..
            } => self.call(*definition, arguments, &t.ty, s),
            Recur {
                rigid_arguments,
                arguments,
                ..
            } => self.recur(rigid_arguments, arguments, s),
        }
    }
    fn construct(
        &self,
        c: &ConstructorRef,
        fields: &[Term],
        ty: &ModelType,
        s: &Scope,
    ) -> Result<Expr> {
        let family = self.model.family(&c.family)?;
        let f = self.model.shell(family.id)?;
        let id = self.model.constructor(c)?;
        let ctor = f
            .constructors
            .get(c.ordinal)
            .ok_or_else(|| unsupported("constructor ordinal"))?;
        let implicit = ctor
            .fields
            .len()
            .checked_sub(fields.len())
            .ok_or_else(|| unsupported("constructor arity"))?;
        if ctor.fields[..implicit]
            .iter()
            .any(|d| !matches!(d.node(), Node::Nat))
        {
            return Err(unsupported("constructor implicit argument is not Nat"));
        }
        let p = f.parameters.len();
        let mut slots = vec![None; p + ctor.fields.len()];
        unify(&ctor.result, &self.model.ty(ty, s)?, &mut slots)?;
        for (i, v) in fields.iter().enumerate() {
            unify(
                &ctor.fields[implicit + i],
                &self.model.ty(&v.ty, s)?,
                &mut slots[..p + implicit + i],
            )?;
        }
        let mut args = slots[..p + implicit]
            .iter()
            .map(|v| {
                v.clone()
                    .ok_or_else(|| unsupported("unresolved constructor argument"))
            })
            .collect::<Result<Vec<_>>>()?;
        for v in fields {
            args.push(self.term(v, s)?);
        }
        app(id, args)
    }
    fn call(&self, id: DefinitionId, args: &[Term], result: &ModelType, s: &Scope) -> Result<Expr> {
        if id.0 >= self.current {
            return Err(unsupported("forward or recursive global call"));
        }
        let d = &self.defs[id.0];
        if args.len() != d.params.len() {
            return Err(unsupported("call arity"));
        }
        let mut template = Scope::default();
        for (i, k) in d.rigid_kinds.iter().copied().enumerate() {
            let v = template.push()?;
            template.set(i, k, v);
        }
        let mut slots = vec![None; d.rigid_kinds.len()];
        for (p, a) in d.params.iter().zip(args) {
            unify(
                &self.model.ty(p, &template)?,
                &self.model.ty(&a.ty, s)?,
                &mut slots,
            )?;
        }
        unify(
            &self.model.ty(&d.result, &template)?,
            &self.model.ty(result, s)?,
            &mut slots,
        )?;
        let mut operands = slots
            .into_iter()
            .map(|x| x.ok_or_else(|| unsupported("unresolved rigid call argument")))
            .collect::<Result<Vec<_>>>()?;
        for a in args {
            operands.push(self.term(a, s)?);
        }
        app(self.model.definitions[id.0], operands)
    }
    fn recur(&self, rigid: &[RigidArgument], args: &[Term], s: &Scope) -> Result<Expr> {
        let d = &self.defs[self.current];
        let dec = d
            .decreasing_parameter
            .ok_or_else(|| unsupported("recursive call in nonrecursive definition"))?;
        if args.len() != d.params.len() || rigid.len() != d.rigid_kinds.len() {
            return Err(unsupported("recursive call arity"));
        }
        // A data motive captures the other parameters; changing them would
        // require a function-valued motive. Never silently ignore changes.
        for (i, a) in args.iter().enumerate() {
            if i != dec && !matches!(a.kind,TermKind::Local(LocalId::Parameter(j)) if i==j) {
                return Err(unsupported("recursive call changes a fixed parameter"));
            }
        }
        // Check the exact explicit rigid instantiation against the decreasing
        // argument's type, not its structural-origin hint.
        let mut instantiated = Scope::default();
        instantiated.depth = s.depth;
        for (i, (k, a)) in d.rigid_kinds.iter().copied().zip(rigid).enumerate() {
            let e = match a {
                RigidArgument::Parameter(pos, kind) if *pos == i && *kind == k => {
                    s.rigid(*pos, k)?
                }
                RigidArgument::Index(index)
                    if k == ParameterKind::Nat && s.refinement == Some(i) =>
                {
                    s.index(*index)?
                }
                _ => return Err(unsupported("recursive call changes rigid type argument")),
            };
            instantiated.set(i, k, Scoped::new(e, s.depth));
        }
        for (i, a) in args.iter().enumerate() {
            if !same(
                &self.model.ty(&d.params[i], &instantiated)?,
                &self.model.ty(&a.ty, s)?,
            ) {
                return Err(unsupported(
                    "recursive call has different rigid instantiation",
                ));
            }
        }
        let arg = self.term(&args[dec], s)?;
        for (field, ih) in &s.ihs {
            if same(&arg, &field.at(s.depth)?) {
                return ih.at(s.depth);
            }
        }
        Err(unsupported(
            "recursive call is not on a direct induction field",
        ))
    }
    // The kernel derives the same field and IH telescope from checked family
    // signatures. We reconstruct it for elaboration, not as trusted metadata.
    fn branch_domains(
        &self,
        f: &InductiveFamily,
        c: &Constructor,
        params: &[Expr],
        s: &Scope,
        induction: bool,
        motive: Option<&Expr>,
    ) -> Result<(Vec<Expr>, Scope, Vec<Column>, Expr)> {
        let ambient_depth = s.depth;
        let mut s = s.clone();
        let p = params
            .iter()
            .cloned()
            .map(|e| Scoped::new(e, s.depth))
            .collect::<Vec<_>>();
        let mut subs = p.clone();
        let mut domains = Vec::new();
        let mut fields = Vec::new();
        for d in &c.fields {
            let ty = instantiate(
                d,
                &subs
                    .iter()
                    .map(|e| e.at(s.depth))
                    .collect::<Result<Vec<_>>>()?,
            )?;
            domains.push(ty.clone());
            let scoped = Scoped::new(ty, s.depth);
            let v = s.push()?;
            fields.push(Column {
                ty: scoped,
                value: v.clone(),
            });
            subs.push(v);
        }
        let result = instantiate(
            &c.result,
            &subs
                .iter()
                .map(|e| e.at(s.depth))
                .collect::<Result<Vec<_>>>()?,
        )?;
        let result = Scoped::new(result, s.depth);
        if induction {
            let motive = motive.ok_or_else(|| unsupported("missing induction motive"))?;
            for col in &fields {
                let (id, args) = spine(&col.ty.at(s.depth)?);
                if id != Some(f.id) {
                    continue;
                }
                if args.len() != f.parameters.len() + f.indices.len() {
                    return Err(unsupported("recursive field arity"));
                }
                let mut operands = args[f.parameters.len()..].to_vec();
                operands.push(col.value.at(s.depth)?);
                // Motive is a lambda, so construct IH type by beta-instantiating
                // its first-order body instead of shifting binder syntax.
                let ih_ty = instantiate_motive(motive, &operands, s.depth - ambient_depth)?;
                domains.push(ih_ty);
                let ih = s.push()?;
                s.ihs.push((col.value.clone(), ih));
            }
        }
        let result = result.at(s.depth)?;
        Ok((domains, s, fields, result))
    }
    fn match_terms(
        &self,
        subject: &Term,
        arms: &[(Pattern, Term)],
        result: &ModelType,
        s: &Scope,
        induction: bool,
    ) -> Result<Expr> {
        let ty = self.model.ty(&subject.ty, s)?;
        let v = self.term(subject, s)?;
        let result = self.model.ty(result, s)?;
        let mut inner = s.clone();
        let col = Column {
            ty: Scoped::new(ty.clone(), s.depth),
            value: inner.push()?,
        };
        let rows = arms
            .iter()
            .map(|(p, b)| Row {
                patterns: vec![Pat::Original(p)],
                body: b,
                bindings: vec![],
            })
            .collect();
        let body = self.matrix(
            vec![col],
            rows,
            Scoped::new(result, s.depth),
            &inner,
            induction,
            0,
        )?;
        node(Node::Let(ty, v, body))
    }
    fn dependent_match(
        &self,
        subject: &Term,
        index: ModelIndex,
        branches: &[(IndexPattern, Pattern, Term)],
        result: &ModelType,
        s: &Scope,
        induction: bool,
    ) -> Result<Expr> {
        if !induction && self.defs[self.current].decreasing_parameter.is_some() {
            return Err(unsupported(
                "nested dependent case in a recursive definition",
            ));
        }
        let ModelIndex::Bound {
            binder: IndexBinder::Parameter(position),
            successors: 0,
        } = index
        else {
            return Err(unsupported("dependent case requires bare rigid index"));
        };
        let ty = self.model.ty(&subject.ty, s)?;
        let (id, args) = spine(&ty);
        let f = self
            .model
            .shell(id.ok_or_else(|| unsupported("dependent match family"))?)?;
        let p = f.parameters.len();
        if f.indices.len() != 1 || args.len() != p + 1 || !same(&args[p], &s.index(index)?) {
            return Err(unsupported("dependent case index shape"));
        }
        let params = &args[..p];
        if induction {
            // Other value parameters are captured by a data-valued motive.
            // Their types must not vary with the abstracted Nat parameter.
            let d = &self.defs[self.current];
            let dec = d
                .decreasing_parameter
                .ok_or_else(|| unsupported("missing decreasing parameter"))?;
            let mut abstracted = s.clone();
            let ix = abstracted.push()?;
            abstracted.set(position, ParameterKind::Nat, ix);
            for (i, param) in d.params.iter().enumerate() {
                if i != dec
                    && !same(
                        &shift(&self.model.ty(param, s)?, 1)?,
                        &self.model.ty(param, &abstracted)?,
                    )
                {
                    return Err(unsupported(
                        "fixed recursive parameter depends on decreasing index",
                    ));
                }
            }
        }
        let mut motive_scope = s.clone();
        let ix = motive_scope.push()?;
        motive_scope.set(position, ParameterKind::Nat, ix);
        let arg_ty = self.model.ty(&subject.ty, &motive_scope)?;
        motive_scope.push()?;
        let motive = bind(
            &[node(Node::Nat)?, arg_ty],
            self.model.ty(result, &motive_scope)?,
            true,
        )?;
        let mut bodies = Vec::new();
        for c in &f.constructors {
            self.charge_n(branches.len())?;
            let mut selected = None;
            for (ip, pat, body) in branches {
                let mut pat = pat;
                let mut aliases = Vec::new();
                while let PatternKind::Alias(l, inner) = &pat.kind {
                    aliases.push(*l);
                    pat = inner;
                }
                let PatternKind::Constructor(cr, ps) = &pat.kind else {
                    return Err(unsupported(
                        "dependent case needs explicit constructor patterns",
                    ));
                };
                if self.model.constructor(cr)? != c.id {
                    continue;
                }
                if selected.is_some() {
                    return Err(unsupported("multiple dependent branches for constructor"));
                }
                selected = Some((ip, ps, body, aliases));
            }
            let (ip, ps, body, aliases) =
                selected.ok_or_else(|| unsupported("missing dependent constructor branch"))?;
            let (domains, mut inner, fields, ctor_result) =
                self.branch_domains(f, c, params, s, induction, Some(&motive))?;
            let (_, rargs) = spine(&ctor_result);
            let refined = rargs
                .get(p)
                .ok_or_else(|| unsupported("missing constructor result index"))?
                .clone();
            inner.set(
                position,
                ParameterKind::Nat,
                Scoped::new(refined.clone(), inner.depth),
            );
            if induction {
                inner.refinement = Some(position);
            }
            let implicit = fields
                .len()
                .checked_sub(ps.len())
                .ok_or_else(|| unsupported("dependent branch arity"))?;
            let expected = match ip {
                IndexPattern::Ground(n) if implicit == 0 => nat(*n)?,
                IndexPattern::Successors(l, n) if implicit == 1 => {
                    let v = fields[0].value.clone();
                    inner.arms.push((*l, v.clone()));
                    let mut e = v.at(inner.depth)?;
                    if *n > 64 {
                        return Err(unsupported("index successor depth exceeded"));
                    }
                    for _ in 0..*n {
                        e = succ(e)?;
                    }
                    e
                }
                _ => return Err(unsupported("unsupported constructor index pattern")),
            };
            if !same(&expected, &refined) {
                return Err(unsupported("dependent arm result index mismatch"));
            }
            let mut operands = params
                .iter()
                .map(|e| shift(e, inner.depth - s.depth))
                .collect::<Result<Vec<_>>>()?;
            operands.extend(
                fields
                    .iter()
                    .map(|c| c.value.at(inner.depth))
                    .collect::<Result<Vec<_>>>()?,
            );
            let val = Scoped::new(app(c.id, operands)?, inner.depth);
            for l in aliases {
                inner.locals.push((l, val.clone()));
            }
            if induction {
                let dec = self.defs[self.current]
                    .decreasing_parameter
                    .ok_or_else(|| unsupported("missing decreasing parameter"))?;
                inner.locals.push((LocalId::Parameter(dec), val.clone()));
            }
            let result_ty = Scoped::new(self.model.ty(result, &inner)?, inner.depth);
            let row = Row {
                patterns: ps.iter().map(Pat::Original).collect(),
                body,
                bindings: vec![],
            };
            let branch = self.matrix(
                fields[implicit..].to_vec(),
                vec![row],
                result_ty,
                &inner,
                false,
                0,
            )?;
            bodies.push(bind(&domains, branch, true)?);
        }
        node(Node::Eliminate {
            family: f.id,
            kind: if induction {
                Elimination::Induction
            } else {
                Elimination::Case
            },
            motive_sort: 1,
            motive,
            subject: self.term(subject, s)?,
            branches: bodies,
        })
    }
    // Ordinary MIR cases at a known zero/successor index have already had
    // infeasible tags removed by checked extraction. The kernel nevertheless
    // requires a branch for each constructor. Use
    //   M i _ = (i = actual) -> R
    // and apply the resulting function to reflexivity at the original index.
    // In the successor branch, refine the implicit witness via injectivity
    // and cast dependent runtime fields before interpreting the checked rows.
    fn restricted_indexed_matrix<'b>(
        &self,
        f: &InductiveFamily,
        args: &[Expr],
        subject: Expr,
        cols: &[Column],
        rows: &[Row<'b>],
        result: Scoped,
        s: &Scope,
        depth: usize,
    ) -> Result<Expr> {
        let p = f.parameters.len();
        if f.indices.len() != 1 || args.len() != p + 1 {
            return Err(unsupported(
                "restricted indexed case requires one Nat index",
            ));
        }
        for row in rows {
            if let Pat::Original(pattern) = row.patterns[0] {
                if !same(&self.model.ty(&pattern.ty, s)?, &cols[0].ty.at(s.depth)?) {
                    return Err(unsupported(
                        "restricted indexed subject pattern type mismatch",
                    ));
                }
            }
        }
        let actual = Scoped::new(args[p].clone(), s.depth);
        let actual_pred = predecessor(&args[p])?.map(|v| Scoped::new(v, s.depth));
        if actual_pred.is_none() && !matches!(args[p].node(), Node::NatLit(0)) {
            return Err(unsupported(
                "restricted indexed case requires zero or successor",
            ));
        }
        let mut motive_args = args[..p]
            .iter()
            .map(|a| shift(a, 1))
            .collect::<Result<Vec<_>>>()?;
        motive_args.push(local(0)?);
        let motive = bind(
            &[node(Node::Nat)?, app(f.id, motive_args)?],
            node(Node::Pi(
                nat_eq(local(1)?, actual.at(s.depth + 2)?)?,
                result.at(s.depth + 3)?,
            ))?,
            true,
        )?;

        let mut branches = Vec::new();
        for c in &f.constructors {
            self.charge_n(rows.len().saturating_add(c.fields.len()))?;
            let (mut domains, mut inner, fields, ctor_result) =
                self.branch_domains(f, c, &args[..p], s, false, None)?;
            let (head, indices) = spine(&ctor_result);
            if head != Some(f.id) || indices.len() != p + 1 {
                return Err(unsupported("restricted constructor result shape"));
            }
            let ctor_index = Scoped::new(indices[p].clone(), inner.depth);
            // Deliberately accept only Vec-shaped constructor indices:
            // zero without witnesses, or Succ<k> with exactly one Nat witness.
            let witness = if matches!(indices[p].node(), Node::NatLit(0))
                && !c.fields.iter().any(|d| matches!(d.node(), Node::Nat))
            {
                None
            } else if matches!(c.fields.first().map(Expr::node), Some(Node::Nat))
                && !c.fields[1..].iter().any(|d| matches!(d.node(), Node::Nat))
                && same(&indices[p], &succ(fields[0].value.at(inner.depth)?)?)
            {
                Some(fields[0].value.clone())
            } else {
                return Err(unsupported(
                    "unsupported restricted constructor index shape",
                ));
            };
            let implicit = usize::from(witness.is_some());
            let mut specialized = Vec::new();
            let impossible = witness.is_some() != actual_pred.is_some();
            for row in rows {
                if let Some(patterns) =
                    self.specialize(row.patterns[0], f.id, c.id, fields.len() - implicit)?
                {
                    if impossible {
                        if !matches!(row.patterns[0], Pat::Any) {
                            return Err(unsupported("explicit impossible indexed constructor arm"));
                        }
                        continue;
                    }
                    let mut row = row.clone();
                    row.patterns = patterns
                        .into_iter()
                        .chain(row.patterns.into_iter().skip(1))
                        .collect();
                    specialized.push(row);
                }
            }

            domains.push(nat_eq(
                ctor_index.at(inner.depth)?,
                actual.at(inner.depth)?,
            )?);
            let equality = inner.push()?;
            let branch = if impossible {
                // Discriminate zero from successor by transporting True.intro
                // into False along the branch's assumed index equality.
                let contradiction = nat_discriminate(
                    ctor_index.at(inner.depth)?,
                    actual.at(inner.depth)?,
                    equality.at(inner.depth)?,
                    witness.is_none(),
                )?;
                node(Node::Eliminate {
                    family: builtin::FALSE,
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: node(Node::Lam(
                        global(builtin::FALSE)?,
                        result.at(inner.depth + 1)?,
                    ))?,
                    subject: contradiction,
                    branches: vec![],
                })?
            } else {
                let mut lets = Vec::new();
                let mut new_cols = Vec::new();
                let pred_equality = if let (Some(w), Some(target)) = (&witness, &actual_pred) {
                    let w = w.at(inner.depth)?;
                    let target = target.at(inner.depth)?;
                    let proof = nat_injective(
                        w.clone(),
                        ctor_index.at(inner.depth)?,
                        actual.at(inner.depth)?,
                        equality.at(inner.depth)?,
                    )?;
                    lets.push((nat_eq(w, target)?, proof));
                    Some(inner.push()?)
                } else {
                    None
                };
                for field in &fields[implicit..] {
                    let mut refined = field.clone();
                    if let (Some(w), Some(target), Some(q)) =
                        (&witness, &actual_pred, &pred_equality)
                    {
                        let depth = inner.depth;
                        let w = w.at(depth)?;
                        let Node::Local(wi) = w.node() else {
                            return Err(unsupported("constructor witness is not a local"));
                        };
                        let target = target.at(depth)?;
                        let old_ty = field.ty.at(depth)?;
                        let new_ty = map_locals(&old_ty, &|i| {
                            if i == *wi as usize {
                                Ok(target.clone())
                            } else {
                                local(i)
                            }
                        })?;
                        if !same(&old_ty, &new_ty) {
                            let family = node(Node::Lam(
                                node(Node::Nat)?,
                                map_locals(&old_ty, &|i| {
                                    local(if i == *wi as usize { 0 } else { i + 1 })
                                })?,
                            ))?;
                            lets.push((
                                new_ty.clone(),
                                node(Node::Transport(
                                    node(Node::Nat)?,
                                    w,
                                    target,
                                    family,
                                    q.at(depth)?,
                                    field.value.at(depth)?,
                                ))?,
                            ));
                            refined = Column {
                                ty: Scoped::new(new_ty, depth),
                                value: inner.push()?,
                            };
                        }
                    }
                    new_cols.push(refined);
                }
                // The extracted field types must agree with this refinement,
                // even for ignored fields. Do not simply erase their indices.
                for row in &specialized {
                    for (pattern, field) in row.patterns.iter().zip(&new_cols) {
                        if let Pat::Original(pattern) = pattern {
                            if !same(
                                &self.model.ty(&pattern.ty, &inner)?,
                                &field.ty.at(inner.depth)?,
                            ) {
                                return Err(unsupported("restricted indexed field type mismatch"));
                            }
                        }
                    }
                }
                new_cols.extend_from_slice(&cols[1..]);
                let mut body = self.matrix(
                    new_cols,
                    specialized,
                    result.clone(),
                    &inner,
                    false,
                    depth + 1,
                )?;
                for (ty, value) in lets.into_iter().rev() {
                    body = node(Node::Let(ty, value, body))?;
                }
                body
            };
            branches.push(bind(&domains, branch, true)?);
        }
        apply(
            node(Node::Eliminate {
                family: f.id,
                kind: Elimination::Case,
                motive_sort: 1,
                motive,
                subject,
                branches,
            })?,
            [node(Node::Refl(node(Node::Nat)?, actual.at(s.depth)?))?],
        )
    }

    fn matrix<'b>(
        &self,
        cols: Vec<Column>,
        mut rows: Vec<Row<'b>>,
        result: Scoped,
        s: &Scope,
        induction: bool,
        depth: usize,
    ) -> Result<Expr> {
        self.charge_n(1usize.saturating_add(rows.len()))?;
        if depth > 64 {
            return Err(unsupported("pattern decision tree depth exceeded"));
        }
        if rows.is_empty() {
            return Err(unsupported("nonexhaustive pattern matrix"));
        }
        if cols.is_empty() {
            let row = &rows[0];
            if !row.patterns.is_empty() {
                return Err(unsupported("pattern matrix arity"));
            }
            let mut s = s.clone();
            s.locals.extend(row.bindings.clone());
            return self.term(row.body, &s);
        }
        let col = &cols[0];
        let ty = col.ty.at(s.depth)?;
        let subject = col.value.at(s.depth)?;
        for row in &mut rows {
            let p = row
                .patterns
                .first_mut()
                .ok_or_else(|| unsupported("pattern matrix arity"))?;
            loop {
                match *p {
                    Pat::Original(Pattern {
                        kind: PatternKind::Alias(l, inner),
                        ..
                    }) => {
                        row.bindings.push((*l, col.value.clone()));
                        *p = Pat::Original(inner);
                    }
                    Pat::Original(Pattern {
                        kind: PatternKind::Bind(l),
                        ..
                    }) => {
                        row.bindings.push((*l, col.value.clone()));
                        *p = Pat::Any;
                    }
                    Pat::Original(Pattern {
                        kind: PatternKind::Wildcard,
                        ..
                    }) => {
                        *p = Pat::Any;
                    }
                    _ => break,
                }
            }
        }
        if rows.iter().all(|r| matches!(r.patterns[0], Pat::Any)) {
            for row in &mut rows {
                row.patterns.remove(0);
            }
            return self.matrix(cols[1..].to_vec(), rows, result, s, false, depth + 1);
        }
        if matches!(ty.node(), Node::Bool | Node::Int) {
            if induction {
                return Err(unsupported("scalar structural induction"));
            }
            let specialize = |literal: Option<Literal>| -> Result<Vec<Row<'b>>> {
                self.charge_n(rows.len())?;
                let mut out = Vec::new();
                for row in &rows {
                    let keep = match row.patterns[0] {
                        Pat::Any => true,
                        Pat::Original(Pattern {
                            kind: PatternKind::Bool(b),
                            ..
                        }) if matches!(ty.node(), Node::Bool) => literal == Some(Literal::Bool(*b)),
                        Pat::Original(Pattern {
                            kind: PatternKind::Int(i),
                            ..
                        }) if matches!(ty.node(), Node::Int) => literal == Some(Literal::Int(*i)),
                        _ => return Err(unsupported("scalar pattern type mismatch")),
                    };
                    if keep {
                        let mut row = row.clone();
                        row.patterns.remove(0);
                        out.push(row);
                    }
                }
                Ok(out)
            };
            let rest = cols[1..].to_vec();
            if matches!(ty.node(), Node::Bool) {
                let yes = self.matrix(
                    rest.clone(),
                    specialize(Some(Literal::Bool(true)))?,
                    result.clone(),
                    s,
                    false,
                    depth + 1,
                )?;
                let no = self.matrix(
                    rest,
                    specialize(Some(Literal::Bool(false)))?,
                    result.clone(),
                    s,
                    false,
                    depth + 1,
                )?;
                return self.bool_case(subject, result.at(s.depth)?, yes, no);
            }
            let mut literals = Vec::new();
            for row in &rows {
                if let Pat::Original(Pattern {
                    kind: PatternKind::Int(i),
                    ..
                }) = row.patterns[0]
                {
                    if !literals.contains(i) {
                        literals.push(*i);
                    }
                }
            }
            let mut value = self.matrix(
                rest.clone(),
                specialize(None)?,
                result.clone(),
                s,
                false,
                depth + 1,
            )?;
            for i in literals.into_iter().rev() {
                let yes = self.matrix(
                    rest.clone(),
                    specialize(Some(Literal::Int(i)))?,
                    result.clone(),
                    s,
                    false,
                    depth + 1,
                )?;
                value = self.bool_case(
                    prim(
                        Primitive::IntEq,
                        vec![subject.clone(), node(Node::IntLit(i as u64))?],
                    )?,
                    result.at(s.depth)?,
                    yes,
                    value,
                )?;
            }
            return Ok(value);
        }
        let (id, params) = spine(&ty);
        let f = self
            .model
            .shell(id.ok_or_else(|| unsupported("pattern on noninductive type"))?)?;
        if !f.indices.is_empty() {
            if induction {
                return Err(unsupported("restricted indexed induction is unsupported"));
            }
            return self
                .restricted_indexed_matrix(f, &params, subject, &cols, &rows, result, s, depth);
        }
        if params.len() != f.parameters.len() {
            return Err(unsupported("pattern family arity"));
        }
        let motive = node(Node::Lam(ty, shift(&result.at(s.depth)?, 1)?))?;
        let mut branches = Vec::new();
        for c in &f.constructors {
            self.charge_n(rows.len())?;
            let (domains, mut inner, fields, _) =
                self.branch_domains(f, c, &params, s, induction, Some(&motive))?;
            // In an induction branch direct references to the decreasing
            // parameter and aliases of that entire subject denote the current
            // constructor, not the outer argument captured by the eliminator.
            let replacement = if induction {
                let mut operands = params
                    .iter()
                    .map(|p| shift(p, inner.depth - s.depth))
                    .collect::<Result<Vec<_>>>()?;
                operands.extend(
                    fields
                        .iter()
                        .map(|c| c.value.at(inner.depth))
                        .collect::<Result<Vec<_>>>()?,
                );
                let value = Scoped::new(app(c.id, operands)?, inner.depth);
                let dec = self.defs[self.current]
                    .decreasing_parameter
                    .ok_or_else(|| unsupported("missing decreasing parameter"))?;
                inner.locals.push((LocalId::Parameter(dec), value.clone()));
                Some(value)
            } else {
                None
            };
            let mut specialized = Vec::new();
            for row in &rows {
                if let Some(patterns) =
                    self.specialize(row.patterns[0], f.id, c.id, fields.len())?
                {
                    let mut row = row.clone();
                    if let Some(value) = &replacement {
                        for (_, binding) in &mut row.bindings {
                            if same(&binding.at(s.depth)?, &subject) {
                                *binding = value.clone();
                            }
                        }
                    }
                    row.patterns = patterns
                        .into_iter()
                        .chain(row.patterns.into_iter().skip(1))
                        .collect();
                    specialized.push(row);
                }
            }
            let mut new_cols = fields;
            new_cols.extend_from_slice(&cols[1..]);
            let b = self.matrix(
                new_cols,
                specialized,
                result.clone(),
                &inner,
                false,
                depth + 1,
            )?;
            branches.push(bind(&domains, b, true)?);
        }
        node(Node::Eliminate {
            family: f.id,
            kind: if induction {
                Elimination::Induction
            } else {
                Elimination::Case
            },
            motive_sort: 1,
            motive,
            subject,
            branches,
        })
    }
    fn specialize<'b>(
        &self,
        p: Pat<'b>,
        family: GlobalId,
        ctor: GlobalId,
        arity: usize,
    ) -> Result<Option<Vec<Pat<'b>>>> {
        let (id, ps) = match p {
            Pat::Any => return Ok(Some(vec![Pat::Any; arity])),
            Pat::TupleTail(ps) => {
                if family != builtin::PROD || ps.len() < 2 {
                    return Err(unsupported("tuple pattern shape"));
                }
                (
                    builtin::PROD_MK,
                    vec![
                        Pat::Original(&ps[0]),
                        if ps.len() == 2 {
                            Pat::Original(&ps[1])
                        } else {
                            Pat::TupleTail(&ps[1..])
                        },
                    ],
                )
            }
            Pat::Original(p) => match &p.kind {
                PatternKind::Unit if family == builtin::UNIT => (builtin::UNIT_INTRO, vec![]),
                PatternKind::Nil if family == builtin::LIST => (builtin::LIST_NIL, vec![]),
                PatternKind::Cons(a, b) if family == builtin::LIST => {
                    (builtin::LIST_CONS, vec![Pat::Original(a), Pat::Original(b)])
                }
                PatternKind::Tuple(ps) => {
                    return self.specialize(Pat::TupleTail(ps), family, ctor, arity)
                }
                PatternKind::Constructor(c, ps) if self.model.family(&c.family)?.id == family => (
                    self.model.constructor(c)?,
                    ps.iter().map(Pat::Original).collect(),
                ),
                _ => return Err(unsupported("constructor pattern family mismatch")),
            },
        };
        if id != ctor {
            return Ok(None);
        }
        if ps.len() != arity {
            return Err(unsupported("constructor pattern arity"));
        }
        Ok(Some(ps))
    }
}
#[derive(Clone)]
struct Column {
    ty: Scoped,
    value: Scoped,
}
#[derive(Clone, Copy)]
enum Pat<'a> {
    Any,
    Original(&'a Pattern),
    TupleTail(&'a [Pattern]),
}
#[derive(Clone)]
struct Row<'a> {
    patterns: Vec<Pat<'a>>,
    body: &'a Term,
    bindings: Vec<(LocalId, Scoped)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Literal {
    Bool(bool),
    Int(i64),
}

// The syntactic predecessor is only used to decide the supported fragment;
// equality of indices is established by the terms below, not this test.
fn predecessor(e: &Expr) -> Result<Option<Expr>> {
    match e.node() {
        Node::NatLit(n) if *n > 0 => Ok(Some(nat((*n - 1) as u128)?)),
        Node::Prim(Primitive::NatSucc, args) if args.len() == 1 => Ok(Some(args[0].clone())),
        _ => Ok(None),
    }
}
fn nat_eq(left: Expr, right: Expr) -> Result<Expr> {
    node(Node::Eq(node(Node::Nat)?, left, right))
}

// pred : Nat -> Nat, defined by checked Nat case elimination. The zero
// clause is the mathematical predecessor convention, not a runtime result
// for an impossible vector branch.
fn nat_pred(subject: Expr) -> Result<Expr> {
    node(Node::NatEliminate {
        kind: Elimination::Case,
        motive_sort: 1,
        motive: node(Node::Lam(node(Node::Nat)?, node(Node::Nat)?))?,
        subject,
        zero: nat(0)?,
        succ: node(Node::Lam(node(Node::Nat)?, local(0)?))?,
    })
}
fn nat_injective(witness: Expr, left: Expr, right: Expr, equality: Expr) -> Result<Expr> {
    // Transport refl(k) in i => k = pred(i) along Succ(k) = Succ(n).
    node(Node::Transport(
        node(Node::Nat)?,
        left,
        right,
        node(Node::Lam(
            node(Node::Nat)?,
            nat_eq(shift(&witness, 1)?, nat_pred(local(0)?)?)?,
        ))?,
        equality,
        node(Node::Refl(node(Node::Nat)?, witness))?,
    ))
}
fn nat_discriminate(left: Expr, right: Expr, equality: Expr, left_zero: bool) -> Result<Expr> {
    let (zero, successor) = if left_zero {
        (builtin::TRUE, builtin::FALSE)
    } else {
        (builtin::FALSE, builtin::TRUE)
    };
    let discriminator = node(Node::Lam(
        node(Node::Nat)?,
        node(Node::NatEliminate {
            kind: Elimination::Case,
            motive_sort: 1,
            motive: node(Node::Lam(node(Node::Nat)?, node(Node::Sort(0))?))?,
            subject: local(0)?,
            zero: global(zero)?,
            succ: node(Node::Lam(node(Node::Nat)?, global(successor)?))?,
        })?,
    ))?;
    node(Node::Transport(
        node(Node::Nat)?,
        left,
        right,
        discriminator,
        equality,
        global(builtin::TRUE_INTRO)?,
    ))
}

fn instantiate_motive(motive: &Expr, operands: &[Expr], ambient_shift: usize) -> Result<Expr> {
    let mut body = motive;
    for _ in operands {
        let Node::Lam(_, b) = body.node() else {
            return Err(unsupported("invalid motive shape"));
        };
        body = b;
    }
    map_locals(body, &|i| {
        if i < operands.len() {
            Ok(operands[operands.len() - 1 - i].clone())
        } else {
            local(i - operands.len() + ambient_shift)
        }
    })
}
// First-order inference only: template locals refer to explicit rigid
// parameters (or constructor telescope entries). No unification metavariables
// escape; the dependent kernel checks the resulting applications.
fn unify(template: &Expr, actual: &Expr, slots: &mut [Option<Expr>]) -> Result<()> {
    match template.node() {
        Node::Local(i) => {
            let at = slots
                .len()
                .checked_sub(*i as usize + 1)
                .ok_or_else(|| unsupported("type template local out of scope"))?;
            if let Some(v) = &slots[at] {
                if !same(v, actual) {
                    return Err(unsupported("inconsistent explicit type/index arguments"));
                }
            } else {
                slots[at] = Some(actual.clone());
            }
            Ok(())
        }
        Node::App(f, x) => {
            let Node::App(g, y) = actual.node() else {
                return Err(unsupported("type application mismatch"));
            };
            unify(f, g, slots)?;
            unify(x, y, slots)
        }
        Node::Prim(Primitive::NatSucc, x) if x.len() == 1 => {
            let pred = match actual.node() {
                Node::Prim(Primitive::NatSucc, y) if y.len() == 1 => y[0].clone(),
                Node::NatLit(n) if *n > 0 => nat((*n - 1) as u128)?,
                _ => return Err(unsupported("Nat successor argument mismatch")),
            };
            unify(&x[0], &pred, slots)
        }
        _ if same(template, actual) => Ok(()),
        _ => Err(unsupported("explicit type/index mismatch")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_codegen::mir::lower::lower_module_to_mir_with_signatures;
    use mesh_codegen::mir::MirSourceId;
    use std::collections::BTreeMap;

    fn budget() -> Budget {
        Budget::new(core::Limits {
            steps: 10_000_000,
            depth: core::MAX_DEPTH,
        })
        .unwrap()
    }

    // Exercise real checked extraction, not a separately maintained model of
    // the native bodies. The callback runs while the checked session lives.
    fn with_model(
        source: &str,
        families: &[&str],
        definitions: &[&str],
        run: impl FnOnce(&ModelSession<'_>, &[DefinitionId]),
    ) {
        with_model_usages(source, families, definitions, |_| Default::default(), run)
    }

    fn with_model_usages(
        source: &str,
        families: &[&str],
        definitions: &[&str],
        usages: impl FnOnce(
            &mesh_typeck::TypeckResult,
        ) -> std::collections::HashMap<String, Vec<mesh_typeck::ty::Ty>>,
        run: impl FnOnce(&ModelSession<'_>, &[DefinitionId]),
    ) {
        let parsed = mesh_parser::parse(source);
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let (module, signatures) = lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &usages(&checked),
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let registry = &checked.type_registry;
        let declarations = families
            .iter()
            .map(|name| NominalDeclaration {
                name: (*name).into(),
                registry,
            })
            .collect::<Vec<_>>();
        let callees: BTreeMap<_, _> = signatures
            .iter()
            .map(|entry| {
                (
                    entry.symbol.as_str(),
                    CheckedCallee {
                        function: module
                            .functions
                            .iter()
                            .find(|f| f.name == entry.symbol)
                            .unwrap(),
                        signature: &entry.signature,
                        registry,
                        lowering: Some(entry),
                    },
                )
            })
            .collect();
        let mut session =
            ModelSession::new(std::slice::from_ref(&module), &declarations).with_callees(callees);
        let ids = definitions
            .iter()
            .map(|name| session.import_definition(name).unwrap())
            .collect::<Vec<_>>();
        run(&session, &ids);
    }

    fn equal(model: &DependentModel, actual: Expr, expected: Expr) {
        let mut budget = budget();
        let env = core::check_environment(&model.declarations, &mut budget).unwrap();
        let actual = env.infer(&actual, &mut budget).unwrap();
        let expected = env.infer(&expected, &mut budget).unwrap();
        assert!(actual.convertible(&expected, &mut budget).unwrap());
    }

    #[test]
    fn entry_composition_remaps_same_session_ids_and_reuses_only_shared_nominals() {
        with_model(
            r#"
type Flag do
  On
  Off
end
fn selected() -> Flag = On
"#,
            &["Flag"],
            &["selected"],
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let family = &model.families[0];
                let definition = model.definitions[roots[0].0];
                let owners = |private| {
                    BTreeMap::from([(
                        family.id,
                        OwnedFamily {
                            owner: FamilyOwner {
                                package: "fixture".into(),
                                module: "Main".into(),
                                path: PathBuf::from("main.mpl"),
                                name: "Flag".into(),
                            },
                            private,
                            origin: family.origin.clone(),
                            kind: NominalKind::Sum,
                            constructor_names: vec!["On".into(), "Off".into()],
                            field_names: vec![vec![], vec![]],
                            index_positions: vec![],
                        },
                    )])
                };
                for private in [false, true] {
                    // Identical source/digest means even raw IDs coincide.
                    // This is deliberately not sufficient to share an
                    // executable definition or a displaced nominal family.
                    let (declarations, ids) =
                        compose_entry_models(&model, &owners(private), &model, &owners(false))
                            .unwrap();
                    assert_ne!(ids[&definition], definition);
                    assert_eq!(ids[&family.id] != family.id, private);
                    for constructor in &family.constructors {
                        assert_eq!(ids[constructor] != *constructor, private);
                    }
                    let mut b = budget();
                    let env = core::check_environment(&declarations, &mut b).unwrap();
                    let a = global(definition).unwrap();
                    let c = global(ids[&definition]).unwrap();
                    if private {
                        assert!(env.convertible_open(&[], &a, &c, &mut b).is_err());
                    } else {
                        assert!(env.convertible_open(&[], &a, &c, &mut b).unwrap());
                    }
                }
                let mut changed = owners(false);
                changed
                    .get_mut(&family.id)
                    .unwrap()
                    .constructor_names
                    .swap(0, 1);
                assert!(compose_entry_models(&model, &owners(false), &model, &changed).is_err());
            },
        );
    }

    #[test]
    fn dependent_model_tree_record_and_first_match() {
        with_model(
            r#"
type Tree<T> do
  Leaf(T)
  Fork(Tree<T>, Tree<T>)
end
struct TreeBox<T> do
  item :: T
end
fn total(tree :: Tree<Int>) -> Int do
  case tree do
    Leaf(value) -> if isSeven(tree) do 100 else value end
    Fork(left, right) -> total(left) + total(right)
  end
end
fn isSeven(tree :: Tree<Int>) -> Bool do
  case tree do
    Leaf(7) -> true
    _ -> false
  end
end
fn sample(i :: Int) -> (Int, Bool) do
  let tree = Leaf(i)
  let boxed = TreeBox { item: Fork(tree, Leaf(7)) }
  (total(boxed.item), isSeven(tree))
end
"#,
            &["Tree", "TreeBox"],
            &["sample"],
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let n = node(Node::IntLit(7)).unwrap();
                let actual = app(model.definitions[roots[0].0], [n]).unwrap();
                let expected = app(
                    builtin::PROD_MK,
                    [
                        node(Node::Int).unwrap(),
                        node(Node::Bool).unwrap(),
                        node(Node::IntLit(200)).unwrap(),
                        node(Node::BoolLit(true)).unwrap(),
                    ],
                )
                .unwrap();
                equal(&model, actual, expected);
                assert_eq!(model.families.len(), 2);
            },
        );
    }

    #[test]
    fn dependent_model_list_recursion() {
        with_model(
            r#"
fn copy(items :: List<Int>) -> List<Int> do
  case items do
    [] -> []
    head :: rest -> [head] ++ copy(rest)
  end
end
fn sample(input :: Int) -> List<Int> = copy([input, 2])
"#,
            &[],
            &["sample"],
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let a = node(Node::Int).unwrap();
                let one = node(Node::IntLit(1)).unwrap();
                let two = node(Node::IntLit(2)).unwrap();
                let actual = app(model.definitions[roots[0].0], [one.clone()]).unwrap();
                let nil = app(builtin::LIST_NIL, [a.clone()]).unwrap();
                let tail = app(builtin::LIST_CONS, [a.clone(), two, nil]).unwrap();
                let expected = app(builtin::LIST_CONS, [a, one, tail]).unwrap();
                equal(&model, actual, expected);
            },
        );
    }

    #[test]
    fn dependent_model_ground_indexed_cases() {
        let source = r#"
pub type Indexed_Vec<n :: Nat, T> do
  Empty -> Indexed_Vec<0, T>
  Push<k :: Nat>(T, Indexed_Vec<k, T>) -> Indexed_Vec<Succ<k>, T>
end
fn singleton(value :: Int) -> Indexed_Vec<1, Int> do
  Push(value, Empty)
end
fn first(values :: Indexed_Vec<1, Int>) -> Int do
  case values do
    Push(head, _) -> head
  end
end
fn rest(values :: Indexed_Vec<1, Int>) -> Indexed_Vec<0, Int> do
  case values do
    Push(_, tail) -> tail
  end
end
fn zero(values :: Indexed_Vec<0, Int>) -> Int do
  case values do
    Empty -> 17
  end
end
"#;
        with_model(
            source,
            &["Indexed_Vec"],
            &["singleton"],
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let f = &model.families[0];
                let a = node(Node::Int).unwrap();
                let value = node(Node::IntLit(9)).unwrap();
                let expected = app(
                    f.constructors[1],
                    [
                        a.clone(),
                        nat(0).unwrap(),
                        value.clone(),
                        app(f.constructors[0], [a]).unwrap(),
                    ],
                )
                .unwrap();
                let actual = app(model.definitions[roots[0].0], [value]).unwrap();
                equal(&model, actual, expected);
            },
        );
        with_model(
            source,
            &["Indexed_Vec"],
            &["first", "rest", "zero"],
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let f = &model.families[0];
                let a = node(Node::Int).unwrap();
                let empty = app(f.constructors[0], [a.clone()]).unwrap();
                let head = node(Node::IntLit(9)).unwrap();
                let one = app(
                    f.constructors[1],
                    [a, nat(0).unwrap(), head.clone(), empty.clone()],
                )
                .unwrap();
                equal(
                    &model,
                    app(model.definitions[roots[0].0], [one.clone()]).unwrap(),
                    head,
                );
                equal(
                    &model,
                    app(model.definitions[roots[1].0], [one.clone()]).unwrap(),
                    empty.clone(),
                );
                equal(
                    &model,
                    app(model.definitions[roots[2].0], [empty]).unwrap(),
                    node(Node::IntLit(17)).unwrap(),
                );
                // A zero-index constructor is not an argument to first.
                let mut b = budget();
                let env = core::check_environment(&model.declarations, &mut b).unwrap();
                let empty = app(f.constructors[0], [node(Node::Int).unwrap()]).unwrap();
                assert!(env
                    .infer(
                        &app(model.definitions[roots[0].0], [empty]).unwrap(),
                        &mut b
                    )
                    .is_err());

                // Exercise the adapter's branch rejection separately from
                // checked extraction, which normally excludes these tags.
                let def = &session.definitions()[roots[0].0];
                let mut body = def.body.clone();
                fn arms(t: &mut Term) -> &mut Vec<(Pattern, Term)> {
                    match &mut t.kind {
                        TermKind::Match(_, arms) => arms,
                        TermKind::Block(steps) if steps.len() == 1 => arms(&mut steps[0]),
                        _ => panic!("expected indexed match"),
                    }
                }
                let rows = arms(&mut body);
                assert_eq!(rows.len(), 1);
                let mut impossible = rows[0].0.clone();
                let PatternKind::Constructor(c, ps) = &mut impossible.kind else {
                    panic!("expected constructor pattern");
                };
                c.ordinal = 0;
                ps.clear();
                rows.push((impossible, Term::new(TermKind::Int(0), ModelType::Int)));
                let remaining = Cell::new(200_000);
                let lower = Lower {
                    model: &model,
                    defs: session.definitions(),
                    current: roots[0].0,
                    remaining: &remaining,
                };
                let mut scope = Scope::default();
                let v = scope.push().unwrap();
                scope.locals.push((LocalId::Parameter(0), v));
                let err = lower.term(&body, &scope).unwrap_err();
                assert!(
                    err.reason
                        .contains("explicit impossible indexed constructor arm"),
                    "{err:?}"
                );
                let mut body = def.body.clone();
                let PatternKind::Constructor(_, fields) = &mut arms(&mut body)[0].0.kind else {
                    panic!("expected constructor pattern");
                };
                fields[0].ty = ModelType::Bool;
                let err = lower.term(&body, &scope).unwrap_err();
                assert!(
                    err.reason
                        .contains("restricted indexed field type mismatch"),
                    "{err:?}"
                );
            },
        );
    }
    #[test]
    fn dependent_model_compiled_vector_only() {
        use mesh_typeck::ty::{NatIndex, Ty};
        with_model_usages(
            include_str!("../tests/fixtures/proofs/indexed_native/vector.mpl"),
            &["Vec"],
            &["only"],
            |checked| {
                let vector = Ty::App(
                    Box::new(Ty::Con(checked.type_registry.sum_type_defs["Vec"].head())),
                    vec![Ty::int(), Ty::Nat(NatIndex::Literal(1))],
                );
                [("first".into(), vec![Ty::fun(vec![vector], Ty::int())])].into()
            },
            |session, roots| {
                let model = translate(session, &mut budget()).unwrap();
                let f = &model.families[0];
                let int = node(Node::Int).unwrap();
                let empty = app(f.constructors[0], [int.clone()]).unwrap();
                let head = node(Node::IntLit(19)).unwrap();
                let one = app(
                    f.constructors[1],
                    [int, nat(0).unwrap(), head.clone(), empty],
                )
                .unwrap();
                equal(
                    &model,
                    app(model.definitions[roots[0].0], [one]).unwrap(),
                    head,
                );
            },
        );
    }

    #[test]
    fn dependent_model_rigid_successor_indexed_cases() {
        use mesh_typeck::ty::{NatIndex, Ty};
        let source = r#"
pub type IndexedVec<T, n :: Nat> do
  Empty -> IndexedVec<T, 0>
  Push<k :: Nat>(T, IndexedVec<T, k>) -> IndexedVec<T, Succ<k>>
end
fn first<T, n :: Nat>(values :: IndexedVec<T, Succ<n>>) -> T do
  case values do
    Push(head, _) -> head
  end
end
fn rest<T, n :: Nat>(values :: IndexedVec<T, Succ<n>>) -> IndexedVec<T, n> do
  case values do
    Push(_, tail) -> tail
  end
end
"#;
        let parsed = mesh_parser::parse(source);
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let registry = &checked.type_registry;
        let parameters = ["\0mesh_type_0".to_owned(), "\0mesh_index_1".to_owned()];
        let element = Ty::Con(TyCon::new(parameters[0].as_str()));
        let n = NatIndex::Parameter(parameters[1].clone());
        let vector = |index| {
            Ty::App(
                Box::new(Ty::Con(registry.sum_type_defs["IndexedVec"].head())),
                vec![element.clone(), Ty::Nat(index)],
            )
        };
        let nonempty = vector(NatIndex::Succ(Box::new(n.clone())));
        let first = Ty::fun(vec![nonempty.clone()], element.clone());
        let rest = Ty::fun(vec![nonempty], vector(n));
        let usages = [
            ("first".into(), vec![first.clone()]),
            ("rest".into(), vec![rest.clone()]),
        ]
        .into();
        let (module, entries) = lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &usages,
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let owners = [NominalDeclaration {
            name: "IndexedVec".into(),
            registry,
        }];
        let mut session = ModelSession::new(std::slice::from_ref(&module), &owners);
        for (name, signature) in [("first", first), ("rest", rest)] {
            let entry = entries
                .iter()
                .find(|e| e.source_name == name && e.signature == signature)
                .unwrap();
            let function = module
                .functions
                .iter()
                .find(|f| f.name == entry.symbol)
                .unwrap();
            session
                .parametric_definition(function, entry, registry, &parameters, name)
                .unwrap();
        }
        let model = translate(&session, &mut budget()).unwrap();
        let f = &model.families[0];
        let a = node(Node::Bool).unwrap();
        let empty = app(f.constructors[0], [a.clone()]).unwrap();
        let tail = app(
            f.constructors[1],
            [
                a.clone(),
                nat(0).unwrap(),
                node(Node::BoolLit(false)).unwrap(),
                empty,
            ],
        )
        .unwrap();
        let head = node(Node::BoolLit(true)).unwrap();
        let two = app(
            f.constructors[1],
            [a.clone(), nat(1).unwrap(), head.clone(), tail.clone()],
        )
        .unwrap();
        equal(
            &model,
            app(
                model.definitions[0],
                [a.clone(), nat(1).unwrap(), two.clone()],
            )
            .unwrap(),
            head,
        );
        equal(
            &model,
            app(
                model.definitions[1],
                [a.clone(), nat(1).unwrap(), two.clone()],
            )
            .unwrap(),
            tail,
        );
        let mut b = budget();
        let env = core::check_environment(&model.declarations, &mut b).unwrap();
        assert!(env
            .infer(
                &app(model.definitions[1], [a, nat(0).unwrap(), two]).unwrap(),
                &mut b
            )
            .is_err());
    }

    #[test]
    fn dependent_model_rigid_indexed_induction() {
        use mesh_typeck::ty::{NatIndex, Ty};
        let parsed = mesh_parser::parse(
            r#"
type IndexedVec<T, n :: Nat> do
  Empty -> IndexedVec<T, 0>
  Push<k :: Nat>(T, IndexedVec<T, k>) -> IndexedVec<T, Succ<k>>
end
fn copy_int<n :: Nat>(values :: IndexedVec<Int, n>) -> IndexedVec<Int, n> do
  case values do
    Empty -> Empty
    Push(head, tail) -> Push(head, copy_int(tail))
  end
end
"#,
        );
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let registry = &checked.type_registry;
        let parameters = ["\0mesh_index_1".to_owned()];
        let vector = Ty::App(
            Box::new(Ty::Con(registry.sum_type_defs["IndexedVec"].head())),
            vec![
                Ty::int(),
                Ty::Nat(NatIndex::Parameter(parameters[0].clone())),
            ],
        );
        let signature = Ty::fun(vec![vector.clone()], vector);
        let usages = [("copy_int".into(), vec![signature.clone()])].into();
        let (module, entries) = lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &usages,
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "copy_int" && entry.signature == signature)
            .unwrap();
        let function = module
            .functions
            .iter()
            .find(|f| f.name == entry.symbol)
            .unwrap();
        let owners = [NominalDeclaration {
            name: "IndexedVec".into(),
            registry,
        }];
        let mut session = ModelSession::new(std::slice::from_ref(&module), &owners);
        session
            .parametric_definition(function, entry, registry, &parameters, "copy")
            .unwrap();
        let model = translate(&session, &mut budget()).unwrap();
        let f = &model.families[0];
        let a = node(Node::Int).unwrap();
        let empty = app(f.constructors[0], [a.clone()]).unwrap();
        let one = app(
            f.constructors[1],
            [
                a.clone(),
                nat(0).unwrap(),
                node(Node::IntLit(4)).unwrap(),
                empty,
            ],
        )
        .unwrap();
        let two = app(
            f.constructors[1],
            [a, nat(1).unwrap(), node(Node::IntLit(9)).unwrap(), one],
        )
        .unwrap();
        let copy = app(model.definitions[0], [nat(2).unwrap(), two.clone()]).unwrap();
        equal(&model, copy, two);
    }
    #[test]
    fn dependent_model_rigid_type_parameter() {
        use mesh_typeck::ty::Ty;
        let parsed = mesh_parser::parse("fn keep<T>(value :: T) -> T = value");
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let parameters = ["\0mesh_type_0".to_owned()];
        let element = Ty::Con(TyCon::new(parameters[0].as_str()));
        let signature = Ty::fun(vec![element.clone()], element);
        let usages = [("keep".into(), vec![signature.clone()])].into();
        let (module, entries) = lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &usages,
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "keep" && entry.signature == signature)
            .unwrap();
        let function = module
            .functions
            .iter()
            .find(|f| f.name == entry.symbol)
            .unwrap();
        let mut session = ModelSession::new(std::slice::from_ref(&module), &[]);
        session
            .parametric_definition(function, entry, &checked.type_registry, &parameters, "keep")
            .unwrap();
        let model = translate(&session, &mut budget()).unwrap();
        let value = node(Node::BoolLit(true)).unwrap();
        let actual = app(
            model.definitions[0],
            [node(Node::Bool).unwrap(), value.clone()],
        )
        .unwrap();
        equal(&model, actual, value);
    }
    #[test]
    fn dependent_model_rejects_changing_recursive_arguments() {
        with_model(
            r#"
fn count(items :: List<Int>, acc :: Int) -> Int do
  case items do
    [] -> acc
    _ :: rest -> count(rest, acc + 1)
  end
end
"#,
            &[],
            &["count"],
            |session, _| match translate(session, &mut budget()) {
                Ok(_) => panic!("changing recursive argument was ignored"),
                Err(error) => assert!(
                    error.reason.contains("changes a fixed parameter"),
                    "{error:?}"
                ),
            },
        );
    }
}
