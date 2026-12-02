// Test-only observation of the narrow checked List.any predicate slice.
// This has no production caller, no ability to exempt a MIR use, and no
// proof/replay representation. See the remaining obligations in the handoff.
use super::*;
use mesh_codegen::mir::{
    lower::{lower_contextual_law_to_mir_with_signatures, LoweredSignature},
    types::resolve_type,
    BinOp, MirExpr, MirNativeFunction, MirPattern, MirType, MsgShape,
};
use mesh_parser::ast::expr::CallExpr;
use mesh_pkg::project::{check_project, load_modules, read_file};
use mesh_typeck::lexical_provenance::{
    checked_list_any_predicate, BindingKind, CheckedBinding, CheckedListAnyPredicate,
};

type Check<T> = Result<T, &'static str>;

fn require(condition: bool, reason: &'static str) -> Check<()> {
    if condition {
        Ok(())
    } else {
        Err(reason)
    }
}

fn at(node: &SyntaxNode, file: MirSourceId) -> MirSourceSpan {
    let range = node.text_range();
    MirSourceSpan {
        file,
        span: Span::new(range.start().into(), range.end().into()),
    }
}

fn variable(expr: &MirExpr, name: &str, ty: &MirType) -> bool {
    matches!(expr, MirExpr::Var(n, t) if n == name && t == ty)
}

fn fn_ptr(params: Vec<MirType>, result: MirType) -> MirType {
    MirType::FnPtr(params, Box::new(result))
}

fn closure_ty(param: MirType, result: MirType) -> MirType {
    MirType::Closure(vec![param], Box::new(result))
}

fn contains(root: &MirExpr, needle: &MirExpr) -> bool {
    root.descendants().iter().any(|e| std::ptr::eq(*e, needle))
}

fn path_to<'a>(root: &'a MirExpr, needle: &MirExpr, path: &mut Vec<&'a MirExpr>) -> bool {
    path.push(root);
    if std::ptr::eq(root, needle)
        || root
            .children()
            .into_iter()
            .any(|e| path_to(e, needle, path))
    {
        return true;
    }
    path.pop();
    false
}

fn native_alias(module: &MirModule, symbol: &str) -> bool {
    module
        .native_functions
        .iter()
        .any(|f| f.name == symbol || f.symbol == symbol)
}

fn functions<'a>(
    local: &'a MirModule,
    project: &'a [MirModule],
) -> impl Iterator<Item = &'a MirFunction> {
    std::iter::once(local)
        .chain(project)
        .flat_map(|m| &m.functions)
}

// The actual MakeClosure node chooses the symbol, not a generated-name
// convention. Its definition must be unique and local to the isolated
// expected module, and the node must be its ONLY use across both worlds.
fn unique_generated<'a>(
    local: &'a MirModule,
    project: &[MirModule],
    entries: &[LoweredSignature],
    symbol: &str,
    creation: &MirExpr,
) -> Check<&'a MirFunction> {
    let function =
        lowered_function(local, symbol).map_err(|_| "missing or duplicate generated definition")?;
    require(
        !project
            .iter()
            .any(|m| m.functions.iter().any(|f| f.name == symbol))
            && !std::iter::once(local)
                .chain(project)
                .any(|m| native_alias(m, symbol))
            && !entries.iter().any(|entry| entry.symbol == symbol)
            && !local.symbols.contains_key(symbol),
        "generated definition collides with project, native or source declaration",
    )?;
    let uses: Vec<_> = functions(local, project)
        .flat_map(|f| f.body.descendants())
        .filter(|e| {
            matches!(e, MirExpr::MakeClosure { fn_name, .. } if fn_name == symbol)
                || matches!(e, MirExpr::Var(name, _) if name == symbol)
        })
        .collect();
    require(
        matches!(uses.as_slice(), [only] if std::ptr::eq(*only, creation)),
        "generated callback has an independent or ambiguous use",
    )?;
    Ok(function)
}

// For this observation, only the two concrete scalar kinds and the ordinary
// selected Confirmation layout are needed. In particular Ptr equality
// cannot stand in for nominal/capture identity.
fn capture_representation(law: &BoundLaw, binding: &CheckedBinding) -> Check<(MirType, MsgShape)> {
    if binding.ty == Ty::string() {
        return Ok((MirType::String, MsgShape::String));
    }
    if binding.ty == Ty::int() {
        return Ok((MirType::Int, MsgShape::Scalar));
    }
    let context = law.context.as_ref().ok_or("missing nominal context")?;
    let nominal = context
        .nominal_owners
        .get("Confirmation")
        .ok_or("missing nominal capture owner")?;
    require(
        nominal.id == law.module_id
            && nominal.module == law.entry.target.module
            && nominal.dependency.is_none(),
        "nominal capture owner disagrees",
    )?;
    let selected = &context.selected;
    let def = selected
        .struct_defs
        .get("Confirmation")
        .ok_or("missing selected Confirmation")?;
    require(
        binding.ty.con_name() == Some("Confirmation")
            && !binding.ty.has_type_vars()
            && def.generic_params.is_empty()
            && def.schema.is_none()
            && def.fields
                == vec![
                    ("key".to_owned(), Ty::string()),
                    ("confirmed_at".to_owned(), Ty::int()),
                ]
            && !selected.is_resource_type(&binding.ty)
            && resolve_type(&binding.ty, selected) == MirType::Struct("Confirmation".into()),
        "capture is not the selected concrete ordinary Confirmation",
    )?;
    Ok((
        MirType::Struct("Confirmation".into()),
        MsgShape::Struct(
            "Confirmation".into(),
            vec![MsgShape::String, MsgShape::Scalar],
        ),
    ))
}

