//! Authored contextual result proofs over a single admitted executable model.
//! Both backends use the same conservative, total model/proof subset. Neither
//! admission, translation nor evidence construction is proof acceptance.

use super::dependent_model;
use super::model::{
    AdmittedContextualResult, ConstructorRef, DefinitionId, DefinitionScope, FamilyDefinition,
    ModelSession, ModelType, NominalKind, Pattern, PatternKind, Term, TermKind,
};
use super::Settings;
use crate::verify_solver::{EncodingError, Verdict};
use mesh_codegen::mir::MirFunction;
use mesh_diagnostics::Code;
use mesh_parser::law::ProofTerm;
use mesh_verify_core::dependent::{
    check_environment, Budget, CheckError, CheckedDeclarations, Declaration, Expr, GlobalId,
    Limits, Node,
};
use mesh_verify_core::dependent_replay::CHECK_STEPS;
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, EncodingError>;

fn unsupported(reason: impl std::fmt::Display) -> EncodingError {
    EncodingError::new(
        Code::LawUnverified,
        format!("Checked contextual nominal proof-model admission succeeded; contextual authored result proof is unsupported: {reason}"),
    )
}

struct Subset<'a> {
    selected: &'a BTreeSet<String>,
    families: &'a [FamilyDefinition],
}

