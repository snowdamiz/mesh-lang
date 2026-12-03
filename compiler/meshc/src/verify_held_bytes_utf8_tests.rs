//! Held decode-only binding for the actual Cursor and reference Result paths.
//! No String variable/model admission, Regex evaluation or public record premise.
use super::*;
use mesh_parser::ast::pat::Pattern;
use mesh_verify_core::held_list_universal::bytes::slice::utf8::{
    HeldUtf8, StringValue, INVALID_UTF8,
};

fn decode_source(function: &SyntaxNode) -> ReadResult<Expr> {
    let calls = function.descendants().filter_map(Expr::cast).filter(|expr| {
        matches!(expr, Expr::CallExpr(call) if matches!(call.callee(), Some(Expr::FieldAccess(field))
            if field.base().is_some_and(|base|is_name(&base,"Bytes")) && field.field().is_some_and(|name|name.text()=="to_utf8")))
    }).collect::<Vec<_>>();
    let [expr] = calls.as_slice() else {
        return Err("missing unique Bytes.to_utf8 source call");
    };
    Ok(expr.clone())
}

fn check_decode(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    part: &str,
) -> ReadResult<()> {
    let Expr::CallExpr(call) = source else {
        return Err("wrong decode source");
    };
    let Some(Expr::FieldAccess(callee)) = call.callee() else {
        return Err("wrong decode callee");
    };
    let result = Ty::result(Ty::string(), Ty::string());
    require!(
        !reader.ty.qualified_modules.contains_key("Bytes")
            && callee.base().is_some_and(|b| is_name(&b, "Bytes"))
            && callee.field().is_some_and(|n| n.text() == "to_utf8")
            && !reader
                .ty
                .function_references
                .contains_key(&callee.syntax().text_range())
            && reader.ty.types.get(&callee.syntax().text_range())
                == Some(&Ty::fun(vec![Ty::bytes()], result.clone())),
        "wrong checked Bytes.to_utf8 signature"
    );
    require!(
        reader.lowered(source, mir, &result),
        "wrong checked decode result/span"
    );
    let MirExpr::Call { func, args, ty, .. } = mir else {
        return Err("wrong native decode call");
    };
    require!(
        func.var_name() == Some("mesh_bytes_to_utf8")
            && func.ty() == &MirType::FnPtr(vec![MirType::Ptr], Box::new(MirType::Ptr))
            && *ty == mesh_codegen::mir::types::resolve_type(&result, &reader.ty.type_registry)
            && matches!(ty,MirType::SumType(name) if sum_type_base(name)=="Result"),
        "wrong native decode ABI/result"
    );
    let arguments = call.args();
    require!(
        arguments.len() == 1 && args.len() == 1,
        "wrong decode arity"
    );
    require!(
        is_name(&arguments[0], part)
            && reader.checked(&arguments[0], &Ty::bytes())
            && args[0].var_name() == Some(part)
            && args[0].ty() == &MirType::Ptr,
        "wrong checked decode input lineage/type"
    );
    Ok(())
}

// The try operator uses a generic pointer for the same error type in an early
// return. Source case substitutes the Result type parameters in explicit binders.
fn exact_payload(
    arms: &[mesh_codegen::mir::MirMatchArm],
    variant: &str,
    expected: MirType,
) -> ReadResult<()> {
    let (name, _) = result_arm(arms, variant)?;
    require!(
        arms.iter().any(|a| matches!(&a.pattern,
        MirPattern::Constructor{variant:v,fields,bindings,..} if v==variant
        && fields.len()==1
        && matches!(&fields[0],MirPattern::Var(n,ty) if n==name && *ty==expected)
        && bindings.as_slice()==[(name.to_owned(),expected.clone())])),
        "wrong exact slice Result payload type"
    );
    Ok(())
}
fn returned_error(
    expr: &MirExpr,
    name: &str,
    expected_payload: MirType,
    expected_result: &MirType,
) -> ReadResult<()> {
    let MirExpr::ConstructVariant {
        type_name,
        variant,
        fields,
        ty,
        ..
    } = expr
    else {
        return Err("wrong decode error forwarding");
    };
    require!(
        sum_type_base(type_name) == "Result"
            && variant == "Err"
            && ty == expected_result
            && fields.len() == 1
            && fields[0].var_name() == Some(name)
            && fields[0].ty() == &expected_payload,
        "wrong decode error forwarding"
    );
    Ok(())
}

