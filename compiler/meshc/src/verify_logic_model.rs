//! Name-bound logic syntax, before type elaboration or proof checking.
//!
//! IDs are relative to one ordered program and its checked import table. The
//! parser currently supplies only declaration-level spans. A successful bind
//! is NOT evidence: typing, conversion, recursion/positivity, pattern coverage,
//! and proof goals still have to be checked by a verification authority.

use mesh_common::span::Span;
use mesh_parser::logic::{self, Binary, Declaration, Pattern, Proof, Term};
use mesh_verify_core::ground_literal::{
    GroundStringEquality, GroundValue, StringLiteral, StringValue,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DeclId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LocalId {
    pub ordinal: usize,
    /// The negative arm of a branch has its own identity but shares the
    /// reference backend's display ordinal with the positive arm.
    pub negative_branch: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ImportId(pub usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConstructorRef {
    Decl(DeclId, usize),
    Import(ImportId, String),
    Builtin(&'static str, &'static str),
}

/// Checked constructor families can be shared by several specialized aliases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Decl(DeclId),
    Import(usize),
    Builtin(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reference {
    Local(LocalId),
    Decl(DeclId),
    Import(ImportId),
    Constructor(ConstructorRef),
    Builtin(BuiltinValue),
}

/// The adapter supplies the already checked imports, in a deterministic order.
/// A family ID describes constructor-family equality, not a Lean spelling.
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct ImportBindings {
    pub names: Vec<BoundImport>,
    pub constructors: BTreeMap<(ImportId, String), ImportedConstructor>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BoundImport {
    pub alias: String,
    /// Opaque identity supplied by the current checked import adapter. It is
    /// never parsed or used for name resolution by this model.
    pub checked_key: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ImportedConstructor {
    pub family: Family,
    pub checked_key: String,
    /// Optional specialized term identity; patterns still use checked_key.
    pub term_key: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Binder {
    pub id: LocalId,
    pub ty: BoundTerm,
}

#[derive(Debug, PartialEq)]
pub(crate) enum BoundTerm {
    Name(Reference),
    Nat(u64),
    Bool(bool),
    StringLiteral { value: StringLiteral, span: Span },
    Call(Box<Self>, Vec<Self>),
    Binary(Binary, Box<Self>, Box<Self>),
    Forall(Box<Binder>, Box<Self>),
    Exists(Box<Binder>, Box<Self>),
    Lambda(Box<Binder>, Box<Self>),
    Annotate(Box<Self>, Box<Self>),
    Let(Box<Binder>, Box<Self>, Box<Self>),
    Pair(Box<Self>, Box<Self>),
    If(Box<Self>, Box<Self>, Box<Self>),
    Match(Box<Self>, Vec<BoundArm<Self>>),
}

#[derive(Debug, PartialEq)]
pub(crate) enum BoundPattern {
    Constructor(ConstructorRef, Vec<Option<LocalId>>),
    Wildcard,
    Bool(bool),
    Nat(u64),
}

#[derive(Debug, PartialEq)]
pub(crate) struct BoundArm<T> {
    pub pattern: BoundPattern,
    pub body: T,
}

#[derive(Debug, PartialEq)]
pub(crate) enum BoundProof {
    Refl,
    Goal,
    Exact(BoundTerm),
    Intro(LocalId, Box<Self>),
    Split(Box<Self>, Box<Self>),
    Witness(BoundTerm, Box<Self>),
    Cases(LocalId, Vec<BoundArm<Self>>),
    Induction(LocalId, Vec<BoundArm<Self>>),
    Rewrite(BoundTerm, Box<Self>),
    Branch {
        condition: BoundTerm,
        positive: (LocalId, Box<Self>),
        negative: (LocalId, Box<Self>),
    },
    Change(BoundTerm, Box<Self>),
    Unfold(Reference, Box<Self>),
    Left(Box<Self>),
    Right(Box<Self>),
}

#[derive(Debug, PartialEq)]
pub(crate) struct BoundConstructor {
    pub name: String,
    pub fields: Vec<Binder>,
    pub result: Option<BoundTerm>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum BoundDeclarationKind {
    Inductive {
        kind: Option<BoundTerm>,
        constructors: Vec<BoundConstructor>,
    },
    Definition {
        result: BoundTerm,
        body: BoundTerm,
    },
    /// Held closed theorem: no value-level String term or general proof
    /// operation is added to the bound calculus.
    ClosedStringTheorem {
        equality: GroundStringEquality,
        proof_index: usize,
        proof_span: Span,
    },
    Theorem {
        public: bool,
        proposition: BoundTerm,
        proof_index: usize,
        proof_span: Span,
        proof: BoundProof,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) struct BoundDeclaration {
    /// Index in the supplied ordered declarations (including proof entries).
    pub id: DeclId,
    pub name: String,
    pub span: Span,
    pub params: Vec<Binder>,
    pub kind: BoundDeclarationKind,
}

#[derive(Debug, PartialEq)]
pub(crate) struct BindingPlan {
    pub symbolic_strings: bool,
    pub imports: ImportBindings,
    pub declarations: Vec<BoundDeclaration>,
}

pub(super) fn bind(
    declarations: &[Declaration],
    import_aliases: &BTreeSet<&str>,
    imports: impl FnOnce() -> Result<ImportBindings, String>,
) -> Result<BindingPlan, String> {
    bind_in_domain(declarations, import_aliases, imports, false)
}

/// No production caller can select this mode through the ordinary binder.
#[cfg(test)]
pub(crate) fn bind_symbolic(
    parsed: &logic::symbolic_string::SymbolicStringFile<'_>,
) -> Result<BindingPlan, String> {
    bind_in_domain(
        &parsed.logic().declarations,
        &BTreeSet::new(),
        || Ok(ImportBindings::default()),
        true,
    )
}

fn bind_in_domain(
    declarations: &[Declaration],
    import_aliases: &BTreeSet<&str>,
    imports: impl FnOnce() -> Result<ImportBindings, String>,
    symbolic_strings: bool,
) -> Result<BindingPlan, String> {
    let mut names = BTreeSet::new();
    let mut proofs = BTreeMap::new();
    let mut theorems = BTreeSet::new();
    for (index, declaration) in declarations.iter().enumerate() {
        let (name, span) = match declaration {
            Declaration::Inductive { name, span, .. }
            | Declaration::Definition { name, span, .. } => (name, *span),
            Declaration::Theorem { name, span, .. } => {
                theorems.insert(name);
                (name, *span)
            }
            Declaration::Proof { name, term, span } => {
                if proofs.insert(name, (index, term, *span)).is_some() {
                    return Err(at(*span, format_args!("duplicate proof for `{name}`")));
                }
                continue;
            }
        };
        if !names.insert(name) {
            return Err(at(span, format_args!("duplicate declaration `{name}`")));
        }
        if import_aliases.contains(name.as_str()) {
            return Err(at(
                span,
                format_args!("declaration `{name}` conflicts with an import"),
            ));
        }
    }
    for declaration in declarations {
        if let Declaration::Proof { name, span, .. } = declaration {
            check_proof_target(name, *span, theorems.contains(name))?;
        }
    }

    let imports = imports()?;
    // The semantic plan must reference one exact import table. Adapters may
    // supply different checked identities, but not duplicate aliases or a
    // constructor whose declaring import is absent.
    let bound_aliases: BTreeSet<_> = imports
        .names
        .iter()
        .map(|imported| imported.alias.as_str())
        .collect();
    if bound_aliases.len() != imports.names.len() || &bound_aliases != import_aliases {
        return Err("checked logic import aliases do not match the binding scope".into());
    }
    let mut binder = Binding {
        symbolic_strings,
        ..Binding::default()
    };
    for (index, imported) in imports.names.iter().enumerate() {
        binder
            .globals
            .insert(&imported.alias, Reference::Import(ImportId(index)));
    }
    for ((id, variant), constructor) in &imports.constructors {
        let owner = imports
            .names
            .get(id.0)
            .ok_or_else(|| format!("missing checked import for constructor `{variant}`"))?;
        binder.register_constructor(
            &owner.alias,
            variant,
            ConstructorRef::Import(*id, variant.clone()),
            constructor.family.clone(),
        );
    }
    let mut bound = Vec::new();
    for (index, declaration) in declarations.iter().enumerate() {
        let id = DeclId(index);
        let (name, params, span) = match declaration {
            Declaration::Inductive {
                name, params, span, ..
            }
            | Declaration::Definition {
                name, params, span, ..
            }
            | Declaration::Theorem {
                name, params, span, ..
            } => (name, params, *span),
            Declaration::Proof { .. } => continue,
        };
        let proof = if matches!(declaration, Declaration::Theorem { .. }) {
            Some(
                proofs
                    .get(name)
                    .ok_or_else(|| at(span, format_args!("missing proof for theorem `{name}`")))?,
            )
        } else {
            None
        };
        let mut scope = Scope::new();
        let params = binder
            .binders(params, &mut scope)
            .map_err(|error| at(span, error))?;
        let kind = match declaration {
            Declaration::Inductive {
                kind, constructors, ..
            } => binder
                .inductive(id, name, kind.as_ref(), constructors, &scope)
                .map_err(|error| at(span, error))?,
            Declaration::Definition { result, body, .. } => {
                let result = binder
                    .term(result, &scope)
                    .map_err(|error| at(span, error))?;
                // Self-reference is admitted only in definition bodies. The
                // authority must still establish termination; binding does not.
                binder.globals.insert(name, Reference::Decl(id));
                let body = binder.term(body, &scope).map_err(|error| at(span, error))?;
                BoundDeclarationKind::Definition { result, body }
            }
            Declaration::Theorem {
                public,
                proposition,
                ..
            } => {
                let &(proof_index, proof, proof_span) = proof.expect("theorem proof association");
                if let Term::ClosedStringEqual(equality) = proposition {
                    // Only the entire singleton private theorem may use this
                    // syntax. Refuse even manually assembled mixed/nested ASTs.
                    if *public
                        || !params.is_empty()
                        || declarations.len() != 2
                        || !import_aliases.is_empty()
                    {
                        return Err(at(
                            span,
                            "closed String equality requires an isolated private theorem",
                        ));
                    }
                    let proof = binder
                        .proof(proof, &scope)
                        .map_err(|error| at(proof_span, error))?;
                    if !matches!(proof, BoundProof::Refl) {
                        return Err(at(
                            proof_span,
                            "held closed String equality admits only a resolved refl proof",
                        ));
                    }
                    let (left, right) = equality.operands();
                    let equality = GroundStringEquality::from_values(
                        GroundValue::String(StringValue::from_str(left.decoded())),
                        GroundValue::String(StringValue::from_str(right.decoded())),
                    )
                    .map_err(|error| {
                        at(
                            span,
                            format_args!("invalid held closed String operands: {error:?}"),
                        )
                    })?;
                    BoundDeclarationKind::ClosedStringTheorem {
                        equality,
                        proof_index,
                        proof_span,
                    }
                } else {
                    let proposition = binder
                        .term(proposition, &scope)
                        .map_err(|error| at(span, error))?;
                    let proof = binder
                        .proof(proof, &scope)
                        .map_err(|error| at(proof_span, error))?;
                    binder.globals.insert(name, Reference::Decl(id));
                    BoundDeclarationKind::Theorem {
                        public: *public,
                        proposition,
                        proof_index,
                        proof_span,
                        proof,
                    }
                }
            }
            Declaration::Proof { .. } => unreachable!(),
        };
        bound.push(BoundDeclaration {
            id,
            name: name.clone(),
            span,
            params,
            kind,
        });
    }
    Ok(BindingPlan {
        symbolic_strings,
        imports,
        declarations: bound,
    })
}

fn check_proof_target(name: &str, span: Span, known: bool) -> Result<(), String> {
    if !known {
        return Err(at(
            span,
            format_args!("proof has no theorem named `{name}`"),
        ));
    }
    Ok(())
}

pub(super) fn declaration_symbol(id: DeclId) -> String {
    format!("mesh_logic_decl_{}", id.0)
}

fn at(span: Span, message: impl Display) -> String {
    format!("source bytes {}..{}: {message}", span.start, span.end)
}

type Scope<'a> = BTreeMap<&'a str, LocalId>;

#[derive(Default)]
struct Binding<'a> {
    symbolic_strings: bool,
    globals: BTreeMap<&'a str, Reference>,
    constructors: BTreeMap<(&'a str, &'a str), (ConstructorRef, Family)>,
    unqualified: BTreeMap<&'a str, Option<&'a str>>,
    next_local: usize,
}

impl<'a> Binding<'a> {
    fn fresh_local(&mut self) -> LocalId {
        let id = LocalId {
            ordinal: self.next_local,
            negative_branch: false,
        };
        self.next_local += 1;
        id
    }

    fn binders(
        &mut self,
        binders: &'a [logic::Binder],
        scope: &mut Scope<'a>,
    ) -> Result<Vec<Binder>, String> {
        let mut result = Vec::new();
        let mut names = BTreeSet::new();
        for binder in binders {
            if !names.insert(binder.name.as_str()) {
                return Err(format!("duplicate binding `{}`", binder.name));
            }
            let ty = self.term(&binder.ty, scope)?;
            let id = self.fresh_local();
            scope.insert(&binder.name, id);
            result.push(Binder { id, ty });
        }
        Ok(result)
    }

    fn inductive(
        &mut self,
        id: DeclId,
        name: &'a str,
        kind: Option<&'a Term>,
        constructors: &'a [logic::Constructor],
        scope: &Scope<'a>,
    ) -> Result<BoundDeclarationKind, String> {
        let kind = kind.map(|kind| self.term(kind, scope)).transpose()?;
        self.globals.insert(name, Reference::Decl(id));
        let mut bound = Vec::new();
        for (ordinal, constructor) in constructors.iter().enumerate() {
            if self
                .constructors
                .contains_key(&(name, constructor.name.as_str()))
            {
                return Err(format!(
                    "duplicate constructor `{name}.{}`",
                    constructor.name
                ));
            }
            let mut scope = scope.clone();
            let fields = self.binders(&constructor.fields, &mut scope)?;
            let result = if let Some(result) = &constructor.result {
                let mut head = result;
                while let Term::Call(function, _) = head {
                    head = function;
                }
                if !matches!(head, Term::Name(parts) if parts.as_slice() == [name])
                    || scope.contains_key(name)
                {
                    return Err(format!(
                        "constructor `{name}.{}` must return `{name}`",
                        constructor.name
                    ));
                }
                Some(self.term(result, &scope)?)
            } else {
                None
            };
            bound.push(BoundConstructor {
                name: constructor.name.clone(),
                fields,
                result,
            });
            self.register_constructor(
                name,
                &constructor.name,
                ConstructorRef::Decl(id, ordinal),
                Family::Decl(id),
            );
        }
        Ok(BoundDeclarationKind::Inductive {
            kind,
            constructors: bound,
        })
    }

    fn register_constructor(
        &mut self,
        owner: &'a str,
        name: &'a str,
        reference: ConstructorRef,
        family: Family,
    ) {
        self.constructors.insert((owner, name), (reference, family));
        self.unqualified
            .entry(name)
            .and_modify(|owner| *owner = None)
            .or_insert(Some(owner));
    }

    fn constructor(&self, parts: &[String]) -> Result<Option<(ConstructorRef, Family)>, String> {
        match parts {
            [name] => match self.unqualified.get(name.as_str()) {
                Some(Some(owner)) => {
                    return Ok(Some(self.constructors[&(*owner, name.as_str())].clone()))
                }
                Some(None) => {
                    return Err(format!(
                        "ambiguous constructor `{name}`; use a qualified name"
                    ))
                }
                None => {}
            },
            [owner, name] => {
                if let Some(constructor) = self.constructors.get(&(owner.as_str(), name.as_str())) {
                    return Ok(Some(constructor.clone()));
                }
                if self.globals.contains_key(owner.as_str()) {
                    return Ok(None);
                }
            }
            _ => {}
        }
        Ok(builtin_constructor(&parts.join(".")).map(|(family, tag)| {
            (
                ConstructorRef::Builtin(family, tag),
                Family::Builtin(family),
            )
        }))
    }

    fn require_constructor(&self, parts: &[String]) -> Result<(ConstructorRef, Family), String> {
        self.constructor(parts)?
            .ok_or_else(|| format!("unknown logic constructor `{}`", parts.join(".")))
    }

    fn resolve(&self, parts: &[String], scope: &Scope<'_>) -> Result<Reference, String> {
        if let [name] = parts {
            if let Some(local) = scope.get(name.as_str()) {
                return Ok(Reference::Local(*local));
            }
            if let Some(global) = self.globals.get(name.as_str()) {
                return Ok(global.clone());
            }
        }
        let name = parts.join(".");
        if let Some((constructor, _)) = self.constructor(parts)? {
            return Ok(Reference::Constructor(constructor));
        }
        if let [owner, _, ..] = parts {
            if self.globals.contains_key(owner.as_str()) {
                return Err(format!("unknown logic name `{name}`"));
            }
        }
        if self.symbolic_strings && name == "String" {
            return Ok(Reference::Builtin(BuiltinValue::String));
        }
        BuiltinValue::from_name(&name)
            .map(Reference::Builtin)
            .ok_or_else(|| format!("unknown logic name `{name}`"))
    }

    fn term(&mut self, term: &'a Term, scope: &Scope<'a>) -> Result<BoundTerm, String> {
        use BoundTerm as B;
        let symbolic_strings = self.symbolic_strings;
        let mut boxed = |term| self.term(term, scope).map(Box::new);
        Ok(match term {
            Term::Name(parts) => B::Name(self.resolve(parts, scope)?),
            Term::Nat(value) => B::Nat(*value),
            Term::Bool(value) => B::Bool(*value),
            Term::StringLiteral(literal) if symbolic_strings => B::StringLiteral {
                value: StringLiteral::from_bytes(literal.decoded().as_bytes()).map_err(|_| {
                    at(literal.span(), "held String literal exceeds the byte limit")
                })?,
                span: literal.span(),
            },
            Term::StringLiteral(_) => {
                return Err("symbolic String literal is not source-admitted".into())
            }
            Term::ClosedStringEqual(_) => {
                return Err("closed String equality is not a general logic term".into())
            }
            Term::Call(function, arguments) => B::Call(
                boxed(function)?,
                arguments
                    .iter()
                    .map(|arg| self.term(arg, scope))
                    .collect::<Result<_, _>>()?,
            ),
            Term::Binary(operator, left, right) => {
                B::Binary(operator.clone(), boxed(left)?, boxed(right)?)
            }
            Term::Forall(binder, body)
            | Term::Exists(binder, body)
            | Term::Lambda(binder, body) => {
                let ty = self.term(&binder.ty, scope)?;
                let id = self.fresh_local();
                let mut inner = scope.clone();
                inner.insert(&binder.name, id);
                let body = Box::new(self.term(body, &inner)?);
                let binder = Box::new(Binder { id, ty });
                match term {
                    Term::Forall(..) => B::Forall(binder, body),
                    Term::Exists(..) => B::Exists(binder, body),
                    Term::Lambda(..) => B::Lambda(binder, body),
                    _ => unreachable!(),
                }
            }
            Term::Annotate(value, ty) => B::Annotate(boxed(value)?, boxed(ty)?),
            Term::Let(binder, value, body) => {
                let value = boxed(value)?;
                let ty = self.term(&binder.ty, scope)?;
                let id = self.fresh_local();
                let mut inner = scope.clone();
                inner.insert(&binder.name, id);
                B::Let(
                    Box::new(Binder { id, ty }),
                    value,
                    Box::new(self.term(body, &inner)?),
                )
            }
            Term::Pair(left, right) => B::Pair(boxed(left)?, boxed(right)?),
            Term::If(condition, yes, no) => B::If(boxed(condition)?, boxed(yes)?, boxed(no)?),
            Term::Match(subject, arms) => {
                if arms.is_empty() {
                    return Err("match requires at least one arm".into());
                }
                let subject = boxed(subject)?;
                let mut bound = Vec::new();
                for arm in arms {
                    let mut branch = scope.clone();
                    let pattern = self.pattern(&arm.pattern, &mut branch)?;
                    bound.push(BoundArm {
                        pattern,
                        body: self.term(&arm.body, &branch)?,
                    });
                }
                B::Match(subject, bound)
            }
        })
    }

    fn pattern(
        &mut self,
        pattern: &'a Pattern,
        scope: &mut Scope<'a>,
    ) -> Result<BoundPattern, String> {
        Ok(match pattern {
            Pattern::Constructor(parts, bindings) => BoundPattern::Constructor(
                self.require_constructor(parts)?.0,
                self.pattern_bindings(bindings, scope)?,
            ),
            Pattern::Wildcard => BoundPattern::Wildcard,
            Pattern::Bool(value) => BoundPattern::Bool(*value),
            Pattern::Nat(value) => BoundPattern::Nat(*value),
        })
    }

    fn pattern_bindings(
        &mut self,
        bindings: &'a [String],
        scope: &mut Scope<'a>,
    ) -> Result<Vec<Option<LocalId>>, String> {
        let mut result = Vec::new();
        let mut names = BTreeSet::new();
        for name in bindings {
            if name == "_" {
                result.push(None);
                continue;
            }
            if !names.insert(name) {
                return Err(format!("duplicate pattern binding `{name}`"));
            }
            let local = self.fresh_local();
            scope.insert(name, local);
            result.push(Some(local));
        }
        Ok(result)
    }

    fn proof(&mut self, proof: &'a Proof, scope: &Scope<'a>) -> Result<BoundProof, String> {
        use BoundProof as B;
        Ok(match proof {
            Proof::Refl => B::Refl,
            Proof::Goal => B::Goal,
            Proof::Exact(term) => B::Exact(self.term(term, scope)?),
            Proof::Intro(name, rest) => {
                let local = self.fresh_local();
                let mut inner = scope.clone();
                inner.insert(name, local);
                B::Intro(local, Box::new(self.proof(rest, &inner)?))
            }
            Proof::Split(left, right) => B::Split(
                Box::new(self.proof(left, scope)?),
                Box::new(self.proof(right, scope)?),
            ),
            Proof::Witness(term, rest) => {
                B::Witness(self.term(term, scope)?, Box::new(self.proof(rest, scope)?))
            }
            Proof::Cases(variable, arms) => {
                let (subject, remaining) = proof_subject(variable, scope)?;
                let mut bound = Vec::new();
                for arm in arms {
                    let mut branch = remaining.clone();
                    let pattern = self.pattern(&arm.pattern, &mut branch)?;
                    bound.push(BoundArm {
                        pattern,
                        body: self.proof(&arm.body, &branch)?,
                    });
                }
                B::Cases(subject, bound)
            }
            Proof::Induction(variable, arms) => self.induction(variable, arms, scope)?,
            Proof::Rewrite(term, rest) => {
                B::Rewrite(self.term(term, scope)?, Box::new(self.proof(rest, scope)?))
            }
            Proof::Branch(condition, yes_name, yes, no_name, no) => {
                let positive = self.fresh_local();
                let negative = LocalId {
                    negative_branch: true,
                    ..positive
                };
                let condition = self.term(condition, scope)?;
                let mut branch = scope.clone();
                branch.insert(yes_name, positive);
                let yes = Box::new(self.proof(yes, &branch)?);
                let mut branch = scope.clone();
                branch.insert(no_name, negative);
                B::Branch {
                    condition,
                    positive: (positive, yes),
                    negative: (negative, Box::new(self.proof(no, &branch)?)),
                }
            }
            Proof::Change(goal, rest) => {
                B::Change(self.term(goal, scope)?, Box::new(self.proof(rest, scope)?))
            }
            Proof::Unfold(name, rest) => B::Unfold(
                self.resolve(name, scope)?,
                Box::new(self.proof(rest, scope)?),
            ),
            Proof::Left(rest) => B::Left(Box::new(self.proof(rest, scope)?)),
            Proof::Right(rest) => B::Right(Box::new(self.proof(rest, scope)?)),
        })
    }

    fn induction(
        &mut self,
        variable: &str,
        arms: &'a [logic::Arm<Proof>],
        scope: &Scope<'a>,
    ) -> Result<BoundProof, String> {
        if arms.is_empty() {
            return Err("induction requires at least one arm".into());
        }
        let (subject, remaining) = proof_subject(variable, scope)?;
        let mut family = None;
        let mut branches = Vec::new();
        for arm in arms {
            let (constructor, bindings) = match &arm.pattern {
                Pattern::Constructor(parts, bindings) => (Some(self.require_constructor(parts)?), bindings.as_slice()),
                Pattern::Bool(value) => (Some((ConstructorRef::Builtin("Bool", if *value { "true" } else { "false" }), Family::Builtin("Bool"))), &[][..]),
                Pattern::Nat(0) => (Some((ConstructorRef::Builtin("Nat", "zero"), Family::Builtin("Nat"))), &[][..]),
                Pattern::Nat(_) => return Err("induction requires a constructor pattern; use `Nat.succ` for positive naturals".into()),
                Pattern::Wildcard => (None, &[][..]),
            };
            let reference = if let Some((reference, owner)) = constructor {
                if family.as_ref().is_some_and(|family| family != &owner) {
                    return Err("induction arms must use constructors from the same type".into());
                }
                family.get_or_insert(owner);
                Some(reference)
            } else {
                None
            };
            branches.push((reference, bindings));
        }
        let mut bound = Vec::new();
        for (arm, (reference, bindings)) in arms.iter().zip(branches) {
            let mut branch = remaining.clone();
            let pattern = if let Some(reference) = reference {
                BoundPattern::Constructor(reference, self.pattern_bindings(bindings, &mut branch)?)
            } else {
                BoundPattern::Wildcard
            };
            bound.push(BoundArm {
                pattern,
                body: self.proof(&arm.body, &branch)?,
            });
        }
        Ok(BoundProof::Induction(subject, bound))
    }
}

fn proof_subject<'a>(variable: &str, scope: &Scope<'a>) -> Result<(LocalId, Scope<'a>), String> {
    let subject = *scope
        .get(variable)
        .ok_or_else(|| format!("unknown proof binding `{variable}`"))?;
    let mut remaining = scope.clone();
    remaining.remove(variable);
    Ok((subject, remaining))
}

pub(crate) fn builtin_constructor(name: &str) -> Option<(&'static str, &'static str)> {
    let (family, tag) = match name {
        "List.nil" | "List.Nil" | "nil" | "Nil" => ("List", "nil"),
        "List.cons" | "List.Cons" | "cons" | "Cons" => ("List", "cons"),
        "Nat.zero" | "Nat.Zero" | "Zero" => ("Nat", "zero"),
        "Nat.succ" | "Nat.Succ" | "Succ" => ("Nat", "succ"),
        "Bool.false" => ("Bool", "false"),
        "Bool.true" => ("Bool", "true"),
        "And.intro" => ("And", "intro"),
        "Or.inl" => ("Or", "inl"),
        "Or.inr" => ("Or", "inr"),
        "Exists.intro" => ("Exists", "intro"),
        "Eq.refl" => ("Eq", "refl"),
        "True.intro" => ("True", "intro"),
        "Unit.unit" => ("Unit", "unit"),
        "Prod.mk" => ("Prod", "mk"),
        "Sigma.mk" => ("Sigma", "mk"),
        "Subtype.mk" => ("Subtype", "mk"),
        "List.Pairwise.nil" => ("List.Pairwise", "nil"),
        "List.Pairwise.cons" => ("List.Pairwise", "cons"),
        "List.Perm.cons" => ("List.Perm", "cons"),
        "List.Perm.swap" => ("List.Perm", "swap"),
        "List.Perm.trans" => ("List.Perm", "trans"),
        _ => return None,
    };
    Some((family, tag))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuiltinValue {
    Type,
    Prop,
    Nat,
    Int,
    Bool,
    String,
    List,
    Unit,
    Empty,
    Prod,
    Sigma,
    SigmaFst,
    SigmaSnd,
    Subtype,
    SubtypeVal,
    SubtypeProperty,
    True,
    False,
    And,
    Or,
    Eq,
    Not,
    Congr,
    EqSymm,
    EqTrans,
    AndLeft,
    AndRight,
    FalseElim,
    EmptyElim,
    ListAppend,
    ListLength,
    ListPairwise,
    ListPairwiseOfCons,
    ListRelOfPairwiseCons,
    ListPerm,
    ListPermRefl,
    ListPermMemIff,
    ListMem,
    ListEqOrMemOfMemCons,
    IffMp,
    IffMpr,
    Mt,
    IteEqLeft,
    IteEqRight,
    BitVecSle,
    BitVecSleIffToIntLe,
    IntLeTrans,
    IntLeOfNotLe,
    ProdFst,
    ProdSnd,
}

impl BuiltinValue {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Type" => Self::Type,
            "Prop" => Self::Prop,
            "Nat" => Self::Nat,
            "Int" => Self::Int,
            "Bool" => Self::Bool,
            "List" => Self::List,
            "Unit" => Self::Unit,
            "Empty" => Self::Empty,
            "Prod" => Self::Prod,
            "Sigma" => Self::Sigma,
            "Sigma.fst" => Self::SigmaFst,
            "Sigma.snd" => Self::SigmaSnd,
            "Subtype" => Self::Subtype,
            "Subtype.val" => Self::SubtypeVal,
            "Subtype.property" => Self::SubtypeProperty,
            "True" => Self::True,
            "False" => Self::False,
            "And" => Self::And,
            "Or" => Self::Or,
            "Eq" => Self::Eq,
            "Not" => Self::Not,
            "congr" => Self::Congr,
            "Eq.symm" => Self::EqSymm,
            "Eq.trans" => Self::EqTrans,
            "And.left" => Self::AndLeft,
            "And.right" => Self::AndRight,
            "False.elim" => Self::FalseElim,
            "Empty.elim" => Self::EmptyElim,
            "List.append" => Self::ListAppend,
            "List.length" => Self::ListLength,
            "List.Pairwise" => Self::ListPairwise,
            "List.Pairwise.of_cons" => Self::ListPairwiseOfCons,
            "List.rel_of_pairwise_cons" => Self::ListRelOfPairwiseCons,
            "List.Perm" => Self::ListPerm,
            "List.Perm.refl" => Self::ListPermRefl,
            "List.Perm.mem_iff" => Self::ListPermMemIff,
            "List.Mem" => Self::ListMem,
            "List.eq_or_mem_of_mem_cons" => Self::ListEqOrMemOfMemCons,
            "Iff.mp" => Self::IffMp,
            "Iff.mpr" => Self::IffMpr,
            "mt" => Self::Mt,
            "ite_eq_left" => Self::IteEqLeft,
            "ite_eq_right" => Self::IteEqRight,
            "BitVec.sle" => Self::BitVecSle,
            "BitVec.sle_iff_toInt_le" => Self::BitVecSleIffToIntLe,
            "Int.le_trans" => Self::IntLeTrans,
            "Int.le_of_not_le" => Self::IntLeOfNotLe,
            "Prod.fst" => Self::ProdFst,
            "Prod.snd" => Self::ProdSnd,
            _ => return None,
        })
    }
}