// Bind a capture to the visible parent MIR slot, rather than trusting a
// matching spelling/type in the generated function. This recognizes only
// the parameter and simple tuple-let corridors of this authentic fixture.
fn check_capture_scope(
    law: &BoundLaw,
    owner: &MirFunction,
    declaration: &FnDef,
    path: &[&MirExpr],
    call: &MirExpr,
    capture: &CheckedBinding,
    ty: &MirType,
    file: MirSourceId,
) -> Check<()> {
    let mut tuple_origins = Vec::new();
    for &ancestor in path {
        match ancestor {
            MirExpr::Let { name, body, .. } if name == &capture.name && contains(body, call) => {
                return Err("capture is hidden by a MIR let");
            }
            MirExpr::Match {
                scrutinee, arms, ..
            } => {
                for arm in arms.iter().filter(|arm| contains(&arm.body, call)) {
                    let MirPattern::Tuple(parts) = &arm.pattern else {
                        return Err("unsupported capture corridor pattern");
                    };
                    require(arm.guard.is_none(), "guarded capture corridor")?;
                    for (index, part) in parts.iter().enumerate() {
                        match part {
                            MirPattern::Var(name, binding_ty) if name == &capture.name => {
                                tuple_origins.push((scrutinee.as_ref(), index, binding_ty));
                            }
                            MirPattern::Var(..) | MirPattern::Wildcard => (),
                            _ => return Err("unsupported nested capture corridor pattern"),
                        }
                    }
                }
            }
            _ => (),
        }
    }
    match capture.site.kind {
        BindingKind::FunctionParameter(index) => {
            let source_param = declaration
                .param_list()
                .and_then(|params| params.params().nth(index))
                .ok_or("missing source capture parameter")?;
            require(
                capture.site.owner == declaration.syntax().text_range()
                    && capture.site.declaration == source_param.syntax().text_range()
                    && tuple_origins.is_empty()
                    && owner.params.get(index) == Some(&(capture.name.clone(), ty.clone())),
                "capture does not denote its checked function parameter",
            )
        }
        BindingKind::TupleLet(index) => {
            let mut matching = law
                .expected
                .syntax()
                .descendants()
                .filter_map(LetBinding::cast)
                .filter(|binding| binding.syntax().text_range() == capture.site.owner);
            let binding = matching.next().ok_or("missing checked source tuple let")?;
            require(
                matching.next().is_none(),
                "ambiguous checked source tuple let",
            )?;
            let initializer = binding
                .initializer()
                .ok_or("missing source tuple initializer")?;
            require(
                matches!(tuple_origins.as_slice(), [(scrutinee, pos, actual_ty)]
                    if *pos == index && *actual_ty == ty
                        && scrutinee.source_span() == Some(at(initializer.syntax(), file)))
                    && !owner.params.iter().any(|(name, _)| name == &capture.name),
                "capture does not denote its checked tuple-let initializer/index",
            )
        }
        _ => Err("unsupported capture binder for this observation"),
    }
}

fn check_adapter(adapter: &MirFunction, callback_ty: &MirType) -> Check<()> {
    require(
        adapter.is_closure_fn
            && !adapter.has_tail_calls
            && adapter.params
                == vec![
                    ("__env".to_owned(), MirType::Ptr),
                    ("__slot_0".to_owned(), MirType::Int),
                ]
            && adapter.return_type == MirType::Int
            && adapter.captures == vec![("__callback".to_owned(), callback_ty.clone())],
        "uniform adapter ABI or capture disagrees",
    )?;
    let MirExpr::Call {
        source_span: None,
        func,
        args,
        ty: MirType::Int,
    } = &adapter.body
    else {
        return Err("uniform adapter does not encode exactly one callback result");
    };
    require(
        variable(
            func,
            "__mesh_uniform_encode",
            &fn_ptr(vec![MirType::Bool], MirType::Int),
        ),
        "uniform result encoder ABI disagrees",
    )?;
    let [MirExpr::ClosureCall {
        source_span: None,
        closure,
        args,
        ty: MirType::Bool,
    }] = args.as_slice()
    else {
        return Err("uniform adapter does not invoke exactly one captured callback");
    };
    require(
        variable(closure, "__callback", callback_ty),
        "uniform adapter invokes wrong callback",
    )?;
    let [MirExpr::Call {
        source_span: None,
        func,
        args,
        ty: MirType::Ptr,
    }] = args.as_slice()
    else {
        return Err("uniform adapter does not decode exactly one slot");
    };
    require(
        variable(
            func,
            "__mesh_uniform_decode",
            &fn_ptr(vec![MirType::Int], MirType::Ptr),
        ) && matches!(args.as_slice(), [slot] if variable(slot, "__slot_0", &MirType::Int)),
        "uniform tuple slot decoder ABI or operand disagrees",
    )
}

fn source_binary(expr: &Expr) -> Check<(BinOp, Expr, Expr)> {
    let Expr::BinaryExpr(binary) = expr else {
        return Err("missing source binary predicate");
    };
    let op = match binary
        .op()
        .ok_or("missing source predicate operator")?
        .kind()
    {
        SyntaxKind::AMP_AMP => BinOp::And,
        SyntaxKind::EQ_EQ => BinOp::Eq,
        SyntaxKind::GT_EQ => BinOp::GtEq,
        _ => return Err("unsupported source predicate operator"),
    };
    Ok((
        op,
        binary.lhs().ok_or("missing source lhs")?,
        binary.rhs().ok_or("missing source rhs")?,
    ))
}

