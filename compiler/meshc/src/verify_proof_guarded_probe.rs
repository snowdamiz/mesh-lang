//! Test-only contextual execution probe. The ordinary checked binder and
//! nominal encoder run first; this module cannot produce proof evidence.
use super::*;
use mesh_verify_core::scalar::{self, BinaryOp, DivisionOp, Sort};

#[path = "../../mesh-verify-core/tests/support/contextual_definedness.rs"]
pub(crate) mod evaluator;

use evaluator::{Expr, Local, Op, Record, Shape};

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
    let lower = Lower {
        session,
        selected: &admitted.selected,
    };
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
            ModelType::Nominal(_) => Ok(Shape::Record(self.record(ty, None)?)),
            _ => Ok(Shape::Scalar(scalar_sort(ty)?)),
        }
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
            TermKind::Call {
                definition,
                arguments,
                ..
            } => Expr::Call(definition.0, children(arguments)?),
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
