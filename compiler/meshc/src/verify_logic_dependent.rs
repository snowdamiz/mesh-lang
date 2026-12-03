//! Experimental logic elaboration into the dependent mathematical core.
//! The binding plan resolves names; the kernel, not this adapter, admits proofs.
use super::render::model::{
    Binder, BindingPlan, BoundArm, BoundDeclaration, BoundDeclarationKind as Kind, BoundPattern,
    BoundProof as Proof, BoundTerm as Syntax, BuiltinValue as Builtin, ConstructorRef, DeclId,
    ImportId, LocalId, Reference,
};
use super::render::{binding_plan, NativeConstructor, NativeImports};
use super::{CheckedImport, PreparedImports, Program, ProofFailure};
use crate::verify_proof::dependent_builtins as bi;
use crate::verify_proof::dependent_model::DependentModel;
use mesh_diagnostics::Code;
use mesh_parser::logic::{Binary, Declaration as SourceDecl};
use mesh_verify_core::dependent::{
    check_environment, substitute, Budget, CheckError, CheckedDeclarations, CheckedEnv,
    Constructor, Declaration, Elimination, Expr, GlobalId, InductiveFamily, Limits, Node,
    Primitive, MAX_CONSTRUCTORS, MAX_DECLARATIONS, MAX_TELESCOPE,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Imports {
    terms: BTreeMap<ImportId, Expr>,
    constructors: BTreeMap<(ImportId, String), ImportedCtor>,
}

#[derive(Clone)]
struct ImportedCtor {
    family: GlobalId,
    constructor: GlobalId,
    carrier: Option<Expr>,
}

type Result<T> = std::result::Result<T, ElaborationError>;
type ImportResult<T> = std::result::Result<T, String>;

/// A failed type judgment is a rejected proof only when it occurs while
/// checking evidence for an already elaborated proposition. Malformed
/// declarations, unsupported tactics and exhausted budgets remain distinct.
#[derive(Debug)]
struct ElaborationError {
    reason: String,
    kind: ErrorKind,
}

#[derive(Debug, PartialEq, Eq)]
enum ErrorKind {
    Unsupported,
    FailedJudgment,
    ProofRejected,
    OpenGoal,
}

impl ElaborationError {
    fn failed_judgment(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            kind: ErrorKind::FailedJudgment,
        }
    }

    fn in_proof(mut self) -> Self {
        if self.kind == ErrorKind::FailedJudgment {
            self.kind = ErrorKind::ProofRejected;
        }
        self
    }

    fn context(mut self, context: impl std::fmt::Display) -> Self {
        self.reason = format!("{context}: {}", self.reason);
        self
    }

    fn code(&self) -> Code {
        match self.kind {
            ErrorKind::ProofRejected => Code::ProofRejected,
            ErrorKind::OpenGoal => Code::LawUnverified,
            _ => Code::LawUnsupported,
        }
    }
}

impl From<String> for ElaborationError {
    fn from(reason: String) -> Self {
        Self {
            reason,
            kind: ErrorKind::Unsupported,
        }
    }
}

impl From<&str> for ElaborationError {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

impl std::fmt::Display for ElaborationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

fn goal_shape(goal: &Expr) -> String {
    // Expr's Debug intentionally shows only size/depth metadata. Inspect
    // individual node tags instead, using the same bounded prefix as the
    // first-order adapter. Never inspect certificate records or expand an
    // eliminator's potentially large branch list.
    super::native::bounded_goal_shape(goal, |value| match value.node() {
        Node::Sort(level) => (format!("Sort({level})"), vec![]),
        Node::Local(index) => (format!("Local({index})"), vec![]),
        Node::Global(id) => {
            let label = match *id {
                bi::TRUE => "Builtin.True".into(),
                bi::FALSE => "Builtin.False".into(),
                bi::AND => "Builtin.And".into(),
                bi::OR => "Builtin.Or".into(),
                bi::NOT => "Builtin.Not".into(),
                bi::EXISTS => "Builtin.Exists".into(),
                _ => format!(
                    "Global#{}@{:02x}{:02x}{:02x}{:02x}…",
                    id.ordinal, id.owner[0], id.owner[1], id.owner[2], id.owner[3]
                ),
            };
            (label, vec![])
        }
        Node::Pi(a, b) => ("Pi".into(), vec![a, b]),
        Node::Lam(a, b) => ("Lam".into(), vec![a, b]),
        Node::App(a, b) => ("App".into(), vec![a, b]),
        Node::Let(a, b, c) => ("Let".into(), vec![a, b, c]),
        Node::Bool => ("Bool".into(), vec![]),
        Node::Int => ("Int".into(), vec![]),
        Node::Nat => ("Nat".into(), vec![]),
        Node::BoolLit(value) => (format!("BoolLit({value})"), vec![]),
        Node::IntLit(bits) => (format!("IntLit({})", *bits as i64), vec![]),
        Node::NatLit(value) => (format!("NatLit({value})"), vec![]),
        Node::Prim(op, args) => (format!("{op:?}"), args.iter().collect()),
        Node::Eq(ty, a, b) => ("Eq".into(), vec![ty, a, b]),
        Node::Refl(ty, value) => ("Refl".into(), vec![ty, value]),
        Node::ScalarProof { .. } => ("ScalarProof(…)".into(), vec![]),
        Node::BoolEliminate { .. } => ("BoolEliminate(…)".into(), vec![]),
        Node::NatEliminate { .. } => ("NatEliminate(…)".into(), vec![]),
        Node::Eliminate { .. } => ("Eliminate(…)".into(), vec![]),
        Node::Transport(..) => ("Transport(…)".into(), vec![]),
    })
}

/// Exact kernel-checked declaration batch, with the source theorem associations.
pub(super) type DependentEvidence = (CheckedDeclarations, BTreeMap<String, GlobalId>);

/// Separate experimental entry point. No imported program code or axioms.
pub(super) fn evidence(program: &Program) -> std::result::Result<DependentEvidence, ProofFailure> {
    if !program.imports.is_empty() {
        return Err("dependent logic does not admit imports".to_owned().into());
    }
    validate_proofs(program)?;
    elaborate(&program.ordered_declarations()?).map_err(|reason| located_failure(program, reason))
}

fn validate_proofs(program: &Program) -> ImportResult<()> {
    for name in program.proofs.keys() {
        if !matches!(
            program.specifications.get(name),
            Some((SourceDecl::Theorem { .. }, _))
        ) {
            return Err(format!("orphan proof `{name}`"));
        }
    }
    Ok(())
}

/// The caller has admitted executable imports and translated their originating
/// model session. Recheck every declaration before making any import available.
pub(super) fn evidence_with_imports(
    program: &Program,
    prepared: &PreparedImports,
    model: DependentModel,
) -> std::result::Result<DependentEvidence, ProofFailure> {
    validate_proofs(program)?;
    if !program.imports.keys().eq(prepared.imports.keys()) {
        return Err("dependent prepared import aliases do not match source"
            .to_owned()
            .into());
    }
    elaborate_with_model(&program.ordered_declarations()?, prepared, model)
        .map_err(|reason| located_failure(program, reason))
}

fn elaborate_with_model(
    source: &[SourceDecl],
    prepared: &PreparedImports,
    model: DependentModel,
) -> Result<DependentEvidence> {
    let imports = resolve_imports(prepared, &model)?;
    elaborate_resolved(source, model.declarations, &imports)
}

/// Names are resolved against their originating session BEFORE composition.
/// This avoids interpreting a private family of the same spelling in another
/// session or accidentally using a staged ordinal for an original function.
#[derive(Default)]
pub(super) struct NamedImports {
    terms: BTreeMap<String, Expr>,
    constructors: BTreeMap<(String, String), ImportedCtor>,
}

impl NamedImports {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.terms.contains_key(name)
    }

    pub(super) fn merge(
        &self,
        staged: Self,
        ids: &BTreeMap<GlobalId, GlobalId>,
    ) -> ImportResult<Self> {
        use crate::verify_proof::dependent_model::{remap_expr, remap_id};
        let mut result = Self {
            terms: self.terms.clone(),
            constructors: self.constructors.clone(),
        };
        for (alias, term) in staged.terms {
            if result
                .terms
                .insert(alias, remap_expr(&term, ids).map_err(|e| e.to_string())?)
                .is_some()
            {
                return Err("duplicate original/staged import alias".into());
            }
        }
        for (key, ctor) in staged.constructors {
            let remapped = ImportedCtor {
                family: remap_id(ctor.family, ids).map_err(|e| e.to_string())?,
                constructor: remap_id(ctor.constructor, ids).map_err(|e| e.to_string())?,
                carrier: ctor
                    .carrier
                    .as_ref()
                    .map(|e| remap_expr(e, ids))
                    .transpose()
                    .map_err(|e| e.to_string())?,
            };
            if result.constructors.insert(key, remapped).is_some() {
                return Err("duplicate original/staged constructor alias".into());
            }
        }
        Ok(result)
    }
}

pub(super) fn resolve_imports(
    prepared: &PreparedImports,
    model: &DependentModel,
) -> ImportResult<NamedImports> {
    if !prepared.compiled.names.keys().eq(prepared.imports.keys())
        || !prepared
            .compiled
            .constructors
            .keys()
            .eq(prepared.constructors.keys())
    {
        return Err("dependent prepared import table mismatch".into());
    }
    let mut imports = NamedImports::default();
    for (alias, binding) in &prepared.imports {
        let term = match binding {
            CheckedImport::Function(definition) => {
                let g = *model
                    .definitions
                    .get(definition.0)
                    .ok_or("unknown imported definition ID")?;
                if !model
                    .declarations
                    .iter()
                    .any(|d| matches!(d, Declaration::Definition { id, .. } if *id == g))
                {
                    return Err("imported function is not a model definition".into());
                }
                global(g).map_err(|e| e.to_string())?
            }
            CheckedImport::Nominal(ty) => {
                model.model_type(ty, &[], &[]).map_err(|e| e.to_string())?
            }
            CheckedImport::NominalFamily { name, origin } => {
                let mut found = model
                    .families
                    .iter()
                    .filter(|f| &f.name == name && &f.origin == origin);
                let (Some(family), None) = (found.next(), found.next()) else {
                    return Err("unknown or ambiguous imported nominal family".into());
                };
                global(family.id).map_err(|e| e.to_string())?
            }
        };
        imports.terms.insert(alias.clone(), term);
    }
    for ((alias, variant), reference) in &prepared.constructors {
        let family = model
            .family(&reference.family)
            .map_err(|e| e.to_string())?
            .id;
        let constructor = model.constructor(reference).map_err(|e| e.to_string())?;
        let term = imports
            .terms
            .get(alias)
            .ok_or("unknown constructor alias")?;
        let carrier = match prepared
            .imports
            .get(alias)
            .ok_or("unknown constructor alias")?
        {
            CheckedImport::Nominal(_) => Some(term.clone()),
            CheckedImport::NominalFamily { .. } => None,
            CheckedImport::Function(_) => {
                return Err("function import cannot own constructors".into())
            }
        };
        let (head, _) = spine(term);
        if !matches!(head.node(), Node::Global(g) if *g == family) {
            return Err("import constructor does not belong to its exact family".into());
        }
        imports.constructors.insert(
            (alias.clone(), variant.clone()),
            ImportedCtor {
                family,
                constructor,
                carrier,
            },
        );
    }
    Ok(imports)
}

pub(super) fn evidence_with_composed_imports(
    program: &Program,
    declarations: Vec<Declaration>,
    imports: &NamedImports,
) -> std::result::Result<DependentEvidence, ProofFailure> {
    validate_proofs(program)?;
    if !program.imports.keys().eq(imports.terms.keys()) {
        return Err("dependent composed import aliases do not match source"
            .to_owned()
            .into());
    }
    elaborate_resolved(&program.ordered_declarations()?, declarations, imports)
        .map_err(|reason| located_failure(program, reason))
}

fn located_failure(program: &Program, error: ElaborationError) -> ProofFailure {
    let code = error.code();
    let mut failure = ProofFailure {
        code,
        reason: if code == Code::ProofRejected {
            format!("{}: proof did not check", error.reason)
        } else {
            error.reason
        },
        location: None,
    };
    // Elaboration identifies the failing bound declaration before its
    // message. Prefer the proof itself when one exists, including displaced
    // entry locations retained in the original diagnostic source table.
    let name = failure.reason.split([' ', ':']).next().unwrap_or("");
    failure.location = program
        .proofs
        .get(name)
        .or_else(|| program.specifications.get(name))
        .map(|(_, location)| location.clone());
    failure
}

fn elaborate_resolved(
    source: &[SourceDecl],
    declarations: Vec<Declaration>,
    named: &NamedImports,
) -> Result<DependentEvidence> {
    // Shared binder accepts a reference-shaped table; use labels derived
    // solely from resolved core identities, never Lean symbol spellings.
    let mut bindings = NativeImports::default();
    for (i, alias) in named.terms.keys().enumerate() {
        bindings
            .names
            .insert(alias.clone(), format!("dependent_import_{i}"));
    }
    let mut families = BTreeMap::new();
    for (key, ctor) in &named.constructors {
        let next = families.len();
        let family = *families.entry(ctor.family).or_insert(next);
        let ordinal = ctor.constructor.ordinal;
        bindings.constructors.insert(
            key.clone(),
            NativeConstructor {
                symbol: format!("dependent_family_{family}.ctor{ordinal}"),
                term_alias: None,
            },
        );
    }
    let plan = binding_plan(source, &bindings)?;
    if plan.imports.names.len() != named.terms.len()
        || plan.imports.constructors.len() != named.constructors.len()
    {
        return Err("dependent prepared import table mismatch".into());
    }
    let mut imports = Imports::default();
    for (i, bound) in plan.imports.names.iter().enumerate() {
        imports.terms.insert(
            ImportId(i),
            named
                .terms
                .get(&bound.alias)
                .ok_or("missing checked import")?
                .clone(),
        );
    }
    for ((id, variant), _) in &plan.imports.constructors {
        let alias = &plan
            .imports
            .names
            .get(id.0)
            .ok_or("unknown constructor import")?
            .alias;
        let ctor = named
            .constructors
            .get(&(alias.clone(), variant.clone()))
            .ok_or("missing structural constructor reference")?;
        imports
            .constructors
            .insert((*id, variant.clone()), ctor.clone());
    }
    elaborate_plan(plan, declarations, &imports)
}

/// Ordered parser declarations, including their associated proof entries.
fn elaborate(source: &[SourceDecl]) -> Result<DependentEvidence> {
    let plan = binding_plan(source, &NativeImports::default())?;
    elaborate_plan(
        plan,
        bi::declarations().map_err(kernel_error)?,
        &Imports::default(),
    )
}

fn elaborate_plan(
    plan: BindingPlan,
    mut declarations: Vec<Declaration>,
    imports: &Imports,
) -> Result<DependentEvidence> {
    let extension = plan.declarations.iter().any(uses_extension);
    if extension
        && !declarations
            .iter()
            .any(|d| matches!(d, Declaration::Inductive(f) if f.id == bi::LIST_MEM))
    {
        declarations.extend(bi::list_predicate_declarations().map_err(kernel_error)?);
    }
    // Prefix checking and contextual elaboration both consume this allowance.
    // Keep one bounded budget for the entire batch, not one per proof.
    let mut budget = Budget::new(Limits {
        steps: if extension { 100_000_000 } else { 1_000_000 },
        ..Limits::default()
    })
    .map_err(kernel_error)?;
    let mut env = check_environment(&declarations, &mut budget).map_err(kernel_error)?;
    let seeded_families: BTreeMap<_, _> = declarations
        .iter()
        .filter_map(|d| match d {
            Declaration::Inductive(f) => Some((f.id, f.clone())),
            _ => None,
        })
        .collect();
    for term in imports.terms.values() {
        env.infer_open(&[], term, &mut budget)
            .map_err(kernel_error)?;
    }
    for ctor in imports.constructors.values() {
        if !seeded_families
            .get(&ctor.family)
            .is_some_and(|f| f.constructors.iter().any(|c| c.id == ctor.constructor))
        {
            return Err("imported constructor does not identify a checked family member".into());
        }
    }
    let mut definitions: BTreeMap<_, _> = declarations
        .iter()
        .filter_map(|d| match d {
            Declaration::Definition { id, body, .. } => Some((*id, body.clone())),
            _ => None,
        })
        .collect();
    let mut globals = BTreeMap::new();
    let mut families = BTreeMap::new();
    let mut theorems = BTreeMap::new();
    let mut next = 0u32;
    let owner = [[0; 32], [1; 32]]
        .into_iter()
        .find(|owner| {
            !declarations.iter().any(|d| match d {
                Declaration::Definition { id, .. } | Declaration::Theorem { id, .. } => {
                    id.owner == *owner
                }
                Declaration::Inductive(f) => {
                    f.id.owner == *owner || f.constructors.iter().any(|c| c.id.owner == *owner)
                }
            })
        })
        .ok_or("no disjoint dependent logic declaration owner")?;
    // The kernel now owns the checked prefix. Do not retain a second export
    // buffer alongside it while elaborating the source declarations.
    drop(declarations);
    // Allocate exact identities from the bound declaration order, never from
    // the spelling of a constructor or a rendered expression.
    let mut allocate = || -> Result<GlobalId> {
        if next as usize >= MAX_DECLARATIONS {
            return Err("dependent declaration limit exceeded".into());
        }
        let id = GlobalId {
            owner,
            ordinal: next,
        };
        next = next
            .checked_add(1)
            .ok_or("too many dependent declarations")?;
        Ok(id)
    };
    for decl in &plan.declarations {
        let id = allocate()?;
        globals.insert(decl.id, id);
        if let Kind::Inductive { constructors, .. } = &decl.kind {
            if constructors.len() > MAX_CONSTRUCTORS {
                return Err("dependent constructor limit exceeded".into());
            }
            let ids = constructors
                .iter()
                .map(|_| allocate())
                .collect::<Result<Vec<_>>>()?;
            families.insert(
                decl.id,
                Family {
                    constructors: ids,
                    checked: None,
                },
            );
        }
    }
    for decl in &plan.declarations {
        let id = globals[&decl.id];
        let mut elab = Elaborator {
            env: &env,
            budget: &mut budget,
            globals: &globals,
            families: &families,
            seeded_families: &seeded_families,
            definitions: &definitions,
            imports,
            provisional: None,
            recursion: None,
        };
        let core = elab.declaration(decl, id).map_err(|e| {
            e.context(format_args!(
                "{} (source bytes {}..{})",
                decl.name, decl.span.start, decl.span.end
            ))
        })?;
        env.append(&core, &mut budget).map_err(|e| {
            let error = kernel_error(e);
            let error = if matches!(&core, Declaration::Theorem { .. }) {
                error.in_proof()
            } else {
                error
            };
            error.context(&decl.name)
        })?;
        match core {
            Declaration::Inductive(family) => {
                families.get_mut(&decl.id).unwrap().checked = Some(family)
            }
            Declaration::Theorem { .. } => {
                theorems.insert(decl.name.clone(), id);
            }
            Declaration::Definition { body, .. } => {
                definitions.insert(id, body);
            }
        }
    }
    if theorems.is_empty() {
        return Err("dependent logic requires at least one checked theorem".into());
    }
    Ok((env.into_checked_declarations(), theorems))
}

