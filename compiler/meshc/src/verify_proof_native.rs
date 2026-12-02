//! Experimental authored result-law proofs for Bool and machine Int.
//!
//! Consume the admitted typed session model, never the Lean rendering. Inline
//! nonrecursive calls and lexical lets into a bounded scalar DAG, validating
//! even unused arguments, local initializers and branch/block subterms. Unit is
//! allowed only as an intermediate, not in a function signature. Matches,
//! aggregates, generic/indexed terms, recursion and non-scalar calls remain
//! unsupported. This is extraction/elaboration, not an equivalence solver:
//! only the proof core may accept the closed equality and supplied evidence.

#[cfg(test)]
use super::Verdict;
use super::{
    model::{
        self, BinaryOperator, Definition, DefinitionId, DefinitionScope, LocalId, ModelType,
        TermKind,
    },
    Code, EncodingError, MirFunction, ProofTerm,
};
use mesh_codegen::mir::{MirSourceSpan, UnaryOp as MirUnaryOp};
use mesh_verify_core::{
    proof::{
        CheckError, CheckedEnvironment, Evidence, Limits, Proposition, Sort as ProofSort, Term,
    },
    scalar::{BinaryOp, Model, ModelError, Node, NodeId, Sort, UnaryOp, Validated},
};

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
        "native result proof elaboration budget exhausted",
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

fn sort(ty: &ModelType) -> Result<Sort> {
    match ty {
        ModelType::Bool => Ok(Sort::Bool),
        ModelType::Int => Ok(Sort::Int),
        _ => Err(unsupported("native result proof requires Bool or Int")),
    }
}

fn proof_sort(sort: Sort) -> ProofSort {
    match sort {
        Sort::Bool => ProofSort::Bool,
        Sort::Int => ProofSort::Int,
    }
}

#[derive(Clone, Copy)]
enum Value {
    Scalar(NodeId, Sort),
    Unit,
}

impl Value {
    fn node(self) -> Result<NodeId> {
        match self {
            Self::Scalar(id, _) => Ok(id),
            Self::Unit => Err(unsupported("Unit is not a native proof scalar operand")),
        }
    }

    fn require(self, ty: &ModelType) -> Result<Self> {
        match (self, ty) {
            (Self::Unit, ModelType::Unit)
            | (Self::Scalar(_, Sort::Bool), ModelType::Bool)
            | (Self::Scalar(_, Sort::Int), ModelType::Int) => Ok(self),
            _ => Err(unsupported("native result proof model type mismatch")),
        }
    }
}

struct Builder<'a> {
    definitions: &'a [Definition],
    nodes: Vec<Node>,
    // Retain extracted types and provenance for every node, even for expressions
    // eliminated by pure let/block substitution or an ignored call argument.
    annotations: Vec<(Sort, Option<MirSourceSpan>)>,
    budget: Budget,
}

impl<'a> Builder<'a> {
    fn node(&mut self, node: Node, sort: Sort, location: Option<MirSourceSpan>) -> Result<Value> {
        self.budget.visit(0)?;
        let id = self.nodes.len() as NodeId;
        self.nodes.push(node);
        self.annotations.push((sort, location));
        Ok(Value::Scalar(id, sort))
    }

    fn definition(
        &mut self,
        id: DefinitionId,
        arguments: Vec<Value>,
        depth: usize,
    ) -> Result<Value> {
        self.budget.visit(depth)?;
        let definition = self
            .definitions
            .get(id.0)
            .ok_or_else(|| unsupported("unknown native result proof definition ID"))?;
        let result = (|| {
            if definition.scope == DefinitionScope::Parametric
                || !definition.rigid_parameters.is_empty()
                || !definition.rigid_kinds.is_empty()
                || !definition.recursive_aliases.is_empty()
                || definition.decreasing_parameter.is_some()
            {
                return Err(unsupported(
                    "native result proof does not admit generic or recursive definitions",
                ));
            }
            sort(&definition.result)?;
            if definition.params.len() != arguments.len() {
                return Err(unsupported("native result proof argument count mismatch"));
            }
            let mut locals = Vec::new();
            for (index, (argument, ty)) in arguments.into_iter().zip(&definition.params).enumerate()
            {
                sort(ty)?;
                locals.push((LocalId::Parameter(index), argument.require(ty)?));
            }
            self.term(id, &definition.body, &mut locals, depth + 1)?
                .require(&definition.result)
        })();
        result.map_err(|mut error| {
            error.reason = format!(
                "definition `{}`: {}",
                definition.native_symbol, error.reason
            );
            at(error, definition.body.location)
        })
    }

