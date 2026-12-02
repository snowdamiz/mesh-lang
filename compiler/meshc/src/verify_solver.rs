//! Equivalence for the terminating scalar fragment of raw, typed Mesh MIR.

use mesh_codegen::mir::{
    BinOp, MirExpr, MirFunction, MirLiteral, MirMatchArm, MirModule, MirPattern, MirSourceSpan,
    MirType, UnaryOp as MirUnaryOp,
};
use mesh_diagnostics::Code;
use mesh_verify_core::replay::{
    BindingFrame, BindingRole, BindingSort, BindingTrace, MAX_ARTIFACT_BYTES,
    MAX_BINDING_FIELD_BYTES, MAX_BINDING_FRAMES, MAX_BINDING_PARAMETERS,
};
use mesh_verify_core::scalar::{BinaryOp, Model, Node, NodeId, Sort, UnaryOp, MAX_INPUTS};
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap, HashSet};

#[path = "verify_solver_reference.rs"]
mod reference;

const MAX_EXPRESSIONS: usize = 20_000;
const MAX_DEPTH: usize = 96;

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Verdict {
    Verified,
    Falsified {
        inputs: BTreeMap<String, Json>,
        expected: Json,
        actual: Json,
    },
    Unverified {
        reason: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EncodingError {
    pub(crate) code: Code,
    pub(crate) reason: String,
    pub(crate) location: Option<MirSourceSpan>,
}

impl EncodingError {
    pub(crate) fn new(code: Code, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
            location: None,
        }
    }
    fn context(mut self, context: &str) -> Self {
        self.reason = format!("{context}: {}", self.reason);
        self
    }

    fn at(mut self, source: Option<MirSourceSpan>) -> Self {
        self.location = self.location.or(source);
        self
    }
}

impl std::fmt::Display for EncodingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl From<String> for EncodingError {
    fn from(reason: String) -> Self {
        Self::new(Code::LawUnsupported, reason)
    }
}

impl From<&str> for EncodingError {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

impl From<mesh_diagnostics::Diagnostic> for EncodingError {
    fn from(error: mesh_diagnostics::Diagnostic) -> Self {
        crate::diagnostic_reason(&error).into()
    }
}

pub(crate) fn check(
    program: &[MirModule],
    target: &MirFunction,
    expected: &MirFunction,
) -> Result<Verdict, EncodingError> {
    let (model, names) = extract(program, target, expected)?;
    check_reference_model(&model, &names)
}

/// Decide an already extracted obligation with the pinned reference engine.
/// Native verification never falls back to this adapter after rejection.
pub(crate) fn check_reference_model(
    model: &Model,
    names: &[String],
) -> Result<Verdict, EncodingError> {
    reference::check(model, names)
}

fn scalar_sort(ty: &MirType) -> Result<Sort, String> {
    match ty {
        MirType::Int => Ok(Sort::Int),
        MirType::Bool => Ok(Sort::Bool),
        _ => Err(format!("unsupported scalar type {ty}")),
    }
}

#[derive(Clone, Copy)]
struct Term {
    sort: Sort,
    id: NodeId,
}

#[derive(Clone)]
enum Value {
    Scalar(Term),
    Unit,
}

impl Value {
    fn scalar(self) -> Result<Term, String> {
        match self {
            Self::Scalar(term) => Ok(term),
            Self::Unit => Err("expected an Int or Bool expression, got Unit".into()),
        }
    }

    fn require(&self, ty: &MirType) -> Result<(), String> {
        match (self, ty) {
            (Self::Scalar(term), _) if scalar_sort(ty)? == term.sort => Ok(()),
            (Self::Unit, MirType::Unit) => Ok(()),
            _ => Err(format!(
                "MIR expression does not have its declared type {ty}"
            )),
        }
    }
}

type Locals<'a> = Vec<(&'a str, Value)>;

/// A continuation value is meaningful only on paths that reach the next
/// expression; a returned value is meaningful only on paths that exit this
/// function. In Mixed, on_return partitions those paths. No dummy scalar
/// is needed for a path on which a payload does not exist.
enum Flow {
    Continue(Value),
    Return(Value),
    Mixed {
        on_return: Term,
        returned: Value,
        continued: Value,
    },
}

impl Flow {
    fn require_continuation(&self, ty: &MirType) -> Result<(), String> {
        match self {
            Self::Continue(value)
            | Self::Mixed {
                continued: value, ..
            } => value.require(ty),
            Self::Return(_)
                if matches!(
                    ty,
                    MirType::Int | MirType::Bool | MirType::Unit | MirType::Never
                ) =>
            {
                Ok(())
            }
            Self::Return(_) => Err(format!("unsupported control-flow result type {ty}")),
        }
    }

    fn parts(self) -> (Option<Value>, Option<Value>) {
        match self {
            Self::Continue(value) => (None, Some(value)),
            Self::Return(value) => (Some(value), None),
            Self::Mixed {
                returned,
                continued,
                ..
            } => (Some(returned), Some(continued)),
        }
    }
}

/// Extract the exact admitted scalar obligation. Names are diagnostic metadata,
/// in parameter order; binding and evaluation use node identities and input positions.
pub(crate) fn extract(
    program: &[MirModule],
    target: &MirFunction,
    expected: &MirFunction,
) -> Result<(Model, Vec<String>), EncodingError> {
    extract_internal(program, target, expected, false).map(|(model, names, _)| (model, names))
}

/// Extract the scalar obligation together with the ordered, resolved call
/// bindings erased by the scalar DAG. The sidecar root has an isolated
/// namespace: the checked caller selects its unique, unqualified MIR body.
pub(crate) fn extract_bound(
    program: &[MirModule],
    target: &MirFunction,
    expected: &MirFunction,
) -> Result<(Model, Vec<String>, BindingTrace), EncodingError> {
    let (model, names, trace) = extract_internal(program, target, expected, true)?;
    let trace = trace.expect("binding recording enabled");
    trace.validate(&model).map_err(|error| {
        EncodingError::new(
            Code::LawUnsupported,
            format!("invalid scalar bindings: {error}"),
        )
    })?;
    Ok((model, names, trace))
}

fn extract_internal(
    program: &[MirModule],
    target: &MirFunction,
    expected: &MirFunction,
    record_bindings: bool,
) -> Result<(Model, Vec<String>, Option<BindingTrace>), EncodingError> {
    if target.return_type != expected.return_type {
        return Err("law and implementation result types differ".into());
    }
    scalar_sort(&target.return_type)?;
    if !target
        .params
        .iter()
        .map(|(_, ty)| ty)
        .eq(expected.params.iter().map(|(_, ty)| ty))
    {
        return Err("law and implementation parameter types differ".into());
    }

    let mut encoder = Encoder::new(program, record_bindings);
    if !std::ptr::eq(encoder.resolve(&target.name)?, target) {
        return Err(format!(
            "implementation symbol {} is not its selected declaration",
            target.name
        )
        .into());
    }

    let mut inputs = Vec::new();
    let mut parameter_names = Vec::new();
    let mut arguments = Vec::new();
    let mut names = HashSet::new();
    for (index, (name, ty)) in expected.params.iter().enumerate() {
        if !names.insert(name) {
            return Err(format!("duplicate law parameter {name}").into());
        }
        let sort = scalar_sort(ty)?;
        if index >= MAX_INPUTS {
            return Err("scalar input budget exhausted".into());
        }
        let term = encoder.emit(
            sort,
            Node::Input {
                index: index as u32,
            },
        );
        arguments.push(Value::Scalar(term));
        inputs.push(sort);
        parameter_names.push(name.clone());
    }

    let actual = encoder
        .function(target, &arguments, 0, BindingRole::Actual)
        .map_err(|error| error.context("implementation"))?
        .scalar()?;
    encoder.functions.clear();
    let expected = encoder
        .function(expected, &arguments, 0, BindingRole::Expected)
        .map_err(|error| error.context("expected expression"))?
        .scalar()?;
    let model = Model {
        inputs,
        nodes: encoder.nodes,
        actual: actual.id,
        expected: expected.id,
    };
    model.validate().map_err(|error| {
        EncodingError::new(
            Code::LawUnsupported,
            format!("invalid scalar model: {error}"),
        )
    })?;
    let trace = encoder.bindings.map(|recorder| BindingTrace {
        frames: recorder.frames,
    });
    Ok((model, parameter_names, trace))
}

impl Value {
    fn binding_sort(&self) -> BindingSort {
        match self {
            Self::Scalar(term) => term.sort.into(),
            Self::Unit => BindingSort::Unit,
        }
    }

    fn node(&self) -> Option<NodeId> {
        match self {
            Self::Scalar(term) => Some(term.id),
            Self::Unit => None,
        }
    }
}

struct BindingRecorder<'a> {
    sources: HashMap<*const MirFunction, &'a str>,
    has_source_locations: bool,
    frames: Vec<BindingFrame>,
    active: Vec<u32>,
    name_bytes: usize,
}

