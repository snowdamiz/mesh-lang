//! Checked lexical facts for the narrow direct List.any predicate source slice.
//! This module neither examines MIR nor grants verification/model admission.

use mesh_parser::ast::expr::{CallExpr, Expr, FieldAccess, NameRef};
use mesh_parser::ast::item::{FnDef, LetBinding};
use mesh_parser::ast::pat::Pattern;
use mesh_parser::{AstNode, Parse, SyntaxKind, SyntaxNode};
use rowan::TextRange;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ty::{Scheme, Ty};
use crate::unify::InferCtx;
use crate::TypeckResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    FunctionParameter(usize),
    ClosureParameter(usize),
    NamedLet,
    TupleLet(usize),
}

/// All ranges are in the one independently parsed and checked source file.
/// Lexical scope is a source owner, not a MIR name or native slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingSite {
    pub declaration: TextRange,
    pub owner: TextRange,
    pub scope: TextRange,
    pub kind: BindingKind,
}

#[derive(Clone, Debug)]
pub struct CheckedBinding {
    pub site: BindingSite,
    pub name: String,
    pub ty: Ty,
    monomorphic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckedReference {
    pub reference: TextRange,
    pub declaration: TextRange,
}

#[derive(Default)]
pub struct LexicalProvenance {
    enabled: bool,
    // None is deliberately sticky when a repeated visit disagrees. Missing
    // metadata, an unsupported binder or a rechecked ambiguous range is
    // not authority for an exact lexical capture.
    bindings: FxHashMap<TextRange, Option<CheckedBinding>>,
    references: FxHashMap<TextRange, Option<TextRange>>,
    list_any: FxHashMap<TextRange, bool>,
}

fn exact_type(left: &Ty, right: &Ty) -> bool {
    left == right
        && match (left, right) {
            (Ty::Con(left), Ty::Con(right)) => left.display_prefix == right.display_prefix,
            _ => left
                .parts()
                .zip(right.parts())
                .all(|(left, right)| exact_type(left, right)),
        }
}

impl LexicalProvenance {
    pub(crate) fn for_parse(parse: &Parse) -> Self {
        Self {
            enabled: parse.syntax().descendants().filter_map(FieldAccess::cast).any(|field| {
                matches!(field.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("List"))
                    && field.field().is_some_and(|token| token.text() == "any")
            }),
            ..Self::default()
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn record_binding(&mut self, site: BindingSite, name: &str, scheme: &Scheme) {
        let binding = CheckedBinding {
            site,
            name: name.to_owned(),
            ty: scheme.ty.clone(),
            monomorphic: scheme.vars.is_empty(),
        };
        let entry = self
            .bindings
            .entry(site.declaration)
            .or_insert_with(|| Some(binding.clone()));
        if entry.as_ref().is_some_and(|old| {
            old.site != site
                || old.name != name
                || old.monomorphic != binding.monomorphic
                || !exact_type(&old.ty, &binding.ty)
        }) {
            *entry = None;
        }
    }

    pub(crate) fn record_reference(&mut self, range: TextRange, declaration: Option<TextRange>) {
        if !self.enabled {
            return;
        }
        let entry = self.references.entry(range).or_insert(declaration);
        if *entry != declaration {
            *entry = None;
        }
    }

    pub(crate) fn record_list_any(&mut self, range: TextRange, unshadowed_builtin: bool) {
        // A conflicting or shadowed visit is sticky, just as for local
        // binding identities.
        self.list_any
            .entry(range)
            .and_modify(|prior| *prior &= unshadowed_builtin)
            .or_insert(unshadowed_builtin);
    }

    pub(crate) fn resolve_types(&mut self, ctx: &mut InferCtx) {
        for binding in self.bindings.values_mut().filter_map(Option::as_mut) {
            binding.ty = ctx.resolve(binding.ty.clone());
        }
    }
}

/// Source-only receipt. Order is the first lexical occurrence of each
/// distinct captured declaration, not a name-sorted or MIR-derived order.
#[derive(Debug)]
pub struct CheckedListAnyPredicate {
    call: TextRange,
    closure: TextRange,
    parameter: CheckedBinding,
    pattern: [CheckedBinding; 2],
    references: Vec<CheckedReference>,
    captures: Vec<CheckedBinding>,
}

impl CheckedListAnyPredicate {
    pub fn call(&self) -> TextRange {
        self.call
    }

    pub fn closure(&self) -> TextRange {
        self.closure
    }

    pub fn parameter(&self) -> &CheckedBinding {
        &self.parameter
    }

    pub fn pattern(&self) -> &[CheckedBinding; 2] {
        &self.pattern
    }

    pub fn references(&self) -> &[CheckedReference] {
        &self.references
    }

    pub fn captures(&self) -> &[CheckedBinding] {
        &self.captures
    }

    /// Check a proposed ordered source reference inventory. This is not
    /// sufficient to bind a closure or admit a generated MIR function.
    pub fn require_reference_order(
        &self,
        candidate: &[CheckedReference],
    ) -> Result<(), &'static str> {
        if candidate == self.references.as_slice() {
            Ok(())
        } else {
            Err("List.any predicate reference order or identity disagrees")
        }
    }
}

type Failure = &'static str;

struct SourceBinding {
    site: BindingSite,
    name: String,
    ty: Ty,
}

fn checked_type<'a>(checked: &'a TypeckResult, node: &SyntaxNode) -> Result<&'a Ty, Failure> {
    checked
        .types
        .get(&node.text_range())
        .ok_or("missing independently checked lexical type")
}

