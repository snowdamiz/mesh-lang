//! Check-only admission of the compiler's concrete, direct Queue.pop specialization.
use super::*;
use mesh_codegen::mir::{lower::queue_pop_specialization_symbol, QueuePopOrigin, QueuePopUse};
use mesh_parser::ast::expr::FieldAccess;

// Neither flattened symbol names nor TyCon equality (which ignores display
// prefixes) identifies a selected nominal. Resolve every occurrence against
// the already checked unique declaration and its selected layout instead.
#[derive(Debug, PartialEq, Eq)]
enum Element {
    Builtin(&'static str),
    Struct(ModuleId, String),
}

impl Element {
    fn abi(&self) -> MirType {
        match self {
            Self::Builtin("Int") => MirType::Int,
            Self::Builtin("Bool") => MirType::Bool,
            Self::Builtin("String") => MirType::String,
            Self::Builtin("Float") => MirType::Float,
            Self::Builtin(_) => unreachable!("closed Queue element slice"),
            Self::Struct(_, name) => MirType::Struct(name.clone()),
        }
    }
}

// The only generated-call exceptions consumed by helper admission. No
// caller can manufacture a nonempty set from symbol strings and spans.
pub(in crate::verify) struct CheckedQueueCalls {
    source: MirSourceId,
    calls: Vec<(Span, String)>,
}

impl CheckedQueueCalls {
    pub(in crate::verify) fn contains(&self, site: Option<MirSourceSpan>, symbol: &str) -> bool {
        site.is_some_and(|site| {
            site.file == self.source
                && self
                    .calls
                    .iter()
                    .any(|(span, name)| *span == site.span && name == symbol)
        })
    }