    fn term(
        &mut self,
        owner: DefinitionId,
        term: &model::Term,
        locals: &mut Vec<(LocalId, Value)>,
        depth: usize,
    ) -> Result<Value> {
        let result = (|| {
            self.budget.visit(depth)?;
            if !matches!(term.ty, ModelType::Unit) {
                sort(&term.ty)?;
            }
            let next = depth + 1;
            let value = match &term.kind {
                TermKind::Bool(value) => {
                    self.node(Node::Bool(*value), Sort::Bool, term.location)?
                }
                TermKind::Int(value) => self.node(Node::Int(*value), Sort::Int, term.location)?,
                TermKind::Unit => Value::Unit,
                TermKind::Local(local) => locals
                    .iter()
                    .rev()
                    .find(|(id, _)| id == local)
                    .map(|(_, value)| *value)
                    .ok_or_else(|| unsupported("unbound native result proof local"))?,
                TermKind::Unary(op, operand) => {
                    let arg = self.term(owner, operand, locals, next)?.node()?;
                    let op = match op {
                        MirUnaryOp::Neg => UnaryOp::Neg,
                        MirUnaryOp::Not => UnaryOp::Not,
                    };
                    self.node(Node::Unary { op, arg }, sort(&term.ty)?, term.location)?
                }
                TermKind::Binary(op, lhs, rhs) => {
                    let lhs = self.term(owner, lhs, locals, next)?.node()?;
                    let rhs = self.term(owner, rhs, locals, next)?.node()?;
                    let op = match op {
                        BinaryOperator::Eq => BinaryOp::Eq,
                        BinaryOperator::NotEq => BinaryOp::NotEq,
                        BinaryOperator::And => BinaryOp::And,
                        BinaryOperator::Or => BinaryOp::Or,
                        BinaryOperator::Add => BinaryOp::Add,
                        BinaryOperator::Sub => BinaryOp::Sub,
                        BinaryOperator::Mul => BinaryOp::Mul,
                        BinaryOperator::SignedLt => BinaryOp::Lt,
                        BinaryOperator::SignedGt => BinaryOp::Gt,
                        BinaryOperator::SignedLe => BinaryOp::LtEq,
                        BinaryOperator::SignedGe => BinaryOp::GtEq,
                        #[cfg(test)]
                        BinaryOperator::ProbeDiv | BinaryOperator::ProbeRem => {
                            return Err(unsupported("guarded contextual probe is not proof input"));
                        }
                    };
                    self.node(
                        Node::Binary { op, lhs, rhs },
                        sort(&term.ty)?,
                        term.location,
                    )?
                }
                TermKind::If(condition, yes, no) => {
                    let condition = self
                        .term(owner, condition, locals, next)?
                        .require(&ModelType::Bool)?
                        .node()?;
                    let yes = self.term(owner, yes, locals, next)?.require(&term.ty)?;
                    let no = self.term(owner, no, locals, next)?.require(&term.ty)?;
                    if matches!(term.ty, ModelType::Unit) {
                        Value::Unit
                    } else {
                        self.node(
                            Node::Select {
                                condition,
                                yes: yes.node()?,
                                no: no.node()?,
                            },
                            sort(&term.ty)?,
                            term.location,
                        )?
                    }
                }
                TermKind::Let(local, value, body) => {
                    let value = self.term(owner, value, locals, next)?;
                    if !matches!(local, LocalId::Generated(_))
                        || locals.iter().any(|(existing, _)| existing == local)
                    {
                        return Err(unsupported("invalid native result proof let identity"));
                    }
                    locals.push((*local, value));
                    let body = self.term(owner, body, locals, next);
                    locals.pop();
                    body?
                }
                TermKind::Block(steps) => {
                    let (last, discarded) = steps
                        .split_last()
                        .ok_or_else(|| unsupported("empty native result proof block"))?;
                    for step in discarded {
                        self.term(owner, step, locals, next)?;
                    }
                    self.term(owner, last, locals, next)?
                }
                TermKind::Call {
                    definition,
                    arguments,
                    ..
                } => {
                    // Standalone expectations may not silently refer to an
                    // implementation. IDs must resolve to earlier project bodies.
                    if self.definitions[owner.0].scope != DefinitionScope::Project
                        || definition.0 >= owner.0
                        || !self
                            .definitions
                            .get(definition.0)
                            .is_some_and(|callee| callee.scope == DefinitionScope::Project)
                    {
                        return Err(unsupported(
                            "native result proof requires a dependency-ordered project call",
                        ));
                    }
                    let arguments = arguments
                        .iter()
                        .map(|arg| self.term(owner, arg, locals, next))
                        .collect::<Result<Vec<_>>>()?;
                    self.definition(*definition, arguments, next)?
                }
                _ => {
                    return Err(unsupported(
                        "native result proof does not admit matches, aggregates or recursive terms",
                    ))
                }
            };
            value.require(&term.ty)
        })();
        result.map_err(|error| at(error, term.location))
    }
}