impl Subset<'_> {
    fn family(&self, name: &str) -> Option<&FamilyDefinition> {
        if !self.selected.contains(name) {
            return None;
        }
        self.families.iter().find(|f| f.name == name)
    }

    fn field_type(ty: &ModelType) -> bool {
        match ty {
            ModelType::Int | ModelType::Bool => true,
            ModelType::Tuple(fields) => fields.len() >= 2 && fields.iter().all(Self::field_type),
            _ => false,
        }
    }

    fn nullary_family(&self, ty: &ModelType) -> Option<&FamilyDefinition> {
        let ModelType::Nominal(n) = ty else {
            return None;
        };
        let family = self.family(&n.head.name)?;
        (self.ty(ty)
            && n.kind == NominalKind::Sum
            && n.family == family.display_family
            && family.origin.is_none()
            && family.parameters.is_empty()
            && family.index_positions.is_empty()
            && !family.constructors.is_empty()
            && family.constructors.iter().all(|c| {
                c.fields.is_empty() && c.index_parameters.is_empty() && c.indexed_result.is_none()
            }))
        .then_some(family)
    }

    fn ty(&self, ty: &ModelType) -> bool {
        match ty {
            ModelType::Int | ModelType::Bool => true,
            ModelType::Tuple(fields) => fields.len() >= 2 && fields.iter().all(|t| self.ty(t)),
            ModelType::Nominal(n) => {
                n.head.indexed_origin.is_none()
                    && n.arguments.is_empty()
                    && n.model_arguments.is_empty()
                    && self.family(&n.head.name).is_some_and(|f| f.kind == n.kind)
            }
            _ => false,
        }
    }

    fn constructor(&self, c: &ConstructorRef, arity: usize) -> bool {
        c.family.indexed_origin.is_none()
            && self
                .family(&c.family.name)
                .and_then(|f| f.constructors.get(c.ordinal))
                .is_some_and(|ctor| ctor.fields.len() == arity)
    }

    // Only flat, exhaustive matches or a single irrefutable pattern are in
    // this initial proof slice. A nested field pattern must be irrefutable.
    // Do not rely on a backend's treatment of a partial pattern matrix.
    fn irrefutable(&self, pattern: &Pattern) -> bool {
        if !self.ty(&pattern.ty) {
            return false;
        }
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Bind(_) => true,
            PatternKind::Alias(_, inner) => self.irrefutable(inner),
            PatternKind::Tuple(fields) => {
                matches!(&pattern.ty, ModelType::Tuple(types) if types.len() == fields.len())
                    && fields.iter().all(|p| self.irrefutable(p))
            }
            PatternKind::Constructor(c, fields) => {
                matches!(&pattern.ty, ModelType::Nominal(n) if n.head == c.family)
                    && self
                        .family(&c.family.name)
                        .is_some_and(|f| f.constructors.len() == 1)
                    && self.constructor(c, fields.len())
                    && fields.iter().all(|p| self.irrefutable(p))
            }
            _ => false,
        }
    }

    fn total_match(&self, subject: &Term, arms: &[(Pattern, Term)]) -> bool {
        self.flat_total_match(subject, arms) || self.nullary_payload_match(subject, arms)
    }

    // Each outer constructor is covered either by one irrefutable pattern or
    // by all tags of its single, direct nullary-enum payload. Do not admit
    // overlapping, partial, multi-column or deeper refutable patterns.
    fn nullary_payload_match(&self, subject: &Term, arms: &[(Pattern, Term)]) -> bool {
        let ModelType::Nominal(n) = &subject.ty else {
            return false;
        };
        let Some(family) = self.family(&n.head.name) else {
            return false;
        };
        if n.kind != NominalKind::Sum || n.family != family.display_family {
            return false;
        }
        let mut groups = BTreeMap::<usize, Vec<&[Pattern]>>::new();
        for (pattern, _) in arms {
            let PatternKind::Constructor(c, fields) = &pattern.kind else {
                return false;
            };
            if pattern.ty != subject.ty
                || c.family != n.head
                || c.display_family != family.display_family
                || !self.constructor(c, fields.len())
                || !family.constructors[c.ordinal]
                    .fields
                    .iter()
                    .zip(fields)
                    .all(|((_, ty), field)| *ty == field.ty)
            {
                return false;
            }
            groups.entry(c.ordinal).or_default().push(fields);
        }
        family
            .constructors
            .iter()
            .enumerate()
            .all(|(ordinal, ctor)| {
                let Some(group) = groups.get(&ordinal) else {
                    return false;
                };
                if group.len() == 1 && group[0].iter().all(|p| self.irrefutable(p)) {
                    return true;
                }
                let [(_, ty)] = ctor.fields.as_slice() else {
                    return false;
                };
                let Some(inner) = self.nullary_family(ty) else {
                    return false;
                };
                let ModelType::Nominal(inner_ty) = ty else {
                    return false;
                };
                let mut tags = BTreeSet::new();
                group.iter().all(|fields| {
                    let [p] = *fields else {
                        return false;
                    };
                    matches!(&p.kind, PatternKind::Constructor(c, fs)
                    if p.ty == *ty && c.family == inner_ty.head
                        && c.display_family == inner.display_family
                        && fs.is_empty() && self.constructor(c, 0)
                        && tags.insert(c.ordinal))
                }) && tags.len() == inner.constructors.len()
            })
    }

    fn flat_total_match(&self, subject: &Term, arms: &[(Pattern, Term)]) -> bool {
        if let [(p, _)] = arms {
            if p.ty == subject.ty && self.irrefutable(p) {
                return true;
            }
        }
        let count = match &subject.ty {
            ModelType::Bool => 2,
            ModelType::Nominal(n) => match self.family(&n.head.name) {
                Some(f) => f.constructors.len(),
                None => return false,
            },
            _ => return false,
        };
        if count == 0 || arms.len() != count {
            return false;
        }
        let mut tags = BTreeSet::new();
        for (p, _) in arms {
            if p.ty != subject.ty {
                return false;
            }
            let tag = match (&subject.ty, &p.kind) {
                (ModelType::Bool, PatternKind::Bool(b)) => usize::from(*b),
                (ModelType::Nominal(n), PatternKind::Constructor(c, fields))
                    if n.head == c.family
                        && self.constructor(c, fields.len())
                        && fields.iter().all(|p| self.irrefutable(p)) =>
                {
                    c.ordinal
                }
                _ => return false,
            };
            if !tags.insert(tag) {
                return false;
            }
        }
        tags.len() == count
    }

    fn term(&self, term: &Term, current: usize, predicate: bool) -> Result<()> {
        let valid = || -> Result<bool> {
            if !self.ty(&term.ty) {
                return Ok(false);
            }
            let children = |terms: &[Term]| -> Result<()> {
                for t in terms {
                    self.term(t, current, predicate)?;
                }
                Ok(())
            };
            use TermKind::*;
            // The premise digest binds only the closed source declaration;
            // reject any admitted dependency, constructor or pattern match
            // outside the initial scalar/projection/let/conditional fragment.
            if predicate
                && !matches!(
                    &term.kind,
                    Bool(_)
                        | Int(_)
                        | Local(_)
                        | Unary(..)
                        | Binary(..)
                        | If(..)
                        | Let(..)
                        | Block(_)
                        | Field { .. }
                )
            {
                return Ok(false);
            }
            Ok(match &term.kind {
                Bool(_) | Int(_) | Local(_) => true,
                Unary(_, t) | TupleSize(t, _) | TupleField(t, _) => {
                    self.term(t, current, predicate)?;
                    true
                }
                // The existing checked BinaryOperator inventory has only
                // wrapping Int arithmetic, signed comparisons and Bool ops.
                // No division, remainder or other partial operation.
                Binary(op, l, r) => {
                    use super::model::BinaryOperator::*;
                    self.term(l, current, predicate)?;
                    self.term(r, current, predicate)?;
                    match (op, &l.ty, &r.ty) {
                        (Eq | NotEq, ModelType::Bool, ModelType::Bool)
                        | (Eq | NotEq, ModelType::Int, ModelType::Int)
                        | (And | Or, ModelType::Bool, ModelType::Bool)
                        | (
                            Add | Sub | Mul | SignedLt | SignedGt | SignedLe | SignedGe,
                            ModelType::Int,
                            ModelType::Int,
                        ) => true,
                        _ => false,
                    }
                }
                If(c, y, n) => {
                    self.term(c, current, predicate)?;
                    self.term(y, current, predicate)?;
                    self.term(n, current, predicate)?;
                    true
                }
                Let(_, v, body) => {
                    self.term(v, current, predicate)?;
                    self.term(body, current, predicate)?;
                    true
                }
                Block(ts) => {
                    children(ts)?;
                    !ts.is_empty()
                }
                Tuple(ts) => {
                    children(ts)?;
                    ts.len() >= 2
                }
                Construct(c, ts) => {
                    children(ts)?;
                    self.constructor(c, ts.len())
                }
                Struct {
                    constructor,
                    bindings,
                    fields,
                } => {
                    for (_, initializer) in bindings {
                        self.term(initializer, current, predicate)?;
                    }
                    children(fields)?;
                    self.constructor(constructor, fields.len())
                }
                Field {
                    object,
                    constructor,
                    field,
                    arity,
                    ..
                } => {
                    self.term(object, current, predicate)?;
                    self.constructor(constructor, *arity) && *field < *arity
                }
                Match(subject, arms) => {
                    self.term(subject, current, predicate)?;
                    for (_, body) in arms {
                        self.term(body, current, predicate)?;
                    }
                    self.total_match(subject, arms)
                }
                Call {
                    definition,
                    arguments,
                    ..
                } => {
                    children(arguments)?;
                    definition.0 < current
                }
                Unit | List(_) | Concat(..) | DependentMatch { .. } | Recur { .. } => false,
            })
        };
        match valid() {
            Ok(true) => Ok(()),
            Ok(false) => {
                let mut error = unsupported("term outside the total concrete model subset");
                error.location = term.location;
                Err(error)
            }
            Err(mut error) => {
                error.location = error.location.or(term.location);
                Err(error)
            }
        }
    }

    // Predicate admission can precede target model admission. In that
    // case only the families actually needed by the predicate are loaded,
    // but each must satisfy the same concrete public subset.
    fn check_families(&self) -> Result<()> {
        for f in self.families {
            if !self.selected.contains(&f.name)
                || f.origin.is_some()
                || !f.parameters.is_empty()
                || !f.index_positions.is_empty()
                || f.constructors.is_empty()
                || f.constructors.iter().any(|c| {
                    !c.index_parameters.is_empty()
                        || c.indexed_result.is_some()
                        || c.fields.iter().any(|(_, t)| {
                            !Self::field_type(t)
                                && !(f.kind == NominalKind::Sum && self.nullary_family(t).is_some())
                        })
                })
            {
                return Err(unsupported(
                    "family outside the selected concrete public subset",
                ));
            }
        }
        Ok(())
    }

    fn check(&self, session: &ModelSession<'_>) -> Result<()> {
        if self.families.len() != self.selected.len() {
            return Err(unsupported(
                "selected family inventory disagrees with admitted model",
            ));
        }
        self.check_families()?;
        // The earlier project-model digest checks scope, order and identity
        // bounds. Check every retained body, not only root signatures or the
        // parts of expressions that survive evaluation.
        for (i, d) in session.definitions().iter().enumerate() {
            if d.scope == DefinitionScope::Parametric
                || !d.rigid_parameters.is_empty()
                || !d.rigid_kinds.is_empty()
                || !d.recursive_aliases.is_empty()
                || d.decreasing_parameter.is_some()
                || !d
                    .params
                    .iter()
                    .chain(std::iter::once(&d.result))
                    .all(|t| self.ty(t))
            {
                return Err(unsupported(
                    "definition outside the concrete nonrecursive subset",
                ));
            }
            self.term(&d.body, i, false)?;
        }
        Ok(())
    }
}

