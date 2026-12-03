//! Experimental elaboration of the no-import, first-order logic fragment.
//! All successful elaborations still require acceptance by the proof core.
use super::render::model::{
    Binder, BoundDeclaration, BoundDeclarationKind as Kind, BoundPattern, BoundProof as Proof,
    BoundTerm as Syntax, BuiltinValue, ConstructorRef, DeclId, LocalId, Reference,
};
use super::render::{binding_plan, NativeImports};
use super::{Location, NativeEvidence, Program, ProofFailure};
use mesh_diagnostics::Code;
use mesh_parser::logic::{Binary, Declaration as SyntaxDecl};
use mesh_verify_core::proof::{
    CheckError, CheckedEnvironment, Declaration, DeclarationId, Evidence as E, Limits,
    Proposition as P, Sort, Term as T,
};
use mesh_verify_core::scalar::{BinaryOp, UnaryOp};
use std::{cell::Cell, collections::BTreeMap};

type Result<T> = std::result::Result<T, String>;

/// Render a small, balanced prefix of a core syntax tree, without recursive
/// Debug formatting or recursion on the call stack. Describe only immediate
/// children (at most three) and use short, bounded labels. This is a diagnostic,
/// not a source pretty-printer or an additional kernel judgment.
pub(super) fn bounded_goal_shape<T>(root: T, describe: impl Fn(T) -> (String, Vec<T>)) -> String {
    const MAX_NODES: usize = 24;
    const MAX_DEPTH: usize = 5;
    enum Part<T> {
        Node(T, usize),
        Text(&'static str),
    }
    let mut remaining = MAX_NODES;
    let mut pending = vec![Part::Node(root, 0)];
    let mut output = String::new();
    while let Some(part) = pending.pop() {
        match part {
            Part::Text(text) => output.push_str(text),
            Part::Node(_, depth) if remaining == 0 || depth == MAX_DEPTH => {
                output.push('…');
            }
            Part::Node(node, depth) => {
                remaining -= 1;
                let (label, children) = describe(node);
                output.push_str(&label);
                if !children.is_empty() {
                    output.push('(');
                    pending.push(Part::Text(")"));
                    for (index, child) in children.into_iter().enumerate().rev() {
                        pending.push(Part::Node(child, depth + 1));
                        if index != 0 {
                            pending.push(Part::Text(", "));
                        }
                    }
                }
            }
        }
    }
    output
}

fn goal_shape(goal: &P) -> String {
    enum Shape<'a> {
        Prop(&'a P),
        Term(&'a T),
    }
    use Shape::{Prop, Term};
    bounded_goal_shape(Prop(goal), |shape| {
        let (label, children) = match shape {
            Prop(P::True) => ("True".into(), vec![]),
            Prop(P::False) => ("False".into(), vec![]),
            Prop(P::Equal(a, b)) => ("Equal".into(), vec![Term(a), Term(b)]),
            Prop(P::GroundStringEqual(_)) => {
                ("GroundStringEqual (not source-admitted)".into(), vec![])
            }
            Prop(P::Forall(sort, body)) => (format!("Forall[{sort:?}]"), vec![Prop(body)]),
            Prop(P::Exists(sort, body)) => (format!("Exists[{sort:?}]"), vec![Prop(body)]),
            Prop(P::Implies(a, b)) => ("Implies".into(), vec![Prop(a), Prop(b)]),
            Prop(P::And(a, b)) => ("And".into(), vec![Prop(a), Prop(b)]),
            Prop(P::Or(a, b)) => ("Or".into(), vec![Prop(a), Prop(b)]),
            Term(T::Bool(value)) => (format!("Bool({value})"), vec![]),
            Term(T::Int(value)) => (format!("Int({value})"), vec![]),
            Term(T::Nat(value)) => (format!("Nat({value})"), vec![]),
            Term(T::StringLiteral(_)) => ("StringLiteral (not source-admitted)".into(), vec![]),
            Term(T::Var(level)) => (format!("Var({level})"), vec![]),
            Term(T::Definition(id)) => (format!("Definition#{}", id.ordinal), vec![]),
            Term(T::If(c, a, b)) => ("If".into(), vec![Term(c), Term(a), Term(b)]),
            Term(T::Unary(op, a)) => (format!("{op:?}"), vec![Term(a)]),
            Term(T::Binary(op, a, b)) => (format!("{op:?}"), vec![Term(a), Term(b)]),
        };
        (label, children)
    })
}

fn failure(code: Code, loc: &Location, reason: impl std::fmt::Display) -> ProofFailure {
    ProofFailure {
        code,
        location: Some(loc.clone()),
        reason: format!("{loc}: {reason}"),
    }
}

pub(super) fn evidence(program: &Program) -> std::result::Result<NativeEvidence, ProofFailure> {
    if let Some(import) = program.imports.values().next() {
        return Err(failure(
            Code::LawUnsupported,
            &import.location,
            "native logic does not yet admit imports",
        ));
    }
    for (name, (_, loc)) in &program.proofs {
        if !matches!(
            program.specifications.get(name),
            Some((SyntaxDecl::Theorem { .. }, _))
        ) {
            return Err(failure(
                Code::LawBindingUnresolved,
                loc,
                format!("proof `{name}` has no corresponding theorem"),
            ));
        }
    }
    if !program.specifications.is_empty()
        && !program
            .specifications
            .values()
            .any(|(declaration, _)| matches!(declaration, SyntaxDecl::Theorem { .. }))
    {
        let (_, loc) = program
            .specifications
            .values()
            .next()
            .expect("nonempty declarations");
        return Err(failure(
            Code::LawUnsupported,
            loc,
            "logic declarations need at least one theorem",
        ));
    }
    let ordered = program.ordered_declarations().map_err(|reason| {
        // The existing dependency sorter reports the offending declaration's
        // location in the reason. Preserve that location in structured output.
        let location = program
            .specifications
            .values()
            .map(|(_, loc)| loc)
            .find(|loc| reason.starts_with(&format!("{loc}:")))
            .cloned();
        ProofFailure {
            code: Code::LawBindingUnresolved,
            reason,
            location,
        }
    })?;
    let plan = binding_plan(&ordered, &NativeImports::default()).map_err(|reason| {
        // The binding plan reports parser-relative declaration/proof spans.
        // Attribute the error only when that span uniquely identifies a source.
        let mut candidates = ordered.iter().filter_map(|declaration| {
            let (name, span) = super::name_and_span(declaration);
            if !reason.starts_with(&format!("source bytes {}..{}:", span.start, span.end)) {
                return None;
            }
            let entries = if matches!(declaration, SyntaxDecl::Proof { .. }) {
                &program.proofs
            } else {
                &program.specifications
            };
            entries.get(name).map(|(_, loc)| loc)
        });
        let location = candidates.next().filter(|_| candidates.next().is_none());
        match location {
            Some(loc) => failure(Code::LawBindingUnresolved, loc, reason),
            None => ProofFailure {
                code: Code::LawBindingUnresolved,
                reason,
                location: None,
            },
        }
    })?;
    let mut elaborator = Elaborator::default();
    let mut declarations = Vec::new();
    let mut locations = BTreeMap::new();
    let mut theorems = BTreeMap::new();
    // All supported declarations inhabit one program-local logic scope. Give
    // each checked source declaration a canonical ordinal from the unique
    // specification table, independent of source locations, proof entries,
    // and the dependency order chosen by the binding plan. Proof references
    // still resolve exclusively through the plan's structural DeclId.
    let ordinals: BTreeMap<_, _> = program
        .specifications
        .keys()
        .enumerate()
        .map(|(ordinal, name)| (name.as_str(), ordinal))
        .collect();
    for declaration in &plan.declarations {
        // Associate the bound declaration with its actual source entry by
        // structural index; never derive a theorem reference from a rendered
        // symbol or from an externally supplied display name.
        let source = ordered
            .get(declaration.id.0)
            .filter(|source| !matches!(source, SyntaxDecl::Proof { .. }))
            .ok_or_else(|| ProofFailure::from("invalid native declaration binding".to_owned()))?;
        let (name, _) = super::name_and_span(source);
        if name != declaration.name {
            return Err(ProofFailure::from(
                "native declaration binding does not match source".to_owned(),
            ));
        }
        let loc = &program.specifications[name].1;
        // Do not guess the interpretation of a shadowed primitive, including
        // qualified constructors and self-references in definition bodies.
        if matches!(name, "Bool" | "Int" | "Nat" | "True" | "False" | "Not") {
            return Err(failure(
                Code::LawUnsupported,
                loc,
                format!("native declaration `{name}` shadows a primitive name"),
            ));
        }
        let proof_loc = program.proofs.get(name).map(|(_, loc)| loc);
        let ordinal = u32::try_from(ordinals[name])
            .map_err(|_| failure(Code::LawUnsupported, loc, "too many declarations"))?;
        let id = DeclarationId {
            module: [0; 32],
            ordinal,
        };
        let result = elaborator.declaration(id, declaration).map_err(|err| {
            failure(
                err.code,
                if err.in_proof {
                    proof_loc.unwrap_or(loc)
                } else {
                    loc
                },
                err.reason,
            )
        })?;
        locations.insert(id, proof_loc.unwrap_or(loc));
        if let Declaration::Theorem { id, .. } = &result {
            theorems.insert(name.to_owned(), *id);
        }
        declarations.push(result);
    }
    // The kernel checks each declaration including every theorem against its
    // complete requested telescope, with a single shared budget. No partial
    // environment or elaborated proof is published as verified evidence.
    CheckedEnvironment::check_declarations(&declarations, Limits::default()).map_err(|error| {
        if let CheckError::InDeclaration { id, .. } = &error {
            if let Some(loc) = locations.get(id) {
                return failure(Code::ProofRejected, loc, error);
            }
        }
        ProofFailure {
            code: Code::ProofRejected,
            reason: error.to_string(),
            location: None,
        }
    })?;
    Ok((declarations, theorems))
}

// This test-only entry point deliberately bypasses neither binding nor typing.
// The caller supplies the owner-derived module identity; ordinary evidence()
// cannot select the held domain. Truth is checked by the symbolic artifact.
#[cfg(test)]
pub(super) fn held_symbolic_declaration(
    parsed: &mesh_parser::logic::symbolic_string::SymbolicStringFile<'_>,
    module: [u8; 32],
) -> Result<Declaration> {
    let plan = super::render::model::bind_symbolic(parsed)?;
    let [declaration] = plan.declarations.as_slice() else {
        return Err("expected one held symbolic theorem".into());
    };
    if !plan.symbolic_strings || !matches!(&declaration.kind, Kind::Theorem { public: false, .. }) {
        return Err("expected held private theorem binding".into());
    }
    let id = DeclarationId {
        module,
        ordinal: u32::try_from(declaration.id.0).map_err(|_| "held theorem ordinal overflow")?,
    };
    let mut elaborator = Elaborator {
        symbolic_strings: true,
        ..Elaborator::default()
    };
    let checked = elaborator
        .declaration(id, declaration)
        .map_err(|error| error.reason)?;
    let Declaration::Theorem { proposition, .. } = &checked else {
        return Err("expected held symbolic theorem".into());
    };
    // Keep this source unit disjoint from the production closed literal route
    // and ordinary scalar theorems. A String binder must occur in the goal,
    // not just in arbitrary proof annotations.
    let mut pending = vec![proposition];
    let mut has_string_binder = false;
    while let Some(goal) = pending.pop() {
        match goal {
            P::Forall(Sort::String, _) | P::Exists(Sort::String, _) => {
                has_string_binder = true;
                break;
            }
            P::Forall(_, body) | P::Exists(_, body) => pending.push(body),
            P::And(a, b) | P::Or(a, b) | P::Implies(a, b) => {
                pending.push(a);
                pending.push(b);
            }
            _ => {}
        }
    }
    if !has_string_binder {
        return Err("held symbolic theorem requires a String binder in its proposition".into());
    }
    Ok(checked)
}

struct ElaborationError {
    in_proof: bool,
    code: Code,
    reason: String,
}

// String errors propagated by proof elaboration retain their existing
// unsupported classification. Only an encountered Goal has a distinct code.
impl From<String> for ElaborationError {
    fn from(reason: String) -> Self {
        Self {
            in_proof: true,
            code: Code::LawUnsupported,
            reason,
        }
    }
}

impl From<&str> for ElaborationError {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

#[derive(Clone)]
enum Global {
    Definition(DeclarationId, Sort),
    Theorem(DeclarationId, P),
}

#[derive(Clone, Copy)]
enum Local {
    Value(u32, Sort),
    Hypothesis(u32),
}

#[derive(Clone, Default)]
struct Context {
    names: Vec<(LocalId, Local)>,
    values: Vec<Sort>,
    // The proposition is recorded in the term context in which it was added.
    assumptions: Vec<(u32, P)>,
}

impl Context {
    fn lookup(&self, name: LocalId) -> Option<Local> {
        self.names
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, local)| *local)
    }
    fn push_value(&mut self, name: LocalId, sort: Sort) {
        self.names
            .push((name, Local::Value(self.values.len() as u32, sort)));
        self.values.push(sort);
    }
    fn push_assumption(&mut self, name: LocalId, prop: P) {
        self.names
            .push((name, Local::Hypothesis(self.assumptions.len() as u32)));
        self.assumptions.push((self.values.len() as u32, prop));
    }
    fn pop(&mut self) {
        match self.names.pop().expect("balanced elaborator context").1 {
            Local::Value(..) => {
                self.values.pop();
            }
            Local::Hypothesis(..) => {
                self.assumptions.pop();
            }
        }
    }
    fn level(&self) -> u32 {
        self.values.len() as u32
    }
}

struct Elaborator {
    globals: BTreeMap<DeclId, Global>,
    symbolic_strings: bool,
    fuel: Cell<u64>,
}

impl Default for Elaborator {
    fn default() -> Self {
        Self {
            globals: BTreeMap::new(),
            symbolic_strings: false,
            fuel: Cell::new(Limits::default().steps),
        }
    }
}

impl Elaborator {
    fn visit(&self, depth: usize) -> Result<()> {
        if depth > mesh_verify_core::proof::MAX_DEPTH {
            return Err("native elaboration depth exhausted".into());
        }
        self.charge(1)
    }

    fn charge(&self, cost: u64) -> Result<()> {
        self.fuel.set(
            self.fuel
                .get()
                .checked_sub(cost)
                .ok_or("native elaboration budget exhausted")?,
        );
        Ok(())
    }

    fn declaration(
        &mut self,
        id: DeclarationId,
        syntax: &BoundDeclaration,
    ) -> std::result::Result<Declaration, ElaborationError> {
        let statement = |reason: String| ElaborationError {
            in_proof: false,
            code: Code::LawUnsupported,
            reason,
        };
        let mut context = Context::default();
        match &syntax.kind {
            Kind::Definition { result, body } => {
                if !syntax.params.is_empty() {
                    return Err(statement(
                        "native definitions must be closed (no parameters)".into(),
                    ));
                }
                let sort = self.sort(result, &context).map_err(statement)?;
                let body = self
                    .value(body, &context, Some(sort), 0)
                    .map_err(statement)?
                    .1;
                self.globals.insert(syntax.id, Global::Definition(id, sort));
                Ok(Declaration::Definition { id, sort, body })
            }
            Kind::Theorem {
                proposition, proof, ..
            } => {
                if syntax.params.len() > 64 {
                    return Err(statement("native theorem parameter limit exceeded".into()));
                }
                // Convert the already-bound telescope to forall/implication.
                for Binder { id, ty } in &syntax.params {
                    if let Ok(sort) = self.sort(ty, &context) {
                        context.push_value(*id, sort);
                    } else {
                        let prop = self.prop(ty, &mut context, 0).map_err(statement)?;
                        context.push_assumption(*id, prop);
                    }
                }
                let mut goal = self.prop(proposition, &mut context, 0).map_err(statement)?;
                let mut evidence = self.proof(proof, &goal, &mut context, 0)?;
                while let Some((_, local)) = context.names.last().copied() {
                    match local {
                        Local::Value(_, sort) => {
                            goal = P::Forall(sort, Box::new(goal));
                            evidence = E::ForallIntro(Box::new(evidence));
                        }
                        Local::Hypothesis(level) => {
                            let premise = context.assumptions[level as usize].1.clone();
                            goal = P::Implies(Box::new(premise), Box::new(goal));
                            evidence = E::ImpliesIntro(Box::new(evidence));
                        }
                    }
                    context.pop();
                }
                // Do not resolve this theorem in its own body. The core also
                // rejects self and forward references by structural ID.
                self.globals
                    .insert(syntax.id, Global::Theorem(id, goal.clone()));
                Ok(Declaration::Theorem {
                    id,
                    proposition: goal,
                    evidence,
                })
            }
            Kind::ClosedStringTheorem { .. } => Err(statement(
                "closed String equality requires the discovered owner-bound artifact route; legacy native logic is not admitted".into(),
            )),
            Kind::Inductive { .. } => Err(statement(
                "native logic does not yet admit inductive declarations".into(),
            )),
        }
    }

    fn sort(&self, syntax: &Syntax, _context: &Context) -> Result<Sort> {
        match syntax {
            Syntax::Name(Reference::Builtin(BuiltinValue::Bool)) => Ok(Sort::Bool),
            Syntax::Name(Reference::Builtin(BuiltinValue::Int)) => Ok(Sort::Int),
            Syntax::Name(Reference::Builtin(BuiltinValue::Nat)) => Ok(Sort::Nat),
            Syntax::Name(Reference::Builtin(BuiltinValue::String)) if self.symbolic_strings => {
                Ok(Sort::String)
            }
            _ => Err("expected native value sort Bool, Int or Nat".into()),
        }
    }

    // Detect contextual sorts before elaborating numerals, which have Nat as
    // their default but also denote machine Int bit patterns in Int contexts.
    fn hint(&self, syntax: &Syntax, context: &Context, depth: usize) -> Result<Option<Sort>> {
        self.visit(depth)?;
        Ok(match syntax {
            Syntax::Bool(_) => Some(Sort::Bool),
            Syntax::StringLiteral { .. } if self.symbolic_strings => Some(Sort::String),
            Syntax::Name(Reference::Local(id)) => match context.lookup(*id) {
                Some(Local::Value(_, sort)) => Some(sort),
                _ => None,
            },
            Syntax::Name(Reference::Decl(id)) => match self.globals.get(id) {
                Some(Global::Definition(_, sort)) => Some(*sort),
                _ => None,
            },
            Syntax::Name(Reference::Constructor(ConstructorRef::Builtin("Bool", _))) => {
                Some(Sort::Bool)
            }
            Syntax::Annotate(_, ty) => Some(self.sort(ty, context)?),
            Syntax::Binary(Binary::Add | Binary::Sub | Binary::Mul, a, b) => self
                .hint(a, context, depth + 1)?
                .or(self.hint(b, context, depth + 1)?),
            Syntax::Binary(
                Binary::Eq
                | Binary::Ne
                | Binary::And
                | Binary::Or
                | Binary::Lt
                | Binary::Le
                | Binary::Gt
                | Binary::Ge,
                ..,
            ) => Some(Sort::Bool),
            Syntax::If(_, a, b) => {
                self.hint(a, context, depth + 1)?
                    .or(self.hint(b, context, depth + 1)?)
            }
            Syntax::Call(head, args) if args.is_empty() => self.hint(head, context, depth + 1)?,
            _ => None,
        })
    }

    fn value(
        &self,
        syntax: &Syntax,
        context: &Context,
        expected: Option<Sort>,
        depth: usize,
    ) -> Result<(Sort, T)> {
        self.visit(depth)?;
        let result = match syntax {
            Syntax::Nat(n) => match expected.unwrap_or(Sort::Nat) {
                Sort::Nat => (Sort::Nat, T::Nat(*n)),
                Sort::Int => (Sort::Int, T::Int(*n as i64)),
                Sort::Bool => return Err("numeric literal cannot inhabit Bool".into()),
                Sort::String => return Err("symbolic String sort is not source-admitted".into()),
            },
            Syntax::Bool(value) => (Sort::Bool, T::Bool(*value)),
            Syntax::StringLiteral { value, span } if self.symbolic_strings => {
                self.charge(value.bytes().len() as u64).map_err(|reason| {
                    format!("source bytes {}..{}: {reason}", span.start, span.end)
                })?;
                // The ordinary decoder and bounded binder minted this value.
                // Both core checkers will independently validate it again.
                (Sort::String, T::StringLiteral(value.clone()))
            }
            Syntax::Name(Reference::Local(id)) => match context.lookup(*id) {
                Some(Local::Value(level, sort)) => (sort, T::Var(level)),
                _ => return Err("expected an in-scope native value binding".into()),
            },
            Syntax::Name(Reference::Decl(id)) => match self.globals.get(id) {
                Some(Global::Definition(id, sort)) => (*sort, T::Definition(*id)),
                _ => return Err("unknown or unsupported native value declaration".into()),
            },
            Syntax::Name(Reference::Constructor(ConstructorRef::Builtin("Bool", "false"))) => {
                (Sort::Bool, T::Bool(false))
            }
            Syntax::Name(Reference::Constructor(ConstructorRef::Builtin("Bool", "true"))) => {
                (Sort::Bool, T::Bool(true))
            }
            Syntax::Annotate(value, ty) => {
                self.value(value, context, Some(self.sort(ty, context)?), depth + 1)?
            }
            Syntax::Call(head, args) if args.is_empty() => {
                self.value(head, context, expected, depth + 1)?
            }
            Syntax::Binary(op, a, b) => {
                let (op, operand_sort, result_sort) =
                    match op {
                        Binary::Add | Binary::Sub | Binary::Mul => {
                            // Without an Int context, bare arithmetic defaults to Nat;
                            // Nat arithmetic is not in the admitted core fragment.
                            let sort = expected
                                .or(self.hint(a, context, depth + 1)?)
                                .or(self.hint(b, context, depth + 1)?);
                            if sort != Some(Sort::Int) {
                                return Err("native arithmetic requires Int operands".into());
                            }
                            let op = match op {
                                Binary::Add => BinaryOp::Add,
                                Binary::Sub => BinaryOp::Sub,
                                _ => BinaryOp::Mul,
                            };
                            (op, Sort::Int, Sort::Int)
                        }
                        Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge => {
                            let sort = self.hint(a, context, depth + 1)?.or(self.hint(
                                b,
                                context,
                                depth + 1,
                            )?);
                            if sort != Some(Sort::Int) {
                                return Err("native ordering requires Int operands".into());
                            }
                            let op = match op {
                                Binary::Lt => BinaryOp::Lt,
                                Binary::Le => BinaryOp::LtEq,
                                Binary::Gt => BinaryOp::Gt,
                                _ => BinaryOp::GtEq,
                            };
                            (op, Sort::Int, Sort::Bool)
                        }
                        Binary::Eq | Binary::Ne => {
                            let sort = self
                                .hint(a, context, depth + 1)?
                                .or(self.hint(b, context, depth + 1)?)
                                .unwrap_or(Sort::Nat);
                            if !matches!(sort, Sort::Bool | Sort::Int) {
                                return Err(
                                    "native scalar equality requires Bool or Int operands".into()
                                );
                            }
                            let op = if matches!(op, Binary::Eq) {
                                BinaryOp::Eq
                            } else {
                                BinaryOp::NotEq
                            };
                            (op, sort, Sort::Bool)
                        }
                        Binary::And => (BinaryOp::And, Sort::Bool, Sort::Bool),
                        Binary::Or => (BinaryOp::Or, Sort::Bool, Sort::Bool),
                        _ => return Err("unsupported native scalar operator".into()),
                    };
                let a = self.value(a, context, Some(operand_sort), depth + 1)?.1;
                let b = self.value(b, context, Some(operand_sort), depth + 1)?.1;
                (result_sort, T::Binary(op, Box::new(a), Box::new(b)))
            }
            Syntax::If(cond, a, b) => {
                let cond = self.value(cond, context, Some(Sort::Bool), depth + 1)?.1;
                let sort = expected.or(self.hint(a, context, depth + 1)?).or(self.hint(
                    b,
                    context,
                    depth + 1,
                )?);
                let (sort, a) = self.value(a, context, sort, depth + 1)?;
                let b = self.value(b, context, Some(sort), depth + 1)?.1;
                (sort, T::If(Box::new(cond), Box::new(a), Box::new(b)))
            }
            _ => return Err("unsupported native value syntax".into()),
        };
        // The held source fragment admits only String variables and
        // literals (not computation, functions, or executable String terms).
        if result.0 == Sort::String
            && (!self.symbolic_strings || !matches!(&result.1, T::Var(_) | T::StringLiteral(_)))
        {
            return Err("held String values must be variables or literals".into());
        }
        if expected.is_some_and(|sort| sort != result.0) {
            return Err(format!(
                "native value sort mismatch: expected {expected:?}, got {:?}",
                result.0
            ));
        }
        Ok(result)
    }

    fn prop(&self, syntax: &Syntax, context: &mut Context, depth: usize) -> Result<P> {
        self.visit(depth)?;
        Ok(match syntax {
            Syntax::Name(Reference::Builtin(BuiltinValue::True)) => P::True,
            Syntax::Name(Reference::Builtin(BuiltinValue::False)) => P::False,
            Syntax::Binary(Binary::Eq | Binary::Ne, a, b) => {
                let sort =
                    self.hint(a, context, depth + 1)?
                        .or(self.hint(b, context, depth + 1)?);
                let (sort, a) = self.value(a, context, sort, depth + 1)?;
                let b = self.value(b, context, Some(sort), depth + 1)?.1;
                let eq = P::Equal(a, b);
                if matches!(syntax, Syntax::Binary(Binary::Ne, ..)) {
                    P::Implies(Box::new(eq), Box::new(P::False))
                } else {
                    eq
                }
            }
            Syntax::Binary(
                op @ (Binary::And | Binary::Or | Binary::Implies | Binary::Arrow),
                a,
                b,
            ) => {
                let a = Box::new(self.prop(a, context, depth + 1)?);
                let b = Box::new(self.prop(b, context, depth + 1)?);
                match op {
                    Binary::And => P::And(a, b),
                    Binary::Or => P::Or(a, b),
                    _ => P::Implies(a, b),
                }
            }
            Syntax::Forall(binder, body) | Syntax::Exists(binder, body) => {
                let sort = self.sort(&binder.ty, context)?;
                context.push_value(binder.id, sort);
                let result = self.prop(body, context, depth + 1);
                context.pop();
                let body = Box::new(result?);
                if matches!(syntax, Syntax::Forall(..)) {
                    P::Forall(sort, body)
                } else {
                    P::Exists(sort, body)
                }
            }
            Syntax::Call(head, args)
                if matches!(
                    head.as_ref(),
                    Syntax::Name(Reference::Builtin(BuiltinValue::Not))
                ) && args.len() == 1 =>
            {
                P::Implies(
                    Box::new(self.prop(&args[0], context, depth + 1)?),
                    Box::new(P::False),
                )
            }
            // A decidable Int comparison (or a typed Bool value) denotes
            // the proposition that its computed Boolean result is true.
            _ => P::Equal(
                self.value(syntax, context, Some(Sort::Bool), depth + 1)?.1,
                T::Bool(true),
            ),
        })
    }

    fn proof(
        &self,
        proof: &Proof,
        goal: &P,
        context: &mut Context,
        depth: usize,
    ) -> std::result::Result<E, ElaborationError> {
        self.visit(depth)?;
        Ok(match proof {
            Proof::Refl => E::Refl,
            Proof::Goal => {
                return Err(ElaborationError {
                    in_proof: true,
                    code: Code::LawUnverified,
                    reason: format!("open Mesh proof goal: ⊢ {} (core syntax)", goal_shape(goal)),
                })
            }
            Proof::Exact(term) => self.exact(term, context, depth + 1)?.1,
            Proof::Intro(name, rest) => match goal {
                P::Forall(sort, body) => {
                    context.push_value(*name, *sort);
                    let result = self.proof(rest, body, context, depth + 1);
                    context.pop();
                    E::ForallIntro(Box::new(result?))
                }
                P::Implies(premise, body) => {
                    context.push_assumption(*name, (**premise).clone());
                    let result = self.proof(rest, body, context, depth + 1);
                    context.pop();
                    E::ImpliesIntro(Box::new(result?))
                }
                _ => return Err("intro requires a universal or implication goal".into()),
            },
            Proof::Split(left, right) => {
                let P::And(a, b) = goal else {
                    return Err("split requires a conjunction goal".into());
                };
                E::AndIntro(
                    Box::new(self.proof(left, a, context, depth + 1)?),
                    Box::new(self.proof(right, b, context, depth + 1)?),
                )
            }
            Proof::Left(rest) | Proof::Right(rest) => {
                let P::Or(a, b) = goal else {
                    return Err("left/right requires a disjunction goal".into());
                };
                if matches!(proof, Proof::Left(_)) {
                    E::OrLeft(Box::new(self.proof(rest, a, context, depth + 1)?))
                } else {
                    E::OrRight(Box::new(self.proof(rest, b, context, depth + 1)?))
                }
            }
            Proof::Witness(term, rest) => {
                let P::Exists(sort, body) = goal else {
                    return Err("witness requires an existential goal".into());
                };
                let witness = self.value(term, context, Some(*sort), depth + 1)?.1;
                let instance =
                    self.map_prop(body, Transform::Substitute(context.level(), &witness), 0)?;
                E::ExistsIntro {
                    witness,
                    evidence: Box::new(self.proof(rest, &instance, context, depth + 1)?),
                }
            }
            Proof::Cases(subject, arms) => {
                let Some(Local::Value(variable, Sort::Bool)) = context.lookup(*subject) else {
                    return Err("native cases requires a Bool value binding".into());
                };
                let mut branches = [None, None];
                for arm in arms {
                    let value = match &arm.pattern {
                        BoundPattern::Bool(value) => *value,
                        BoundPattern::Constructor(
                            ConstructorRef::Builtin("Bool", "false"),
                            args,
                        ) if args.is_empty() => false,
                        BoundPattern::Constructor(
                            ConstructorRef::Builtin("Bool", "true"),
                            args,
                        ) if args.is_empty() => true,
                        _ => {
                            return Err("native Bool cases requires explicit false/true arms".into())
                        }
                    };
                    let slot = &mut branches[usize::from(value)];
                    if slot.is_some() {
                        return Err("duplicate native Bool case".into());
                    }
                    *slot = Some(&arm.body);
                }
                let [Some(on_false), Some(on_true)] = branches else {
                    return Err("native Bool cases requires both false and true arms".into());
                };
                let branch = |value, proof| {
                    let literal = T::Bool(value);
                    let transform = Transform::Substitute(variable, &literal);
                    let goal = self.map_prop(goal, transform, 0)?;
                    let mut branch = context.clone();
                    branch.values.remove(variable as usize);
                    branch.names.retain(|(id, _)| id != subject);
                    for (_, local) in &mut branch.names {
                        if let Local::Value(level, _) = local {
                            if *level > variable {
                                *level -= 1;
                            }
                        }
                    }
                    for (at, prop) in &mut branch.assumptions {
                        // A premise introduced before the subject may quantify
                        // over a different binder at the subject's numeric level.
                        if *at > variable {
                            *prop = self.map_prop(prop, transform, 0)?;
                            *at -= 1;
                        }
                    }
                    self.proof(proof, &goal, &mut branch, depth + 1)
                        .map(Box::new)
                };
                E::BoolCases {
                    variable,
                    on_false: branch(false, on_false)?,
                    on_true: branch(true, on_true)?,
                }
            }
            Proof::Change(syntax, rest) => {
                let changed = self.prop(syntax, context, depth + 1)?;
                let evidence = self.proof(rest, &changed, context, depth + 1)?;
                // Apply the identity proof from changed -> original. The core
                // checks the assumption against the original by conversion;
                // merely proving the changed goal cannot validate this rule.
                E::Apply {
                    premise: changed,
                    implication: Box::new(E::ImpliesIntro(Box::new(E::Assumption(
                        context.assumptions.len() as u32,
                    )))),
                    argument: Box::new(evidence),
                }
            }
            Proof::Rewrite(term, rest) => {
                let (eq, equality) = self.exact(term, context, depth + 1)?;
                let P::Equal(from, to) = eq else {
                    return Err("rewrite requires equality evidence".into());
                };
                let sort = self.core_sort(&from, context)?;
                let at = context.level();
                let found = Cell::new(false);
                let predicate = self.map_prop(goal, Transform::Abstract(at, &from, &found), 0)?;
                if !found.get() {
                    return Err(
                        "rewrite found no syntactic occurrence of the equality's left side".into(),
                    );
                }
                let changed = self.map_prop(&predicate, Transform::Substitute(at, &to), 0)?;
                let evidence = self.proof(rest, &changed, context, depth + 1)?;
                // Derive symmetry from transport, then transport the proof of
                // the rewritten proposition back along that equality.
                let reverse = E::Transport {
                    sort,
                    from: from.clone(),
                    to: to.clone(),
                    predicate: P::Equal(T::Var(at), from.clone()),
                    equality: Box::new(equality),
                    evidence: Box::new(E::Refl),
                };
                E::Transport {
                    sort,
                    from: to,
                    to: from,
                    predicate,
                    equality: Box::new(reverse),
                    evidence: Box::new(evidence),
                }
            }
            _ => return Err("unsupported native proof tactic".into()),
        })
    }

    // Synthesize the proposition of an explicit proof expression. All
    // applications carry their checked-again-by-the-kernel annotations.
    fn exact(&self, syntax: &Syntax, context: &Context, depth: usize) -> Result<(P, E)> {
        self.visit(depth)?;
        match syntax {
            Syntax::Name(Reference::Local(id)) => match context.lookup(*id) {
                Some(Local::Hypothesis(level)) => {
                    let (at, prop) = &context.assumptions[level as usize];
                    let prop =
                        self.map_prop(prop, Transform::Weaken(*at, context.level() - at), 0)?;
                    Ok((prop, E::Assumption(level)))
                }
                _ => Err("expected an in-scope native proof binding".into()),
            },
            Syntax::Name(Reference::Decl(id)) => match self.globals.get(id) {
                Some(Global::Theorem(id, prop)) => Ok((
                    self.map_prop(prop, Transform::Weaken(0, context.level()), 0)?,
                    E::Theorem(*id),
                )),
                _ => Err("unknown or unsupported native proof declaration".into()),
            },
            Syntax::Name(Reference::Constructor(ConstructorRef::Builtin("True", "intro"))) => {
                Ok((P::True, E::Truth))
            }
            Syntax::Call(head, args) => {
                if args.len() > 64 {
                    return Err("native proof application argument limit exceeded".into());
                }
                let (mut prop, mut evidence) = self.exact(head, context, depth + 1)?;
                for arg in args {
                    self.visit(depth)?;
                    let (next, applied) = match prop {
                        P::Forall(sort, body) => {
                            let witness = self.value(arg, context, Some(sort), depth + 1)?.1;
                            let next = self.map_prop(
                                &body,
                                Transform::Substitute(context.level(), &witness),
                                0,
                            )?;
                            (
                                next,
                                E::Instantiate {
                                    sort,
                                    body: *body,
                                    universal: Box::new(evidence),
                                    witness,
                                },
                            )
                        }
                        P::Implies(premise, conclusion) => {
                            let (_, argument) = self.exact(arg, context, depth + 1)?;
                            (
                                *conclusion,
                                E::Apply {
                                    premise: *premise,
                                    implication: Box::new(evidence),
                                    argument: Box::new(argument),
                                },
                            )
                        }
                        _ => return Err("too many arguments for native proof application".into()),
                    };
                    prop = next;
                    evidence = applied;
                }
                Ok((prop, evidence))
            }
            _ => Err("unsupported native proof expression".into()),
        }
    }

    fn core_sort(&self, term: &T, context: &Context) -> Result<Sort> {
        match term {
            T::Bool(_) => Ok(Sort::Bool),
            T::Int(_) => Ok(Sort::Int),
            T::Nat(_) => Ok(Sort::Nat),
            T::StringLiteral(_) if self.symbolic_strings => Ok(Sort::String),
            T::StringLiteral(_) => Err("symbolic String term is not source-admitted".into()),
            T::Var(level) => context
                .values
                .get(*level as usize)
                .copied()
                .ok_or_else(|| "unbound native variable".into()),
            T::Definition(id) => self
                .globals
                .values()
                .find_map(|global| match global {
                    Global::Definition(candidate, sort) if id == candidate => Some(*sort),
                    _ => None,
                })
                .ok_or_else(|| "unknown native definition".into()),
            T::If(_, a, _) => self.core_sort(a, context),
            T::Unary(op, _) => Ok(match op {
                UnaryOp::Neg => Sort::Int,
                UnaryOp::Not => Sort::Bool,
            }),
            T::Binary(op, ..) => Ok(match op {
                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul => Sort::Int,
                BinaryOp::Eq
                | BinaryOp::NotEq
                | BinaryOp::And
                | BinaryOp::Or
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::LtEq
                | BinaryOp::GtEq => Sort::Bool,
            }),
        }
    }

    fn map_prop(&self, prop: &P, transform: Transform<'_>, depth: usize) -> Result<P> {
        self.visit(depth)?;
        let sub = |p| self.map_prop(p, transform, depth + 1).map(Box::new);
        Ok(match prop {
            P::True => P::True,
            P::False => P::False,
            P::GroundStringEqual(_) => {
                return Err("closed String equality is not source-admitted".into())
            }
            P::Equal(a, b) => P::Equal(
                self.map_term(a, transform, depth + 1)?,
                self.map_term(b, transform, depth + 1)?,
            ),
            P::Forall(Sort::String, _) | P::Exists(Sort::String, _) if !self.symbolic_strings => {
                return Err("symbolic String sort is not source-admitted".into())
            }
            P::Forall(sort, body) => P::Forall(*sort, sub(body)?),
            P::Exists(sort, body) => P::Exists(*sort, sub(body)?),
            P::Implies(a, b) => P::Implies(sub(a)?, sub(b)?),
            P::And(a, b) => P::And(sub(a)?, sub(b)?),
            P::Or(a, b) => P::Or(sub(a)?, sub(b)?),
        })
    }

    fn map_term(&self, term: &T, transform: Transform<'_>, depth: usize) -> Result<T> {
        self.visit(depth)?;
        if let T::StringLiteral(value) = term {
            if !self.symbolic_strings {
                return Err("symbolic String term is not source-admitted".into());
            }
            self.charge(value.bytes().len() as u64)?;
        }
        if let Transform::Abstract(at, from, found) = transform {
            // In the held source fragment String terms are leaves. Charge
            // both operands before comparing their byte representations.
            if let (T::StringLiteral(_), T::StringLiteral(value)) = (term, from) {
                self.charge(value.bytes().len() as u64)?;
            }
            if term == from {
                found.set(true);
                return Ok(T::Var(at));
            }
        }
        Ok(match term {
            T::Var(level) => match transform {
                Transform::Weaken(at, by) if *level >= at => T::Var(level + by),
                Transform::Abstract(at, ..) if *level >= at => T::Var(level + 1),
                Transform::Substitute(at, with) if *level == at => {
                    self.map_term(with, Transform::Weaken(u32::MAX, 0), depth)?
                }
                Transform::Substitute(at, _) if *level > at => T::Var(level - 1),
                _ => T::Var(*level),
            },
            T::If(c, a, b) => {
                let sub = |t| self.map_term(t, transform, depth + 1).map(Box::new);
                T::If(sub(c)?, sub(a)?, sub(b)?)
            }
            T::Unary(op, a) => T::Unary(*op, Box::new(self.map_term(a, transform, depth + 1)?)),
            T::Binary(op, a, b) => T::Binary(
                *op,
                Box::new(self.map_term(a, transform, depth + 1)?),
                Box::new(self.map_term(b, transform, depth + 1)?),
            ),
            T::StringLiteral(value) if self.symbolic_strings => T::StringLiteral(value.clone()),
            T::StringLiteral(_) => return Err("symbolic String term is not source-admitted".into()),
            T::Bool(_) | T::Int(_) | T::Nat(_) | T::Definition(_) => term.clone(),
        })
    }
}

#[derive(Clone, Copy)]
enum Transform<'a> {
    Weaken(u32, u32),
    Substitute(u32, &'a T),
    Abstract(u32, &'a T, &'a Cell<bool>),
}

#[cfg(test)]
mod tests {
    use super::super::name_and_span;
    use super::*;
    use mesh_parser::logic;

    fn program(source: &str) -> Program {
        let parsed = logic::parse_body(source).expect("test syntax");
        assert!(parsed.imports.is_empty());
        let mut program = Program::default();
        for declaration in parsed.declarations {
            let (name, span) = name_and_span(&declaration);
            let name = name.to_owned();
            let location = Location {
                path: "native-test.law".into(),
                line: 1,
                column: 1,
                start: span.start,
                end: span.end,
            };
            let collection = if matches!(declaration, SyntaxDecl::Proof { .. }) {
                &mut program.proofs
            } else {
                &mut program.specifications
            };
            assert!(collection.insert(name, (declaration, location)).is_none());
        }
        program
    }

    fn accepts(source: &str) {
        if let Err(error) = program(source).verify_native() {
            panic!("expected verification: {}", error.reason);
        }
    }

    fn rejects(source: &str) -> ProofFailure {
        match program(source).verify_native() {
            Ok(()) => panic!("unexpected verification: {source}"),
            Err(error) => error,
        }
    }

    fn checked_evidence(program: &Program) -> NativeEvidence {
        program
            .native_evidence()
            .unwrap_or_else(|error| panic!("expected checked evidence: {}", error.reason))
    }

    #[test]
    fn first_order_goal_shape_truncates_large_targets() {
        let mut goal = P::Equal(T::Nat(u64::MAX), T::Nat(u64::MAX));
        for _ in 0..8 {
            goal = P::And(Box::new(goal.clone()), Box::new(goal));
        }
        let shape = goal_shape(&goal);
        assert!(shape.starts_with("And(And("), "{shape}");
        assert!(shape.contains('…'), "{shape}");
        assert!(shape.len() < 1024, "{shape}");
        assert_eq!(shape.matches('(').count(), shape.matches(')').count());
    }

    #[test]
    fn evidence_contains_checked_declarations_and_exact_theorem_associations() {
        let program = program(
            r#"
theorem alpha() do number == 7 end
proof alpha do exact zeta() end
fn number() -> Nat do 7 end
theorem zeta() do number == 7 end
proof zeta do refl end
"#,
        );
        let (declarations, ids) = checked_evidence(&program);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids["alpha"], ids["zeta"]);
        for theorem in program.inventory("test").unwrap() {
            assert!(ids.contains_key(&theorem.entry.target.function));
        }
        let [Declaration::Definition { id: number, .. }, Declaration::Theorem {
            id: zeta,
            proposition: zeta_goal,
            evidence: E::Refl,
        }, Declaration::Theorem {
            id: alpha,
            proposition: alpha_goal,
            evidence: E::Theorem(callee),
        }] = declarations.as_slice()
        else {
            panic!("unexpected declaration dependency order or proof evidence");
        };
        assert_eq!(*alpha, ids["alpha"]);
        assert_eq!(*zeta, ids["zeta"]);
        assert_eq!(callee, zeta);
        assert_eq!(alpha_goal, zeta_goal);
        assert_eq!(*alpha_goal, P::Equal(T::Definition(*number), T::Nat(7)));
        assert!(!ids.values().any(|id| id == number));
        CheckedEnvironment::check_declarations(&declarations, Limits::default()).unwrap();
    }

    #[test]
    fn evidence_is_stable_across_source_moves_and_ids_survive_plan_reordering() {
        let original = program(
            r#"
theorem alpha() do 7 == 7 end
proof alpha do exact zeta() end
theorem zeta() do 7 == 7 end
proof zeta do refl end
"#,
        );
        let mut moved = program(
            r#"
proof zeta do refl end
theorem zeta() do 7 == 7 end
proof alpha do exact zeta() end
theorem alpha() do 7 == 7 end
"#,
        );
        for (_, location) in moved
            .specifications
            .values_mut()
            .chain(moved.proofs.values_mut())
        {
            location.path = "moved/another.law".into();
            location.line = 42;
        }
        let (original_declarations, original_ids) = checked_evidence(&original);
        assert_eq!(
            checked_evidence(&moved),
            (original_declarations.clone(), original_ids.clone())
        );

        // Removing a proof-only dependency reverses the order in which the
        // two theorems are checked, without changing their declaration IDs.
        let independent = program(
            r#"
theorem alpha() do 7 == 7 end
proof alpha do refl end
theorem zeta() do 7 == 7 end
proof zeta do refl end
"#,
        );
        let (independent_declarations, independent_ids) = checked_evidence(&independent);
        assert_eq!(independent_ids, original_ids);
        assert_eq!(independent_declarations[1], original_declarations[0]);
        assert!(matches!(
            &independent_declarations[0],
            Declaration::Theorem { id, .. } if *id == original_ids["alpha"]
        ));
    }

    #[test]
    fn evidence_is_not_returned_for_a_partially_valid_batch() {
        let mut program = program(
            r#"
theorem alpha() do True end
proof alpha do exact True.intro end
theorem zeta() do 0 == 1 end
proof zeta do refl end
"#,
        );
        program.proofs.get_mut("zeta").unwrap().1.path = "bad-proof.law".into();
        let failure = program
            .native_evidence()
            .err()
            .expect("invalid proof batch");
        assert_eq!(failure.code, Code::ProofRejected);
        assert_eq!(failure.location.unwrap().path, "bad-proof.law");
        assert!(failure.reason.contains("bad-proof.law"));
    }

    #[test]
    fn closed_definitions_and_contextual_literals() {
        accepts(
            r#"
fn chosen() -> Bool do if true do false else true end end
fn number() -> Int do 18446744073709551615 end
theorem values() do chosen() == false && number == (18446744073709551615 : Int) end
proof values do split do refl, refl end end
"#,
        );
        rejects(
            r#"
fn number() -> Int do 7 end
theorem wrong_sort() do number == (7 : Nat) end
proof wrong_sort do refl end
"#,
        );
    }

    #[test]
    fn theorem_applications_and_weakened_contexts() {
        accepts(
            r#"
theorem use_proof(n :: Nat, h :: n == n) do n == n end
proof use_proof do exact h end
theorem all() do forall n :: Nat do n == n end end
proof all do intro n do refl end end
theorem caller(b :: Bool, n :: Nat) do n == n end
proof caller do exact use_proof(n, all(n)) end
theorem keep(h :: forall n :: Nat do n == n end, b :: Bool) do 7 == 7 end
proof keep do exact h(7) end
"#,
        );
        let error = rejects(
            r#"
theorem caller() do 0 == 1 end
proof caller do exact bad() end
theorem bad() do 0 == 1 end
proof bad do refl end
"#,
        );
        assert_eq!(error.code, Code::ProofRejected);
        assert!(error.location.is_some());
    }

    #[test]
    fn implication_quantifiers_and_rewrite_transport() {
        accepts(
            r#"
theorem t(x :: Nat) do forall y :: Nat do x == y => (exists z :: Nat do z == x end) && (False || x == y) end end
proof t do intro y do intro eq do
  split do witness y do rewrite eq do refl end end, right do exact eq end end
end end end
theorem under(x :: Nat, y :: Nat, h :: x == y) do forall z :: Nat do (z == z) && (x == y) end end
proof under do rewrite h do intro z do split do refl, refl end end end end
theorem truth() do True || False end
proof truth do left do exact True.intro end end
"#,
        );
        rejects(
            r#"
theorem t(x :: Nat, y :: Nat, h :: x == y) do x == 7 end
proof t do rewrite h do refl end end
"#,
        );
    }

    #[test]
    fn change_requires_conversion_not_just_a_provable_replacement() {
        accepts(
            r#"
fn seven() -> Nat do 7 end
theorem t() do seven == 7 end
proof t do change 7 == 7 do refl end end
"#,
        );
        let error = rejects(
            r#"
theorem t() do 0 == 1 end
proof t do change 1 == 1 do refl end end
"#,
        );
        assert_eq!(error.code, Code::ProofRejected);
        assert!(error.location.is_some());
    }

    #[test]
    fn typed_scalar_operations_and_signed_overflow() {
        accepts(
            r#"
fn after_max() -> Int do 9223372036854775807 + 1 end
fn twice_min() -> Int do after_max() * 2 end
fn ordered() -> Bool do (after_max() < 0) && ((after_max() >= 0) || (twice_min() == 0)) end
theorem wraps() do after_max() == (0 - 9223372036854775808) end
proof wraps do refl end
theorem signed_order() do after_max() < 0 end
proof signed_order do refl end
theorem greater_order() do (0 : Int) > after_max() end
proof greater_order do refl end
theorem less_or_equal() do after_max() <= 9223372036854775808 end
proof less_or_equal do refl end
theorem predicates() do ordered() == true end
proof predicates do refl end
theorem distinct() do (if (0 : Int) != 1 do true else false end) == true end
proof distinct do refl end
theorem natural_equality() do (18446744073709551615 : Nat) == 18446744073709551615 end
proof natural_equality do refl end
"#,
        );
        let error = rejects(
            r#"
fn after_max() -> Int do 9223372036854775807 + 1 end
theorem wrong() do after_max() > 0 end
proof wrong do refl end
"#,
        );
        assert_eq!(error.code, Code::ProofRejected);
    }

    #[test]
    fn scalar_substitution_and_rewrite_under_binders() {
        accepts(
            r#"
theorem step(x :: Int) do forall y :: Int do (x + y) * 2 == (x + y) * 2 end end
proof step do intro y do refl end end
theorem use_step(x :: Int) do forall y :: Int do ((x + 1) + y) * 2 == ((x + 1) + y) * 2 end end
proof use_step do exact step(x + 1) end
theorem transport(x :: Int, y :: Int, h :: x + 1 == y) do forall z :: Int do (x + 1) * z == y * z end end
proof transport do rewrite h do intro z do refl end end end
theorem witness_add(x :: Int) do exists w :: Int do forall y :: Int do w + y == (x + 1) + y end end end
proof witness_add do witness (x + 1) do intro y do refl end end end
"#,
        );
    }

    #[test]
    fn bool_cases_specialize_only_the_selected_binder() {
        accepts(
            r#"
theorem preserve(h :: forall z :: Int do z + 1 == z + 1 end, b :: Bool, x :: Int, q :: (if b do x + 1 else x end) == x) do
  forall y :: Int do (y + 1 == y + 1) && ((if b do x + 1 else x end) == x) end
end
proof preserve do
  cases b do
    true -> intro x do split do exact h(x), exact q end end
    false -> intro x do split do exact h(x), exact q end end
  end
end
theorem nested(a :: Bool, b :: Bool) do (a && b) == (b && a) end
proof nested do
  cases a do
    false -> cases b do true -> refl; false -> refl end
    true -> cases b do false -> refl; true -> refl end
  end
end
theorem after_case(b :: Bool) do ((b || b) == b) && (b == b) end
proof after_case do split do cases b do false -> refl; true -> refl end, refl end end
"#,
        );
        let error = rejects(
            r#"
theorem wrong(b :: Bool) do b == true end
proof wrong do cases b do true -> refl; false -> refl end end
"#,
        );
        assert_eq!(error.code, Code::ProofRejected);
        for source in [
            "theorem t(b :: Bool) do b == b end\nproof t do cases b do true -> refl end end",
            "theorem t(b :: Bool) do b == b end\nproof t do cases b do true -> refl; true -> refl end end",
            "theorem t(b :: Bool) do b == b end\nproof t do cases b do true -> refl; _ -> refl end end",
            "theorem t(b :: Bool) do b == b end\nproof t do cases b do true -> change b == b do refl end; false -> refl end end",
        ] {
            rejects(source);
        }
    }

    #[test]
    fn scalar_sort_mismatches_and_untyped_arithmetic_are_rejected() {
        for source in [
            "theorem t() do (1 : Nat) + 1 == 2 end\nproof t do refl end",
            "theorem t() do (1 : Nat) < 2 end\nproof t do refl end",
            "theorem t() do 1 < 2 end\nproof t do refl end",
            "theorem t() do (1 : Int) + (1 : Nat) == 2 end\nproof t do refl end",
            "theorem t() do (if true do (1 : Int) else (1 : Nat) end) == 1 end\nproof t do refl end",
            "fn wrong() -> Bool do false && 1 end\ntheorem t() do wrong() == false end\nproof t do refl end",
            "fn wrong() -> Bool do (1 : Nat) == 1 end\ntheorem t() do wrong() == true end\nproof t do refl end",
        ] {
            rejects(source);
        }
    }

    #[test]
    fn term_transforms_recurse_through_unary_and_binary_nodes() {
        // The named-logic parser has no unary operator syntax; exercise the
        // IR traversal directly so future admission cannot silently skip it.
        let elaborator = Elaborator::default();
        let unary = |value| T::Unary(UnaryOp::Neg, Box::new(value));
        let add = |a, b| T::Binary(BinaryOp::Add, Box::new(a), Box::new(b));
        let term = add(unary(T::Var(0)), T::Var(1));
        assert_eq!(
            elaborator
                .map_term(&term, Transform::Substitute(0, &T::Int(7)), 0)
                .unwrap(),
            add(unary(T::Int(7)), T::Var(0)),
        );
        assert_eq!(
            elaborator
                .map_term(&term, Transform::Weaken(0, 2), 0)
                .unwrap(),
            add(unary(T::Var(2)), T::Var(3)),
        );
        let found = Cell::new(false);
        assert_eq!(
            elaborator
                .map_term(&term, Transform::Abstract(1, &T::Var(0), &found), 0)
                .unwrap(),
            add(unary(T::Var(1)), T::Var(2)),
        );
        assert!(found.get());
    }

    #[test]
    fn open_goals_are_unverified_not_unsupported() {
        let checked =
            "theorem t() do forall n :: Nat do n == n end end\nproof t do intro n do refl end end";
        accepts(checked);
        for source in [
            "theorem t() do True end\nproof t do goal end",
            &checked.replace("refl", "goal"),
        ] {
            let error = rejects(source);
            assert_eq!(error.code, Code::LawUnverified);
            assert!(error.reason.contains("open Mesh proof goal: ⊢"));
            assert_eq!(error.location.unwrap().path, "native-test.law");
        }

        let error = rejects("theorem t() do 1 + 1 == 2 end\nproof t do refl end");
        assert_eq!(error.code, Code::LawUnsupported);
    }

    #[test]
    fn open_wrong_and_unsupported_proofs_fail_closed() {
        for source in [
            "theorem t() do 1 == 2 end\nproof t do refl end",
            "theorem t() do True end\nproof t do goal end",
            "theorem t() do True end",
            "proof orphan do refl end",
            "theorem t(n :: Nat) do n == n end\nproof t do exact n end",
            "theorem t() do 1 + 1 == 2 end\nproof t do refl end",
            "fn recurse() -> Nat do recurse() end\ntheorem t() do True end\nproof t do exact True.intro end",
            "theorem t() do True end\nproof t do exact t() end",
            "theorem t(n :: Nat) do n == n end\nproof t do cases n do 0 -> refl end end",
            "fn unused() -> Nat do 7 end",
            "theorem t() do exists b :: Bool do b == true end end\nproof t do witness 1 do refl end end",
        ] {
            let failure = rejects(source);
            assert!(
                failure.reason.contains("native-test.law"),
                "{}",
                failure.reason
            );
        }
    }
}
