//! Test-only statement control. All values still go through the checked
//! contextual encoder, including partial scalar operations and nominal fields.
//! An absent continuation is a control property, not a Never data value.
use super::*;

// None means all paths exit this function. Unit (when present) is an ordinary
// statement continuation, not a value that can stand in for a return payload.
type CheckedFlow = (ProbeFlow, Option<ModelType>);

impl<'a, 'session, 'project, 'registry> Encoder<'a, 'session, 'project, 'registry> {
    pub(super) fn probe_function_body(
        &mut self,
        body: &'a MirExpr,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        if !self.types.session.guarded_probe
            || !self.types.session.guarded_flow_probe
            || self.definition_scope == DefinitionScope::Parametric
            || self.function.has_tail_calls
            || self.source_file.is_none()
        {
            return Err("checked flow requires a concrete nonrecursive diagnostic body".into());
        }
        let result = self.result;
        let (flow, continuation) = self.probe_statement(body, Some(result), depth)?;
        if continuation.as_ref().is_some_and(|ty| ty != result) {
            return Err("checked flow fallthrough disagrees with enclosing function result".into());
        }
        Ok(Term::new(
            TermKind::ProbeFunctionFlow(Box::new(flow)),
            result.clone(),
        ))
    }

    /// Compile only an irrefutable flat tuple pattern into eager lexical
    /// bindings. The scrutinee is evaluated exactly once even for wildcards;
    /// every projection reads that captured value. Reuse the ordinary checked
    /// pattern encoder for ABI, arity, declaration types and duplicate names.
    /// The caller restores `scope` on success and on error.
    fn probe_tuple_bindings(
        &mut self,
        scrutinee: &'a MirExpr,
        arms: &'a [MirMatchArm],
        scope: usize,
        depth: usize,
    ) -> Result<Vec<(LocalId, Term)>, EncodingError> {
        let [arm] = arms else {
            return Err(
                "checked tuple flow requires a single unguarded irrefutable flat tuple pattern"
                    .into(),
            );
        };
        let MirPattern::Tuple(fields) = &arm.pattern else {
            return Err(
                "checked tuple flow requires a single unguarded irrefutable flat tuple pattern"
                    .into(),
            );
        };
        if arm.guard.is_some()
            || fields.len() < 2
            || fields
                .iter()
                .any(|field| !matches!(field, MirPattern::Var(..) | MirPattern::Wildcard))
        {
            return Err(
                "checked tuple flow requires a single unguarded irrefutable flat tuple pattern"
                    .into(),
            );
        }
        let subject = self.expression(scrutinee, None, depth)?;
        subject.ty.require_mir(scrutinee.ty())?;
        let ModelType::Tuple(types) = &subject.ty else {
            return Err("checked tuple pattern requires a checked tuple subject".into());
        };
        if fields.len() != types.len() || types.iter().any(|ty| matches!(ty, ModelType::Tuple(_))) {
            return Err("checked tuple pattern disagrees with flat tuple arity".into());
        }
        let pattern = self.pattern(
            &arm.pattern,
            &subject.ty,
            None,
            PatternStorage::Standalone,
            scope,
            depth,
        )?;
        if pattern.ty != subject.ty {
            return Err("checked tuple pattern type disagrees with subject".into());
        }
        let PatternKind::Tuple(patterns) = pattern.kind else {
            return Err("checked tuple pattern did not encode as tuple".into());
        };
        let subject_id = self.fresh();
        let captured = Term::new(TermKind::Local(subject_id), subject.ty.clone());
        let mut bindings = vec![(subject_id, subject)];
        for (index, field) in patterns.into_iter().enumerate() {
            let ModelType::Tuple(types) = &captured.ty else {
                unreachable!()
            };
            if types.get(index) != Some(&field.ty) {
                return Err(
                    "checked tuple pattern field disagrees with ordered subject type".into(),
                );
            }
            match field.kind {
                PatternKind::Wildcard => {}
                PatternKind::Bind(id) => bindings.push((
                    id,
                    Term::new(
                        TermKind::TupleField(Box::new(captured.clone()), index),
                        field.ty,
                    ),
                )),
                _ => return Err("checked tuple pattern is not irrefutable".into()),
            }
        }
        Ok(bindings)
    }

    pub(super) fn probe_tuple_value(
        &mut self,
        scrutinee: &'a MirExpr,
        arms: &'a [MirMatchArm],
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let scope = self.locals.len();
        let result = (|| {
            let bindings = self.probe_tuple_bindings(scrutinee, arms, scope, depth)?;
            let mut body = self.expression(&arms[0].body, expected, depth)?;
            for (id, value) in bindings.into_iter().rev() {
                let ty = body.ty.clone();
                body = Term::new(TermKind::Let(id, Box::new(value), Box::new(body)), ty);
            }
            Ok(body)
        })();
        self.locals.truncate(scope);
        result
    }

