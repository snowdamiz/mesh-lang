//! Law-local checked helper admission. No helper binding is published as an
//! ordinary Mesh export, and this admission does not construct proof evidence.
use super::*;
use mesh_codegen::mir::{lower::LoweredSignature, types::resolve_type, MirExpr, MirType};
use mesh_parser::ast::expr::CallExpr;
use mesh_typeck::{FunctionReference, TypeRegistry, TypeckResult};

#[path = "verify_queue_pop.rs"]
mod queue_pop;
pub(super) use queue_pop::{check as check_queue_calls, CheckedQueueCalls};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperAccess {
    Private,
    Public,
}

impl HelperAccess {
    fn is_public(self) -> bool {
        self == Self::Public
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Private => "Private",
            Self::Public => "Public",
        }
    }
}

/// Only a legacy explicit private non-target import, or a separately parsed
/// public helper selection, can enter this checked law-local environment.
pub(super) enum HelperSelection<'a> {
    Private(&'a LawImport),
    Public(&'a LawHelperImport),
}

impl HelperSelection<'_> {
    fn parts(&self) -> (&str, &str, Span, HelperAccess) {
        match self {
            Self::Private(import) => (
                &import.module,
                &import.name,
                import.span,
                HelperAccess::Private,
            ),
            Self::Public(import) => (
                &import.module,
                &import.name,
                import.span,
                HelperAccess::Public,
            ),
        }
    }

    pub(super) fn span(&self) -> Span {
        self.parts().2
    }
}

pub(super) struct BoundHelper {
    access: HelperAccess,
    owner: ModuleId,
    module: String,
    name: String,
    symbol: String,
    signature: Ty,
    declaration: Location,
    cst_digest: String,
}

fn helper_declaration(
    project: &ProjectData,
    owner: ModuleId,
    name: &str,
    access: HelperAccess,
) -> Result<FnDef, String> {
    let tree = project.module_parses[owner.0 as usize].tree();
    let mut declarations = tree
        .fn_defs()
        .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some(name));
    let function = declarations
        .next()
        .ok_or_else(|| format!("missing ordinary {} helper declaration", access.as_str()))?;
    if declarations.next().is_some()
        || function.visibility().is_some() != access.is_public()
        || function.native_decl().is_some()
        || function.export_decl().is_some()
        || function.clustered_decl().is_some()
        || function.display_decl().is_some()
        || function.guard().is_some()
        || function.return_type().is_none()
        || function.syntax().children().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::TYPE_PARAM_LIST | SyntaxKind::GENERIC_PARAM_LIST
            )
        })
        || function.param_list().is_none_or(|params| {
            params.params().any(|param| {
                param.name().is_none()
                    || param.is_self()
                    || param.pattern().is_some()
                    || param.type_annotation().is_none()
                    || param.ownership_modifier().is_some()
            })
        })
        || (function.body().is_none() && function.expr_body().is_none())
    {
        return Err(format!(
            "expected one concrete ordinary {} helper declaration",
            access.as_str()
        ));
    }
    Ok(function)
}

fn cst_digest(function: &FnDef, access: HelperAccess) -> String {
    let mut hash = Sha256::new();
    hash.update(match access {
        HelperAccess::Private => b"mesh-law-private-helper-cst-v1\0".as_slice(),
        HelperAccess::Public => b"mesh-law-public-helper-cst-v1\0".as_slice(),
    });
    hash_syntax(function.syntax(), &mut hash);
    format!("{:x}", hash.finalize())
}

// Keep this helper admission's source domain independent of extensions to
// contextual nominal laws. No unselected nominal, resource, or callable
// value can enter the standalone law context via a helper signature.
fn helper_value_type(ty: &Ty) -> bool {
    use mesh_typeck::ty::TyCon;
    match ty {
        Ty::Con(TyCon {
            name,
            indexed_origin: None,
            ..
        }) => matches!(name.as_str(), "Int" | "Bool" | "String" | "Bytes"),
        Ty::App(head, args) => matches!(head.as_ref(),
            Ty::Con(TyCon { name, indexed_origin: None, .. })
            if match name.as_str() {
                "Option" | "List" | "Set" => args.len() == 1,
                "Result" | "Map" => args.len() == 2,
                _ => false,
            } && args.iter().all(helper_value_type)),
        Ty::Tuple(parts) => parts.iter().all(helper_value_type),
        _ => false,
    }
}