/// Check the entire actual lowered predicate, including discarded values.
/// This is admission only, not evidence of any theorem or premise truth.
pub(super) fn check_predicate(
    session: &ModelSession<'_>,
    selected: &BTreeSet<String>,
    id: DefinitionId,
) -> Result<()> {
    let definition = session
        .definitions()
        .get(id.0)
        .ok_or_else(|| unsupported("missing admitted predicate"))?;
    if definition.scope != DefinitionScope::Project
        || definition.result != ModelType::Bool
        || definition.decreasing_parameter.is_some()
        || !definition.rigid_parameters.is_empty()
        || !definition.rigid_kinds.is_empty()
        || !definition.recursive_aliases.is_empty()
    {
        return Err(unsupported(
            "predicate outside the concrete nonrecursive subset",
        ));
    }
    let subset = Subset {
        selected,
        families: session.family_definitions(),
    };
    subset.check_families()?;
    if !definition.params.iter().all(|ty| subset.ty(ty)) {
        return Err(unsupported(
            "predicate parameter outside the concrete model subset",
        ));
    }
    subset.term(&definition.body, id.0, true)
}

enum AuthoredProof {
    Refl,
    PremiseFalse,
    Cases(usize, Box<AuthoredProof>, Box<AuthoredProof>),
}

