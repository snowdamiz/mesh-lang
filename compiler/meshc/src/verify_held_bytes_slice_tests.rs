//! The exact Bytes.slice boundary of the archived lexer sources. Native
//! error identity is a fixed observed literal, not a modeled general String.
use super::*;
use mesh_codegen::mir::{sum_type_base, MirPattern};
use mesh_verify_core::dependent_independent::check_declarations;
use mesh_verify_core::dependent_replay::{
    DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
};
use mesh_verify_core::held_list_universal::bytes::{
    slice::{HeldSlice, SliceObservation, BOUNDS_ERROR},
    HeldBytes,
};
use mesh_verify_core::replay::Requirement;

fn slice_source(function: &SyntaxNode) -> ReadResult<Expr> {
    let calls=function.descendants().filter_map(Expr::cast).filter(|expr|{
        let Expr::CallExpr(call)=expr else{return false};
        matches!(call.callee(),Some(Expr::FieldAccess(field)) if
            field.base().is_some_and(|base|is_name(&base,"Bytes")) && field.field().is_some_and(|name|name.text()=="slice"))
    }).collect::<Vec<_>>();
    let [expr] = calls.as_slice() else {
        return Err("missing unique Bytes.slice source call");
    };
    Ok(expr.clone())
}

fn check_slice_call(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    start: &str,
) -> ReadResult<()> {
    let Expr::CallExpr(call) = source else {
        return Err("wrong source slice call");
    };
    let Some(Expr::FieldAccess(callee)) = call.callee() else {
        return Err("wrong slice callee");
    };
    let result = Ty::result(Ty::bytes(), Ty::string());
    require!(
        !reader.ty.qualified_modules.contains_key("Bytes")
            && callee.base().is_some_and(|b| is_name(&b, "Bytes"))
            && callee.field().is_some_and(|n| n.text() == "slice")
            && !reader
                .ty
                .function_references
                .contains_key(&callee.syntax().text_range())
            && reader.ty.types.get(&callee.syntax().text_range())
                == Some(&Ty::fun(
                    vec![Ty::bytes(), Ty::int(), Ty::int()],
                    result.clone()
                )),
        "wrong checked Bytes.slice signature"
    );
    require!(
        reader.lowered(source, mir, &result),
        "wrong checked slice result/span"
    );
    let MirExpr::Call { func, args, ty, .. } = mir else {
        return Err("wrong native slice call");
    };
    require!(
        func.var_name() == Some("mesh_bytes_slice")
            && func.ty()
                == &MirType::FnPtr(
                    vec![MirType::Ptr, MirType::Int, MirType::Int],
                    Box::new(MirType::Ptr)
                )
            && *ty == mesh_codegen::mir::types::resolve_type(&result, &reader.ty.type_registry)
            && matches!(ty,MirType::SumType(name) if sum_type_base(name)=="Result"),
        "wrong native slice ABI/result"
    );
    let src_args = call.args();
    require!(src_args.len() == 3 && args.len() == 3, "wrong slice arity");
    require!(
        reader.projection(&src_args[0], &args[0], "raw", &Ty::bytes(), &MirType::Ptr),
        "wrong raw Bytes projection"
    );
    require!(
        is_name(&src_args[1], start)
            && reader.checked(&src_args[1], &Ty::int())
            && args[1].var_name() == Some(start)
            && args[1].ty() == &MirType::Int,
        "wrong slice start"
    );
    let Expr::BinaryExpr(count) = &src_args[2] else {
        return Err("wrong signed slice count");
    };
    let MirExpr::BinOp {
        op: BinOp::Sub,
        lhs,
        rhs,
        ty: MirType::Int,
        ..
    } = &args[2]
    else {
        return Err("wrong signed slice count");
    };
    require!(
        count
            .op()
            .is_some_and(|token| token.kind() == SyntaxKind::MINUS)
            && reader.lowered(&src_args[2], &args[2], &Ty::int()),
        "wrong signed slice count"
    );
    let left = count.lhs().ok_or("missing stop")?;
    let right = count.rhs().ok_or("missing start")?;
    require!(
        is_name(&left, "stop")
            && is_name(&right, start)
            && reader.checked(&left, &Ty::int())
            && reader.checked(&right, &Ty::int())
            && lhs.var_name() == Some("stop")
            && rhs.var_name() == Some(start)
            && lhs.ty() == &MirType::Int
            && rhs.ty() == &MirType::Int,
        "wrong slice count lineage"
    );
    Ok(())
}