// Select the expensive optional library only from resolved source references.
fn uses_extension(decl: &BoundDeclaration) -> bool {
    fn reference(r: &Reference) -> bool {
        match r {
            Reference::Builtin(b) => {
                builtin_id(*b).is_some_and(|id| id.ordinal >= bi::LIST_MEM.ordinal)
            }
            Reference::Constructor(ConstructorRef::Builtin(f, _)) => {
                matches!(*f, "List.Pairwise" | "List.Perm" | "List.Mem")
            }
            _ => false,
        }
    }
    fn pattern(p: &BoundPattern) -> bool {
        matches!(p,BoundPattern::Constructor(ConstructorRef::Builtin(f,_),_) if matches!(*f,"List.Pairwise" | "List.Perm" | "List.Mem"))
    }
    fn term(t: &Syntax) -> bool {
        match t {
            Syntax::Name(r) => reference(r),
            Syntax::Call(h, args) => term(h) || args.iter().any(term),
            Syntax::Binary(_, a, b) | Syntax::Pair(a, b) | Syntax::Annotate(a, b) => {
                term(a) || term(b)
            }
            Syntax::Forall(b, t) | Syntax::Exists(b, t) | Syntax::Lambda(b, t) => {
                term(&b.ty) || term(t)
            }
            Syntax::Let(b, v, t) => term(&b.ty) || term(v) || term(t),
            Syntax::If(a, b, c) => term(a) || term(b) || term(c),
            Syntax::Match(t, arms) => {
                term(t) || arms.iter().any(|a| pattern(&a.pattern) || term(&a.body))
            }
            _ => false,
        }
    }
    fn proof(p: &Proof) -> bool {
        match p {
            Proof::Exact(t) => term(t),
            Proof::Witness(t, p) | Proof::Rewrite(t, p) | Proof::Change(t, p) => {
                term(t) || proof(p)
            }
            Proof::Intro(_, p) | Proof::Left(p) | Proof::Right(p) => proof(p),
            Proof::Unfold(r, p) => reference(r) || proof(p),
            Proof::Split(a, b) => proof(a) || proof(b),
            Proof::Cases(_, arms) | Proof::Induction(_, arms) => {
                arms.iter().any(|a| pattern(&a.pattern) || proof(&a.body))
            }
            Proof::Branch {
                condition,
                positive,
                negative,
            } => term(condition) || proof(&positive.1) || proof(&negative.1),
            _ => false,
        }
    }
    decl.params.iter().any(|b| term(&b.ty))
        || match &decl.kind {
            Kind::ClosedStringTheorem { .. } => false,
            Kind::Definition { result, body } => term(result) || term(body),
            Kind::Theorem {
                proposition,
                proof: p,
                ..
            } => term(proposition) || proof(p),
            Kind::Inductive { kind, constructors } => {
                kind.as_ref().is_some_and(term)
                    || constructors.iter().any(|c| {
                        c.fields.iter().any(|b| term(&b.ty)) || c.result.as_ref().is_some_and(term)
                    })
            }
        }
}

fn kernel_error(error: CheckError) -> ElaborationError {
    fn type_mismatch(error: &CheckError) -> bool {
        match error {
            CheckError::TypeMismatch => true,
            CheckError::InDeclaration(_, cause) => type_mismatch(cause),
            _ => false,
        }
    }
    let reason = format!("dependent kernel: {error:?}");
    if type_mismatch(&error) {
        ElaborationError::failed_judgment(reason)
    } else {
        reason.into()
    }
}
fn expr(node: Node) -> Result<Expr> {
    Expr::new(node).map_err(kernel_error)
}
fn local(index: usize) -> Result<Expr> {
    expr(Node::Local(
        u32::try_from(index).map_err(|_| "local index overflow")?,
    ))
}
fn global(id: GlobalId) -> Result<Expr> {
    expr(Node::Global(id))
}
fn app(fun: Expr, arg: Expr) -> Result<Expr> {
    expr(Node::App(fun, arg))
}
fn apps(mut fun: Expr, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    for arg in args {
        fun = app(fun, arg)?;
    }
    Ok(fun)
}
fn close(domains: &[Expr], mut body: Expr, lambda: bool) -> Result<Expr> {
    for domain in domains.iter().rev() {
        body = expr(if lambda {
            Node::Lam(domain.clone(), body)
        } else {
            Node::Pi(domain.clone(), body)
        })?;
    }
    Ok(body)
}
fn spine(mut term: &Expr) -> (&Expr, Vec<Expr>) {
    let mut args = Vec::new();
    while let Node::App(fun, arg) = term.node() {
        args.push(arg.clone());
        term = fun;
    }
    args.reverse();
    (term, args)
}

fn builtin_id(b: Builtin) -> Option<GlobalId> {
    Some(match b {
        Builtin::Unit => bi::UNIT,
        Builtin::Empty => bi::EMPTY,
        Builtin::List => bi::LIST,
        Builtin::Prod => bi::PROD,
        Builtin::Sigma => bi::SIGMA,
        Builtin::Subtype => bi::SUBTYPE,
        Builtin::True => bi::TRUE,
        Builtin::False => bi::FALSE,
        Builtin::And => bi::AND,
        Builtin::Or => bi::OR,
        Builtin::Not => bi::NOT,
        Builtin::EqSymm => bi::EQ_SYMM,
        Builtin::EqTrans => bi::EQ_TRANS,
        Builtin::Congr => bi::CONGR,
        Builtin::ListAppend => bi::LIST_APPEND,
        Builtin::ListLength => bi::LIST_LENGTH,
        Builtin::ProdFst => bi::PROD_FST,
        Builtin::ProdSnd => bi::PROD_SND,
        Builtin::SigmaFst => bi::SIGMA_FST,
        Builtin::SigmaSnd => bi::SIGMA_SND,
        Builtin::SubtypeVal => bi::SUBTYPE_VAL,
        Builtin::SubtypeProperty => bi::SUBTYPE_PROPERTY,
        Builtin::AndLeft => bi::AND_LEFT,
        Builtin::AndRight => bi::AND_RIGHT,
        Builtin::FalseElim => bi::FALSE_ELIM,
        Builtin::EmptyElim => bi::EMPTY_ELIM,
        Builtin::ListMem => bi::LIST_MEM,
        Builtin::ListPairwise => bi::LIST_PAIRWISE,
        Builtin::ListPerm => bi::LIST_PERM,
        Builtin::ListPermRefl => bi::LIST_PERM_REFL,
        Builtin::ListEqOrMemOfMemCons => bi::LIST_EQ_OR_MEM_OF_MEM_CONS,
        Builtin::ListPairwiseOfCons => bi::LIST_PAIRWISE_OF_CONS,
        Builtin::ListRelOfPairwiseCons => bi::LIST_REL_OF_PAIRWISE_CONS,
        Builtin::ListPermMemIff => bi::LIST_PERM_MEM_IFF,
        Builtin::IffMp => bi::IFF_MP,
        Builtin::IffMpr => bi::IFF_MPR,
        Builtin::Mt => bi::MT,
        Builtin::IteEqLeft => bi::ITE_EQ_LEFT,
        Builtin::IteEqRight => bi::ITE_EQ_RIGHT,
        Builtin::IntLeTrans => bi::INT_LE_TRANS,
        Builtin::IntLeOfNotLe => bi::INT_LE_OF_NOT_LE,
        Builtin::BitVecSleIffToIntLe => bi::BITVEC_SLE_IFF_TO_INT_LE,
        _ => return None,
    })
}
fn builtin_term(b: Builtin) -> Result<Expr> {
    match b {
        Builtin::Type => expr(Node::Sort(1)),
        Builtin::Prop => expr(Node::Sort(0)),
        Builtin::Nat => expr(Node::Nat),
        Builtin::Bool => expr(Node::Bool),
        Builtin::Int => expr(Node::Int),
        _ => global(builtin_id(b).ok_or_else(|| format!("unsupported dependent builtin {b:?}"))?),
    }
}
fn builtin_constructor(family: &str, tag: &str) -> Result<(GlobalId, GlobalId)> {
    Ok(match (family, tag) {
        ("List.Pairwise", "nil") => (bi::LIST_PAIRWISE, bi::LIST_PAIRWISE_NIL),
        ("List.Pairwise", "cons") => (bi::LIST_PAIRWISE, bi::LIST_PAIRWISE_CONS),
        ("List.Perm", "cons") => (bi::LIST_PERM, bi::LIST_PERM_CONS),
        ("List.Perm", "swap") => (bi::LIST_PERM, bi::LIST_PERM_SWAP),
        ("List.Perm", "trans") => (bi::LIST_PERM, bi::LIST_PERM_TRANS),
        ("List", "nil") => (bi::LIST, bi::LIST_NIL),
        ("List", "cons") => (bi::LIST, bi::LIST_CONS),
        ("Prod", "mk") => (bi::PROD, bi::PROD_MK),
        ("Sigma", "mk") => (bi::SIGMA, bi::SIGMA_MK),
        ("Subtype", "mk") => (bi::SUBTYPE, bi::SUBTYPE_MK),
        ("Unit", "unit") => (bi::UNIT, bi::UNIT_INTRO),
        ("True", "intro") => (bi::TRUE, bi::TRUE_INTRO),
        ("And", "intro") => (bi::AND, bi::AND_INTRO),
        ("Or", "inl") => (bi::OR, bi::OR_INL),
        ("Or", "inr") => (bi::OR, bi::OR_INR),
        ("Exists", "intro") => (bi::EXISTS, bi::EXISTS_INTRO),
        _ => return Err(format!("unsupported dependent constructor {family}.{tag}").into()),
    })
}

/// Scope-aware traversal of explicit syntax. The visitor may replace a whole
/// subtree; otherwise every child is processed with its exact binder depth.
fn map_scoped(
    term: &Expr,
    cutoff: u32,
    visit: &mut impl FnMut(&Expr, u32) -> Result<Option<Expr>>,
) -> Result<Expr> {
    if let Some(value) = visit(term, cutoff)? {
        return Ok(value);
    }
    use Node::*;
    let mut w = |e: &Expr, depth| map_scoped(e, depth, visit);
    expr(match term.node() {
        Pi(a, b) => Pi(w(a, cutoff)?, w(b, cutoff + 1)?),
        Lam(a, b) => Lam(w(a, cutoff)?, w(b, cutoff + 1)?),
        App(a, b) => App(w(a, cutoff)?, w(b, cutoff)?),
        Let(a, b, c) => Let(w(a, cutoff)?, w(b, cutoff)?, w(c, cutoff + 1)?),
        Eq(a, b, c) => Eq(w(a, cutoff)?, w(b, cutoff)?, w(c, cutoff)?),
        Refl(a, b) => Refl(w(a, cutoff)?, w(b, cutoff)?),
        Transport(a, b, c, d, e, f) => Transport(
            w(a, cutoff)?,
            w(b, cutoff)?,
            w(c, cutoff)?,
            w(d, cutoff)?,
            w(e, cutoff)?,
            w(f, cutoff)?,
        ),
        Prim(op, args) => Prim(
            *op,
            args.iter().map(|e| w(e, cutoff)).collect::<Result<_>>()?,
        ),
        BoolEliminate {
            motive_sort,
            motive,
            subject,
            on_false,
            on_true,
        } => BoolEliminate {
            motive_sort: *motive_sort,
            motive: w(motive, cutoff)?,
            subject: w(subject, cutoff)?,
            on_false: w(on_false, cutoff)?,
            on_true: w(on_true, cutoff)?,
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
            motive: w(motive, cutoff)?,
            subject: w(subject, cutoff)?,
            zero: w(zero, cutoff)?,
            succ: w(succ, cutoff)?,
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
            motive: w(motive, cutoff)?,
            subject: w(subject, cutoff)?,
            branches: branches
                .iter()
                .map(|e| w(e, cutoff))
                .collect::<Result<_>>()?,
        },
        leaf => leaf.clone(),
    })
}

/// Syntactic matching for common rewrite operands, without equating distinct
/// locals under intervening binders. Other forms deliberately do not match.
fn rewrite_match(candidate: &Expr, pattern: &Expr, shift: u32) -> bool {
    rewrite_match_bound(candidate, pattern, shift, 0)
}
fn rewrite_match_bound(candidate: &Expr, pattern: &Expr, shift: u32, depth: u32) -> bool {
    use Node::*;
    match (candidate.node(), pattern.node()) {
        (Local(a), Local(b)) => {
            if *b < depth {
                *a == *b
            } else {
                b.checked_add(shift) == Some(*a)
            }
        }
        (Global(a), Global(b)) => a == b,
        (NatLit(a), NatLit(b)) => a == b,
        (BoolLit(a), BoolLit(b)) => a == b,
        (IntLit(a), IntLit(b)) => a == b,
        (App(a, b), App(c, d)) => {
            rewrite_match_bound(a, c, shift, depth) && rewrite_match_bound(b, d, shift, depth)
        }
        (Prim(a, xs), Prim(b, ys)) => {
            a == b
                && xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|(x, y)| rewrite_match_bound(x, y, shift, depth))
        }
        (Lam(a, b), Lam(c, d)) | (Pi(a, b), Pi(c, d)) => {
            rewrite_match_bound(a, c, shift, depth) && rewrite_match_bound(b, d, shift, depth + 1)
        }
        (
            BoolEliminate {
                motive_sort: a,
                motive: b,
                subject: c,
                on_false: d,
                on_true: e,
            },
            BoolEliminate {
                motive_sort: f,
                motive: g,
                subject: h,
                on_false: i,
                on_true: j,
            },
        ) => {
            a == f
                && rewrite_match_bound(b, g, shift, depth)
                && rewrite_match_bound(c, h, shift, depth)
                && rewrite_match_bound(d, i, shift, depth)
                && rewrite_match_bound(e, j, shift, depth)
        }
        (
            Eliminate {
                family: a,
                kind: b,
                motive_sort: c,
                motive: d,
                subject: e,
                branches: f,
            },
            Eliminate {
                family: g,
                kind: h,
                motive_sort: i,
                motive: j,
                subject: k,
                branches: l,
            },
        ) => {
            a == g
                && b == h
                && c == i
                && rewrite_match_bound(d, j, shift, depth)
                && rewrite_match_bound(e, k, shift, depth)
                && f.len() == l.len()
                && f.iter()
                    .zip(l)
                    .all(|(x, y)| rewrite_match_bound(x, y, shift, depth))
        }
        (Eq(a, b, c), Eq(d, e, f)) => {
            rewrite_match_bound(a, d, shift, depth)
                && rewrite_match_bound(b, e, shift, depth)
                && rewrite_match_bound(c, f, shift, depth)
        }
        (Nat, Nat) | (Bool, Bool) | (Int, Int) => true,
        (Sort(a), Sort(b)) => a == b,
        _ => false,
    }
}

/// Capture-avoiding weakening, optionally abstracting one ambient local into
/// the newly introduced binder. All other free locals are shifted by `by`.
fn weaken(term: &Expr, by: u32, abstract_local: Option<u32>, cutoff: u32) -> Result<Expr> {
    map_scoped(term, cutoff, &mut |value, depth| match value.node() {
        Node::Local(i) if *i >= depth => Ok(Some(expr(Node::Local(
            if abstract_local == Some(*i - depth) {
                depth
            } else {
                i.checked_add(by).ok_or("local index overflow")?
            },
        ))?)),
        _ => Ok(None),
    })
}

fn implicit_fields(family: &InductiveFamily, ctor: &Constructor) -> usize {
    if family.indices.is_empty() {
        0
    } else {
        ctor.fields
            .iter()
            .take_while(|ty| matches!(ty.node(), Node::Nat))
            .count()
    }
}

fn instantiate_slots(template: &Expr, slots: &[Option<Expr>]) -> Result<Option<Expr>> {
    let mut resolved = true;
    let value = map_scoped(template, 0, &mut |e, depth| {
        if let Node::Local(i) = e.node() {
            if *i >= depth {
                let index = slots
                    .len()
                    .checked_sub((*i - depth) as usize + 1)
                    .ok_or("constructor signature local out of scope")?;
                return match &slots[index] {
                    Some(v) => Ok(Some(weaken(v, depth, None, 0)?)),
                    None => {
                        resolved = false;
                        Ok(None)
                    }
                };
            }
        }
        Ok(None)
    })?;
    Ok(resolved.then_some(value))
}