struct CursorDecode {
    identity: [u8; 32],
    module_index: usize,
    symbol: String,
    span: MirSourceSpan,
    slice_span: MirSourceSpan,
}
fn cursor_decode(fixture: &Fixture) -> ReadResult<CursorDecode> {
    let slice = bind_cursor(fixture)?;
    let owner = fixture.law.context.as_ref().unwrap().nominal_owners["ScanInput"].id;
    let id = owner.0 as usize;
    let typeck = &fixture.checked.typeck[id];
    let parse = &fixture.project.module_parses[id];
    let f = parse
        .tree()
        .fn_defs()
        .find(|f| f.name().and_then(|n| n.text()).as_deref() == Some("slice"))
        .ok_or("missing decode declaration")?;
    let entry = fixture.signatures[slice.module_index]
        .iter()
        .find(|e| e.symbol == slice.symbol && e.declaration == f.syntax().text_range())
        .ok_or("missing decode lowering")?;
    let mir = lowered_function(&fixture.modules[slice.module_index], &slice.symbol)
        .map_err(|_| "missing Cursor decode MIR")?;
    require!(
        !fixture.modules.iter().any(
            |m| m.functions.iter().any(|f| f.name == "mesh_bytes_to_utf8")
                || m.native_functions
                    .iter()
                    .any(|f| f.name == "mesh_bytes_to_utf8" || f.symbol == "mesh_bytes_to_utf8")
        ),
        "shadowed native decode"
    );
    let source = decode_source(f.syntax())?;
    let span = source_span(owner, source.syntax());
    let reader = SiteReader {
        id: owner,
        nominal: "ScanInput",
        field: "raw",
        ty: typeck,
        entry,
    };
    let block = f.body().ok_or("missing Cursor decode body")?;
    let bindings = block
        .syntax()
        .children()
        .filter_map(LetBinding::cast)
        .collect::<Vec<_>>();
    let [binding] = bindings.as_slice() else {
        return Err("wrong Cursor decode source binding");
    };
    let Some(Expr::TryExpr(initializer)) = binding.initializer() else {
        return Err("wrong Cursor decode source try");
    };
    let slice_source = slice_source(f.syntax())?;
    require!(
        binding.name().and_then(|n| n.text()).as_deref() == Some("part")
            && initializer
                .operand()
                .is_some_and(|op| op.syntax().text_range() == slice_source.syntax().text_range())
            && typeck.types.get(&initializer.syntax().text_range()) == Some(&Ty::bytes())
            && block
                .tail_expr()
                .is_some_and(|tail| tail.syntax().text_range() == source.syntax().text_range()),
        "wrong Cursor decode source lineage"
    );
    let candidates = mir
        .body
        .descendants()
        .into_iter()
        .filter_map(|expr| match expr {
            MirExpr::Let {
                name,
                ty,
                value,
                body,
            } if name == "part" => Some((ty, value.as_ref(), body.as_ref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(ty, value, decode)] = candidates.as_slice() else {
        return Err("missing unique Cursor decode binding");
    };
    let MirExpr::Match {
        scrutinee,
        arms,
        ty: match_ty,
        ..
    } = value
    else {
        return Err("wrong Cursor decode try binding");
    };
    require!(
        **ty == MirType::Ptr
            && *match_ty == MirType::Ptr
            && scrutinee.source_span() == Some(slice.span),
        "wrong Cursor decode try type/lineage"
    );
    exact_payload(arms, "Ok", MirType::Ptr)?;
    exact_payload(arms, "Err", MirType::Ptr)?;
    let (part, ok_body) = result_arm(arms, "Ok")?;
    let (err, err_body) = result_arm(arms, "Err")?;
    require!(
        ok_body.var_name() == Some(part) && ok_body.ty() == &MirType::Ptr,
        "wrong Cursor try success type"
    );
    let MirExpr::Return(returned, _) = err_body else {
        return Err("wrong Cursor decode early return");
    };
    let result = mesh_codegen::mir::types::resolve_type(
        &Ty::result(Ty::string(), Ty::string()),
        &typeck.type_registry,
    );
    returned_error(returned, err, MirType::Ptr, &result)?;
    check_decode(&reader, &source, decode, "part")?;
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-exact-cursor-decode-v1\0");
    hash.update(slice.identity);
    hash.update(span.span.start.to_le_bytes());
    hash.update(span.span.end.to_le_bytes());
    Ok(CursorDecode {
        identity: hash.finalize().into(),
        module_index: slice.module_index,
        symbol: slice.symbol,
        span,
        slice_span: slice.span,
    })
}

// Bind the produced Result to the actual downstream case. In the laws an
// error is discarded and yields at; its identity is not a String default.
fn decoded_consumer(
    reader: &SiteReader<'_>,
    function: &SyntaxNode,
    body: &MirExpr,
    inner: &Expr,
    expected: &MirType,
) -> ReadResult<()> {
    let bindings = function
        .descendants()
        .filter_map(LetBinding::cast)
        .filter(|binding| binding.name().and_then(|n| n.text()).as_deref() == Some("decoded"))
        .collect::<Vec<_>>();
    let [binding] = bindings.as_slice() else {
        return Err("missing reference decoded binding");
    };
    require!(
        binding
            .initializer()
            .is_some_and(|e| e.syntax().text_range() == inner.syntax().text_range())
            && reader.checked(inner, &Ty::result(Ty::string(), Ty::string())),
        "wrong reference decoded initializer"
    );
    let cases = function.descendants().filter_map(Expr::cast).filter(|e|matches!(e,Expr::CaseExpr(case) if case.scrutinee().is_some_and(|e|is_name(&e,"decoded")))).collect::<Vec<_>>();
    let [source] = cases.as_slice() else {
        return Err("missing reference decoded consumer");
    };
    let Expr::CaseExpr(case) = source else {
        unreachable!()
    };
    let source_value = case.scrutinee().ok_or("missing decoded scrutinee")?;
    require!(
        reader.checked(&source_value, &Ty::result(Ty::string(), Ty::string())),
        "wrong checked decoded scrutinee"
    );
    let mut written = case.arms();
    let ok = written.next().ok_or("missing decoded Ok arm")?;
    let Some(Pattern::Constructor(pat)) = ok.pattern() else {
        return Err("wrong decoded Ok source pattern");
    };
    let fields = pat.fields().collect::<Vec<_>>();
    let [Pattern::Ident(name)] = fields.as_slice() else {
        return Err("wrong decoded Ok source binder");
    };
    let name_text = name
        .name()
        .ok_or("missing decoded Ok source name")?
        .text()
        .to_owned();
    require!(
        pat.variant_name().is_some_and(|n| n.text() == "Ok")
            && ok.guard().is_none()
            && reader.ty.types.get(&name.syntax().text_range()) == Some(&Ty::string()),
        "wrong checked decoded String payload"
    );
    let err = written.next().ok_or("missing decoded Err arm")?;
    let Some(Pattern::Constructor(pat)) = err.pattern() else {
        return Err("wrong decoded Err source pattern");
    };
    let fields = pat.fields().collect::<Vec<_>>();
    require!(
        pat.variant_name().is_some_and(|n| n.text() == "Err")
            && matches!(fields.as_slice(), [Pattern::Wildcard(_)])
            && err.guard().is_none()
            && written.next().is_none()
            && err
                .body()
                .is_some_and(|e| is_name(&e, "at") && reader.checked(&e, &Ty::int())),
        "wrong decoded error selection"
    );
    let candidates = body
        .descendants()
        .into_iter()
        .filter_map(|e| match e {
            MirExpr::Let {
                name,
                ty,
                value,
                body,
            } if name == "decoded" => Some((ty, value.as_ref(), body.as_ref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(ty, value, selected)] = candidates.as_slice() else {
        return Err("missing MIR decoded binding");
    };
    require!(
        *ty == expected && reader.lowered(inner, value, &Ty::result(Ty::string(), Ty::string())),
        "wrong MIR decoded binding type/lineage"
    );
    let MirExpr::Match {
        scrutinee, arms, ..
    } = selected
    else {
        return Err("wrong MIR decoded consumer");
    };
    require!(
        reader.lowered(source, selected, &Ty::int())
            && scrutinee.var_name() == Some("decoded")
            && scrutinee.ty() == expected
            && arms.len() == 2,
        "wrong MIR decoded scrutinee/type"
    );
    exact_payload(arms, "Ok", MirType::String)?;
    let (binder, _) = result_arm(arms, "Ok")?;
    require!(binder == name_text, "wrong MIR decoded String binder");
    require!(arms.iter().any(|arm|matches!(&arm.pattern,MirPattern::Constructor{type_name,variant,fields,bindings}
        if sum_type_base(type_name)=="Result" && variant=="Err" && matches!(fields.as_slice(),[MirPattern::Wildcard])
            && bindings.is_empty()) && arm.guard.is_none() && arm.body.var_name()==Some("at") && arm.body.ty()==&MirType::Int),
        "wrong MIR decoded error selection");
    Ok(())
}

fn reference_decode(fixture: &Fixture) -> ReadResult<[u8; 32]> {
    let slice_identity = bind_reference(fixture)?;
    let cursor = cursor_decode(fixture)?;
    let context = fixture
        .law
        .context
        .as_ref()
        .ok_or("missing reference decode context")?;
    let expected_id = MirSourceId(fixture.project.module_parses.len());
    let (module, signatures) =
        mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
            &fixture.law.expected,
            &fixture.law.expected_types,
            &context.selected,
            expected_id,
        )
        .map_err(|_| "reference decode lowering failed")?;
    let f = fixture
        .law
        .expected
        .tree()
        .fn_defs()
        .next()
        .ok_or("missing reference declaration")?;
    let symbol =
        mesh_codegen::verification_function_symbol("", &fixture.law.entry.target.function, false);
    let entry = signatures
        .iter()
        .find(|e| {
            e.symbol == symbol
                && e.source_file == Some(expected_id)
                && e.signature == fixture.law.signature
                && e.declaration == f.syntax().text_range()
        })
        .ok_or("wrong checked reference decode signature")?;
    let mir = lowered_function(&module, &symbol).map_err(|_| "missing reference decode MIR")?;
    let source = decode_source(f.syntax())?;
    let slice = slice_source(f.syntax())?;
    let id = ModuleId(expected_id.0 as u32);
    let decode_span = source_span(id, source.syntax());
    let slice_span = source_span(id, slice.syntax());
    let reader = SiteReader {
        id,
        nominal: "ScanInput",
        field: "raw",
        ty: &fixture.law.expected_types,
        entry,
    };
    let cases = f
        .syntax()
        .descendants()
        .filter_map(Expr::cast)
        .filter_map(|expr| match expr {
            Expr::CaseExpr(case)
                if case
                    .scrutinee()
                    .is_some_and(|e| e.syntax().text_range() == slice.syntax().text_range()) =>
            {
                Some(case)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [case] = cases.as_slice() else {
        return Err("missing reference decode case");
    };
    let mut source_arms = case.arms();
    for (variant, name, ty) in [("Ok", "part", Ty::bytes()), ("Err", "reason", Ty::string())] {
        let arm = source_arms.next().ok_or("missing reference decode arm")?;
        let Some(Pattern::Constructor(pat)) = arm.pattern() else {
            return Err("wrong reference decode source pattern");
        };
        let fields = pat.fields().collect::<Vec<_>>();
        let [Pattern::Ident(field)] = fields.as_slice() else {
            return Err("wrong source decode payload");
        };
        require!(
            pat.variant_name().is_some_and(|n| n.text() == variant)
                && field.name().is_some_and(|n| n.text() == name)
                && reader.ty.types.get(&field.syntax().text_range()) == Some(&ty)
                && arm.guard().is_none(),
            "wrong checked reference payload type"
        );
        if variant == "Ok" {
            require!(
                arm.body()
                    .is_some_and(|e| e.syntax().text_range() == source.syntax().text_range()),
                "wrong selected reference decode lineage"
            );
        }
    }
    require!(
        source_arms.next().is_none(),
        "wrong reference decode arm count"
    );
    let (_, arms) = match_for_slice(&mir.body, slice_span)?;
    exact_payload(arms, "Ok", MirType::Ptr)?;
    exact_payload(arms, "Err", MirType::String)?;
    let (name, decode) = result_arm(arms, "Ok")?;
    let (reason, err) = result_arm(arms, "Err")?;
    require!(
        name == "part" && reason == "reason",
        "wrong reference decode binder"
    );
    let result = mesh_codegen::mir::types::resolve_type(
        &Ty::result(Ty::string(), Ty::string()),
        &reader.ty.type_registry,
    );
    returned_error(err, reason, MirType::String, &result)?;
    check_decode(&reader, &source, decode, name)?;
    let inner = Expr::CaseExpr(case.clone());
    decoded_consumer(&reader, f.syntax(), &mir.body, &inner, &result)?;
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-exact-reference-decode-v1\0");
    hash.update(slice_identity);
    hash.update(cursor.identity);
    hash.update(decode_span.span.start.to_le_bytes());
    hash.update(decode_span.span.end.to_le_bytes());
    Ok(hash.finalize().into())
}

fn decode_native(raw: *const mesh_rt::bytes::MeshBytes) -> Result<Vec<u8>, Vec<u8>> {
    let result = mesh_rt::bytes::mesh_bytes_to_utf8(raw);
    // SAFETY: actual runtime decoder on legitimate live Bytes. Both native
    // Result variants contain initialized MeshString payloads.
    unsafe {
        assert!(!result.is_null() && !(*result).value.is_null());
        let tag = (*result).tag;
        assert!(tag == 0 || tag == 1);
        let payload = (*result).value.cast::<mesh_rt::MeshString>();
        let bytes = (*payload).as_bytes();
        let value = StringValue::from_utf8(bytes).expect("valid native String payload");
        assert_eq!((*payload).len as usize, value.as_str().len());
        if tag == 0 {
            Ok(value.as_bytes().to_vec())
        } else {
            Err(value.as_bytes().to_vec())
        }
    }
}
fn image(observed: &Result<Vec<u8>, Vec<u8>>) -> Result<StringValue<'_>, StringValue<'_>> {
    match observed {
        Ok(bytes) => Ok(StringValue::from_utf8(bytes).unwrap()),
        Err(bytes) => Err(StringValue::from_utf8(bytes).unwrap()),
    }
}

struct DecodeBinding {
    digest: [u8; 32],
    requirements: Vec<DependentRequirement>,
    declarations: Vec<Declaration>,
    wrong_models: Vec<Vec<Declaration>>,
}
fn regenerate_decode() -> DecodeBinding {
    let hex = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert_scan_input(&hex);
    assert_scan_input(&number);
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-native-byte-decode-v1\0");
    hash.update(reference_decode(&hex).unwrap());
    hash.update(reference_decode(&number).unwrap());
    // The same eight owning-source blobs are authenticated by slice. The
    // decoder calls from_utf8 on raw bytes, copies the unchanged bytes with
    // mesh_str, and emits the exact fixed String on failure.
    hash.update(native_source_identity());
    const CARRIER: &str = include_str!("../../mesh-verify-core/src/held_utf8_string_value.rs");
    assert!(exact_source(
        CARRIER,
        "f28575ddca2f3ec24ed263e0a15fa3eedb217c66cbce983d5dfe3fd2977d8ab4"
    ));
    hash.update(Sha256::digest(CARRIER.as_bytes()));
    let _: extern "C" fn(*const mesh_rt::bytes::MeshBytes) -> *mut mesh_rt::io::MeshResult =
        mesh_rt::bytes::mesh_bytes_to_utf8;
    let positive = SourceFixture::new();
    let logical = positive
        .scope()
        .bind(positive.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    let list = Refinement::new(&logical).universal();
    hash.update(logical.identity);
    let digest: [u8; 32] = hash.finalize().into();
    let derive_owner = |label: &[u8]| {
        let mut hash = Sha256::new();
        hash.update(digest);
        hash.update(label);
        let id: [u8; 32] = hash.finalize().into();
        id
    };
    let utf8 = HeldUtf8 {
        bytes: HeldBytes {
            list,
            owner: derive_owner(b"Bytes"),
        },
        owner: derive_owner(b"UTF8"),
    };
    let mut declarations = utf8.declarations();
    let mut requirements = vec![];
    for (name, arity, theorem, statement) in [
        (
            "utf8_operation_image", 1, utf8.operation_image_theorem(),
            "forall Bytes. actual decode Result image is exact input on valid UTF8 or exact invalid utf-8 on invalid input",
        ),
        (
            "utf8_classification",
            1,
            utf8.classification_theorem(),
            "forall Bytes. Ok iff canonical UTF8 grammar accepts",
        ),
        (
            "utf8_roundtrip",
            2,
            utf8.roundtrip_theorem(),
            "forall Bytes and validity witness. encode(validated image)=input",
        ),
        (
            "utf8_success",
            2,
            utf8.success_theorem(),
            "forall Bytes and true witness. selected Result is Ok exact image",
        ),
        (
            "utf8_failure",
            2,
            utf8.failure_theorem(),
            "forall Bytes and false witness. selected Result is Err exact invalid utf-8",
        ),
    ] {
        requirements.push(DependentRequirement {
            theorem,
            requirement: Requirement {
                package: "held-bind-utf8".into(),
                module: "ParserRuntime.Cursor".into(),
                function: name.into(),
                arity,
                signature: statement.into(),
                access: "theorem".into(),
                requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
            },
        });
    }
    mesh_rt::mesh_rt_init();
    let mut replacement = None;
    for (ordinal, (input, valid)) in [
        (&[][..], true),
        ("a\0b".as_bytes(), true),
        ("\u{7f}\u{80}".as_bytes(), true),
        ("\u{7ff}\u{800}".as_bytes(), true),
        ("\u{d7ff}\u{e000}".as_bytes(), true),
        ("\u{ffff}\u{10000}".as_bytes(), true),
        ("\u{10ffff}".as_bytes(), true),
        ("e\u{301}".as_bytes(), true),
        ("é".as_bytes(), true),
        (&[0x80], false),
        (&[0xc0, 0x80], false),
        (&[0xe0, 0x80, 0x80], false),
        (&[0xf0, 0x80, 0x80, 0x80], false),
        (&[0xed, 0xa0, 0x80], false),
        (&[0xf4, 0x90, 0x80, 0x80], false),
        (&[0xf5, 0x80, 0x80, 0x80], false),
        (&[0xff], false),
        (&[0xc2], false),
        (&[0xe2, 0x82], false),
        (&[0xf0, 0x9f, 0x92], false),
        (&[0xc3, b'a'], false),
        (&[b'a', 0, 0xff], false),
    ]
    .into_iter()
    .enumerate()
    {
        let raw = mesh_rt::bytes::mesh_bytes_new(input.as_ptr(), input.len() as u64);
        assert_eq!(read_bytes(raw, input.len() as i64), input);
        let observed = decode_native(raw);
        if valid {
            assert_eq!(observed, Ok(input.to_vec()));
            // Actual Bytes -> String -> Bytes roundtrip through native APIs.
            let result = mesh_rt::bytes::mesh_bytes_to_utf8(raw);
            // SAFETY: actual successful Result contains an initialized String.
            unsafe {
                assert!(!result.is_null() && (*result).tag == 0 && !(*result).value.is_null());
                let back = mesh_rt::bytes::mesh_bytes_from_utf8(
                    (*result).value.cast::<mesh_rt::MeshString>(),
                );
                assert_eq!(read_bytes(back, input.len() as i64), input);
            }
        } else {
            assert_eq!(observed, Err(INVALID_UTF8.as_bytes().to_vec()));
        }
        let instance = derive_owner(format!("instance-{ordinal}").as_bytes());
        let start = declarations.len();
        declarations.extend(
            utf8.observation_declarations(instance, input, image(&observed))
                .unwrap(),
        );
        if input == "é".as_bytes() {
            let another = "ø".as_bytes();
            let other = decode_native(mesh_rt::bytes::mesh_bytes_new(
                another.as_ptr(),
                another.len() as u64,
            ));
            let malformed = [0xa9];
            let bad = decode_native(mesh_rt::bytes::mesh_bytes_new(malformed.as_ptr(), 1));
            replacement = Some((
                start..declarations.len(),
                [
                    utf8.observation_declarations(instance, input, image(&other))
                        .unwrap(),
                    utf8.observation_declarations(instance, input, image(&bad))
                        .unwrap(),
                ],
            ));
        }
    }
    // A successful native slice need not be valid UTF8. Bounds failure is a
    // distinct Result identity and is forwarded, never decoded as Bytes.
    let original = "é\0";
    let string = mesh_rt::mesh_string_new(original.as_ptr(), original.len() as u64);
    let raw = mesh_rt::bytes::mesh_bytes_from_utf8(string);
    let cut = mesh_rt::bytes::mesh_bytes_slice(raw, 1, 1);
    // SAFETY: successful native slice contains a legitimate Bytes allocation.
    let (input, observed) = unsafe {
        assert!(!cut.is_null() && (*cut).tag == 0 && !(*cut).value.is_null());
        let part = (*cut).value.cast::<mesh_rt::bytes::MeshBytes>();
        (read_bytes(part, 1), decode_native(part))
    };
    let whole = mesh_rt::bytes::mesh_bytes_slice(raw, 0, 2);
    // SAFETY: the successful slice payload is an initialized Bytes.
    unsafe {
        assert!(!whole.is_null() && (*whole).tag == 0 && !(*whole).value.is_null());
        let part = (*whole).value.cast::<mesh_rt::bytes::MeshBytes>();
        assert_eq!(decode_native(part), Ok("é".as_bytes().to_vec()));
    }
    assert_eq!(input, [0xa9]);
    assert_eq!(observed, Err(INVALID_UTF8.as_bytes().to_vec()));
    let instance = derive_owner(b"cut");
    let start = declarations.len();
    declarations.extend(
        utf8.observation_declarations(instance, &input, image(&observed))
            .unwrap(),
    );
    let Observed::Err(reason) = observe(raw, original.len() as i64, 4, 0) else {
        panic!("actual slice bounds error expected")
    };
    assert_eq!(reason, BOUNDS_ERROR);
    let wrong_error = utf8
        .observation_declarations(instance, &input, Err(StringValue::from_str(&reason)))
        .unwrap();
    let cut_range = start..declarations.len();
    let (range, alternatives) = replacement.unwrap();
    let wrong_models = alternatives
        .into_iter()
        .map(|alternative| (range.clone(), alternative))
        .chain([(cut_range, wrong_error)])
        .map(|(range, alternative)| {
            let mut wrong = declarations.clone();
            assert_eq!(range.len(), alternative.len());
            wrong.splice(range, alternative);
            wrong
        })
        .collect();
    DecodeBinding {
        digest,
        requirements,
        declarations,
        wrong_models,
    }
}

#[test]
fn authentic_bytes_utf8_checked_result_and_native_roundtrip_replays() {
    let first = regenerate_decode();
    check_model(&first.declarations);
    let artifact =
        DependentArtifact::new_bound(first.requirements, first.declarations, first.digest).unwrap();
    let recovered = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let rebound = regenerate_decode();
    assert_eq!(first.digest, rebound.digest);
    recovered
        .check_project_bound(&rebound.requirements, &rebound.declarations, rebound.digest)
        .unwrap();
    check_model(&rebound.declarations);
    check_declarations(&recovered.declarations).unwrap();
    for wrong in &rebound.wrong_models {
        assert!(dependent::check_environment(
            wrong,
            &mut Budget::new(Limits {
                steps: CHECK_STEPS,
                ..Limits::default()
            })
            .unwrap()
        )
        .is_err());
        assert!(check_declarations(wrong).is_err());
        assert!(matches!(
            recovered.check_project_bound(&rebound.requirements, wrong, rebound.digest),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
    let mut stale = rebound.digest;
    stale[0] ^= 1;
    assert!(matches!(
        recovered.check_project_bound(&rebound.requirements, &rebound.declarations, stale),
        Err(DependentReplayError::ProjectSourceModelMismatch)
    ));
    authentic_byte_size_guard_does_not_supply_logical_length_premise();
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert_refused(&number, Code::LawUnsupported, REASON);
}

fn decode_mut(expr: &mut MirExpr, span: MirSourceSpan) -> Option<&mut MirExpr> {
    if expr.source_span() == Some(span) && matches!(expr, MirExpr::Call { .. }) {
        return Some(expr);
    }
    expr.children_mut()
        .into_iter()
        .find_map(|child| decode_mut(child, span))
}
fn match_mut(
    expr: &mut MirExpr,
    span: MirSourceSpan,
) -> Option<&mut Vec<mesh_codegen::mir::MirMatchArm>> {
    if matches!(expr,MirExpr::Match{scrutinee,..} if scrutinee.source_span()==Some(span)) {
        let MirExpr::Match { arms, .. } = expr else {
            unreachable!()
        };
        return Some(arms);
    }
    expr.children_mut()
        .into_iter()
        .find_map(|child| match_mut(child, span))
}
#[test]
fn authentic_utf8_decode_rejects_stale_types_lineage_span_and_try_payload() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let site = cursor_decode(&fixture).unwrap();
    let original = fixture.modules[site.module_index].clone();
    for kind in 0..4 {
        let function = fixture.modules[site.module_index]
            .functions
            .iter_mut()
            .find(|f| f.name == site.symbol)
            .unwrap();
        if kind == 3 {
            let arms = match_mut(&mut function.body, site.slice_span).unwrap();
            let arm=arms.iter_mut().find(|arm|matches!(&arm.pattern,MirPattern::Constructor{variant,..} if variant=="Err")).unwrap();
            let MirPattern::Constructor {
                fields, bindings, ..
            } = &mut arm.pattern
            else {
                unreachable!()
            };
            let MirPattern::Var(_, ty) = &mut fields[0] else {
                unreachable!()
            };
            *ty = MirType::Int;
            bindings[0].1 = MirType::Int;
            assert_eq!(
                cursor_decode(&fixture).err(),
                Some("wrong exact slice Result payload type")
            );
        } else {
            let call = decode_mut(&mut function.body, site.span).unwrap();
            let MirExpr::Call {
                args,
                ty,
                source_span,
                ..
            } = call
            else {
                unreachable!()
            };
            let expected = match kind {
                0 => {
                    args[0] = MirExpr::Var("other".into(), MirType::Ptr);
                    "wrong Cursor UTF8 residual input"
                }
                1 => {
                    *ty = MirType::Ptr;
                    "wrong native decode ABI/result"
                }
                _ => {
                    *source_span = None;
                    "wrong checked decode result/span"
                }
            };
            assert_eq!(cursor_decode(&fixture).err(), Some(expected));
        }
        fixture.modules[site.module_index] = original.clone();
    }
    let owner = fixture.law.context.as_ref().unwrap().nominal_owners["ScanInput"]
        .id
        .0 as usize;
    let range = fixture.signatures[site.module_index]
        .iter()
        .find(|e| e.symbol == site.symbol)
        .unwrap()
        .expression_types
        .keys()
        .find(|r| {
            u32::from(r.start()) == site.span.span.start && u32::from(r.end()) == site.span.span.end
        })
        .copied()
        .unwrap();
    let new = Ty::result(Ty::bytes(), Ty::string());
    let old = fixture.checked.typeck[owner]
        .types
        .insert(range, new.clone())
        .unwrap();
    assert_eq!(
        cursor_decode(&fixture).err(),
        Some("wrong checked decode result/span")
    );
    fixture.checked.typeck[owner].types.insert(range, old);
    let entry = fixture.signatures[site.module_index]
        .iter_mut()
        .find(|e| e.symbol == site.symbol)
        .unwrap();
    let old = entry.expression_types.insert(range, new).unwrap();
    assert_eq!(
        cursor_decode(&fixture).err(),
        Some("wrong checked decode result/span")
    );
    fixture.signatures[site.module_index]
        .iter_mut()
        .find(|e| e.symbol == site.symbol)
        .unwrap()
        .expression_types
        .insert(range, old);
    assert!(cursor_decode(&fixture).is_ok());
    let original_source = fixture.project.module_sources[owner].clone();
    fixture.project.module_sources[owner].push_str("\n");
    assert!(cursor_decode(&fixture).is_err());
    fixture.project.module_sources[owner] = original_source;
    assert!(cursor_decode(&fixture).is_ok());
}