    #[cfg(test)]
    pub(in crate::verify) fn empty(source: MirSourceId) -> Self {
        Self {
            source,
            calls: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(in crate::verify) fn len(&self) -> usize {
        self.calls.len()
    }
}

type Failure = verify_solver::EncodingError;

fn element(
    ty: &Ty,
    registry: &TypeRegistry,
    context: Option<&CheckedLawContext>,
) -> Result<Element, Failure> {
    let (con, app) = match ty {
        Ty::Con(con) => (con, false),
        Ty::App(head, args) if args.is_empty() => match head.as_ref() {
            Ty::Con(con) => (con, true),
            _ => return Err("invalid checked Queue element type".into()),
        },
        _ => return Err("unsupported checked Queue element type".into()),
    };
    if con.indexed_origin.is_some() {
        return Err("indexed Queue element is outside checked admission".into());
    }
    let name = con.name.as_str();
    let builtin = match name {
        "Int" => Some("Int"),
        "Bool" => Some("Bool"),
        "String" => Some("String"),
        "Float" => Some("Float"),
        _ => None,
    };
    let identity = if let Some(name) = builtin {
        if app
            || con.display_prefix.is_some()
            || registry.struct_defs.contains_key(name)
            || registry.sum_type_defs.contains_key(name)
            || registry.type_aliases.contains_key(name)
        {
            return Err("shadowed or nonconcrete checked Queue builtin element".into());
        }
        Element::Builtin(name)
    } else {
        let context = context.ok_or("Queue nominal element needs selected context")?;
        let owner = context
            .nominal_owners
            .get(name)
            .ok_or("unselected Queue nominal element owner")?;
        if con
            .display_prefix
            .as_deref()
            .is_some_and(|prefix| prefix != owner.module.as_str())
            || !context.selected.struct_defs.get(name).is_some_and(|def| {
                def.name == name && def.generic_params.is_empty() && def.schema.is_none()
            })
            || registry.resource_types.contains(name)
            || registry.plaintext_types.contains(name)
            || registry.type_aliases.contains_key(name)
            || registry.sum_type_defs.contains_key(name)
        {
            return Err("checked Queue nominal element owner or kind disagrees".into());
        }
        verify_proof::model::check_contextual_nominal_layout(name, &context.selected, registry)?;
        Element::Struct(owner.id, name.to_owned())
    };
    if resolve_type(ty, registry) != identity.abi() {
        return Err("checked Queue element native ABI disagrees".into());
    }
    Ok(identity)
}

// Check the emitted label too, after (never instead of) resolving the
// semantic element. The lowerer distinguishes a nullary application from
// its constructor in specialization spelling even when the selected type
// checker treats them as the same ordinary struct.
fn specialization_symbol(ty: &Ty) -> Option<String> {
    let name = match ty {
        Ty::Con(con) => con.name.as_str(),
        Ty::App(head, args) if args.is_empty() => match head.as_ref() {
            Ty::Con(con) => con.name.as_str(),
            _ => return None,
        },
        _ => return None,
    };
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(queue_pop_specialization_symbol(ty))
}

fn queue_item<'a>(ty: &'a Ty, registry: &TypeRegistry) -> Result<&'a Ty, Failure> {
    let Ty::App(head, args) = ty else {
        return Err("expected a concrete checked Queue application".into());
    };
    let [item] = args.as_slice() else {
        return Err("invalid checked Queue arity".into());
    };
    if !matches!(head.as_ref(), Ty::Con(con) if con.name == "Queue" && con.display_prefix.is_none() && con.indexed_origin.is_none())
        || registry.struct_defs.contains_key("Queue")
        || registry.sum_type_defs.contains_key("Queue")
        || registry.type_aliases.contains_key("Queue")
        || resolve_type(ty, registry) != MirType::Ptr
    {
        return Err("checked Queue constructor or ABI disagrees".into());
    }
    Ok(item)
}

fn queue_element(
    ty: &Ty,
    registry: &TypeRegistry,
    context: Option<&CheckedLawContext>,
) -> Result<Element, Failure> {
    element(queue_item(ty, registry)?, registry, context)
}

fn checked_pair(
    ty: &Ty,
    item: &Element,
    registry: &TypeRegistry,
    context: Option<&CheckedLawContext>,
) -> Result<(), Failure> {
    let Ty::Tuple(parts) = ty else {
        return Err("Queue.pop must return a checked pair".into());
    };
    let [front, tail] = parts.as_slice() else {
        return Err("invalid checked Queue.pop result arity".into());
    };
    if element(front, registry, context)? != *item
        || queue_element(tail, registry, context)? != *item
    {
        return Err("checked Queue.pop result element identity disagrees".into());
    }
    Ok(())
}

fn is_queue_pop(field: &FieldAccess) -> bool {
    matches!(field.base(), Some(Expr::NameRef(base)) if base.text().as_deref() == Some("Queue"))
        && field.field().is_some_and(|token| token.text() == "pop")
}

// The checked marker must identify exactly the source-shaped candidates in
// both independently parsed bodies. A qualified spelling may be shadowed;
// it is not itself authority to classify a use as the builtin.
fn check_source_references(
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
) -> Result<(), Failure> {
    let shadowed = types
        .qualified_modules
        .get("Queue")
        .is_some_and(|names| names.iter().any(|name| name == "pop"));
    let mut ranges = Vec::new();
    for field in parse
        .syntax()
        .descendants()
        .filter_map(FieldAccess::cast)
        .filter(is_queue_pop)
    {
        let range = field.syntax().text_range();
        if shadowed
            || !types.queue_pop_references.contains(&range)
            || types.function_references.contains_key(&range)
            || ranges.contains(&range)
        {
            return Err("Queue.pop source lacks checked builtin identity".into());
        }
        ranges.push(range);
    }
    if ranges.len() != types.queue_pop_references.len() {
        return Err("checked Queue.pop marker lacks exact source identity".into());
    }
    Ok(())
}

fn checked_direct_call(
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    span: Span,
) -> Result<CallExpr, Failure> {
    let mut calls = parse
        .syntax()
        .descendants()
        .filter_map(CallExpr::cast)
        .filter(|call| {
            let Some(Expr::FieldAccess(field)) = call.callee() else {
                return false;
            };
            let range = field.syntax().text_range();
            span == Span::new(range.start().into(), range.end().into())
                && types.queue_pop_references.contains(&range)
                && !types.function_references.contains_key(&range)
                && is_queue_pop(&field)
        });
    let call = calls
        .next()
        .ok_or("Queue.pop requires an exact checked direct builtin call")?;
    if calls.next().is_some() {
        return Err("ambiguous Queue.pop checked call site".into());
    }
    Ok(call)
}

fn checked_use(
    request: &QueuePopUse,
    symbol: &str,
    item: &Element,
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    source: MirSourceId,
    context: Option<&CheckedLawContext>,
) -> Result<(Span, Expr), Failure> {
    let site = request
        .callee
        .filter(|site| site.file == source)
        .ok_or("Queue.pop origin lacks a checked local source use")?;
    let registry = &types.type_registry;
    if element(&request.element, registry, context)? != *item
        || specialization_symbol(&request.element).as_deref() != Some(symbol)
    {
        return Err("Queue.pop specialization reuse has a different checked element".into());
    }
    let call = checked_direct_call(parse, types, site.span)?;
    let callee = call.callee().ok_or("missing Queue.pop callee")?;
    let Some(Ty::Fun(params, result)) = types.types.get(&callee.syntax().text_range()) else {
        return Err("missing checked Queue.pop callable type".into());
    };
    let [queue] = params.as_slice() else {
        return Err("invalid Queue.pop checked callable arity".into());
    };
    if queue_element(queue, registry, context)? != *item {
        return Err("checked Queue.pop input element identity disagrees".into());
    }
    checked_pair(result, item, registry, context)?;
    if !matches!(result.as_ref(), Ty::Tuple(parts) if parts.first().and_then(specialization_symbol).as_deref() == Some(symbol))
    {
        return Err(
            "Queue.pop specialization origin disagrees with checked callable result".into(),
        );
    }
    let args = call.args();
    let [arg] = args.as_slice() else {
        return Err("invalid checked Queue.pop argument arity".into());
    };
    if queue_element(
        types
            .types
            .get(&arg.syntax().text_range())
            .ok_or("missing checked Queue.pop argument")?,
        registry,
        context,
    )? != *item
    {
        return Err("checked Queue.pop argument identity disagrees".into());
    }
    let range = call.syntax().text_range();
    checked_pair(
        types
            .types
            .get(&range)
            .ok_or("missing checked Queue.pop result")?,
        item,
        registry,
        context,
    )?;
    Ok((
        Span::new(range.start().into(), range.end().into()),
        arg.clone(),
    ))
}

// This first slice supports a queue variable or checked field projection,
// not an arbitrary recomputed, indirect or effectful queue operand. Match
// the checked source operand independently of the generated callee label.
fn operand_matches(
    source_expr: &Expr,
    mir: &MirExpr,
    types: &TypeckResult,
    source: MirSourceId,
) -> bool {
    let range = source_expr.syntax().text_range();
    let Some(ty) = types.types.get(&range) else {
        return false;
    };
    if resolve_type(ty, &types.type_registry) != *mir.ty() {
        return false;
    }
    match (source_expr, mir) {
        (Expr::NameRef(name), MirExpr::Var(actual, _)) => {
            name.text().as_deref() == Some(actual.as_str())
        }
        (
            Expr::FieldAccess(field),
            MirExpr::FieldAccess {
                source_span,
                object,
                field: name,
                ..
            },
        ) => {
            *source_span
                == Some(MirSourceSpan {
                    file: source,
                    span: Span::new(range.start().into(), range.end().into()),
                })
                && field
                    .field()
                    .is_some_and(|token| token.text() == name.as_str())
                && field
                    .base()
                    .is_some_and(|base| operand_matches(&base, object, types, source))
        }
        _ => false,
    }
}

fn args_of<'a>(
    expr: &'a MirExpr,
    symbol: &str,
    params: &[MirType],
    result: &MirType,
) -> Result<&'a [MirExpr], Failure> {
    match expr {
        MirExpr::Call {
            source_span: None,
            func,
            args,
            ty,
        } if ty == result
            && matches!(func.as_ref(), MirExpr::Var(name, MirType::FnPtr(p, r)) if name == symbol && p.as_slice() == params && r.as_ref() == result)
            && args.len() == params.len() =>
        {
            Ok(args)
        }
        _ => Err(format!("invalid generated Queue.pop wrapper operation `{symbol}`").into()),
    }
}