fn elaborate(
    proof: &ProofTerm,
    names: &[&str],
    available: &mut [bool],
    has_premise: bool,
    remaining: &mut usize,
) -> Result<AuthoredProof> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or_else(|| unsupported("authored proof size limit"))?;
    match proof {
        ProofTerm::Refl => Ok(AuthoredProof::Refl),
        ProofTerm::PremiseFalse if has_premise => Ok(AuthoredProof::PremiseFalse),
        ProofTerm::PremiseFalse => Err(unsupported("premise_false requires a checked premise")),

        ProofTerm::Cases {
            variable,
            on_false,
            on_true,
        } => {
            let index = names
                .iter()
                .position(|name| *name == variable.as_str())
                .filter(|i| available[*i])
                .ok_or_else(|| unsupported("cases requires an available Bool parameter"))?;
            available[index] = false;
            let no = elaborate(on_false, names, available, has_premise, remaining)?;
            let yes = elaborate(on_true, names, available, has_premise, remaining)?;
            available[index] = true;
            Ok(AuthoredProof::Cases(index, Box::new(no), Box::new(yes)))
        }
        _ => Err(unsupported(
            "only authored refl and Bool cases are supported",
        )),
    }
}

fn prepare(
    session: &ModelSession<'_>,
    admitted: &AdmittedContextualResult,
    expected: &MirFunction,
    proof: &ProofTerm,
) -> Result<AuthoredProof> {
    let model = &admitted.model;
    let definitions = session.definitions();
    let actual = definitions
        .get(model.actual.0)
        .ok_or_else(|| unsupported("missing actual root"))?;
    let expected_def = definitions
        .get(model.expected.0)
        .ok_or_else(|| unsupported("missing expected root"))?;
    if model.actual.0 >= model.expected.0
        || model.expected.0 + 1 != definitions.len()
        || actual.scope != DefinitionScope::Project
        || expected_def.scope != DefinitionScope::StandaloneLaw
        || actual.display_name != "mesh_actual"
        || expected_def.display_name != "mesh_expected"
        || actual.params != model.parameter_models
        || expected_def.params != model.parameter_models
        || actual.result != admitted.result
        || expected_def.result != admitted.result
        || expected.params.len() != model.parameter_models.len()
    {
        return Err(unsupported(
            "admitted root signatures, order or scopes disagree",
        ));
    }
    if let Some(id) = admitted.premise {
        let predicate = definitions
            .get(id.0)
            .ok_or_else(|| unsupported("missing premise root"))?;
        if id.0 >= model.actual.0
            || predicate.params != model.parameter_models
            || predicate.result != ModelType::Bool
            || predicate.checked_source.is_none()
        {
            return Err(unsupported(
                "admitted predicate identity or signature disagrees",
            ));
        }
        check_predicate(session, &admitted.selected, id)?;
    }
    Subset {
        selected: &admitted.selected,
        families: session.family_definitions(),
    }
    .check(session)?;
    let names: Vec<_> = expected
        .params
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(unsupported("duplicate authored parameter name"));
    }
    let mut available: Vec<_> = model
        .parameter_models
        .iter()
        .map(|ty| *ty == ModelType::Bool)
        .collect();
    elaborate(
        proof,
        &names,
        &mut available,
        admitted.premise.is_some(),
        &mut 1024,
    )
}

