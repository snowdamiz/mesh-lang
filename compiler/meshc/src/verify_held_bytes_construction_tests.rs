//! Held exact constructor correspondence; public ScanInput records do not
//! acquire this invariant merely because scan_input exists.
use super::*;
use mesh_verify_core::dependent_independent::check_declarations;
use mesh_verify_core::dependent_replay::{
    DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
};
use mesh_verify_core::held_list_universal::{bytes::HeldBytes, view::NATIVE_MAX_CAPACITY};
use mesh_verify_core::replay::Requirement;

struct ConstructorSite {
    identity: [u8; 32],
    byte: CheckedSite,
    symbol: String,
    module_index: usize,
}

// Match exact checked unshadowed qualified operation and actual MIR input
// identity. A native generic Ptr is not evidence of the source argument type.
fn bytes_call(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    member: &str,
    arg: &str,
    source_input: &Ty,
    source_output: &Ty,
    native_input: MirType,
    native_output: MirType,
) -> ReadResult<MirSourceSpan> {
    let Expr::CallExpr(call) = source else {
        return Err("wrong source Bytes call");
    };
    let Some(Expr::FieldAccess(callee)) = call.callee() else {
        return Err("wrong qualified Bytes call");
    };
    require!(
        callee.base().is_some_and(|base| is_name(&base, "Bytes"))
            && callee.field().is_some_and(|name| name.text() == member),
        "wrong source Bytes builtin"
    );
    require!(
        !reader
            .ty
            .function_references
            .contains_key(&callee.syntax().text_range())
            && reader.ty.types.get(&callee.syntax().text_range())
                == Some(&Ty::fun(vec![source_input.clone()], source_output.clone())),
        "wrong checked Bytes builtin signature"
    );
    let source_args = call.args();
    require!(
        source_args.len() == 1
            && is_name(&source_args[0], arg)
            && reader.checked(&source_args[0], source_input),
        "wrong checked Bytes input lineage"
    );
    require!(
        reader.lowered(source, mir, source_output),
        "stale checked Bytes call span/type"
    );
    let MirExpr::Call { func, args, ty, .. } = mir else {
        return Err("wrong direct Bytes MIR call");
    };
    require!(
        ty == &native_output
            && func.var_name() == Some(format!("mesh_bytes_{member}").as_str())
            && func.ty() == &MirType::FnPtr(vec![native_input.clone()], Box::new(native_output)),
        "wrong native Bytes operation/ABI"
    );
    require!(
        args.len() == 1 && args[0].var_name() == Some(arg) && args[0].ty() == &native_input,
        "wrong native Bytes input lineage"
    );
    Ok(source_span(reader.id, source.syntax()))
}