fn mir_binary<'a>(
    expr: &'a MirExpr,
    source: &Expr,
    file: MirSourceId,
) -> Check<(&'a MirExpr, &'a MirExpr)> {
    let (expected, _, _) = source_binary(source)?;
    match expr {
        MirExpr::BinOp {
            source_span,
            op,
            lhs,
            rhs,
            ty: MirType::Bool,
        } if *op == expected && *source_span == Some(at(source.syntax(), file)) => Ok((lhs, rhs)),
        _ => Err("lifted predicate operator, location or result disagrees"),
    }
}

fn check_predicate_body(
    lifted: &MirFunction,
    receipt: &CheckedListAnyPredicate,
    source: &mesh_parser::ast::expr::ClosureExpr,
    law: &BoundLaw,
    file: MirSourceId,
) -> Check<()> {
    // Exact body, not a scan that can miss additional effects, returns,
    // calls, guards, panic, control paths or a changed comparison.
    let MirExpr::Match {
        scrutinee,
        arms,
        ty: MirType::Bool,
        ..
    } = &lifted.body
    else {
        return Err("lifted predicate is not a single tuple match");
    };
    let [arm] = arms.as_slice() else {
        return Err("lifted predicate match arm count disagrees");
    };
    let MirPattern::Tuple(parts) = &arm.pattern else {
        return Err("lifted predicate tuple pattern disagrees");
    };
    let [first, second] = parts.as_slice() else {
        return Err("lifted predicate tuple arity disagrees");
    };
    require(
        variable(scrutinee, &receipt.parameter().name, &MirType::Ptr)
            && arm.guard.is_none()
            && matches!(first, MirPattern::Var(name, MirType::String) if name == &receipt.pattern()[0].name)
            && matches!(second, MirPattern::Var(name, MirType::Int) if name == &receipt.pattern()[1].name),
        "lifted predicate destructuring disagrees",
    )?;
    let body = source.body().ok_or("missing source closure body")?;
    let result = body
        .syntax()
        .children()
        .last()
        .and_then(Expr::cast)
        .ok_or("missing source predicate result")?;
    let (op, first_test, second_test) = source_binary(&result)?;
    require(op == BinOp::And, "source predicate is not a conjunction")?;
    let (first_mir, second_mir) = mir_binary(&arm.body, &result, file)?;
    for (i, (test, mir, ty)) in [
        (first_test, first_mir, MirType::String),
        (second_test, second_mir, MirType::Int),
    ]
    .into_iter()
    .enumerate()
    {
        let (_, _, source_rhs) = source_binary(&test)?;
        let (lhs, rhs) = mir_binary(mir, &test, file)?;
        require(
            variable(lhs, &receipt.pattern()[i].name, &ty),
            "lifted predicate reads wrong tuple part",
        )?;
        let reference = &receipt.references()[2 + i * 2];
        let capture = receipt
            .captures()
            .iter()
            .find(|b| b.site.declaration == reference.declaration)
            .ok_or("missing checked predicate capture occurrence")?;
        let (capture_ty, _) = capture_representation(law, capture)?;
        match source_rhs {
            Expr::NameRef(name) => require(
                name.syntax().text_range() == reference.reference
                    && name.text().as_deref() == Some(capture.name.as_str())
                    && capture_ty == ty
                    && variable(rhs, &capture.name, &ty),
                "lifted predicate scalar capture operand disagrees",
            )?,
            Expr::FieldAccess(field) => {
                let Some(Expr::NameRef(base)) = field.base() else {
                    return Err("missing source capture field base");
                };
                let field_name = field.field().ok_or("missing source capture field")?;
                require(
                    base.syntax().text_range() == reference.reference
                        && base.text().as_deref() == Some(capture.name.as_str())
                        && matches!(rhs, MirExpr::FieldAccess { source_span, object, field: name, ty: result }
                            if *source_span == Some(at(field.syntax(), file)) && name == field_name.text()
                                && result == &ty && variable(object, &capture.name, &capture_ty)),
                    "lifted predicate capture field disagrees",
                )?;
            }
            _ => return Err("unsupported lifted predicate capture operand"),
        }
    }
    Ok(())
}

// The producer remains an opaque value for proof purposes. For the
// authentic input, check that the observed MIR still reads cache.entries
// and calls the expected producer once, rather than accepting an unrelated
// pointer of List representation. This is not a Map builtin/proof adapter.
fn check_authentic_list_operand(
    law: &BoundLaw,
    source: &Expr,
    mir: &MirExpr,
    file: MirSourceId,
) -> Check<()> {
    let Expr::CallExpr(call) = source else {
        return Err("unsupported List.any producer source");
    };
    let Some(Expr::FieldAccess(callee)) = call.callee() else {
        return Err("unsupported producer callee");
    };
    require(
        matches!(callee.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("Map"))
            && callee.field().is_some_and(|name| name.text() == "to_list")
            && !law
                .expected_types
                .function_references
                .contains_key(&callee.syntax().text_range())
            && !law.expected_types.qualified_modules.contains_key("Map"),
        "producer source does not have the authentic qualified shape",
    )?;
    let args = call.args();
    let [Expr::FieldAccess(field)] = args.as_slice() else {
        return Err("unsupported producer argument");
    };
    require(
        matches!(field.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("cache"))
            && field.field().is_some_and(|name| name.text() == "entries")
            && law.expected_types.types.get(&field.syntax().text_range())
                == Some(&Ty::map(Ty::string(), Ty::int())),
        "producer source map projection disagrees",
    )?;
    let MirExpr::Call {
        source_span,
        func,
        args,
        ty: MirType::Ptr,
    } = mir
    else {
        return Err("producer MIR is not a direct list result");
    };
    require(
        *source_span == Some(at(source.syntax(), file))
            && variable(
                func,
                "mesh_map_to_list",
                &fn_ptr(vec![MirType::Ptr], MirType::Ptr),
            )
            && matches!(args.as_slice(), [MirExpr::FieldAccess { source_span, object, field: field_name, ty: MirType::Ptr }]
            if *source_span == Some(at(field.syntax(), file)) && field_name == "entries"
                && variable(object, "cache", &MirType::Struct("SdkRetryCache".into()))),
        "producer MIR map projection or call shape disagrees",
    )
}