// Expand the checked DAG into the proof core's tree representation. The
// shared budget and depth bound cover repeated references as well as unique
// nodes; expanding a chain of duplicating lets cannot allocate exponentially.
fn proof_term(
    checked: &Validated<'_>,
    id: NodeId,
    budget: &mut Budget,
    depth: usize,
) -> Result<Term> {
    budget.visit(depth)?;
    let mut child = |id| proof_term(checked, id, budget, depth + 1).map(Box::new);
    Ok(match checked.model().nodes[id as usize] {
        Node::Input { index } => Term::Var(index),
        Node::Bool(value) => Term::Bool(value),
        Node::Int(value) => Term::Int(value),
        Node::Unary { op, arg } => Term::Unary(op, child(arg)?),
        Node::Binary { op, lhs, rhs } => Term::Binary(op, child(lhs)?, child(rhs)?),
        Node::Division { .. } => {
            return Err(unsupported(
                "authored scalar proofs do not support partial division or remainder",
            ));
        }
        Node::Select { condition, yes, no } => Term::If(child(condition)?, child(yes)?, child(no)?),
    })
}

fn evidence(
    proof: &ProofTerm,
    scope: &[(&str, Sort)],
    budget: &mut Budget,
    depth: usize,
) -> Result<Evidence> {
    budget.visit(depth)?;
    match proof {
        ProofTerm::PremiseFalse => Err(rejected(
            "premise_false requires a checked contextual premise",
        )),
        ProofTerm::Refl => Ok(Evidence::Refl),
        ProofTerm::Cases {
            variable,
            on_false,
            on_true,
        } => {
            let level = scope
                .iter()
                .position(|(name, _)| *name == variable.as_str())
                .ok_or_else(|| rejected(format!("unknown proof binding `{variable}`")))?;
            if scope[level].1 != Sort::Bool {
                return Err(rejected(format!(
                    "native proof cases requires Bool binding `{variable}`"
                )));
            }
            let mut branch = scope.to_vec();
            // The kernel substitutes the tested binder and removes its level,
            // renumbering all later levels. Elaborate in that reduced scope.
            branch.remove(level);
            Ok(Evidence::BoolCases {
                variable: level as u32,
                on_false: Box::new(evidence(on_false, &branch, budget, depth + 1)?),
                on_true: Box::new(evidence(on_true, &branch, budget, depth + 1)?),
            })
        }
        ProofTerm::Exact(_) | ProofTerm::Congruence { .. } | ProofTerm::Induction { .. } => Err(
            rejected("native result proof currently supports only refl and Bool cases"),
        ),
    }
}

fn core_error(error: CheckError) -> EncodingError {
    let code = match error {
        CheckError::StepLimit | CheckError::DepthLimit => Code::SolverTimeout,
        _ => Code::ProofRejected,
    };
    EncodingError::new(code, format!("native result proof did not check: {error}"))
}

#[cfg(test)]
pub(super) fn check(
    definitions: &[Definition],
    model: &model::KernelModel,
    expected: &MirFunction,
    proof: &ProofTerm,
) -> Result<Verdict> {
    check_with_evidence(definitions, model, expected, proof)?;
    Ok(Verdict::Verified)
}