fn checked_visibility(
    exports: Option<&mesh_typeck::ExportedSymbols>,
    name: &str,
    signature: &Ty,
    access: HelperAccess,
) -> bool {
    exports.is_some_and(|exports| match access {
        HelperAccess::Private => {
            !exports.functions.contains_key(name) && exports.private_names.contains(name)
        }
        HelperAccess::Public => {
            !exports.private_names.contains(name)
                && exports
                    .functions
                    .get(name)
                    .is_some_and(|scheme| scheme.vars.is_empty() && &scheme.ty == signature)
        }
    })
}

pub(super) fn bind(
    project: &ProjectData,
    checked: &CheckedProject,
    owner: ModuleId,
    imports: &[HelperSelection<'_>],
    target_signature: &Ty,
    context: Option<&BTreeMap<String, serde_json::Value>>,
    law: &LawDeclaration,
    source: &SourceFile,
) -> Result<Vec<BoundHelper>, Diagnostic> {
    if imports.is_empty() {
        return Ok(Vec::new());
    }
    let module = project.graph.get(owner);
    let idx = owner.0 as usize;
    let mut names = BTreeSet::new();
    // The standalone helper-only domain stays unchanged. A mixed law
    // may additionally use precisely the context's selected nominal types
    // and its already-admitted concrete builtin value types.
    let allowed = |signature: &Ty| {
        matches!(signature, Ty::Fun(..))
            && !signature.has_type_vars()
            && signature.parts().all(|ty| match context {
                Some(bindings) => contextual_value_type(ty, bindings),
                None => helper_value_type(ty),
            })
    };
    let mut helpers = Vec::new();
    let builtin_names = [
        "Int", "Bool", "String", "Bytes", "Option", "Result", "List", "Set", "Map",
    ];
    let shadowed: BTreeSet<_> = project
        .module_parses
        .iter()
        .flat_map(|parse| parse.syntax().descendants().filter_map(Item::cast))
        .filter_map(|item| nominal_name(&item))
        .filter(|name| {
            builtin_names.contains(&name.as_str())
                || (context.is_some() && matches!(name.as_str(), "Float" | "Queue"))
        })
        .collect();
    for selection in imports {
        let (import_module, name, span, access) = selection.parts();
        let invalid = |reason: &str| {
            Diagnostic::in_file(
                Code::LawBindingUnresolved,
                source,
                format!(
                    "Invalid {} helper import `{}.{}`: {reason}",
                    access.as_str(),
                    import_module,
                    name
                ),
            )
            .at(span, "")
        };
        if project.graph.resolve(import_module) != Some(owner)
            || import_module != module.name
            || module.dependency_root.is_some()
            || module.path.is_absolute()
            || module.is_entry
        {
            return Err(invalid(
                "expected the target's own importable same-package module",
            ));
        }
        if access.is_public() && !project.module_visible_outside_file(owner) {
            return Err(invalid("public helper owner is private to its source file"));
        }
        if !names.insert(name) || name == "main" || name == law.name {
            return Err(invalid(&format!(
                "duplicate or reserved {} helper name",
                access.as_str()
            )));
        }
        let function =
            helper_declaration(project, owner, name, access).map_err(|reason| invalid(&reason))?;
        let range = function.syntax().text_range();
        let typeck = &checked.typeck[idx];
        let signature = typeck
            .types
            .get(&range)
            .ok_or_else(|| invalid("missing checked helper signature"))?;
        if typeck.overloaded_fn_names.contains(name)
            || !checked_visibility(checked.exports[idx].as_ref(), name, signature, access)
            || !allowed(signature)
            || !allowed(target_signature)
            || shadowed
                .iter()
                .any(|name| mentions_type(signature, name) || mentions_type(target_signature, name))
        {
            return Err(invalid(if context.is_some() {
                "expected a concrete, unshadowed checked signature closed over the selected context"
            } else {
                "expected a concrete, unshadowed checked builtin value signature"
            }));
        }
        helpers.push(BoundHelper {
            access,
            owner,
            module: module.name.clone(),
            name: name.to_owned(),
            symbol: mesh_codegen::verification_function_symbol(
                &module.name,
                name,
                access.is_public(),
            ),
            signature: signature.clone(),
            declaration: Location::new(
                &portable_path(&module.path).map_err(|reason| invalid(&reason))?,
                &LineIndex::new(&project.module_sources[idx]),
                Span::new(range.start().into(), range.end().into()),
            ),
            cst_digest: cst_digest(&function, access),
        });
    }
    // No synthetic imports, extra definitions, or alternate source contexts.
    if law
        .expected
        .syntax()
        .descendants()
        .filter_map(Item::cast)
        .any(|item| !matches!(item, Item::FnDef(_) | Item::LetBinding(_)))
        || law
            .expected
            .syntax()
            .descendants()
            .filter_map(FnDef::cast)
            .count()
            != 1
    {
        return Err(Diagnostic::in_file(
            Code::LawBindingUnresolved,
            source,
            "Private helper laws cannot introduce other declarations",
        )
        .at(law.span, ""));
    }
    helpers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(helpers)
}

fn expected_bindings(helpers: &[BoundHelper]) -> Vec<(String, String, Ty)> {
    helpers
        .iter()
        .map(|h| (h.name.clone(), h.symbol.clone(), h.signature.clone()))
        .collect()
}

pub(super) fn check_expected_with_context(
    law: &LawDeclaration,
    context: &mesh_typeck::ImportContext,
    helpers: &[BoundHelper],
    source: &SourceFile,
) -> Result<TypeckResult, Diagnostic> {
    mesh_typeck::check_with_nominal_context_and_law_helpers(
        &law.expected,
        context,
        &expected_bindings(helpers),
    )
    .map_err(|(name, conflicting)| {
        Diagnostic::in_file(
            Code::LawBindingUnresolved,
            source,
            format!("Mixed law context binding `{name}` conflicts with `{conflicting}`"),
        )
        .at(law.span, "")
    })
}

pub(super) fn check_expected(
    law: &LawDeclaration,
    helpers: &[BoundHelper],
    source: &SourceFile,
) -> Result<TypeckResult, Diagnostic> {
    mesh_typeck::check_with_law_helpers(&law.expected, &expected_bindings(helpers)).map_err(
        |(name, _)| {
            Diagnostic::in_file(
                Code::LawBindingUnresolved,
                source,
                format!(
                    "{} helper `{name}` conflicts with an existing binding",
                    helpers
                        .iter()
                        .find(|helper| helper.name == name)
                        .map_or("Private", |helper| helper.access.title())
                ),
            )
            .at(law.span, "")
        },
    )
}

/// Source annotations and struct expressions have two representations of a
/// concrete ordinary struct: Con(name) and App(Con(name), []). Inference
/// treats them as the same nominal type, but retains the expression's
/// original representation in the checked type map. Admit that identity
/// only for a struct explicitly selected by the owning law context.
///
/// Keep raw signature identity, and compare all other type constructors
/// and arities structurally. Never use general unification or native ABI
/// equality here: those also admit conversions that are not law bindings.
fn checked_argument_matches(actual: &Ty, expected: &Ty, selected: Option<&TypeRegistry>) -> bool {
    if actual == expected {
        return true;
    }
    let Some(selected) = selected else {
        return false;
    };
    match (actual, expected) {
        (Ty::Con(con), Ty::App(head, args)) | (Ty::App(head, args), Ty::Con(con)) => {
            args.is_empty()
                && con.indexed_origin.is_none()
                && matches!(head.as_ref(), Ty::Con(other) if other == con)
                && selected.struct_defs.get(&con.name).is_some_and(|def| {
                    def.name == con.name && def.generic_params.is_empty() && def.schema.is_none()
                })
                && !selected.sum_type_defs.contains_key(&con.name)
                && !selected.type_aliases.contains_key(&con.name)
                && !selected.resource_types.contains(&con.name)
                && !selected.plaintext_types.contains(&con.name)
        }
        (Ty::App(head, args), Ty::App(other, expected_args)) => {
            // These are the contextual value applications with nonzero,
            // fixed arity. Their heads and arities must remain identical.
            matches!(head.as_ref(), Ty::Con(con) if con.indexed_origin.is_none()
            && match con.name.as_str() {
                "Option" | "List" | "Set" | "Queue" => args.len() == 1,
                "Result" | "Map" => args.len() == 2,
                _ => false,
            }) && head == other
                && args.len() == expected_args.len()
                && args
                    .iter()
                    .zip(expected_args)
                    .all(|(arg, expected)| checked_argument_matches(arg, expected, Some(selected)))
        }
        (Ty::Tuple(args), Ty::Tuple(expected_args)) => {
            args.len() == expected_args.len()
                && args
                    .iter()
                    .zip(expected_args)
                    .all(|(arg, expected)| checked_argument_matches(arg, expected, Some(selected)))
        }
        _ => false,
    }
}

// Verify that every explicitly selected helper is used as a direct call,
// with the checked callable, argument and result types, not as an alias or
// accidentally shadowed source name. Return the precise expected call spans.
pub(super) fn check_references(
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    helpers: &[BoundHelper],
    selected: Option<&TypeRegistry>,
) -> Result<Vec<(Span, usize)>, String> {
    let mut calls = Vec::new();
    let mut seen = BTreeSet::new();
    for (range, reference) in &types.function_references {
        let FunctionReference::LawHelper(symbol) = reference else {
            continue;
        };
        let index = helpers
            .iter()
            .position(|helper| &helper.symbol == symbol)
            .ok_or("unselected checked helper reference")?;
        let helper = &helpers[index];
        let call = parse.syntax().descendants().filter_map(CallExpr::cast).find(|call|
            call.callee().is_some_and(|callee| callee.syntax().text_range() == *range
                && matches!(callee, Expr::NameRef(ref name) if name.text().as_deref() == Some(&helper.name))))
            .ok_or_else(|| format!("{} helper must be used as a direct call", helper.access.as_str()))?;
        let Ty::Fun(params, result) = &helper.signature else {
            return Err("invalid checked helper signature".into());
        };
        let call_range = call.syntax().text_range();
        let mismatch = |detail: String| {
            format!(
                "{} helper call does not match its checked signature: `{}` {detail}",
                helper.access.as_str(),
                helper.name
            )
        };
        if types.types.get(range) != Some(&helper.signature) {
            return Err(mismatch(format!(
                "callable type expected {:?}, found {:?}",
                helper.signature,
                types.types.get(range)
            )));
        }
        if types.types.get(&call_range) != Some(result.as_ref()) {
            return Err(mismatch(format!(
                "result type expected {:?}, found {:?}",
                result,
                types.types.get(&call_range)
            )));
        }
        let args = call.args();
        if args.len() != params.len() {
            return Err(mismatch(format!(
                "expected {} arguments, found {}",
                params.len(),
                args.len()
            )));
        }
        for (index, (arg, expected)) in args.into_iter().zip(params).enumerate() {
            let actual = types.types.get(&arg.syntax().text_range());
            if !actual.is_some_and(|actual| checked_argument_matches(actual, expected, selected)) {
                return Err(mismatch(format!(
                    "argument {} type expected {:?}, found {:?}",
                    index + 1,
                    expected,
                    actual
                )));
            }
        }
        seen.insert(index);
        calls.push((
            Span::new(call_range.start().into(), call_range.end().into()),
            index,
        ));
    }
    if seen.len() != helpers.len() {
        return Err(
            "Every private helper import must select a directly used checked function".into(),
        );
    }
    Ok(calls)
}

pub(super) fn digest(
    target: &Target,
    access: Access,
    function: &SyntaxNode,
    helpers: &[BoundHelper],
) -> String {
    if helpers.iter().any(|helper| helper.access.is_public()) {
        let identities: Vec<_> = helpers
            .iter()
            .map(|helper| {
                (
                    helper.access.as_str(),
                    &helper.module,
                    &helper.name,
                    &helper.symbol,
                    helper.signature.to_string(),
                    &helper.cst_digest,
                )
            })
            .collect();
        let mut hash = Sha256::new();
        hash.update(b"mesh-law-explicit-public-helpers-v1\0");
        hash.update(
            serde_json::to_vec(&(target, access, identities))
                .expect("helper identities are serializable"),
        );
        hash_syntax(function, &mut hash);
        return format!("{:x}", hash.finalize());
    }
    let identities: Vec<_> = helpers
        .iter()
        .map(|h| {
            (
                &h.module,
                &h.name,
                &h.symbol,
                h.signature.to_string(),
                &h.cst_digest,
            )
        })
        .collect();
    let mut hash = Sha256::new();
    hash.update(b"mesh-law-private-helpers-v1\0");
    hash.update(
        serde_json::to_vec(&(target, access, identities))
            .expect("helper identities are serializable"),
    );
    hash_syntax(function, &mut hash);
    format!("{:x}", hash.finalize())
}

/// New digest domain for mixed laws. Both component identities are
/// preserved exactly; changing either selection changes the requirement.
pub(super) fn mixed_digest(
    target: &Target,
    access: Access,
    function: &SyntaxNode,
    context: &BTreeMap<String, serde_json::Value>,
    helpers: &[BoundHelper],
) -> String {
    let context_identity = contextual_digest(target, access, function, context);
    let helper_identity = digest(target, access, function, helpers);
    let mut hash = Sha256::new();
    hash.update(if helpers.iter().any(|helper| helper.access.is_public()) {
        b"mesh-law-context-explicit-public-helpers-v1\0".as_slice()
    } else {
        b"mesh-law-context-private-helpers-v1\0".as_slice()
    });
    hash.update(
        serde_json::to_vec(&(context_identity, helper_identity))
            .expect("mixed contextual helper identities are serializable"),
    );
    format!("{:x}", hash.finalize())
}

fn verify_lowered<'a>(
    project: &ProjectData,
    checked: &'a CheckedProject,
    modules: &'a [MirModule],
    callees: &BTreeMap<&str, verify_proof::CheckedCallee<'a>>,
    owner: ModuleId,
    owner_index: usize,
    symbol: &str,
    name: &str,
    signature: &Ty,
    declaration: &Location,
) -> Result<verify_proof::CheckedCallee<'a>, verify_solver::EncodingError> {
    let idx = owner.0 as usize;
    let callee = callees
        .get(symbol)
        .copied()
        .ok_or("missing uniquely checked helper/target callee")?;
    let entry = callee
        .lowering
        .ok_or("missing checked helper/target lowering")?;
    let body = lowered_function(&modules[owner_index], symbol)?;
    verify_proof::require_unambiguous_definition(modules, body)?;
    if !std::ptr::eq(body, callee.function)
        || !std::ptr::eq(callee.registry, &checked.typeck[idx].type_registry)
        || callee.signature != signature
        || &entry.signature != signature
        || entry.symbol != symbol
        || entry.source_name != name
        || entry.source_file != Some(MirSourceId(idx))
        || u32::from(entry.declaration.start()) != declaration.start
        || u32::from(entry.declaration.end()) != declaration.end
        || checked.typeck[idx].types.get(&entry.declaration) != Some(signature)
        || portable_path(&project.graph.get(owner).path)? != declaration.path
    {
        return Err("lowered helper/target does not match its checked source declaration".into());
    }
    Ok(callee)
}