// Test-only receipt; the source range and node-selected symbols are useful
// for mutation controls. Nothing here is usable as proof admission.
#[derive(Debug)]
struct Observation {
    call: MirSourceSpan,
    adapter: String,
    predicate: String,
}

fn observe(
    law: &BoundLaw,
    expected: &MirModule,
    entries: &[LoweredSignature],
    project: &[MirModule],
    file: MirSourceId,
) -> Check<Vec<Observation>> {
    let tree = law.expected.tree();
    let mut declarations = tree.fn_defs();
    let declaration = declarations.next().ok_or("missing expected source owner")?;
    let [entry] = entries else {
        return Err("missing unique monomorphic expected owner");
    };
    let symbol = mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
    require(
        declarations.next().is_none()
            && !entry.signature.has_type_vars()
            && entry.symbol == symbol
            && entry.source_name == law.entry.target.function
            && entry.source_file == Some(file)
            && entry.declaration == declaration.syntax().text_range()
            && entry.signature == law.signature
            && law.expected_types.types.get(&entry.declaration) == Some(&entry.signature)
            && law.context.as_ref().is_some_and(|context| {
                context.owner == law.module_id && context.module == law.entry.target.module
            }),
        "expected owner, source identity or concrete signature disagrees",
    )?;
    let owner =
        lowered_function(expected, &entry.symbol).map_err(|_| "ambiguous expected owner")?;
    require(
        !owner.is_closure_fn && owner.captures.is_empty() && expected.native_functions.is_empty(),
        "expected owner is not a source function",
    )?;
    let Ty::Fun(parameter_types, result) = &entry.signature else {
        return Err("expected owner lacks a callable signature");
    };
    let registry = &law.expected_types.type_registry;
    let parameter_names: Vec<_> = declaration
        .param_list()
        .ok_or("missing expected owner parameters")?
        .params()
        .map(|parameter| {
            parameter
                .name()
                .map(|name| name.text().to_owned())
                .ok_or("missing source parameter name")
        })
        .collect::<Check<_>>()?;
    require(
        parameter_names.len() == parameter_types.len()
            && owner.params
                == parameter_names
                    .into_iter()
                    .zip(parameter_types.iter().map(|ty| resolve_type(ty, registry)))
                    .collect::<Vec<_>>()
            && owner.return_type == resolve_type(result, registry),
        "expected owner MIR parameter or result ABI disagrees",
    )?;
    let confirmation_fields = vec![
        ("key".to_owned(), MirType::String),
        ("confirmed_at".to_owned(), MirType::Int),
    ];
    for definitions in [
        expected
            .structs
            .iter()
            .filter(|def| def.name == "Confirmation")
            .collect::<Vec<_>>(),
        project
            .iter()
            .flat_map(|module| &module.structs)
            .filter(|def| def.name == "Confirmation")
            .collect::<Vec<_>>(),
    ] {
        require(
            matches!(definitions.as_slice(), [def] if def.fields == confirmation_fields),
            "selected Confirmation MIR layout or owner disagrees",
        )?;
    }
    // No shadowed native/user declaration for the operations that these
    // exact shapes use, including the codegen's implicit string comparison.
    for name in [
        "mesh_list_any",
        "__mesh_uniform_encode",
        "__mesh_uniform_decode",
        "mesh_string_eq",
        "mesh_map_to_list",
        "mesh_tuple_nth",
        "mesh_tuple_first",
        "mesh_tuple_second",
    ] {
        require(
            !functions(expected, project).any(|f| f.name == name)
                && !std::iter::once(expected)
                    .chain(project)
                    .any(|m| native_alias(m, name)),
            "callback slice has a shadowed operation",
        )?;
    }
    let calls: Vec<_> = declaration.syntax().descendants().filter_map(CallExpr::cast)
        .filter(|call| matches!(call.callee(), Some(Expr::FieldAccess(field))
            if matches!(field.base(), Some(Expr::NameRef(name)) if name.text().as_deref() == Some("List"))
                && field.field().is_some_and(|field| field.text() == "any")))
        .collect();
    require(!calls.is_empty(), "missing checked List.any sites")?;
    let mut observations = Vec::new();
    let mut allowed_callees = Vec::new();
    for source in calls {
        let receipt = checked_list_any_predicate(
            &law.expected,
            &law.expected_types,
            source.syntax().text_range(),
        )?;
        require(
            entry.expression_types.get(&receipt.call()) == Some(&Ty::bool())
                && entry.expression_types.get(&receipt.closure())
                    == Some(&Ty::fun(vec![receipt.parameter().ty.clone()], Ty::bool())),
            "lowered owner has stale checked call or closure types",
        )?;
        let source_args = source.args();
        let [list, Expr::ClosureExpr(closure)] = source_args.as_slice() else {
            return Err("not an inline predicate");
        };
        let location = at(source.syntax(), file);
        let sites: Vec<_> = expected
            .functions
            .iter()
            .flat_map(|f| f.body.descendants())
            .filter(|e| e.source_span() == Some(location))
            .collect();
        let [call] = sites.as_slice() else {
            return Err("missing or ambiguous lowered source List.any site");
        };
        let MirExpr::Call {
            func,
            args,
            ty: MirType::Bool,
            ..
        } = call
        else {
            return Err("List.any site is not a direct Bool call");
        };
        // The MIR callee keeps the checked Mesh function-value signature;
        // codegen splits the actual uniform adapter into (fn, env) pointers.
        let callee = source.callee().ok_or("missing checked callee")?;
        let checked_ty = law
            .expected_types
            .types
            .get(&callee.syntax().text_range())
            .ok_or("missing checked List.any signature")?;
        let MirType::Closure(params, result) =
            resolve_type(checked_ty, &law.expected_types.type_registry)
        else {
            return Err("invalid checked List.any signature representation");
        };
        require(
            variable(func, "mesh_list_any", &MirType::FnPtr(params, result)),
            "List.any lowered callee or ABI disagrees",
        )?;
        allowed_callees.push(func.as_ref());
        let [list_mir, make_adapter @ MirExpr::MakeClosure {
            source_span: None,
            fn_name: adapter_name,
            captures,
            ty,
        }] = args.as_slice()
        else {
            return Err("List.any lacks one direct uniform callback");
        };
        require(
            list_mir.ty() == &MirType::Ptr
                && list_mir.source_span() == Some(at(list.syntax(), file))
                && ty == &closure_ty(MirType::Int, MirType::Int),
            "List.any argument representation disagrees",
        )?;
        check_authentic_list_operand(law, list, list_mir, file)?;
        let [make_predicate @ MirExpr::MakeClosure {
            source_span,
            fn_name: predicate_name,
            captures: capture_values,
            ty,
        }] = captures.as_slice()
        else {
            return Err("adapter does not capture exactly one source closure");
        };
        let callback_ty = closure_ty(MirType::Ptr, MirType::Bool);
        require(
            *source_span == Some(at(closure.syntax(), file)) && ty == &callback_ty,
            "source closure span or callable ABI disagrees",
        )?;
        let adapter = unique_generated(expected, project, entries, adapter_name, make_adapter)?;
        let lifted = unique_generated(expected, project, entries, predicate_name, make_predicate)?;
        check_adapter(adapter, &callback_ty)?;
        require(
            lifted.is_closure_fn
                && !lifted.has_tail_calls
                && lifted.params
                    == vec![
                        ("__env".to_owned(), MirType::Ptr),
                        (receipt.parameter().name.clone(), MirType::Ptr),
                    ]
                && lifted.return_type == MirType::Bool
                && lifted.captures.len() == receipt.captures().len()
                && capture_values.len() == receipt.captures().len(),
            "source closure ABI or capture multiplicity disagrees",
        )?;
        let mut path = Vec::new();
        require(
            path_to(&owner.body, call, &mut path),
            "callback is not owned by the expected function",
        )?;
        // Both genuine sites are conditions; the second must remain on
        // the right of its source short-circuit conjunction, not eagerly
        // evaluated or moved to a branch body.
        let parent = source
            .syntax()
            .parent()
            .ok_or("missing source condition owner")?;
        let if_source = if parent.kind() == SyntaxKind::BINARY_EXPR {
            let expression = Expr::cast(parent.clone()).ok_or("invalid source condition")?;
            let (op, _, right) = source_binary(&expression)?;
            require(
                op == BinOp::And && right.syntax() == source.syntax(),
                "unsupported source List.any condition",
            )?;
            parent.parent().ok_or("missing source if owner")?
        } else {
            parent.clone()
        };
        require(
            if_source.kind() == SyntaxKind::IF_EXPR,
            "List.any not used as source condition",
        )?;
        let control = path
            .iter()
            .find_map(|expr| match expr {
                MirExpr::If {
                    source_span, cond, ..
                } if *source_span == Some(at(&if_source, file)) => Some(cond.as_ref()),
                _ => None,
            })
            .ok_or("missing lowered source if owner")?;
        if parent.kind() == SyntaxKind::BINARY_EXPR {
            require(
                matches!(control, MirExpr::BinOp { source_span, op: BinOp::And, rhs, ty: MirType::Bool, .. }
                if *source_span == Some(at(&parent, file)) && std::ptr::eq(rhs.as_ref(), *call)),
                "List.any lost its short-circuit condition position",
            )?;
        } else {
            require(
                std::ptr::eq(control, *call),
                "List.any lost its direct condition position",
            )?;
        }
        for ((capture, declared), value) in receipt
            .captures()
            .iter()
            .zip(&lifted.captures)
            .zip(capture_values)
        {
            let (rep, shape) = capture_representation(law, capture)?;
            require(
                declared == &(capture.name.clone(), rep.clone())
                    && matches!(value, MirExpr::Shaped { value, shape: actual_shape }
                    if actual_shape == &shape && variable(value, &capture.name, &rep)),
                "source closure capture slot, type, order or shape disagrees",
            )?;
            check_capture_scope(law, owner, &declaration, &path, call, capture, &rep, file)?;
        }
        check_predicate_body(lifted, &receipt, closure, law, file)?;
        observations.push(Observation {
            call: location,
            adapter: adapter_name.clone(),
            predicate: predicate_name.clone(),
        });
    }
    require(
        expected
            .functions
            .iter()
            .flat_map(|f| f.body.descendants())
            .filter(|e| matches!(e, MirExpr::Var(name, _) if name == "mesh_list_any"))
            .all(|e| {
                allowed_callees
                    .iter()
                    .any(|allowed| std::ptr::eq(*allowed, e))
            }),
        "independent List.any function value or call lacks a checked site",
    )?;
    Ok(observations)
}