fn binding_fact(checked: &TypeckResult, source: &SourceBinding) -> Result<CheckedBinding, Failure> {
    let binding = checked
        .lexical_provenance
        .bindings
        .get(&source.site.declaration)
        .and_then(Option::as_ref)
        .ok_or("missing or ambiguous checked lexical declaration")?;
    if binding.site != source.site
        || binding.name != source.name
        || !binding.monomorphic
        || !exact_type(&binding.ty, &source.ty)
        || binding.ty.has_type_vars()
    {
        return Err("checked lexical declaration identity or type disagrees");
    }
    Ok(binding.clone())
}

fn checked_reference(
    checked: &TypeckResult,
    reference: &NameRef,
    source: &SourceBinding,
) -> Result<(CheckedBinding, CheckedReference), Failure> {
    let range = reference.syntax().text_range();
    let binding = binding_fact(checked, source)?;
    if reference.text().as_deref() != Some(source.name.as_str())
        || checked.function_references.contains_key(&range)
        || checked.lexical_provenance.references.get(&range) != Some(&Some(source.site.declaration))
        || !exact_type(checked_type(checked, reference.syntax())?, &binding.ty)
    {
        return Err("checked lexical reference identity or type disagrees");
    }
    Ok((
        binding,
        CheckedReference {
            reference: range,
            declaration: source.site.declaration,
        },
    ))
}

// Only direct named lets and flat tuple lets are in the source slice. No
// case/loop/pattern-parameter binder is silently treated as an ambient name.
fn let_bindings(
    checked: &TypeckResult,
    binding: &LetBinding,
    block: TextRange,
) -> Result<Vec<SourceBinding>, Failure> {
    let owner = binding.syntax().text_range();
    let init = binding
        .initializer()
        .ok_or("missing checked let initializer")?;
    let init_ty = checked_type(checked, init.syntax())?;
    if let Some(pattern) = binding.pattern() {
        let Pattern::Tuple(tuple) = pattern else {
            return Err("unsupported lexical binder shape");
        };
        let Ty::Tuple(items) = checked_type(checked, tuple.syntax())? else {
            return Err("missing checked tuple binder type");
        };
        let parts: Vec<_> = tuple.patterns().collect();
        if parts.len() != items.len() || !exact_type(init_ty, &Ty::Tuple(items.clone())) {
            return Err("checked lexical tuple binding type disagrees");
        }
        let mut bindings = Vec::new();
        for (index, (part, ty)) in parts.iter().zip(items).enumerate() {
            match part {
                Pattern::Ident(ident) => {
                    let name = ident
                        .name()
                        .ok_or("missing tuple binding name")?
                        .text()
                        .to_owned();
                    if bindings.iter().any(|b: &SourceBinding| b.name == name)
                        || !exact_type(checked_type(checked, ident.syntax())?, ty)
                    {
                        return Err("ambiguous or inconsistent tuple binder");
                    }
                    bindings.push(SourceBinding {
                        site: BindingSite {
                            declaration: ident.syntax().text_range(),
                            owner,
                            scope: block,
                            kind: BindingKind::TupleLet(index),
                        },
                        name,
                        ty: ty.clone(),
                    });
                }
                Pattern::Wildcard(_) => (),
                _ => return Err("unsupported lexical binder shape"),
            }
        }
        Ok(bindings)
    } else {
        let name = binding
            .name()
            .and_then(|name| name.text())
            .ok_or("missing named let binder")?;
        if !exact_type(checked_type(checked, binding.syntax())?, init_ty) {
            return Err("checked named let type disagrees");
        }
        Ok(vec![SourceBinding {
            site: BindingSite {
                declaration: owner,
                owner,
                scope: block,
                kind: BindingKind::NamedLet,
            },
            name,
            ty: init_ty.clone(),
        }])
    }
}