pub(super) fn check_calls(
    expected: &MirModule,
    function: &MirFunction,
    expected_source: MirSourceId,
    refs: &[(Span, usize)],
    queue_calls: &CheckedQueueCalls,
    helpers: &[BoundHelper],
    actual: &[verify_proof::CheckedCallee<'_>],
    modules: &[MirModule],
    registry: &TypeRegistry,
) -> Result<(), verify_solver::EncodingError> {
    let symbols: BTreeSet<_> = modules
        .iter()
        .chain(std::iter::once(expected))
        .flat_map(|module| {
            module.functions.iter().map(|f| f.name.as_str()).chain(
                module
                    .native_functions
                    .iter()
                    .flat_map(|f| [f.name.as_str(), f.symbol.as_str()]),
            )
        })
        .collect();
    // Standalone lowering emits its standard derived builtin definitions,
    // even for one source declaration. It may not refer to another emitted
    // definition or a project function except at an exact selected call.
    if !expected.native_functions.is_empty() {
        return Err("private helper expected MIR contains a native declaration".into());
    }
    if helpers.iter().any(|helper| {
        expected
            .functions
            .iter()
            .any(|function| function.name == helper.symbol)
    }) {
        return Err("isolated expected MIR defines a selected project helper".into());
    }
    super::verify_proof::require_unambiguous_definition(std::slice::from_ref(expected), function)?;
    let mut seen = BTreeSet::new();
    // Record the precise direct callee nodes, so a selected symbol cannot
    // also escape through a function value or an unchecked generated call.
    let mut allowed_vars = Vec::new();
    for expr in function.body.descendants() {
        let MirExpr::Call {
            source_span,
            func,
            args,
            ty,
        } = expr
        else {
            continue;
        };
        let Some(name) = func.var_name() else {
            continue;
        };
        if !symbols.contains(name) {
            continue;
        }
        if queue_calls.contains(*source_span, name) {
            allowed_vars.push(func.as_ref());
            continue;
        }
        let Some((span, index)) = refs.iter().find(|(span, i)| {
            *source_span
                == Some(MirSourceSpan {
                    file: expected_source,
                    span: *span,
                })
                && helpers[*i].symbol == name
        }) else {
            return Err(format!("unselected or unbound expected MIR project call `{name}`").into());
        };
        let callee = actual[*index];
        let MirType::Closure(params, result) = resolve_type(callee.signature, registry) else {
            return Err("invalid checked helper callable ABI".into());
        };
        if func.ty() != &MirType::FnPtr(params.clone(), result.clone())
            || ty != result.as_ref()
            || args.len() != params.len()
            || !args
                .iter()
                .zip(&params)
                .all(|(arg, param)| arg.ty() == param)
            || !seen.insert((span.start, span.end))
        {
            return Err("expected MIR helper call signature or multiplicity disagrees".into());
        }
        allowed_vars.push(func.as_ref());
    }
    for expr in function.body.descendants() {
        if (matches!(expr, MirExpr::Var(name, MirType::FnPtr(..) | MirType::Closure(..)) if symbols.contains(name.as_str()))
            && !allowed_vars.iter().any(|var| std::ptr::eq(*var, expr)))
            || matches!(expr, MirExpr::MakeClosure { fn_name, .. } if symbols.contains(fn_name.as_str()))
        {
            return Err("unbound project function reference in expected helper MIR".into());
        }
    }
    if seen.len() != refs.len() {
        return Err("missing independently lowered checked helper call".into());
    }
    Ok(())
}

pub(super) fn prove(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<LoweredSignature>],
    mode: Mode<'_>,
) -> Result<Verdict, verify_solver::EncodingError> {
    // This slice provides checked binding/representation, not a new proof
    // calculus. In particular a proof/replay attempt cannot get V0003.
    let access = if law.helpers.iter().any(|helper| helper.access.is_public()) {
        HelperAccess::Public
    } else {
        HelperAccess::Private
    };
    let validate = || -> Result<(), verify_solver::EncodingError> {
        let owner = law.module_id;
        let module = project.graph.get(owner);
        if law.premise.is_some()
            || law.context.as_ref().is_some_and(|context| {
                context.owner != owner || context.module != law.entry.target.module
            })
        {
            return Err("private helper law context owner or premise disagrees".into());
        }
        if module.name != law.entry.target.module
            || module.dependency_root.is_some()
            || module.path.is_absolute()
            || module.is_entry
            || project.compilation_order.len() != modules.len()
            || modules.len() != signatures.len()
        {
            return Err("private helper law project owner or lowering order disagrees".into());
        }
        if access.is_public() && !project.module_visible_outside_file(owner) {
            return Err("checked public helper owner is private to its source file".into());
        }
        let index = project
            .compilation_order
            .iter()
            .position(|id| *id == owner)
            .ok_or("missing checked helper law owner")?;
        let callees = verify_proof::checked_callees(project, checked, modules, signatures);
        if matches!(law.entry.access, Access::Public)
            && !checked.exports[owner.0 as usize]
                .as_ref()
                .and_then(|exports| exports.functions.get(&law.source_symbol))
                .is_some_and(|scheme| scheme.vars.is_empty() && scheme.ty == law.signature)
        {
            return Err("checked helper law target export signature disagrees".into());
        }
        let actual = verify_lowered(
            project,
            checked,
            modules,
            &callees,
            owner,
            index,
            &law.symbol,
            &law.source_symbol,
            &law.signature,
            &law.entry.declaration,
        )?;
        let mut actual_helpers = Vec::new();
        for helper in &law.helpers {
            if helper.owner != owner
                || helper.module != module.name
                || (helper.access.is_public()
                    && project.graph.resolve(&helper.module) != Some(owner))
                || helper.symbol == law.symbol
                || helper.symbol
                    != mesh_codegen::verification_function_symbol(
                        &module.name,
                        &helper.name,
                        helper.access.is_public(),
                    )
            {
                return Err(format!(
                    "checked {} helper owner or symbol disagrees",
                    helper.access.as_str()
                )
                .into());
            }
            let idx = owner.0 as usize;
            if checked.typeck[idx]
                .overloaded_fn_names
                .contains(&helper.name)
                || !checked_visibility(
                    checked.exports[idx].as_ref(),
                    &helper.name,
                    &helper.signature,
                    helper.access,
                )
            {
                return Err(format!(
                    "checked {} helper visibility or overload identity disagrees",
                    helper.access.as_str()
                )
                .into());
            }
            let declaration = helper_declaration(project, owner, &helper.name, helper.access)?;
            if cst_digest(&declaration, helper.access) != helper.cst_digest
                || u32::from(declaration.syntax().text_range().start()) != helper.declaration.start
                || u32::from(declaration.syntax().text_range().end()) != helper.declaration.end
            {
                return Err(format!(
                    "checked {} helper source disagrees with its binding",
                    helper.access.as_str()
                )
                .into());
            }
            actual_helpers.push(verify_lowered(
                project,
                checked,
                modules,
                &callees,
                owner,
                index,
                &helper.symbol,
                &helper.name,
                &helper.signature,
                &helper.declaration,
            )?);
        }
        let expected_source = MirSourceId(project.module_parses.len());
        let (expected_module, entries) = if let Some(context) = &law.context {
            verify_proof::model::check_contextual_semantic_layouts(
                &context.selected,
                actual.registry,
                &law.expected_types.type_registry,
                false,
            )?;
            mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                &context.selected,
                expected_source,
            )?
        } else {
            mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
                &law.expected,
                &law.expected_types,
                "",
                &Default::default(),
                &Default::default(),
                &[],
                |_| Some(expected_source),
            )?
        };
        let expected_symbol =
            mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
        let expected = lowered_function(&expected_module, &expected_symbol)?;
        let range = law
            .expected
            .tree()
            .fn_defs()
            .next()
            .ok_or("missing expected law declaration")?
            .syntax()
            .text_range();
        let [entry] = entries.as_slice() else {
            return Err("expected one independently lowered law signature".into());
        };
        if entry.symbol != expected_symbol
            || entry.source_name != law.entry.target.function
            || entry.source_file != Some(expected_source)
            || entry.declaration != range
            || entry.signature != law.signature
            || law.expected_types.types.get(&range) != Some(&law.signature)
        {
            return Err("independent expected helper law signature disagrees".into());
        }
        let expected_callee = verify_proof::CheckedCallee {
            function: expected,
            signature: &law.signature,
            registry: &law.expected_types.type_registry,
            lowering: Some(entry),
        };
        let declarations = verify_proof::nominal_declarations(project, checked);
        if let Some(context) = &law.context {
            let owners = contextual_nominal_owners(context, project, checked)?;
            let session = verify_proof::ModelSession::new(modules, &declarations)
                .with_callees(callees)
                .with_project_owners(project, &law.entry.target.package);
            session.check_contextual_helper_result(
                context.owner,
                &context.module,
                &law.entry.target.package,
                &context.selected,
                &owners,
                actual,
                expected_callee,
                &actual_helpers,
                &expected_module,
            )?;
        } else {
            verify_proof::model::check_private_helper_representations(
                actual,
                expected_callee,
                &actual_helpers,
                modules,
                &modules[index],
                &expected_module,
                &declarations,
            )?;
        }
        let refs = check_references(
            &law.expected,
            &law.expected_types,
            &law.helpers,
            law.context.as_ref().map(|context| &context.selected),
        )?;
        let queue_calls = check_queue_calls(
            law,
            project,
            checked,
            modules,
            signatures,
            &expected_module,
            expected,
            &entries,
            expected_source,
        )?;
        check_calls(
            &expected_module,
            expected,
            expected_source,
            &refs,
            &queue_calls,
            &law.helpers,
            &actual_helpers,
            modules,
            expected_callee.registry,
        )
    };
    validate().map_err(|error| {
        let mut refusal = verify_solver::EncodingError::new(
            Code::LawUnverified,
            format!(
                "Checked {} helper admission refused: {}",
                access.as_str(),
                error.reason
            ),
        );
        refusal.location = error.location;
        refusal
    })?;
    // Only after both concrete admission gates and all call identities
    // have been checked may we report a genuine proof-model limitation.
    let limitation = if let Some(context) = &law.context {
        contextual_model_limitation(law, context).or_else(|| {
            law.helpers
                .iter()
                .flat_map(|helper| helper.signature.parts())
                .find(|ty| !contextual_model_signature_type(ty, &context.digest_bindings))
                .map(|ty| {
                    format!(
                        "{} helper law proof model does not support checked signature type `{ty}`",
                        access.title()
                    )
                })
        })
    } else {
        std::iter::once(&law.signature)
            .chain(law.helpers.iter().map(|h| &h.signature))
            .flat_map(Ty::parts)
            .find(|ty| !contextual_model_field_type(ty))
            .map(|ty| {
                format!(
                    "{} helper law proof model does not support checked signature type `{ty}`",
                    access.title()
                )
            })
    };
    match limitation {
        Some(reason) if law.proof.is_none() && matches!(mode, Mode::Verify(_)) =>
            Err(verify_solver::EncodingError::new(Code::LawUnsupported, reason)),
        _ => Err(verify_solver::EncodingError::new(Code::LawUnverified,
            format!("Checked {} helper admission succeeded; proof of the selected helper law is not implemented", access.as_str()))),
    }
}

