//! Elaboration of admitted concrete list result laws. The list core checks
//! types, termination and proof evidence independently of MIR provenance and
//! the reference rendering. No Lean spelling or structural-origin annotation
//! is interpreted as proof evidence.

#[cfg(test)]
use super::Verdict;
use super::{
    model::{
        self, BinaryOperator, DefinitionId, DefinitionScope, LocalId, ModelType, Pattern,
        PatternKind, TermKind,
    },
    Code, EncodingError, MirFunction, ProofTerm,
};
use mesh_codegen::mir::{MirSourceSpan, UnaryOp as MirUnaryOp};
use mesh_verify_core::{
    list_proof::{self, Definition, Evidence, Goal, Limits, Term, Type},
    scalar::{BinaryOp, UnaryOp},
};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, EncodingError>;
const MAX_DEPTH: usize = 96;
const MAX_STEPS: usize = 20_000;

fn unsupported(reason: impl Into<String>) -> EncodingError {
    EncodingError::new(Code::LawUnsupported, reason)
}

fn rejected(reason: impl Into<String>) -> EncodingError {
    EncodingError::new(Code::ProofRejected, reason)
}

fn at(mut error: EncodingError, location: Option<MirSourceSpan>) -> EncodingError {
    error.location = error.location.or(location);
    error
}

fn limit() -> EncodingError {
    EncodingError::new(
        Code::SolverTimeout,
        "native list proof elaboration budget exhausted",
    )
}

struct Budget(usize);
impl Budget {
    fn visit(&mut self, depth: usize) -> Result<()> {
        if depth >= MAX_DEPTH {
            return Err(limit());
        }
        self.0 = self.0.checked_sub(1).ok_or_else(limit)?;
        Ok(())
    }
}

// Select only the roots' dependency closure: a reused session can contain
// previous, unrelated laws. Inspect intermediate types as well as signatures;
// a scalar-valued function may construct or match a list internally.
pub(super) fn dependencies(
    definitions: &[model::Definition],
    goal: &model::KernelModel,
) -> Result<Option<Vec<DefinitionId>>> {
    fn has_list(ty: &ModelType, budget: &mut Budget, depth: usize) -> Result<bool> {
        budget.visit(depth)?;
        let mut found = false;
        match ty {
            ModelType::List(_) => found = true,
            ModelType::Tuple(types) => {
                for ty in types {
                    found |= has_list(ty, budget, depth + 1)?;
                }
            }
            ModelType::Nominal(ty) => {
                for arg in &ty.model_arguments {
                    if let model::ModelArgument::Type(ty) = arg {
                        found |= has_list(ty, budget, depth + 1)?;
                    }
                }
            }
            _ => {}
        }
        Ok(found)
    }
    fn scan(
        term: &model::Term,
        pending: &mut Vec<DefinitionId>,
        found: &mut bool,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<()> {
        budget.visit(depth)?;
        *found |= has_list(&term.ty, budget, depth)?;
        let mut child = |term: &model::Term| scan(term, pending, found, budget, depth + 1);
        use TermKind::*;
        match &term.kind {
            Unary(_, a) | TupleSize(a, _) | TupleField(a, _) | Field { object: a, .. } => child(a)?,
            Binary(_, a, b) | Let(_, a, b) | Concat(a, b) => {
                child(a)?;
                child(b)?;
            }
            If(a, b, c) => {
                child(a)?;
                child(b)?;
                child(c)?;
            }
            Block(terms)
            | List(terms)
            | Tuple(terms)
            | Construct(_, terms)
            | Recur {
                arguments: terms, ..
            } => {
                for term in terms {
                    child(term)?;
                }
            }
            Struct {
                bindings, fields, ..
            } => {
                for (_, term) in bindings {
                    child(term)?;
                }
                for term in fields {
                    child(term)?;
                }
            }
            Match(subject, branches) => {
                child(subject)?;
                for (_, term) in branches {
                    child(term)?;
                }
            }
            DependentMatch {
                subject, branches, ..
            } => {
                child(subject)?;
                for (_, _, term) in branches {
                    child(term)?;
                }
            }
            Call {
                definition,
                arguments,
                ..
            } => {
                for term in arguments {
                    child(term)?;
                }
                pending.push(*definition);
            }
            Bool(_) | Int(_) | Unit | Local(_) => {}
            #[cfg(test)]
            ProbeFunctionFlow(_) => {
                return Err(unsupported("checked flow probe is not proof input"))
            }
        }
        Ok(())
    }
    let mut budget = Budget(MAX_STEPS);
    let mut pending = vec![goal.actual, goal.expected];
    let mut seen = BTreeSet::new();
    let mut found = false;
    while let Some(id) = pending.pop() {
        if !seen.insert(id.0) {
            continue;
        }
        let def = definitions
            .get(id.0)
            .ok_or_else(|| unsupported("unknown native result proof definition ID"))?;
        let result = (|| {
            for ty in def.params.iter().chain(std::iter::once(&def.result)) {
                found |= has_list(ty, &mut budget, 0)?;
            }
            scan(&def.body, &mut pending, &mut found, &mut budget, 0)
        })();
        result.map_err(|error| at(error, def.body.location))?;
    }
    Ok(found.then(|| seen.into_iter().map(DefinitionId).collect()))
}

fn ty(ty: &ModelType, budget: &mut Budget, depth: usize) -> Result<Type> {
    budget.visit(depth)?;
    Ok(match ty {
        ModelType::Bool => Type::Bool,
        ModelType::Int => Type::Int,
        ModelType::Unit => Type::Unit,
        ModelType::List(element) => Type::List(Box::new(self::ty(element, budget, depth + 1)?)),
        _ => {
            return Err(unsupported(
                "native list proof requires concrete Bool, Int, Unit or List types",
            ))
        }
    })
}

fn require(actual: &Type, expected: &Type) -> Result<()> {
    if actual != expected {
        return Err(unsupported("native list proof model type mismatch"));
    }
    Ok(())
}

// Anonymous binders are real levels too (discarded block expressions and
// wildcard fields). Never compact a scope when a binder is inaccessible.
type Locals = Vec<(Option<LocalId>, Type)>;
fn bind(locals: &mut Locals, id: Option<LocalId>, ty: Type) -> Result<()> {
    if locals.len() >= MAX_DEPTH {
        return Err(limit());
    }
    if let Some(id) = id {
        if !matches!(id, LocalId::Generated(_))
            || locals.iter().any(|(prior, _)| *prior == Some(id))
        {
            return Err(unsupported("invalid native list proof binder identity"));
        }
    }
    locals.push((id, ty));
    Ok(())
}

struct Builder<'a> {
    definitions: &'a [model::Definition],
    ids: BTreeMap<usize, u32>,
    budget: Budget,
}

