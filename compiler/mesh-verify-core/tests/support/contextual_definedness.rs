// Test-only concrete model. Not a proof, artifact, or replay format.
use mesh_verify_core::scalar::{self, BinaryOp, DivisionOp, ModelError, Node, Sort, UnaryOp};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub package: String,
    pub module: String,
    pub name: String,
    pub fields: Vec<(String, Sort)>,
}

/// Concrete, non-generic nominal sum descriptor. Variant ordinal is its
/// checked declaration/native tag position; every payload slot is scalar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sum {
    pub package: String,
    pub module: String,
    pub name: String,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<(Option<String>, Sort)>,
}

impl Sum {
    fn valid(&self) -> bool {
        let mut names = std::collections::BTreeSet::new();
        !self.variants.is_empty()
            && self.variants.len() <= 256
            && self.variants.iter().all(|variant| {
                let mut fields = std::collections::BTreeSet::new();
                !variant.name.is_empty()
                    && names.insert(&variant.name)
                    && variant.fields.iter().all(|(name, _)| {
                        name.as_ref()
                            .is_none_or(|name| !name.is_empty() && fields.insert(name))
                    })
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Scalar(Sort),
    Record(Record),
    Sum(Sum),
    // Only flat products of the supported scalar/record/sum value slice.
    Tuple(Vec<Shape>),
}

impl Shape {
    fn valid(&self) -> bool {
        match self {
            Self::Tuple(fields) => {
                fields.len() >= 2
                    && fields
                        .iter()
                        .all(|field| !matches!(field, Self::Tuple(_)) && field.valid())
            }
            Self::Sum(sum) => sum.valid(),
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Scalar(scalar::Value),
    Record(Record, Vec<scalar::Value>),
    Sum(Sum, usize, Vec<scalar::Value>),
    Tuple(Vec<Value>),
}

impl Value {
    fn shape(&self) -> Option<Shape> {
        match self {
            Self::Scalar(value) => Some(Shape::Scalar(value.sort())),
            Self::Record(record, fields)
                if record.fields.len() == fields.len()
                    && record
                        .fields
                        .iter()
                        .zip(fields)
                        .all(|((_, s), v)| *s == v.sort()) =>
            {
                Some(Shape::Record(record.clone()))
            }
            Self::Sum(sum, ordinal, payload) if sum.valid() => {
                let variant = sum.variants.get(*ordinal)?;
                if variant.fields.len() != payload.len()
                    || variant
                        .fields
                        .iter()
                        .zip(payload)
                        .any(|((_, sort), value)| *sort != value.sort())
                {
                    return None;
                }
                Some(Shape::Sum(sum.clone()))
            }
            Self::Tuple(fields)
                if fields.len() >= 2
                    && fields.iter().all(|field| !matches!(field, Self::Tuple(_))) =>
            {
                Some(Shape::Tuple(
                    fields.iter().map(Self::shape).collect::<Option<_>>()?,
                ))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Local {
    Parameter(usize),
    Generated(usize),
}

#[derive(Clone, Copy)]
pub enum Op {
    Binary(BinaryOp),
    Division(DivisionOp),
}

pub enum Expr {
    Literal(scalar::Value),
    Local(Local),
    Unary(UnaryOp, Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Select(Box<Expr>, Box<Expr>, Box<Expr>),
    Let(Local, Box<Expr>, Box<Expr>),
    Block(Vec<Expr>),
    Call(usize, Vec<Expr>),
    Record(Record, Vec<Expr>),
    Field(Record, usize, Box<Expr>),
    #[allow(dead_code)] // shared with the earlier probe tests
    ConstructSum(Sum, usize, Vec<Expr>),
    #[allow(dead_code)] // shared with the earlier probe tests
    Tuple(Vec<Expr>),
    #[allow(dead_code)]
    TupleField(Box<Expr>, usize),
    // Function root only: an exit is not an expression value.
    #[allow(dead_code)] // shared with the return-free test binary
    FunctionFlow(Box<Flow>),
}

/// Structured function-local control, separate from value expressions. Unit
/// is only a statement continuation; a Return always carries a real value.
#[allow(dead_code)] // shared with the return-free test binary
pub enum Flow {
    Value(Expr),
    Unit,
    Return(Expr),
    Select(Box<Expr>, Box<Flow>, Box<Flow>),
    Let(Local, Box<Expr>, Box<Flow>),
    Block(Vec<Flow>),
}

#[derive(PartialEq, Eq)]
enum Continuation {
    Stops,
    Unit,
    Value(Shape),
}

enum Outcome {
    Continue(Option<Value>),
    Return(Value),
}

pub struct Definition {
    pub params: Vec<Shape>,
    pub result: Shape,
    pub body: Expr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub requirement: String,
    pub model: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Premise,
    Actual,
    Expected,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    StaleIdentity,
    InvalidModel,
    Budget,
    Undefined(Root),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Observation {
    OutsideDomain,
    Compared { actual: Value, expected: Value },
}

pub struct Model {
    identity: Identity,
    definitions: Vec<Definition>,
    actual: usize,
    expected: usize,
    premise: Option<usize>,
}

type Result<T> = std::result::Result<T, Error>;
type Locals<T> = BTreeMap<Local, T>;

const INT: Shape = Shape::Scalar(Sort::Int);
const BOOL: Shape = Shape::Scalar(Sort::Bool);

struct Budget(usize);

impl Budget {
    fn step(&mut self, depth: usize) -> Result<()> {
        if self.0 == 0 || depth > 128 {
            return Err(Error::Budget);
        }
        self.0 -= 1;
        Ok(())
    }
}

impl Model {
    pub fn new(
        identity: Identity,
        definitions: Vec<Definition>,
        actual: usize,
        expected: usize,
        premise: Option<usize>,
    ) -> Result<Self> {
        let model = Self {
            identity,
            definitions,
            actual,
            expected,
            premise,
        };
        let actual = model.definition(actual)?;
        let expected = model.definition(expected)?;
        if actual.params != expected.params
            || actual.result != expected.result
            || model.actual == model.expected
            || model
                .premise
                .is_some_and(|id| id == model.actual || id == model.expected)
        {
            return Err(Error::InvalidModel);
        }
        if let Some(premise) = premise {
            let premise = model.definition(premise)?;
            if premise.params != actual.params
                || premise.result != BOOL
                || matches!(&premise.body, Expr::FunctionFlow(_))
            {
                return Err(Error::InvalidModel);
            }
        }
        // Validate every branch and definition, even when never selected on a
        // concrete input. Runtime definedness is checked separately.
        let mut budget = Budget(200_000);
        for (index, def) in model.definitions.iter().enumerate() {
            if !def.result.valid() || !def.params.iter().all(Shape::valid) {
                return Err(Error::InvalidModel);
            }
            let mut locals = def
                .params
                .iter()
                .enumerate()
                .map(|(i, shape)| (Local::Parameter(i), shape.clone()))
                .collect();
            if let Expr::FunctionFlow(body) = &def.body {
                let continuation =
                    model.flow_shape(body, index, &def.result, &mut locals, &mut budget, 0)?;
                if continuation != Continuation::Stops
                    && continuation != Continuation::Value(def.result.clone())
                {
                    return Err(Error::InvalidModel);
                }
            } else {
                let shape = model.shape(&def.body, index, &mut locals, &mut budget, 0)?;
                if shape != def.result {
                    return Err(Error::InvalidModel);
                }
            }
        }
        Ok(model)
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn observe(&self, identity: &Identity, args: &[Value]) -> Result<Observation> {
        if identity != &self.identity {
            return Err(Error::StaleIdentity);
        }
        let mut budget = Budget(200_000);
        if let Some(premise) = self.premise {
            let value = self.evaluate(premise, args, Root::Premise, &mut budget, 0)?;
            match value {
                Value::Scalar(scalar::Value::Bool(false)) => return Ok(Observation::OutsideDomain),
                Value::Scalar(scalar::Value::Bool(true)) => {}
                _ => return Err(Error::InvalidModel),
            }
        }
        let actual = self.evaluate(self.actual, args, Root::Actual, &mut budget, 0)?;
        let expected = self.evaluate(self.expected, args, Root::Expected, &mut budget, 0)?;
        Ok(Observation::Compared { actual, expected })
    }

    fn definition(&self, id: usize) -> Result<&Definition> {
        self.definitions.get(id).ok_or(Error::InvalidModel)
    }

    fn shape(
        &self,
        expr: &Expr,
        index: usize,
        locals: &mut Locals<Shape>,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<Shape> {
        budget.step(depth)?;
        let next = depth + 1;
        let shape = match expr {
            Expr::FunctionFlow(_) => return Err(Error::InvalidModel),
            Expr::Literal(value) => Shape::Scalar(value.sort()),
            Expr::Local(id) => locals.get(id).ok_or(Error::InvalidModel)?.clone(),
            Expr::Unary(op, value) => {
                let shape = self.shape(value, index, locals, budget, next)?;
                match (op, &shape) {
                    (UnaryOp::Neg, &INT) | (UnaryOp::Not, &BOOL) => shape,
                    _ => return Err(Error::InvalidModel),
                }
            }
            Expr::Binary(op, left, right) => {
                let left = self.shape(left, index, locals, budget, next)?;
                let right = self.shape(right, index, locals, budget, next)?;
                if left != right {
                    return Err(Error::InvalidModel);
                }
                match (op, &left) {
                    (Op::Division(_), &INT) => INT,
                    (Op::Binary(BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul), &INT) => INT,
                    (
                        Op::Binary(BinaryOp::Lt | BinaryOp::Gt | BinaryOp::LtEq | BinaryOp::GtEq),
                        &INT,
                    )
                    | (Op::Binary(BinaryOp::And | BinaryOp::Or), &BOOL)
                    | (Op::Binary(BinaryOp::Eq | BinaryOp::NotEq), Shape::Scalar(_)) => BOOL,
                    _ => return Err(Error::InvalidModel),
                }
            }
            Expr::Select(cond, yes, no) => {
                let cond = self.shape(cond, index, locals, budget, next)?;
                let yes = self.shape(yes, index, locals, budget, next)?;
                let no = self.shape(no, index, locals, budget, next)?;
                if cond != BOOL || yes != no {
                    return Err(Error::InvalidModel);
                }
                yes
            }
            Expr::Let(id, value, body) => {
                let value = self.shape(value, index, locals, budget, next)?;
                if !matches!(id, Local::Generated(_)) || locals.contains_key(id) {
                    return Err(Error::InvalidModel);
                }
                locals.insert(*id, value);
                let result = self.shape(body, index, locals, budget, next);
                locals.remove(id);
                result?
            }
            Expr::Block(steps) => {
                let mut last = None;
                for step in steps {
                    last = Some(self.shape(step, index, locals, budget, next)?);
                }
                last.ok_or(Error::InvalidModel)?
            }
            Expr::Call(id, args) => {
                if *id >= index {
                    return Err(Error::InvalidModel);
                }
                let definition = self.definition(*id)?;
                if args.len() != definition.params.len() {
                    return Err(Error::InvalidModel);
                }
                for (arg, expected) in args.iter().zip(&definition.params) {
                    if &self.shape(arg, index, locals, budget, next)? != expected {
                        return Err(Error::InvalidModel);
                    }
                }
                definition.result.clone()
            }
            Expr::ConstructSum(sum, ordinal, payload) => {
                if !sum.valid() {
                    return Err(Error::InvalidModel);
                }
                let variant = sum.variants.get(*ordinal).ok_or(Error::InvalidModel)?;
                if variant.fields.len() != payload.len() {
                    return Err(Error::InvalidModel);
                }
                for (field, (_, sort)) in payload.iter().zip(&variant.fields) {
                    if self.shape(field, index, locals, budget, next)? != Shape::Scalar(*sort) {
                        return Err(Error::InvalidModel);
                    }
                }
                Shape::Sum(sum.clone())
            }
            Expr::Tuple(fields) => {
                let shape = Shape::Tuple(
                    fields
                        .iter()
                        .map(|field| self.shape(field, index, locals, budget, next))
                        .collect::<Result<_>>()?,
                );
                if !shape.valid() {
                    return Err(Error::InvalidModel);
                }
                shape
            }
            Expr::TupleField(tuple, index_field) => {
                let Shape::Tuple(fields) = self.shape(tuple, index, locals, budget, next)? else {
                    return Err(Error::InvalidModel);
                };
                fields.get(*index_field).ok_or(Error::InvalidModel)?.clone()
            }
            Expr::Record(record, fields) => {
                if fields.len() != record.fields.len() {
                    return Err(Error::InvalidModel);
                }
                for (field, (_, sort)) in fields.iter().zip(&record.fields) {
                    if self.shape(field, index, locals, budget, next)? != Shape::Scalar(*sort) {
                        return Err(Error::InvalidModel);
                    }
                }
                Shape::Record(record.clone())
            }
            Expr::Field(record, index_field, object) => {
                if self.shape(object, index, locals, budget, next)? != Shape::Record(record.clone())
                {
                    return Err(Error::InvalidModel);
                }
                Shape::Scalar(
                    record
                        .fields
                        .get(*index_field)
                        .ok_or(Error::InvalidModel)?
                        .1,
                )
            }
        };
        Ok(shape)
    }

    fn flow_shape(
        &self,
        flow: &Flow,
        index: usize,
        result: &Shape,
        locals: &mut Locals<Shape>,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<Continuation> {
        budget.step(depth)?;
        let next = depth + 1;
        let continuation = match flow {
            Flow::Value(value) => {
                Continuation::Value(self.shape(value, index, locals, budget, next)?)
            }
            Flow::Unit => Continuation::Unit,
            Flow::Return(value) => {
                if &self.shape(value, index, locals, budget, next)? != result {
                    return Err(Error::InvalidModel);
                }
                Continuation::Stops
            }
            Flow::Select(cond, yes, no) => {
                if self.shape(cond, index, locals, budget, next)? != BOOL {
                    return Err(Error::InvalidModel);
                }
                let yes = self.flow_shape(yes, index, result, locals, budget, next)?;
                let no = self.flow_shape(no, index, result, locals, budget, next)?;
                match (yes, no) {
                    (Continuation::Stops, other) | (other, Continuation::Stops) => other,
                    (yes, no) if yes == no => yes,
                    _ => return Err(Error::InvalidModel),
                }
            }
            Flow::Let(id, initializer, body) => {
                let value = self.shape(initializer, index, locals, budget, next)?;
                if !matches!(id, Local::Generated(_)) || locals.contains_key(id) {
                    return Err(Error::InvalidModel);
                }
                locals.insert(*id, value);
                let body = self.flow_shape(body, index, result, locals, budget, next);
                locals.remove(id);
                body?
            }
            Flow::Block(steps) => {
                if steps.is_empty() {
                    return Err(Error::InvalidModel);
                }
                let mut continuation = Continuation::Unit;
                for step in steps {
                    // Still validate unreachable syntax, including its local
                    // bindings and return payload. Do not evaluate it.
                    let next_step = self.flow_shape(step, index, result, locals, budget, next)?;
                    if continuation != Continuation::Stops {
                        continuation = next_step;
                    }
                }
                continuation
            }
        };
        Ok(continuation)
    }

    fn evaluate(
        &self,
        id: usize,
        args: &[Value],
        root: Root,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<Value> {
        budget.step(depth)?;
        let def = self.definition(id)?;
        if args.len() != def.params.len()
            || args
                .iter()
                .zip(&def.params)
                .any(|(value, shape)| value.shape().as_ref() != Some(shape))
        {
            return Err(Error::InvalidModel);
        }
        let mut locals = args
            .iter()
            .enumerate()
            .map(|(i, value)| (Local::Parameter(i), value.clone()))
            .collect();
        if let Expr::FunctionFlow(body) = &def.body {
            // Consume the callee-local exit here. A caller sees only its
            // value, never the callee's control-flow outcome.
            let value = match self.eval_flow(body, &mut locals, root, budget, depth + 1)? {
                Outcome::Return(value) | Outcome::Continue(Some(value)) => value,
                Outcome::Continue(None) => return Err(Error::InvalidModel),
            };
            if value.shape().as_ref() != Some(&def.result) {
                return Err(Error::InvalidModel);
            }
            Ok(value)
        } else {
            self.eval(&def.body, &mut locals, root, budget, depth + 1)
        }
    }

    fn eval_flow(
        &self,
        flow: &Flow,
        locals: &mut Locals<Value>,
        root: Root,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<Outcome> {
        budget.step(depth)?;
        let next = depth + 1;
        match flow {
            Flow::Value(value) => Ok(Outcome::Continue(Some(
                self.eval(value, locals, root, budget, next)?,
            ))),
            Flow::Unit => Ok(Outcome::Continue(None)),
            Flow::Return(value) => Ok(Outcome::Return(
                self.eval(value, locals, root, budget, next)?,
            )),
            Flow::Select(cond, yes, no) => {
                let selected = match self.eval(cond, locals, root, budget, next)? {
                    Value::Scalar(scalar::Value::Bool(true)) => yes,
                    Value::Scalar(scalar::Value::Bool(false)) => no,
                    _ => return Err(Error::InvalidModel),
                };
                self.eval_flow(selected, locals, root, budget, next)
            }
            Flow::Let(id, initializer, body) => {
                let value = self.eval(initializer, locals, root, budget, next)?;
                locals.insert(*id, value);
                let outcome = self.eval_flow(body, locals, root, budget, next);
                locals.remove(id);
                outcome
            }
            Flow::Block(steps) => {
                let mut outcome = Outcome::Continue(None);
                for step in steps {
                    outcome = self.eval_flow(step, locals, root, budget, next)?;
                    if matches!(&outcome, Outcome::Return(_)) {
                        break;
                    }
                }
                Ok(outcome)
            }
        }
    }

    fn eval(
        &self,
        expr: &Expr,
        locals: &mut Locals<Value>,
        root: Root,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<Value> {
        budget.step(depth)?;
        let next = depth + 1;
        let value = match expr {
            Expr::FunctionFlow(_) => return Err(Error::InvalidModel),
            Expr::Literal(value) => Value::Scalar(*value),
            Expr::Local(id) => locals.get(id).ok_or(Error::InvalidModel)?.clone(),
            Expr::Unary(op, value) => {
                let value = scalar_value(self.eval(value, locals, root, budget, next)?)?;
                scalar_eval(&[value], Node::Unary { op: *op, arg: 0 }, root)?
            }
            Expr::Binary(op, left, right) => {
                let left = scalar_value(self.eval(left, locals, root, budget, next)?)?;
                let right = scalar_value(self.eval(right, locals, root, budget, next)?)?;
                let node = match op {
                    Op::Binary(op) => Node::Binary {
                        op: *op,
                        lhs: 0,
                        rhs: 1,
                    },
                    Op::Division(op) => Node::Division {
                        op: *op,
                        lhs: 0,
                        rhs: 1,
                    },
                };
                scalar_eval(&[left, right], node, root)?
            }
            Expr::Select(cond, yes, no) => {
                let cond = self.eval(cond, locals, root, budget, next)?;
                let selected = match cond {
                    Value::Scalar(scalar::Value::Bool(true)) => yes,
                    Value::Scalar(scalar::Value::Bool(false)) => no,
                    _ => return Err(Error::InvalidModel),
                };
                self.eval(selected, locals, root, budget, next)?
            }
            Expr::Let(id, initializer, body) => {
                let value = self.eval(initializer, locals, root, budget, next)?;
                locals.insert(*id, value);
                let result = self.eval(body, locals, root, budget, next);
                locals.remove(id);
                result?
            }
            Expr::Block(steps) => {
                let mut last = None;
                for step in steps {
                    last = Some(self.eval(step, locals, root, budget, next)?);
                }
                last.ok_or(Error::InvalidModel)?
            }
            Expr::Call(id, args) => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.eval(arg, locals, root, budget, next)?);
                }
                self.evaluate(*id, &values, root, budget, next)?
            }
            Expr::ConstructSum(sum, ordinal, payload) => {
                let mut values = Vec::new();
                for field in payload {
                    values.push(scalar_value(self.eval(field, locals, root, budget, next)?)?);
                }
                Value::Sum(sum.clone(), *ordinal, values)
            }
            Expr::Tuple(fields) => {
                let mut values = Vec::new();
                for field in fields {
                    values.push(self.eval(field, locals, root, budget, next)?);
                }
                Value::Tuple(values)
            }
            Expr::TupleField(tuple, index) => {
                let Value::Tuple(fields) = self.eval(tuple, locals, root, budget, next)? else {
                    return Err(Error::InvalidModel);
                };
                fields.get(*index).ok_or(Error::InvalidModel)?.clone()
            }
            Expr::Record(record, fields) => {
                let mut values = Vec::new();
                for field in fields {
                    values.push(scalar_value(self.eval(field, locals, root, budget, next)?)?);
                }
                Value::Record(record.clone(), values)
            }
            Expr::Field(record, index, object) => {
                let Value::Record(owner, fields) = self.eval(object, locals, root, budget, next)?
                else {
                    return Err(Error::InvalidModel);
                };
                if &owner != record {
                    return Err(Error::InvalidModel);
                }
                Value::Scalar(*fields.get(*index).ok_or(Error::InvalidModel)?)
            }
        };
        Ok(value)
    }
}

fn scalar_value(value: Value) -> Result<scalar::Value> {
    match value {
        Value::Scalar(value) => Ok(value),
        _ => Err(Error::InvalidModel),
    }
}

// Delegate both the edge behavior and undefinedness to the actual Q2 scalar
// interpreter. Never emit evidence from these tiny, concrete observations.
fn scalar_eval(values: &[scalar::Value], op: Node, root: Root) -> Result<Value> {
    let mut nodes: Vec<Node> = values
        .iter()
        .enumerate()
        .map(|(index, _)| Node::Input {
            index: index as u32,
        })
        .collect();
    let output = nodes.len() as u32;
    nodes.push(op);
    let model = scalar::Model {
        inputs: values.iter().map(|v| v.sort()).collect(),
        nodes,
        actual: output,
        expected: output,
    };
    match model.evaluate(values) {
        Ok((value, _)) => Ok(Value::Scalar(value)),
        Err(ModelError::UndefinedDivision { .. }) => Err(Error::Undefined(root)),
        Err(_) => Err(Error::InvalidModel),
    }
}