pub(crate) fn check_reference(
    session: &ModelSession<'_>,
    admitted: AdmittedContextualResult,
    expected: &MirFunction,
    proof: &ProofTerm,
    settings: Settings<'_>,
) -> Result<Verdict> {
    prepare(session, &admitted, expected, proof)?;
    let predicate = admitted
        .premise
        .map(|id| session.definitions()[id.0].display_name.as_str());
    super::check_model_with_premise(admitted.model, expected, proof, predicate, settings)
}

fn kernel_error(error: CheckError) -> EncodingError {
    unsupported(format!("dependent kernel: {error:?}"))
}

fn theorem_error(error: CheckError) -> EncodingError {
    fn mismatch(e: &CheckError) -> bool {
        match e {
            CheckError::TypeMismatch => true,
            CheckError::InDeclaration(_, cause) => mismatch(cause),
            _ => false,
        }
    }
    if mismatch(&error) {
        EncodingError::new(
            Code::ProofRejected,
            format!("native contextual result proof did not check: {error:?}"),
        )
    } else {
        kernel_error(error)
    }
}

fn node(n: Node) -> Result<Expr> {
    Expr::new(n).map_err(kernel_error)
}

fn local(index: usize) -> Result<Expr> {
    node(Node::Local(
        u32::try_from(index).map_err(|_| unsupported("binder index limit"))?,
    ))
}

fn apply(id: GlobalId, args: &[Expr]) -> Result<Expr> {
    let mut f = node(Node::Global(id))?;
    for arg in args {
        f = node(Node::App(f, arg.clone()))?;
    }
    Ok(f)
}