// Reconstruct only the syntactic visibility corridor of the direct call.
// Compare every used binding with the checker's actual scope lookup. In
// particular a binder from another branch, a later let, or a different
// function cannot masquerade as a same-name/same-ABI lexical value.
fn ambient_bindings(
    checked: &TypeckResult,
    call: &CallExpr,
) -> Result<Vec<SourceBinding>, Failure> {
    let mut visible = Vec::new();
    let mut child = call.syntax().clone();
    loop {
        let parent = child
            .parent()
            .ok_or("List.any lacks an ordinary function owner")?;
        match parent.kind() {
            SyntaxKind::BLOCK => {
                for sibling in parent
                    .children()
                    .take_while(|node| node != &child)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    if let Some(binding) = LetBinding::cast(sibling) {
                        visible.extend(let_bindings(checked, &binding, parent.text_range())?);
                    }
                }
            }
            SyntaxKind::BINARY_EXPR | SyntaxKind::IF_EXPR | SyntaxKind::ELSE_BRANCH => (),
            SyntaxKind::LET_BINDING => {
                let binding = LetBinding::cast(parent.clone()).ok_or("invalid let owner")?;
                if !binding
                    .initializer()
                    .is_some_and(|init| init.syntax() == &child)
                {
                    return Err("List.any is not in a checked let initializer");
                }
            }
            SyntaxKind::FN_DEF => {
                let function = FnDef::cast(parent.clone()).ok_or("invalid function owner")?;
                let owner = parent.text_range();
                if !parent
                    .parent()
                    .is_some_and(|root| root.kind() == SyntaxKind::SOURCE_FILE)
                    || function.guard().is_some()
                    || function.native_decl().is_some()
                    || function.export_decl().is_some()
                    || parent.children().any(|node| {
                        matches!(
                            node.kind(),
                            SyntaxKind::GENERIC_PARAM_LIST | SyntaxKind::WHERE_CLAUSE
                        )
                    })
                    || !function.body().is_some_and(|body| body.syntax() == &child)
                {
                    return Err("unsupported List.any function owner");
                }
                let Ty::Fun(params, result) = checked_type(checked, &parent)? else {
                    return Err("missing checked function signature");
                };
                if result.has_type_vars() || params.iter().any(Ty::has_type_vars) {
                    return Err("unresolved List.any function owner");
                }
                let parameters: Vec<_> = function
                    .param_list()
                    .ok_or("missing function parameters")?
                    .params()
                    .collect();
                if parameters.len() != params.len() {
                    return Err("checked function parameter arity disagrees");
                }
                let mut names = FxHashSet::default();
                for (index, (parameter, ty)) in parameters.iter().zip(params).enumerate() {
                    let name = parameter
                        .name()
                        .ok_or("unsupported function parameter binder")?
                        .text()
                        .to_owned();
                    if parameter.pattern().is_some()
                        || parameter.is_self()
                        || parameter.ownership_modifier().is_some()
                        || !names.insert(name.clone())
                    {
                        return Err("unsupported or ambiguous function parameter binder");
                    }
                    visible.push(SourceBinding {
                        site: BindingSite {
                            declaration: parameter.syntax().text_range(),
                            owner,
                            scope: owner,
                            kind: BindingKind::FunctionParameter(index),
                        },
                        name,
                        ty: ty.clone(),
                    });
                }
                return Ok(visible);
            }
            _ => return Err("unsupported List.any lexical owner"),
        }
        child = parent;
    }
}

fn name_reference(expression: &Expr) -> Result<&NameRef, Failure> {
    match expression {
        Expr::NameRef(name) => Ok(name),
        _ => Err("expected a direct lexical name reference"),
    }
}

fn binary(expression: &Expr, operators: &[SyntaxKind]) -> Result<(Expr, Expr), Failure> {
    let Expr::BinaryExpr(binary) = expression else {
        return Err("unsupported List.any predicate expression");
    };
    if !binary.op().is_some_and(|op| operators.contains(&op.kind())) {
        return Err("unsupported List.any predicate operator");
    }
    Ok((
        binary.lhs().ok_or("missing predicate left operand")?,
        binary.rhs().ok_or("missing predicate right operand")?,
    ))
}