fn is_var(expr: &MirExpr, name: &str, ty: &MirType) -> bool {
    matches!(expr, MirExpr::Var(n, t) if n == name && t == ty)
}

fn check_wrapper(function: &MirFunction, item: &Element) -> Result<(), Failure> {
    if function.is_closure_fn
        || !function.captures.is_empty()
        || function.has_tail_calls
        || function.params.as_slice() != [("__queue".to_owned(), MirType::Ptr)]
        || function.return_type != MirType::Ptr
    {
        return Err("invalid generated Queue.pop wrapper ABI".into());
    }
    // Runtime peek returns a raw u64 slot. codegen's runtime_word_as uses
    // the checked element MIR type (including materializing a struct from
    // its boxed collection slot); __mesh_make_tuple packs the resulting
    // value into the tuple's field representation. Do not compare the
    // peek's typed MIR result to the runtime's raw word ABI or accept an
    // arbitrary Ptr result instead.
    let MirExpr::Let {
        name,
        ty: MirType::Ptr,
        value,
        body,
    } = &function.body
    else {
        return Err("generated Queue.pop must pop before peeking".into());
    };
    if name != "__rest"
        || !is_var(
            &args_of(value, "mesh_queue_pop", &[MirType::Ptr], &MirType::Ptr)?[0],
            "__queue",
            &MirType::Ptr,
        )
    {
        return Err("generated Queue.pop must pop the original queue".into());
    }
    let pair = args_of(
        body,
        "__mesh_make_tuple",
        &[MirType::Int, MirType::Int],
        &MirType::Ptr,
    )?;
    let front = args_of(&pair[0], "mesh_queue_peek", &[MirType::Ptr], &item.abi())?;
    if !is_var(&front[0], "__queue", &MirType::Ptr) || !is_var(&pair[1], "__rest", &MirType::Ptr) {
        return Err("generated Queue.pop must return original front then remaining queue".into());
    }
    Ok(())
}