fn bind_constructor(fixture: &Fixture) -> ReadResult<ConstructorSite> {
    let context = fixture
        .law
        .context
        .as_ref()
        .ok_or("missing authentic context")?;
    let owner = context.nominal_owners["ScanInput"].id;
    let scope = authentic_scope(fixture);
    // This previously qualified boundary checks exact declaring owner, full
    // field order/types, registry and native layout, and the actual stored
    // guard/read. It does not invent a premise about arbitrary records.
    let byte = scope.bind(owner, "ScanInput", "byte", "bytes")?;
    require!(
        byte.guard == Guard::StoredSize,
        "wrong authentic byte guard"
    );
    require!(
        fixture.law.premise.is_none() && fixture.law.proof.is_none(),
        "unexpected authored law premise"
    );
    let id = owner.0 as usize;
    let parse = &fixture.project.module_parses[id];
    let module = &fixture.project.graph.modules[id];
    require!(
        module.name == "ParserRuntime.Cursor"
            && exact_source(&fixture.project.module_sources[id], CURSOR_HASH),
        "stale authentic constructor source/owner"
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
    let checked_record = &typeck.type_registry.struct_defs["ScanInput"];
    let checked_fields = &checked_record.fields;
    require!(
        checked_record.generic_params.is_empty()
            && checked_fields.as_slice()
                == [
                    ("raw".to_owned(), Ty::bytes()),
                    ("bytes".to_owned(), Ty::list(Ty::int())),
                    ("size".to_owned(), Ty::int())
                ],
        "wrong checked constructor fields"
    );
    let index = module_index(fixture, owner);
    let fns = parse
        .tree()
        .fn_defs()
        .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some("scan_input"))
        .collect::<Vec<_>>();
    let [f] = fns.as_slice() else {
        return Err("ambiguous constructor declaration");
    };
    let range = f.syntax().text_range();
    let entries = fixture.signatures[index]
        .iter()
        .filter(|e| {
            e.source_name == "scan_input"
                && e.source_file == Some(MirSourceId(id))
                && e.declaration == range
        })
        .collect::<Vec<_>>();
    let [entry] = entries.as_slice() else {
        return Err("missing checked constructor lowering");
    };
    let Some(Ty::Fun(params, result)) = typeck.types.get(&range) else {
        return Err("missing checked constructor signature");
    };
    let Ty::Con(result_con) = result.as_ref() else {
        return Err("wrong checked constructor signature/shape");
    };
    let names = f
        .param_list()
        .ok_or("missing parameters")?
        .params()
        .map(|p| p.name().map(|n| n.text().to_string()).unwrap_or_default())
        .collect::<Vec<_>>();
    require!(
        params.as_slice() == [Ty::string()]
            && result_con.name == "ScanInput"
            && result_con.indexed_origin.is_none()
            && typeck.types.get(&range) == Some(&entry.signature)
            && names == ["text"]
            && f.visibility().is_some()
            && f.guard().is_none(),
        "wrong checked constructor signature/shape"
    );
    let exports = fixture.checked.exports[id]
        .as_ref()
        .and_then(|e| e.functions.get("scan_input"))
        .ok_or("missing constructor export")?;
    require!(
        exports.vars.is_empty() && exports.ty == entry.signature,
        "stale constructor export"
    );
    let callees = verify_proof::checked_callees(
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
    );
    let callee = callees
        .get(entry.symbol.as_str())
        .ok_or("missing constructor MIR")?;
    require!(
        std::ptr::eq(callee.registry, &typeck.type_registry) && callee.lowering == Some(*entry),
        "stale constructor lowering owner"
    );
    verify_proof::require_unambiguous_definition(&fixture.modules, callee.function)
        .map_err(|_| "ambiguous constructor MIR")?;
    let mir = callee.function;
    require!(
        mir.params == [("text".to_owned(), MirType::String)]
            && mir.return_type == MirType::Struct("ScanInput".into()),
        "wrong constructor native ABI"
    );
    let symbol = fixture.modules[index]
        .symbols
        .get(&entry.symbol)
        .ok_or("missing constructor symbol")?;
    require!(
        symbol.source_name == "ParserRuntime.Cursor.scan_input"
            && f.name()
                .is_some_and(|n| symbol.definition == Some(source_span(owner, n.syntax()))),
        "wrong constructor source declaration"
    );
    let builtin_names = [
        "mesh_bytes_from_utf8",
        "mesh_bytes_to_list",
        "mesh_bytes_length",
    ];
    require!(
        !fixture.modules.iter().any(|m| m
            .functions
            .iter()
            .any(|f| builtin_names.contains(&f.name.as_str()))
            || m.native_functions
                .iter()
                .any(|f| builtin_names.contains(&f.name.as_str())
                    || builtin_names.contains(&f.symbol.as_str()))),
        "shadowed native Bytes operation"
    );
    let block = f.body().ok_or("missing constructor body")?;
    let parts = block.syntax().children().collect::<Vec<_>>();
    let [binding, tail] = parts.as_slice() else {
        return Err("wrong constructor source body");
    };
    let binding = LetBinding::cast(binding.clone()).ok_or("missing raw binding")?;
    require!(
        binding.name().and_then(|n| n.text()).as_deref() == Some("raw"),
        "wrong raw source binding"
    );
    let init = binding.initializer().ok_or("missing raw initializer")?;
    let Some(Expr::StructLiteral(literal)) = Expr::cast(tail.clone()) else {
        return Err("missing record literal");
    };
    let MirExpr::Let {
        name,
        ty: MirType::Ptr,
        value,
        body,
    } = &mir.body
    else {
        return Err("wrong native raw binding");
    };
    require!(name == "raw", "wrong native raw binding");
    let MirExpr::StructLit {
        name,
        fields,
        ty: MirType::Struct(nominal),
        ..
    } = body.as_ref()
    else {
        return Err("wrong native constructor literal");
    };
    require!(
        name == "ScanInput"
            && nominal == "ScanInput"
            && literal.type_name().as_deref() == Some("ScanInput"),
        "wrong constructed nominal"
    );
    let reader = SiteReader {
        id: owner,
        nominal: "ScanInput",
        field: "bytes",
        ty: typeck,
        entry,
    };
    let from = bytes_call(
        &reader,
        &init,
        value,
        "from_utf8",
        "text",
        &Ty::string(),
        &Ty::bytes(),
        MirType::String,
        MirType::Ptr,
    )?;
    let literal_expr = Expr::StructLiteral(literal.clone());
    // The checker represents a non-generic struct literal as App(Con, [])
    // even though its declared return annotation is Con. Preserve the exact
    // already-checked declaring constructor, both maps, and the MIR span.
    let literal_ty = Ty::App(Box::new(Ty::Con(result_con.clone())), vec![]);
    require!(
        reader.lowered(&literal_expr, body, &literal_ty),
        "wrong checked record literal span/type"
    );
    let src_fields = literal.fields().collect::<Vec<_>>();
    require!(
        src_fields.len() == 3 && fields.len() == 3,
        "wrong constructor field arity"
    );
    for (n, field) in ["raw", "bytes", "size"].into_iter().enumerate() {
        require!(
            src_fields[n].name().and_then(|n| n.text()).as_deref() == Some(field)
                && fields[n].0 == field,
            "wrong constructor field order"
        );
    }
    let raw = src_fields[0].value().ok_or("missing raw field value")?;
    require!(
        is_name(&raw, "raw")
            && reader.checked(&raw, &Ty::bytes())
            && fields[0].1.var_name() == Some("raw")
            && fields[0].1.ty() == &MirType::Ptr,
        "wrong raw field lineage/type"
    );
    let to = bytes_call(
        &reader,
        &src_fields[1].value().ok_or("missing list field")?,
        &fields[1].1,
        "to_list",
        "raw",
        &Ty::bytes(),
        &Ty::list(Ty::int()),
        MirType::Ptr,
        MirType::Ptr,
    )?;
    let length = bytes_call(
        &reader,
        &src_fields[2].value().ok_or("missing size field")?,
        &fields[2].1,
        "length",
        "raw",
        &Ty::bytes(),
        &Ty::int(),
        MirType::Ptr,
        MirType::Int,
    )?;

    let mut hash = Sha256::new();
    hash.update(b"mesh-held-scan-input-construction-v1\0");
    hash.update(byte.identity);
    hash.update(fixture.project.module_sources[id].as_bytes());
    for span in [
        source_span(owner, f.syntax()),
        source_span(owner, literal.syntax()),
        from,
        to,
        length,
    ] {
        hash.update(span.span.start.to_le_bytes());
        hash.update(span.span.end.to_le_bytes());
    }
    Ok(ConstructorSite {
        identity: hash.finalize().into(),
        byte,
        symbol: entry.symbol.clone(),
        module_index: index,
    })
}

