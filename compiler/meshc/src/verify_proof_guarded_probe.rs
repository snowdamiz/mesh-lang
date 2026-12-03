//! Test-only contextual execution probe. The ordinary checked binder and
//! nominal encoder run first; this module cannot produce proof evidence.
use super::*;
use mesh_verify_core::scalar::{self, BinaryOp, DivisionOp, Sort};

#[path = "../../mesh-verify-core/tests/support/contextual_definedness.rs"]
pub(crate) mod evaluator;

use evaluator::{Expr, Local, Op, Record, Shape, Sum, Variant};

pub(crate) fn extract(
    session: &mut ModelSession<'_>,
    checked: CheckedContextualResult<'_>,
    requirement: &str,
) -> Result<evaluator::Model, EncodingError> {
    if session.guarded_probe || !session.definitions.is_empty() {
        return Err("guarded contextual probe requires a fresh checked session".into());
    }
    session.guarded_probe = true;
    let admitted = session.extract_contextual_result(checked)?;
    let definitions = lower_definitions(session, &admitted.selected)?;
    evaluator::Model::new(
        evaluator::Identity {
            requirement: requirement.to_owned(),
            model: admitted.digest,
        },
        definitions,
        admitted.model.actual.0,
        admitted.model.expected.0,
        admitted.premise.map(|id| id.0),
    )
    .map_err(|err| format!("guarded contextual probe model validation refused: {err:?}").into())
}

/// Separate diagnostic domain for genuine checked function-local control.
/// The existing return-free probe remains unchanged and still refuses Return.
pub(crate) fn extract_flow(
    session: &mut ModelSession<'_>,
    checked: CheckedContextualResult<'_>,
    requirement: &str,
) -> Result<evaluator::Model, EncodingError> {
    if session.guarded_probe || session.guarded_flow_probe || !session.definitions.is_empty() {
        return Err("checked flow probe requires a fresh checked session".into());
    }
    session.guarded_flow_probe = true;
    extract(session, checked, requirement)
}

/// A further opt-in diagnostic domain. Older probes keep their exact frontier
/// and identities; only this domain lowers tuple values and destructuring.
pub(crate) fn extract_tuple_flow(
    session: &mut ModelSession<'_>,
    checked: CheckedContextualResult<'_>,
    requirement: &str,
) -> Result<evaluator::Model, EncodingError> {
    if session.guarded_probe
        || session.guarded_flow_probe
        || session.guarded_tuple_probe
        || !session.definitions.is_empty()
    {
        return Err("checked tuple flow requires a fresh checked session".into());
    }
    session.guarded_flow_probe = true;
    session.guarded_tuple_probe = true;
    extract(session, checked, requirement)
}

/// Further isolated diagnostic domain for concrete scalar-payload sums.
/// Does not enable sum matching or change the earlier tuple refusal.
pub(crate) fn extract_sum_flow(
    session: &mut ModelSession<'_>,
    checked: CheckedContextualResult<'_>,
    requirement: &str,
) -> Result<evaluator::Model, EncodingError> {
    if session.guarded_probe
        || session.guarded_flow_probe
        || session.guarded_tuple_probe
        || session.guarded_sum_probe
        || !session.definitions.is_empty()
    {
        return Err("checked sum flow requires a fresh checked session".into());
    }
    session.guarded_flow_probe = true;
    session.guarded_tuple_probe = true;
    session.guarded_sum_probe = true;
    extract(session, checked, requirement)
}

/// A separately bound original scalar law for an actual checked call path.
/// Observation is of that dependency, never a result or domain proof for the
/// contextual caller. Both its own requirement and caller source are bound.
pub(crate) struct DependencyLaw<'a> {
    pub path: &'a [&'a str],
    pub symbol: &'a str,
    pub expected: CheckedCallee<'a>,
    pub requirement: &'a str,
    pub caller_requirement: &'a str,
    pub caller_source: &'a str,
}