// Function/closure overlays substitute variables; default-method overlays
// replace Self and can rebuild Nat terms. Outside this structural slice
// the original checker spelling is not an absence witness.
fn invariant_specialization_spelling(ty: &Ty) -> bool {
    match ty {
        Ty::Con(con) => con.name != "Self",
        Ty::App(..) | Ty::Tuple(..) | Ty::Fun(..) => {
            ty.parts().all(invariant_specialization_spelling)
        }
        Ty::Never => true,
        Ty::Var(_) | Ty::Nat(_) => false,
    }
}

// This comparison establishes semantic agreement, not symbol agreement.
// In particular an admitted ordinary nominal may be a constructor or a
// nullary application. For wider elements require structural identity too,
// without ignoring contradictory constructor display owners.
fn collision_types_agree(
    left: &Ty,
    right: &Ty,
    registry: &TypeRegistry,
    context: Option<&CheckedLawContext>,
) -> bool {
    match (
        element(left, registry, context),
        element(right, registry, context),
    ) {
        (Ok(left), Ok(right)) => left == right,
        (Ok(_), Err(_)) | (Err(_), Ok(_)) => false,
        (Err(_), Err(_)) => {
            left == right
                && match (left, right) {
                    (Ty::Con(left), Ty::Con(right)) => left.display_prefix == right.display_prefix,
                    _ => left
                        .parts()
                        .zip(right.parts())
                        .all(|(left, right)| collision_types_agree(left, right, registry, context)),
                }
        }
    }
}