#[cfg(test)]
mod checked_argument_tests {
    use super::*;
    use mesh_typeck::ty::TyCon;

    #[test]
    fn argument_equality_recognizes_only_selected_ordinary_struct_representation() {
        let parsed = mesh_parser::parse(
            "pub struct Reading do\n  value :: Int\nend\npub struct Other do\n  value :: Int\nend\n",
        );
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty());
        let mut selected = TypeRegistry::default();
        selected.struct_defs.insert(
            "Reading".into(),
            checked.type_registry.struct_defs["Reading"].clone(),
        );

        let bare = Ty::Con(TyCon::new("Reading"));
        let literal = Ty::App(
            Box::new(Ty::Con(TyCon::with_module("Reading", "Shapes"))),
            vec![],
        );
        let exact = |actual: &Ty, expected: &Ty| {
            checked_argument_matches(actual, expected, Some(&selected))
        };
        assert_ne!(bare, literal);
        assert!(exact(&bare, &literal));
        assert!(exact(&literal, &bare));
        assert!(!checked_argument_matches(&literal, &bare, None));
        assert!(!checked_argument_matches(
            &literal,
            &bare,
            Some(&TypeRegistry::default())
        ));

        // Nested applications retain their exact heads, arities, and
        // element identities. Only the selected struct leaf may differ
        // by its zero-argument representation.
        assert!(exact(&Ty::queue(literal.clone()), &Ty::queue(bare.clone())));
        assert!(exact(
            &Ty::Tuple(vec![literal.clone(), Ty::int()]),
            &Ty::Tuple(vec![bare.clone(), Ty::int()]),
        ));
        assert!(!exact(&Ty::queue(literal.clone()), &Ty::list(bare.clone())));
        assert!(!exact(&Ty::queue(Ty::int()), &Ty::queue(Ty::bool())));
        assert!(!exact(
            &Ty::App(Box::new(bare.clone()), vec![Ty::int()]),
            &bare
        ));
        assert!(!exact(&literal, &Ty::Con(TyCon::new("Other"))));
        let other = Ty::Con(TyCon::new("Other"));
        assert!(!exact(&Ty::App(Box::new(other.clone()), vec![]), &other));