pub(crate) fn extract_dependency(
    session: &mut ModelSession<'_>,
    checked: CheckedContextualResult<'_>,
    law: DependencyLaw<'_>,
) -> Result<evaluator::Model, EncodingError> {
    if session.guarded_probe || !session.definitions.is_empty() || law.path.is_empty() {
        return Err(
            "guarded dependency observation requires a fresh checked session and call path".into(),
        );
    }
    if checked.cross_module {
        return Err("guarded dependency observation requires a single checked owner".into());
    }
    check_contextual_nominal_layouts(
        checked.selected,
        checked.actual.registry,
        checked.expected.registry,
        checked.premise.is_some(),
    )?;
    // Resolve each actual MIR call to the uniquely checked callee. Names
    // select a source declaration for the diagnostic, never its behavior.
    let mut caller = checked.actual;
    let owner = caller
        .checked_lowering()?
        .ok_or("missing checked caller source")?
        .source_file;
    for source_name in law.path {
        let mut matches = caller
            .function
            .body
            .descendants()
            .into_iter()
            .filter_map(|expression| {
                let MirExpr::Call { func, args, .. } = expression else {
                    return None;
                };
                let MirExpr::Var(symbol, MirType::FnPtr(params, result)) = func.as_ref() else {
                    return None;
                };
                let callee = session.callees.get(symbol.as_str()).copied()?;
                let entry = callee.checked_lowering().ok()??;
                (entry.source_name == *source_name).then_some((callee, entry, params, result, args))
            });
        let (callee, entry, params, result, args) = matches
            .next()
            .ok_or("missing actual checked dependency call")?;
        if matches.next().is_some()
            || entry.source_file != owner
            || !std::ptr::eq(callee.registry, checked.actual.registry)
            || !checked
                .owner_module
                .functions
                .iter()
                .any(|function| std::ptr::eq(function, callee.function))
            || params.len() != args.len()
            || !params
                .iter()
                .eq(callee.function.params.iter().map(|(_, ty)| ty))
            || !params.iter().eq(args.iter().map(MirExpr::ty))
            || result.as_ref() != &callee.function.return_type
        {
            return Err("actual checked dependency call or owner disagrees".into());
        }
        caller = callee;
    }
    if caller.function.name != law.symbol
        || caller.signature != law.expected.signature
        || !caller
            .signature
            .parts()
            .all(|ty| *ty == Ty::int() || *ty == Ty::bool())
    {
        return Err("actual dependency disagrees with the separately bound scalar law".into());
    }
    law.expected
        .checked_lowering()?
        .ok_or("missing checked dependency law lowering")?;
    session.guarded_probe = true;
    let premise = session
        .check_contextual_premise(&checked)?
        .ok_or("missing checked caller premise")?;
    let model = session.translate(caller.function, caller.registry, law.expected)?;
    let roots = [model.actual, model.expected, premise];
    let digest = session.project_model_digest_in_domain(
        b"mesh-project-contextual-dependency-observation-v1\0",
        || {
            let executable = ir::probe_model_digest(
                session.family_definitions(),
                session.definitions(),
                &roots,
            )?;
            let mut hash = Sha256::new();
            hash.update(executable);
            hash.update(Sha256::digest(law.caller_requirement.as_bytes()));
            hash.update(Sha256::digest(law.caller_source.as_bytes()));
            for step in law.path {
                hash.update(Sha256::digest(step.as_bytes()));
            }
            Ok(hash.finalize().into())
        },
    )?;
    let selected = contextual_nominal_names(checked.selected)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let definitions = lower_definitions(session, &selected)?;
    // The actual assess premise was checked and is included in the diagnostic
    // identity, but it takes assess arguments, not scalar helper arguments.
    // Never interpret a helper observation as selection of the caller domain.
    evaluator::Model::new(
        evaluator::Identity {
            requirement: law.requirement.to_owned(),
            model: digest,
        },
        definitions,
        model.actual.0,
        model.expected.0,
        None,
    )
    .map_err(|err| format!("guarded dependency observation validation refused: {err:?}").into())
}