// The lowerer can also synthesize Queue.pop through an unqualified stdlib
// import or receiver-method dispatch, neither of which supplies a checked
// qualified origin. Refuse these Queue-shaped candidates during collision
// accounting rather than silently extending the admitted source forms.
fn refuse_other_queue_forms(
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
) -> Result<(), Failure> {
    if types
        .stdlib_imports
        .get("pop")
        .is_some_and(|module| module == "Queue")
        || parse.tree().items().any(|item| {
            let Item::FromImportDecl(import) = item else {
                return false;
            };
            import
                .module_path()
                .is_some_and(|path| path.segments() == ["Queue"])
                && import.import_list().is_some_and(|list| {
                    list.names()
                        .any(|name| name.text().as_deref() == Some("pop"))
                })
        })
    {
        return Err("unsupported unqualified Queue.pop source form".into());
    }
    for call in parse.syntax().descendants().filter_map(CallExpr::cast) {
        let Some(Expr::FieldAccess(field)) = call.callee() else {
            continue;
        };
        if is_queue_pop(&field) || !field.field().is_some_and(|token| token.text() == "pop") {
            continue;
        }
        let range = field.syntax().text_range();
        let receiver = field
            .base()
            .and_then(|expr| types.types.get(&expr.syntax().text_range()));
        // A checked ordinary namespace call does not need a receiver type.
        // Otherwise, an absent or specialization-dependent receiver cannot
        // establish that this syntax never lowers as Queue's pop method.
        let possible_queue = match receiver {
            Some(ty) => {
                matches!(ty.con_name(), Some("Queue" | "Self"))
                    || (ty.con_name().is_none() && ty.has_type_vars())
            }
            None => !types.function_references.contains_key(&range),
        };
        if possible_queue {
            return Err("unsupported or ambiguous Queue.pop receiver source form".into());
        }
    }
    Ok(())
}

// A checked use of the same possible specialization must not disappear
// along with its MIR call/metadata. The emitted label is only a conservative
// collision filter here; checked_use establishes the full identity.
fn relevant_checked_uses(
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    symbol: &str,
    source: MirSourceId,
    context: Option<&CheckedLawContext>,
) -> Result<Vec<MirSourceSpan>, Failure> {
    check_source_references(parse, types)?;
    refuse_other_queue_forms(parse, types)?;
    let registry = &types.type_registry;
    let agrees = |left: &Ty, right: &Ty| collision_types_agree(left, right, registry, context);
    let mut uses = Vec::new();
    for range in &types.queue_pop_references {
        let span = Span::new(range.start().into(), range.end().into());
        let call = checked_direct_call(parse, types, span)?;
        let args = call.args();
        let [arg] = args.as_slice() else {
            return Err("invalid checked Queue.pop argument arity".into());
        };
        let Some(callable @ Ty::Fun(params, result)) = types.types.get(range) else {
            return Err("missing checked Queue.pop callable for collision scan".into());
        };
        // get_ty prefers spec_types: function and closure specialization
        // can replace any inference variable in the checked callable, and
        // default-method lowering can replace a Self constructor. Emission
        // records cannot prove the absence of such an effective use when
        // the emission itself is missing. Only invariant spellings can
        // exclude a collision in this concrete, check-only slice.
        if !invariant_specialization_spelling(callable) {
            return Err(
                "specialization-dependent checked Queue.pop callable cannot establish noncollision"
                    .into(),
            );
        }
        let [input] = params.as_slice() else {
            return Err("invalid Queue.pop checked callable arity".into());
        };
        let Ty::Tuple(parts) = result.as_ref() else {
            return Err("missing checked Queue.pop pair for collision scan".into());
        };
        let [front, tail] = parts.as_slice() else {
            return Err("invalid checked Queue.pop pair for collision scan".into());
        };
        let argument = types
            .types
            .get(&arg.syntax().text_range())
            .ok_or("missing checked Queue.pop argument")?;
        let call_result = types
            .types
            .get(&call.syntax().text_range())
            .ok_or("missing checked Queue.pop result")?;
        let Ty::Tuple(call_parts) = call_result else {
            return Err("missing checked Queue.pop call pair for collision scan".into());
        };
        let [call_front, call_tail] = call_parts.as_slice() else {
            return Err("invalid checked Queue.pop call pair for collision scan".into());
        };
        if !invariant_specialization_spelling(argument)
            || !invariant_specialization_spelling(call_result)
        {
            return Err(
                "specialization-dependent checked Queue.pop argument or result cannot establish noncollision"
                    .into(),
            );
        }
        let corroborating_elements = [
            queue_item(input, registry)?,
            queue_item(tail, registry)?,
            queue_item(argument, registry)?,
            call_front,
            queue_item(call_tail, registry)?,
        ];
        if corroborating_elements.iter().any(|ty| !agrees(ty, front)) {
            return Err(
                "checked Queue.pop callable and call element identity disagree for collision scan"
                    .into(),
            );
        }
        // The qualified lowerer reads the first returned element of the
        // effective callable. A matching label requires exact emission
        // validation, never an absence inference. To exclude a label,
        // independently corroborate its spelling as well as its identity
        // across all parameter/result/argument element representations.
        // Semantic agreement alone can equate Con(Entry) and App(Entry, [])
        // even though the lowerer flattens them differently.
        let spelling = queue_pop_specialization_symbol(front);
        if spelling == symbol {
            uses.push(MirSourceSpan { file: source, span });
        } else if corroborating_elements
            .iter()
            .any(|ty| queue_pop_specialization_symbol(ty) != spelling)
        {
            return Err(
                "ambiguous checked Queue.pop element spelling cannot establish noncollision".into(),
            );
        }
    }
    Ok(uses)
}