        // Do not admit the more permissive conversions in ordinary
        // unification or erase distinct nominal/indexed identities.
        assert!(!exact(&Ty::Con(TyCon::new("Ptr")), &Ty::iter(Ty::int())));
        assert!(!exact(&Ty::Con(TyCon::new("Json")), &Ty::string()));
        assert!(!exact(&Ty::Never, &Ty::int()));
        let queue_head = Ty::Con(TyCon::new("Queue"));
        assert!(!exact(
            &Ty::App(Box::new(queue_head.clone()), vec![]),
            &queue_head
        ));
        let mut indexed = TyCon::new("Reading");
        indexed.indexed_origin = Some(std::sync::Arc::new("Shapes".into()));
        let indexed = Ty::Con(indexed);
        assert!(!exact(
            &Ty::App(Box::new(indexed.clone()), vec![]),
            &indexed
        ));

        // Even stale/inconsistent selected registry metadata must not turn
        // an affine or plaintext nominal into an ordinary value match.
        selected.resource_types.insert("Reading".into());
        assert!(!checked_argument_matches(&literal, &bare, Some(&selected)));
        selected.resource_types.remove("Reading");
        selected.plaintext_types.insert("Reading".into());
        assert!(!checked_argument_matches(&literal, &bare, Some(&selected)));
        selected.plaintext_types.remove("Reading");

        // A matching short name must not make a generic declaration an
        // eligible zero-argument ordinary struct.
        selected
            .struct_defs
            .get_mut("Reading")
            .unwrap()
            .generic_params
            .push("T".into());
        assert!(!checked_argument_matches(&literal, &bare, Some(&selected)));
    }
}