fn lower_definitions(
    session: &ModelSession<'_>,
    selected: &BTreeSet<String>,
) -> Result<Vec<evaluator::Definition>, EncodingError> {
    let lower = Lower { session, selected };
    let mut definitions = Vec::new();
    for definition in session.definitions() {
        if definition.scope == DefinitionScope::Parametric
            || !definition.rigid_parameters.is_empty()
            || !definition.rigid_kinds.is_empty()
            || !definition.recursive_aliases.is_empty()
            || definition.decreasing_parameter.is_some()
        {
            return Err(
                "guarded contextual probe requires concrete nonrecursive definitions".into(),
            );
        }
        definitions.push(evaluator::Definition {
            params: definition
                .params
                .iter()
                .map(|ty| lower.shape(ty))
                .collect::<Result<_, _>>()?,
            result: lower.shape(&definition.result)?,
            body: lower.term(&definition.body)?,
        });
    }
    Ok(definitions)
}

struct Lower<'a, 'b> {
    session: &'a ModelSession<'b>,
    selected: &'a BTreeSet<String>,
}

fn scalar_sort(ty: &ModelType) -> Result<Sort, EncodingError> {
    match ty {
        ModelType::Int => Ok(Sort::Int),
        ModelType::Bool => Ok(Sort::Bool),
        _ => Err("guarded contextual probe requires scalar fields".into()),
    }
}

impl Lower<'_, '_> {
    fn shape(&self, ty: &ModelType) -> Result<Shape, EncodingError> {
        match ty {
            ModelType::Tuple(fields) if self.session.guarded_tuple_probe => {
                if fields.len() < 2
                    || fields
                        .iter()
                        .any(|field| matches!(field, ModelType::Tuple(_)))
                {
                    return Err(
                        "guarded tuple flow requires a flat tuple of at least two fields".into(),
                    );
                }
                Ok(Shape::Tuple(
                    fields
                        .iter()
                        .map(|field| self.shape(field))
                        .collect::<Result<_, _>>()?,
                ))
            }
            ModelType::Nominal(nominal)
                if self.session.guarded_sum_probe && nominal.kind == NominalKind::Sum =>
            {
                Ok(Shape::Sum(self.sum(ty)?))
            }
            ModelType::Nominal(nominal)
                if self.session.guarded_tuple_probe && nominal.kind == NominalKind::Sum =>
            {
                Err(format!(
                    "guarded tuple flow has no concrete sum value for `{}`",
                    nominal.head.name
                )
                .into())
            }
            ModelType::Nominal(_) => Ok(Shape::Record(self.record(ty, None)?)),
            _ => Ok(Shape::Scalar(scalar_sort(ty)?)),
        }
    }