fn native_or_source_collision(
    module: &MirModule,
    signatures: &[LoweredSignature],
    symbol: &str,
) -> bool {
    module
        .native_functions
        .iter()
        .any(|f| f.name == symbol || f.symbol == symbol)
        || module.symbols.contains_key(symbol)
        || signatures.iter().any(|entry| entry.symbol == symbol)
}

fn checked_call_owner(
    function: &MirFunction,
    signatures: &[LoweredSignature],
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    source: MirSourceId,
    span: Span,
    item: &Element,
    context: Option<&CheckedLawContext>,
) -> Result<(), Failure> {
    let mut matches = signatures
        .iter()
        .filter(|entry| entry.symbol == function.name);
    let entry = matches
        .next()
        .ok_or("Queue.pop use lacks checked source function owner")?;
    if matches.next().is_some()
        || entry.source_file != Some(source)
        || u32::from(entry.declaration.start()) > span.start
        || u32::from(entry.declaration.end()) < span.end
        || types.types.get(&entry.declaration) != Some(&entry.signature)
        || entry.signature.has_type_vars()
        || !parse.tree().fn_defs().any(|def| {
            def.syntax().text_range() == entry.declaration
                && def.name().and_then(|name| name.text()).as_deref()
                    == Some(entry.source_name.as_str())
        })
    {
        return Err("Queue.pop use checked source function owner disagrees".into());
    }
    let mut recorded = entry.expression_types.iter().filter(|(range, _)| {
        u32::from(range.start()) == span.start && u32::from(range.end()) == span.end
    });
    let (_, result) = recorded
        .next()
        .ok_or("Queue.pop use missing checked lowered expression type")?;
    if recorded.next().is_some() {
        return Err("ambiguous Queue.pop lowered expression type".into());
    }
    checked_pair(result, item, &types.type_registry, context)?;
    // The caller may be an additional ordinary source function from a
    // different checked module, not one of the law's target/helpers. Apply
    // the same native representation gate to that exact lowered body too.
    verify_proof::model::check_contextual_function_representation(verify_proof::CheckedCallee {
        function,
        signature: &entry.signature,
        registry: &types.type_registry,
        lowering: Some(entry),
    })
}