impl<'a> BindingRecorder<'a> {
    fn new(program: &'a [MirModule]) -> Self {
        let mut sources = HashMap::new();
        for module in program {
            for function in &module.functions {
                // Use the symbol record in the exact function's owning module,
                // never the first matching display name in the whole project.
                if let Some(symbol) = module.symbols.get(&function.name) {
                    sources.insert(function as *const MirFunction, symbol.source_name.as_str());
                }
            }
        }
        Self {
            sources,
            has_source_locations: program
                .iter()
                .flat_map(|module| module.symbols.values())
                .any(|symbol| symbol.definition.is_some()),
            frames: Vec::new(),
            active: Vec::new(),
            name_bytes: 0,
        }
    }

    fn enter(
        &mut self,
        function: &MirFunction,
        arguments: &[Value],
        start: u32,
        role: BindingRole,
    ) -> Result<u32, EncodingError> {
        let name = function.name.as_str();
        let source_name = match self.sources.get(&(function as *const MirFunction)).copied() {
            Some(source) => source,
            // Expected is lowered separately with an empty module name.
            // Its unique selected MIR symbol is its source name. In raw
            // test fixtures source records can also be absent; the exact
            // symbol has already been checked for uniqueness.
            None if role == BindingRole::Expected || !self.has_source_locations => name,
            None => return Err(format!("missing MIR source binding for {name}").into()),
        };
        if self.frames.len() == MAX_BINDING_FRAMES
            || arguments.len() > MAX_BINDING_PARAMETERS
            || name.len() > MAX_BINDING_FIELD_BYTES
            || source_name.len() > MAX_BINDING_FIELD_BYTES
        {
            return Err("scalar binding budget exhausted".into());
        }
        // Bound allocations during extraction too, before cloning strings.
        // The core trace validator applies the stricter canonical name and
        // aggregate parameter limits to the resulting trace.
        self.name_bytes += name.len() + source_name.len();
        if self.name_bytes > MAX_ARTIFACT_BYTES {
            return Err("scalar binding budget exhausted".into());
        }
        let id = self.frames.len() as u32;
        self.frames.push(BindingFrame {
            role,
            parent: self.active.last().copied(),
            symbol: name.into(),
            source_name: source_name.into(),
            parameters: arguments.iter().map(Value::binding_sort).collect(),
            // Filled after the existing return-type check succeeds.
            result: BindingSort::Unit,
            arguments: arguments.iter().map(Value::node).collect(),
            result_node: None,
            start,
            end: start,
        });
        self.active.push(id);
        Ok(id)
    }

    fn exit(&mut self, id: u32, end: u32, result: &Result<Value, EncodingError>) {
        let active = self.active.pop();
        debug_assert_eq!(active, Some(id));
        let frame = &mut self.frames[id as usize];
        frame.end = end;
        if let Ok(value) = result {
            frame.result = value.binding_sort();
            frame.result_node = value.node();
        }
    }
}

struct Encoder<'a> {
    functions: HashMap<&'a str, Option<&'a MirFunction>>,
    active: Vec<&'a str>,
    remaining: usize,
    nodes: Vec<Node>,
    bindings: Option<BindingRecorder<'a>>,
}

impl<'a> Encoder<'a> {
    fn new(program: &'a [MirModule], record_bindings: bool) -> Self {
        let mut functions = HashMap::new();
        for module in program {
            for function in &module.functions {
                functions
                    .entry(function.name.as_str())
                    .and_modify(|declaration| *declaration = None)
                    .or_insert(Some(function));
            }
        }
        // A native declaration collision makes the proof target ambiguous.
        for native in program.iter().flat_map(|module| &module.native_functions) {
            for name in [&native.name, &native.symbol] {
                if let Some(declaration) = functions.get_mut(name.as_str()) {
                    *declaration = None;
                }
            }
        }
        Self {
            functions,
            active: Vec::new(),
            remaining: MAX_EXPRESSIONS,
            nodes: Vec::new(),
            bindings: record_bindings.then(|| BindingRecorder::new(program)),
        }
    }