fn source_identity(site: &ConstructorSite) -> [u8; 32] {
    // Bind actual byte/String/List storage, builder and Int-result ABI, checked
    // builtin/lowering, and LLVM declarations. These are opaque identity
    // inputs; the full proof model is regenerated on replay.
    let sources: &[(&str, &str)] = &[
        (
            include_str!("../../mesh-rt/src/bytes.rs"),
            "e7a327cc08374a26b6992cbf8ab9ea84812c276984dbcd511fc953c0cbdfbbe7",
        ),
        (
            include_str!("../../mesh-rt/src/string.rs"),
            "509b6489f4ce98e2c6f37889bf950b809a00a6e36e2f5e3bc012bae6ba4f04e3",
        ),
        (
            include_str!("../../mesh-rt/src/io.rs"),
            "7218653f17bb69ee7a188586c3c9284b708594e4dbe8fc03d7d5c20940be6275",
        ),
        (
            include_str!("../../mesh-rt/src/collections/list.rs"),
            "859940e6e5e06bd335c4c2a6238f02b2487d0a7687f9b915a3574ebfdabfef93",
        ),
        (
            include_str!("../../mesh-typeck/src/builtins.rs"),
            "1c777bc004efdace303b68920cda779d127160d34b3d27ffd64623cb68bd72a3",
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
    hash.update(b"mesh-held-scan-input-native-construction-v1\0");
    hash.update(site.identity);
    for (source, expected) in sources {
        assert!(exact_source(source, expected));
        hash.update(Sha256::digest(source.as_bytes()));
    }
    use mesh_rt::{
        bytes::{self, MeshBytes},
        string::MeshString,
    };
    let _: extern "C" fn(*const u8, u64) -> *mut MeshString = mesh_rt::mesh_string_new;
    let _: extern "C" fn(*const MeshString) -> *mut MeshBytes = bytes::mesh_bytes_from_utf8;
    let _: extern "C" fn(*const MeshBytes) -> *mut u8 = bytes::mesh_bytes_to_list;
    let _: extern "C" fn(*const MeshBytes) -> i64 = bytes::mesh_bytes_length;
    let _: extern "C" fn(*const MeshBytes, i64) -> *mut mesh_rt::io::MeshResult =
        bytes::mesh_bytes_get;
    hash.finalize().into()
}

// Native API observations of the exact constructor sequence, not an
// invocation of an authored law or generated whole-record executable.
fn observe(text: &str) -> (Vec<u8>, Vec<i64>, i64, i64) {
    use mesh_rt::bytes::*;
    assert!(text.len() as u64 <= NATIVE_MAX_CAPACITY);
    mesh_rt::mesh_rt_init();
    let string = mesh_rt::mesh_string_new(text.as_ptr(), text.len() as u64);
    assert!(!string.is_null());
    let raw = mesh_bytes_from_utf8(string);
    assert!(!raw.is_null());
    let size = mesh_bytes_length(raw);
    // The held test only enumerates bounded, small known constructor inputs.
    assert_eq!(size, text.len() as i64);
    let native_list = mesh_bytes_to_list(raw);
    let list_length = mesh_rt::mesh_list_length(native_list);
    assert_eq!(list_length, size);
    let mut bytes = Vec::new();
    let mut values = Vec::new();
    for index in 0..size {
        let result = mesh_bytes_get(raw, index);
        // SAFETY: this is the real Result<Int,String> from a proven in-range
        // index of a live, ordinary Bytes. Check the actual Ok tag before
        // reading its initialized boxed i64 payload.
        let value = unsafe {
            assert!(!result.is_null());
            assert_eq!((*result).tag, 0);
            assert!(!(*result).value.is_null());
            *(*result).value.cast::<i64>()
        };
        bytes.push(u8::try_from(value).unwrap());
        values.push(mesh_rt::mesh_list_get(native_list, index) as i64);
    }
    for index in [i64::MIN, -1, size, i64::MAX] {
        let result =
            mesh_rt::panic::catch_panic(|| mesh_rt::mesh_list_get(native_list, index)).unwrap_err();
        assert_eq!(result.code(), mesh_diagnostics::Code::Panic);
        assert_eq!(
            result.message(),
            format!("List.get: index {index} is out of bounds for a list of length {size}")
        );
    }
    (bytes, values, size, list_length)
}

struct Binding {
    digest: [u8; 32],
    requirements: Vec<DependentRequirement>,
    declarations: Vec<Declaration>,
    mismatches: Vec<Vec<Declaration>>,
}

fn regenerate(fixture: &Fixture) -> Binding {
    let site = bind_constructor(fixture).unwrap();
    let logical_fixture = SourceFixture::new();
    let logical_site = logical_fixture
        .scope()
        .bind(logical_fixture.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    assert_eq!(logical_site.guard, Guard::LogicalLength);
    let model = Refinement::new(&logical_site);
    let stored = Refinement::new(&site.byte);
    let proof = model.universal();
    let mut declarations = model.declarations;
    // Both exact sites use the same held List domain. Only append the actual
    // stored-guard operation/obligation produced by the qualified adapter.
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
    hash.update(source_identity(&site));
    hash.update(logical_site.identity);
    let digest: [u8; 32] = hash.finalize().into();
    let mut owner_hash = Sha256::new();
    owner_hash.update(b"mesh-held-typed-bytes-v1\0");
    owner_hash.update(digest);
    let bytes = HeldBytes {
        list: proof,
        owner: owner_hash.finalize().into(),
    };
    declarations.extend(bytes.declarations(stored.operation));

    let statement="forall bounded raw Bytes constructor witness and signed index. exact stored-size byte helper defined on converted list and raw length";
    let mut requirements = vec![DependentRequirement {
        theorem: bytes.constructor_totality(),
        requirement: Requirement {
            package: "held-bind-construction".into(),
            module: "ParserRuntime.Cursor".into(),
            function: "held_scan_input_subset".into(),
            arity: 3,
            signature: statement.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        },
    }];
    let mut wrong_instances = None;
    for (n, text) in ["", "Ascii", "é", "💡", "a\0é", "\u{7f}"]
        .into_iter()
        .enumerate()
    {
        let (raw, list, size, list_length) = observe(text);
        let mut h = Sha256::new();
        h.update(b"mesh-held-scan-input-instance-v1\0");
        h.update(digest);
        h.update((n as u64).to_le_bytes());
        let owner: [u8; 32] = h.finalize().into();
        let start = declarations.len();
        declarations.extend(
            bytes
                .observation_declarations(
                    owner,
                    stored.operation,
                    text,
                    &raw,
                    &list,
                    size,
                    list_length,
                )
                .unwrap(),
        );
        if text == "é" {
            // These mismatches come from different *legitimate* native
            // constructions, not forged pointers or invented runtime data.
            let (other_raw, other_list, _, _) = observe("è");
            let (_, _, short_size, short_length) = observe("a");
            let alternatives = [
                bytes
                    .observation_declarations(
                        owner,
                        stored.operation,
                        text,
                        &other_raw,
                        &list,
                        size,
                        list_length,
                    )
                    .unwrap(),
                bytes
                    .observation_declarations(
                        owner,
                        stored.operation,
                        text,
                        &raw,
                        &other_list,
                        size,
                        list_length,
                    )
                    .unwrap(),
                bytes
                    .observation_declarations(
                        owner,
                        stored.operation,
                        text,
                        &raw,
                        &list,
                        short_size,
                        list_length,
                    )
                    .unwrap(),
                bytes
                    .observation_declarations(
                        owner,
                        stored.operation,
                        text,
                        &raw,
                        &list,
                        size,
                        short_length,
                    )
                    .unwrap(),
            ];
            wrong_instances = Some((start..declarations.len(), alternatives));
        }
        let statement="forall signed index. defined(stored_guard(observed_converted_list,index,observed_size))";
        requirements.push(DependentRequirement {
            theorem: GlobalId { owner, ordinal: 10 },
            requirement: Requirement {
                package: "held-bind-construction".into(),
                module: "ParserRuntime.Cursor".into(),
                function: format!("held_constructed_input_{n}"),
                arity: 1,
                signature: statement.into(),
                access: "theorem".into(),
                requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
            },
        });
    }
    let (range, alternatives) = wrong_instances.unwrap();
    let mismatches = alternatives
        .into_iter()
        .map(|alternative| {
            assert_eq!(range.len(), alternative.len());
            let mut model = declarations.clone();
            model.splice(range.clone(), alternative);
            model
        })
        .collect();
    Binding {
        digest,
        requirements,
        declarations,
        mismatches,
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
fn authentic_scan_input_constructor_subset_rebinds_distinct_bytes_and_list() {
    let first = regenerate(&parser_fixture("law-candidates-t213/hex-end.law", HEX));
    check_model(&first.declarations);
    let artifact =
        DependentArtifact::new_bound(first.requirements, first.declarations, first.digest).unwrap();
    let replayed = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let rebound = regenerate(&parser_fixture("law-candidates-t213/hex-end.law", HEX));
    assert_eq!(first.digest, rebound.digest);
    replayed
        .check_project_bound(&rebound.requirements, &rebound.declarations, rebound.digest)
        .unwrap();
    check_model(&rebound.declarations);
    check_declarations(&replayed.declarations).unwrap();
    for wrong in &rebound.mismatches {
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
            replayed.check_project_bound(&rebound.requirements, wrong, rebound.digest),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
    let mut stale = rebound.digest;
    stale[0] ^= 1;
    assert!(matches!(
        replayed.check_project_bound(&rebound.requirements, &rebound.declarations, stale),
        Err(DependentReplayError::ProjectSourceModelMismatch)
    ));
    // No proof for the actual authored law or arbitrary public ScanInput:
    // prior authentic counterexample and refusal are kept and re-exercised.
    authentic_byte_size_guard_does_not_supply_logical_length_premise();
}

#[test]
fn authentic_scan_input_constructor_rejects_wrong_native_lineage_and_checked_type() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    assert_scan_input(&fixture);
    let site = bind_constructor(&fixture).unwrap();
    let owner = site.byte.owner.0 as usize;
    let literal_range = {
        let function = fixture.project.module_parses[owner]
            .tree()
            .fn_defs()
            .find(|f| f.name().and_then(|n| n.text()).as_deref() == Some("scan_input"))
            .unwrap();
        let block = function.body().unwrap();
        let node = block.syntax().children().nth(1).unwrap();
        let Some(Expr::StructLiteral(literal)) = Expr::cast(node) else {
            panic!("expected checked constructor literal");
        };
        literal.syntax().text_range()
    };
    let entry_index = fixture.signatures[site.module_index]
        .iter()
        .position(|entry| entry.symbol == site.symbol)
        .unwrap();
    let literal_ty = fixture.checked.typeck[owner].types[&literal_range].clone();
    let Ty::App(head, args) = &literal_ty else {
        panic!("expected zero-argument checked literal type");
    };
    let Ty::Con(con) = head.as_ref() else {
        panic!("expected literal nominal constructor");
    };
    assert!(args.is_empty() && con.name == "ScanInput" && con.indexed_origin.is_none());
    assert_eq!(
        fixture.signatures[site.module_index][entry_index].expression_types[&literal_range],
        literal_ty
    );
    let mut foreign = con.clone();
    foreign.indexed_origin = Some(std::sync::Arc::new("Other.Module".to_owned()));
    let wrong = [
        Ty::Con(con.clone()),
        Ty::App(head.clone(), vec![Ty::int()]),
        Ty::App(Box::new(Ty::Con(foreign)), vec![]),
    ];
    for ty in wrong {
        // Each map must independently match the precise literal type.
        fixture.checked.typeck[owner]
            .types
            .insert(literal_range, ty.clone());
        assert_eq!(
            bind_constructor(&fixture).err(),
            Some("wrong checked record literal span/type")
        );
        fixture.checked.typeck[owner]
            .types
            .insert(literal_range, literal_ty.clone());
        fixture.signatures[site.module_index][entry_index]
            .expression_types
            .insert(literal_range, ty);
        assert_eq!(
            bind_constructor(&fixture).err(),
            Some("wrong checked record literal span/type")
        );
        fixture.signatures[site.module_index][entry_index]
            .expression_types
            .insert(literal_range, literal_ty.clone());
    }
    let original = fixture.modules[site.module_index].clone();
    let function = fixture.modules[site.module_index]
        .functions
        .iter_mut()
        .find(|f| f.name == site.symbol)
        .unwrap();
    let MirExpr::Let { body, .. } = &mut function.body else {
        panic!("expected constructor binding");
    };
    let MirExpr::StructLit { source_span, .. } = body.as_mut() else {
        panic!("expected constructor literal");
    };
    assert!(source_span.take().is_some());
    assert_eq!(
        bind_constructor(&fixture).err(),
        Some("wrong checked record literal span/type")
    );
    fixture.modules[site.module_index] = original.clone();
    assert!(bind_constructor(&fixture).is_ok());

    let function = fixture.modules[site.module_index]
        .functions
        .iter_mut()
        .find(|f| f.name == site.symbol)
        .unwrap();
    let MirExpr::Let { body, .. } = &mut function.body else {
        panic!("expected constructor binding");
    };
    let MirExpr::StructLit { fields, .. } = body.as_mut() else {
        panic!("expected constructor literal");
    };
    let MirExpr::Call { args, .. } = &mut fields[1].1 else {
        panic!("expected conversion");
    };
    args[0] = MirExpr::Var("other_raw".into(), MirType::Ptr);
    assert_eq!(
        bind_constructor(&fixture).err(),
        Some("wrong native Bytes input lineage")
    );
    fixture.modules[site.module_index] = original;
    let raw = &mut fixture.checked.typeck[owner]
        .type_registry
        .struct_defs
        .get_mut("ScanInput")
        .unwrap()
        .fields[0]
        .1;
    let original = std::mem::replace(raw, Ty::list(Ty::int()));
    assert!(bind_constructor(&fixture).is_err());
    fixture.checked.typeck[owner]
        .type_registry
        .struct_defs
        .get_mut("ScanInput")
        .unwrap()
        .fields[0]
        .1 = original;
    assert!(bind_constructor(&fixture).is_ok());
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert!(number.law.premise.is_none() && number.law.proof.is_none());
    assert_eq!(bind_constructor(&number).unwrap().identity, site.identity);
    assert_refused(&number, Code::LawUnsupported, REASON);
}

// Reuse the exact checked constructor binder without repeating the native
// observation loop. The result is a source identity, not a record invariant.
pub(super) fn constructive_window_constructor(
    fixture: &Fixture,
) -> ReadResult<(CheckedSite, [u8; 32])> {
    let site = bind_constructor(fixture)?;
    let identity = source_identity(&site);
    Ok((site.byte, identity))
}