const REQUIREMENT: &str =
    include_str!("../tests/fixtures/context/actual_retry_cache/record_write_result.law");
const PATH: &str = "laws/record.law";

fn bind_authentic(requirement: &str, project: &ProjectData, checked: &CheckedProject) -> BoundLaw {
    let source = SourceFile::new(PathBuf::from(PATH), requirement.to_owned());
    let mut laws = bind_file(
        "bind-gatewaybatch",
        PATH,
        &source,
        mesh_parser::law::parse(requirement).unwrap(),
        project,
        checked,
    )
    .unwrap();
    assert_eq!(laws.len(), 1);
    laws.pop().unwrap()
}

fn function_mut<'a>(module: &'a mut MirModule, symbol: &str) -> &'a mut MirFunction {
    module
        .functions
        .iter_mut()
        .find(|f| f.name == symbol)
        .unwrap()
}

fn find_mut(expr: &mut MirExpr, test: impl Fn(&MirExpr) -> bool + Copy) -> Option<&mut MirExpr> {
    if test(expr) {
        return Some(expr);
    }
    expr.children_mut()
        .into_iter()
        .find_map(|child| find_mut(child, test))
}

fn creation_mut<'a>(module: &'a mut MirModule, symbol: &str) -> &'a mut MirExpr {
    module
        .functions
        .iter_mut()
        .find_map(|f| {
            find_mut(&mut f.body, |e| {
                matches!(e,
            MirExpr::MakeClosure { fn_name, .. } if fn_name == symbol)
            })
        })
        .unwrap()
}