impl Builder<'_> {
    fn definition(&mut self, id: DefinitionId) -> Result<Definition> {
        let def = self
            .definitions
            .get(id.0)
            .ok_or_else(|| unsupported("missing native list proof definition"))?;
        let result = (|| {
            self.budget.visit(0)?;
            if def.scope == DefinitionScope::Parametric
                || !def.rigid_parameters.is_empty()
                || !def.rigid_kinds.is_empty()
                || !def.recursive_aliases.is_empty()
            {
                return Err(unsupported(
                    "native list proof does not admit generic or aliased recursive definitions",
                ));
            }
            if def.params.len() >= MAX_DEPTH {
                return Err(limit());
            }
            let params = def
                .params
                .iter()
                .map(|t| ty(t, &mut self.budget, 0))
                .collect::<Result<Vec<_>>>()?;
            let result = ty(&def.result, &mut self.budget, 0)?;
            let mut locals = params
                .iter()
                .enumerate()
                .map(|(index, t)| (Some(LocalId::Parameter(index)), t.clone()))
                .collect();
            require(&ty(&def.body.ty, &mut self.budget, 0)?, &result)?;
            let decreasing = match def.decreasing_parameter {
                Some(index) if matches!(params.get(index), Some(Type::List(_))) => {
                    Some(index as u32)
                }
                Some(_) => {
                    return Err(unsupported(
                        "native list proof recursion requires a list decreasing parameter",
                    ))
                }
                None => None,
            };
            let body = self.term(id, &def.body, &mut locals, 0)?;
            Ok(Definition {
                params,
                result,
                body,
                decreasing,
            })
        })();
        result.map_err(|mut error: EncodingError| {
            error.reason = format!("definition `{}`: {}", def.native_symbol, error.reason);
            at(error, def.body.location)
        })
    }

    fn term(
        &mut self,
        owner: DefinitionId,
        term: &model::Term,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<Term> {
        self.term_inner(owner, term, locals, depth)
            .map_err(|error| at(error, term.location))
    }

    fn term_inner(
        &mut self,
        owner: DefinitionId,
        term: &model::Term,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<Term> {
        self.budget.visit(depth)?;
        let declared = ty(&term.ty, &mut self.budget, depth)?;
        let next = depth + 1;
        let (value, inferred) = match &term.kind {
            TermKind::Bool(value) => (Term::Bool(*value), Type::Bool),
            TermKind::Int(value) => (Term::Int(*value), Type::Int),
            TermKind::Unit => (Term::Unit, Type::Unit),
            TermKind::Local(id) => {
                let (level, (_, ty)) = locals
                    .iter()
                    .enumerate()
                    .find(|(_, (local, _))| *local == Some(*id))
                    .ok_or_else(|| unsupported("unbound native list proof local"))?;
                (Term::Var(level as u32), ty.clone())
            }
            TermKind::Unary(op, arg) => {
                let (op, operand) = match op {
                    MirUnaryOp::Neg => (UnaryOp::Neg, Type::Int),
                    MirUnaryOp::Not => (UnaryOp::Not, Type::Bool),
                };
                let arg = self.typed(owner, arg, &operand, locals, next)?;
                (Term::Unary(op, arg), operand)
            }
            TermKind::Binary(op, lhs, rhs) => {
                use BinaryOperator::*;
                let (op, operand, result) = match op {
                    Eq | NotEq => {
                        let operand = ty(&lhs.ty, &mut self.budget, next)?;
                        if !matches!(operand, Type::Bool | Type::Int) {
                            return Err(unsupported(
                                "native list proof equality requires Bool or Int operands",
                            ));
                        }
                        (
                            if *op == Eq {
                                BinaryOp::Eq
                            } else {
                                BinaryOp::NotEq
                            },
                            operand,
                            Type::Bool,
                        )
                    }
                    And => (BinaryOp::And, Type::Bool, Type::Bool),
                    Or => (BinaryOp::Or, Type::Bool, Type::Bool),
                    Add => (BinaryOp::Add, Type::Int, Type::Int),
                    Sub => (BinaryOp::Sub, Type::Int, Type::Int),
                    Mul => (BinaryOp::Mul, Type::Int, Type::Int),
                    SignedLt => (BinaryOp::Lt, Type::Int, Type::Bool),
                    SignedGt => (BinaryOp::Gt, Type::Int, Type::Bool),
                    SignedLe => (BinaryOp::LtEq, Type::Int, Type::Bool),
                    SignedGe => (BinaryOp::GtEq, Type::Int, Type::Bool),
                    #[cfg(test)]
                    ProbeDiv | ProbeRem => {
                        return Err(unsupported("guarded contextual probe is not proof input"));
                    }
                };
                let lhs = self.typed(owner, lhs, &operand, locals, next)?;
                let rhs = self.typed(owner, rhs, &operand, locals, next)?;
                (Term::Binary(op, lhs, rhs), result)
            }
            TermKind::If(cond, yes, no) => {
                let cond = self.typed(owner, cond, &Type::Bool, locals, next)?;
                let yes = self.typed(owner, yes, &declared, locals, next)?;
                let no = self.typed(owner, no, &declared, locals, next)?;
                (Term::If(cond, yes, no), declared.clone())
            }
            TermKind::Let(local, value, body) => {
                let value_ty = ty(&value.ty, &mut self.budget, next)?;
                let value = Box::new(self.term(owner, value, locals, next)?);
                bind(locals, Some(*local), value_ty)?;
                let body = self.typed(owner, body, &declared, locals, next);
                locals.pop();
                (Term::Let { value, body: body? }, declared.clone())
            }
            TermKind::Block(steps) => (
                self.block(owner, steps, &declared, locals, next)?,
                declared.clone(),
            ),
            TermKind::List(elements) => {
                let Type::List(element) = &declared else {
                    return Err(unsupported("native list literal requires a list type"));
                };
                // Construct nested cons nodes with a bounded depth, while
                // checking every element in source order.
                if next + elements.len() >= MAX_DEPTH {
                    return Err(limit());
                }
                let mut heads = Vec::new();
                for (offset, head) in elements.iter().enumerate() {
                    self.budget.visit(next + offset)?;
                    heads.push(self.typed(owner, head, element, locals, next + offset)?);
                }
                let mut list = Term::Nil(element.as_ref().clone());
                for head in heads.into_iter().rev() {
                    list = Term::Cons(head, Box::new(list));
                }
                (list, declared.clone())
            }
            TermKind::Concat(lhs, rhs) => {
                if !matches!(declared, Type::List(_)) {
                    return Err(unsupported("native list concatenation requires lists"));
                }
                (
                    Term::Concat(
                        self.typed(owner, lhs, &declared, locals, next)?,
                        self.typed(owner, rhs, &declared, locals, next)?,
                    ),
                    declared.clone(),
                )
            }
            TermKind::Match(subject, branches) => (
                self.match_term(owner, subject, branches, &declared, locals, next)?,
                declared.clone(),
            ),
            TermKind::Call {
                definition,
                arguments,
                ..
            } => {
                if definition.0 >= owner.0
                    || self.definitions[owner.0].scope != DefinitionScope::Project
                    || !self
                        .definitions
                        .get(definition.0)
                        .is_some_and(|d| d.scope == DefinitionScope::Project)
                {
                    return Err(unsupported(
                        "native list proof requires a dependency-ordered project call",
                    ));
                }
                self.call(owner, *definition, arguments, locals, next)?
            }
            TermKind::Recur {
                rigid_arguments,
                arguments,
                ..
            } => {
                if !rigid_arguments.is_empty()
                    || self.definitions[owner.0].decreasing_parameter.is_none()
                {
                    return Err(unsupported(
                        "native list proof requires concrete structural recursion",
                    ));
                }
                // The kernel independently proves strict decrease. Never rely
                // on the model's origin tags to authorize a recursive call.
                self.call(owner, owner, arguments, locals, next)?
            }
            _ => {
                return Err(unsupported(
                    "native list proof does not admit nominal, tuple or dependent terms",
                ))
            }
        };
        require(&inferred, &declared)?;
        Ok(value)
    }

    fn typed(
        &mut self,
        owner: DefinitionId,
        term: &model::Term,
        expected: &Type,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<Box<Term>> {
        let declared =
            ty(&term.ty, &mut self.budget, depth).map_err(|error| at(error, term.location))?;
        require(&declared, expected).map_err(|error| at(error, term.location))?;
        self.term(owner, term, locals, depth).map(Box::new)
    }

    fn block(
        &mut self,
        owner: DefinitionId,
        steps: &[model::Term],
        expected: &Type,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<Term> {
        self.budget.visit(depth)?;
        match steps {
            [] => Err(unsupported("empty native list proof block")),
            [last] => Ok(*self.typed(owner, last, expected, locals, depth)?),
            [first, rest @ ..] => {
                let value_ty = ty(&first.ty, &mut self.budget, depth)?;
                let value = Box::new(self.term(owner, first, locals, depth)?);
                bind(locals, None, value_ty)?;
                let body = self.block(owner, rest, expected, locals, depth + 1);
                locals.pop();
                Ok(Term::Let {
                    value,
                    body: Box::new(body?),
                })
            }
        }
    }

    fn call(
        &mut self,
        owner: DefinitionId,
        target: DefinitionId,
        args: &[model::Term],
        locals: &mut Locals,
        depth: usize,
    ) -> Result<(Term, Type)> {
        let def = self
            .definitions
            .get(target.0)
            .ok_or_else(|| unsupported("missing native list proof call target"))?;
        let id = *self
            .ids
            .get(&target.0)
            .ok_or_else(|| unsupported("missing native list proof dependency"))?;
        if args.len() != def.params.len() {
            return Err(unsupported("native list proof argument count mismatch"));
        }
        let mut arguments = Vec::new();
        for (arg, param) in args.iter().zip(&def.params) {
            let param = ty(param, &mut self.budget, depth)?;
            arguments.push(*self.typed(owner, arg, &param, locals, depth)?);
        }
        Ok((
            Term::Call {
                definition: id,
                args: arguments,
            },
            ty(&def.result, &mut self.budget, depth)?,
        ))
    }

    fn field_binding(
        &mut self,
        pattern: &Pattern,
        expected: &Type,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<()> {
        require(&ty(&pattern.ty, &mut self.budget, depth)?, expected)?;
        let id = match pattern.kind {
            PatternKind::Bind(id) => Some(id),
            PatternKind::Wildcard => None,
            _ => {
                return Err(unsupported(
                    "native list proof requires simple list head and tail patterns",
                ))
            }
        };
        bind(locals, id, expected.clone())
    }

    fn match_term(
        &mut self,
        owner: DefinitionId,
        subject: &model::Term,
        branches: &[(Pattern, model::Term)],
        result: &Type,
        locals: &mut Locals,
        depth: usize,
    ) -> Result<Term> {
        let subject_ty = ty(&subject.ty, &mut self.budget, depth)?;
        let subject = self.typed(owner, subject, &subject_ty, locals, depth)?;
        let mut nil = None;
        let mut cons = None;
        let mut on_false = None;
        let mut on_true = None;
        for (pattern, body) in branches {
            self.budget.visit(depth)?;
            require(&ty(&pattern.ty, &mut self.budget, depth)?, &subject_ty)?;
            match (&subject_ty, &pattern.kind) {
                (Type::List(_), PatternKind::Nil) if nil.is_none() => {
                    nil = Some(self.typed(owner, body, result, locals, depth)?)
                }
                (Type::List(element), PatternKind::Cons(head, tail)) if cons.is_none() => {
                    self.field_binding(head, element, locals, depth)?;
                    self.field_binding(tail, &subject_ty, locals, depth)?;
                    let body = self.typed(owner, body, result, locals, depth);
                    locals.truncate(locals.len() - 2);
                    cons = Some(body?);
                }
                (Type::Bool, PatternKind::Bool(false)) if on_false.is_none() => {
                    on_false = Some(self.typed(owner, body, result, locals, depth)?)
                }
                (Type::Bool, PatternKind::Bool(true)) if on_true.is_none() => {
                    on_true = Some(self.typed(owner, body, result, locals, depth)?)
                }
                _ => {
                    return Err(unsupported(
                        "native list proof requires disjoint exhaustive constructor arms",
                    ))
                }
            }
        }
        match (nil, cons, on_false, on_true) {
            (Some(nil), Some(cons), None, None) => Ok(Term::MatchList { subject, nil, cons }),
            (None, None, Some(no), Some(yes)) => Ok(Term::If(subject, yes, no)),
            _ => Err(unsupported(
                "native list proof requires both constructor arms",
            )),
        }
    }
}

#[derive(Clone)]
enum Binding {
    Variable { level: u32, ty: Type },
    Hypothesis(u32),
}
#[derive(Clone)]
struct ProofScope<'a> {
    names: BTreeMap<&'a str, Binding>,
    levels: u32,
    hypotheses: u32,
}
impl ProofScope<'_> {
    fn variable(&self, name: &str) -> Result<(u32, Type)> {
        match self.names.get(name) {
            Some(Binding::Variable { level, ty }) => Ok((*level, ty.clone())),
            _ => Err(rejected(format!(
                "unknown native list proof variable `{name}`"
            ))),
        }
    }
    fn hypothesis(&self, name: &str) -> Result<u32> {
        match self.names.get(name) {
            Some(Binding::Hypothesis(index)) => Ok(*index),
            _ => Err(rejected(format!(
                "unknown native list proof hypothesis `{name}`"
            ))),
        }
    }
}

fn evidence<'a>(
    proof: &'a ProofTerm,
    scope: &ProofScope<'a>,
    budget: &mut Budget,
    depth: usize,
) -> Result<Evidence> {
    budget.visit(depth)?;
    let next = depth + 1;
    Ok(match proof {
        ProofTerm::PremiseFalse => {
            return Err(rejected(
                "premise_false requires a checked contextual premise",
            ))
        }
        ProofTerm::Refl => Evidence::Refl,
        ProofTerm::Exact(name) => Evidence::Assumption(scope.hypothesis(name)?),
        ProofTerm::Congruence { head, hypothesis } => Evidence::ConsCongruence {
            head: Term::Var(scope.variable(head)?.0),
            hypothesis: scope.hypothesis(hypothesis)?,
        },
        ProofTerm::Cases {
            variable,
            on_false,
            on_true,
        } => {
            let (level, ty) = scope.variable(variable)?;
            if ty != Type::Bool {
                return Err(rejected(format!(
                    "native list proof cases requires Bool binding `{variable}`"
                )));
            }
            let mut branch = scope.clone();
            // The original variable is no longer source-visible but its core
            // slot is retained. Later levels and IH indices do not shift.
            branch.names.remove(variable.as_str());
            Evidence::CasesBool {
                variable: level,
                on_false: Box::new(evidence(on_false, &branch, budget, next)?),
                on_true: Box::new(evidence(on_true, &branch, budget, next)?),
            }
        }
        ProofTerm::Induction {
            variable,
            nil,
            head,
            tail,
            hypothesis,
            cons,
        } => {
            let (level, list) = scope.variable(variable)?;
            let Type::List(element) = &list else {
                return Err(rejected(format!(
                    "native list proof induction requires List binding `{variable}`"
                )));
            };
            if head == tail || head == hypothesis || tail == hypothesis {
                return Err(rejected("list induction bindings must be distinct"));
            }
            let mut branch = scope.clone();
            branch.names.remove(variable.as_str());
            let nil = Box::new(evidence(nil, &branch, budget, next)?);
            if branch.levels as usize + 2 >= MAX_DEPTH {
                return Err(limit());
            }
            branch.names.insert(
                head,
                Binding::Variable {
                    level: branch.levels,
                    ty: element.as_ref().clone(),
                },
            );
            branch.names.insert(
                tail,
                Binding::Variable {
                    level: branch.levels + 1,
                    ty: list,
                },
            );
            branch.levels += 2;
            branch
                .names
                .insert(hypothesis, Binding::Hypothesis(branch.hypotheses));
            branch.hypotheses += 1;
            Evidence::InductionList {
                variable: level,
                nil,
                cons: Box::new(evidence(cons, &branch, budget, next)?),
            }
        }
    })
}

#[cfg(test)]
pub(super) fn check(
    definitions: &[model::Definition],
    model: &model::KernelModel,
    expected: &MirFunction,
    proof: &ProofTerm,
    dependencies: &[DefinitionId],
) -> Result<Verdict> {
    check_with_evidence(definitions, model, expected, proof, dependencies)?;
    Ok(Verdict::Verified)
}

/// Return the exact dependency-ordered core definitions, equality goal and
/// elaborated evidence only after the list kernel accepts all three.
pub(super) fn check_with_evidence(
    definitions: &[model::Definition],
    model: &model::KernelModel,
    expected: &MirFunction,
    proof: &ProofTerm,
    dependencies: &[DefinitionId],
) -> Result<(Vec<Definition>, Goal, Evidence)> {
    if model.actual.0 >= model.expected.0 || model.parameter_models.len() != expected.params.len() {
        return Err(unsupported(
            "native list proof model root/parameter mismatch",
        ));
    }
    let actual_def = definitions
        .get(model.actual.0)
        .ok_or_else(|| unsupported("missing native list proof implementation"))?;
    let expected_def = definitions
        .get(model.expected.0)
        .ok_or_else(|| unsupported("missing native list proof expectation"))?;
    if actual_def.scope != DefinitionScope::Project
        || expected_def.scope != DefinitionScope::StandaloneLaw
        || actual_def.signature != expected_def.signature
        || actual_def.params != model.parameter_models
        || expected_def.params != model.parameter_models
        || actual_def.result != expected_def.result
    {
        return Err(unsupported(
            "native list proof model signature/scope mismatch",
        ));
    }
    let mut builder = Builder {
        definitions,
        ids: BTreeMap::new(),
        budget: Budget(MAX_STEPS),
    };
    // Compact only the dependency closure, mapping each exact session ID to
    // its unique position in the core's dependency-ordered environment.
    for (index, id) in dependencies.iter().enumerate() {
        if builder.ids.insert(id.0, index as u32).is_some() {
            return Err(unsupported("duplicate native list proof definition ID"));
        }
    }
    let defs = dependencies
        .iter()
        .map(|id| builder.definition(*id))
        .collect::<Result<Vec<_>>>()?;
    let params = model
        .parameter_models
        .iter()
        .map(|t| ty(t, &mut builder.budget, 0))
        .collect::<Result<Vec<_>>>()?;
    let mut scope = ProofScope {
        names: BTreeMap::new(),
        levels: params.len() as u32,
        hypotheses: 0,
    };
    for (index, ((name, _), ty)) in expected.params.iter().zip(&params).enumerate() {
        if scope
            .names
            .insert(
                name,
                Binding::Variable {
                    level: index as u32,
                    ty: ty.clone(),
                },
            )
            .is_some()
        {
            return Err(rejected(format!("duplicate proof binding `{name}`")));
        }
    }
    let args: Vec<_> = (0..params.len() as u32).map(Term::Var).collect();
    let goal = Goal {
        params,
        actual: Term::Call {
            definition: *builder.ids.get(&model.actual.0).ok_or_else(|| {
                unsupported("missing native list proof implementation dependency")
            })?,
            args: args.clone(),
        },
        expected: Term::Call {
            definition: *builder
                .ids
                .get(&model.expected.0)
                .ok_or_else(|| unsupported("missing native list proof expectation dependency"))?,
            args,
        },
    };
    let proof = evidence(proof, &scope, &mut builder.budget, 0)?;
    list_proof::check(&defs, &goal, &proof, Limits::default()).map_err(|error| {
        use list_proof::CheckError::*;
        let code = match &error {
            StepLimit | DepthLimit | ContextLimit => Code::SolverTimeout,
            NondecreasingCall(_)
            | InvalidDecreasingArgument
            | UnknownDefinition(_)
            | ArityMismatch => Code::LawUnsupported,
            _ => Code::ProofRejected,
        };
        let location = match &error {
            NondecreasingCall(id) => dependencies
                .get(*id as usize)
                .and_then(|id| definitions[id.0].body.location),
            _ => None,
        };
        at(
            EncodingError::new(code, format!("native list proof did not check: {error}")),
            location,
        )
    })?;
    Ok((defs, goal, proof))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_proof::{check_native, ModelSession};
    use mesh_codegen::mir::{MirModule, MirSourceId};
    use mesh_common::span::Span;
    use mesh_parser::{ast::item::FnDef, AstNode};
    use mesh_typeck::{ty::Ty, TypeRegistry};

    fn lower(source: &mesh_parser::Parse) -> (MirModule, TypeRegistry, Ty) {
        assert!(source.errors().is_empty(), "{:?}", source.errors());
        let checked = mesh_typeck::check(source);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let declaration = source
            .tree()
            .syntax()
            .children()
            .find_map(FnDef::cast)
            .unwrap();
        let signature = checked.types[&declaration.syntax().text_range()].clone();
        let module = mesh_codegen::mir::lower::lower_to_mir(
            source,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        (module, checked.type_registry, signature)
    }

    fn with_fixture<T>(
        source: &str,
        law: &str,
        run: impl FnOnce(
            (&MirFunction, &TypeRegistry),
            (&MirFunction, &TypeRegistry),
            &Ty,
            &ProofTerm,
        ) -> Result<T>,
    ) -> Result<T> {
        let (actual, actual_registry, signature) = lower(&mesh_parser::parse(source));
        let law = mesh_parser::law::parse(law).unwrap();
        let (expected, expected_registry, expected_signature) = lower(&law.laws[0].expected);
        assert_eq!(signature, expected_signature);
        // Select the corresponding declaration; the actual and expectation
        // may share their printed symbol, not their core definition ID.
        let actual = actual
            .functions
            .iter()
            .find(|f| f.name == law.laws[0].name)
            .unwrap();
        let expected = expected
            .functions
            .iter()
            .find(|f| f.name == law.laws[0].name)
            .unwrap();
        run(
            (actual, &actual_registry),
            (expected, &expected_registry),
            &signature,
            &law.proofs[0].term,
        )
    }

    fn fixture(source: &str, law: &str) -> Result<Verdict> {
        with_fixture(source, law, |actual, expected, signature, proof| {
            check_native(
                &mut ModelSession::new(&[], &[]),
                actual,
                expected,
                signature,
                proof,
            )
        })
    }

    fn fixture_evidence(source: &str, law: &str) -> Result<(Vec<Definition>, Goal, Evidence)> {
        with_fixture(source, law, |actual, expected, signature, proof| {
            let mut session = ModelSession::new(&[], &[]);
            // Earlier obligations remain in the session but must not be
            // included in the returned dependency closure or its core IDs.
            let checked_expected = crate::verify_proof::CheckedCallee {
                function: expected.0,
                registry: expected.1,
                signature,
                lowering: None,
            };
            session.translate(actual.0, actual.1, checked_expected)?;
            let model = session.translate(actual.0, actual.1, checked_expected)?;
            let defs = session.definitions();
            let deps = dependencies(defs, &model)?.unwrap();
            assert_eq!(deps, vec![DefinitionId(2), DefinitionId(3)]);
            let checked = check_with_evidence(defs, &model, expected.0, proof, &deps)?;
            let rejected =
                check_with_evidence(defs, &model, expected.0, &ProofTerm::Refl, &deps).unwrap_err();
            assert_eq!(rejected.code, Code::ProofRejected);
            assert_eq!(
                rejected,
                check(defs, &model, expected.0, &ProofTerm::Refl, &deps).unwrap_err()
            );
            Ok(checked)
        })
    }

    #[test]
    fn flags_induction_cases_and_exact() {
        let source = include_str!("../tests/fixtures/proofs/flags.mpl");
        let law = include_str!("../tests/fixtures/proofs/flags.law");
        assert_eq!(fixture(source, law), Ok(Verdict::Verified));
        assert_eq!(
            fixture(
                source,
                &law.replace("false -> exact ih", "false -> exact tail")
            )
            .unwrap_err()
            .code,
            Code::ProofRejected
        );
        assert_eq!(
            fixture(source, &law.replace("true -> refl", "true -> exact ih"))
                .unwrap_err()
                .code,
            Code::ProofRejected
        );
    }

    const APPEND: &str = "pub fn append_left(xs :: List<Int>, ys :: List<Int>) -> List<Int> do
  case xs do
    [] -> ys
    head :: tail -> List.concat([head], append_left(tail, ys))
  end
end
";
    const APPEND_LAW: &str = "from Sequence import append_left
law append_left(xs :: List<Int>, ys :: List<Int>) -> List<Int> do
  List.concat(xs, ys)
end
proof append_left do
  induction xs do
    [] -> refl
    head :: tail, ih -> congr List.cons(head), ih
  end
end
";

    #[test]
    fn recursive_integer_append_congruence_and_changed_body() {
        assert_eq!(fixture(APPEND, APPEND_LAW), Ok(Verdict::Verified));
        let changed = APPEND.replace(
            "List.concat([head], append_left(tail, ys))",
            "append_left(tail, ys)",
        );
        assert_eq!(
            fixture(&changed, APPEND_LAW).unwrap_err().code,
            Code::ProofRejected
        );
        let bad_head = APPEND_LAW.replace("List.cons(head)", "List.cons(tail)");
        assert_eq!(
            fixture(APPEND, &bad_head).unwrap_err().code,
            Code::ProofRejected
        );
    }

    #[test]
    fn append_returns_exact_checked_definition_closure_goal_and_congruence() {
        let checked = fixture_evidence(APPEND, APPEND_LAW).unwrap();
        let list = Type::List(Box::new(Type::Int));
        let params = vec![list.clone(), list.clone()];
        assert_eq!(
            checked,
            (
                vec![
                    Definition {
                        params: params.clone(),
                        result: list.clone(),
                        body: Term::MatchList {
                            subject: Box::new(Term::Var(0)),
                            nil: Box::new(Term::Var(1)),
                            cons: Box::new(Term::Concat(
                                Box::new(Term::Cons(
                                    Box::new(Term::Var(2)),
                                    Box::new(Term::Nil(Type::Int)),
                                )),
                                Box::new(Term::Call {
                                    definition: 0,
                                    args: vec![Term::Var(3), Term::Var(1)],
                                }),
                            )),
                        },
                        decreasing: Some(0),
                    },
                    Definition {
                        params: params.clone(),
                        result: list,
                        body: Term::Concat(Box::new(Term::Var(0)), Box::new(Term::Var(1))),
                        decreasing: None,
                    },
                ],
                Goal {
                    params,
                    actual: Term::Call {
                        definition: 0,
                        args: vec![Term::Var(0), Term::Var(1)],
                    },
                    expected: Term::Call {
                        definition: 1,
                        args: vec![Term::Var(0), Term::Var(1)],
                    },
                },
                Evidence::InductionList {
                    variable: 0,
                    nil: Box::new(Evidence::Refl),
                    cons: Box::new(Evidence::ConsCongruence {
                        head: Term::Var(2),
                        hypothesis: 0,
                    }),
                },
            )
        );
        assert_eq!(
            list_proof::check(&checked.0, &checked.1, &checked.2, Limits::default()),
            Ok(())
        );
    }

    #[test]
    fn flags_returns_exact_checked_recursive_case_evidence() {
        let checked = fixture_evidence(
            include_str!("../tests/fixtures/proofs/flags.mpl"),
            include_str!("../tests/fixtures/proofs/flags.law"),
        )
        .unwrap();
        let list = Type::List(Box::new(Type::Bool));
        let params = vec![list.clone()];
        let recur = |definition| Term::Call {
            definition,
            args: vec![Term::Var(2)],
        };
        let definition = |cons| Definition {
            params: params.clone(),
            result: list.clone(),
            body: Term::MatchList {
                subject: Box::new(Term::Var(0)),
                nil: Box::new(Term::Nil(Type::Bool)),
                cons: Box::new(cons),
            },
            decreasing: Some(0),
        };
        assert_eq!(
            checked,
            (
                vec![
                    definition(Term::If(
                        Box::new(Term::Var(1)),
                        Box::new(Term::Var(0)),
                        Box::new(recur(0)),
                    )),
                    definition(Term::If(
                        Box::new(Term::Unary(UnaryOp::Not, Box::new(Term::Var(1)))),
                        Box::new(recur(1)),
                        Box::new(Term::Var(0)),
                    )),
                ],
                Goal {
                    params: params.clone(),
                    actual: Term::Call {
                        definition: 0,
                        args: vec![Term::Var(0)],
                    },
                    expected: Term::Call {
                        definition: 1,
                        args: vec![Term::Var(0)],
                    },
                },
                Evidence::InductionList {
                    variable: 0,
                    nil: Box::new(Evidence::Refl),
                    cons: Box::new(Evidence::CasesBool {
                        variable: 1,
                        on_false: Box::new(Evidence::Assumption(0)),
                        on_true: Box::new(Evidence::Refl),
                    }),
                },
            )
        );
        assert_eq!(
            list_proof::check(&checked.0, &checked.1, &checked.2, Limits::default()),
            Ok(())
        );
    }

    #[test]
    fn discarded_list_routes_to_list_core_and_checks_inactive_terms() {
        let list = ModelType::List(Box::new(ModelType::Int));
        let location = MirSourceSpan {
            file: MirSourceId(3),
            span: Span::new(4, 8),
        };
        let empty = model::Term::new(TermKind::List(vec![]), list.clone());
        let mut bad = model::Term::new(TermKind::Bool(true), ModelType::Int);
        bad.location = Some(location);
        let body = model::Term::new(
            TermKind::Block(vec![
                empty,
                bad,
                model::Term::new(TermKind::Int(0), ModelType::Int),
            ]),
            ModelType::Int,
        );
        let (module, _, sig) = lower(&mesh_parser::parse("fn target() -> Int do 0 end"));
        let make = |scope, body| model::Definition {
            native_symbol: "target".into(),
            signature: sig.clone(),
            scope,
            display_name: "unused".into(),
            checked_source: None,
            rigid_parameters: vec![],
            recursive_aliases: vec![],
            rigid_kinds: vec![],
            params: vec![],
            result: ModelType::Int,
            body,
            decreasing_parameter: None,
        };
        let defs = vec![
            make(DefinitionScope::Project, body),
            make(
                DefinitionScope::StandaloneLaw,
                model::Term::new(TermKind::Int(0), ModelType::Int),
            ),
        ];
        let model = model::KernelModel {
            definitions: "not parsed".into(),
            parameter_types: vec![],
            actual: DefinitionId(0),
            expected: DefinitionId(1),
            parameter_models: vec![],
        };
        let deps = dependencies(&defs, &model).unwrap().unwrap();
        let target = module
            .functions
            .iter()
            .find(|f| f.name == "target")
            .unwrap();
        let err = check(&defs, &model, target, &ProofTerm::Refl, &deps).unwrap_err();
        assert_eq!(err.code, Code::LawUnsupported);
        assert_eq!(err.location, Some(location));
    }
}