fn validate_definition(
    module: &MirModule,
    signatures: &[LoweredSignature],
    origin: &QueuePopOrigin,
    item: &Element,
    parse: &mesh_parser::Parse,
    types: &TypeckResult,
    source: MirSourceId,
    context: Option<&CheckedLawContext>,
    expected_root: Option<&MirFunction>,
) -> Result<Vec<Span>, Failure> {
    if native_or_source_collision(module, signatures, &origin.symbol)
        || module
            .queue_pop_origins
            .iter()
            .filter(|o| o.symbol == origin.symbol)
            .count()
            != 1
        || module
            .functions
            .iter()
            .filter(|f| f.name == origin.symbol)
            .count()
            != 1
        || origin.uses.is_empty()
        || element(&origin.element, &types.type_registry, context)? != *item
        || specialization_symbol(&origin.element).as_deref() != Some(origin.symbol.as_str())
    {
        return Err("ambiguous or counterfeit checked Queue.pop definition origin".into());
    }
    let function = module
        .functions
        .get(origin.definition_index)
        .filter(|f| f.name == origin.symbol)
        .ok_or("Queue.pop emission does not identify its unique lowered definition")?;
    check_wrapper(function, item)?;
    let mut spans = Vec::new();
    for request in &origin.uses {
        let (span, operand) =
            checked_use(request, &origin.symbol, item, parse, types, source, context)?;
        if spans.iter().any(|(existing, _)| *existing == span) {
            return Err("duplicate checked Queue.pop use".into());
        }
        spans.push((span, operand));
    }
    if relevant_checked_uses(parse, types, &origin.symbol, source, context)?
        .iter()
        .any(|site| {
            origin
                .uses
                .iter()
                .filter(|request| request.callee == Some(*site))
                .count()
                != 1
        })
    {
        return Err("missing recorded direct Queue.pop source use".into());
    }
    let mut seen = Vec::new();
    for function in &module.functions {
        let mut allowed = Vec::new();
        for expression in function.body.descendants() {
            let MirExpr::Call {
                source_span,
                func,
                args,
                ty,
            } = expression
            else {
                continue;
            };
            if func.var_name() != Some(origin.symbol.as_str()) {
                continue;
            }
            let span = source_span
                .filter(|site| site.file == source)
                .map(|site| site.span)
                .ok_or("Queue.pop MIR call lacks its checked source site")?;
            if expected_root.is_some_and(|root| !std::ptr::eq(root, function))
                || !spans.iter().any(|(site, operand)| {
                    *site == span
                        && args.len() == 1
                        && operand_matches(operand, &args[0], types, source)
                })
                || seen.contains(&span)
                || func.ty() != &MirType::FnPtr(vec![MirType::Ptr], Box::new(MirType::Ptr))
                || ty != &MirType::Ptr
                || args.len() != 1
                || args[0].ty() != &MirType::Ptr
            {
                return Err("Queue.pop MIR call identity or ABI disagrees".into());
            }
            checked_call_owner(
                function, signatures, parse, types, source, span, item, context,
            )?;
            seen.push(span);
            allowed.push(func.as_ref());
        }
        for expression in function.body.descendants() {
            if (matches!(expression, MirExpr::Var(name, _) if name == &origin.symbol)
                && !allowed.iter().any(|var| std::ptr::eq(*var, expression)))
                || matches!(expression, MirExpr::MakeClosure { fn_name, .. } if fn_name == &origin.symbol)
            {
                return Err("Queue.pop specialization escapes its checked direct call".into());
            }
        }
    }
    if seen.len() != spans.len() {
        return Err("missing checked Queue.pop MIR call".into());
    }
    Ok(spans.into_iter().map(|(span, _)| span).collect())
}