struct Goal {
    actual: GlobalId,
    expected: GlobalId,
    premise: Option<GlobalId>,
    carrier: Expr,
    domains: Vec<Expr>,
}

impl Goal {
    // All parameter domains are closed, concrete types. In a split motive
    // the new Bool binder is innermost (index 0); the other original
    // parameters retain their order and shift by exactly one. Branches
    // substitute literals without changing the surrounding lambda scope.
    fn arguments(
        &self,
        fixed: &[Option<bool>],
        split: Option<usize>,
        depth: usize,
    ) -> Result<Vec<Expr>> {
        fixed
            .iter()
            .enumerate()
            .map(|(i, value)| {
                if split == Some(i) {
                    local(depth)
                } else if let Some(b) = value {
                    node(Node::BoolLit(*b))
                } else {
                    local(self.domains.len() - 1 - i + usize::from(split.is_some()) + depth)
                }
            })
            .collect()
    }

    fn equality(&self, fixed: &[Option<bool>], split: Option<usize>, depth: usize) -> Result<Expr> {
        let args = self.arguments(fixed, split, depth)?;
        node(Node::Eq(
            self.carrier.clone(),
            apply(self.actual, &args)?,
            apply(self.expected, &args)?,
        ))
    }

    fn hypothesis(&self, fixed: &[Option<bool>], split: Option<usize>) -> Result<Expr> {
        let predicate = self
            .premise
            .ok_or_else(|| unsupported("missing premise root"))?;
        node(Node::Eq(
            node(Node::Bool)?,
            apply(predicate, &self.arguments(fixed, split, 0)?)?,
            node(Node::BoolLit(true))?,
        ))
    }

    fn obligation(&self, fixed: &[Option<bool>], split: Option<usize>) -> Result<Expr> {
        if self.premise.is_some() {
            node(Node::Pi(
                self.hypothesis(fixed, split)?,
                self.equality(fixed, split, 1)?,
            ))
        } else {
            self.equality(fixed, split, 0)
        }
    }

    fn leaf(&self, fixed: &[Option<bool>], evidence: Expr) -> Result<Expr> {
        if self.premise.is_some() {
            node(Node::Lam(self.hypothesis(fixed, None)?, evidence))
        } else {
            Ok(evidence)
        }
    }

    fn evidence(&self, proof: &AuthoredProof, fixed: &mut [Option<bool>]) -> Result<Expr> {
        match proof {
            AuthoredProof::Refl => {
                let args = self.arguments(fixed, None, usize::from(self.premise.is_some()))?;
                // The evidence is a reflexivity term. Its *required type* is
                // always the equality of the distinct admitted root applications.
                self.leaf(
                    fixed,
                    node(Node::Refl(self.carrier.clone(), apply(self.actual, &args)?))?,
                )
            }
            AuthoredProof::PremiseFalse => {
                if self.premise.is_none() {
                    return Err(unsupported("premise_false requires a checked premise"));
                }
                let boolean = node(Node::Bool)?;
                let no = node(Node::BoolLit(false))?;
                let yes = node(Node::BoolLit(true))?;
                // In the premise lambda, h is local 0. The discriminator
                // binds another Bool, so Q's live source arguments shift by
                // two. Transport checks h against false = true itself.
                let discriminator = node(Node::Lam(
                    boolean.clone(),
                    node(Node::BoolEliminate {
                        motive_sort: 1,
                        motive: node(Node::Lam(boolean.clone(), node(Node::Sort(0))?))?,
                        subject: local(0)?,
                        on_false: node(Node::Eq(boolean.clone(), no.clone(), no.clone()))?,
                        on_true: self.equality(fixed, None, 2)?,
                    })?,
                ))?;
                self.leaf(
                    fixed,
                    node(Node::Transport(
                        boolean.clone(),
                        no.clone(),
                        yes,
                        discriminator,
                        local(0)?,
                        node(Node::Refl(boolean, no))?,
                    ))?,
                )
            }
            AuthoredProof::Cases(index, no, yes) => {
                if fixed[*index].is_some() {
                    return Err(unsupported("repeated Bool case refinement"));
                }
                let subject = local(self.domains.len() - 1 - *index)?;
                let motive = node(Node::Lam(
                    node(Node::Bool)?,
                    self.obligation(fixed, Some(*index))?,
                ))?;
                fixed[*index] = Some(false);
                let on_false = self.evidence(no, fixed)?;
                fixed[*index] = Some(true);
                let on_true = self.evidence(yes, fixed)?;
                fixed[*index] = None;
                node(Node::BoolEliminate {
                    motive_sort: 0,
                    motive,
                    subject,
                    on_false,
                    on_true,
                })
            }
        }
    }