    fn sum(&self, ty: &ModelType) -> Result<Sum, EncodingError> {
        let ModelType::Nominal(ty) = ty else {
            return Err("guarded sum flow requires a checked nominal sum".into());
        };
        if ty.kind != NominalKind::Sum
            || ty.head.indexed_origin.is_some()
            || !ty.arguments.is_empty()
            || !ty.model_arguments.is_empty()
            || !self.selected.contains(&ty.head.name)
        {
            return Err("guarded sum flow requires a selected concrete nonindexed sum".into());
        }
        let nominal = self
            .session
            .nominals
            .get(&ty.key)
            .ok_or("missing guarded sum flow nominal")?;
        let checked = self
            .session
            .families
            .get(&ty.head.name)
            .ok_or("missing guarded sum flow checked family")?;
        if &nominal.ty != ty
            || checked.kind != NominalKind::Sum
            || checked.origin.is_some()
            || !checked.parameters.is_empty()
            || !checked.index_positions.is_empty()
            || checked.constructors.len() != nominal.constructors.len()
            || nominal.constructors.is_empty()
        {
            return Err("guarded sum flow checked family or nominal disagrees".into());
        }
        // The existing TypeScope verifies all checked registries and native
        // variant tags/layouts. Retain the entire ordered checked inventory,
        // not just the selected constructor's arity or its display alias.
        let mut variants = Vec::new();
        for (ordinal, (source, native)) in checked
            .constructors
            .iter()
            .zip(&nominal.constructors)
            .enumerate()
        {
            if source.name != native.name
                || source.indexed.is_some()
                || native.needs_refinement
                || native.values.as_ref().map(Vec::len) != Some(native.fields.len())
                || source.fields.len() != native.fields.len()
                || !source
                    .fields
                    .iter()
                    .zip(&native.fields)
                    .all(|((name, _), (native_name, _))| name == native_name)
            {
                return Err("guarded sum flow checked constructor inventory disagrees".into());
            }
            let (reference, fields) = nominal.constructor(&source.name)?;
            if reference.family != ty.head
                || reference.ordinal != ordinal
                || reference.display_family != ty.family
                || fields.len() != native.fields.len()
            {
                return Err("guarded sum flow constructor identity disagrees".into());
            }
            let fields = fields
                .into_iter()
                .zip(&source.fields)
                .map(|((name, field), (_, source_ty))| {
                    let sort = scalar_sort(&field.ty)?;
                    let exact = match sort {
                        Sort::Int => Ty::int(),
                        Sort::Bool => Ty::bool(),
                    };
                    if source_ty != &exact {
                        return Err("guarded sum flow checked scalar payload type disagrees".into());
                    }
                    field.ty.require_mir(&field.storage)?;
                    Ok((name, sort))
                })
                .collect::<Result<Vec<_>, EncodingError>>()?;
            variants.push(Variant {
                name: source.name.clone(),
                fields,
            });
        }
        let owners = self
            .session
            .project_owners
            .as_ref()
            .ok_or("missing checked project owners")?;
        let owner = owners
            .nominals
            .get(&ty.head.name)
            .copied()
            .flatten()
            .ok_or("missing unique guarded sum flow nominal owner")?;
        let owner = owners.module(owner)?;
        Ok(Sum {
            package: owner.package.clone(),
            module: owner.module.clone(),
            name: ty.head.name.clone(),
            variants,
        })
    }

    fn record(
        &self,
        ty: &ModelType,
        constructor: Option<&ConstructorRef>,
    ) -> Result<Record, EncodingError> {
        let ModelType::Nominal(ty) = ty else {
            return Err("guarded contextual probe requires a checked record".into());
        };
        if ty.kind != NominalKind::Struct
            || ty.head.indexed_origin.is_some()
            || !ty.arguments.is_empty()
            || !ty.model_arguments.is_empty()
            || !self.selected.contains(&ty.head.name)
        {
            return Err("guarded contextual probe requires a selected concrete struct".into());
        }
        let nominal = self
            .session
            .nominals
            .get(&ty.key)
            .ok_or("missing guarded contextual probe nominal")?;
        if &nominal.ty != ty || nominal.constructors.len() != 1 {
            return Err("guarded contextual probe concrete nominal disagrees".into());
        }
        let (reference, fields) = nominal.constructor("mk")?;
        if fields.len() != nominal.constructors[0].fields.len()
            || nominal.constructors[0].values.as_ref().map(Vec::len) != Some(fields.len())
        {
            return Err("guarded contextual probe native field inventory disagrees".into());
        }
        if constructor.is_some_and(|c| {
            c.family != reference.family
                || c.ordinal != reference.ordinal
                || c.display_family != reference.display_family
        }) {
            return Err("guarded contextual probe constructor disagrees".into());
        }
        let owners = self
            .session
            .project_owners
            .as_ref()
            .ok_or("missing checked project owners")?;
        let owner = owners
            .nominals
            .get(&ty.head.name)
            .copied()
            .flatten()
            .ok_or("missing unique guarded contextual probe nominal owner")?;
        let owner = owners.module(owner)?;
        let fields = fields
            .into_iter()
            .map(|(name, field)| {
                Ok((
                    name.ok_or("missing guarded contextual probe field name")?,
                    scalar_sort(&field.ty)?,
                ))
            })
            .collect::<Result<Vec<_>, EncodingError>>()?;
        Ok(Record {
            package: owner.package.clone(),
            module: owner.module.clone(),
            name: ty.head.name.clone(),
            fields,
        })
    }