#[derive(Clone, Default)]
struct Context {
    domains: Vec<Expr>,
    names: Vec<Option<LocalId>>,
    refinements: BTreeMap<LocalId, (usize, Expr)>,
}
impl Context {
    fn push(&mut self, name: Option<LocalId>, domain: Expr) -> Result<()> {
        if self.domains.len() >= MAX_TELESCOPE {
            return Err("dependent telescope limit exceeded".into());
        }
        self.domains.push(domain);
        self.names.push(name);
        Ok(())
    }
    fn lookup(&self, id: LocalId) -> Result<Expr> {
        if let Some((depth, value)) = self.refinements.get(&id) {
            return weaken(value, (self.domains.len() - depth) as u32, None, 0);
        }
        local(
            self.names
                .iter()
                .rev()
                .position(|name| *name == Some(id))
                .ok_or("unbound dependent local")?,
        )
    }
}
struct Family {
    constructors: Vec<GlobalId>,
    checked: Option<InductiveFamily>,
}
/// The restricted recursive definition syntax is a top-level case on the
/// final argument. An exact self application on a direct recursive field is
/// translated to that field's kernel-generated induction result.
struct Recursion {
    function: DeclId,
    fixed: Vec<LocalId>,
    results: BTreeMap<LocalId, usize>,
}
struct Elaborator<'a> {
    env: &'a CheckedEnv,
    budget: &'a mut Budget,
    globals: &'a BTreeMap<DeclId, GlobalId>,
    families: &'a BTreeMap<DeclId, Family>,
    seeded_families: &'a BTreeMap<GlobalId, InductiveFamily>,
    definitions: &'a BTreeMap<GlobalId, Expr>,
    imports: &'a Imports,
    provisional: Option<DeclId>,
    recursion: Option<Recursion>,
}
impl Elaborator<'_> {
    fn infer(&mut self, ctx: &Context, value: &Expr) -> Result<Expr> {
        self.env
            .infer_open(&ctx.domains, value, self.budget)
            .map_err(kernel_error)
    }
    fn check(&mut self, ctx: &Context, value: &Expr, expected: &Expr) -> Result<()> {
        let actual = self.infer(ctx, value)?;
        if !self
            .env
            .convertible_open(&ctx.domains, &actual, expected, self.budget)
            .map_err(kernel_error)?
        {
            return Err(ElaborationError::failed_judgment("dependent type mismatch"));
        }
        Ok(())
    }
    fn normalize(&mut self, ctx: &Context, value: &Expr) -> Result<Expr> {
        self.env
            .normalize_open(&ctx.domains, value, self.budget)
            .map_err(kernel_error)
    }
    fn type_head(&mut self, ctx: &Context, ty: &Expr) -> Result<Expr> {
        if matches!(
            ty.node(),
            Node::Int | Node::Nat | Node::Bool | Node::Sort(_)
        ) {
            Ok(ty.clone())
        } else {
            self.env
                .whnf_open(&ctx.domains, ty, self.budget)
                .map_err(kernel_error)
        }
    }
    fn sort(&mut self, ctx: &Context, ty: &Expr) -> Result<u8> {
        let inferred = self.infer(ctx, ty)?;
        let inferred = if matches!(inferred.node(), Node::Sort(_)) {
            inferred
        } else {
            self.env
                .whnf_open(&ctx.domains, &inferred, self.budget)
                .map_err(kernel_error)?
        };
        let Node::Sort(level) = inferred.node() else {
            return Err("expected a dependent type or proposition".into());
        };
        Ok(*level)
    }
    fn pi(&mut self, ctx: &Context, ty: &Expr) -> Result<(Expr, Expr)> {
        let normalized;
        let head = if matches!(ty.node(), Node::Pi(..)) {
            ty
        } else {
            normalized = self
                .env
                .whnf_open(&ctx.domains, ty, self.budget)
                .map_err(kernel_error)?;
            &normalized
        };
        match head.node() {
            Node::Pi(a, b) => Ok((a.clone(), b.clone())),
            _ => Err("expected a dependent function type".into()),
        }
    }
    fn eq(&mut self, ctx: &Context, goal: &Expr) -> Result<(Expr, Expr, Expr)> {
        let normalized;
        let head = if matches!(goal.node(), Node::Eq(..)) {
            goal
        } else {
            normalized = self
                .env
                .whnf_open(&ctx.domains, goal, self.budget)
                .map_err(kernel_error)?;
            &normalized
        };
        match head.node() {
            Node::Eq(a, b, c) => Ok((a.clone(), b.clone(), c.clone())),
            _ => Err(ElaborationError::failed_judgment(
                "expected a dependent equality",
            )),
        }
    }
    fn binders(&mut self, ctx: &mut Context, binders: &[Binder]) -> Result<()> {
        for binder in binders {
            let domain = self.term(ctx, &binder.ty, None)?;
            ctx.push(Some(binder.id), domain)?;
        }
        Ok(())
    }
    fn declaration(&mut self, decl: &BoundDeclaration, id: GlobalId) -> Result<Declaration> {
        let mut ctx = Context::default();
        self.binders(&mut ctx, &decl.params)?;
        match &decl.kind {
            Kind::Inductive { kind, constructors } => {
                let (indices, sort) = match kind {
                    None => (vec![], 1),
                    Some(kind) => match self.term(&ctx, kind, None)?.node() {
                        Node::Sort(level) => (vec![], *level),
                        Node::Pi(domain, codomain) if matches!(domain.node(), Node::Nat) => {
                            match codomain.node() {
                                Node::Sort(level @ (0 | 1)) => (vec![domain.clone()], *level),
                                _ => {
                                    return Err(
                                        "indexed families require Nat -> Type or Nat -> Prop"
                                            .into(),
                                    )
                                }
                            }
                        }
                        _ => return Err(
                            "only unindexed or single Nat-indexed inductive families are supported"
                                .into(),
                        ),
                    },
                };
                let ids = self.families[&decl.id].constructors.clone();
                // The family is not yet registered in the checked environment.
                // Give constructor elaboration an outermost local with the
                // closed family signature instead. Existing parameter domains
                // keep their relative indices; later fields can be checked in
                // a telescope containing recursive fields.
                let mut signature = ctx.domains.clone();
                signature.extend(indices.iter().cloned());
                let arity = close(&signature, expr(Node::Sort(sort))?, false)?;
                self.sort(&Context::default(), &arity)?;
                let mut constructor_ctx = ctx.clone();
                constructor_ctx.domains.insert(0, arity);
                constructor_ctx.names.insert(0, None);
                self.provisional = Some(decl.id);
                let mut core = Vec::new();
                for (ctor, id_ctor) in constructors.iter().zip(ids) {
                    let mut fields = constructor_ctx.clone();
                    self.binders(&mut fields, &ctor.fields)?;
                    let result = match &ctor.result {
                        Some(result) => self.term(&fields, result, None)?,
                        None if !indices.is_empty() => {
                            return Err(
                                "indexed constructors require explicit result indices".into()
                            );
                        }
                        None => apps(
                            local(fields.domains.len() - 1)?,
                            (0..ctx.domains.len())
                                .map(|i| local(fields.domains.len() - i - 2))
                                .collect::<Result<Vec<_>>>()?,
                        )?,
                    };
                    // Discharge the temporary outer local into untrusted
                    // declaration syntax. The kernel will independently check
                    // the actual family, including positivity and uniformity.
                    let family = global(id)?;
                    let field_start = constructor_ctx.domains.len();
                    core.push(Constructor {
                        id: id_ctor,
                        fields: fields.domains[field_start..]
                            .iter()
                            .enumerate()
                            .map(|(i, field)| {
                                substitute(
                                    field,
                                    &family,
                                    (field_start + i - 1) as u32,
                                    self.budget,
                                )
                                .map_err(kernel_error)
                            })
                            .collect::<Result<Vec<_>>>()?,
                        result: substitute(
                            &result,
                            &family,
                            (fields.domains.len() - 1) as u32,
                            self.budget,
                        )
                        .map_err(kernel_error)?,
                    });
                }
                self.provisional = None;
                Ok(Declaration::Inductive(InductiveFamily {
                    id,
                    parameters: ctx.domains,
                    indices,
                    sort,
                    constructors: core,
                }))
            }
            Kind::Definition { result, body } => {
                let ty = self.term(&ctx, result, None)?;
                self.sort(&ctx, &ty)?;
                let value = if let Syntax::Match(subject, arms) = body {
                    // Only the final parameter can be the structurally recursive subject.
                    if let (Some(last), Syntax::Name(Reference::Local(subject_id))) =
                        (decl.params.last(), subject.as_ref())
                    {
                        if last.id == *subject_id {
                            self.recursion = Some(Recursion {
                                function: decl.id,
                                fixed: decl.params[..decl.params.len() - 1]
                                    .iter()
                                    .map(|p| p.id)
                                    .collect(),
                                results: BTreeMap::new(),
                            });
                            self.eliminate(
                                &ctx,
                                *subject_id,
                                &ty,
                                arms,
                                Elimination::Induction,
                                |this, branch, body, goal| this.term(branch, body, Some(goal)),
                            )?
                        } else {
                            return Err(
                                "definition case must scrutinize its final parameter".into()
                            );
                        }
                    } else {
                        return Err("definition case requires a local subject".into());
                    }
                } else {
                    self.term(&ctx, body, Some(&ty))?
                };
                self.recursion = None;
                Ok(Declaration::Definition {
                    id,
                    ty: close(&ctx.domains, ty, false)?,
                    body: close(&ctx.domains, value, true)?,
                })
            }
            Kind::ClosedStringTheorem { .. } => {
                Err("closed String equality is not admitted to the dependent kernel".into())
            }
            Kind::Theorem {
                proposition, proof, ..
            } => {
                let goal = self.term(&ctx, proposition, None)?;
                if self.sort(&ctx, &goal)? != 0 {
                    return Err("theorem goal must be Prop".into());
                }
                let evidence = self
                    .proof(&ctx, proof, &goal)
                    .map_err(ElaborationError::in_proof)?;
                Ok(Declaration::Theorem {
                    id,
                    proposition: close(&ctx.domains, goal, false)?,
                    evidence: close(&ctx.domains, evidence, true)?,
                })
            }
        }
    }
    fn term(&mut self, ctx: &Context, syntax: &Syntax, expected: Option<&Expr>) -> Result<Expr> {
        let value = match syntax {
            Syntax::Name(Reference::Local(id)) => ctx.lookup(*id)?,
            Syntax::Name(Reference::Decl(id)) if self.provisional == Some(*id) => {
                local(ctx.domains.len() - 1)?
            }
            Syntax::Name(Reference::Decl(id)) => global(self.globals[id])?,
            Syntax::Name(Reference::Import(id)) => self
                .imports
                .terms
                .get(id)
                .ok_or("unknown dependent import")?
                .clone(),
            Syntax::Name(Reference::Builtin(builtin @ Builtin::BitVecSleIffToIntLe)) => {
                self.builtin_call(ctx, *builtin, &[], expected)?
            }
            Syntax::Name(Reference::Builtin(builtin)) => builtin_term(*builtin)?,
            Syntax::Name(Reference::Constructor(reference)) => {
                self.constructor_ref(ctx, reference, &[], expected)?
            }
            Syntax::Nat(n) => {
                let as_int = match expected {
                    Some(ty) => matches!(self.type_head(ctx, ty)?.node(), Node::Int),
                    None => false,
                };
                if as_int {
                    expr(Node::IntLit(*n))?
                } else {
                    expr(Node::NatLit(*n))?
                }
            }
            Syntax::Bool(b) => expr(Node::BoolLit(*b))?,
            Syntax::Call(head, args) => match head.as_ref() {
                Syntax::Name(Reference::Constructor(reference)) => {
                    self.constructor_ref(ctx, reference, args, expected)?
                }
                Syntax::Name(Reference::Builtin(builtin)) => {
                    self.builtin_call(ctx, *builtin, args, expected)?
                }
                Syntax::Name(Reference::Decl(id))
                    if self.recursion.as_ref().is_some_and(|r| r.function == *id) =>
                {
                    let recursion = self.recursion.as_ref().unwrap();
                    if args.len() != recursion.fixed.len() + 1 || !args.iter().zip(&recursion.fixed).all(|(arg, fixed)| matches!(arg, Syntax::Name(Reference::Local(id)) if id == fixed)) {
                            return Err("recursive call must preserve every fixed parameter".into());
                        }
                    let Some(Syntax::Name(Reference::Local(field))) = args.last() else {
                        return Err("recursive call must use a direct recursive field".into());
                    };
                    let slot = *recursion
                        .results
                        .get(field)
                        .ok_or("recursive call must use a direct recursive field")?;
                    local(
                        ctx.domains
                            .len()
                            .checked_sub(slot + 1)
                            .ok_or("invalid recursive result scope")?,
                    )?
                }
                _ => {
                    let fun = self.term(ctx, head, None)?;
                    self.apply(ctx, fun, args)?
                }
            },
            Syntax::Binary(op @ (Binary::Add | Binary::Sub | Binary::Mul), left, right) => {
                let (carrier, a, b) = self.contextual_pair(ctx, left, right, expected)?;
                let carrier = self.type_head(ctx, &carrier)?;
                match (carrier.node(), op) {
                    // Keep the checked recursor for symbolic mathematical addition:
                    // n + zero reduces definitionally even for a symbolic n.
                    // Closed numeral addition uses the bounded kernel primitive.
                    (Node::Nat, Binary::Add)
                        if !matches!((a.node(), b.node()), (Node::NatLit(_), Node::NatLit(_))) =>
                    {
                        expr(Node::NatEliminate {
                            kind: Elimination::Induction,
                            motive_sort: 1,
                            motive: expr(Node::Lam(carrier.clone(), carrier.clone()))?,
                            subject: b,
                            zero: a,
                            succ: expr(Node::Lam(
                                carrier.clone(),
                                expr(Node::Lam(
                                    carrier,
                                    expr(Node::Prim(Primitive::NatSucc, vec![local(0)?]))?,
                                ))?,
                            ))?,
                        })?
                    }
                    (ty, op) => {
                        let primitive = match (ty, op) {
                            (Node::Int, Binary::Add) => Primitive::IntAdd,
                            (Node::Int, Binary::Sub) => Primitive::IntSub,
                            (Node::Int, Binary::Mul) => Primitive::IntMul,
                            (Node::Nat, Binary::Add) => Primitive::NatAdd,
                            (Node::Nat, Binary::Sub) => Primitive::NatSub,
                            (Node::Nat, Binary::Mul) => Primitive::NatMul,
                            _ => {
                                return Err(ElaborationError::failed_judgment(
                                    "arithmetic requires Int or Nat operands",
                                ))
                            }
                        };
                        expr(Node::Prim(primitive, vec![a, b]))?
                    }
                }
            }
            Syntax::Binary(
                op @ (Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge),
                left,
                right,
            ) => {
                let (carrier, mut a, mut b) = self.contextual_pair(ctx, left, right, None)?;
                let carrier = self.type_head(ctx, &carrier)?;
                if matches!(op, Binary::Gt | Binary::Ge) {
                    std::mem::swap(&mut a, &mut b);
                }
                let strict = matches!(op, Binary::Lt | Binary::Gt);
                let comparison = match carrier.node() {
                    Node::Int => expr(Node::Prim(
                        if strict {
                            Primitive::IntLt
                        } else {
                            Primitive::IntLe
                        },
                        vec![a, b],
                    ))?,
                    Node::Nat => expr(Node::Prim(
                        if strict {
                            Primitive::NatLt
                        } else {
                            Primitive::NatLe
                        },
                        vec![a, b],
                    ))?,
                    Node::Bool => {
                        // Bool is ordered false before true, as in the reference.
                        let not_a = expr(Node::Prim(Primitive::BoolNot, vec![a]))?;
                        expr(Node::Prim(
                            if strict {
                                Primitive::BoolAnd
                            } else {
                                Primitive::BoolOr
                            },
                            vec![not_a, b],
                        ))?
                    }
                    _ => {
                        return Err(ElaborationError::failed_judgment(
                            "ordering requires Int, Nat or Bool operands",
                        ))
                    }
                };
                let as_bool = match expected {
                    Some(ty) => matches!(self.type_head(ctx, ty)?.node(), Node::Bool),
                    None => false,
                };
                if as_bool {
                    comparison
                } else {
                    expr(Node::Eq(
                        expr(Node::Bool)?,
                        comparison,
                        expr(Node::BoolLit(true))?,
                    ))?
                }
            }
            Syntax::Binary(Binary::Eq, left, right) => self.equality(ctx, left, right)?,
            Syntax::Binary(op @ (Binary::And | Binary::Or), left, right) => {
                let prop = expr(Node::Sort(0))?;
                let left = self.term(ctx, left, Some(&prop))?;
                let right = self.term(ctx, right, Some(&prop))?;
                apps(
                    global(if matches!(op, Binary::And) {
                        bi::AND
                    } else {
                        bi::OR
                    })?,
                    [left, right],
                )?
            }
            Syntax::Binary(Binary::Ne, left, right) => {
                app(global(bi::NOT)?, self.equality(ctx, left, right)?)?
            }
            Syntax::Exists(binder, body) => {
                let domain = self.term(ctx, &binder.ty, Some(&expr(Node::Sort(1))?))?;
                let mut inner = ctx.clone();
                inner.push(Some(binder.id), domain.clone())?;
                let body = self.term(&inner, body, Some(&expr(Node::Sort(0))?))?;
                let predicate = expr(Node::Lam(domain.clone(), body))?;
                apps(global(bi::EXISTS)?, [domain, predicate])?
            }
            Syntax::If(condition, yes, no) => {
                let p = self.term(ctx, condition, Some(&expr(Node::Bool)?))?;
                let (carrier, on_true, on_false) = self.contextual_pair(ctx, yes, no, expected)?;
                let motive_sort = self.sort(ctx, &carrier)?;
                expr(Node::BoolEliminate {
                    motive_sort,
                    motive: expr(Node::Lam(expr(Node::Bool)?, weaken(&carrier, 1, None, 0)?))?,
                    subject: p,
                    on_true,
                    on_false,
                })?
            }
            Syntax::Pair(left, right) => {
                let carrier =
                    expected.ok_or("pair requires an expected Prod, Sigma or Subtype type")?;
                let (id, _) = self.family_head(ctx, carrier)?;
                let tag = match id {
                    bi::PROD => ("Prod", "mk"),
                    bi::SIGMA => ("Sigma", "mk"),
                    bi::SUBTYPE => ("Subtype", "mk"),
                    _ => return Err("pair requires Prod, Sigma or Subtype".into()),
                };
                let (_, params) = self.family_head(ctx, carrier)?;
                let (_, ctor) = builtin_constructor(tag.0, tag.1)?;
                let fun = apps(global(ctor)?, params)?;
                let ty = self.infer(ctx, &fun)?;
                let (domain, _) = self.pi(ctx, &ty)?;
                let fun = app(fun, self.term(ctx, left, Some(&domain))?)?;
                let ty = self.infer(ctx, &fun)?;
                let (domain, _) = self.pi(ctx, &ty)?;
                app(fun, self.term(ctx, right, Some(&domain))?)?
            }
            Syntax::Binary(Binary::Arrow | Binary::Implies, left, right) => {
                let domain = self.term(ctx, left, None)?;
                let mut inner = ctx.clone();
                inner.push(None, domain.clone())?;
                let codomain = self.term(&inner, right, None)?;
                expr(Node::Pi(domain, codomain))?
            }
            Syntax::Forall(binder, body) | Syntax::Lambda(binder, body) => {
                let domain = self.term(ctx, &binder.ty, None)?;
                let lambda = matches!(syntax, Syntax::Lambda(..));
                let codomain = if lambda {
                    expected
                        .map(|ty| self.pi(ctx, ty).map(|(_, b)| b))
                        .transpose()?
                } else {
                    None
                };
                let mut inner = ctx.clone();
                inner.push(Some(binder.id), domain.clone())?;
                let body = self.term(&inner, body, codomain.as_ref())?;
                expr(if lambda {
                    Node::Lam(domain, body)
                } else {
                    Node::Pi(domain, body)
                })?
            }
            Syntax::Annotate(value, ty) => {
                let ty = self.term(ctx, ty, None)?;
                self.term(ctx, value, Some(&ty))?
            }
            Syntax::Let(binder, value, body) => {
                let domain = self.term(ctx, &binder.ty, None)?;
                let value = self.term(ctx, value, Some(&domain))?;
                let mut inner = ctx.clone();
                inner.push(Some(binder.id), domain.clone())?;
                let expected = expected.map(|ty| weaken(ty, 1, None, 0)).transpose()?;
                let body = self.term(&inner, body, expected.as_ref())?;
                expr(Node::Let(domain, value, body))?
            }
            _ => return Err("unsupported dependent term".into()),
        };
        if let Some(expected) = expected {
            self.check(ctx, &value, expected)?;
        }
        Ok(value)
    }
    fn apply(&mut self, ctx: &Context, mut fun: Expr, args: &[Syntax]) -> Result<Expr> {
        for arg in args {
            let ty = self.infer(ctx, &fun)?;
            let (domain, _) = self.pi(ctx, &ty)?;
            let arg = self.term(ctx, arg, Some(&domain))?;
            fun = app(fun, arg)?;
        }
        Ok(fun)
    }
    // Match rigid telescope syntax against a checked type. A slot under local
    // binders may only capture an ambient expression (never the bound variable).
    // This is a heuristic for finding explicit terms, not a conversion rule.
    fn learn(pattern: &Expr, actual: &Expr, slots: &mut [Option<Expr>], depth: u32) -> Result<()> {
        use Node::*;
        match pattern.node() {
            Local(i) if *i >= depth => {
                let slot = slots
                    .len()
                    .checked_sub((*i - depth) as usize + 1)
                    .ok_or("invalid inference slot")?;
                if slots[slot].is_none() {
                    let mut escapes = false;
                    let value = map_scoped(actual, 0, &mut |e, d| {
                        if let Local(i) = e.node() {
                            if *i >= d {
                                if *i - d < depth {
                                    escapes = true;
                                    return Ok(None);
                                }
                                return Ok(Some(local((*i - depth) as usize)?));
                            }
                        }
                        Ok(None)
                    })?;
                    if !escapes {
                        slots[slot] = Some(value);
                    }
                }
            }
            App(f, x) => {
                if let App(g, y) = actual.node() {
                    Self::learn(f, g, slots, depth)?;
                    Self::learn(x, y, slots, depth)?;
                }
            }
            Eq(a, b, c) => {
                if let Eq(x, y, z) = actual.node() {
                    Self::learn(a, x, slots, depth)?;
                    Self::learn(b, y, slots, depth)?;
                    Self::learn(c, z, slots, depth)?;
                }
            }
            Prim(op, args) => {
                if let Prim(other, values) = actual.node() {
                    if op == other && args.len() == values.len() {
                        for (a, b) in args.iter().zip(values) {
                            Self::learn(a, b, slots, depth)?;
                        }
                    }
                }
            }
            Pi(a, b) => {
                if let Pi(x, y) = actual.node() {
                    Self::learn(a, x, slots, depth)?;
                    Self::learn(b, y, slots, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn learn_type(
        &mut self,
        ctx: &Context,
        pattern: &Expr,
        actual: &Expr,
        slots: &mut [Option<Expr>],
    ) -> Result<()> {
        // Prefer the original rigid family spelling; normalize definitions
        // such as ordered only when the heads do not already agree.
        let (ph, _) = spine(pattern);
        let (ah, _) = spine(actual);
        let actual = if matches!((ph.node(),ah.node()),(Node::Global(a),Node::Global(b)) if a==b)
            || matches!(
                (pattern.node(), actual.node()),
                (Node::Pi(..), Node::Pi(..)) | (Node::Eq(..), Node::Eq(..))
            )
            || matches!(pattern.node(), Node::Local(_))
        {
            actual.clone()
        } else {
            self.normalize(ctx, actual)?
        };
        Self::learn(pattern, &actual, slots, 0)
    }

    fn inferred_call(
        &mut self,
        ctx: &Context,
        id: GlobalId,
        hidden: &[usize],
        args: &[Syntax],
        expected: Option<&Expr>,
    ) -> Result<Expr> {
        let sig = self.infer(ctx, &global(id)?)?;
        let mut domains = Vec::new();
        let mut result = sig.clone();
        while let Node::Pi(a, b) = result.node() {
            domains.push(a.clone());
            result = b.clone();
        }
        if args.len() == domains.len() && !hidden.is_empty() {
            return self.apply(ctx, global(id)?, args);
        }
        let explicit: Vec<_> = (0..domains.len()).filter(|i| !hidden.contains(i)).collect();
        if args.len() > explicit.len() {
            return Err("too many inferred application arguments".into());
        }
        let consumed = explicit.get(args.len()).copied().unwrap_or(domains.len());
        // Hidden trailing parameters may be inferred from the expected result.
        let mut residual = result;
        for d in domains[consumed..].iter().rev() {
            residual = expr(Node::Pi(d.clone(), residual))?;
        }
        let mut slots = vec![None; consumed];
        if let Some(goal) = expected {
            self.learn_type(ctx, &residual, goal, &mut slots)?;
        }
        // Learn from typed explicit operands, deferring operands that need more
        // context. Each successful pass fixes at least one argument.
        let mut done = vec![false; args.len()];
        let mut last_error = String::new();
        for _ in 0..=args.len() {
            let mut progress = false;
            for (i, arg) in args.iter().enumerate() {
                if done[i] {
                    continue;
                }
                let index = explicit[i];
                let domain = instantiate_slots(&domains[index], &slots[..index])?;
                match self.term(ctx, arg, domain.as_ref()) {
                    Ok(value) => {
                        let ty = self.infer(ctx, &value)?;
                        self.learn_type(ctx, &domains[index], &ty, &mut slots[..index])?;
                        // Expected-type inference can also suggest explicit values;
                        // never substitute those for the actual source operand.
                        slots[index] = Some(value);
                        done[i] = true;
                        progress = true;
                    }
                    Err(e) => last_error = e.to_string(),
                }
            }
            if done.iter().all(|b| *b) || !progress {
                break;
            }
        }
        if !done.iter().all(|b| *b) {
            return Err(format!(
                "cannot elaborate inferred arguments for {}: {last_error}",
                id.ordinal
            )
            .into());
        }
        let values = slots
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("unresolved implicit arguments for {}", id.ordinal))?;
        let value = apps(global(id)?, values)?;
        self.infer(ctx, &value)?;
        Ok(value)
    }

    fn iff_call(
        &mut self,
        ctx: &Context,
        b: Builtin,
        args: &[Syntax],
        expected: Option<&Expr>,
    ) -> Result<Expr> {
        let id = builtin_id(b).unwrap();
        if args.len() == 4 {
            return self.apply(ctx, global(id)?, args);
        }
        let [iff, rest @ ..] = args else {
            return Err("missing Iff operand".into());
        };
        if rest.len() > 1 {
            return Err("too many Iff operands".into());
        }
        let forward = b == Builtin::IffMp;
        let premise = if let [p] = rest {
            self.term(ctx, p, None).ok()
        } else {
            None
        };
        let premise_ty = premise.as_ref().map(|p| self.infer(ctx, p)).transpose()?;
        let (input, output) = if rest.is_empty() {
            if let Some(ty) = expected {
                let (a, z) = self.pi(ctx, ty)?;
                (Some(a), Some(z))
            } else {
                (None, None)
            }
        } else {
            (premise_ty.clone(), expected.cloned())
        };
        // The signed-word compatibility bridge has identical checked endpoints.
        let bridge = matches!(
            iff,
            Syntax::Name(Reference::Builtin(Builtin::BitVecSleIffToIntLe))
        );
        let wanted = if bridge {
            let p = input
                .as_ref()
                .or(output.as_ref())
                .ok_or("signed comparison bridge requires a typed endpoint")?;
            Some(apps(global(bi::IFF)?, [p.clone(), p.clone()])?)
        } else if let (Some(a), Some(z)) = (&input, &output) {
            Some(apps(
                global(bi::IFF)?,
                if forward {
                    [a.clone(), z.clone()]
                } else {
                    [z.clone(), a.clone()]
                },
            )?)
        } else {
            None
        };
        let proof = if wanted.is_none() {
            if let (Syntax::Call(head, args), Some(ty)) = (iff, &premise_ty) {
                if matches!(
                    head.as_ref(),
                    Syntax::Name(Reference::Builtin(Builtin::ListPermMemIff))
                ) && args.len() == 1
                {
                    let member = self.family_args(ctx, ty, bi::LIST_MEM, 3)?;
                    let p = self.term(ctx, &args[0], None)?;
                    let pty = self.infer(ctx, &p)?;
                    let perm = self.family_args(ctx, &pty, bi::LIST_PERM, 3)?;
                    apps(
                        global(bi::LIST_PERM_MEM_IFF)?,
                        perm.into_iter().chain([p, member[1].clone()]),
                    )?
                } else {
                    self.term(ctx, iff, None)?
                }
            } else {
                self.term(ctx, iff, None)?
            }
        } else {
            self.term(ctx, iff, wanted.as_ref())?
        };
        let ty = self.infer(ctx, &proof)?;
        let params = self.family_args(ctx, &ty, bi::IFF, 2)?;
        let fun = apps(global(id)?, params.into_iter().chain([proof]))?;
        self.apply(ctx, fun, rest)
    }

    fn builtin_call(
        &mut self,
        ctx: &Context,
        b: Builtin,
        args: &[Syntax],
        expected: Option<&Expr>,
    ) -> Result<Expr> {
        match (b, args) {
            (Builtin::Sigma, [predicate]) => {
                // The short dependent pair syntax hides only the base type.
                // Infer it from the actual fibre's checked Pi telescope.
                let predicate = self.term(ctx, predicate, None)?;
                let ty = self.infer(ctx, &predicate)?;
                let (domain, _) = self.pi(ctx, &ty)?;
                apps(global(bi::SIGMA)?, [domain, predicate])
            }
            (Builtin::BitVecSle, [a, b]) => {
                let int = expr(Node::Int)?;
                expr(Node::Prim(
                    Primitive::IntLe,
                    vec![
                        self.term(ctx, a, Some(&int))?,
                        self.term(ctx, b, Some(&int))?,
                    ],
                ))
            }
            (
                Builtin::ListMem
                | Builtin::ListPerm
                | Builtin::ListPairwise
                | Builtin::ListPermRefl,
                _,
            ) => self.inferred_call(ctx, builtin_id(b).unwrap(), &[0], args, expected),
            (Builtin::ListEqOrMemOfMemCons, _) => self.inferred_call(
                ctx,
                bi::LIST_EQ_OR_MEM_OF_MEM_CONS,
                &[0, 1, 2, 3],
                args,
                expected,
            ),
            (Builtin::ListPairwiseOfCons, _) => self.inferred_call(
                ctx,
                bi::LIST_PAIRWISE_OF_CONS,
                &[0, 1, 2, 3],
                args,
                expected,
            ),
            (Builtin::ListRelOfPairwiseCons, _) => self.inferred_call(
                ctx,
                bi::LIST_REL_OF_PAIRWISE_CONS,
                &[0, 1, 2, 3, 5],
                args,
                expected,
            ),
            (Builtin::IntLeTrans, _) => {
                self.inferred_call(ctx, bi::INT_LE_TRANS, &[0, 1, 2], args, expected)
            }
            (Builtin::IntLeOfNotLe, _) => {
                self.inferred_call(ctx, bi::INT_LE_OF_NOT_LE, &[0, 1], args, expected)
            }
            (Builtin::BitVecSleIffToIntLe, _) => {
                self.inferred_call(ctx, bi::BITVEC_SLE_IFF_TO_INT_LE, &[0, 1], args, expected)
            }
            (Builtin::ListPermMemIff, _) => {
                self.inferred_call(ctx, bi::LIST_PERM_MEM_IFF, &[0, 1, 2, 4], args, expected)
            }
            (Builtin::IffMp | Builtin::IffMpr, _) => self.iff_call(ctx, b, args, expected),
            (Builtin::Mt, _) => self.inferred_call(ctx, bi::MT, &[0, 1], args, expected),
            (Builtin::Eq, [a, b]) => self.equality(ctx, a, b),
            (Builtin::Eq, [carrier, a, b]) => {
                let carrier = self.term(ctx, carrier, None)?;
                let a = self.term(ctx, a, Some(&carrier))?;
                let b = self.term(ctx, b, Some(&carrier))?;
                expr(Node::Eq(carrier, a, b))
            }
            (Builtin::Congr, [_, _]) => {
                self.congr(ctx, args, expected.ok_or("congr needs an equality goal")?)
            }
            (Builtin::EqSymm, [q]) => {
                let q = self.term(ctx, q, None)?;
                let ty = self.infer(ctx, &q)?;
                let (a, x, y) = self.eq(ctx, &ty)?;
                apps(global(bi::EQ_SYMM)?, [a, x, y, q])
            }
            (Builtin::EqTrans, [p, q]) => {
                let p = self.term(ctx, p, None)?;
                let ty = self.infer(ctx, &p)?;
                let (a, x, y) = self.eq(ctx, &ty)?;
                let q = self.term(ctx, q, None)?;
                let ty = self.infer(ctx, &q)?;
                let (_, _, z) = self.eq(ctx, &ty)?;
                // The explicit application checks both carriers and the middle endpoint.
                apps(global(bi::EQ_TRANS)?, [a, x, y, z, p, q])
            }
            (Builtin::ListAppend, [xs, ys]) => {
                let (a, xs, ys) = if let Some(expected) = expected {
                    let params = self.family_args(ctx, expected, bi::LIST, 1)?;
                    (
                        params[0].clone(),
                        self.term(ctx, xs, Some(expected))?,
                        self.term(ctx, ys, Some(expected))?,
                    )
                } else if matches!(
                    xs,
                    Syntax::Name(Reference::Constructor(ConstructorRef::Builtin(
                        "List", "nil"
                    )))
                ) || matches!(xs, Syntax::Call(head, fields) if fields.is_empty() && matches!(head.as_ref(), Syntax::Name(Reference::Constructor(ConstructorRef::Builtin("List","nil")))))
                {
                    let ys = self.term(ctx, ys, None)?;
                    let ty = self.infer(ctx, &ys)?;
                    let params = self.family_args(ctx, &ty, bi::LIST, 1)?;
                    (params[0].clone(), self.term(ctx, xs, Some(&ty))?, ys)
                } else {
                    let xs = self.term(ctx, xs, None)?;
                    let ty = self.infer(ctx, &xs)?;
                    let params = self.family_args(ctx, &ty, bi::LIST, 1)?;
                    (params[0].clone(), xs, self.term(ctx, ys, Some(&ty))?)
                };
                apps(global(bi::LIST_APPEND)?, [a, xs, ys])
            }
            (Builtin::FalseElim | Builtin::EmptyElim, [p]) => {
                let goal = expected.ok_or("empty elimination needs an expected type")?;
                let sort = self.sort(ctx, goal)?;
                let (id, carrier) = match (b, sort) {
                    (Builtin::FalseElim, 0) => (bi::FALSE_ELIM, bi::FALSE),
                    (Builtin::EmptyElim, 0) => (bi::EMPTY_ELIM_PROP, bi::EMPTY),
                    (Builtin::EmptyElim, 1) => (bi::EMPTY_ELIM, bi::EMPTY),
                    _ => return Err("unsupported empty elimination sort".into()),
                };
                let p = self.term(ctx, p, Some(&global(carrier)?))?;
                apps(global(id)?, [goal.clone(), p])
            }
            (
                Builtin::ListLength
                | Builtin::ProdFst
                | Builtin::ProdSnd
                | Builtin::SigmaFst
                | Builtin::SigmaSnd
                | Builtin::SubtypeVal
                | Builtin::SubtypeProperty
                | Builtin::AndLeft
                | Builtin::AndRight,
                [p],
            ) => {
                let family = match b {
                    Builtin::ListLength => bi::LIST,
                    Builtin::ProdFst | Builtin::ProdSnd => bi::PROD,
                    Builtin::SigmaFst | Builtin::SigmaSnd => bi::SIGMA,
                    Builtin::SubtypeVal | Builtin::SubtypeProperty => bi::SUBTYPE,
                    _ => bi::AND,
                };
                let p = self.term(ctx, p, None)?;
                let ty = self.infer(ctx, &p)?;
                let params =
                    self.family_args(ctx, &ty, family, if family == bi::LIST { 1 } else { 2 })?;
                apps(builtin_term(b)?, params.into_iter().chain([p]))
            }
            _ => self.apply(ctx, builtin_term(b)?, args),
        }
    }
    fn constructor_ref(
        &mut self,
        ctx: &Context,
        reference: &ConstructorRef,
        args: &[Syntax],
        expected: Option<&Expr>,
    ) -> Result<Expr> {
        match reference {
            ConstructorRef::Import(id, tag) => {
                let imported = self
                    .imports
                    .constructors
                    .get(&(*id, tag.clone()))
                    .ok_or("unknown imported constructor")?
                    .clone();
                self.imported_constructor(ctx, &imported, args, expected)
            }
            ConstructorRef::Decl(family, ordinal) => {
                self.constructor(ctx, *family, *ordinal, args, expected)
            }
            ConstructorRef::Builtin("Eq", "refl") => {
                let [value] = args else {
                    return Err("Eq.refl requires one argument".into());
                };
                let value = self.term(ctx, value, None)?;
                let ty = self.infer(ctx, &value)?;
                expr(Node::Refl(ty, value))
            }
            ConstructorRef::Builtin("Nat", "zero") if args.is_empty() => expr(Node::NatLit(0)),
            ConstructorRef::Builtin("Nat", "succ") => {
                let [value] = args else {
                    return Err("Nat.succ requires one argument".into());
                };
                let value = self.term(ctx, value, Some(&expr(Node::Nat)?))?;
                expr(Node::Prim(Primitive::NatSucc, vec![value]))
            }
            ConstructorRef::Builtin("Bool", "true") if args.is_empty() => expr(Node::BoolLit(true)),
            ConstructorRef::Builtin("Bool", "false") if args.is_empty() => {
                expr(Node::BoolLit(false))
            }
            ConstructorRef::Builtin(family, tag) => {
                let (id, ctor_id) = builtin_constructor(family, tag)?;
                let hidden: &[usize] = match ctor_id {
                    bi::LIST_PAIRWISE_NIL => &[0, 1],
                    bi::LIST_PAIRWISE_CONS => &[0, 1, 2, 3],
                    bi::LIST_PERM_CONS => &[0, 2, 3],
                    bi::LIST_PERM_SWAP => &[0],
                    bi::LIST_PERM_TRANS => &[0, 1, 2, 3],
                    _ => &[],
                };
                if !hidden.is_empty() {
                    return self.inferred_call(ctx, ctor_id, hidden, args, expected);
                }
                let f = self
                    .seeded_families
                    .get(&id)
                    .ok_or("unchecked builtin family")?;
                let count = f.parameters.len();
                let fields = f
                    .constructors
                    .iter()
                    .find(|ctor| ctor.id == ctor_id)
                    .ok_or("unknown builtin constructor")?
                    .fields
                    .len();
                if count > 0 && args.len() == count + fields {
                    return self.apply(ctx, global(ctor_id)?, args);
                }
                if args.len() > fields {
                    return Err("too many builtin constructor fields".into());
                }
                let params = if count == 0 {
                    vec![]
                } else if let Some(ty) = expected {
                    self.family_args(ctx, ty, id, count)?
                } else if id == bi::LIST && ctor_id == bi::LIST_CONS && !args.is_empty() {
                    let head = self.term(ctx, &args[0], None)?;
                    vec![self.infer(ctx, &head)?]
                } else {
                    return Err(
                        "builtin constructor needs an expected family type or annotation".into(),
                    );
                };
                self.apply(ctx, apps(global(ctor_id)?, params)?, args)
            }
        }
    }
    /// Infer only first-order model telescope variables. The kernel checks
    /// every inferred argument; an unsolved or conflicting slot is an error.
    fn match_slots(
        &mut self,
        ctx: &Context,
        pattern: &Expr,
        actual: &Expr,
        slots: &mut [Option<Expr>],
    ) -> Result<()> {
        match pattern.node() {
            Node::Local(i) => {
                let index = slots
                    .len()
                    .checked_sub(*i as usize + 1)
                    .ok_or("constructor signature local out of scope")?;
                if let Some(previous) = &slots[index] {
                    if !self
                        .env
                        .convertible_open(&ctx.domains, previous, actual, self.budget)
                        .map_err(kernel_error)?
                    {
                        return Err("conflicting imported constructor argument".into());
                    }
                } else {
                    slots[index] = Some(actual.clone());
                }
                Ok(())
            }
            Node::App(f, a) => {
                let Node::App(g, b) = actual.node() else {
                    return Err("imported constructor type shape mismatch".into());
                };
                self.match_slots(ctx, f, g, slots)?;
                self.match_slots(ctx, a, b, slots)
            }
            Node::Prim(Primitive::NatSucc, args) if args.len() == 1 => {
                let predecessor = match actual.node() {
                    Node::Prim(Primitive::NatSucc, xs) if xs.len() == 1 => xs[0].clone(),
                    Node::NatLit(n) if *n > 0 => expr(Node::NatLit(n - 1))?,
                    _ => return Err("cannot infer imported constructor index predecessor".into()),
                };
                self.match_slots(ctx, &args[0], &predecessor, slots)
            }
            _ if rewrite_match(pattern, actual, 0) => Ok(()),
            _ => Err("imported constructor type or index mismatch".into()),
        }
    }

    fn imported_constructor(
        &mut self,
        ctx: &Context,
        imported: &ImportedCtor,
        args: &[Syntax],
        expected: Option<&Expr>,
    ) -> Result<Expr> {
        let family = self
            .seeded_families
            .get(&imported.family)
            .ok_or("imported constructor family is not checked")?
            .clone();
        let ctor = family
            .constructors
            .iter()
            .find(|c| c.id == imported.constructor)
            .ok_or("imported constructor is not in its checked family")?;
        let parameters = family.parameters.len();
        // The executable adapter uses leading Nat fields for implicit index
        // witnesses; runtime model fields have no Nat carrier.
        let implicit = implicit_fields(&family, ctor);
        let runtime = ctor.fields.len() - implicit;
        if args.len() > runtime {
            return Err("too many imported constructor fields".into());
        }
        let prefix = parameters + implicit;
        let mut slots = vec![None; parameters + ctor.fields.len()];
        let carrier = imported.carrier.as_ref().or(expected);
        if let Some(carrier) = carrier {
            let carrier = self.normalize(ctx, carrier)?;
            self.match_slots(ctx, &ctor.result, &carrier, &mut slots)?;
        }
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let slot = prefix + i;
            let template = &ctor.fields[implicit + i];
            let domain = instantiate_slots(template, &slots[..slot])?;
            let value = self.term(ctx, arg, domain.as_ref())?;
            let inferred = self.infer(ctx, &value)?;
            let inferred = self.normalize(ctx, &inferred)?;
            self.match_slots(ctx, template, &inferred, &mut slots[..slot])?;
            slots[slot] = Some(value.clone());
            values.push(value);
        }
        let inferred_prefix = slots[..prefix]
            .iter()
            .cloned()
            .collect::<Option<Vec<_>>>()
            .ok_or("cannot infer imported constructor parameters or index witnesses")?;
        let mut constructed = global(ctor.id)?;
        for value in inferred_prefix.into_iter().chain(values) {
            let ty = self.infer(ctx, &constructed)?;
            let (domain, _) = self.pi(ctx, &ty)?;
            self.check(ctx, &value, &domain)?;
            constructed = app(constructed, value)?;
        }
        Ok(constructed)
    }

    fn family_head(&mut self, ctx: &Context, ty: &Expr) -> Result<(GlobalId, Vec<Expr>)> {
        let normalized = self
            .env
            .whnf_open(&ctx.domains, ty, self.budget)
            .map_err(kernel_error)?;
        let (head, args) = spine(&normalized);
        match head.node() {
            Node::Global(id) => Ok((*id, args)),
            _ => Err("expected a dependent inductive family".into()),
        }
    }
    fn rewrite(&mut self, ctx: &Context, term: &Syntax, rest: &Proof, goal: &Expr) -> Result<Expr> {
        let normalized;
        let equality = if let Syntax::Call(head, args) = term {
            if let Syntax::Name(Reference::Builtin(
                b @ (Builtin::IteEqLeft | Builtin::IteEqRight),
            )) = head.as_ref()
            {
                let [h] = args.as_slice() else {
                    return Err("ite rewrite requires one checked branch assumption".into());
                };
                let h = self.term(ctx, h, None)?;
                let hty = self.infer(ctx, &h)?;
                let proposition = if *b == Builtin::IteEqRight {
                    self.family_args(ctx, &hty, bi::NOT, 1)?.remove(0)
                } else {
                    hty
                };
                let (_, condition, truth) = self.eq(ctx, &proposition)?;
                if !matches!(truth.node(), Node::BoolLit(true)) {
                    return Err("ite rewrite requires equality to true".into());
                }
                normalized = self.normalize(ctx, goal)?;
                let mut selected = None;
                map_scoped(&normalized, 0, &mut |e, depth| {
                    if depth == 0 {
                        if let Node::BoolEliminate {
                            subject,
                            on_true,
                            on_false,
                            ..
                        } = e.node()
                        {
                            if rewrite_match(subject, &condition, 0) && selected.is_none() {
                                selected = Some((e.clone(), on_true.clone(), on_false.clone()));
                            }
                        }
                    }
                    Ok(None)
                })?;
                let (ite, yes, no) = selected.ok_or_else(|| {
                    ElaborationError::failed_judgment(
                        "no matching typed conditional in rewrite goal",
                    )
                })?;
                let carrier = self.infer(ctx, &ite)?;
                let value = apps(
                    global(builtin_id(*b).unwrap())?,
                    [carrier, condition, yes, no, h],
                )?;
                // The checked lemma's explicit conditional must be convertible
                // to the occurrence, even if its motive was not constant.
                let eq_ty = self.infer(ctx, &value)?;
                let (_, left, _) = self.eq(ctx, &eq_ty)?;
                if !self
                    .env
                    .convertible_open(&ctx.domains, &left, &ite, self.budget)
                    .map_err(kernel_error)?
                {
                    return Err(ElaborationError::failed_judgment(
                        "conditional lemma does not match selected goal occurrence",
                    ));
                }
                return self.rewrite_equality_at(ctx, value, rest, &normalized, Some(ite));
            } else {
                self.term(ctx, term, None)?
            }
        } else {
            self.term(ctx, term, None)?
        };
        self.rewrite_equality(ctx, equality, rest, goal)
    }

    fn rewrite_equality(
        &mut self,
        ctx: &Context,
        equality: Expr,
        rest: &Proof,
        goal: &Expr,
    ) -> Result<Expr> {
        self.rewrite_equality_at(ctx, equality, rest, goal, None)
    }
    fn rewrite_equality_at(
        &mut self,
        ctx: &Context,
        equality: Expr,
        rest: &Proof,
        goal: &Expr,
        occurrence: Option<Expr>,
    ) -> Result<Expr> {
        let ty = self.infer(ctx, &equality)?;
        let (carrier, left, right) = self.eq(ctx, &ty)?;
        let pattern = if let Some(value) = occurrence {
            value
        } else if matches!(left.node(), Node::BoolEliminate { .. }) {
            self.normalize(ctx, &left)?
        } else {
            left.clone()
        };
        let mut found = false;
        let weakened = weaken(goal, 1, None, 0)?;
        let body = map_scoped(&weakened, 0, &mut |value, depth| {
            if rewrite_match(value, &pattern, depth + 1) {
                found = true;
                Ok(Some(local(depth as usize)?))
            } else {
                Ok(None)
            }
        })?;
        if !found {
            return Err(ElaborationError::failed_judgment(
                "rewrite left endpoint does not occur in goal",
            ));
        }
        let rewritten = substitute(&body, &right, 0, self.budget).map_err(kernel_error)?;
        let motive = expr(Node::Lam(carrier.clone(), body))?;
        let symmetric = apps(
            global(bi::EQ_SYMM)?,
            [carrier.clone(), left.clone(), right.clone(), equality],
        )?;
        let evidence = self.proof(ctx, rest, &rewritten)?;
        expr(Node::Transport(
            carrier, right, left, motive, symmetric, evidence,
        ))
    }
    // A literal or a context-polymorphic compound expression can take
    // its carrier from a typed sibling. This is syntax-directed selection,
    // never a retry after a failed kernel judgment.
    fn needs_carrier(s: &Syntax) -> bool {
        match s {
            Syntax::Nat(_) | Syntax::Pair(..) => true,
            Syntax::Name(Reference::Constructor(..)) => true,
            Syntax::Call(head, _) => {
                matches!(head.as_ref(), Syntax::Name(Reference::Constructor(..)))
            }
            Syntax::Binary(Binary::Add | Binary::Sub | Binary::Mul, a, b) | Syntax::If(_, a, b) => {
                Self::needs_carrier(a) && Self::needs_carrier(b)
            }
            Syntax::Binary(Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge, ..) => true,
            _ => false,
        }
    }

    fn contextual_pair(
        &mut self,
        ctx: &Context,
        left: &Syntax,
        right: &Syntax,
        expected: Option<&Expr>,
    ) -> Result<(Expr, Expr, Expr)> {
        if let Some(carrier) = expected {
            let a = self.term(ctx, left, Some(carrier))?;
            let b = self.term(ctx, right, Some(carrier))?;
            Ok((carrier.clone(), a, b))
        } else if Self::needs_carrier(left) && !Self::needs_carrier(right) {
            let b = self.term(ctx, right, None)?;
            let carrier = self.infer(ctx, &b)?;
            let a = self.term(ctx, left, Some(&carrier))?;
            Ok((carrier, a, b))
        } else {
            let a = self.term(ctx, left, None)?;
            let carrier = self.infer(ctx, &a)?;
            let b = self.term(ctx, right, Some(&carrier))?;
            Ok((carrier, a, b))
        }
    }

    fn equality(&mut self, ctx: &Context, left: &Syntax, right: &Syntax) -> Result<Expr> {
        let (carrier, a, b) = self.contextual_pair(ctx, left, right, None)?;
        expr(Node::Eq(carrier, a, b))
    }
    fn family_args(
        &mut self,
        ctx: &Context,
        ty: &Expr,
        id: GlobalId,
        count: usize,
    ) -> Result<Vec<Expr>> {
        let normalized;
        let (head, args) = spine(ty);
        let (head, args) = if matches!(head.node(), Node::Global(g) if *g == id) {
            (head, args)
        } else {
            normalized = self
                .env
                .whnf_open(&ctx.domains, ty, self.budget)
                .map_err(kernel_error)?;
            spine(&normalized)
        };
        if !matches!(head.node(), Node::Global(g) if *g == id) || args.len() != count {
            return Err("expected the constructor's exact family type".into());
        }
        Ok(args)
    }
    fn constructor(
        &mut self,
        ctx: &Context,
        family: DeclId,
        ordinal: usize,
        args: &[Syntax],
        carrier: Option<&Expr>,
    ) -> Result<Expr> {
        let family = self
            .families
            .get(&family)
            .and_then(|f| f.checked.as_ref())
            .ok_or("constructor family is not checked")?;
        let id = family.id;
        let count = family.parameters.len();
        let ctor = family
            .constructors
            .get(ordinal)
            .ok_or("unknown constructor ordinal")?;
        let ctor_id = ctor.id;
        if args.len() > ctor.fields.len() {
            return Err("too many constructor fields".into());
        }
        let params = if count == 0 {
            vec![]
        } else {
            self.family_args(
                ctx,
                carrier
                    .ok_or("polymorphic constructor needs an expected family type or annotation")?,
                id,
                count + family.indices.len(),
            )?
            .into_iter()
            .take(count)
            .collect()
        };
        let fun = apps(global(ctor_id)?, params)?;
        self.apply(ctx, fun, args)
    }
    fn proof(&mut self, ctx: &Context, proof: &Proof, goal: &Expr) -> Result<Expr> {
        let evidence = match proof {
            Proof::Refl => {
                let (carrier, left, _) = self.eq(ctx, goal)?;
                expr(Node::Refl(carrier, left))?
            }
            Proof::Exact(term) => self.term(ctx, term, Some(goal))?,
            Proof::Intro(id, rest) => {
                let (domain, body) = self.pi(ctx, goal)?;
                let mut inner = ctx.clone();
                inner.push(Some(*id), domain.clone())?;
                expr(Node::Lam(domain, self.proof(&inner, rest, &body)?))?
            }
            Proof::Witness(witness, rest) => {
                let params = self.family_args(ctx, goal, bi::EXISTS, 2)?;
                let value = self.term(ctx, witness, Some(&params[0]))?;
                let body_goal = app(params[1].clone(), value.clone())?;
                let body = self.proof(ctx, rest, &body_goal)?;
                apps(
                    global(bi::EXISTS_INTRO)?,
                    params.into_iter().chain([value, body]),
                )?
            }
            Proof::Split(left, right) => {
                let params = self.family_args(ctx, goal, bi::AND, 2)?;
                let a = self.proof(ctx, left, &params[0])?;
                let b = self.proof(ctx, right, &params[1])?;
                apps(global(bi::AND_INTRO)?, params.into_iter().chain([a, b]))?
            }
            Proof::Left(rest) | Proof::Right(rest) => {
                let params = self.family_args(ctx, goal, bi::OR, 2)?;
                let left = matches!(proof, Proof::Left(_));
                let body = self.proof(ctx, rest, &params[if left { 0 } else { 1 }])?;
                apps(
                    global(if left { bi::OR_INL } else { bi::OR_INR })?,
                    params.into_iter().chain([body]),
                )?
            }
            Proof::Change(target, rest) => {
                let target = self.term(ctx, target, Some(&expr(Node::Sort(0))?))?;
                if !self
                    .env
                    .convertible_open(&ctx.domains, &target, goal, self.budget)
                    .map_err(kernel_error)?
                {
                    return Err(ElaborationError::failed_judgment(
                        "change requires a definitionally equal proposition",
                    ));
                }
                self.proof(ctx, rest, &target)?
            }
            Proof::Rewrite(term, rest) => self.rewrite(ctx, term, rest, goal)?,
            Proof::Unfold(reference, rest) => {
                let id = match reference {
                    Reference::Decl(id) => self.globals[id],
                    Reference::Import(id) => match self.imports.terms.get(id).map(Expr::node) {
                        Some(Node::Global(id)) => *id,
                        _ => return Err("unfold requires a global definition".into()),
                    },
                    Reference::Builtin(b) => {
                        builtin_id(*b).ok_or("unfold requires a definition")?
                    }
                    _ => return Err("unfold requires a global definition".into()),
                };
                let body = self
                    .definitions
                    .get(&id)
                    .ok_or("unfold requires a checked definition")?;
                let mut found = false;
                let target = map_scoped(goal, 0, &mut |value, _| {
                    if matches!(value.node(), Node::Global(g) if *g == id) {
                        found = true;
                        Ok(Some(body.clone()))
                    } else {
                        Ok(None)
                    }
                })?;
                if !found {
                    return Err("unfold definition does not occur in goal".into());
                }
                self.proof(ctx, rest, &target)?
            }
            Proof::Branch {
                condition,
                positive,
                negative,
            } => self.branch(ctx, condition, positive, negative, goal)?,
            Proof::Cases(id, arms) | Proof::Induction(id, arms) => {
                let kind = if matches!(proof, Proof::Cases(..)) {
                    Elimination::Case
                } else {
                    Elimination::Induction
                };
                self.eliminate(ctx, *id, goal, arms, kind, |this, branch, proof, goal| {
                    this.proof(branch, proof, goal)
                })?
            }
            Proof::Goal => {
                return Err(ElaborationError {
                    reason: format!("open Mesh proof goal: ⊢ {} (core syntax)", goal_shape(goal)),
                    kind: ErrorKind::OpenGoal,
                })
            }
        };
        self.check(ctx, &evidence, goal)?;
        Ok(evidence)
    }
    fn branch(
        &mut self,
        ctx: &Context,
        condition: &Syntax,
        positive: &(LocalId, Box<Proof>),
        negative: &(LocalId, Box<Proof>),
        goal: &Expr,
    ) -> Result<Expr> {
        let prop = self.term(ctx, condition, Some(&expr(Node::Sort(0))?))?;
        let (carrier, b, t) = self.eq(ctx, &prop)?;
        if !matches!(carrier.node(), Node::Bool) || !matches!(t.node(), Node::BoolLit(true)) {
            return Err("branch requires a Bool equality to true".into());
        }
        let bool_ty = expr(Node::Bool)?;
        let eq = |a, b| expr(Node::Eq(bool_ty.clone(), a, b));
        let no = expr(Node::BoolLit(false))?;
        let motive = expr(Node::Lam(
            bool_ty.clone(),
            expr(Node::Pi(
                eq(weaken(&b, 1, None, 0)?, local(0)?)?,
                weaken(goal, 2, None, 0)?,
            ))?,
        ))?;
        let mut yes_ctx = ctx.clone();
        yes_ctx.push(Some(positive.0), prop.clone())?;
        let yes = expr(Node::Lam(
            prop.clone(),
            self.proof(&yes_ctx, &positive.1, &weaken(goal, 1, None, 0)?)?,
        ))?;
        let eq_false = eq(b.clone(), no.clone())?;
        let mut no_ctx = ctx.clone();
        let neg_ty = app(global(bi::NOT)?, prop.clone())?;
        no_ctx.push(Some(negative.0), neg_ty.clone())?;
        let negative_fn = expr(Node::Lam(
            neg_ty,
            self.proof(&no_ctx, &negative.1, &weaken(goal, 1, None, 0)?)?,
        ))?;
        // In the false case, transport a proof of Not(false=true) along
        // the symmetric inspection equality false=b.
        let pred = expr(Node::Lam(
            bool_ty.clone(),
            app(global(bi::NOT)?, eq(local(0)?, t.clone())?)?,
        ))?;
        let discr = expr(Node::Lam(
            bool_ty.clone(),
            expr(Node::BoolEliminate {
                motive_sort: 1,
                motive: expr(Node::Lam(bool_ty.clone(), expr(Node::Sort(0))?))?,
                subject: local(0)?,
                on_false: global(bi::TRUE)?,
                on_true: global(bi::FALSE)?,
            })?,
        ))?;
        let not_false = expr(Node::Lam(
            eq(no.clone(), t.clone())?,
            expr(Node::Transport(
                bool_ty.clone(),
                no.clone(),
                t.clone(),
                discr,
                local(0)?,
                global(bi::TRUE_INTRO)?,
            ))?,
        ))?;
        let symmetric = apps(
            global(bi::EQ_SYMM)?,
            [
                bool_ty.clone(),
                weaken(&b, 1, None, 0)?,
                no.clone(),
                local(0)?,
            ],
        )?;
        let neg = expr(Node::Transport(
            bool_ty.clone(),
            no,
            weaken(&b, 1, None, 0)?,
            pred,
            symmetric,
            not_false,
        ))?;
        let on_false = expr(Node::Lam(
            eq_false,
            app(weaken(&negative_fn, 1, None, 0)?, neg)?,
        ))?;
        let split = expr(Node::BoolEliminate {
            motive_sort: 0,
            motive,
            subject: b.clone(),
            on_false,
            on_true: yes,
        })?;
        app(split, expr(Node::Refl(bool_ty, b))?)
    }

    fn congr(&mut self, ctx: &Context, args: &[Syntax], goal: &Expr) -> Result<Expr> {
        let [function, equality] = args else {
            return Err("congr requires two arguments".into());
        };
        let (output, _, _) = self.eq(ctx, goal)?;
        let equality = self.term(ctx, equality, None)?;
        let equality_ty = self.infer(ctx, &equality)?;
        let (input, left, right) = self.eq(ctx, &equality_ty)?;
        let function_ty = expr(Node::Pi(input.clone(), weaken(&output, 1, None, 0)?))?;
        // A partial constructor such as Link(head) gets its implicit
        // parameters from the target equality carrier, not from a guessed name.
        let function = match function {
            Syntax::Call(head, args) => match head.as_ref() {
                Syntax::Name(Reference::Constructor(reference)) => {
                    self.constructor_ref(ctx, reference, args, Some(&output))?
                }
                _ => self.term(ctx, function, Some(&function_ty))?,
            },
            Syntax::Name(Reference::Constructor(reference)) => {
                self.constructor_ref(ctx, reference, &[], Some(&output))?
            }
            _ => self.term(ctx, function, Some(&function_ty))?,
        };
        self.check(ctx, &function, &function_ty)?;
        apps(
            global(bi::CONGR)?,
            [input, output, function, left, right, equality],
        )
    }
    fn motive_at(
        &mut self,
        ctx: &Context,
        family: &InductiveFamily,
        motive: Expr,
        value: Expr,
    ) -> Result<Expr> {
        let ty = self.infer(ctx, &value)?;
        let (id, args) = self.family_head(ctx, &ty)?;
        if id != family.id || args.len() != family.parameters.len() + family.indices.len() {
            return Err("motive argument is not the checked family".into());
        }
        let mut body = motive;
        for arg in args
            .into_iter()
            .skip(family.parameters.len())
            .chain([value])
        {
            let Node::Lam(_, rest) = body.node() else {
                return Err("invalid dependent motive telescope".into());
            };
            body = substitute(rest, &arg, 0, self.budget).map_err(kernel_error)?;
        }
        Ok(body)
    }

    /// Bool cases and induction have the same two nullary branches. Induction
    /// introduces no hypotheses because neither constructor has fields.
    fn bool_eliminate<T>(
        &mut self,
        ctx: &Context,
        subject_id: LocalId,
        subject: Expr,
        index: u32,
        goal: &Expr,
        arms: &[BoundArm<T>],
        mut body: impl FnMut(&mut Self, &Context, &T, &Expr) -> Result<Expr>,
    ) -> Result<Expr> {
        if self.recursion.is_some() {
            return Err("recursive Bool definitions are not supported".into());
        }
        let motive_sort = self.sort(ctx, goal)?;
        let motive_body = weaken(goal, 1, Some(index), 0)?;
        let motive = expr(Node::Lam(expr(Node::Bool)?, motive_body.clone()))?;
        let mut branches = [None, None];
        for arm in arms {
            let value = match &arm.pattern {
                BoundPattern::Bool(value) => *value,
                BoundPattern::Constructor(ConstructorRef::Builtin("Bool", "false"), bindings)
                    if bindings.is_empty() =>
                {
                    false
                }
                BoundPattern::Constructor(ConstructorRef::Builtin("Bool", "true"), bindings)
                    if bindings.is_empty() =>
                {
                    true
                }
                _ => {
                    return Err("Bool elimination requires explicit nullary false/true arms".into())
                }
            };
            let slot = &mut branches[usize::from(value)];
            if slot.is_some() {
                return Err("duplicate Bool elimination arm".into());
            }
            let literal = expr(Node::BoolLit(value))?;
            let target =
                substitute(&motive_body, &literal, 0, self.budget).map_err(kernel_error)?;
            let mut inner = ctx.clone();
            inner
                .refinements
                .insert(subject_id, (inner.domains.len(), literal));
            *slot = Some(body(self, &inner, &arm.body, &target)?);
        }
        let [Some(on_false), Some(on_true)] = branches else {
            return Err("Bool elimination requires both false and true arms".into());
        };
        expr(Node::BoolEliminate {
            motive_sort,
            motive,
            subject,
            on_false,
            on_true,
        })
    }

    /// Construct explicit branch lambdas in declaration order. All field and
    /// hypothesis domains are independently validated by the kernel when it
    /// checks the resulting eliminator; the adapter's motive is not trusted.
    fn nat_eliminate<T>(
        &mut self,
        ctx: &Context,
        subject_id: LocalId,
        subject: Expr,
        index: u32,
        goal: &Expr,
        arms: &[BoundArm<T>],
        kind: Elimination,
        mut body: impl FnMut(&mut Self, &Context, &T, &Expr) -> Result<Expr>,
    ) -> Result<Expr> {
        if self.recursion.is_some() {
            return Err("recursive Nat definitions are not supported".into());
        }
        let nat = expr(Node::Nat)?;
        let motive_sort = self.sort(ctx, goal)?;
        let motive_body = weaken(goal, 1, Some(index), 0)?;
        let motive = expr(Node::Lam(nat.clone(), motive_body.clone()))?;
        let mut zero = None;
        let mut succ = None;
        for arm in arms {
            match &arm.pattern {
                BoundPattern::Nat(0)
                | BoundPattern::Constructor(ConstructorRef::Builtin("Nat", "zero"), _) => {
                    if zero.is_some()
                        || matches!(&arm.pattern,BoundPattern::Constructor(_,b) if !b.is_empty())
                    {
                        return Err("invalid Nat.zero pattern".into());
                    }
                    let v = expr(Node::NatLit(0))?;
                    let target =
                        substitute(&motive_body, &v, 0, self.budget).map_err(kernel_error)?;
                    let mut inner = ctx.clone();
                    inner
                        .refinements
                        .insert(subject_id, (inner.domains.len(), v));
                    zero = Some(body(self, &inner, &arm.body, &target)?);
                }
                BoundPattern::Constructor(ConstructorRef::Builtin("Nat", "succ"), bindings) => {
                    let induction = kind == Elimination::Induction;
                    if succ.is_some() || bindings.len() != if induction { 2 } else { 1 } {
                        return Err("invalid Nat.succ pattern".into());
                    }
                    let mut inner = ctx.clone();
                    let base = inner.domains.len();
                    inner.push(bindings[0], nat.clone())?;
                    if induction {
                        let ih = app(weaken(&motive, 1, None, 0)?, local(0)?)?;
                        inner.push(bindings[1], ih)?;
                    }
                    let count = inner.domains.len() - base;
                    let v = expr(Node::Prim(Primitive::NatSucc, vec![local(count - 1)?]))?;
                    let target = app(weaken(&motive, count as u32, None, 0)?, v.clone())?;
                    inner
                        .refinements
                        .insert(subject_id, (inner.domains.len(), v));
                    succ = Some(close(
                        &inner.domains[base..],
                        body(self, &inner, &arm.body, &target)?,
                        true,
                    )?);
                }
                _ => return Err("Nat cases require zero and successor patterns".into()),
            }
        }
        expr(Node::NatEliminate {
            kind,
            motive_sort,
            motive,
            subject,
            zero: zero.ok_or("missing Nat.zero arm")?,
            succ: succ.ok_or("missing Nat.succ arm")?,
        })
    }

    fn empty_member(
        &mut self,
        ctx: &Context,
        subject: Expr,
        params: &[Expr],
        goal: &Expr,
    ) -> Result<Expr> {
        let [a, item, index] = params else {
            return Err("invalid membership telescope".into());
        };
        let nil = app(global(bi::LIST_NIL)?, a.clone())?;
        if !self
            .env
            .convertible_open(&ctx.domains, index, &nil, self.budget)
            .map_err(kernel_error)?
        {
            return Err("empty membership elimination requires List.nil".into());
        }
        let list = app(global(bi::LIST)?, a.clone())?;
        let mem = apps(
            global(bi::LIST_MEM)?,
            [weaken(a, 1, None, 0)?, weaken(item, 1, None, 0)?, local(0)?],
        )?;
        let cons = expr(Node::Lam(
            weaken(a, 2, None, 0)?,
            expr(Node::Lam(weaken(&list, 3, None, 0)?, global(bi::TRUE)?))?,
        ))?;
        let discriminator = expr(Node::Eliminate {
            family: bi::LIST,
            kind: Elimination::Case,
            motive_sort: 1,
            motive: expr(Node::Lam(weaken(&list, 2, None, 0)?, expr(Node::Sort(0))?))?,
            subject: local(1)?,
            branches: vec![weaken(goal, 2, None, 0)?, cons],
        })?;
        let motive = expr(Node::Lam(
            list.clone(),
            expr(Node::Lam(mem, discriminator))?,
        ))?;
        let head = expr(Node::Lam(list.clone(), global(bi::TRUE_INTRO)?))?;
        let tail_mem = apps(
            global(bi::LIST_MEM)?,
            [weaken(a, 2, None, 0)?, weaken(item, 2, None, 0)?, local(0)?],
        )?;
        let tail = expr(Node::Lam(
            a.clone(),
            expr(Node::Lam(
                weaken(&list, 1, None, 0)?,
                expr(Node::Lam(tail_mem, global(bi::TRUE_INTRO)?))?,
            ))?,
        ))?;
        expr(Node::Eliminate {
            family: bi::LIST_MEM,
            kind: Elimination::Case,
            motive_sort: 0,
            motive,
            subject,
            branches: vec![head, tail],
        })
    }

    /// A closed, finite Nat discriminator D(k) = False, D(other) = True.
    /// A symbolic constructor index only counts as impossible if the kernel
    /// can reduce its discriminator application to True without assumptions.
    fn nat_discriminator(target: u64) -> Result<Expr> {
        let nat = expr(Node::Nat)?;
        let (zero, succ) = if target == 0 {
            (global(bi::FALSE)?, global(bi::TRUE)?)
        } else {
            (
                global(bi::TRUE)?,
                app(Self::nat_discriminator(target - 1)?, local(0)?)?,
            )
        };
        expr(Node::Lam(
            nat.clone(),
            expr(Node::NatEliminate {
                kind: Elimination::Case,
                motive_sort: 1,
                motive: expr(Node::Lam(nat.clone(), expr(Node::Sort(0))?))?,
                subject: local(0)?,
                zero,
                succ: expr(Node::Lam(nat, succ))?,
            })?,
        ))
    }

    /// Restricted omitted-branch elaboration for source propositions with one
    /// concrete Nat index. Generalize the scrutinee with an inspection equality
    /// to the original index, then produce a real branch for every constructor.
    fn empty_indexed_prop(
        &mut self,
        ctx: &Context,
        family: &InductiveFamily,
        subject: Expr,
        args: &[Expr],
        goal: &Expr,
    ) -> Result<Expr> {
        let count = family.parameters.len();
        let (parameters, indices) = args.split_at(count);
        let [target] = indices else {
            return Err("empty indexed cases require one Nat index".into());
        };
        let normalized = self.normalize(ctx, target)?;
        let Node::NatLit(k) = normalized.node() else {
            return Err("empty indexed cases require a concrete Nat index".into());
        };
        // Bound nesting independently of the shared contextual kernel budget.
        const MAX_DISCRIMINATOR_INDEX: u64 = 32;
        if *k > MAX_DISCRIMINATOR_INDEX {
            return Err("empty indexed case discriminator limit exceeded".into());
        }
        let discriminator = Self::nat_discriminator(*k)?;
        let nat = expr(Node::Nat)?;
        let generalized_subject = apps(
            global(family.id)?,
            parameters
                .iter()
                .map(|p| weaken(p, 1, None, 0))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .chain([local(0)?]),
        )?;
        // M(n, h) = (n == target) -> goal, where goal is the ambient
        // proposition, not an unchecked refinement of any captured local.
        let motive = expr(Node::Lam(
            nat.clone(),
            expr(Node::Lam(
                generalized_subject,
                expr(Node::Pi(
                    expr(Node::Eq(
                        nat.clone(),
                        local(1)?,
                        weaken(target, 2, None, 0)?,
                    ))?,
                    weaken(goal, 3, None, 0)?,
                ))?,
            ))?,
        ))?;
        let base = ctx.domains.len();
        let mut branches = Vec::new();
        for ctor in &family.constructors {
            let mut inner = ctx.clone();
            let mut constructed = apps(global(ctor.id)?, parameters.iter().cloned())?;
            for _ in &ctor.fields {
                let signature = self.infer(&inner, &constructed)?;
                let (domain, _) = self.pi(&inner, &signature)?;
                inner.push(None, domain)?;
                constructed = app(weaken(&constructed, 1, None, 0)?, local(0)?)?;
            }
            let ty = self.infer(&inner, &constructed)?;
            let result = self.family_args(&inner, &ty, family.id, count + 1)?;
            let index = &result[count];
            // This check rejects both feasible and unresolved constructors.
            // No index equation is assumed true or false by the adapter.
            let intro = global(bi::TRUE_INTRO)?;
            self.check(&inner, &intro, &app(discriminator.clone(), index.clone())?)
                .map_err(|e| format!("cannot discriminate omitted indexed constructor: {e}"))?;
            let depth = (inner.domains.len() - base) as u32;
            let inspection = expr(Node::Eq(
                nat.clone(),
                index.clone(),
                weaken(target, depth, None, 0)?,
            ))?;
            inner.push(None, inspection)?;
            let contradiction = expr(Node::Transport(
                nat.clone(),
                weaken(index, 1, None, 0)?,
                weaken(target, depth + 1, None, 0)?,
                discriminator.clone(),
                local(0)?,
                intro,
            ))?;
            let proof = apps(
                global(bi::FALSE_ELIM)?,
                [weaken(goal, depth + 1, None, 0)?, contradiction],
            )?;
            branches.push(close(&inner.domains[base..], proof, true)?);
        }
        let eliminate = expr(Node::Eliminate {
            family: family.id,
            kind: Elimination::Case,
            motive_sort: 0,
            motive,
            subject,
            branches,
        })?;
        app(eliminate, expr(Node::Refl(nat, target.clone()))?)
    }

    fn eliminate<T>(
        &mut self,
        ctx: &Context,
        subject_id: LocalId,
        goal: &Expr,
        arms: &[BoundArm<T>],
        kind: Elimination,
        mut body: impl FnMut(&mut Self, &Context, &T, &Expr) -> Result<Expr>,
    ) -> Result<Expr> {
        let subject = ctx.lookup(subject_id)?;
        let Node::Local(subject_index) = subject.node() else {
            return Err("dependent case subject must be a local variable".into());
        };
        let subject_ty = self.infer(ctx, &subject)?;
        let subject_ty = self.normalize(ctx, &subject_ty)?;
        if matches!(subject_ty.node(), Node::Bool) {
            return self.bool_eliminate(
                ctx,
                subject_id,
                subject.clone(),
                *subject_index,
                goal,
                arms,
                body,
            );
        }
        if matches!(subject_ty.node(), Node::Nat) {
            return self.nat_eliminate(
                ctx,
                subject_id,
                subject.clone(),
                *subject_index,
                goal,
                arms,
                kind,
                body,
            );
        }
        let (head, params) = spine(&subject_ty);
        let Node::Global(family_id) = head.node() else {
            return Err("dependent cases require a checked inductive subject".into());
        };
        if *family_id == bi::LIST_MEM
            && arms.is_empty()
            && kind == Elimination::Case
            && self.sort(ctx, goal)? == 0
        {
            return self.empty_member(ctx, subject, &params, goal);
        }
        let source_family = self.families.iter().find_map(|(id, info)| {
            info.checked
                .as_ref()
                .filter(|f| f.id == *family_id)
                .map(|f| (*id, f.clone()))
        });
        let family = source_family
            .as_ref()
            .map(|(_, f)| f.clone())
            .or_else(|| self.seeded_families.get(family_id).cloned())
            .ok_or("unknown dependent subject family")?;
        let count = family.parameters.len();
        if source_family.is_some()
            && family.sort == 0
            && family.indices.len() == 1
            && matches!(family.indices[0].node(), Node::Nat)
            && params.len() == count + 1
            && arms.is_empty()
            && kind == Elimination::Case
            && self.sort(ctx, goal)? == 0
        {
            return self.empty_indexed_prop(ctx, &family, subject, &params, goal);
        }
        if params.len() != count + family.indices.len() || arms.len() != family.constructors.len() {
            return Err("dependent cases require one arm for every constructor".into());
        }
        let motive_sort = self.sort(ctx, goal)?;
        let (motive, index_binding) = if family.indices.is_empty() {
            (
                expr(Node::Lam(
                    subject_ty.clone(),
                    weaken(goal, 1, Some(*subject_index), 0)?,
                ))?,
                None,
            )
        } else {
            // Only one bare rigid Nat index can be abstracted. Ground or
            // successor-indexed subjects would need an impossible-arm proof.
            if family.indices.len() != 1 || !matches!(family.indices[0].node(), Node::Nat) {
                return Err("unsupported indexed case telescope".into());
            }
            let Node::Local(index) = params[count].node() else {
                return Err("indexed case requires a bare local Nat index".into());
            };
            let id = ctx
                .names
                .iter()
                .rev()
                .nth(*index as usize)
                .copied()
                .flatten()
                .ok_or("indexed case requires a named Nat index")?;
            let abstracted_ty = weaken(&subject_ty, 1, Some(*index), 0)?;
            let body = map_scoped(goal, 0, &mut |e, depth| {
                if let Node::Local(i) = e.node() {
                    if *i >= depth {
                        return Ok(Some(local(if *i - depth == *subject_index {
                            depth as usize
                        } else if *i - depth == *index {
                            depth as usize + 1
                        } else {
                            *i as usize + 2
                        })?));
                    }
                }
                Ok(None)
            })?;
            (
                expr(Node::Lam(
                    expr(Node::Nat)?,
                    expr(Node::Lam(abstracted_ty, body))?,
                ))?,
                Some(id),
            )
        };
        let params = &params[..count];
        let mut ordered = BTreeMap::new();
        for arm in arms {
            let BoundPattern::Constructor(reference, bindings) = &arm.pattern else {
                return Err("dependent cases require named constructor patterns".into());
            };
            let ordinal = match reference {
                ConstructorRef::Decl(owner, ordinal)
                    if source_family.as_ref().is_some_and(|(id, _)| id == owner) =>
                {
                    *ordinal
                }
                ConstructorRef::Import(id, tag) => {
                    let imported = self
                        .imports
                        .constructors
                        .get(&(*id, tag.clone()))
                        .ok_or("unknown imported constructor pattern")?;
                    if imported.family != family.id {
                        return Err("foreign imported constructor pattern".into());
                    }
                    if let Some(carrier) = &imported.carrier {
                        if !self
                            .env
                            .convertible_open(&ctx.domains, carrier, &subject_ty, self.budget)
                            .map_err(kernel_error)?
                        {
                            return Err(
                                "imported constructor pattern has a different specialization"
                                    .into(),
                            );
                        }
                    }
                    family
                        .constructors
                        .iter()
                        .position(|c| c.id == imported.constructor)
                        .ok_or("unknown imported constructor pattern")?
                }
                ConstructorRef::Builtin(name, tag) => {
                    let (id, ctor) = builtin_constructor(name, tag)?;
                    if id != family.id {
                        return Err("foreign constructor pattern".into());
                    }
                    family
                        .constructors
                        .iter()
                        .position(|c| c.id == ctor)
                        .ok_or("unknown constructor pattern")?
                }
                _ => return Err("foreign constructor pattern".into()),
            };
            if ordinal >= family.constructors.len()
                || ordered.insert(ordinal, (bindings, &arm.body)).is_some()
            {
                return Err("duplicate or foreign constructor pattern".into());
            }
        }
        let base = ctx.domains.len();
        let mut branches = Vec::new();
        for (ordinal, ctor) in family.constructors.iter().enumerate() {
            let (bindings, branch_body) = ordered[&ordinal];
            let implicit = if source_family.is_none() {
                implicit_fields(&family, ctor)
            } else {
                0
            };
            let fields = ctor.fields.len() - implicit;
            if bindings.len() < fields {
                return Err("missing constructor pattern fields".into());
            }
            let recursive_definition = self.recursion.is_some();
            let mut inner = ctx.clone();
            let mut constructed = apps(global(ctor.id)?, params.iter().cloned())?;
            let mut recursive = Vec::new();
            for field in 0..ctor.fields.len() {
                let name = if field < implicit {
                    None
                } else {
                    bindings[field - implicit]
                };
                let signature = self.infer(&inner, &constructed)?;
                let (domain, _) = self.pi(&inner, &signature)?;
                let (head, _) = spine(&domain);
                if matches!(head.node(), Node::Global(id) if *id == family.id) {
                    recursive.push((base + field, name));
                }
                inner.push(name, domain)?;
                constructed = app(weaken(&constructed, 1, None, 0)?, local(0)?)?;
            }
            let ih_count = if kind == Elimination::Induction {
                recursive.len()
            } else {
                0
            };
            if bindings.len() != fields + if recursive_definition { 0 } else { ih_count } {
                return Err("incorrect constructor pattern or induction hypothesis arity".into());
            }
            for (i, (slot, name)) in recursive.into_iter().take(ih_count).enumerate() {
                let depth = inner.domains.len();
                let ih = self.motive_at(
                    &inner,
                    &family,
                    weaken(&motive, (depth - base) as u32, None, 0)?,
                    local(depth - slot - 1)?,
                )?;
                if let Some(recursion) = self.recursion.as_mut() {
                    if let Some(name) = name {
                        recursion.results.insert(name, depth);
                    }
                }
                inner.push(
                    if recursive_definition {
                        None
                    } else {
                        bindings[fields + i]
                    },
                    ih,
                )?;
                constructed = weaken(&constructed, 1, None, 0)?;
            }
            if let Some(id) = index_binding {
                let ty = self.infer(&inner, &constructed)?;
                let (_, args) = self.family_head(&inner, &ty)?;
                let index = args
                    .get(count)
                    .ok_or("missing refined constructor index")?
                    .clone();
                inner.refinements.insert(id, (inner.domains.len(), index));
            }
            let branch_goal = self.motive_at(
                &inner,
                &family,
                weaken(&motive, (inner.domains.len() - base) as u32, None, 0)?,
                constructed.clone(),
            )?;
            // A recursive definition's branch may mention its scrutinee.
            // That occurrence must denote the current constructor, not the
            // ambient original parameter captured by the eliminator.
            inner
                .refinements
                .insert(subject_id, (inner.domains.len(), constructed));
            let evidence = body(self, &inner, branch_body, &branch_goal)?;
            branches.push(close(&inner.domains[base..], evidence, true)?);
            if let Some(recursion) = self.recursion.as_mut() {
                recursion.results.clear();
            }
        }
        expr(Node::Eliminate {
            family: family.id,
            kind,
            motive_sort,
            motive,
            subject,
            branches,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_parser::logic;

    fn run(source: &str) -> Result<DependentEvidence> {
        let parsed = logic::parse_body(source).expect("test source must parse");
        assert!(parsed.imports.is_empty());
        elaborate(&parsed.declarations)
    }

    fn accepts(source: &str) {
        let (declarations, theorems) = run(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
        replay(declarations, theorems);
    }

    #[test]
    fn dependent_goal_shape_does_not_expand_shared_subtrees() {
        let mut goal = Expr::new(Node::NatLit(u64::MAX)).unwrap();
        // Raw goal syntax for this diagnostic-only test: exponentially many
        // expanded occurrences, but only a handful of allocated core nodes.
        for _ in 0..16 {
            goal = Expr::new(Node::App(goal.clone(), goal)).unwrap();
        }
        let shape = goal_shape(&goal);
        assert!(shape.starts_with("App(App("), "{shape}");
        assert!(shape.contains('…'), "{shape}");
        assert!(shape.len() < 1024, "{shape}");
        assert_eq!(shape.matches('(').count(), shape.matches(')').count());
    }

    fn replay(declarations: CheckedDeclarations, theorems: BTreeMap<String, GlobalId>) {
        assert!(!theorems.is_empty());
        // Recheck the complete explicit output independently of elaboration.
        let declarations = declarations.as_slice();
        let mut budget = Budget::new(Limits {
            steps: 1_000_000,
            ..Limits::default()
        })
        .unwrap();
        let env = check_environment(declarations, &mut budget).unwrap();
        for id in theorems.values() {
            assert_eq!(
                declarations
                    .iter()
                    .filter(
                        |d| matches!(d, Declaration::Theorem { id: checked, .. } if checked == id)
                    )
                    .count(),
                1,
                "the source theorem must identify a unique member of the checked batch"
            );
        }
        for declaration in declarations {
            if let Declaration::Theorem {
                id,
                proposition,
                evidence,
            } = declaration
            {
                assert!(
                    id.owner == bi::OWNER || theorems.values().any(|candidate| candidate == id)
                );
                env.check_proof(proposition, evidence, &mut budget).unwrap();
            }
        }
    }

    // Exercise the actual insertion-sort proof file with structurally
    // equivalent checked logic definitions. The parent integration test
    // separately verifies model admission for the real executable imports.
    const SORT_DEFINITIONS: &str = r#"
fn insert(value :: Int, xs :: List<Int>) -> List<Int> do
  case xs do
    List.nil() -> List.cons(value, List.nil)
    List.cons(head, tail) ->
      if BitVec.sle(value, head) do
        List.append(List.cons(value, List.nil), xs)
      else
        List.append(List.cons(head, List.nil), insert(value, tail))
      end
  end
end
fn sort(xs :: List<Int>) -> List<Int> do
  case xs do
    List.nil() -> List.nil
    List.cons(head, tail) -> insert(head, sort(tail))
  end
end
"#;

    #[test]
    fn insertion_sort_fixture_elaboration() {
        let req = logic::parse(include_str!(
            "../tests/fixtures/proofs/sort/requirements.law"
        ))
        .unwrap();
        let proofs =
            logic::parse(include_str!("../tests/fixtures/proofs/sort/proofs.law")).unwrap();
        use crate::verify_proof::model::DefinitionId;
        let (seed, _) = run(&format!(
            "{SORT_DEFINITIONS}\ntheorem dummy() do True end\nproof dummy do exact True.intro end"
        ))
        .unwrap();
        let mut seed = seed.as_slice().to_vec();
        seed.retain(|d| !matches!(d,Declaration::Theorem{id,..} if id.owner!=bi::OWNER));
        assert!(!seed
            .iter()
            .any(|d| matches!(d,Declaration::Inductive(f) if f.id==bi::LIST_MEM)));
        let definitions = seed
            .iter()
            .filter_map(|d| match d {
                Declaration::Definition { id, .. } if id.owner != bi::OWNER => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(definitions.len(), 2);
        let model = DependentModel {
            declarations: seed,
            definitions,
            families: vec![],
        };
        let mut prepared = PreparedImports {
            compiled: NativeImports::default(),
            aliases: String::new(),
            templates: String::new(),
            imports: BTreeMap::new(),
            constructors: BTreeMap::new(),
        };
        for (index, name) in ["insert", "sort"].iter().enumerate() {
            prepared
                .imports
                .insert((*name).into(), CheckedImport::Function(DefinitionId(index)));
            prepared
                .compiled
                .names
                .insert((*name).into(), "deliberately invalid renderer key!".into());
        }
        let mut declarations = req.declarations;
        declarations.extend(proofs.declarations);
        let (ds, theorems) = elaborate_with_model(&declarations, &prepared, model).unwrap();
        assert_eq!(
            ds.as_slice()
                .iter()
                .filter(|d| matches!(d,Declaration::Inductive(f) if f.id==bi::LIST_MEM))
                .count(),
            1
        );
        assert_eq!(theorems.len(), 10);
        assert!(theorems.contains_key("sort_ordered_permutation"));
        let mut budget = Budget::new(Limits {
            steps: 100_000_000,
            ..Limits::default()
        })
        .unwrap();
        check_environment(ds.as_slice(), &mut budget).unwrap();
    }

    #[test]
    fn dependent_bool_induction_and_cases() {
        let shadowed = r#"
theorem z() do 2 == 2 end
proof z do refl end
theorem a(z :: Bool) do 2 == 2 end
proof a do
  induction z do
    false -> exact z()
    true -> exact z()
  end
end
"#;
        for tactic in ["induction", "cases"] {
            accepts(&shadowed.replace("induction", tactic));
            let source = format!(
                "theorem t(b :: Bool, n :: Nat) do b == false || b == true end\n\
                 proof t do {tactic} b do true -> right do refl end; false -> left do refl end end end"
            );
            accepts(&source);
            assert!(run(&source.replace("right do refl", "left do refl")).is_err());
            let wrong_goal = shadowed
                .replace(
                    "theorem a(z :: Bool) do 2 == 2",
                    "theorem a(z :: Bool) do 2 == 3",
                )
                .replace("induction", tactic);
            assert!(run(&wrong_goal).is_err());
        }
    }

    #[test]
    fn dependent_bool_elimination_rejects_malformed_branches() {
        for tactic in ["induction", "cases"] {
            for arms in [
                "false -> refl",
                "true -> refl; true -> refl",
                "false -> refl; true -> refl; false -> refl",
                "false -> refl; _ -> refl",
                "Nat.zero() -> refl; Nat.succ(n) -> refl",
                "false -> refl; true -> goal",
            ] {
                let source = format!(
                    "theorem t(b :: Bool) do b == b end\nproof t do {tactic} b do {arms} end end"
                );
                assert!(run(&source).is_err(), "unexpected acceptance: {source}");
            }
        }

        // The parser's Bool literal patterns carry no slots. Check the
        // elaborator's own arity validation at the resolved pattern boundary.
        let parsed = logic::parse_body(
            "theorem t(b :: Bool) do b == b end\n\
             proof t do induction b do false -> refl; true -> refl end end",
        )
        .unwrap();
        let mut plan = binding_plan(&parsed.declarations, &NativeImports::default()).unwrap();
        let Kind::Theorem {
            proof: Proof::Induction(_, arms),
            ..
        } = &mut plan.declarations[0].kind
        else {
            panic!("expected resolved Bool induction");
        };
        arms[0].pattern =
            BoundPattern::Constructor(ConstructorRef::Builtin("Bool", "false"), vec![None]);
        let result = elaborate_plan(plan, bi::declarations().unwrap(), &Imports::default());
        assert!(matches!(result, Err(e) if e.reason.contains("explicit nullary false/true arms")));
    }

    #[test]
    fn dependent_nat_cases_and_induction() {
        accepts(
            r#"
theorem nat_identity(n :: Nat) do n == n end
proof nat_identity do
  induction n do
    Nat.zero() -> refl
    Nat.succ(k, ih) -> exact congr(fn m :: Nat -> Nat.succ(m) end, ih)
  end
end
theorem add_zero(n :: Nat) do n + 0 == n end
proof add_zero do
    induction n do
        Nat.zero -> refl
        Nat.succ(previous, ih) -> refl
    end
end
theorem nat_cases(n :: Nat) do n == n end
proof nat_cases do
  cases n do
    Nat.zero() -> refl
    Nat.succ(k) -> refl
  end
end
"#,
        );
    }

    #[test]
    fn scalar_backend_selection_precedes_proof_checking() {
        use super::super::{name_and_span, Location};
        use mesh_common::span::LineIndex;

        fn selected(source: &str) -> bool {
            let parsed = logic::parse_body(source).unwrap();
            let lines = LineIndex::new(source);
            let mut program = Program::default();
            for declaration in parsed.declarations {
                let (name, span) = name_and_span(&declaration);
                let name = name.to_owned();
                let location = Location::new("selection.law", &lines, span);
                let table = if matches!(declaration, SourceDecl::Proof { .. }) {
                    &mut program.proofs
                } else {
                    &mut program.specifications
                };
                table.insert(name, (declaration, location));
            }
            program.requires_dependent_native()
        }
        assert!(!selected(
            "fn value() -> Int do 1 + 2 end\ntheorem t() do value() < 4 end\nproof t do refl end"
        ));
        assert!(!selected(
            "theorem t(n :: Int) do n + 0 == n end\nproof t do refl end"
        ));
        assert!(!selected(
            "theorem t(n :: Nat) do n == n end\nproof t do refl end"
        ));
        assert!(selected(
            "theorem t(n :: Nat) do n + 0 == n end\nproof t do refl end"
        ));
        assert!(selected("theorem t() do 1 < 0 end\nproof t do refl end"));
        assert!(selected(
            "theorem t() do false < true end\nproof t do refl end"
        ));
        assert!(selected("theorem t() do exists n :: Nat do n == 2 end end\nproof t do witness (1 + 1) do refl end end"));
    }

    #[test]
    fn contextual_scalar_arithmetic_and_order() {
        accepts(
            r#"
fn after_max() -> Int do 9223372036854775807 + 1 end
fn wrapped() -> Int do (0 - 9223372036854775808) * 3 end
fn signed() -> Bool do 0 > after_max() end
theorem wrap() do (0 - 9223372036854775808) == after_max() end
proof wrap do refl end
theorem product() do wrapped() == after_max() end
proof product do refl end
theorem signed_order() do after_max() < 0 end
proof signed_order do refl end
theorem signed_bool() do signed() == true end
proof signed_bool do refl end
theorem signed_le() do after_max() <= after_max() end
proof signed_le do refl end
theorem signed_ge() do 0 >= after_max() end
proof signed_ge do refl end
theorem branch_carrier() do (if 0 < 1 do 0 else (1 : Int) end) == (0 : Int) end
proof branch_carrier do refl end
theorem nat_add() do 18446744073709551614 + 1 == 18446744073709551615 end
proof nat_add do refl end
theorem nat_sub() do 0 - 1 == 0 end
proof nat_sub do refl end
theorem nat_mul() do 4 * 3 == 12 end
proof nat_mul do refl end
theorem nat_order() do (if 0 < 1 do true else false end) == true end
proof nat_order do refl end
theorem nat_le() do 0 <= 1 end
proof nat_le do refl end
theorem nat_ge() do 1 >= 1 end
proof nat_ge do refl end
theorem nat_gt() do 1 > 0 end
proof nat_gt do refl end
theorem bool_order() do false < true end
proof bool_order do refl end
theorem bool_le() do true <= true end
proof bool_le do refl end
theorem bool_ge() do true >= false end
proof bool_ge do refl end
theorem bool_gt() do (true > false) == true end
proof bool_gt do refl end
theorem sort_prop(a :: Int, b :: Int, h :: a <= b) do a <= b end
proof sort_prop do exact h end
"#,
        );
    }

    #[test]
    fn contextual_scalar_rejection_is_typed_and_bounded() {
        for proposition in [
            "(0 : Int) < (0 : Nat)",
            "(1 : Int) + (1 : Nat) == 2",
            "(if true do (1 : Int) else (1 : Nat) end) == 1",
        ] {
            let source = format!("theorem t() do {proposition} end\nproof t do refl end");
            assert_eq!(
                run(&source).err().expect("expected rejection").code(),
                Code::LawUnsupported,
                "{source}"
            );
        }
        for proposition in [
            "(0 : Int) < (0 : Int)",
            "1 - 2 == 18446744073709551615",
            "true < false",
            "(if 1 < 0 do true else false end) == true",
        ] {
            let source = format!("theorem t() do {proposition} end\nproof t do refl end");
            assert_eq!(
                run(&source).err().expect("expected rejection").code(),
                Code::ProofRejected,
                "{source}"
            );
        }
        for proposition in [
            "18446744073709551615 + 1 == 0",
            "18446744073709551615 * 2 == 18446744073709551614",
        ] {
            let source = format!("theorem t() do {proposition} end\nproof t do refl end");
            assert_eq!(
                run(&source).err().expect("expected rejection").code(),
                Code::LawUnsupported,
                "{source}"
            );
        }
    }

    #[test]
    fn incorrect_nat_addition_and_signed_bridge_fail_closed() {
        assert!(run(r#"
theorem bad(n :: Nat) do n + 1 == n end
proof bad do
    induction n do
        Nat.zero -> refl
        Nat.succ(previous, ih) -> refl
    end
end
"#)
        .is_err());
        assert!(run(r#"
theorem bad(a :: Int,b :: Int,h :: a <= b) do b <= a end
proof bad do exact Iff.mpr(BitVec.sle_iff_toInt_le,h) end
"#)
        .is_err());
    }

    #[test]
    fn branch_negative_is_not_positive_and_empty_cases_fail_closed() {
        assert!(run(r#"
theorem bad(b :: Bool) do b == true end
proof bad do
  branch b == true do
    yes(h) -> exact h
    no(h) -> exact h
  end
end
"#)
        .is_err());
        assert!(run(r#"
theorem bad(item :: Int, tail :: List<Int>, member :: List.Mem(item,List.cons(item,tail))) do False end
proof bad do cases member do end end
"#).is_err());
    }

    // A checked synthetic executable-model environment for adapter-only
    // tests. Actual runtime/source correspondence belongs to prepare_imports
    // and the end-to-end fixture gates, not this test helper.
    fn imported_model() -> (PreparedImports, DependentModel) {
        use crate::verify_proof::dependent_model::FamilyIds;
        use crate::verify_proof::model::{
            ConstructorRef as ModelConstructor, DefinitionId, ModelArgument, ModelType,
            NominalKind, NominalType,
        };
        use mesh_typeck::ty::TyCon;
        let src = r#"
inductive Tree(T :: Type) do
  Leaf(value :: T)
  Branch(left :: Tree<T>, right :: Tree<T>)
end
inductive Packet(T :: Type) do
  Pack(tree :: Tree<T>)
end
fn mirror_impl(T :: Type, tree :: Tree<T>) -> Tree<T> do
  case tree do
    Tree.Leaf(value) -> Tree.Leaf(value)
    Tree.Branch(left,right) -> Tree.Branch(mirror_impl(T,right),mirror_impl(T,left))
  end
end
fn mirror_int_impl(tree :: Tree<List<Int>>) -> Tree<List<Int>> do mirror_impl(List(Int),tree) end
fn mirror_bool_impl(tree :: Tree<List<Bool>>) -> Tree<List<Bool>> do mirror_impl(List(Bool),tree) end
fn wrap_impl(value :: List<Int>) -> Packet<List<Int>> do Packet.Pack(Tree.Leaf(value)) end
fn pair_impl(value :: Prod<Int,Bool>) -> Prod<Int,Bool> do value end
fn select_impl(packet :: Prod<List<List<Int>>, Prod<Bool, List<Int>>>) -> Prod<Bool, Prod<List<Int>,Int>> do
  Prod.mk(Prod.fst(Prod.snd(packet)), Prod.mk(Prod.snd(Prod.snd(packet)), 3))
end
theorem dummy() do true == true end
proof dummy do refl end
"#;
        let (declarations, _) = run(src).unwrap();
        let mut declarations = declarations.as_slice().to_vec();
        declarations
            .retain(|d| !matches!(d, Declaration::Theorem { id, .. } if id.owner != bi::OWNER));
        let families = declarations
            .iter()
            .filter_map(|d| match d {
                Declaration::Inductive(f) if f.id.owner != bi::OWNER => Some(f),
                _ => None,
            })
            .zip(["Tree", "Packet"])
            .map(|(f, name)| FamilyIds {
                name: name.into(),
                origin: None,
                id: f.id,
                constructors: f.constructors.iter().map(|c| c.id).collect(),
            })
            .collect::<Vec<_>>();
        let definitions = declarations
            .iter()
            .filter_map(|d| match d {
                Declaration::Definition { id, .. } if id.owner != bi::OWNER => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(families.len(), 2);
        assert_eq!(definitions.len(), 6);
        let model = DependentModel {
            declarations,
            definitions,
            families,
        };
        let mut prepared = PreparedImports {
            compiled: NativeImports::default(),
            aliases: String::new(),
            templates: String::new(),
            imports: BTreeMap::new(),
            constructors: BTreeMap::new(),
        };
        for (index, name) in [
            "mirror",
            "mirror_int",
            "mirror_bool",
            "wrap_int",
            "pair_id",
            "select",
        ]
        .into_iter()
        .enumerate()
        {
            prepared
                .imports
                .insert(name.into(), CheckedImport::Function(DefinitionId(index)));
            // Even intentionally bogus display keys cannot influence typing or
            // select an executable definition in the dependent adapter.
            prepared
                .compiled
                .names
                .insert(name.into(), "not a Lean name!".into());
        }
        for (alias, family, arg, variants) in [
            ("Tree", "Tree", None, &["Leaf", "Branch"][..]),
            (
                "IntTree",
                "Tree",
                Some(ModelType::Int),
                &["Leaf", "Branch"][..],
            ),
            (
                "OtherIntTree",
                "Tree",
                Some(ModelType::Int),
                &["Leaf", "Branch"][..],
            ),
            (
                "BoolTree",
                "Tree",
                Some(ModelType::Bool),
                &["Leaf", "Branch"][..],
            ),
            ("IntPacket", "Packet", Some(ModelType::Int), &["mk"][..]),
        ] {
            let ty = if let Some(arg) = arg {
                CheckedImport::Nominal(ModelType::Nominal(NominalType {
                    head: TyCon::new(family),
                    arguments: vec![],
                    model_arguments: vec![ModelArgument::Type(ModelType::List(Box::new(arg)))],
                    abi_name: String::new(),
                    kind: if family == "Tree" {
                        NominalKind::Sum
                    } else {
                        NominalKind::Struct
                    },
                    family: String::new(),
                    key: String::new(),
                }))
            } else {
                CheckedImport::NominalFamily {
                    name: family.into(),
                    origin: None,
                }
            };
            prepared.imports.insert(alias.into(), ty);
            prepared
                .compiled
                .names
                .insert(alias.into(), "not a Lean name!".into());
            for (ordinal, variant) in variants.iter().enumerate() {
                let key = (alias.to_owned(), (*variant).to_owned());
                prepared.constructors.insert(
                    key.clone(),
                    ModelConstructor {
                        family: TyCon::new(family),
                        ordinal,
                        display_family: "unrelated text".into(),
                    },
                );
                prepared.compiled.constructors.insert(
                    key,
                    NativeConstructor {
                        symbol: "not a Lean constructor!".into(),
                        term_alias: None,
                    },
                );
            }
        }
        (prepared, model)
    }

    fn run_imported(source: &str) -> Result<DependentEvidence> {
        let parsed = logic::parse(source).expect("test fixture parses");
        let (prepared, model) = imported_model();
        elaborate_with_model(&parsed.declarations, &prepared, model)
    }

    #[test]
    fn imported_tree_fixture_theorems_and_alias_identity() {
        for source in [
            include_str!("../tests/fixtures/proofs/native_generics/concrete.law"),
            include_str!("../tests/fixtures/proofs/native_generics/parametric.law"),
            r#"logic
theorem aliases(value :: List<Int>) do IntTree.Leaf(value) == OtherIntTree.Leaf(value) end
proof aliases do refl end
theorem aliased_cases(tree :: IntTree) do tree == tree end
proof aliased_cases do cases tree do OtherIntTree.Leaf(_) -> refl; IntTree.Branch(_,_) -> refl end end
theorem tuple_identity(x :: Int, y :: Bool) do pair_id((x,y)) == (x,y) end
proof tuple_identity do refl end
theorem selects_fields(packet :: Prod<List<List<Int>>, Prod<Bool, List<Int>>>) do
  select(packet) == Prod.mk(Prod.fst(Prod.snd(packet)), Prod.mk(Prod.snd(Prod.snd(packet)), 3))
end
proof selects_fields do refl end
"#,
        ] {
            let (declarations, theorems) =
                run_imported(source).unwrap_or_else(|e| panic!("{e}: {source}"));
            replay(declarations, theorems);
        }
    }

    #[test]
    fn imported_aliases_and_invalid_model_fail_closed() {
        for source in [
            "logic
theorem bad(tree :: IntTree) do mirror_bool(tree) == tree end
proof bad do refl end",
            "logic
theorem bad(tree :: IntTree) do tree == tree end
proof bad do cases tree do BoolTree.Leaf(_) -> refl; BoolTree.Branch(_,_) -> refl end end",
            "logic
theorem bad(value :: List<Int>) do IntTree.Leaf(value) == BoolTree.Leaf(value) end
proof bad do refl end",
            "logic
theorem bad(tree :: IntTree) do mirror_int(tree) == tree end
proof bad do refl end",
        ] {
            assert!(
                run_imported(source).is_err(),
                "unexpected acceptance: {source}"
            );
        }
        let (prepared, mut model) = imported_model();
        // Corrupt an otherwise unused definition. The entire model must be
        // checked, not just the reachability slice of the selected theorem.
        let id = model.definitions[4];
        let definition = model
            .declarations
            .iter_mut()
            .find(|d| matches!(d, Declaration::Definition { id: g, .. } if *g == id))
            .unwrap();
        if let Declaration::Definition { body, .. } = definition {
            *body = expr(Node::BoolLit(true)).unwrap();
        }
        let parsed = logic::parse(
            "logic
theorem good() do true == true end
proof good do refl end",
        )
        .unwrap();
        assert!(elaborate_with_model(&parsed.declarations, &prepared, model).is_err());
    }

    #[test]
    fn imported_index_witness_inference_and_indexed_cases() {
        use crate::verify_proof::dependent_model::FamilyIds;
        use crate::verify_proof::model::{ConstructorRef as ModelConstructor, DefinitionId};
        use mesh_typeck::ty::TyCon;
        let (mut prepared, mut model) = imported_model();
        let id = |ordinal| GlobalId {
            owner: [42; 32],
            ordinal,
        };
        let vec_ty = |t: Expr, n: Expr| apps(global(id(0)).unwrap(), [t, n]).unwrap();
        let nat = expr(Node::Nat).unwrap();
        let ty = expr(Node::Sort(1)).unwrap();
        let l = |i| local(i).unwrap();
        let succ = |n| expr(Node::Prim(Primitive::NatSucc, vec![n])).unwrap();
        model
            .declarations
            .push(Declaration::Inductive(InductiveFamily {
                id: id(0),
                parameters: vec![ty.clone()],
                indices: vec![nat.clone()],
                sort: 1,
                constructors: vec![
                    Constructor {
                        id: id(1),
                        fields: vec![],
                        result: vec_ty(l(0), expr(Node::NatLit(0)).unwrap()),
                    },
                    Constructor {
                        id: id(2),
                        fields: vec![nat.clone(), l(1), vec_ty(l(2), l(1))],
                        result: vec_ty(l(3), succ(l(2))),
                    },
                ],
            }));
        // An explicitly typed index-preserving identity, for an adapter
        // test of the actual indexed source proof's motive and congruence.
        let domains = [ty, nat, vec_ty(l(1), l(0))];
        model.declarations.push(Declaration::Definition {
            id: id(3),
            ty: close(&domains, vec_ty(l(2), l(1)), false).unwrap(),
            body: close(&domains, l(0), true).unwrap(),
        });
        let def = DefinitionId(model.definitions.len());
        model.definitions.push(id(3));
        model.families.push(FamilyIds {
            name: "Vec".into(),
            origin: Some("test.Vector".into()),
            id: id(0),
            constructors: vec![id(1), id(2)],
        });
        prepared.imports.insert(
            "Vec".into(),
            CheckedImport::NominalFamily {
                name: "Vec".into(),
                origin: Some("test.Vector".into()),
            },
        );
        prepared
            .imports
            .insert("copy".into(), CheckedImport::Function(def));
        for alias in ["Vec", "copy"] {
            prepared
                .compiled
                .names
                .insert(alias.into(), "ignored".into());
        }
        for (ordinal, variant) in ["Empty", "Push"].into_iter().enumerate() {
            let key = ("Vec".to_owned(), variant.to_owned());
            let mut family = TyCon::new("Vec");
            family.indexed_origin = Some(std::sync::Arc::new("test.Vector".into()));
            prepared.constructors.insert(
                key.clone(),
                ModelConstructor {
                    family,
                    ordinal,
                    display_family: "ignored".into(),
                },
            );
            prepared.compiled.constructors.insert(
                key,
                NativeConstructor {
                    symbol: "ignored".into(),
                    term_alias: None,
                },
            );
        }
        for source in [
            r#"logic
theorem bad(T :: Type, n :: Nat, value :: T, tail :: Vec<T,n>) do
  (Vec.Push(value,tail) : Vec<T,n>) == tail
end
proof bad do refl end
"#,
            r#"logic
theorem bad(T :: Type, values :: Vec<T,0>) do values == values end
proof bad do cases values do Vec.Empty() -> refl; Vec.Push(_,_) -> refl end end
"#,
        ] {
            let parsed = logic::parse(source).unwrap();
            let copy = DependentModel {
                declarations: model.declarations.clone(),
                definitions: model.definitions.clone(),
                families: model.families.clone(),
            };
            assert!(elaborate_with_model(&parsed.declarations, &prepared, copy).is_err());
        }
        let mut parsed = logic::parse(include_str!(
            "../tests/fixtures/proofs/indexed_native/copy.law"
        ))
        .unwrap();
        parsed.declarations.extend(
            logic::parse_body(
                r#"
theorem pushed(T :: Type, n :: Nat, head :: T, tail :: Vec<T,n>) do
  (Vec.Push(head,tail) : Vec<T,Nat.succ(n)>) == Vec.Push(head,tail)
end
proof pushed do refl end
"#,
            )
            .unwrap()
            .declarations,
        );
        let (declarations, theorems) = elaborate_with_model(&parsed.declarations, &prepared, model)
            .unwrap_or_else(|e| panic!("{e}"));
        replay(declarations, theorems);
    }

    // Exact body of replays_indexed_data_dependent_pairs_and_impossible_propositions
    // in e2e_laws.rs, without the surrounding file's logic marker.
    const INDEXED_LAW: &str = r#"
inductive Vector(T :: Type) -> Nat -> Type do
  Empty() -> Vector(T, 0)
  Push(n :: Nat, head :: T, tail :: Vector<T, n>) -> Vector(T, Nat.succ(n))
end

fn packed(T :: Type, element :: T) -> Sigma(fn n :: Nat -> Vector(T, n) end) do
  let vector :: Vector<T, 1> = Vector.Push(0, element, Vector.Empty())
  (1, vector)
end

theorem packs_one(T :: Type, element :: T) do
  Sigma.fst(packed(T, element)) == 1
end
proof packs_one do refl end

inductive Even -> Nat -> Prop do
  Zero() -> Even(0)
  Step(n :: Nat, h :: Even<n>) -> Even(Nat.succ(Nat.succ(n)))
end

theorem one_is_odd(impossible :: Even<1>) do False end
proof one_is_odd do cases impossible do end end
"#;

    #[test]
    fn authored_indexed_pairs_and_impossible_cases_fixture() {
        let (declarations, theorems) = run(INDEXED_LAW).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            theorems.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["one_is_odd", "packs_one"]
        );
        replay(declarations, theorems);
    }

    #[test]
    fn authored_indexed_provisional_signature_is_not_family_admission() {
        // Both signatures are locally well typed under the provisional family
        // binder. Only the final inductive judgment can reject them.
        for (before, after, reason) in [
            (
                "tail :: Vector<T, n>",
                "tail :: Vector<T, n> -> Nat",
                "NonPositiveOccurrence",
            ),
            (
                "Vector(T, Nat.succ(n))",
                "Vector(Nat, Nat.succ(n))",
                "NonUniformParameters",
            ),
        ] {
            let source = INDEXED_LAW.replace(before, after);
            assert_ne!(source, INDEXED_LAW);
            let error = run(&source).err().expect("malformed family must fail");
            assert!(
                error.reason.starts_with("Vector: dependent kernel:")
                    && error.reason.contains(reason),
                "expected final kernel rejection ({reason}), got {error}"
            );
        }
    }

    #[test]
    fn authored_indexed_pairs_and_impossible_cases_fail_closed() {
        for (before, after) in [
            ("(1, vector)", "(2, vector)"),
            ("Vector.Push(0, element", "Vector.Push(1, element"),
            ("Empty() -> Vector(T, 0)", "Empty()"),
            ("Vector(T, Nat.succ(n))", "Vector(T, true)"),
            ("Even<1>", "Even<0>"),
            ("Even<1>", "Even<2>"),
            // No recursive impossibility search: Step could return index 3
            // as far as finite constructor discrimination alone can tell.
            ("Even<1>", "Even<3>"),
            ("Even<1>", "Even<33>"),
            ("impossible :: Even<1>", "n :: Nat, impossible :: Even<n>"),
            ("Even(Nat.succ(Nat.succ(n)))", "Even(Nat.succ(n))"),
            (
                "cases impossible do end",
                "cases impossible do Even.Zero() -> refl end",
            ),
            (
                "cases impossible do end",
                "cases impossible do Even.Zero(n) -> refl; Even.Step(n,h) -> refl end",
            ),
        ] {
            let source = INDEXED_LAW.replace(before, after);
            assert_ne!(source, INDEXED_LAW);
            assert!(run(&source).is_err(), "unexpected acceptance: {source}");
        }
    }

    #[test]
    fn polymorphic_functions_and_quantification() {
        accepts(
            r#"
fn identity(T :: Type, x :: T) -> T do x end
fn make_identity(T :: Type) -> T -> T do fn x :: T -> x end end
theorem application(T :: Type, f :: T -> T, x :: T) do
  identity(T, f(x)) == f(x)
end
proof application do refl end
theorem universal() do forall T :: Type do forall x :: T do make_identity(T)(x) == x end end end
proof universal do intro T do intro x do refl end end end
theorem use(T :: Type, x :: T) do make_identity(T)(x) == x end
proof use do exact universal(T, x) end
theorem premise(P :: Nat -> Prop, h :: P(7)) do P(7) end
proof premise do exact h end
theorem dependent_premise(T :: Type, P :: T -> Prop, x :: T, h :: forall y :: T do P(y) end) do P(x) end
proof dependent_premise do exact h(x) end
theorem implication(T :: Type, x :: T, y :: T) do x == y => x == y end
proof implication do intro h do exact h end end
theorem shadowing(T :: Type, x :: T) do (fn x :: T -> x end)(x) == x end
proof shadowing do refl end
theorem scalar() do (fn x :: Bool -> x end)(true) == true end
proof scalar do refl end
theorem natural() do identity(Nat, 7) == 7 end
proof natural do refl end
"#,
        );
    }

    const CHAIN: &str = r#"
inductive Chain(T :: Type) do
  End()
  Link(head :: T, tail :: Chain<T>)
end
fn copy(T :: Type, chain :: Chain<T>) -> Chain<T> do
  case chain do
    Chain.End() -> Chain.End()
    Chain.Link(head, tail) -> Chain.Link(head, copy(T, tail))
  end
end
"#;

    #[test]
    fn structural_identity_and_constructor_cases() {
        accepts(&format!(
            "{CHAIN}{}",
            r#"
theorem copy_is_identity(T :: Type, chain :: Chain<T>) do copy(T, chain) == chain end
proof copy_is_identity do
  induction chain do
    Chain.Link(head, tail, ih) -> exact congr(Chain.Link(head), ih)
    Chain.End() -> refl
  end
end
theorem reflexive(T :: Type, chain :: Chain<T>) do chain == chain end
proof reflexive do cases chain do Chain.End() -> refl; Chain.Link(_, _) -> refl end end
theorem concrete() do copy(Nat, Chain.Link(7, Chain.End())) == Chain.Link(7, Chain.End()) end
proof concrete do refl end
"#
        ));
    }

    #[test]
    fn propositions_fixture_and_ordered_cross_file_theorem() {
        use super::super::{name_and_span, LineIndex, Location};
        const FIXTURE: &str = include_str!("../tests/fixtures/proofs/propositions.law");
        const USE: &str = r#"logic
theorem copying_twice(T :: Type, chain :: Chain<T>) do
  copy(T, copy(T, chain)) == chain
end
proof copying_twice do
  exact Eq.trans(copy_is_identity(T, copy(T, chain)), copy_is_identity(T, chain))
end
"#;
        // Insert the dependent file first, as lexicographic file ordering may
        // place it before its declarations. Program owns dependency ordering.
        let mut program = Program::default();
        for (path, source) in [("a-use.law", USE), ("z-propositions.law", FIXTURE)] {
            let parsed = logic::parse(source).expect("fixture parses");
            assert!(parsed.imports.is_empty());
            let lines = LineIndex::new(source);
            for decl in parsed.declarations {
                let (name, span) = name_and_span(&decl);
                let name = name.to_owned();
                let location = Location::new(path, &lines, span);
                let table = if matches!(decl, SourceDecl::Proof { .. }) {
                    &mut program.proofs
                } else {
                    &mut program.specifications
                };
                assert!(table.insert(name, (decl, location)).is_none());
            }
        }
        let (declarations, theorems) =
            evidence(&program).unwrap_or_else(|e| panic!("{}", e.reason));
        assert_eq!(
            theorems.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "copy_is_identity",
                "copying_twice",
                "invariant_has_witness",
                "preserves_equality"
            ]
        );
        replay(declarations, theorems);
    }

    #[test]
    fn logical_constructors_and_transport() {
        accepts(
            r#"
fn identity(x :: Nat) -> Nat do x end
theorem exists_and(P :: Nat -> Prop, h :: P(7)) do
  exists x :: Nat do P(x) && True end
end
proof exists_and do witness 7 do split do exact h, exact True.intro end end end
theorem choose_left(P :: Prop, h :: P) do P || False end
proof choose_left do left do exact h end end
theorem choose_right(P :: Prop, h :: P) do False || P end
proof choose_right do right do exact h end end
theorem project(P :: Prop, Q :: Prop, h :: And(P,Q)) do P end
proof project do exact And.left(h) end
theorem empty(P :: Prop, h :: False) do P end
proof empty do exact False.elim(h) end
theorem reverse(T :: Type, x :: T, y :: T, h :: x == y) do y == x end
proof reverse do exact Eq.symm(h) end
theorem congruence(T :: Type, P :: T -> Prop, x :: T, y :: T, h :: x == y, hy :: P(y)) do P(x) end
proof congruence do rewrite h do exact hy end end
theorem under_binder(x :: Nat, y :: Nat, h :: x == y) do forall z :: Nat do z == x => z == y end end
proof under_binder do rewrite h do intro z do intro hz do exact hz end end end end
theorem compound(x :: Nat, y :: Nat, f :: Nat -> Nat, h :: f(x) == y) do f(x) == y end
proof compound do rewrite h do refl end end
theorem changed(x :: Nat) do identity(x) == x end
proof changed do change x == x do refl end end
theorem unfolded(x :: Nat) do identity(x) == x end
proof unfolded do unfold identity do refl end end
"#,
        );
    }

    #[test]
    fn generic_builtins_and_list_induction() {
        accepts(
            r#"
fn singleton(T :: Type, x :: T) -> List<T> do List.cons(x,List.nil) end
fn pair(T :: Type, x :: T, y :: Nat) -> Prod<T,Nat> do (x,y) end
fn pack(T :: Type, P :: T -> Type, x :: T, y :: P(x)) -> Sigma(T,P) do Sigma.mk(x,y) end
fn subtype(T :: Type, P :: T -> Prop, x :: T, h :: P(x)) -> Subtype(T,P) do Subtype.mk(x,h) end
theorem fst(T :: Type, x :: T) do Prod.fst(pair(T,x,0)) == x end
proof fst do refl end
theorem snd(T :: Type, P :: T -> Type, x :: T, y :: P(x)) do Sigma.snd(pack(T,P,x,y)) == y end
proof snd do refl end
theorem property(T :: Type, P :: T -> Prop, x :: T, h :: P(x)) do P(Subtype.val(subtype(T,P,x,h))) end
proof property do exact Subtype.property(subtype(T,P,x,h)) end
theorem length(T :: Type, x :: T) do List.length(singleton(T,x)) == 1 end
proof length do refl end
theorem append_nil(T :: Type, xs :: List<T>) do List.append(xs,List.nil) == xs end
proof append_nil do
  induction xs do
    List.nil() -> refl
    List.cons(head,tail,ih) -> exact congr(List.cons(head),ih)
  end
end
"#,
        );
    }

    #[test]
    fn dependent_rejection_diagnostics_distinguish_the_proof_phase() {
        for source in [
            "theorem t() do 1 == 2 end\nproof t do refl end",
            "theorem t() do 1 == 2 end\nproof t do change 1 == 1 do refl end end",
            "theorem t(x :: Nat,y :: Nat,h :: x == y) do 1 == 1 end\nproof t do rewrite h do refl end end",
            "theorem t() do 1 == 1 end\nproof t do rewrite True.intro do refl end end",
            "theorem t(xs :: List<Nat>) do List.append(xs,List.nil) == xs end\nproof t do induction xs do List.nil() -> refl; List.cons(h,t,ih) -> exact ih end end",
        ] {
            let error = run(source).err().expect("invalid evidence must be rejected");
            assert_eq!(error.code(), Code::ProofRejected, "{source}: {error}");
        }
        for source in [
            "theorem t() do true == 1 end\nproof t do refl end",
            "fn malformed() -> Nat do true end\ntheorem t() do 1 == 1 end\nproof t do refl end",
        ] {
            let error = run(source).err().expect("unsupported declaration");
            assert_eq!(error.code(), Code::LawUnsupported, "{source}: {error}");
        }
        for error in [
            CheckError::StepLimit,
            CheckError::DepthLimit,
            CheckError::SizeLimit,
        ] {
            assert_eq!(kernel_error(error).in_proof().code(), Code::LawUnsupported);
        }
    }

    #[test]
    fn open_goals_are_unverified_not_unsupported() {
        let checked = "theorem t(T :: Type) do forall x :: T do x == x end end\nproof t do intro x do refl end end";
        accepts(checked);
        for source in [
            "theorem t() do 1 == 1 end\nproof t do goal end",
            &checked.replace("refl", "goal"),
        ] {
            let error = run(source).err().expect("open proof must not check");
            assert_eq!(error.code(), Code::LawUnverified, "{source}: {error}");
            assert!(error.reason.contains("open Mesh proof goal: ⊢"));
        }
    }

    #[test]
    fn rejects_invalid_logical_evidence() {
        for source in [
            "theorem t() do False end\nproof t do exact True.intro end",
            "theorem t() do True && False end\nproof t do split do exact True.intro, exact True.intro end end",
            "theorem t() do False || True end\nproof t do left do exact True.intro end end",
            "theorem t() do True || False end\nproof t do right do exact True.intro end end",
            "theorem t(P :: Nat -> Prop,h :: P(7)) do exists x :: Nat do P(x) end end\nproof t do witness 8 do exact h end end",
            "theorem t() do 1 == 2 end\nproof t do change 1 == 1 do refl end end",
            "theorem t(x :: Nat,y :: Nat,z :: Nat,w :: Nat,p :: x == y,q :: z == w) do x == w end\nproof t do exact Eq.trans(p,q) end",
            "theorem t(x :: Nat,y :: Nat,h :: x == y) do 1 == 2 end\nproof t do rewrite h do refl end end",
            "theorem t(P :: Nat -> Prop, x :: Nat, y :: Nat, h :: x == y, hx :: P(x)) do P(y) end\nproof t do rewrite h do exact hx end end",
            "theorem t(P :: Prop, h :: P) do P end\nproof t do unfold P do exact h end end",
            "theorem t(xs :: List<Nat>) do List.length(xs) == 0 end\nproof t do induction xs do List.nil() -> refl; List.cons(h,t,ih) -> refl end end",
            "theorem t() do 1 == 1 end\nproof t do exact Eq.symm(Eq.refl(true)) end",
        ] {
            assert!(run(source).is_err(), "unexpected acceptance: {source}");
        }
    }

    #[test]
    fn rejects_invalid_or_unsupported_source() {
        for source in [
            "theorem t(T :: Type, x :: T, y :: T) do x == y end\nproof t do refl end",
            "theorem t(T :: Type, x :: T) do x == x end\nproof t do exact x end",
            "theorem t() do true == 1 end\nproof t do refl end",
            "theorem t() do (true : Nat) == 1 end\nproof t do refl end",
            "theorem t(T :: Type) do T == Type end\nproof t do refl end",
            "theorem t() do Nat end\nproof t do refl end",
            "theorem t(T :: Type, f :: T -> T) do f(true) == f(true) end\nproof t do refl end",
            "theorem t(T :: Type, x :: T, y :: T, h :: x == y) do y == x end\nproof t do exact h end",
            "theorem t() do exists x :: Nat do x == 1 end end\nproof t do witness 0 do refl end end",
            "theorem t() do 1 == 1 end\nproof t do goal end",
            "theorem t() do 1 == 1 end",
            "proof missing do refl end",
            "fn loop(x :: Nat) -> Nat do loop(x) end\ntheorem t() do loop(0) == 0 end\nproof t do refl end",
            "inductive Bad do Make(f :: Bad -> Nat) end\ntheorem t() do 1 == 1 end\nproof t do refl end",
        ] {
            assert!(run(source).is_err(), "unexpected acceptance: {source}");
        }
        for (claim, proof) in [
            ("chain == chain", "cases chain do Chain.End() -> refl end"),
            (
                "chain == chain",
                "cases chain do Chain.End() -> refl; Chain.End() -> refl end",
            ),
            (
                "chain == chain",
                "induction chain do Chain.End() -> refl; Chain.Link(h,t) -> refl end",
            ),
            (
                "chain == Chain.End()",
                "induction chain do Chain.End() -> refl; Chain.Link(h,t,ih) -> refl end",
            ),
        ] {
            let source = format!("{CHAIN}\ntheorem t(T :: Type, chain :: Chain<T>) do {claim} end\nproof t do {proof} end");
            assert!(run(&source).is_err(), "unexpected acceptance: {source}");
        }
        for call in [
            "copy(T, chain)",
            "copy(Nat, tail)",
            "copy(T, Chain.Link(head, tail))",
        ] {
            let bad_recursion = CHAIN.replace("copy(T, tail)", call);
            assert!(
                run(&format!(
                    "{bad_recursion}\ntheorem t() do 1 == 1 end\nproof t do refl end"
                ))
                .is_err(),
                "unexpected acceptance of {call}"
            );
        }
    }
}