// The caller has already validated the selected nominal owners and layouts
// against checked source and every actual native layout. Do not run this
// against first-wins merged MIR or supply these callees to a proof model.
pub(in crate::verify) fn check(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<LoweredSignature>],
    expected_module: &MirModule,
    expected: &MirFunction,
    entries: &[LoweredSignature],
    expected_source: MirSourceId,
) -> Result<CheckedQueueCalls, Failure> {
    let context = law.context.as_ref();
    let types = &law.expected_types;
    // The independently parsed expected and actual source must account for
    // the positive checker records, even if lowering has lost all uses.
    check_source_references(&law.expected, types)?;
    let mut admitted = Vec::new();
    if expected_module.queue_pop_origins.is_empty() && types.queue_pop_references.is_empty() {
        return Ok(CheckedQueueCalls {
            source: expected_source,
            calls: admitted,
        });
    }
    if modules.len() != project.compilation_order.len()
        || signatures.len() != modules.len()
        || checked.typeck.len() != project.module_parses.len()
        || expected_source.0 != project.module_parses.len()
    {
        return Err("Queue.pop checked project/source order disagrees".into());
    }
    // Explicitly trusted only for this canonical wrapper, independent of
    // the ordinary proof-model builtin table. No project/native shadowing.
    for module in modules.iter().chain(std::iter::once(expected_module)) {
        for symbol in ["mesh_queue_pop", "mesh_queue_peek", "__mesh_make_tuple"] {
            if module.functions.iter().any(|f| f.name == symbol)
                || native_or_source_collision(module, &[], symbol)
            {
                return Err(format!("shadowed Queue.pop runtime symbol `{symbol}`").into());
            }
        }
    }
    for entries in signatures
        .iter()
        .map(Vec::as_slice)
        .chain(std::iter::once(entries))
    {
        if entries.iter().any(|entry| {
            matches!(
                entry.symbol.as_str(),
                "mesh_queue_pop" | "mesh_queue_peek" | "__mesh_make_tuple"
            )
        }) {
            return Err("checked source collides with Queue.pop runtime identity".into());
        }
    }
    for origin in &expected_module.queue_pop_origins {
        let item = element(&origin.element, &types.type_registry, context)?;
        let spans = validate_definition(
            expected_module,
            entries,
            origin,
            &item,
            &law.expected,
            types,
            expected_source,
            context,
            Some(expected),
        )?;
        for span in spans {
            admitted.push((span, origin.symbol.clone()));
        }
        for (index, module) in modules.iter().enumerate() {
            if native_or_source_collision(module, &signatures[index], &origin.symbol) {
                return Err(
                    "source or native collision with checked Queue.pop specialization".into(),
                );
            }
            let id = project.compilation_order[index];
            let info = project
                .graph
                .modules
                .get(id.0 as usize)
                .ok_or("missing Queue.pop checked module owner")?;
            if info.id != id
                || project.graph.resolve(&info.name) != Some(id)
                || id.0 as usize >= checked.typeck.len()
            {
                return Err("Queue.pop checked module owner identity disagrees".into());
            }
            let actual_types = &checked.typeck[id.0 as usize];
            let actual_parse = &project.module_parses[id.0 as usize];
            let actual_source = MirSourceId(id.0 as usize);
            let has_definition = module.functions.iter().any(|f| f.name == origin.symbol);
            let mut origins = module
                .queue_pop_origins
                .iter()
                .filter(|o| o.symbol == origin.symbol);
            if let Some(copy) = origins.next() {
                if origins.next().is_some() || !has_definition {
                    return Err("ambiguous actual Queue.pop specialization origin".into());
                }
                validate_definition(
                    module,
                    &signatures[index],
                    copy,
                    &item,
                    actual_parse,
                    actual_types,
                    actual_source,
                    context,
                    None,
                )?;
            } else if has_definition || !relevant_checked_uses(actual_parse, actual_types, &origin.symbol, actual_source, context)?.is_empty() || module.functions.iter().any(|function| {
                function.body.descendants().into_iter().any(|expr| {
                    matches!(expr, MirExpr::Var(name, _) if name == &origin.symbol)
                        || matches!(expr, MirExpr::MakeClosure { fn_name, .. } if fn_name == &origin.symbol)
                })
            }) {
                return Err("actual Queue.pop specialization lacks checked emission origin".into());
            }
        }
    }
    // Each checker-recorded qualified use must have exactly one emitted,
    // directly checked call. Missing definitions or alias/indirect use may
    // not evade the old symbol guard by disappearing from the symbol set.
    if admitted.len() != types.queue_pop_references.len() {
        return Err("missing exact checked Queue.pop specialization use".into());
    }
    Ok(CheckedQueueCalls {
        source: expected_source,
        calls: admitted,
    })
}