fn capture_operand(
    checked: &TypeckResult,
    expression: &Expr,
    expected: &Ty,
    ambient: &[SourceBinding],
    locals: &[SourceBinding],
) -> Result<(CheckedBinding, CheckedReference), Failure> {
    if !exact_type(checked_type(checked, expression.syntax())?, expected) {
        return Err("List.any predicate operand type disagrees");
    }
    let (name, field) = match expression {
        Expr::NameRef(name) => (name.clone(), None),
        Expr::FieldAccess(access) => {
            let Some(Expr::NameRef(base)) = access.base() else {
                return Err("unsupported List.any capture field base");
            };
            (
                base,
                Some(access.field().ok_or("missing List.any capture field")?),
            )
        }
        _ => return Err("unsupported List.any capture operand"),
    };
    let text = name.text().ok_or("missing List.any capture name")?;
    if locals.iter().any(|local| local.name == text) {
        return Err("List.any capture operand is locally bound");
    }
    let source = ambient
        .iter()
        .find(|candidate| candidate.name == text)
        .ok_or("List.any capture lacks a visible lexical binder")?;
    let (binding, reference) = checked_reference(checked, &name, source)?;
    if let Some(field) = field {
        // Only ordinary, non-resource nominal field projection is in this
        // source receipt. Selected nominal layout and native representation
        // are still obligations of the future verifier adapter.
        let con = match &binding.ty {
            Ty::Con(con) => con,
            Ty::App(head, args) if args.is_empty() => match head.as_ref() {
                Ty::Con(con) => con,
                _ => return Err("unsupported List.any capture nominal"),
            },
            _ => return Err("unsupported List.any capture nominal"),
        };
        let registry = &checked.type_registry;
        let def = registry
            .struct_defs
            .get(&con.name)
            .ok_or("unresolved List.any capture nominal")?;
        if con.indexed_origin.is_some()
            || !def.generic_params.is_empty()
            || def.schema.is_some()
            || registry.resource_types.contains(&con.name)
            || registry.plaintext_types.contains(&con.name)
            || !def
                .fields
                .iter()
                .any(|(name, ty)| name == field.text() && exact_type(ty, expected))
        {
            return Err("unsupported List.any capture field identity");
        }
    } else if !exact_type(&binding.ty, expected) {
        return Err("List.any scalar capture type disagrees");
    }
    Ok((binding, reference))
}

// Independently refuse any ambiguous use of the namespace spelling in
// this narrow source slice. Only qualified references and type annotations
// can mention List; all other occurrences (including top-level declarations,
// branch-local lets, import names, and unsupported binders) fail closed.
// Ordinary inference's branch environment is intentionally not changed.
fn source_list_namespace_unshadowed(parse: &Parse) -> bool {
    parse
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == "List")
        .all(|token| {
            let Some(node) = token.parent() else {
                return false;
            };
            node.ancestors()
                .any(|ancestor| ancestor.kind() == SyntaxKind::TYPE_ANNOTATION)
                || (node.kind() == SyntaxKind::NAME_REF
                    && node
                        .parent()
                        .and_then(FieldAccess::cast)
                        .is_some_and(|access| {
                            matches!(access.base(), Some(Expr::NameRef(base)) if base.syntax() == &node)
                        }))
        })
}