    fn probe_source_type(&self, expr: &MirExpr) -> Option<&'a Ty> {
        let location = expr.source_span()?;
        if Some(location.file) != self.source_file {
            return None;
        }
        self.expression_types
            .get(&(location.span.start, location.span.end))
            .copied()
    }

    fn probe_statement(
        &mut self,
        expr: &'a MirExpr,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<CheckedFlow, EncodingError> {
        let result = self.probe_statement_inner(expr, expected, depth);
        result.map_err(|mut error| {
            error.location = error.location.or(expr.source_span());
            error
        })
    }

    fn probe_statement_inner(
        &mut self,
        expr: &'a MirExpr,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<CheckedFlow, EncodingError> {
        if depth >= 96 || self.remaining == 0 {
            return Err("kernel model MIR encoding budget exhausted".into());
        }
        self.remaining -= 1;
        let next = depth + 1;
        let source = self.probe_source_type(expr);
        let never = source == Some(&Ty::Never);
        let checked = match source {
            Some(Ty::Never) | None => None,
            Some(ty) => Some(self.types.source(ty)?),
        };
        if let (Some(checked), Some(expected)) = (&checked, expected) {
            if checked != expected {
                return Err("checked flow continuation type disagrees with context".into());
            }
        }
        let desired = checked.as_ref().or(expected);
        let (flow, continuation) = match expr {
            MirExpr::Return(payload, _) => {
                // Require an owned checked Return. Literals, locals and
                // synthetic Let/Block wrappers do not carry MIR source spans;
                // the existing value encoder checks their exact type, locals,
                // available source types, constructors and layout against
                // the enclosing result, not merely its ABI representation.
                if !never || expr.ty() != &MirType::Never {
                    return Err("checked flow Return lacks exact checked exit type".into());
                }
                let result = self.result;
                let payload = self.expression(payload, Some(result), next)?;
                if &payload.ty != result {
                    return Err(
                        "checked flow Return payload disagrees with enclosing function result"
                            .into(),
                    );
                }
                (ProbeFlow::Return(payload), None)
            }
            MirExpr::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                let cond = self.expression(cond, Some(&ModelType::Bool), next)?;
                let (yes, yes_type) = self.probe_statement(then_body, desired, next)?;
                let (no, no_type) = self.probe_statement(else_body, desired, next)?;
                let continuation = match (yes_type, no_type) {
                    (None, other) | (other, None) => other,
                    (Some(yes), Some(no)) if yes == no => Some(yes),
                    _ => return Err("checked flow branch continuation types disagree".into()),
                };
                (
                    ProbeFlow::Select(cond, Box::new(yes), Box::new(no)),
                    continuation,
                )
            }
            MirExpr::Let {
                name,
                ty,
                value,
                body,
            } => {
                // A Return is not permitted in a value position. Existing
                // value extraction checks the eager initializer and call args.
                let value = self.expression(value, None, next)?;
                value.ty.require_mir(ty)?;
                let symbol = self.fresh();
                let mut local = Term::new(TermKind::Local(symbol), value.ty.clone());
                local.origin = value.origin;
                self.locals.push((name, local));
                let body = self.probe_statement(body, desired, next);
                self.locals.pop();
                let (body, continuation) = body?;
                (ProbeFlow::Let(symbol, value, Box::new(body)), continuation)
            }
            MirExpr::Block(expressions, _) => {
                let mut steps = Vec::new();
                let mut continuation = Some(ModelType::Unit);
                for (index, expression) in expressions.iter().enumerate() {
                    // Even after a guaranteed exit, structurally check the
                    // remaining subtree with its actual source type. It has
                    // no fallthrough obligation and will not run.
                    let expected = if index + 1 == expressions.len() && continuation.is_some() {
                        desired
                    } else {
                        None
                    };
                    let (step, next_type) = self.probe_statement(expression, expected, next)?;
                    steps.push(step);
                    if continuation.is_some() {
                        continuation = next_type;
                    }
                }
                if steps.is_empty() {
                    (ProbeFlow::Unit, continuation)
                } else {
                    (ProbeFlow::Block(steps), continuation)
                }
            }
            MirExpr::Match {
                scrutinee, arms, ..
            } if self.types.session.guarded_tuple_probe
                && expr
                    .descendants()
                    .iter()
                    .any(|child| matches!(child, MirExpr::Return(..))) =>
            {
                let scope = self.locals.len();
                let result = (|| {
                    let bindings = self.probe_tuple_bindings(scrutinee, arms, scope, next)?;
                    let (mut body, continuation) =
                        self.probe_statement(&arms[0].body, desired, next)?;
                    for (id, value) in bindings.into_iter().rev() {
                        body = ProbeFlow::Let(id, value, Box::new(body));
                    }
                    Ok::<_, EncodingError>((body, continuation))
                })();
                self.locals.truncate(scope);
                result?
            }
            MirExpr::Match { .. }
                if expr
                    .descendants()
                    .iter()
                    .any(|child| matches!(child, MirExpr::Return(..))) =>
            {
                return Err("checked flow Return-bearing match is unsupported".into());
            }
            // No new value calculus, nor any Return in a value position.
            // The existing encoder remains the sole source of value terms.
            _ => {
                let value = self.expression(expr, desired, next)?;
                let ty = value.ty.clone();
                let flow = if ty == ModelType::Unit && matches!(&value.kind, TermKind::Unit) {
                    ProbeFlow::Unit
                } else {
                    ProbeFlow::Value(value)
                };
                (flow, Some(ty))
            }
        };
        if let Some(continuation) = &continuation {
            if never || desired.is_some_and(|expected| expected != continuation) {
                return Err(
                    "checked flow fallthrough disagrees with checked expression type".into(),
                );
            }
            // As in the ordinary value encoder, a MIR Let stores its
            // initializer type, not the continuation's representation.
            if !matches!(expr, MirExpr::Let { .. }) {
                continuation.require_mir(expr.ty())?;
            }
        }
        Ok((flow, continuation))
    }
}