    fn close(&self, mut term: Expr, lambda: bool) -> Result<Expr> {
        for domain in self.domains.iter().rev() {
            term = node(if lambda {
                Node::Lam(domain.clone(), term)
            } else {
                Node::Pi(domain.clone(), term)
            })?;
        }
        Ok(term)
    }
}

pub(crate) struct NativeEvidence {
    pub(crate) checked: CheckedDeclarations,
    pub(crate) theorem: GlobalId,
}

// Return evidence only after the real translated definitions and the complete
// authored theorem have checked. A single budget covers both prefix checks
// (translate currently checks its output) and the appended theorem.
pub(crate) fn native_evidence(
    session: &ModelSession<'_>,
    admitted: &AdmittedContextualResult,
    expected: &MirFunction,
    proof: &ProofTerm,
) -> Result<NativeEvidence> {
    let proof = prepare(session, admitted, expected, proof)?;
    let mut budget = Budget::new(Limits {
        steps: CHECK_STEPS,
        ..Limits::default()
    })
    .map_err(kernel_error)?;
    let model = dependent_model::translate(session, &mut budget).map_err(|mut error| {
        error.code = Code::LawUnverified;
        error
    })?;
    let root = |index: usize| {
        model
            .definitions
            .get(index)
            .copied()
            .ok_or_else(|| unsupported("missing translated root"))
    };
    let actual = root(admitted.model.actual.0)?;
    let expected = root(admitted.model.expected.0)?;
    let premise = admitted.premise.map(|id| root(id.0)).transpose()?;
    if actual == expected
        || actual.owner != expected.owner
        || premise.is_some_and(|p| p == actual || p == expected || p.owner != actual.owner)
    {
        return Err(unsupported("translated root identities disagree"));
    }
    let domains = admitted
        .model
        .parameter_models
        .iter()
        .map(|ty| model.model_type(ty, &[], &[]))
        .collect::<Result<Vec<_>>>()
        .map_err(|mut error| {
            error.code = Code::LawUnverified;
            error
        })?;
    let carrier = model
        .model_type(&admitted.result, &[], &[])
        .map_err(|mut error| {
            error.code = Code::LawUnverified;
            error
        })?;
    let goal = Goal {
        actual,
        expected,
        premise,
        carrier,
        domains,
    };
    let mut fixed = vec![None; goal.domains.len()];
    let proposition = goal.close(goal.obligation(&fixed, None)?, false)?;
    let evidence = goal.close(goal.evidence(&proof, &mut fixed)?, true)?;
    let theorem = GlobalId {
        owner: expected.owner,
        ordinal: expected
            .ordinal
            .checked_add(1)
            .ok_or_else(|| unsupported("theorem identity limit"))?,
    };
    let declaration = Declaration::Theorem {
        id: theorem,
        proposition,
        evidence,
    };
    let mut env = check_environment(&model.declarations, &mut budget).map_err(kernel_error)?;
    env.append(&declaration, &mut budget)
        .map_err(theorem_error)?;
    Ok(NativeEvidence {
        checked: env.into_checked_declarations(),
        theorem,
    })
}