/// Validate the two actual retry-cache predicate source shapes: a direct
/// builtin List.any with a literal one-parameter closure, destructuring a
/// (String, Int) pair once, then conjunctive comparisons of the two local
/// fields with captured scalars or ordinary nominal field projections.
/// Everything else is outside the source-provenance slice.
pub fn checked_list_any_predicate(
    parse: &Parse,
    checked: &TypeckResult,
    call_range: TextRange,
) -> Result<CheckedListAnyPredicate, &'static str> {
    if !parse.errors().is_empty() || !checked.errors.is_empty() {
        return Err("List.any provenance needs error-free checked source");
    }
    let mut calls = parse
        .syntax()
        .descendants()
        .filter_map(CallExpr::cast)
        .filter(|call| call.syntax().text_range() == call_range);
    let call = calls.next().ok_or("missing exact List.any source call")?;
    if calls.next().is_some() {
        return Err("ambiguous List.any source call");
    }
    let Some(Expr::FieldAccess(callee)) = call.callee() else {
        return Err("List.any requires a direct checked qualified call");
    };
    let callee_range = callee.syntax().text_range();
    if !matches!(callee.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("List"))
        || !callee.field().is_some_and(|field| field.text() == "any")
        || checked.lexical_provenance.list_any.get(&callee_range) != Some(&true)
        || checked.function_references.contains_key(&callee_range)
        || checked.qualified_modules.contains_key("List")
        || call.trailing_closure().is_some()
    {
        return Err("List.any requires a direct checked builtin identity");
    }
    if !source_list_namespace_unshadowed(parse) {
        return Err("shadowed or ambiguous List.any source namespace");
    }
    let args = call.args();
    let [list, Expr::ClosureExpr(closure)] = args.as_slice() else {
        return Err("List.any requires an inline predicate closure");
    };
    if closure.matches_arguments() || closure.syntax().kind() != SyntaxKind::CLOSURE_EXPR {
        return Err("unsupported List.any predicate closure shape");
    }
    let pair = Ty::Tuple(vec![Ty::string(), Ty::int()]);
    let predicate = Ty::fun(vec![pair.clone()], Ty::bool());
    let list_ty = Ty::list(pair.clone());
    if !exact_type(checked_type(checked, list.syntax())?, &list_ty)
        || !exact_type(checked_type(checked, closure.syntax())?, &predicate)
        || !exact_type(checked_type(checked, call.syntax())?, &Ty::bool())
        || !exact_type(
            checked_type(checked, callee.syntax())?,
            &Ty::fun(vec![list_ty, predicate], Ty::bool()),
        )
    {
        return Err("checked List.any predicate signature disagrees");
    }

    let params: Vec<_> = closure
        .param_list()
        .ok_or("missing predicate parameter")?
        .params()
        .collect();
    let [param] = params.as_slice() else {
        return Err("unsupported List.any predicate parameter arity");
    };
    let owner = closure.syntax().text_range();
    if param.is_self() || param.pattern().is_some() || param.ownership_modifier().is_some() {
        return Err("unsupported List.any predicate parameter binder");
    }
    let parameter = SourceBinding {
        site: BindingSite {
            declaration: param.syntax().text_range(),
            owner,
            scope: owner,
            kind: BindingKind::ClosureParameter(0),
        },
        name: param
            .name()
            .ok_or("missing predicate parameter name")?
            .text()
            .to_owned(),
        ty: pair,
    };

    let body = closure.body().ok_or("missing predicate body")?;
    let children: Vec<_> = body.syntax().children().collect();
    let [declaration, expression] = children.as_slice() else {
        return Err("unsupported List.any predicate body shape");
    };
    let declaration =
        LetBinding::cast(declaration.clone()).ok_or("missing predicate tuple destructuring")?;
    let expression = Expr::cast(expression.clone()).ok_or("missing predicate result expression")?;
    if !matches!(declaration.pattern(), Some(Pattern::Tuple(_))) {
        return Err("unsupported predicate destructuring");
    }
    let init = declaration
        .initializer()
        .ok_or("missing predicate destructuring initializer")?;
    let (parameter_fact, parameter_reference) =
        checked_reference(checked, name_reference(&init)?, &parameter)?;
    let locals = let_bindings(checked, &declaration, body.syntax().text_range())?;
    let [first, second] = locals.as_slice() else {
        return Err("unsupported predicate tuple binder arity");
    };
    if first.site.kind != BindingKind::TupleLet(0)
        || second.site.kind != BindingKind::TupleLet(1)
        || !exact_type(&first.ty, &Ty::string())
        || !exact_type(&second.ty, &Ty::int())
    {
        return Err("checked List.any tuple binder types disagree");
    }
    let pattern = [
        binding_fact(checked, first)?,
        binding_fact(checked, second)?,
    ];
    let ambient = ambient_bindings(checked, &call)?;
    let (first_test, second_test) = binary(&expression, &[SyntaxKind::AMP_AMP])?;
    if ![&expression, &first_test, &second_test].iter().all(|expr| {
        checked_type(checked, expr.syntax()).is_ok_and(|ty| exact_type(ty, &Ty::bool()))
    }) {
        return Err("checked List.any predicate boolean type disagrees");
    }

    let mut references = vec![parameter_reference];
    let mut captures: Vec<CheckedBinding> = Vec::new();
    for (test, ops, local) in [
        (&first_test, &[SyntaxKind::EQ_EQ][..], first),
        (
            &second_test,
            &[SyntaxKind::EQ_EQ, SyntaxKind::GT_EQ][..],
            second,
        ),
    ] {
        let (lhs, rhs) = binary(test, ops)?;
        let (_, local_reference) = checked_reference(checked, name_reference(&lhs)?, local)?;
        references.push(local_reference);
        // The parameter itself is also a local, even when a later tuple
        // binder shadows it; never turn a closure-local name into a capture.
        if matches!(&rhs, Expr::NameRef(name) if name.text().as_deref() == Some(parameter.name.as_str()))
            || matches!(&rhs, Expr::FieldAccess(access) if matches!(access.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some(parameter.name.as_str())))
        {
            return Err("List.any capture operand is the predicate parameter");
        }
        let (capture, occurrence) = capture_operand(checked, &rhs, &local.ty, &ambient, &locals)?;
        references.push(occurrence);
        if !captures
            .iter()
            .any(|existing| existing.site.declaration == capture.site.declaration)
        {
            captures.push(capture);
        }
    }

    // Independently account for every reference in the closure, including
    // the tuple initializer. Neither missing nor surplus checker records
    // nor an independently parsed extra name can disappear in the receipt.
    let written: Vec<_> = closure
        .syntax()
        .descendants()
        .filter_map(NameRef::cast)
        .map(|name| name.syntax().text_range())
        .collect();
    if written
        != references
            .iter()
            .map(|reference| reference.reference)
            .collect::<Vec<_>>()
        || checked
            .lexical_provenance
            .references
            .keys()
            .filter(|range| owner.contains_range(**range))
            .count()
            != references.len()
    {
        return Err("List.any predicate reference inventory disagrees");
    }
    // The three validated declaration facts must also be the complete
    // closure-owned inventory. Consider both map keys and claimed owner/
    // scope so an inconsistent extra record cannot hide outside the span.
    let expected_declarations = [
        parameter_fact.site.declaration,
        pattern[0].site.declaration,
        pattern[1].site.declaration,
    ];
    let local_declarations: FxHashSet<_> = checked
        .lexical_provenance
        .bindings
        .iter()
        .filter(|(range, fact)| {
            owner.contains_range(**range)
                || fact.as_ref().is_some_and(|binding| {
                    [
                        binding.site.declaration,
                        binding.site.owner,
                        binding.site.scope,
                    ]
                    .iter()
                    .any(|range| owner.contains_range(*range))
                })
        })
        .map(|(range, _)| *range)
        .collect();
    if local_declarations.len() != expected_declarations.len()
        || !expected_declarations
            .iter()
            .all(|range| local_declarations.contains(range))
    {
        return Err("List.any predicate declaration inventory disagrees");
    }
    Ok(CheckedListAnyPredicate {
        call: call_range,
        closure: owner,
        parameter: parameter_fact,
        pattern,
        references,
        captures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREDICATE: &str = r#"List.any(Map.to_list(entries), fn pair do
    let (entry_key, stamp) = pair
    entry_key == key && stamp >= now
  end)"#;

    const HEAD: &str =
        "pub fn probe(entries :: Map<String, Int>, key :: String, now :: Int) -> Bool do\n";

    fn source(body: &str) -> String {
        format!("{HEAD}{body}\nend\n")
    }

    fn fixture(source: &str) -> (Parse, TypeckResult, TextRange) {
        let parse = mesh_parser::parse(source);
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        let checked = crate::check(&parse);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let calls: Vec<_> = parse
            .syntax()
            .descendants()
            .filter_map(CallExpr::cast)
            .filter(|call| {
                matches!(call.callee(), Some(Expr::FieldAccess(field))
                    if matches!(field.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("List"))
                    && field.field().is_some_and(|token| token.text() == "any"))
            })
            .map(|call| call.syntax().text_range())
            .collect();
        assert_eq!(calls.len(), 1);
        (parse, checked, calls[0])
    }

    #[test]
    fn exact_lexical_references_bind_the_nearest_declarations_in_source_order() {
        let (parse, mut checked, call) = fixture(&source(&format!(
            "  let key = key\n  if true do\n    let now = now\n    {PREDICATE}\n  else\n    false\n  end"
        )));
        let receipt = checked_list_any_predicate(&parse, &checked, call).unwrap();
        let [key, now] = receipt.captures() else {
            panic!("expected two captures");
        };
        assert_eq!((&key.name[..], &key.ty), ("key", &Ty::string()));
        assert_eq!((&now.name[..], &now.ty), ("now", &Ty::int()));
        assert_eq!(key.site.kind, BindingKind::NamedLet);
        assert_eq!(now.site.kind, BindingKind::NamedLet);
        assert_ne!(key.site.scope, now.site.scope);
        assert_eq!(
            receipt.parameter().site.kind,
            BindingKind::ClosureParameter(0)
        );
        assert_eq!(receipt.pattern()[0].site.kind, BindingKind::TupleLet(0));
        assert_eq!(receipt.pattern()[1].site.kind, BindingKind::TupleLet(1));
        let references = receipt.references().to_vec();
        assert_eq!(
            references.iter().map(|r| r.declaration).collect::<Vec<_>>(),
            [
                receipt.parameter().site.declaration,
                receipt.pattern()[0].site.declaration,
                key.site.declaration,
                receipt.pattern()[1].site.declaration,
                now.site.declaration,
            ]
        );
        receipt.require_reference_order(&references).unwrap();
        assert!(receipt.require_reference_order(&references[..4]).is_err());
        let mut wrong = references.clone();
        wrong.push(references[0]);
        assert!(receipt.require_reference_order(&wrong).is_err());
        wrong = references.clone();
        wrong.swap(2, 4);
        assert!(receipt.require_reference_order(&wrong).is_err());

        // Same spelling and exact type, different shadowed declaration.
        let outer_now = checked
            .lexical_provenance
            .bindings
            .values()
            .filter_map(Option::as_ref)
            .find(|binding| {
                binding.name == "now"
                    && matches!(binding.site.kind, BindingKind::FunctionParameter(_))
            })
            .unwrap()
            .site
            .declaration;
        let occurrence = references[4].reference;
        let original = checked
            .lexical_provenance
            .references
            .insert(occurrence, Some(outer_now))
            .unwrap();
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
        checked
            .lexical_provenance
            .references
            .insert(occurrence, original);

        // Missing and extra independently checked occurrence records.
        checked.lexical_provenance.references.remove(&occurrence);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
        checked
            .lexical_provenance
            .references
            .insert(occurrence, original);
        checked
            .lexical_provenance
            .references
            .insert(receipt.closure(), Some(outer_now));
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
        checked
            .lexical_provenance
            .references
            .remove(&receipt.closure());
        assert!(checked_list_any_predicate(&parse, &checked, call).is_ok());

        // Repeated contradictory checker observations cannot be repaired by
        // replacing the record with another successful lookup.
        checked
            .lexical_provenance
            .record_reference(occurrence, Some(outer_now));
        checked
            .lexical_provenance
            .record_reference(occurrence, original);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
    }

    #[test]
    fn builtin_namespace_requires_both_environment_identity_and_source() {
        // The same predicate and checked callable signature remain valid
        // under ordinary inference even when List is an ordinary binding.
        let plain = source(PREDICATE);
        let (parse, checked, call) = fixture(&plain);
        assert_eq!(
            checked
                .lexical_provenance
                .list_any
                .values()
                .copied()
                .collect::<Vec<_>>(),
            [true]
        );
        assert!(checked_list_any_predicate(&parse, &checked, call).is_ok());

        for shadowed in [
            format!("let List = 0\n{plain}"),
            source(&format!(
                "  if true do\n    let List = 0\n    false\n  else\n    {PREDICATE}\n  end"
            )),
        ] {
            let (parse, mut checked, call) = fixture(&shadowed);
            let callee = *checked.lexical_provenance.list_any.keys().next().unwrap();
            assert_eq!(
                checked.lexical_provenance.list_any.get(&callee),
                Some(&false)
            );
            assert_eq!(
                checked_list_any_predicate(&parse, &checked, call).unwrap_err(),
                "List.any requires a direct checked builtin identity"
            );
            // Even a substituted positive marker cannot hide the separate
            // source declaration, including the preceding sibling branch.
            checked.lexical_provenance.list_any.insert(callee, true);
            assert_eq!(
                checked_list_any_predicate(&parse, &checked, call).unwrap_err(),
                "shadowed or ambiguous List.any source namespace"
            );
            checked.lexical_provenance.record_list_any(callee, false);
            checked.lexical_provenance.record_list_any(callee, true);
            assert_eq!(
                checked.lexical_provenance.list_any.get(&callee),
                Some(&false)
            );
        }
    }

    #[test]
    fn closure_declaration_inventory_requires_all_and_only_source_binders() {
        let (parse, mut checked, call) = fixture(&source(PREDICATE));
        let receipt = checked_list_any_predicate(&parse, &checked, call).unwrap();
        let extra_range = receipt.closure();
        let mut extra = receipt.pattern()[0].clone();
        extra.name = "unused".into();
        extra.site.declaration = extra_range;
        extra.site.kind = BindingKind::NamedLet;
        assert!(checked
            .lexical_provenance
            .bindings
            .insert(extra_range, Some(extra.clone()))
            .is_none());
        assert_eq!(
            checked_list_any_predicate(&parse, &checked, call).unwrap_err(),
            "List.any predicate declaration inventory disagrees"
        );
        checked.lexical_provenance.bindings.remove(&extra_range);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_ok());

        // A counterfeit record under a key outside the closure still
        // claims a closure-owned declaration and must not escape inventory.
        assert!(checked
            .lexical_provenance
            .bindings
            .insert(call, Some(extra))
            .is_none());
        assert_eq!(
            checked_list_any_predicate(&parse, &checked, call).unwrap_err(),
            "List.any predicate declaration inventory disagrees"
        );
        checked.lexical_provenance.bindings.remove(&call);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_ok());

        let required = receipt.pattern()[1].site.declaration;
        checked.lexical_provenance.bindings.remove(&required);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
    }

    #[test]
    fn tuple_capture_owner_and_each_occurrence_are_checked() {
        let source = r#"struct Confirmation do
  key :: String
  confirmed_at :: Int
end
pub fn probe(entries :: Map<String, Int>, order :: Queue<Confirmation>) -> Bool do
  let (discarded, tail) = Queue.pop(order)
  List.any(Map.to_list(entries), fn pair do
    let (entry_key, stamp) = pair
    entry_key == discarded.key && stamp == discarded.confirmed_at
  end)
end
"#;
        let (parse, mut checked, call) = fixture(source);
        let receipt = checked_list_any_predicate(&parse, &checked, call).unwrap();
        let [discarded] = receipt.captures() else {
            panic!("expected one deduplicated capture");
        };
        assert_eq!(discarded.name, "discarded");
        assert_eq!(discarded.site.kind, BindingKind::TupleLet(0));
        assert_eq!(discarded.ty.con_name(), Some("Confirmation"));
        assert!(discarded
            .site
            .owner
            .contains_range(discarded.site.declaration));
        assert_ne!(discarded.site.scope, discarded.site.owner);
        assert_eq!(
            receipt.references()[2].declaration,
            discarded.site.declaration
        );
        assert_eq!(
            receipt.references()[4].declaration,
            discarded.site.declaration
        );
        let site = discarded.site;
        checked
            .lexical_provenance
            .bindings
            .get_mut(&site.declaration)
            .unwrap()
            .as_mut()
            .unwrap()
            .site
            .kind = BindingKind::TupleLet(1);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
        checked
            .lexical_provenance
            .bindings
            .get_mut(&site.declaration)
            .unwrap()
            .as_mut()
            .unwrap()
            .site = site;
        checked
            .lexical_provenance
            .bindings
            .get_mut(&site.declaration)
            .unwrap()
            .as_mut()
            .unwrap()
            .site
            .scope = receipt.closure();
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
        let binding = checked
            .lexical_provenance
            .bindings
            .get_mut(&site.declaration)
            .unwrap()
            .as_mut()
            .unwrap();
        binding.site = site;
        binding.site.owner = receipt.parameter().site.owner;
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
    }

    #[test]
    fn unsupported_or_ambiguous_lexical_and_closure_shapes_are_refused() {
        // The ordinary checker currently checks if branches in one
        // environment. A reference to a binder from the other branch is
        // not a source-lexical capture of that branch's value.
        let branch = source(&format!(
            "  if true do\n    let now = now\n    false\n  else\n    {PREDICATE}\n  end"
        ));
        let (parse, checked, call) = fixture(&branch);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());

        let nested_pattern = source(&format!(
            "  let ((key, now), unused) = ((key, now), 0)\n  {PREDICATE}"
        ));
        let (parse, checked, call) = fixture(&nested_pattern);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());

        let extra_let =
            source(&PREDICATE.replace("    entry_key ==", "    let alias = key\n    entry_key =="));
        let (parse, checked, call) = fixture(&extra_let);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());

        let indirect = source(&format!(
            "  let predicate = {}\n  List.any(Map.to_list(entries), predicate)",
            PREDICATE
                .strip_prefix("List.any(Map.to_list(entries), ")
                .unwrap()
                .strip_suffix(')')
                .unwrap()
        ));
        let (parse, checked, call) = fixture(&indirect);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());

        let nested = source(&format!("  let outer = fn -> {PREDICATE} end\n  outer()"));
        let (parse, checked, call) = fixture(&nested);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());

        // No qualified-builtin authority can be inferred solely from the
        // textual shape or call signature.
        let (parse, mut checked, call) = fixture(&source(PREDICATE));
        let callee = *checked.lexical_provenance.list_any.keys().next().unwrap();
        checked.lexical_provenance.list_any.remove(&callee);
        assert!(checked_list_any_predicate(&parse, &checked, call).is_err());
    }
}