    fn flow(&self, flow: &ProbeFlow) -> Result<evaluator::Flow, EncodingError> {
        use evaluator::Flow;
        Ok(match flow {
            ProbeFlow::Value(value) => Flow::Value(self.term(value)?),
            ProbeFlow::Unit => Flow::Unit,
            ProbeFlow::Return(value) => Flow::Return(self.term(value)?),
            ProbeFlow::Select(cond, yes, no) => Flow::Select(
                Box::new(self.term(cond)?),
                Box::new(self.flow(yes)?),
                Box::new(self.flow(no)?),
            ),
            ProbeFlow::Let(local, value, body) => Flow::Let(
                self::local(*local),
                Box::new(self.term(value)?),
                Box::new(self.flow(body)?),
            ),
            ProbeFlow::Block(steps) => Flow::Block(
                steps
                    .iter()
                    .map(|step| self.flow(step))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }

    fn term(&self, term: &Term) -> Result<Expr, EncodingError> {
        self.shape(&term.ty)?;
        let boxed = |t: &Term| self.term(t).map(Box::new);
        let children = |terms: &[Term]| {
            terms
                .iter()
                .map(|t| self.term(t))
                .collect::<Result<Vec<_>, _>>()
        };
        let expr = match &term.kind {
            TermKind::ProbeFunctionFlow(flow) => {
                if !self.session.guarded_flow_probe {
                    return Err("checked flow is outside the return-free diagnostic domain".into());
                }
                Expr::FunctionFlow(Box::new(self.flow(flow)?))
            }
            TermKind::Int(value) => Expr::Literal(scalar::Value::Int(*value)),
            TermKind::Bool(value) => Expr::Literal(scalar::Value::Bool(*value)),
            TermKind::Local(id) => Expr::Local(local(*id)),
            TermKind::Unary(op, value) => Expr::Unary(
                match op {
                    UnaryOp::Neg => scalar::UnaryOp::Neg,
                    UnaryOp::Not => scalar::UnaryOp::Not,
                },
                boxed(value)?,
            ),
            TermKind::Binary(op, lhs, rhs) => {
                Expr::Binary(operator(*op)?, boxed(lhs)?, boxed(rhs)?)
            }
            TermKind::If(cond, yes, no) => Expr::Select(boxed(cond)?, boxed(yes)?, boxed(no)?),
            TermKind::Let(id, initializer, body) => {
                Expr::Let(local(*id), boxed(initializer)?, boxed(body)?)
            }
            TermKind::Block(steps) => Expr::Block(children(steps)?),
            TermKind::Tuple(fields) if self.session.guarded_tuple_probe => {
                let ModelType::Tuple(types) = &term.ty else {
                    return Err("guarded tuple literal lacks checked tuple type".into());
                };
                if fields.len() != types.len()
                    || fields.iter().zip(types).any(|(field, ty)| &field.ty != ty)
                {
                    return Err("guarded tuple literal disagrees with ordered field types".into());
                }
                Expr::Tuple(children(fields)?)
            }
            TermKind::TupleField(tuple, index) if self.session.guarded_tuple_probe => {
                let ModelType::Tuple(fields) = &tuple.ty else {
                    return Err("guarded tuple projection lacks checked tuple type".into());
                };
                if fields.get(*index) != Some(&term.ty) {
                    return Err("guarded tuple projection disagrees with checked field".into());
                }
                Expr::TupleField(boxed(tuple)?, *index)
            }
            TermKind::Call {
                definition,
                arguments,
                ..
            } => Expr::Call(definition.0, children(arguments)?),
            TermKind::Match(..) if self.session.guarded_sum_probe => {
                return Err("guarded sum flow does not evaluate refutable matches".into());
            }
            TermKind::Construct(constructor, fields) if self.session.guarded_sum_probe => {
                let sum = self.sum(&term.ty)?;
                let ModelType::Nominal(ty) = &term.ty else {
                    unreachable!()
                };
                if constructor.family != ty.head || constructor.display_family != ty.family {
                    return Err(
                        "guarded sum flow constructor disagrees with checked nominal".into(),
                    );
                }
                let variant = sum
                    .variants
                    .get(constructor.ordinal)
                    .ok_or("guarded sum flow constructor ordinal out of range")?;
                if fields.len() != variant.fields.len()
                    || !fields
                        .iter()
                        .zip(&variant.fields)
                        .all(|(field, (_, sort))| scalar_sort(&field.ty).ok() == Some(*sort))
                {
                    return Err(
                        "guarded sum flow payload disagrees with checked ordered fields".into(),
                    );
                }
                Expr::ConstructSum(sum, constructor.ordinal, children(fields)?)
            }
            TermKind::Struct {
                constructor,
                bindings,
                fields,
            } => {
                let record = self.record(&term.ty, Some(constructor))?;
                // Every declaration-order field must be exactly one of the
                // source-order initializer bindings, never a new evaluation.
                if bindings.len() != record.fields.len() || fields.len() != bindings.len() {
                    return Err("guarded contextual probe struct field inventory disagrees".into());
                }
                let mut seen = BTreeSet::new();
                for (field, (_, sort)) in fields.iter().zip(&record.fields) {
                    let TermKind::Local(id) = &field.kind else {
                        return Err(
                            "guarded contextual probe struct field is not an initializer local"
                                .into(),
                        );
                    };
                    let initializer = bindings
                        .iter()
                        .find(|(binding, _)| binding == id)
                        .ok_or("missing guarded contextual probe initializer")?;
                    if !seen.insert(local(*id))
                        || field.ty != initializer.1.ty
                        || scalar_sort(&field.ty)? != *sort
                    {
                        return Err(
                            "guarded contextual probe initializer correspondence disagrees".into(),
                        );
                    }
                }
                // Bind in source order, build in declaration order. A field
                // projection cannot erase the other eager initializers.
                let mut result = Expr::Record(record, children(fields)?);
                for (id, initializer) in bindings.iter().rev() {
                    result = Expr::Let(local(*id), boxed(initializer)?, Box::new(result));
                }
                result
            }
            TermKind::Field {
                object,
                constructor,
                field,
                arity,
                ..
            } => {
                let record = self.record(&object.ty, Some(constructor))?;
                if record.fields.len() != *arity
                    || record.fields.get(*field).map(|(_, sort)| *sort)
                        != Some(scalar_sort(&term.ty)?)
                {
                    return Err(
                        "guarded contextual probe field disagrees with checked layout".into(),
                    );
                }
                Expr::Field(record, *field, boxed(object)?)
            }
            _ => {
                return Err(
                    "guarded contextual probe term outside the initial scalar/struct slice".into(),
                )
            }
        };
        Ok(expr)
    }
}

fn local(id: LocalId) -> Local {
    match id {
        LocalId::Parameter(i) => Local::Parameter(i),
        LocalId::Generated(i) => Local::Generated(i),
    }
}

fn operator(op: BinaryOperator) -> Result<Op, EncodingError> {
    Ok(Op::Binary(match op {
        BinaryOperator::Eq => BinaryOp::Eq,
        BinaryOperator::NotEq => BinaryOp::NotEq,
        // The experimental checked encoder turns short circuit into If.
        // Bool ordering is refused rather than erasing strict operands.
        BinaryOperator::And | BinaryOperator::Or => {
            return Err("guarded contextual probe ambiguous boolean evaluation".into())
        }
        BinaryOperator::Add => BinaryOp::Add,
        BinaryOperator::Sub => BinaryOp::Sub,
        BinaryOperator::Mul => BinaryOp::Mul,
        BinaryOperator::SignedLt => BinaryOp::Lt,
        BinaryOperator::SignedGt => BinaryOp::Gt,
        BinaryOperator::SignedLe => BinaryOp::LtEq,
        BinaryOperator::SignedGe => BinaryOp::GtEq,
        BinaryOperator::ProbeDiv => return Ok(Op::Division(DivisionOp::Quotient)),
        BinaryOperator::ProbeRem => return Ok(Op::Division(DivisionOp::Remainder)),
    }))
}