fn refusal_still_exact(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<LoweredSignature>],
) {
    for backend in [Backend::Native, Backend::Reference] {
        for verdict in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let evidence = directory.path().join("proof");
            let failure = match prove(
                law,
                project,
                checked,
                modules,
                signatures,
                verify_proof::Settings {
                    emit: Some(&evidence),
                    verdict,
                },
                Mode::Verify(backend),
            ) {
                Err(error) => error,
                Ok(_) => panic!("unexpected admission, this observation must not enable proof"),
            };
            assert_eq!(failure.code, Code::LawUnverified);
            assert!(
                failure
                    .reason
                    .contains("unbound project function reference in expected helper MIR"),
                "{}",
                failure.reason
            );
            assert!(!evidence.exists());
        }
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    project: ProjectData,
    checked: CheckedProject,
    law: BoundLaw,
    modules: Vec<MirModule>,
    signatures: Vec<Vec<LoweredSignature>>,
    expected: MirModule,
    entries: Vec<LoweredSignature>,
    file: MirSourceId,
    owner_index: usize,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(
        root.join("mesh.toml"),
        include_str!("../tests/fixtures/context/actual_retry_cache/mesh.toml"),
    )
    .unwrap();
    fs::write(
        root.join("sdk_retry_cache.mpl"),
        include_str!("../tests/fixtures/context/actual_retry_cache/sdk_retry_cache.mpl"),
    )
    .unwrap();
    fs::create_dir(root.join("laws")).unwrap();
    fs::write(root.join(PATH), REQUIREMENT).unwrap();
    let project = load_modules(root, None, &[], false, &read_file).unwrap();
    let mut checked = check_project(&project, false);
    assert!(checked.typeck.iter().all(|result| result.errors.is_empty()));
    let law = bind_authentic(REQUIREMENT, &project, &checked);
    assert_eq!(law.entry.target.module, "SdkRetryCache");
    assert_eq!(law.entry.target.function, "record_write_result");
    assert_eq!(
        law.entry.requirement_digest,
        "bf66e1c4c749bfea547c073dae5c7168fba5439095b3811def213cd09dcfe9bc"
    );
    let actual_owner = project.graph.resolve("SdkRetryCache").unwrap();
    assert_eq!(law.module_id, actual_owner);
    let ids = source_ids(&project);
    let mut lowering = crate::VerificationLowering::default();
    let modules = crate::lower_checked_modules(
        &project,
        &mut checked,
        |parse| ids.get(&std::ptr::from_ref(parse)).copied(),
        &[],
        Some(&mut lowering),
        &mut Reporter::stderr(mesh_diagnostics::Format::Json),
    )
    .unwrap();
    let owner_index = project
        .compilation_order
        .iter()
        .position(|id| *id == actual_owner)
        .unwrap();
    let actual = lowered_function(&modules[owner_index], &law.symbol).unwrap();
    let actual_entries: Vec<_> = lowering.signatures[owner_index]
        .iter()
        .filter(|entry| entry.symbol == law.symbol)
        .collect();
    let [actual_entry] = actual_entries.as_slice() else {
        panic!("missing exact actual owner");
    };
    assert_eq!(
        actual_entry.source_file,
        Some(MirSourceId(actual_owner.0 as usize))
    );
    assert_eq!(actual_entry.signature, law.signature);
    assert_eq!(actual_entry.source_name, law.entry.target.function);
    verify_proof::require_unambiguous_definition(&modules, actual).unwrap();

    let file = MirSourceId(project.module_parses.len());
    let (expected, entries) = lower_contextual_law_to_mir_with_signatures(
        &law.expected,
        &law.expected_types,
        &law.context.as_ref().unwrap().selected,
        file,
    )
    .unwrap();
    Fixture {
        _directory: directory,
        project,
        checked,
        law,
        modules,
        signatures: lowering.signatures,
        expected,
        entries,
        file,
        owner_index,
    }
}