    fn resolve(&self, name: &str) -> Result<&'a MirFunction, String> {
        // Codegen recognizes runtime and builtin symbols before looking up user calls.
        if name.starts_with("mesh_") || name.starts_with("__mesh_") {
            return Err(format!(
                "unsupported call or target {name} (runtime or builtin symbol)"
            ));
        }
        match self.functions.get(name) {
            Some(Some(function)) => Ok(function),
            Some(None) => Err(format!("ambiguous MIR function symbol {name}")),
            None => Err(format!(
                "unsupported call or target {name} (no inspectable Mesh body)"
            )),
        }
    }

    fn function(
        &mut self,
        function: &'a MirFunction,
        arguments: &[Value],
        depth: usize,
        role: BindingRole,
    ) -> Result<Value, EncodingError> {
        let name = function.name.as_str();
        if self.active.contains(&name) {
            return Err(format!("unsupported recursion in {name}").into());
        }
        if function.is_closure_fn || !function.captures.is_empty() {
            return Err(format!("unsupported closure function {name}").into());
        }
        if arguments.len() != function.params.len() {
            return Err(format!("MIR argument count differs for {name}").into());
        }

        let mut locals = Vec::new();
        for ((parameter, ty), argument) in function.params.iter().zip(arguments) {
            argument.require(ty)?;
            locals.push((parameter.as_str(), argument.clone()));
        }

        let frame = self
            .bindings
            .as_mut()
            .map(|recorder| recorder.enter(function, arguments, self.nodes.len() as u32, role))
            .transpose()?;
        self.active.push(name);
        let result = self
            .flow(
                &function.body,
                &mut locals,
                depth,
                Some(&function.return_type),
            )
            .and_then(|flow| {
                let value = match flow {
                    Flow::Continue(value) | Flow::Return(value) => value,
                    Flow::Mixed {
                        on_return,
                        returned,
                        continued,
                    } => self.select(&on_return, returned, continued)?,
                };
                value.require(&function.return_type)?;
                Ok(value)
            });
        self.active.pop();
        if let (Some(recorder), Some(frame)) = (&mut self.bindings, frame) {
            recorder.exit(frame, self.nodes.len() as u32, &result);
        }
        result.map_err(|error| error.context(&format!("in {name}")))
    }

    fn emit(&mut self, sort: Sort, node: Node) -> Term {
        // The input and expression budgets bound the number of emitted nodes.
        let id = NodeId::try_from(self.nodes.len()).expect("scalar node index overflow");
        self.nodes.push(node);
        Term { sort, id }
    }

    fn expression(
        &mut self,
        expr: &'a MirExpr,
        locals: &mut Locals<'a>,
        depth: usize,
    ) -> Result<Value, EncodingError> {
        // Only statement/control-flow positions receive the enclosing
        // return type. A return in a value position (operand, initializer,
        // argument, guard, scrutinee or return operand) is not admitted.
        match self.flow(expr, locals, depth, None)? {
            Flow::Continue(value) => Ok(value),
            _ => {
                Err(EncodingError::from("unsupported return in value position")
                    .at(expr.source_span()))
            }
        }
    }

    fn flow(
        &mut self,
        expr: &'a MirExpr,
        locals: &mut Locals<'a>,
        depth: usize,
        return_type: Option<&MirType>,
    ) -> Result<Flow, EncodingError> {
        self.encode_expression(expr, locals, depth, return_type)
            .map_err(|error| error.at(expr.source_span()))
    }

    fn encode_expression(
        &mut self,
        expr: &'a MirExpr,
        locals: &mut Locals<'a>,
        depth: usize,
        return_type: Option<&MirType>,
    ) -> Result<Flow, EncodingError> {
        if depth >= MAX_DEPTH || self.remaining == 0 {
            return Err("MIR encoding budget exhausted".into());
        }
        self.remaining -= 1;
        let next = depth + 1;
        let flow = match expr {
            MirExpr::IntLit(value, _) => {
                Flow::Continue(Value::Scalar(self.emit(Sort::Int, Node::Int(*value))))
            }
            MirExpr::BoolLit(value, _) => {
                Flow::Continue(Value::Scalar(self.emit(Sort::Bool, Node::Bool(*value))))
            }
            MirExpr::Unit => Flow::Continue(Value::Unit),
            MirExpr::Var(name, _) => Flow::Continue(
                locals
                    .iter()
                    .rev()
                    .find(|(local, _)| *local == name)
                    .map(|(_, value)| value.clone())
                    .ok_or_else(|| format!("unsupported non-local value {name}"))?,
            ),
            MirExpr::BinOp { op, lhs, rhs, .. } => {
                let left = self.expression(lhs, locals, next)?;
                let right = self.expression(rhs, locals, next)?;
                left.require(lhs.ty())?;
                right.require(rhs.ty())?;
                let lhs = left.scalar()?;
                let rhs = right.scalar()?;
                Flow::Continue(Value::Scalar(self.binary(*op, &lhs, &rhs)?))
            }
            MirExpr::UnaryOp { op, operand, .. } => {
                let operand = self.expression(operand, locals, next)?.scalar()?;
                let operator = match (op, operand.sort) {
                    (MirUnaryOp::Neg, Sort::Int) => UnaryOp::Neg,
                    (MirUnaryOp::Not, Sort::Bool) => UnaryOp::Not,
                    _ => return Err(format!("unsupported unary operator {op:?}").into()),
                };
                Flow::Continue(Value::Scalar(self.emit(
                    operand.sort,
                    Node::Unary {
                        op: operator,
                        arg: operand.id,
                    },
                )))
            }
            MirExpr::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                let cond = self.expression(cond, locals, next)?.scalar()?;
                let yes = self.flow(then_body, locals, next, return_type)?;
                let no = self.flow(else_body, locals, next, return_type)?;
                self.select_flow(&cond, yes, no)?
            }
            MirExpr::Let {
                name,
                ty,
                value,
                body,
            } => {
                let value = self.expression(value, locals, next)?;
                value.require(ty)?;
                locals.push((name, value));
                let result = self.flow(body, locals, next, return_type);
                locals.pop();
                result?
            }
            MirExpr::Block(expressions, ty) => {
                let mut last = Flow::Continue(Value::Unit);
                for (index, expression) in expressions.iter().enumerate() {
                    // Encode even a statically unreachable successor. The
                    // scalar DAG has no effects or partial computations;
                    // refusal of these is not contingent on reachability.
                    let successor = self.flow(expression, locals, next, return_type)?;
                    if index + 1 == expressions.len() {
                        successor.require_continuation(ty)?;
                    }
                    last = match last {
                        Flow::Continue(_) => successor,
                        returned @ Flow::Return(_) => returned,
                        Flow::Mixed {
                            on_return,
                            returned,
                            ..
                        } => self.select_flow(&on_return, Flow::Return(returned), successor)?,
                    };
                }
                last
            }
            MirExpr::Match {
                scrutinee,
                arms,
                ty,
                ..
            } => {
                let value = self.expression(scrutinee, locals, next)?;
                value.require(scrutinee.ty())?;
                self.match_arms(&value.scalar()?, arms, ty, locals, next, return_type)?
            }
            MirExpr::Call { func, args, .. } => {
                let MirExpr::Var(name, _) = func.as_ref() else {
                    return Err("unsupported indirect call".into());
                };
                if locals.iter().any(|(local, _)| *local == name) {
                    return Err(format!("unsupported indirect call through {name}").into());
                }
                let callee = self.resolve(name)?;
                let arguments = args
                    .iter()
                    .map(|argument| self.expression(argument, locals, next))
                    .collect::<Result<Vec<_>, _>>()?;
                Flow::Continue(self.function(callee, &arguments, next, BindingRole::Helper)?)
            }
            MirExpr::TailCall { .. } => return Err("unsupported recursion".into()),
            MirExpr::Panic { .. } => return Err("unsupported panic".into()),
            MirExpr::Return(value, _) => {
                let return_type =
                    return_type.ok_or("unsupported explicit return in value position")?;
                let value = self.expression(value, locals, next)?;
                value.require(return_type)?;
                Flow::Return(value)
            }
            MirExpr::ClosureCall { .. } => return Err("unsupported closure call".into()),
            MirExpr::MakeClosure { .. } => return Err("unsupported closure value".into()),
            _ => return Err(format!("unsupported MIR expression with type {}", expr.ty()).into()),
        };
        // MirExpr::ty on a let is the binding's type, even when the
        // continuation has another type.
        if !matches!(expr, MirExpr::Let { .. }) {
            flow.require_continuation(expr.ty())?;
        }
        Ok(flow)
    }

    // Pointwise composition of a partitioned flow. Both branches have
    // already been visited and checked; selecting payloads is valid because
    // every scalar node is total, including nodes outside the selected path.
    // The first two cases are exactly the legacy return-free select and
    // the analogous all-return select.
    fn select_flow(&mut self, condition: &Term, yes: Flow, no: Flow) -> Result<Flow, String> {
        if condition.sort != Sort::Bool {
            return Err("expected a Bool condition".into());
        }
        match (yes, no) {
            (Flow::Continue(yes), Flow::Continue(no)) => {
                Ok(Flow::Continue(self.select(condition, yes, no)?))
            }
            (Flow::Return(yes), Flow::Return(no)) => {
                Ok(Flow::Return(self.select(condition, yes, no)?))
            }
            (Flow::Return(returned), Flow::Continue(continued)) => Ok(Flow::Mixed {
                on_return: *condition,
                returned,
                continued,
            }),
            (yes, no) => {
                let yes_returns = self.return_predicate(&yes);
                let no_returns = self.return_predicate(&no);
                let on_return = self
                    .select(
                        condition,
                        Value::Scalar(yes_returns),
                        Value::Scalar(no_returns),
                    )?
                    .scalar()?;
                let (yes_returned, yes_continued) = yes.parts();
                let (no_returned, no_continued) = no.parts();
                let returned = self.select_payload(condition, yes_returned, no_returned)?;
                let continued = self.select_payload(condition, yes_continued, no_continued)?;
                Ok(Flow::Mixed {
                    on_return,
                    returned,
                    continued,
                })
            }
        }
    }

    fn return_predicate(&mut self, flow: &Flow) -> Term {
        match flow {
            Flow::Continue(_) => self.emit(Sort::Bool, Node::Bool(false)),
            Flow::Return(_) => self.emit(Sort::Bool, Node::Bool(true)),
            Flow::Mixed { on_return, .. } => *on_return,
        }
    }

    fn select_payload(
        &mut self,
        condition: &Term,
        yes: Option<Value>,
        no: Option<Value>,
    ) -> Result<Value, String> {
        match (yes, no) {
            (Some(yes), Some(no)) => self.select(condition, yes, no),
            (Some(value), None) | (None, Some(value)) => Ok(value),
            (None, None) => Err("missing control-flow payload".into()),
        }
    }

    fn binary(&mut self, op: BinOp, lhs: &Term, rhs: &Term) -> Result<Term, String> {
        if matches!(op, BinOp::Div | BinOp::Mod) {
            return Err("unsupported integer division or remainder".into());
        }
        if lhs.sort != rhs.sort {
            return Err(format!("different MIR operand types for {op:?}"));
        }
        // Bool orders false before true. Normalize ordering into the existing
        // logical DAG operations, rather than using the signed Int operators.
        let bool_order = match (op, lhs.sort) {
            (BinOp::Lt, Sort::Bool) => Some((lhs, rhs, BinaryOp::And)),
            (BinOp::Gt, Sort::Bool) => Some((rhs, lhs, BinaryOp::And)),
            (BinOp::LtEq, Sort::Bool) => Some((lhs, rhs, BinaryOp::Or)),
            (BinOp::GtEq, Sort::Bool) => Some((rhs, lhs, BinaryOp::Or)),
            _ => None,
        };
        if let Some((negated, other, operator)) = bool_order {
            let not = self.emit(
                Sort::Bool,
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: negated.id,
                },
            );
            return Ok(self.emit(
                Sort::Bool,
                Node::Binary {
                    op: operator,
                    lhs: not.id,
                    rhs: other.id,
                },
            ));
        }
        let (operator, result) = match (op, lhs.sort) {
            (BinOp::Eq, _) => (BinaryOp::Eq, Sort::Bool),
            (BinOp::NotEq, _) => (BinaryOp::NotEq, Sort::Bool),
            (BinOp::And, Sort::Bool) => (BinaryOp::And, Sort::Bool),
            (BinOp::Or, Sort::Bool) => (BinaryOp::Or, Sort::Bool),
            (BinOp::Add, Sort::Int) => (BinaryOp::Add, Sort::Int),
            (BinOp::Sub, Sort::Int) => (BinaryOp::Sub, Sort::Int),
            (BinOp::Mul, Sort::Int) => (BinaryOp::Mul, Sort::Int),
            (BinOp::Lt, Sort::Int) => (BinaryOp::Lt, Sort::Bool),
            (BinOp::Gt, Sort::Int) => (BinaryOp::Gt, Sort::Bool),
            (BinOp::LtEq, Sort::Int) => (BinaryOp::LtEq, Sort::Bool),
            (BinOp::GtEq, Sort::Int) => (BinaryOp::GtEq, Sort::Bool),
            _ => return Err(format!("unsupported operator {op:?} for {:?}", lhs.sort)),
        };
        Ok(self.emit(
            result,
            Node::Binary {
                op: operator,
                lhs: lhs.id,
                rhs: rhs.id,
            },
        ))
    }

    fn select(&mut self, condition: &Term, yes: Value, no: Value) -> Result<Value, String> {
        if condition.sort != Sort::Bool {
            return Err("expected a Bool condition".into());
        }
        match (yes, no) {
            (Value::Unit, Value::Unit) => Ok(Value::Unit),
            (Value::Scalar(yes), Value::Scalar(no)) if yes.sort == no.sort => {
                Ok(Value::Scalar(self.emit(
                    yes.sort,
                    Node::Select {
                        condition: condition.id,
                        yes: yes.id,
                        no: no.id,
                    },
                )))
            }
            _ => Err("MIR branch result types differ".into()),
        }
    }

    fn match_arms(
        &mut self,
        scrutinee: &Term,
        arms: &'a [MirMatchArm],
        result_type: &MirType,
        locals: &mut Locals<'a>,
        depth: usize,
        return_type: Option<&MirType>,
    ) -> Result<Flow, EncodingError> {
        let mut encoded = Vec::new();
        let mut fallback = None;
        let mut bool_covered = [false; 2];
        for arm in arms {
            let locals_before = locals.len();
            let mut condition = match &arm.pattern {
                MirPattern::Wildcard => None,
                MirPattern::Var(name, ty) if scalar_sort(ty)? == scrutinee.sort => {
                    locals.push((name, Value::Scalar(*scrutinee)));
                    None
                }
                MirPattern::Literal(MirLiteral::Int(value)) => {
                    let literal = self.emit(Sort::Int, Node::Int(*value));
                    Some(self.binary(BinOp::Eq, scrutinee, &literal)?)
                }
                MirPattern::Literal(MirLiteral::Bool(value)) => {
                    let literal = self.emit(Sort::Bool, Node::Bool(*value));
                    Some(self.binary(BinOp::Eq, scrutinee, &literal)?)
                }
                _ => return Err("unsupported case pattern".into()),
            };
            if let Some(guard) = &arm.guard {
                let guard = self.expression(guard, locals, depth)?.scalar()?;
                if guard.sort != Sort::Bool {
                    return Err("expected a Bool case guard".into());
                }
                condition = Some(match condition {
                    Some(pattern) => self.binary(BinOp::And, &pattern, &guard)?,
                    None => guard,
                });
            } else if let MirPattern::Literal(MirLiteral::Bool(value)) = &arm.pattern {
                bool_covered[usize::from(*value)] = true;
                if bool_covered == [true; 2] {
                    // Earlier arms cover the other Bool; if none matched,
                    // this unguarded arm must match.
                    condition = None;
                }
            }
            // Visit and type-check all bodies and guards, even after coverage.
            // The DAG may evaluate unused nodes, so they too must be total.
            let value = self.flow(&arm.body, locals, depth, return_type)?;
            value.require_continuation(result_type)?;
            locals.truncate(locals_before);
            if fallback.is_none() {
                match condition {
                    Some(condition) => encoded.push((condition, value)),
                    None => fallback = Some(value),
                }
            }
        }

        let mut result = fallback.ok_or("unsupported non-exhaustive case")?;
        for (condition, value) in encoded.into_iter().rev() {
            result = self.select_flow(&condition, value, result)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_process;
    use mesh_verify_core::scalar::Value as ScalarValue;
    use reference::{parse_scalar, parse_witness, solver_timeout, Query, Solver};

    const POLICY: &str = r#"
fn eligible(code :: Int) -> Bool do
  code == 429 || code == 503
end

fn retry(code :: Int, budget :: Int) -> Bool do
  let allowed = eligible(code)
  if allowed do
    budget > 0
  else
    false
  end
end
"#;

    const LAW: &str = r#"
fn decision(status :: Int, left :: Int) -> Bool do
  case status do
    429 -> left > 0
    503 -> left > 0
    _ -> false
  end
end
"#;

    fn lower(source: &str, module: &str) -> MirModule {
        let parse = mesh_parser::parse(source);
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        let checked = mesh_typeck::check(&parse);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        mesh_codegen::lower_module_to_mir_raw(
            &parse,
            &checked,
            module,
            &Default::default(),
            &Default::default(),
            &[],
        )
        .unwrap()
    }

    fn function<'a>(module: &'a MirModule, name: &str) -> &'a MirFunction {
        module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap()
    }

    fn extract_policy(program: &[MirModule], expected: &MirModule) -> (Model, Vec<String>) {
        extract(
            program,
            function(&program[0], "Policy__retry"),
            function(expected, "decision"),
        )
        .unwrap()
    }

    fn query(program: &[MirModule], expected: &MirModule) -> Query {
        let (model, names) = extract_policy(program, expected);
        Query::render(&model, &names).unwrap()
    }

    fn bound_policy(
        program: &[MirModule],
        expected: &MirModule,
    ) -> (Model, Vec<String>, BindingTrace) {
        extract_bound(
            program,
            function(&program[0], "Policy__retry"),
            function(expected, "decision"),
        )
        .unwrap()
    }

    #[test]
    fn explicit_return_paths_preserve_lexical_bindings_and_guard_priority() {
        let program = [lower(
            include_str!("../tests/fixtures/laws/returns/continuation.mpl"),
            "Continuation",
        )];
        let law_source = include_str!("../tests/fixtures/laws/returns/continuation.law");
        let law = lower(
            &law_source[law_source.find("law choose").unwrap()..].replacen("law ", "fn ", 1),
            "",
        );
        let actual = program[0]
            .functions
            .iter()
            .find(|function| function.return_type == MirType::Int && function.params.len() == 3)
            .unwrap();
        let expected = function(&law, "choose");
        let (model, names, trace) = extract_bound(&program, actual, expected).unwrap();
        assert_eq!(
            extract(&program, actual, expected).unwrap(),
            (model.clone(), names)
        );
        assert_eq!(
            trace
                .frames
                .iter()
                .filter(|frame| frame.role == BindingRole::Helper)
                .count(),
            3
        );
        for x in [i64::MIN, -5, 0, 5, i64::MAX] {
            for a in [false, true] {
                for b in [false, true] {
                    let expected = ScalarValue::Int(if b {
                        if a {
                            x.wrapping_add(12)
                        } else {
                            x
                        }
                    } else if x == 0 {
                        if a {
                            20
                        } else {
                            30
                        }
                    } else if x > 0 && !a {
                        x.wrapping_add(40)
                    } else {
                        x.wrapping_add(100)
                    });
                    assert_eq!(
                        model
                            .evaluate(&[
                                ScalarValue::Int(x),
                                ScalarValue::Bool(a),
                                ScalarValue::Bool(b)
                            ])
                            .unwrap(),
                        (expected, expected),
                        "{x} {a} {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn explicit_returns_in_raw_mir_refuse_invalid_types_value_positions_and_discarded_nodes() {
        let law = lower("fn decision(x :: Int) -> Int do 1 end", "");
        let int = |n| MirExpr::IntLit(n, MirType::Int);
        let ret = |value| MirExpr::Return(Box::new(value), None);
        let partial = |op| MirExpr::BinOp {
            source_span: None,
            op,
            lhs: Box::new(int(1)),
            rhs: Box::new(MirExpr::Var("x".into(), MirType::Int)),
            ty: MirType::Int,
        };
        let effect = || MirExpr::Panic {
            message: "discarded".into(),
            file: "policy.mpl".into(),
            source_span: None,
        };
        let mut program = [lower("fn retry(x :: Int) -> Int do 1 end", "Policy")];
        for (body, reason) in [
            (ret(MirExpr::BoolLit(true, MirType::Bool)), "declared type"),
            (ret(ret(int(1))), "value position"),
            (
                MirExpr::If {
                    source_span: None,
                    cond: Box::new(ret(int(1))),
                    then_body: Box::new(int(1)),
                    else_body: Box::new(int(2)),
                    ty: MirType::Int,
                },
                "value position",
            ),
            (
                MirExpr::Let {
                    name: "bad".into(),
                    ty: MirType::Int,
                    value: Box::new(ret(int(1))),
                    body: Box::new(int(1)),
                },
                "value position",
            ),
            (
                MirExpr::Block(vec![partial(BinOp::Div), ret(int(1))], MirType::Never),
                "division",
            ),
            (
                MirExpr::Block(vec![ret(int(1)), partial(BinOp::Mod)], MirType::Int),
                "remainder",
            ),
            (
                MirExpr::Block(vec![effect(), ret(int(1))], MirType::Never),
                "panic",
            ),
            (
                MirExpr::Block(vec![ret(int(1)), effect()], MirType::Never),
                "panic",
            ),
            (
                MirExpr::Match {
                    source_span: None,
                    scrutinee: Box::new(MirExpr::Var("x".into(), MirType::Int)),
                    arms: vec![
                        MirMatchArm {
                            pattern: MirPattern::Wildcard,
                            guard: None,
                            body: ret(int(1)),
                        },
                        MirMatchArm {
                            pattern: MirPattern::Wildcard,
                            guard: None,
                            body: partial(BinOp::Div),
                        },
                    ],
                    ty: MirType::Int,
                },
                "division",
            ),
            (
                MirExpr::Match {
                    source_span: None,
                    scrutinee: Box::new(MirExpr::Var("x".into(), MirType::Int)),
                    arms: vec![
                        MirMatchArm {
                            pattern: MirPattern::Wildcard,
                            guard: Some(ret(int(1))),
                            body: int(1),
                        },
                        MirMatchArm {
                            pattern: MirPattern::Wildcard,
                            guard: None,
                            body: ret(int(1)),
                        },
                    ],
                    ty: MirType::Int,
                },
                "value position",
            ),
            (
                MirExpr::If {
                    source_span: None,
                    cond: Box::new(MirExpr::BoolLit(true, MirType::Bool)),
                    then_body: Box::new(ret(int(1))),
                    else_body: Box::new(MirExpr::Unit),
                    ty: MirType::Int,
                },
                "declared type",
            ),
        ] {
            program[0]
                .functions
                .iter_mut()
                .find(|fun| fun.name == "Policy__retry")
                .unwrap()
                .body = body;
            let error = extract_bound(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision"),
            )
            .unwrap_err();
            assert_eq!(error.code, Code::LawUnsupported);
            assert!(error.reason.contains(reason), "{error}");
        }
    }

    #[test]
    fn all_return_branches_produce_the_function_result() {
        let law = lower(
            "fn decision(x :: Int) -> Int do if x > 0 do 1 else 2 end end",
            "",
        );
        let program = [lower(
            "fn retry(x :: Int) -> Int do if x > 0 do return 1 else return 2 end end",
            "Policy",
        )];
        let (model, _, _) = bound_policy(&program, &law);
        for x in [-1, 0, 1] {
            let value = ScalarValue::Int(if x > 0 { 1 } else { 2 });
            assert_eq!(
                model.evaluate(&[ScalarValue::Int(x)]).unwrap(),
                (value, value)
            );
        }
    }

    #[test]
    fn scalar_binding_distinguishes_helpers_erased_by_the_same_model() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let (model, names, trace) = bound_policy(&program, &law);
        assert_eq!(
            extract_policy(&program, &law),
            (model.clone(), names.clone())
        );

        let replacement = [lower(&POLICY.replace("eligible", "permitted"), "Policy")];
        let (same_model, same_names, changed_trace) = bound_policy(&replacement, &law);
        assert_eq!(model, same_model);
        assert_eq!(names, same_names);
        assert_ne!(trace, changed_trace);

        // The return-free encoder at 749fab8e emits these exact nodes and ranges.
        assert_eq!(
            model.digest().unwrap(),
            "f2f0e8355208a520edb842e5b0f6699923cdfeb24f9724f60d94104803b67d94"
        );
        assert_eq!(trace.frames.len(), 3);
        assert_eq!(
            (
                trace.frames[0].start,
                trace.frames[0].end,
                trace.frames[0].result_node
            ),
            (2, 11, Some(10))
        );
        assert_eq!(
            (
                trace.frames[1].start,
                trace.frames[1].end,
                trace.frames[1].result_node
            ),
            (2, 7, Some(6))
        );
        assert_eq!(
            (
                trace.frames[2].start,
                trace.frames[2].end,
                trace.frames[2].result_node
            ),
            (11, 22, Some(21))
        );
        assert_eq!(trace.frames[0].role, BindingRole::Actual);
        assert_eq!(trace.frames[0].symbol, "Policy__retry");
        assert_eq!(trace.frames[0].source_name, "Policy.retry");
        assert_eq!(trace.frames[1].role, BindingRole::Helper);
        assert_eq!(trace.frames[1].symbol, "Policy__eligible");
        assert_eq!(trace.frames[1].source_name, "Policy.eligible");
        assert_eq!(changed_trace.frames[1].symbol, "Policy__permitted");
        assert_eq!(changed_trace.frames[1].source_name, "Policy.permitted");
        assert_eq!(trace.frames[2].role, BindingRole::Expected);
        assert_eq!(trace.frames[2].symbol, "decision");
        assert_eq!(trace.frames[2].source_name, "decision");
    }

    #[test]
    fn scalar_binding_distinguishes_import_owners_with_the_same_public_symbol() {
        fn program(owner: &str) -> [MirModule; 2] {
            let helper = mesh_parser::parse("pub fn plus(x :: Int) -> Int do x + 1 end");
            let typed = mesh_typeck::check(&helper);
            assert!(typed.errors.is_empty(), "{:?}", typed.errors);
            let exports = mesh_typeck::collect_exports(&helper, &typed);
            let mut imports = mesh_typeck::ImportContext::empty();
            imports.module_exports.insert(
                owner.into(),
                mesh_typeck::ModuleExports::new(owner.into(), &exports),
            );
            let policy = mesh_parser::parse(&format!(
                "from {owner} import plus\nfn retry(x :: Int) -> Int do plus(x) end"
            ));
            let policy_typed = mesh_typeck::check_with_imports(&policy, &imports);
            assert!(policy_typed.errors.is_empty(), "{:?}", policy_typed.errors);
            [
                mesh_codegen::lower_module_to_mir_raw(
                    &policy,
                    &policy_typed,
                    "Policy",
                    &Default::default(),
                    &Default::default(),
                    &[],
                )
                .unwrap(),
                mesh_codegen::lower_module_to_mir_raw(
                    &helper,
                    &typed,
                    owner,
                    &exports.functions.keys().cloned().collect(),
                    &Default::default(),
                    &[],
                )
                .unwrap(),
            ]
        }

        let law = lower("fn decision(x :: Int) -> Int do x + 1 end", "");
        let (model, _, before) = bound_policy(&program("First"), &law);
        let (same_model, _, after) = bound_policy(&program("Second"), &law);
        assert_eq!(model, same_model);
        assert_eq!(before.frames[1].symbol, after.frames[1].symbol);
        assert_eq!(before.frames[1].source_name, "First.plus");
        assert_eq!(after.frames[1].source_name, "Second.plus");
        assert_ne!(before, after);
    }

    #[test]
    fn scalar_binding_is_positional_under_root_and_helper_parameter_renaming() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let (model, names, trace) = bound_policy(&program, &law);
        let renamed = [lower(
            &POLICY
                .replace("code", "input")
                .replace("budget", "remaining"),
            "Policy",
        )];
        let renamed_law = lower(
            &LAW.replace("status", "signal").replace("left", "balance"),
            "",
        );
        let (renamed_model, renamed_names, renamed_trace) = bound_policy(&renamed, &renamed_law);
        assert_eq!(model, renamed_model);
        assert_ne!(names, renamed_names);
        assert_eq!(trace, renamed_trace);
    }

    #[test]
    fn scalar_binding_tracks_preorder_ranges_and_arguments_in_call_entry_order() {
        let policy = r#"
fn inner(x :: Int) -> Int do x + 1 end
fn outer(x :: Int) -> Int do inner(x) end
fn passthrough(x :: Int) -> Int do x end
fn retry(x :: Int) -> Int do passthrough(outer(x)) end
"#;
        let program = [lower(policy, "Policy")];
        let law = lower("fn decision(a :: Int) -> Int do a + 1 end", "");
        let (model, _, trace) = bound_policy(&program, &law);
        assert_eq!(trace.frames.len(), 5);

        let expected_frames = [
            (
                BindingRole::Actual,
                None,
                "Policy__retry",
                "Policy.retry",
                0,
                2,
                1,
                3,
            ),
            (
                BindingRole::Helper,
                Some(0),
                "Policy__outer",
                "Policy.outer",
                0,
                2,
                1,
                3,
            ),
            (
                BindingRole::Helper,
                Some(1),
                "Policy__inner",
                "Policy.inner",
                0,
                2,
                1,
                3,
            ),
            (
                BindingRole::Helper,
                Some(0),
                "Policy__passthrough",
                "Policy.passthrough",
                2,
                2,
                3,
                3,
            ),
            (
                BindingRole::Expected,
                None,
                "decision",
                "decision",
                0,
                4,
                3,
                5,
            ),
        ];
        for (frame, (role, parent, symbol, source_name, argument, result, start, end)) in
            trace.frames.iter().zip(expected_frames)
        {
            assert_eq!(frame.role, role);
            assert_eq!(frame.parent, parent);
            assert_eq!(frame.symbol, symbol);
            assert_eq!(frame.source_name, source_name);
            assert_eq!(frame.parameters, [BindingSort::Int]);
            assert_eq!(frame.result, BindingSort::Int);
            assert_eq!(frame.arguments, [Some(argument)]);
            assert_eq!(frame.result_node, Some(result));
            assert_eq!((frame.start, frame.end), (start, end));
        }
        assert_eq!(model.nodes.len(), 5);
        assert_eq!((model.actual, model.expected), (2, 4));

        // MIR declaration iteration and HashMap iteration are not call order.
        let mut reordered = program.clone();
        reordered[0].functions.reverse();
        assert_eq!(bound_policy(&reordered, &law), bound_policy(&program, &law));
    }

    #[test]
    fn scalar_binding_records_unit_arguments_and_results_without_nodes() {
        let mut program = [lower(
            "fn helper(x :: Int) -> Int do x end\nfn retry(x :: Int) -> Int do x end",
            "Policy",
        )];
        // Exercise a raw typed MIR Unit call without depending on the
        // frontend's spelling of Unit parameters.
        let helper = program[0]
            .functions
            .iter_mut()
            .find(|fun| fun.name == "Policy__helper")
            .unwrap();
        helper.params = vec![("ignored".into(), MirType::Unit)];
        helper.return_type = MirType::Unit;
        helper.body = MirExpr::Unit;
        let retry = program[0]
            .functions
            .iter_mut()
            .find(|fun| fun.name == "Policy__retry")
            .unwrap();
        let old = retry.body.clone();
        retry.body = MirExpr::Block(
            vec![
                MirExpr::Call {
                    source_span: None,
                    func: Box::new(MirExpr::Var(
                        "Policy__helper".into(),
                        MirType::FnPtr(vec![MirType::Unit], Box::new(MirType::Unit)),
                    )),
                    args: vec![MirExpr::Unit],
                    ty: MirType::Unit,
                },
                old,
            ],
            MirType::Int,
        );
        let law = lower("fn decision(a :: Int) -> Int do a end", "");
        let (model, _, trace) = bound_policy(&program, &law);
        assert_eq!(model.nodes, [Node::Input { index: 0 }]);
        assert_eq!(model.actual, 0);
        assert_eq!(model.expected, 0);
        let frame = &trace.frames[1];
        assert_eq!(frame.parent, Some(0));
        assert_eq!(frame.parameters, [BindingSort::Unit]);
        assert_eq!(frame.arguments, [None]);
        assert_eq!(frame.result, BindingSort::Unit);
        assert_eq!(frame.result_node, None);
        assert_eq!((frame.start, frame.end), (1, 1));
    }

    #[test]
    fn renders_the_original_policy_query_byte_for_byte() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let query = query(&program, &law);
        assert_eq!(
            query.assertions,
            concat!(
                "(set-logic QF_BV)\n",
                "(declare-const input0 (_ BitVec 64))\n",
                "(declare-const input1 (_ BitVec 64))\n",
                "(define-fun v0 () Bool (= input0 #x00000000000001ad))\n",
                "(define-fun v1 () Bool (= input0 #x00000000000001f7))\n",
                "(define-fun v2 () Bool (or v0 v1))\n",
                "(define-fun v3 () Bool (bvsgt input1 #x0000000000000000))\n",
                "(define-fun v4 () Bool (ite v2 v3 false))\n",
                "(define-fun v5 () Bool (= input0 #x00000000000001ad))\n",
                "(define-fun v6 () Bool (bvsgt input1 #x0000000000000000))\n",
                "(define-fun v7 () Bool (= input0 #x00000000000001f7))\n",
                "(define-fun v8 () Bool (bvsgt input1 #x0000000000000000))\n",
                "(define-fun v9 () Bool (ite v7 v8 false))\n",
                "(define-fun v10 () Bool (ite v5 v6 v9))\n",
                "(define-fun actual () Bool v4)\n",
                "(define-fun expected () Bool v10)\n",
                "(assert (distinct actual expected))\n",
                "(check-sat)\n",
            ),
        );
        assert_eq!(
            query.value_request(),
            "(get-value (actual expected input0 input1))\n"
        );
    }

    #[test]
    fn typed_policy_has_positional_inputs_and_matches_concrete_semantics() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let (model, names) = extract_policy(&program, &law);
        assert_eq!(model.inputs, vec![Sort::Int, Sort::Int]);
        assert_eq!(names, vec!["status".to_string(), "left".to_string()]);
        assert_eq!(
            &model.nodes[..2],
            &[Node::Input { index: 0 }, Node::Input { index: 1 }]
        );
        let renamed = lower(&LAW.replace("status", "code").replace("left", "budget"), "");
        let (renamed_model, renamed_names) = extract_policy(&program, &renamed);
        assert_eq!(model.nodes, renamed_model.nodes);
        assert_eq!(model.inputs, renamed_model.inputs);
        assert_eq!(model.actual, renamed_model.actual);
        assert_eq!(model.expected, renamed_model.expected);
        assert_eq!(
            renamed_names,
            vec!["code".to_string(), "budget".to_string()]
        );
        for code in [i64::MIN, 429, 503, 200, i64::MAX] {
            for budget in [i64::MIN, -1, 0, 1, i64::MAX] {
                let result = ScalarValue::Bool((code == 429 || code == 503) && budget > 0);
                assert_eq!(
                    model
                        .evaluate(&[ScalarValue::Int(code), ScalarValue::Int(budget)])
                        .unwrap(),
                    (result, result)
                );
            }
        }
    }

    #[test]
    fn renders_discarded_operations_and_signed_machine_ints() {
        let program = [lower(
            r#"
fn retry(x :: Int, y :: Int) -> Int do
  let ignored = x * y
  x - y
end
"#,
            "Policy",
        )];
        let law = lower("fn decision(a :: Int, b :: Int) -> Int do a + -b end", "");
        let (model, names) = extract_policy(&program, &law);
        let query = Query::render(&model, &names).unwrap();
        assert_eq!(
            query.assertions,
            concat!(
                "(set-logic QF_BV)\n",
                "(declare-const input0 (_ BitVec 64))\n",
                "(declare-const input1 (_ BitVec 64))\n",
                "(define-fun v0 () (_ BitVec 64) (bvmul input0 input1))\n",
                "(define-fun v1 () (_ BitVec 64) (bvsub input0 input1))\n",
                "(define-fun v2 () (_ BitVec 64) (bvneg input1))\n",
                "(define-fun v3 () (_ BitVec 64) (bvadd input0 v2))\n",
                "(define-fun actual () (_ BitVec 64) v1)\n",
                "(define-fun expected () (_ BitVec 64) v3)\n",
                "(assert (distinct actual expected))\n",
                "(check-sat)\n",
            )
        );
        for x in [i64::MIN, -1, 0, i64::MAX] {
            for y in [i64::MIN, -1, 0, i64::MAX] {
                let result = ScalarValue::Int(x.wrapping_sub(y));
                assert_eq!(
                    model
                        .evaluate(&[ScalarValue::Int(x), ScalarValue::Int(y)])
                        .unwrap(),
                    (result, result)
                );
            }
        }
    }

    #[test]
    fn rejects_discarded_effect_on_a_short_circuited_path() {
        let policy = POLICY
            .replace(
                "code == 429 || code == 503",
                "let ignored = DateTime.utc_now()\n  code == 429 || code == 503",
            )
            .replace(
                "let allowed = eligible(code)",
                "let allowed = false && eligible(code)",
            );
        let program = [lower(&policy, "Policy")];
        let law = lower(LAW, "");
        let result = check(
            &program,
            function(&program[0], "Policy__retry"),
            function(&law, "decision"),
        );
        let Err(EncodingError { reason, .. }) = result else {
            panic!("discarded clock effect received {result:?}");
        };
        assert!(reason.contains("Policy__eligible"), "{reason}");
        assert!(reason.contains("mesh_datetime_utc_now"), "{reason}");
    }

    #[test]
    fn rejects_recursion_and_division_before_starting_z3() {
        let law = lower(LAW, "");
        for (body, unsupported) in [
            ("retry(code, budget)", "recursion"),
            ("budget / code > 0", "division"),
            ("let unused = 10 % code\n  true", "remainder"),
        ] {
            let program = [lower(
                &format!("fn retry(code :: Int, budget :: Int) -> Bool do\n  {body}\nend"),
                "Policy",
            )];
            let result = check(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision"),
            );
            let Err(EncodingError { reason, .. }) = result else {
                panic!("{unsupported} received {result:?}");
            };
            assert!(reason.contains(unsupported), "{reason}");
        }
    }

    #[test]
    fn typed_bool_ordering_has_a_complete_truth_table() {
        for (op, expected, truth_table) in [
            ("<", "!a && b", [false, true, false, false]),
            (">", "a && !b", [false, false, true, false]),
            ("<=", "!a || b", [true, true, false, true]),
            (">=", "a || !b", [true, false, true, true]),
        ] {
            let program = [lower(
                &format!("fn retry(a :: Bool, b :: Bool) -> Bool do a {op} b end"),
                "Policy",
            )];
            let law = lower(
                &format!("fn decision(a :: Bool, b :: Bool) -> Bool do {expected} end"),
                "",
            );
            let (model, names, _) = bound_policy(&program, &law);
            let query = Query::render(&model, &names).unwrap();
            assert!(!query.assertions.contains("bvs"), "{op}");
            for ((a, b), result) in [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .zip(truth_table)
            {
                let result = ScalarValue::Bool(result);
                assert_eq!(
                    model
                        .evaluate(&[ScalarValue::Bool(a), ScalarValue::Bool(b)])
                        .unwrap(),
                    (result, result),
                    "{a} {op} {b}"
                );
            }
        }
    }

    #[test]
    fn typed_integer_arithmetic_wraps_before_signed_comparison() {
        let program = [lower(
            "fn retry(x :: Int) -> Bool do x * 2 + 3 < 0 end",
            "Policy",
        )];
        let law = lower("fn decision(x :: Int) -> Bool do x + x + 3 <= -1 end", "");
        let (model, _, _) = bound_policy(&program, &law);
        for x in [i64::MIN, -2, -1, 0, 1, i64::MAX / 2, i64::MAX] {
            let expected = ScalarValue::Bool(x.wrapping_mul(2).wrapping_add(3) < 0);
            assert_eq!(
                model.evaluate(&[ScalarValue::Int(x)]).unwrap(),
                (expected, expected),
                "{x}"
            );
        }
    }

    #[test]
    fn typed_bool_cases_cover_both_literals_and_preserve_guard_priority() {
        for (body, guarded) in [
            ("case a do\n true -> 1\n false -> 2\nend", false),
            ("case a do\n false -> 2\n true -> 1\nend", false),
            (
                "case a do\n true when b -> 9\n false -> 2\n true -> 1\nend",
                true,
            ),
            (
                "case a do\n x when x && b -> 9\n false -> 2\n true -> 1\nend",
                true,
            ),
            (
                "case a do\n true when b -> 9\n x -> if x do 1 else 2 end\nend",
                true,
            ),
        ] {
            let program = [lower(
                &format!("fn retry(a :: Bool, b :: Bool) -> Int do {body} end"),
                "Policy",
            )];
            let expected = if guarded {
                "if a do if b do 9 else 1 end else 2 end"
            } else {
                "if a do 1 else 2 end"
            };
            let law = lower(
                &format!("fn decision(a :: Bool, b :: Bool) -> Int do {expected} end"),
                "",
            );
            let (model, _, _) = bound_policy(&program, &law);
            for a in [false, true] {
                for b in [false, true] {
                    let result = ScalarValue::Int(if !a {
                        2
                    } else if guarded && b {
                        9
                    } else {
                        1
                    });
                    assert_eq!(
                        model
                            .evaluate(&[ScalarValue::Bool(a), ScalarValue::Bool(b)])
                            .unwrap(),
                        (result, result),
                        "{body}: {a}, {b}"
                    );
                }
            }
        }
    }

    #[test]
    fn raw_shadowed_arms_still_require_supported_well_typed_bodies() {
        let literal = |pattern, value| MirMatchArm {
            pattern,
            guard: None,
            body: MirExpr::IntLit(value, MirType::Int),
        };
        let truth = || MirPattern::Literal(MirLiteral::Bool(true));
        let falsehood = || MirPattern::Literal(MirLiteral::Bool(false));
        for mut arms in [
            vec![
                literal(truth(), 1),
                literal(truth(), 9),
                literal(falsehood(), 2),
            ],
            vec![literal(truth(), 1), literal(MirPattern::Wildcard, 2)],
        ] {
            let mut program = [lower("fn retry(x :: Bool) -> Int do 1 end", "Policy")];
            let law = lower(
                "fn decision(x :: Bool) -> Int do if x do 1 else 2 end end",
                "",
            );
            arms.push(literal(MirPattern::Wildcard, 99));
            let retry = program[0]
                .functions
                .iter_mut()
                .find(|function| function.name == "Policy__retry")
                .unwrap();
            retry.body = MirExpr::Match {
                source_span: None,
                scrutinee: Box::new(MirExpr::Var("x".into(), MirType::Bool)),
                arms,
                ty: MirType::Int,
            };
            let (model, _, _) = bound_policy(&program, &law);
            for (x, result) in [(false, 2), (true, 1)] {
                let result = ScalarValue::Int(result);
                assert_eq!(
                    model.evaluate(&[ScalarValue::Bool(x)]).unwrap(),
                    (result, result)
                );
            }

            for (bad_body, reason) in [
                (
                    MirExpr::BinOp {
                        source_span: None,
                        op: BinOp::Div,
                        lhs: Box::new(MirExpr::IntLit(1, MirType::Int)),
                        rhs: Box::new(MirExpr::IntLit(0, MirType::Int)),
                        ty: MirType::Int,
                    },
                    "division",
                ),
                (MirExpr::BoolLit(true, MirType::Bool), "declared type"),
            ] {
                let retry = program[0]
                    .functions
                    .iter_mut()
                    .find(|function| function.name == "Policy__retry")
                    .unwrap();
                let MirExpr::Match { arms, .. } = &mut retry.body else {
                    unreachable!();
                };
                arms.last_mut().unwrap().body = bad_body;
                let error = extract(
                    &program,
                    function(&program[0], "Policy__retry"),
                    function(&law, "decision"),
                )
                .unwrap_err();
                assert_eq!(error.code, Code::LawUnsupported);
                assert!(error.reason.contains(reason), "{error}");
            }
        }
    }

    #[test]
    fn incomplete_raw_scalar_cases_fail_before_starting_z3() {
        let arm = |pattern, guard| MirMatchArm {
            pattern,
            guard,
            body: MirExpr::IntLit(1, MirType::Int),
        };
        let truth = || arm(MirPattern::Literal(MirLiteral::Bool(true)), None);
        let falsehood = |guard| arm(MirPattern::Literal(MirLiteral::Bool(false)), guard);
        let guarded = || Some(MirExpr::BoolLit(false, MirType::Bool));
        for (source_type, mir_type, arms) in [
            ("Bool", MirType::Bool, vec![]),
            ("Bool", MirType::Bool, vec![truth()]),
            ("Bool", MirType::Bool, vec![truth(), falsehood(guarded())]),
            (
                "Int",
                MirType::Int,
                vec![
                    arm(MirPattern::Literal(MirLiteral::Int(0)), None),
                    arm(MirPattern::Wildcard, guarded()),
                ],
            ),
        ] {
            let source = format!("fn retry(x :: {source_type}) -> Int do 1 end");
            let mut program = [lower(&source, "Policy")];
            let law = lower(&source.replace("retry", "decision"), "");
            let actual = program[0]
                .functions
                .iter_mut()
                .find(|function| function.name == "Policy__retry")
                .unwrap();
            actual.body = MirExpr::Match {
                source_span: None,
                scrutinee: Box::new(MirExpr::Var("x".into(), mir_type)),
                arms,
                ty: MirType::Int,
            };
            let Err(error) = extract(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision"),
            ) else {
                panic!("non-exhaustive {source_type} case extracted a model");
            };
            assert_eq!(error.code, Code::LawUnsupported);
            assert!(error.reason.contains("non-exhaustive"), "{error}");
        }
    }

    #[test]
    fn expected_expression_cannot_use_an_implementation_body() {
        let program = [lower(POLICY, "")];
        let law = lower(
            "fn eligible(status :: Int) -> Bool do false end\n\
             fn decision(status :: Int, left :: Int) -> Bool do eligible(status) end",
            "",
        );
        let result = check(
            &program,
            function(&program[0], "retry"),
            function(&law, "decision"),
        );
        let Err(EncodingError { reason, .. }) = result else {
            panic!("expected expression called an implementation function: {result:?}");
        };
        assert!(
            reason.contains("expected expression") && reason.contains("eligible"),
            "{reason}"
        );
    }

    #[test]
    fn decodes_full_signed_witness_and_checks_all_values() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let query = query(&program, &law);
        assert_eq!(
            parse_witness(
                &query,
                "((actual true) (expected false) (input0 #xffffffffffffffff) (input1 #x8000000000000000))",
            ),
            Ok(Verdict::Falsified {
                inputs: BTreeMap::from([("left".into(), Json::from(i64::MIN)), ("status".into(), Json::from(-1))]),
                expected: Json::from(false),
                actual: Json::from(true),
            }),
        );
        for invalid in [
            "((actual true) (expected true) (input0 #x0000000000000001) (input1 #x0000000000000000))",
            "((actual true) (expected false) (input0 #x0000000000000001) (input0 #x0000000000000000))",
            "((actual true) (expected false) (input0 #x1) (input1 #x0000000000000000))",
            "((actual true) (expected false) (input0 #x+000000000000001) (input1 #x0000000000000000))",
            "((actual true) (expected false) (input0 #b+000000000000000000000000000000000000000000000000000000000000001) (input1 #x0000000000000000))",
            "((actual true) (expected false) (input0 #x0000000000000001))",
            "((actual true) (expected false) (input0 #x0000000000000001) (input1 #x0000000000000000)))",
        ] {
            assert!(parse_witness(&query, invalid).is_err(), "{invalid}");
        }
        assert_eq!(
            parse_scalar(&format!("#b1{}", "0".repeat(63)), Sort::Int),
            Some(Json::from(i64::MIN))
        );
    }

    #[test]
    fn parsed_reference_witness_agrees_with_typed_model() {
        let capped = POLICY.replace("budget > 0", "budget > 0 && budget <= 8");
        let program = [lower(&capped, "Policy")];
        let law = lower(LAW, "");
        let (model, names) = extract_policy(&program, &law);
        let query = Query::render(&model, &names).unwrap();
        let Verdict::Falsified {
            inputs,
            expected,
            actual,
        } = parse_witness(
            &query,
            "((actual false) (expected true) (input0 #x00000000000001ad) (input1 #x7fffffffffffffff))",
        )
        .unwrap()
        else {
            panic!("expected a decoded witness");
        };
        let values: Vec<_> = names
            .iter()
            .map(|name| ScalarValue::Int(inputs[name].as_i64().unwrap()))
            .collect();
        assert_eq!(
            model.evaluate(&values).unwrap(),
            (
                ScalarValue::Bool(actual.as_bool().unwrap()),
                ScalarValue::Bool(expected.as_bool().unwrap())
            )
        );
        assert_ne!(actual, expected);
    }

    #[test]
    fn missing_solver_and_exhausted_budget_prove_nothing() {
        let program = [lower(POLICY, "Policy")];
        let law = lower(LAW, "");
        let query = query(&program, &law);
        let directory = tempfile::tempdir().unwrap();
        let absent = directory.path().join("missing-z3");
        let missing = Solver::new(
            absent.clone().into_os_string(),
            verify_process::DEFAULT_TIMEOUT_MS,
        )
        .solve(&query)
        .unwrap_err();
        assert_eq!(missing.code, Code::SolverMissing);
        assert!(missing.reason.contains("could not start Z3"), "{missing:?}");
        assert_eq!(
            Solver::new(absent.into_os_string(), 0).solve(&query),
            Err(solver_timeout()),
        );
    }

    #[cfg(unix)]
    #[test]
    fn kills_and_reaps_a_solver_that_exceeds_its_deadline() {
        let solver = Solver::new("/bin/sleep".into(), 30);
        assert_eq!(solver.run(&["10"], ""), Err(solver_timeout()));
    }

    #[test]
    #[ignore = "requires optional pinned Z3; set MESH_VERIFY_Z3 or put it on PATH"]
    fn pinned_z3_verifies_and_finds_a_witness_beyond_the_finite_sweep() {
        let law = lower(LAW, "");
        let program = [lower(POLICY, "Policy")];
        assert_eq!(
            check(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision")
            ),
            Ok(Verdict::Verified),
        );

        let capped = POLICY.replace("budget > 0", "budget > 0 && budget <= 8");
        let program = [lower(&capped, "Policy")];
        let verdict = check(
            &program,
            function(&program[0], "Policy__retry"),
            function(&law, "decision"),
        );
        let Ok(Verdict::Falsified {
            inputs,
            expected,
            actual,
        }) = verdict
        else {
            panic!("capped policy received {verdict:?}");
        };
        let status = inputs["status"].as_i64().unwrap();
        let budget = inputs["left"].as_i64().unwrap();
        assert!(status == 429 || status == 503, "{inputs:?}");
        assert!(budget > 8, "{inputs:?}");
        assert_eq!(expected, Json::from(true));
        assert_eq!(actual, Json::from(false));
        let (model, _) = extract_policy(&program, &law);
        assert_eq!(
            model
                .evaluate(&[ScalarValue::Int(status), ScalarValue::Int(budget)])
                .unwrap(),
            (
                ScalarValue::Bool(actual.as_bool().unwrap()),
                ScalarValue::Bool(expected.as_bool().unwrap())
            )
        );

        let mut query = query(&program, &law);
        query.assertions.insert_str(0, "(set-option :rlimit 1)\n");
        let failure = Solver::configured().unwrap().solve(&query).unwrap_err();
        assert_eq!(failure.code, Code::LawUnverified);
        let reason = failure.reason;
        assert!(
            reason.contains("Z3 returned unknown") && reason.contains("resource limit"),
            "{reason}"
        );
    }

    #[test]
    #[ignore = "requires optional pinned Z3; set MESH_VERIFY_Z3 or put it on PATH"]
    fn pinned_z3_uses_wrapping_int_and_boolean_semantics() {
        let program = [lower(
            r#"
fn retry(x :: Int, enabled :: Bool) -> Bool do
  let next = x + 1
  enabled && next < x
end
"#,
            "Policy",
        )];
        let law = lower(
            r#"
fn decision(num :: Int, on :: Bool) -> Bool do
  if on do
    num == 9223372036854775807
  else
    false
  end
end
"#,
            "",
        );
        assert_eq!(
            check(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision")
            ),
            Ok(Verdict::Verified),
        );
    }

    #[test]
    #[ignore = "requires optional pinned Z3; set MESH_VERIFY_Z3 or put it on PATH"]
    fn pinned_z3_checks_the_typed_imported_helper_body() {
        let helper = mesh_parser::parse("pub fn positive(left :: Int) -> Bool do left > 0 end");
        let helper_typed = mesh_typeck::check(&helper);
        assert!(helper_typed.errors.is_empty(), "{:?}", helper_typed.errors);
        let exports = mesh_typeck::collect_exports(&helper, &helper_typed);
        let mut imports = mesh_typeck::ImportContext::empty();
        imports.module_exports.insert(
            "Budget".into(),
            mesh_typeck::ModuleExports::new("Budget".into(), &exports),
        );

        let policy = mesh_parser::parse(&format!(
            "from Budget import positive\n{}",
            POLICY.replace("budget > 0", "positive(budget)"),
        ));
        let policy_typed = mesh_typeck::check_with_imports(&policy, &imports);
        assert!(policy_typed.errors.is_empty(), "{:?}", policy_typed.errors);
        let program = [
            mesh_codegen::lower_module_to_mir_raw(
                &policy,
                &policy_typed,
                "Policy",
                &Default::default(),
                &Default::default(),
                &[],
            )
            .unwrap(),
            mesh_codegen::lower_module_to_mir_raw(
                &helper,
                &helper_typed,
                "Budget",
                &exports.functions.keys().cloned().collect(),
                &Default::default(),
                &[],
            )
            .unwrap(),
        ];
        let law = lower(LAW, "");
        assert_eq!(
            check(
                &program,
                function(&program[0], "Policy__retry"),
                function(&law, "decision")
            ),
            Ok(Verdict::Verified),
        );
    }
}