fn match_for_slice<'a>(
    body: &'a MirExpr,
    span: MirSourceSpan,
) -> ReadResult<(&'a MirExpr, &'a [mesh_codegen::mir::MirMatchArm])> {
    let matches = body
        .descendants()
        .into_iter()
        .filter_map(|expr| match expr {
            MirExpr::Match {
                scrutinee, arms, ..
            } if scrutinee.source_span() == Some(span) => {
                Some((scrutinee.as_ref(), arms.as_slice()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(call, arms)] = matches.as_slice() else {
        return Err("missing unique slice Result match");
    };
    Ok((*call, *arms))
}

fn result_arm<'a>(
    arms: &'a [mesh_codegen::mir::MirMatchArm],
    variant: &str,
) -> ReadResult<(&'a str, &'a MirExpr)> {
    let matches = arms
        .iter()
        .filter_map(|arm| {
            let MirPattern::Constructor {
                type_name,
                variant: actual,
                fields,
                bindings,
            } = &arm.pattern
            else {
                return None;
            };
            let [MirPattern::Var(name, ty)] = fields.as_slice() else {
                return None;
            };
            (sum_type_base(type_name) == "Result"
                && actual == variant
                && arm.guard.is_none()
                && bindings.as_slice() == [(name.clone(), ty.clone())])
            .then_some((name.as_str(), &arm.body))
        })
        .collect::<Vec<_>>();
    let [(name, body)] = matches.as_slice() else {
        return Err("wrong slice Result variant/payload");
    };
    Ok((*name, *body))
}

struct SliceSite {
    identity: [u8; 32],
    module_index: usize,
    symbol: String,
    span: MirSourceSpan,
}
fn bind_cursor(fixture: &Fixture) -> ReadResult<SliceSite> {
    let context = fixture.law.context.as_ref().ok_or("missing law context")?;
    let owner = context.nominal_owners["ScanInput"].id;
    let byte = authentic_scope(fixture).bind(owner, "ScanInput", "byte", "bytes")?;
    require!(
        byte.guard == Guard::StoredSize,
        "wrong authentic byte guard"
    );
    let id = owner.0 as usize;
    require!(
        fixture.project.graph.modules[id].name == "ParserRuntime.Cursor"
            && exact_source(&fixture.project.module_sources[id], CURSOR_HASH),
        "stale Cursor owner/source"
    );
    let typeck = &fixture.checked.typeck[id];
    require!(
        !typeck.qualified_modules.contains_key("Bytes")
            && !fixture
                .project
                .graph
                .modules
                .iter()
                .any(|m| m.name.rsplit('.').next() == Some("Bytes")),
        "shadowed Bytes module"
    );
    let parse = &fixture.project.module_parses[id];
    let fns = parse
        .tree()
        .fn_defs()
        .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some("slice"))
        .collect::<Vec<_>>();
    let [f] = fns.as_slice() else {
        return Err("missing unique Cursor.slice declaration");
    };
    let range = f.syntax().text_range();
    let index = module_index(fixture, owner);
    let entries = fixture.signatures[index]
        .iter()
        .filter(|e| {
            e.source_name == "slice"
                && e.source_file == Some(MirSourceId(id))
                && e.declaration == range
        })
        .collect::<Vec<_>>();
    let [entry] = entries.as_slice() else {
        return Err("missing Cursor.slice lowering");
    };
    let Some(Ty::Fun(params, result)) = typeck.types.get(&range) else {
        return Err("missing slice signature");
    };
    require!(
        params.len() == 3
            && params[0].con_name() == Some("ScanInput")
            && params[1..] == [Ty::int(), Ty::int()]
            && **result == Ty::result(Ty::string(), Ty::string())
            && typeck.types.get(&range) == Some(&entry.signature)
            && f.visibility().is_some()
            && f.guard().is_none(),
        "wrong Cursor.slice signature"
    );
    let export = fixture.checked.exports[id]
        .as_ref()
        .and_then(|e| e.functions.get("slice"))
        .ok_or("missing slice export")?;
    require!(
        export.vars.is_empty() && export.ty == entry.signature,
        "stale slice export"
    );
    let callees = verify_proof::checked_callees(
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
    );
    let callee = callees
        .get(entry.symbol.as_str())
        .ok_or("missing checked Cursor.slice MIR")?;
    require!(
        std::ptr::eq(callee.registry, &typeck.type_registry) && callee.lowering == Some(*entry),
        "stale slice lowering owner"
    );
    verify_proof::require_unambiguous_definition(&fixture.modules, callee.function)
        .map_err(|_| "ambiguous slice MIR")?;
    let mir = callee.function;
    require!(
        mir.params
            == [
                ("src".to_owned(), MirType::Struct("ScanInput".into())),
                ("start".to_owned(), MirType::Int),
                ("stop".to_owned(), MirType::Int)
            ],
        "wrong native slice parameters"
    );
    let symbol = fixture.modules[index]
        .symbols
        .get(&entry.symbol)
        .ok_or("missing slice source symbol")?;
    require!(
        symbol.source_name == "ParserRuntime.Cursor.slice"
            && f.name()
                .is_some_and(|n| symbol.definition == Some(source_span(owner, n.syntax()))),
        "wrong slice declaration source"
    );
    require!(
        !fixture
            .modules
            .iter()
            .any(|m| m.functions.iter().any(|f| f.name == "mesh_bytes_slice")
                || m.native_functions
                    .iter()
                    .any(|f| f.name == "mesh_bytes_slice" || f.symbol == "mesh_bytes_slice")),
        "shadowed native slice"
    );
    let source = slice_source(f.syntax())?;
    let span = source_span(owner, source.syntax());
    let (call, arms) = match_for_slice(&mir.body, span)?;
    let reader = SiteReader {
        id: owner,
        nominal: "ScanInput",
        field: "raw",
        ty: typeck,
        entry,
    };
    check_slice_call(&reader, &source, call, "start")?;
    require!(arms.len() == 2, "wrong slice Result arm count");
    let (ok, ok_body) = result_arm(arms, "Ok")?;
    let (err, err_body) = result_arm(arms, "Err")?;
    require!(
        ok_body.var_name() == Some(ok),
        "wrong try success forwarding"
    );
    let MirExpr::Return(returned, _) = err_body else {
        return Err("wrong try error return");
    };
    let MirExpr::ConstructVariant {
        type_name,
        variant,
        fields,
        ..
    } = returned.as_ref()
    else {
        return Err("wrong try error variant");
    };
    require!(
        sum_type_base(type_name) == "Result"
            && variant == "Err"
            && fields.len() == 1
            && fields[0].var_name() == Some(err),
        "wrong try error identity forwarding"
    );
    // UTF8 decode is a distinct residual; only observe its exact input.
    let decode = mir
        .body
        .descendants()
        .into_iter()
        .filter(
            |e| matches!(e,MirExpr::Call{func,..} if func.var_name()==Some("mesh_bytes_to_utf8")),
        )
        .collect::<Vec<_>>();
    let [MirExpr::Call { args, .. }] = decode.as_slice() else {
        return Err("missing Cursor UTF8 residual call");
    };
    require!(
        args.len() == 1 && args[0].var_name() == Some("part"),
        "wrong Cursor UTF8 residual input"
    );
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-exact-cursor-slice-v1\0");
    hash.update(byte.identity);
    hash.update(fixture.project.module_sources[id].as_bytes());
    hash.update(span.span.start.to_le_bytes());
    hash.update(span.span.end.to_le_bytes());
    Ok(SliceSite {
        identity: hash.finalize().into(),
        module_index: index,
        symbol: entry.symbol.clone(),
        span,
    })
}

fn bind_reference(fixture: &Fixture) -> ReadResult<[u8; 32]> {
    let context = fixture
        .law
        .context
        .as_ref()
        .ok_or("missing reference context")?;
    require!(
        fixture.law.premise.is_none() && fixture.law.proof.is_none(),
        "unexpected checked law premise"
    );
    let cursor = bind_cursor(fixture)?;
    // This is a held observation only, not the production model-admission
    // path. Use the existing checked standalone contextual law lowerer.
    let expected_id = MirSourceId(fixture.project.module_parses.len());
    let (module, signatures) =
        mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
            &fixture.law.expected,
            &fixture.law.expected_types,
            &context.selected,
            expected_id,
        )
        .map_err(|_| "reference observation lowering failed")?;
    let f = fixture
        .law
        .expected
        .tree()
        .fn_defs()
        .next()
        .ok_or("missing reference declaration")?;
    let expected_symbol =
        mesh_codegen::verification_function_symbol("", &fixture.law.entry.target.function, false);
    let entries = signatures
        .iter()
        .filter(|e| {
            e.symbol == expected_symbol
                && e.source_file == Some(expected_id)
                && e.declaration == f.syntax().text_range()
                && e.signature == fixture.law.signature
        })
        .collect::<Vec<_>>();
    let [entry] = entries.as_slice() else {
        return Err("wrong checked reference lowering");
    };
    let mir = lowered_function(&module, &expected_symbol).map_err(|_| "missing reference MIR")?;
    let source = slice_source(f.syntax())?;
    let source_id = ModuleId(expected_id.0 as u32);
    let span = source_span(source_id, source.syntax());
    let reader = SiteReader {
        id: source_id,
        nominal: "ScanInput",
        field: "raw",
        ty: &fixture.law.expected_types,
        entry,
    };
    let (call, arms) = match_for_slice(&mir.body, span)?;
    check_slice_call(&reader, &source, call, "at")?;
    require!(arms.len() == 2, "wrong reference slice Result arm count");
    let (part, ok_body) = result_arm(arms, "Ok")?;
    let (reason, err_body) = result_arm(arms, "Err")?;
    require!(
        part == "part" && reason == "reason",
        "wrong reference slice payload binding"
    );
    let MirExpr::Call { func, args, .. } = ok_body else {
        return Err("wrong reference UTF8 residual");
    };
    require!(
        func.var_name() == Some("mesh_bytes_to_utf8")
            && args.len() == 1
            && args[0].var_name() == Some(part),
        "wrong reference UTF8 residual input"
    );
    let MirExpr::ConstructVariant {
        type_name,
        variant,
        fields,
        ..
    } = err_body
    else {
        return Err("wrong reference slice error variant");
    };
    require!(
        sum_type_base(type_name) == "Result"
            && variant == "Err"
            && fields.len() == 1
            && fields[0].var_name() == Some(reason),
        "wrong reference slice error identity forwarding"
    );
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-exact-lexer-reference-slice-v1\0");
    hash.update(cursor.identity);
    hash.update(fixture.law.entry.requirement_digest.as_bytes());
    hash.update(fixture.law.expected.syntax().text().to_string().as_bytes());
    hash.update(span.span.start.to_le_bytes());
    hash.update(span.span.end.to_le_bytes());
    Ok(hash.finalize().into())
}

fn native_source_identity() -> [u8; 32] {
    let sources: &[(&str, &str)] = &[
        (
            include_str!("../../mesh-rt/src/bytes.rs"),
            "e7a327cc08374a26b6992cbf8ab9ea84812c276984dbcd511fc953c0cbdfbbe7",
        ),
        (
            include_str!("../../mesh-rt/src/io.rs"),
            "7218653f17bb69ee7a188586c3c9284b708594e4dbe8fc03d7d5c20940be6275",
        ),
        (
            include_str!("../../mesh-rt/src/string.rs"),
            "509b6489f4ce98e2c6f37889bf950b809a00a6e36e2f5e3bc012bae6ba4f04e3",
        ),
        (
            include_str!("../../mesh-typeck/src/builtins.rs"),
            "1c777bc004efdace303b68920cda779d127160d34b3d27ffd64623cb68bd72a3",
        ),
        (
            include_str!("../../mesh-typeck/src/infer.rs"),
            "b6ff489d20b855596efb0bbbba10733d4c41d2b4cc14c11402cfc20482e9cdfd",
        ),
        (
            include_str!("../../mesh-codegen/src/mir/lower.rs"),
            "f72e22ca0684b58b14a82e2e6860c86e400f677e4853e2371ec0812b84919f9c",
        ),
        (
            include_str!("../../mesh-codegen/src/codegen/intrinsics.rs"),
            "7608120e255b9a8cdb161f6e47e88f8c343334ce429b899555cefa507a460f75",
        ),
        (
            include_str!("../../mesh-codegen/src/codegen/expr.rs"),
            "0f8676769255c0053d689e66138f12f34bce34eb32f9cf66500a533d1b894368",
        ),
    ];
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-native-byte-slice-v1\0");
    for (source, expected) in sources {
        assert!(exact_source(source, expected));
        hash.update(Sha256::digest(source.as_bytes()));
    }
    use mesh_rt::{
        bytes::{self, MeshBytes},
        io::MeshResult,
    };
    let _: extern "C" fn(*const MeshBytes, i64, i64) -> *mut MeshResult = bytes::mesh_bytes_slice;
    let _: extern "C" fn(*const MeshBytes, i64) -> *mut MeshResult = bytes::mesh_bytes_get;
    let _: extern "C" fn(*const MeshBytes) -> i64 = bytes::mesh_bytes_length;
    let _: extern "C" fn(*const u8, u64) -> *mut MeshBytes = bytes::mesh_bytes_new;
    hash.finalize().into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Observed {
    Ok(Vec<u8>),
    Err(String),
}
impl Observed {
    fn held(&self) -> SliceObservation<'_> {
        match self {
            Self::Ok(bytes) => SliceObservation::Ok(bytes),
            Self::Err(message) => SliceObservation::checked_error(message)
                .expect("exact native bounds error identity"),
        }
    }
}
fn read_bytes(raw: *const mesh_rt::bytes::MeshBytes, expected_len: i64) -> Vec<u8> {
    use mesh_rt::bytes::*;
    assert!(!raw.is_null());
    assert_eq!(mesh_bytes_length(raw), expected_len);
    (0..expected_len)
        .map(|index| {
            let result = mesh_bytes_get(raw, index);
            // SAFETY: in-range read of a live ordinary Bytes returns initialized
            // Result<Int,String>; inspect the tag before the boxed Int payload.
            unsafe {
                assert!(!result.is_null() && (*result).tag == 0 && !(*result).value.is_null());
                u8::try_from(*(*result).value.cast::<i64>()).unwrap()
            }
        })
        .collect()
}
fn observe(
    raw: *mut mesh_rt::bytes::MeshBytes,
    input_len: i64,
    start: i64,
    count: i64,
) -> Observed {
    let result = mesh_rt::bytes::mesh_bytes_slice(raw, start, count);
    // SAFETY: actual native slice Result<Bytes,String> from a live ordinary
    // Bytes. Inspect tag before selecting its real initialized payload.
    unsafe {
        assert!(!result.is_null() && !(*result).value.is_null());
        match (*result).tag {
            0 => {
                let copy = (*result).value.cast::<mesh_rt::bytes::MeshBytes>();
                assert_ne!(copy, raw, "successful native slice is a new copy");
                assert!(
                    start >= 0 && count >= 0 && start <= input_len && count <= input_len - start
                );
                Observed::Ok(read_bytes(copy, count))
            }
            1 => {
                let reason = (*result).value.cast::<mesh_rt::MeshString>();
                let message = (*reason).as_str().to_owned();
                assert_eq!(message, BOUNDS_ERROR);
                Observed::Err(message)
            }
            tag => panic!("unexpected native Result tag {tag}"),
        }
    }
}

struct Binding {
    digest: [u8; 32],
    requirements: Vec<DependentRequirement>,
    declarations: Vec<Declaration>,
    wrong_models: Vec<Vec<Declaration>>,
}
fn regenerate() -> Binding {
    let hex = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert_scan_input(&hex);
    assert_scan_input(&number);
    let hex_site = bind_reference(&hex).unwrap();
    let number_site = bind_reference(&number).unwrap();
    let owner = hex.law.context.as_ref().unwrap().nominal_owners["ScanInput"].id;
    let byte = authentic_scope(&hex)
        .bind(owner, "ScanInput", "byte", "bytes")
        .unwrap();
    let positive = SourceFixture::new();
    let logical = positive
        .scope()
        .bind(positive.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    let model = Refinement::new(&logical);
    let stored = Refinement::new(&byte);
    let proof = model.universal();
    let mut declarations = model.declarations;
    declarations.extend(
        stored
            .declarations
            .into_iter()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev(),
    );
    declarations.extend(proof.declarations(model.operation, -1).unwrap());
    let mut hash = Sha256::new();
    hash.update(hex_site);
    hash.update(number_site);
    hash.update(native_source_identity());
    hash.update(logical.identity);
    let digest: [u8; 32] = hash.finalize().into();
    let derive_owner = |label: &[u8]| {
        let mut hash = Sha256::new();
        hash.update(digest);
        hash.update(label);
        let id: [u8; 32] = hash.finalize().into();
        id
    };
    let bytes = HeldBytes {
        list: proof,
        owner: derive_owner(b"Bytes"),
    };
    declarations.extend(bytes.declarations(stored.operation));
    let slice = HeldSlice {
        bytes,
        owner: derive_owner(b"Slice"),
    };
    declarations.extend(slice.declarations());
    let mut requirements = vec![];
    for (name,arity,theorem,statement) in [
        ("slice_definedness",4,slice.definedness_theorem(),"forall representable raw and signed start,count. Ok iff exact checked bounds"),
        ("slice_error",5,slice.failure_theorem(),"forall representable raw and signed start,count failing guard. Err exact bounds identity"),
        ("slice_success",11,slice.success_theorem(),"forall representable raw signed start,count and two exact splits with successful guard. Ok exact ordered payload"),
    ]{
        requirements.push(DependentRequirement{theorem,requirement:Requirement{
            package:"held-bind-slice".into(),module:"ParserRuntime.Cursor".into(),function:name.into(),arity,signature:statement.into(),
            access:"theorem".into(),requirement_digest:format!("{:x}",Sha256::digest(statement.as_bytes())),
        }});
    }
    mesh_rt::mesh_rt_init();
    let input = [0, 0xc3, 0xa9, 0xff, 97];
    let raw = mesh_rt::bytes::mesh_bytes_new(input.as_ptr(), input.len() as u64);
    assert_eq!(read_bytes(raw, input.len() as i64), input);
    let cases = [
        (0, 0),
        (5, 0),
        (1, 2),
        (2, 1),
        (0, 5),
        (6, 0),
        (-1, 1),
        (0, -1),
        (i64::MIN, 0),
        (i64::MAX, i64::MAX),
        (4, 2),
        (1, i64::MAX),
    ];
    let mut replacement = None;
    for (ordinal, (start, count)) in cases.into_iter().enumerate() {
        let observed = observe(raw, input.len() as i64, start, count);
        let instance = derive_owner(format!("instance-{ordinal}").as_bytes());
        let pos = declarations.len();
        declarations.extend(
            slice
                .observation_declarations(instance, &input, start, count, observed.held())
                .unwrap(),
        );
        if (start, count) == (1, 2) {
            // Genuine wrong lineage: same-length bytes copied from another
            // interval of the same live input, not an invented default.
            let other = observe(raw, input.len() as i64, 0, 2);
            let error = observe(raw, input.len() as i64, 6, 0);
            replacement = Some((
                pos..declarations.len(),
                [
                    slice
                        .observation_declarations(instance, &input, start, count, other.held())
                        .unwrap(),
                    slice
                        .observation_declarations(instance, &input, start, count, error.held())
                        .unwrap(),
                ],
            ));
        }
    }
    assert_eq!(
        read_bytes(raw, input.len() as i64),
        input,
        "copy leaves input unchanged"
    );
    // Actual legitimate UTF8 String construction, kept distinct from binary
    // Bytes. A slice of a multibyte character need not itself be UTF8.
    let text = "é\0";
    let string = mesh_rt::mesh_string_new(text.as_ptr(), text.len() as u64);
    assert!(!string.is_null());
    let utf8 = mesh_rt::bytes::mesh_bytes_from_utf8(string);
    assert_eq!(read_bytes(utf8, text.len() as i64), text.as_bytes());
    let observed = observe(utf8, text.len() as i64, 1, 1);
    assert_eq!(observed, Observed::Ok(vec![0xa9]));
    declarations.extend(
        slice
            .observation_declarations(
                derive_owner(b"utf8-split"),
                text.as_bytes(),
                1,
                1,
                observed.held(),
            )
            .unwrap(),
    );
    let empty = mesh_rt::bytes::mesh_bytes_new([0u8; 0].as_ptr(), 0);
    let observed = observe(empty, 0, 0, 0);
    assert_eq!(observed, Observed::Ok(vec![]));
    declarations.extend(
        slice
            .observation_declarations(derive_owner(b"empty"), &[], 0, 0, observed.held())
            .unwrap(),
    );
    // Cursor subtracts signed Ints (wrapping), not an assumed valid
    // mathematical stop/start premise. Exercise the extreme source count.
    let start = i64::MAX;
    let stop = i64::MIN;
    let count = stop.wrapping_sub(start);
    let observed = observe(raw, input.len() as i64, start, count);
    assert_eq!(observed, Observed::Err(BOUNDS_ERROR.into()));
    declarations.extend(
        slice
            .observation_declarations(
                derive_owner(b"wrapped-stop"),
                &input,
                start,
                count,
                observed.held(),
            )
            .unwrap(),
    );
    let (range, alternatives) = replacement.unwrap();
    let wrong_models = alternatives
        .into_iter()
        .map(|other| {
            let mut wrong_model = declarations.clone();
            assert_eq!(range.len(), other.len());
            wrong_model.splice(range.clone(), other);
            wrong_model
        })
        .collect();
    Binding {
        digest,
        requirements,
        declarations,
        wrong_models,
    }
}

fn check_model(ds: &[Declaration]) {
    dependent::check_environment(
        ds,
        &mut Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    check_declarations(ds).unwrap();
}
#[test]
fn authentic_bytes_slice_reference_and_cursor_rebind_partial_result() {
    let first = regenerate();
    check_model(&first.declarations);
    let artifact =
        DependentArtifact::new_bound(first.requirements, first.declarations, first.digest).unwrap();
    let recovered = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let rebound = regenerate();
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
    assert!(SliceObservation::checked_error("invalid utf-8").is_none());
    authentic_byte_size_guard_does_not_supply_logical_length_premise();
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert_refused(&number, Code::LawUnsupported, REASON);
}

fn find_mut(expr: &mut MirExpr, span: MirSourceSpan) -> Option<&mut MirExpr> {
    if expr.source_span() == Some(span)
        && matches!(expr,MirExpr::Call{func,..} if func.var_name()==Some("mesh_bytes_slice"))
    {
        return Some(expr);
    }
    expr.children_mut()
        .into_iter()
        .find_map(|child| find_mut(child, span))
}
#[test]
fn authentic_cursor_slice_rejects_stale_projection_count_result_and_span() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let site = bind_cursor(&fixture).unwrap();
    let original = fixture.modules[site.module_index].clone();
    for kind in 0..3 {
        let function = fixture.modules[site.module_index]
            .functions
            .iter_mut()
            .find(|f| f.name == site.symbol)
            .unwrap();
        let call = find_mut(&mut function.body, site.span).unwrap();
        let MirExpr::Call {
            args, source_span, ..
        } = call
        else {
            panic!("expected slice call")
        };
        let expected = match kind {
            0 => {
                let MirExpr::FieldAccess { field, .. } = &mut args[0] else {
                    panic!("expected raw projection")
                };
                *field = "bytes".into();
                "wrong raw Bytes projection"
            }
            1 => {
                let MirExpr::BinOp { op, .. } = &mut args[2] else {
                    panic!("expected signed count")
                };
                *op = BinOp::Add;
                "wrong signed slice count"
            }
            _ => {
                *source_span = None;
                "missing unique slice Result match"
            }
        };
        assert_eq!(bind_cursor(&fixture).err(), Some(expected));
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
    let old = fixture.checked.typeck[owner]
        .types
        .insert(range, Ty::result(Ty::list(Ty::int()), Ty::string()))
        .unwrap();
    assert_eq!(
        bind_cursor(&fixture).err(),
        Some("wrong checked slice result/span")
    );
    fixture.checked.typeck[owner].types.insert(range, old);
    assert!(bind_cursor(&fixture).is_ok());
}

#[path = "verify_held_bytes_utf8_tests.rs"]
mod utf8;