fn observations(f: &Fixture) -> [Observation; 2] {
    observe(&f.law, &f.expected, &f.entries, &f.modules, f.file)
        .unwrap()
        .try_into()
        .unwrap_or_else(|_| panic!("expected exactly two authentic observations"))
}

#[test]
fn authentic_list_any_uniform_slot_and_lifted_predicate_observation_only() {
    let f = fixture();
    refusal_still_exact(&f.law, &f.project, &f.checked, &f.modules, &f.signatures);
    let [first, second] = observations(&f);
    let expected = &f.expected;
    assert_ne!(first.call, second.call);
    assert_ne!(first.adapter, second.adapter);
    assert_ne!(first.predicate, second.predicate);
    assert_eq!(
        lowered_function(expected, &first.predicate)
            .unwrap()
            .captures,
        vec![
            ("key".to_owned(), MirType::String),
            ("now".to_owned(), MirType::Int)
        ]
    );
    assert_eq!(
        lowered_function(expected, &second.predicate)
            .unwrap()
            .captures,
        vec![(
            "discarded".to_owned(),
            MirType::Struct("Confirmation".into())
        )]
    );
}

#[test]
fn authentic_list_any_observation_refuses_stale_capture_and_adapter_shapes() {
    let f = fixture();
    let [first, second] = observations(&f);
    let Fixture {
        law,
        expected,
        entries,
        modules,
        file,
        ..
    } = &f;
    let file = *file;
    // Same source and types, stale file/span on the lowering or the
    // expected source owner. Neither can be a source binding.
    let mut stale = entries.to_vec();
    stale[0].source_file = Some(MirSourceId(file.0 + 1));
    assert_eq!(
        observe(law, expected, &stale, modules, file).unwrap_err(),
        "expected owner, source identity or concrete signature disagrees"
    );
    let mut stale = (*expected).clone();
    let MirExpr::MakeClosure { source_span, .. } = creation_mut(&mut stale, &first.predicate)
    else {
        unreachable!()
    };
    *source_span = None;
    assert_eq!(
        observe(law, &stale, entries, modules, file).unwrap_err(),
        "source closure span or callable ABI disagrees"
    );

    // Reordered capture values with an otherwise unchanged callback.
    let mut changed = (*expected).clone();
    let MirExpr::MakeClosure { captures, .. } = creation_mut(&mut changed, &first.predicate) else {
        unreachable!()
    };
    captures.swap(0, 1);
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "source closure capture slot, type, order or shape disagrees"
    );
    let mut changed = (*expected).clone();
    let MirExpr::MakeClosure { captures, .. } = creation_mut(&mut changed, &second.predicate)
    else {
        unreachable!()
    };
    let MirExpr::Shaped { shape, .. } = &mut captures[0] else {
        unreachable!()
    };
    *shape = MsgShape::Shared;
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "source closure capture slot, type, order or shape disagrees"
    );

    let mut changed = (*expected).clone();
    let MirExpr::MakeClosure { captures, .. } = creation_mut(&mut changed, &first.predicate) else {
        unreachable!()
    };
    let MirExpr::Shaped { value, .. } = &mut captures[1] else {
        unreachable!()
    };
    *value = Box::new(MirExpr::Var("another_int".into(), MirType::Int));
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "source closure capture slot, type, order or shape disagrees"
    );

    let mut changed = (*expected).clone();
    let owner = function_mut(&mut changed, &entries[0].symbol);
    let MirExpr::Match { scrutinee, .. } = find_mut(&mut owner.body, |e| {
        matches!(e, MirExpr::Match { arms, .. } if arms.iter().any(|arm|
            matches!(&arm.pattern, MirPattern::Tuple(parts) if parts.iter().any(|part|
                matches!(part, MirPattern::Var(name, _) if name == "discarded")))))
    })
    .unwrap() else {
        unreachable!()
    };
    let MirExpr::Call { source_span, .. } = scrutinee.as_mut() else {
        unreachable!()
    };
    *source_span = None;
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "capture does not denote its checked tuple-let initializer/index"
    );

    let mut changed = (*expected).clone();
    changed
        .structs
        .iter_mut()
        .find(|def| def.name == "Confirmation")
        .unwrap()
        .fields
        .swap(0, 1);
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "selected Confirmation MIR layout or owner disagrees"
    );

    // A different runtime intrinsic of the same apparent callable type
    // and a changed surrounding short-circuit guard are not this site.
    let mut changed = (*expected).clone();
    let owner = function_mut(&mut changed, &entries[0].symbol);
    let MirExpr::Call { func, .. } =
        find_mut(&mut owner.body, |e| e.source_span() == Some(first.call)).unwrap()
    else {
        unreachable!()
    };
    let MirExpr::Var(name, _) = func.as_mut() else {
        unreachable!()
    };
    *name = "mesh_list_all".to_owned();
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "List.any lowered callee or ABI disagrees"
    );
    let mut changed = (*expected).clone();
    let owner = function_mut(&mut changed, &entries[0].symbol);
    let MirExpr::BinOp { op, .. } = find_mut(&mut owner.body, |e| {
        matches!(e,
        MirExpr::BinOp { op: BinOp::And, rhs, .. } if rhs.source_span() == Some(second.call))
    })
    .unwrap() else {
        unreachable!()
    };
    *op = BinOp::Or;
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "List.any lost its short-circuit condition position"
    );

    // Uniform-slot invocation must decode precisely one input and encode
    // precisely the callback result; a matching ABI alone is insufficient.
    let mut changed = (*expected).clone();
    function_mut(&mut changed, &first.adapter).body = MirExpr::IntLit(1, MirType::Int);
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "uniform adapter does not encode exactly one callback result"
    );
    let mut changed = (*expected).clone();
    function_mut(&mut changed, &first.adapter).params[1].1 = MirType::Ptr;
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "uniform adapter ABI or capture disagrees"
    );
}