/// Return the exact closed proposition and authored evidence only after the
/// proof kernel accepts them. All admitted scalar definitions are inlined, so
/// this pair needs no additional proof-core declarations for replay.
pub(super) fn check_with_evidence(
    definitions: &[Definition],
    model: &model::KernelModel,
    expected: &MirFunction,
    proof: &ProofTerm,
) -> Result<(Proposition, Evidence)> {
    if model.actual == model.expected
        || model.actual.0 >= model.expected.0
        || model.parameter_models.len() != expected.params.len()
    {
        return Err(unsupported(
            "native result proof model root/parameter mismatch",
        ));
    }
    let actual_definition = definitions
        .get(model.actual.0)
        .ok_or_else(|| unsupported("missing native result proof implementation"))?;
    let expected_definition = definitions
        .get(model.expected.0)
        .ok_or_else(|| unsupported("missing native result proof expectation"))?;
    if actual_definition.scope != DefinitionScope::Project
        || expected_definition.scope != DefinitionScope::StandaloneLaw
        || actual_definition.signature != expected_definition.signature
        || actual_definition.params != model.parameter_models
        || expected_definition.params != model.parameter_models
        || actual_definition.result != expected_definition.result
    {
        return Err(unsupported(
            "native result proof model signature/scope mismatch",
        ));
    }
    if model.parameter_models.len() >= MAX_DEPTH {
        return Err(limit());
    }
    let inputs = model
        .parameter_models
        .iter()
        .map(sort)
        .collect::<Result<Vec<_>>>()?;
    let mut builder = Builder {
        definitions,
        nodes: Vec::new(),
        annotations: Vec::new(),
        budget: Budget(MAX_STEPS),
    };
    let mut arguments = Vec::new();
    let mut scope = Vec::new();
    for (index, ((name, _), &sort)) in expected.params.iter().zip(&inputs).enumerate() {
        if scope.iter().any(|(prior, _)| *prior == name.as_str()) {
            return Err(rejected(format!("duplicate proof binding `{name}`")));
        }
        scope.push((name.as_str(), sort));
        arguments.push(builder.node(
            Node::Input {
                index: index as u32,
            },
            sort,
            None,
        )?);
    }
    let actual = builder
        .definition(model.actual, arguments.clone(), 0)?
        .node()?;
    let expected = builder.definition(model.expected, arguments, 0)?.node()?;
    let dag = Model {
        inputs,
        nodes: builder.nodes,
        actual,
        expected,
    };
    let checked = dag.validate().map_err(|error| {
        let location = match &error {
            ModelError::InvalidNode { node, .. } => builder
                .annotations
                .get(*node as usize)
                .and_then(|(_, location)| *location),
            _ => None,
        };
        at(
            unsupported(format!("invalid native result proof scalar model: {error}")),
            location,
        )
    })?;
    for (index, &(declared, location)) in builder.annotations.iter().enumerate() {
        if checked.sort(index as NodeId) != Some(declared) {
            return Err(at(
                unsupported("native result proof model node type mismatch"),
                location,
            ));
        }
    }
    let mut goal = Proposition::Equal(
        proof_term(&checked, actual, &mut builder.budget, 0)?,
        proof_term(&checked, expected, &mut builder.budget, 0)?,
    );
    let mut proof = evidence(proof, &scope, &mut builder.budget, 0)?;
    // Bind every parameter (including unused parameters), in law order.
    for &sort in dag.inputs.iter().rev() {
        goal = Proposition::Forall(proof_sort(sort), Box::new(goal));
        proof = Evidence::ForallIntro(Box::new(proof));
    }
    CheckedEnvironment::default()
        .check(&goal, &proof, Limits::default())
        .map_err(core_error)?;
    Ok((goal, proof))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_proof::{check_native, CheckedCallee, ModelSession};
    use mesh_codegen::mir::{BinOp, MirExpr, MirSourceId, MirType};
    use mesh_common::span::Span;
    use mesh_typeck::{
        ty::{Ty, TyCon},
        TypeRegistry,
    };
    use std::collections::BTreeMap;

    fn function(
        name: &str,
        params: &[(&str, MirType)],
        result: MirType,
        body: MirExpr,
    ) -> MirFunction {
        MirFunction {
            name: name.into(),
            params: params
                .iter()
                .map(|(name, ty)| ((*name).into(), ty.clone()))
                .collect(),
            return_type: result,
            body,
            is_closure_fn: false,
            captures: vec![],
            has_tail_calls: false,
        }
    }

    fn signature(params: &[&str], result: &str) -> Ty {
        Ty::Fun(
            params
                .iter()
                .map(|name| Ty::Con(TyCon::new(*name)))
                .collect(),
            Box::new(Ty::Con(TyCon::new(result))),
        )
    }

    fn run(
        actual: &MirFunction,
        expected: &MirFunction,
        signature: &Ty,
        proof: &ProofTerm,
    ) -> Result<Verdict> {
        let registry = TypeRegistry::default();
        check_native(
            &mut ModelSession::new(&[], &[]),
            (actual, &registry),
            (expected, &registry),
            signature,
            proof,
        )
    }

    fn bin(op: BinOp, lhs: MirExpr, rhs: MirExpr, ty: MirType) -> MirExpr {
        MirExpr::BinOp {
            source_span: None,
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            ty,
        }
    }

    fn int(value: i64) -> MirExpr {
        MirExpr::IntLit(value, MirType::Int)
    }

    fn boolean(value: bool) -> MirExpr {
        MirExpr::BoolLit(value, MirType::Bool)
    }

    fn local(name: &str, ty: MirType) -> MirExpr {
        MirExpr::Var(name.into(), ty)
    }

    fn select(condition: MirExpr, yes: MirExpr, no: MirExpr, ty: MirType) -> MirExpr {
        MirExpr::If {
            source_span: None,
            cond: Box::new(condition),
            then_body: Box::new(yes),
            else_body: Box::new(no),
            ty,
        }
    }

    fn cases(name: &str, on_false: ProofTerm, on_true: ProofTerm) -> ProofTerm {
        ProofTerm::Cases {
            variable: name.into(),
            on_false: Box::new(on_false),
            on_true: Box::new(on_true),
        }
    }

    #[test]
    fn authored_refl_checks_exact_machine_integer_arithmetic() {
        let actual = function(
            "target",
            &[],
            MirType::Int,
            bin(BinOp::Add, int(i64::MAX), int(1), MirType::Int),
        );
        let mut expected = function(
            "target",
            &[],
            MirType::Int,
            MirExpr::UnaryOp {
                source_span: None,
                op: MirUnaryOp::Neg,
                operand: Box::new(int(i64::MIN)),
                ty: MirType::Int,
            },
        );
        let sig = signature(&[], "Int");
        assert_eq!(
            run(&actual, &expected, &sig, &ProofTerm::Refl),
            Ok(Verdict::Verified)
        );
        expected.body = int(i64::MAX);
        assert_eq!(
            run(&actual, &expected, &sig, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::ProofRejected
        );

        let actual = function(
            "signed",
            &[],
            MirType::Bool,
            bin(BinOp::Lt, int(i64::MIN), int(i64::MAX), MirType::Bool),
        );
        let expected = function("signed", &[], MirType::Bool, boolean(true));
        assert_eq!(
            run(
                &actual,
                &expected,
                &signature(&[], "Bool"),
                &ProofTerm::Refl
            ),
            Ok(Verdict::Verified)
        );
    }

    #[test]
    fn authored_cases_renumber_later_parameters_and_check_both_branches() {
        let params = [
            ("flag", MirType::Bool),
            ("unused", MirType::Int),
            ("other", MirType::Bool),
        ];
        let actual = function(
            "target",
            &params,
            MirType::Bool,
            bin(
                BinOp::And,
                local("flag", MirType::Bool),
                local("other", MirType::Bool),
                MirType::Bool,
            ),
        );
        // Proof names belong to the law, not implementation parameter names.
        let mut expected = function(
            "target",
            &[
                ("x", MirType::Bool),
                ("n", MirType::Int),
                ("y", MirType::Bool),
            ],
            MirType::Bool,
            select(
                local("y", MirType::Bool),
                local("x", MirType::Bool),
                boolean(false),
                MirType::Bool,
            ),
        );
        let sig = signature(&["Bool", "Int", "Bool"], "Bool");
        assert_eq!(
            run(&actual, &expected, &sig, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::ProofRejected
        );
        let proof = cases(
            "x",
            cases("y", ProofTerm::Refl, ProofTerm::Refl),
            cases("y", ProofTerm::Refl, ProofTerm::Refl),
        );
        assert_eq!(run(&actual, &expected, &sig, &proof), Ok(Verdict::Verified));
        for invalid in [
            cases("flag", ProofTerm::Refl, ProofTerm::Refl),
            cases("n", ProofTerm::Refl, ProofTerm::Refl),
            cases(
                "x",
                cases("x", ProofTerm::Refl, ProofTerm::Refl),
                ProofTerm::Refl,
            ),
            ProofTerm::Exact("x".into()),
        ] {
            assert_eq!(
                run(&actual, &expected, &sig, &invalid).unwrap_err().code,
                Code::ProofRejected
            );
        }
        expected.body = select(
            local("y", MirType::Bool),
            local("x", MirType::Bool),
            boolean(true),
            MirType::Bool,
        );
        assert_eq!(
            run(&actual, &expected, &sig, &proof).unwrap_err().code,
            Code::ProofRejected
        );
    }

    #[test]
    fn checked_helpers_and_lexical_lets_are_inlined_by_id() {
        let helper = function(
            "increment",
            &[("value", MirType::Int)],
            MirType::Int,
            bin(
                BinOp::Add,
                local("value", MirType::Int),
                int(1),
                MirType::Int,
            ),
        );
        let sig = signature(&["Int"], "Int");
        let actual = function(
            "target",
            &[("x", MirType::Int)],
            MirType::Int,
            MirExpr::Let {
                name: "tmp".into(),
                ty: MirType::Int,
                value: Box::new(MirExpr::Call {
                    source_span: None,
                    func: Box::new(local(
                        "increment",
                        MirType::FnPtr(vec![MirType::Int], Box::new(MirType::Int)),
                    )),
                    args: vec![local("x", MirType::Int)],
                    ty: MirType::Int,
                }),
                body: Box::new(MirExpr::Block(
                    vec![MirExpr::Unit, int(123), local("tmp", MirType::Int)],
                    MirType::Int,
                )),
            },
        );
        let expected = function(
            "target",
            &[("value", MirType::Int)],
            MirType::Int,
            helper.body.clone(),
        );
        let registry = TypeRegistry::default();
        let mut session = ModelSession::new(&[], &[]).with_callees(BTreeMap::from([(
            helper.name.as_str(),
            CheckedCallee {
                function: &helper,
                signature: &sig,
                registry: &registry,
                lowering: None,
            },
        )]));
        let admitted = session
            .translate(
                &actual,
                &registry,
                CheckedCallee {
                    function: &expected,
                    registry: &registry,
                    signature: &sig,
                    lowering: None,
                },
            )
            .unwrap();
        let result = check_with_evidence(
            session.definitions(),
            &admitted,
            &expected,
            &ProofTerm::Refl,
        )
        .unwrap();
        let inlined = Term::Binary(
            BinaryOp::Add,
            Box::new(Term::Var(0)),
            Box::new(Term::Int(1)),
        );
        assert_eq!(
            result,
            (
                Proposition::Forall(
                    ProofSort::Int,
                    Box::new(Proposition::Equal(inlined.clone(), inlined)),
                ),
                Evidence::ForallIntro(Box::new(Evidence::Refl)),
            )
        );
        assert_eq!(
            check_native(
                &mut session,
                (&actual, &registry),
                (&expected, &registry),
                &sig,
                &ProofTerm::Refl
            ),
            Ok(Verdict::Verified)
        );
        // Reusing a session with other definitions must still use the new roots.
        let mut changed = expected.clone();
        changed.body = int(0);
        let admitted = session
            .translate(
                &actual,
                &registry,
                CheckedCallee {
                    function: &changed,
                    registry: &registry,
                    signature: &sig,
                    lowering: None,
                },
            )
            .unwrap();
        assert_eq!(
            check_with_evidence(session.definitions(), &admitted, &changed, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::ProofRejected
        );
        assert_eq!(
            check_native(
                &mut session,
                (&actual, &registry),
                (&changed, &registry),
                &sig,
                &ProofTerm::Refl
            )
            .unwrap_err()
            .code,
            Code::ProofRejected
        );
    }

    fn typed_roots(body: model::Term) -> (Vec<Definition>, model::KernelModel, MirFunction) {
        let definition = |scope, body| Definition {
            native_symbol: "target".into(),
            signature: signature(&[], "Int"),
            scope,
            display_name: "irrelevant".into(),
            checked_source: None,
            rigid_parameters: vec![],
            recursive_aliases: vec![],
            rigid_kinds: vec![],
            params: vec![],
            result: ModelType::Int,
            body,
            decreasing_parameter: None,
        };
        (
            vec![
                definition(DefinitionScope::Project, body),
                definition(
                    DefinitionScope::StandaloneLaw,
                    model::Term::new(TermKind::Int(0), ModelType::Int),
                ),
            ],
            model::KernelModel {
                definitions: "not parsed".into(),
                parameter_types: vec![],
                actual: DefinitionId(0),
                expected: DefinitionId(1),
                parameter_models: vec![],
            },
            function("target", &[], MirType::Int, int(0)),
        )
    }

    #[test]
    fn invalid_and_unsupported_discarded_terms_fail_with_source_location() {
        let location = MirSourceSpan {
            file: MirSourceId(3),
            span: Span::new(10, 20),
        };
        for mut unsupported_term in [
            // A well-formed M1 list is outside the scalar proof admission profile.
            model::Term::new(
                TermKind::List(vec![]),
                ModelType::List(Box::new(ModelType::Int)),
            ),
            // Even when discarded, an invalid scalar operator must fail DAG validation.
            model::Term::new(
                TermKind::Unary(
                    MirUnaryOp::Not,
                    Box::new(model::Term::new(TermKind::Int(1), ModelType::Int)),
                ),
                ModelType::Bool,
            ),
        ] {
            unsupported_term.location = Some(location);
            let body = model::Term::new(
                TermKind::Block(vec![
                    unsupported_term,
                    model::Term::new(TermKind::Int(0), ModelType::Int),
                ]),
                ModelType::Int,
            );
            let (definitions, model, expected) = typed_roots(body);
            let err = check(&definitions, &model, &expected, &ProofTerm::Refl).unwrap_err();
            assert_eq!(err.code, Code::LawUnsupported);
            assert_eq!(err.location, Some(location));
        }
    }

    #[test]
    fn typed_identity_not_display_text_and_no_invalid_calls() {
        let body = model::Term::new(TermKind::Int(0), ModelType::Int);
        let (mut definitions, mut model, expected) = typed_roots(body);
        // Neither the definition display names nor the rendered artifact are
        // used to bind the requested roots.
        assert_eq!(
            check(&definitions, &model, &expected, &ProofTerm::Refl),
            Ok(Verdict::Verified)
        );
        model.actual = model.expected;
        assert_eq!(
            check(&definitions, &model, &expected, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::LawUnsupported
        );
        model.actual = DefinitionId(0);
        let call = |definition| {
            model::Term::new(
                TermKind::Call {
                    definition,
                    display: "irrelevant".into(),
                    arguments: vec![],
                },
                ModelType::Int,
            )
        };
        definitions[0].body = call(DefinitionId(0));
        assert_eq!(
            check(&definitions, &model, &expected, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::LawUnsupported
        );
        definitions[0].body = call(DefinitionId(1));
        assert_eq!(
            check(&definitions, &model, &expected, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::LawUnsupported
        );
        definitions[0].body = model::Term::new(TermKind::Int(0), ModelType::Int);
        definitions[1].body = call(DefinitionId(0));
        assert_eq!(
            check(&definitions, &model, &expected, &ProofTerm::Refl)
                .unwrap_err()
                .code,
            Code::LawUnsupported
        );
    }

    #[test]
    fn authored_scalar_proof_term_does_not_totalize_partial_division() {
        let model = Model {
            inputs: vec![],
            nodes: vec![
                Node::Int(1),
                Node::Int(0),
                Node::Division {
                    op: mesh_verify_core::scalar::DivisionOp::Quotient,
                    lhs: 0,
                    rhs: 1,
                },
            ],
            actual: 2,
            expected: 2,
        };
        let checked = model.validate().unwrap();
        assert_eq!(
            proof_term(&checked, 2, &mut Budget(MAX_STEPS), 0)
                .unwrap_err()
                .code,
            Code::LawUnsupported
        );
    }

    #[test]
    fn expansion_budget_is_charged_for_shared_dag_references() {
        // Linear DAG but exponential tree. Must stop before constructing the tree.
        let mut nodes = vec![Node::Int(1)];
        for id in 0..20 {
            nodes.push(Node::Binary {
                op: BinaryOp::Add,
                lhs: id,
                rhs: id,
            });
        }
        let model = Model {
            inputs: vec![],
            nodes,
            actual: 20,
            expected: 0,
        };
        let checked = model.validate().unwrap();
        assert_eq!(
            proof_term(&checked, model.actual, &mut Budget(MAX_STEPS), 0)
                .unwrap_err()
                .code,
            Code::SolverTimeout
        );
    }
}