#[test]
fn authentic_list_any_observation_refuses_collisions_independent_use_and_generic_types() {
    let mut f = fixture();
    let [first, _] = observations(&f);
    let Fixture {
        law,
        expected,
        entries,
        modules,
        file,
        owner_index,
        ..
    } = &mut f;
    let (file, owner_index) = (*file, *owner_index);
    // A foreign/native collision or an independent generated-symbol use
    // must not become authorized merely because the genuine site exists.
    let mut foreign = modules.to_vec();
    foreign[0].native_functions.push(MirNativeFunction {
        name: "unrelated".into(),
        symbol: "mesh_list_any".into(),
        params: vec![],
        return_type: MirType::Bool,
    });
    assert_eq!(
        observe(law, expected, entries, &foreign, file).unwrap_err(),
        "callback slice has a shadowed operation"
    );
    let mut foreign = modules.to_vec();
    foreign[0]
        .functions
        .push(lowered_function(expected, &first.adapter).unwrap().clone());
    assert_eq!(
        observe(law, expected, entries, &foreign, file).unwrap_err(),
        "generated definition collides with project, native or source declaration"
    );
    let mut changed = (*expected).clone();
    let independent = creation_mut(&mut changed, &first.adapter).clone();
    let mut foreign = modules.to_vec();
    let mut other = lowered_function(&modules[owner_index], &law.symbol)
        .unwrap()
        .clone();
    other.name = "independent_use".into();
    other.body = independent;
    foreign[0].functions.push(other);
    assert_eq!(
        observe(law, expected, entries, &foreign, file).unwrap_err(),
        "generated callback has an independent or ambiguous use"
    );

    // A generic or incomplete checked source signature cannot justify a
    // concrete ABI, even when the existing lowered bytes were valid.
    let mut generic = entries.to_vec();
    generic[0].signature = Ty::Var(mesh_typeck::ty::TyVar(9999));
    assert_eq!(
        observe(law, expected, &generic, modules, file).unwrap_err(),
        "expected owner, source identity or concrete signature disagrees"
    );
    let calls: Vec<_> = law
        .expected
        .syntax()
        .descendants()
        .filter_map(CallExpr::cast)
        .filter(|call| at(call.syntax(), file) == first.call)
        .collect();
    assert_eq!(calls.len(), 1);
    let range = calls[0].syntax().text_range();
    let old = law
        .expected_types
        .types
        .insert(range, Ty::Var(mesh_typeck::ty::TyVar(9999)))
        .unwrap();
    assert_eq!(
        observe(law, expected, entries, modules, file).unwrap_err(),
        "checked List.any predicate signature disagrees"
    );
    law.expected_types.types.insert(range, old);
}

#[test]
fn authentic_list_any_observation_refuses_stale_predicate_and_keeps_mutated_law_unverified() {
    let f = fixture();
    let [first, _] = observations(&f);
    let Fixture {
        law,
        expected,
        entries,
        modules,
        file,
        project,
        checked,
        signatures,
        ..
    } = &f;
    let file = *file;
    // Operators can mutate without changing a source range or the
    // closure's ABI/lexical references. The independently bound source
    // and the lifted body must still agree exactly.
    let mut changed = (*expected).clone();
    let lifted = function_mut(&mut changed, &first.predicate);
    let MirExpr::BinOp { op, .. } = find_mut(&mut lifted.body, |e| {
        matches!(
            e,
            MirExpr::BinOp {
                op: BinOp::GtEq,
                ..
            }
        )
    })
    .unwrap() else {
        unreachable!()
    };
    *op = BinOp::Eq;
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "lifted predicate operator, location or result disagrees"
    );
    let mut changed = (*expected).clone();
    function_mut(&mut changed, &first.predicate).body =
        MirExpr::Return(Box::new(MirExpr::BoolLit(false, MirType::Bool)), None);
    assert_eq!(
        observe(law, &changed, entries, modules, file).unwrap_err(),
        "lifted predicate is not a single tuple match"
    );
    let mutant = REQUIREMENT.replace(
        "stamp == discarded.confirmed_at",
        "stamp >= discarded.confirmed_at",
    );
    assert_ne!(mutant, REQUIREMENT);
    assert_eq!(mutant.len(), REQUIREMENT.len());
    let mutant = bind_authentic(&mutant, project, checked);
    assert_ne!(
        mutant.entry.requirement_digest,
        law.entry.requirement_digest
    );
    assert_eq!(
        observe(&mutant, expected, entries, modules, file).unwrap_err(),
        "lifted predicate operator, location or result disagrees"
    );
    // Even independently lowering the altered source does not prove it.
    let (mutant_mir, mutant_entries) = lower_contextual_law_to_mir_with_signatures(
        &mutant.expected,
        &mutant.expected_types,
        &mutant.context.as_ref().unwrap().selected,
        file,
    )
    .unwrap();
    assert_eq!(
        observe(&mutant, &mutant_mir, &mutant_entries, modules, file)
            .unwrap()
            .len(),
        2
    );
    refusal_still_exact(&mutant, project, checked, modules, signatures);
}
