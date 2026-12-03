// Test-only observations of the exact Bind T2.1.3 lexer requirements.

use super::*;
use mesh_codegen::mir::{BinOp, MirExpr};

const REASON: &str = "contextual proof model does not support checked field `ParserRuntime.Cursor.ScanInput.bytes` of type `List<Int>`";
const HEX: &str = include_str!("../tests/fixtures/context/actual_parser/pending/hex-end.law");
const NUMBER: &str = include_str!("../tests/fixtures/context/actual_parser/pending/number_end.law");
const CURSOR_HASH: &str = "0c0acf789352379bb0af7f9b65e03e4e3c03b7ec2faedbc554fe4780adf82a51";
const SCAN_HASH: &str = "af9b9c7f277b5ef74032013c821062f474d10f98f22d4be50b22caa2f0f65354";

fn exact_source(source: &str, digest: &str) -> bool {
    format!("{:x}", Sha256::digest(source.as_bytes())) == digest
}

fn parser_fixture(path: &str, requirement: &str) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/context/actual_parser");
    let mut fixture_hash = Sha256::new();
    for path in [
        "parser/mesh.toml",
        "parser/main.mpl",
        "parser/parser.mpl",
        "parser/parser_runtime/address.mpl",
        "parser/parser_runtime/cursor.mpl",
        "parser/parser_runtime/result_json.mpl",
        "parser/parser_runtime/scan.mpl",
        "parser/parser_runtime/timestamp.mpl",
        "parser/parser_runtime/transform.mpl",
        "parser/parser_runtime/value.mpl",
        "record/mesh.toml",
        "record/record.mpl",
        "record/record_json.mpl",
    ] {
        let dest = directory.path().join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let bytes = fs::read(fixtures.join(path)).unwrap();
        fixture_hash.update(path.as_bytes());
        fixture_hash.update([0]);
        fixture_hash.update(&bytes);
        fixture_hash.update([0]);
        fs::write(dest, bytes).unwrap();
    }
    assert_eq!(
        format!("{:x}", fixture_hash.finalize()),
        "ed5475622d2f105c3df145f87c8f99f297e56c5f14d66b22e0fba23b61099faa"
    );
    let root = directory.path().join("parser");
    let project = load_modules(&root, None, &[], false, &read_file).unwrap();
    let mut checked = check_project(&project, false);
    for result in &checked.typeck {
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }
    let source = SourceFile::new(PathBuf::from(path), requirement.to_owned());
    let mut laws = bind_file(
        "bind-parser",
        path,
        &source,
        mesh_parser::law::parse(requirement).unwrap(),
        &project,
        &checked,
    )
    .unwrap();
    assert_eq!(laws.len(), 1);
    let law = laws.pop().unwrap();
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
    Fixture {
        _directory: directory,
        project,
        checked,
        modules,
        signatures: lowering.signatures,
        law,
    }
}

fn module_index(fixture: &Fixture, id: ModuleId) -> usize {
    fixture
        .project
        .compilation_order
        .iter()
        .position(|owner| *owner == id)
        .unwrap()
}

fn assert_scan_input(fixture: &Fixture) -> usize {
    let context = fixture.law.context.as_ref().unwrap();
    let cursor = fixture
        .project
        .graph
        .resolve("ParserRuntime.Cursor")
        .unwrap();
    let selection = &context.nominal_owners["ScanInput"];
    assert_eq!(selection.id, cursor);
    assert_eq!(selection.module, "ParserRuntime.Cursor");
    assert!(selection.dependency.is_none());
    assert_eq!(context.nominal_owners.len(), 1);
    assert!(exact_source(
        &fixture.project.module_sources[cursor.0 as usize],
        CURSOR_HASH
    ));
    let owners = contextual_nominal_owners(context, &fixture.project, &fixture.checked).unwrap();
    let owner = &owners["ScanInput"];
    assert_eq!(owner.id, cursor);
    assert!(std::ptr::eq(
        owner.registry,
        &fixture.checked.typeck[cursor.0 as usize].type_registry
    ));
    let fields = vec![
        ("raw".to_owned(), Ty::bytes()),
        ("bytes".to_owned(), Ty::list(Ty::int())),
        ("size".to_owned(), Ty::int()),
    ];
    for registry in [
        owner.registry,
        &context.selected,
        &fixture.law.expected_types.type_registry,
        &fixture.checked.typeck[fixture.law.module_id.0 as usize].type_registry,
    ] {
        assert_eq!(registry.struct_defs["ScanInput"].fields, fields);
    }
    // The existing structural list type mapping must consume the real
    // declaring registry's checked element type, not a native pointer slot.
    // This observes the field type alone; it does not model ScanInput or get.
    let declarations = verify_proof::nominal_declarations(&fixture.project, &fixture.checked);
    let mut session = verify_proof::ModelSession::new(&fixture.modules, &declarations);
    let checked_fields = &owner.registry.struct_defs["ScanInput"].fields;
    let list = session
        .checked_type(&checked_fields[1].1, owner.registry)
        .unwrap();
    assert!(matches!(list, verify_proof::model::ModelType::List(element)
        if *element == verify_proof::model::ModelType::Int));
    let bool_list = session
        .checked_type(&Ty::list(Ty::bool()), owner.registry)
        .unwrap();
    assert!(
        matches!(bool_list, verify_proof::model::ModelType::List(element)
        if *element == verify_proof::model::ModelType::Bool)
    );
    assert!(session
        .checked_type(&checked_fields[0].1, owner.registry)
        .is_err());
    let index = module_index(fixture, cursor);
    let layout = fixture.modules[index]
        .structs
        .iter()
        .find(|def| def.name == "ScanInput")
        .unwrap();
    assert_eq!(
        layout.fields,
        [
            ("raw".to_owned(), MirType::Ptr),
            ("bytes".to_owned(), MirType::Ptr),
            ("size".to_owned(), MirType::Int)
        ]
    );
    index
}

fn assert_get_sites(
    parse: &mesh_parser::Parse,
    typeck: &mesh_typeck::TypeckResult,
    entry: &LoweredSignature,
    body: &MirFunction,
    count: usize,
) {
    let function = parse
        .tree()
        .fn_defs()
        .find(|f| f.syntax().text_range() == entry.declaration)
        .unwrap();
    let source_id = entry.source_file.unwrap();
    let calls = function
        .syntax()
        .descendants()
        .filter_map(|node| {
            let Expr::CallExpr(call) = Expr::cast(node)? else {
                return None;
            };
            let Expr::FieldAccess(access) = call.callee()? else {
                return None;
            };
            let Expr::NameRef(base) = access.base()? else {
                return None;
            };
            (base.text().as_deref() == Some("List") && access.field()?.text() == "get")
                .then_some(call)
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), count);
    for call in calls {
        let range = call.syntax().text_range();
        let args = call.args();
        assert_eq!(args.len(), 2);
        let Expr::FieldAccess(field) = &args[0] else {
            panic!("expected a checked field projection")
        };
        let receiver = field.base().unwrap();
        assert!(matches!(&receiver, Expr::NameRef(base) if base.text().as_deref() == Some("src")));
        assert_eq!(field.field().unwrap().text(), "bytes");
        assert_eq!(
            typeck.types[&receiver.syntax().text_range()].con_name(),
            Some("ScanInput")
        );
        assert_eq!(
            typeck.types[&args[0].syntax().text_range()],
            Ty::list(Ty::int())
        );
        assert_eq!(typeck.types[&args[1].syntax().text_range()], Ty::int());
        assert_eq!(typeck.types[&range], Ty::int());
        let callee_range = call.callee().unwrap().syntax().text_range();
        assert_eq!(
            typeck.types[&callee_range],
            Ty::fun(vec![Ty::list(Ty::int()), Ty::int()], Ty::int())
        );
        assert_eq!(entry.expression_types[&range], Ty::int());
        assert_eq!(
            entry.expression_types[&args[0].syntax().text_range()],
            Ty::list(Ty::int())
        );
        let location = |source: &Expr| {
            let range = source.syntax().text_range();
            MirSourceSpan {
                file: source_id,
                span: Span::new(range.start().into(), range.end().into()),
            }
        };
        let source_span = MirSourceSpan {
            file: source_id,
            span: Span::new(range.start().into(), range.end().into()),
        };
        let nodes = body
            .body
            .descendants()
            .into_iter()
            .filter(|expr| {
                matches!(expr, MirExpr::Call { .. }) && expr.source_span() == Some(source_span)
            })
            .collect::<Vec<_>>();
        let [MirExpr::Call {
            func,
            args: native,
            ty,
            ..
        }] = nodes.as_slice()
        else {
            panic!("expected one lowered call at {range:?}")
        };
        assert_eq!(func.var_name(), Some("mesh_list_get"));
        // The MIR builtin's uniform return slot is Ptr; the call's
        // checked value is Int. LLVM declares the runtime slot as i64.
        assert_eq!(
            *func.ty(),
            MirType::FnPtr(vec![MirType::Ptr, MirType::Int], Box::new(MirType::Ptr))
        );
        assert_eq!(*ty, MirType::Int);
        let [MirExpr::FieldAccess {
            object,
            field,
            ty: storage,
            source_span,
        }, index] = native.as_slice()
        else {
            panic!("expected list projection and index")
        };
        assert_eq!(field, "bytes");
        assert_eq!(*storage, MirType::Ptr);
        assert_eq!(*source_span, Some(location(&args[0])));
        assert_eq!(object.var_name(), Some("src"));
        assert_eq!(*object.ty(), MirType::Struct("ScanInput".into()));
        assert_eq!(*index.ty(), MirType::Int);
        match &args[1] {
            Expr::NameRef(name) => {
                assert_eq!(name.text().as_deref(), Some("at"));
                assert_eq!(index.var_name(), Some("at"));
            }
            Expr::BinaryExpr(add) => {
                assert_eq!(add.op().unwrap().kind(), SyntaxKind::PLUS);
                let MirExpr::BinOp {
                    op: BinOp::Add,
                    lhs,
                    rhs,
                    ..
                } = index
                else {
                    panic!("expected lowered at + 1");
                };
                assert_eq!(index.source_span(), Some(location(&args[1])));
                assert_eq!(lhs.var_name(), Some("at"));
                assert!(matches!(rhs.as_ref(), MirExpr::IntLit(1, MirType::Int)));
            }
            _ => panic!("unexpected authenticated index expression"),
        }
    }
}

fn assert_declared_callee(
    fixture: &Fixture,
    owner: ModuleId,
    declaration: &FnDef,
    callee: verify_proof::CheckedCallee<'_>,
) {
    let entry = callee.lowering.unwrap();
    let id = owner.0 as usize;
    let module = &fixture.modules[module_index(fixture, owner)];
    let name = declaration.name().unwrap();
    let source_name = name.text().unwrap();
    let range = name.syntax().text_range();
    assert_eq!(entry.source_name, source_name);
    assert_eq!(entry.source_file, Some(MirSourceId(id)));
    assert_eq!(entry.declaration, declaration.syntax().text_range());
    assert_eq!(
        fixture.checked.typeck[id].types.get(&entry.declaration),
        Some(callee.signature)
    );
    assert_eq!(&entry.signature, callee.signature);
    assert!(std::ptr::eq(
        callee.registry,
        &fixture.checked.typeck[id].type_registry
    ));
    assert!(std::ptr::eq(
        callee.function,
        lowered_function(module, &entry.symbol).unwrap()
    ));
    verify_proof::require_unambiguous_definition(&fixture.modules, callee.function).unwrap();
    let symbol = &module.symbols[&entry.symbol];
    assert_eq!(
        symbol.source_name,
        format!("{}.{}", fixture.project.graph.get(owner).name, source_name)
    );
    assert_eq!(
        symbol.definition,
        Some(MirSourceSpan {
            file: MirSourceId(id),
            span: Span::new(range.start().into(), range.end().into())
        })
    );
}

fn assert_hex_end_call_chain(fixture: &Fixture, cursor: ModuleId) {
    use mesh_typeck::FunctionReference;

    let law = &fixture.law;
    let scan_id = law.module_id;
    let scan = scan_id.0 as usize;
    let cursor_id = cursor.0 as usize;
    let scan_parse = &fixture.project.module_parses[scan];
    let cursor_parse = &fixture.project.module_parses[cursor_id];
    let scan_typeck = &fixture.checked.typeck[scan];
    let cursor_typeck = &fixture.checked.typeck[cursor_id];
    let cursor_exports = fixture.checked.exports[cursor_id].as_ref().unwrap();
    let cursor_module = fixture.project.graph.get(cursor);
    assert_eq!(cursor_module.name, "ParserRuntime.Cursor");
    assert!(fixture
        .project
        .graph
        .get(scan_id)
        .dependencies
        .contains(&cursor));
    let callees = verify_proof::checked_callees(
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
    );
    let root = callees[law.symbol.as_str()];
    let entry = root.lowering.unwrap();
    let declaration = scan_parse
        .tree()
        .fn_defs()
        .find(|f| f.syntax().text_range() == entry.declaration)
        .unwrap();
    assert_eq!(entry.source_name, "hex_end");
    assert_eq!(
        u32::from(entry.declaration.start()),
        law.entry.declaration.start
    );
    assert_eq!(
        u32::from(entry.declaration.end()),
        law.entry.declaration.end
    );
    assert_eq!(root.signature, &law.signature);
    assert_declared_callee(fixture, scan_id, &declaration, root);

    for (name, count) in [("byte", 2), ("scan_while", 1)] {
        let imports = scan_parse
            .tree()
            .items()
            .filter_map(|item| {
                let Item::FromImportDecl(import) = item else {
                    return None;
                };
                import
                    .import_list()?
                    .names()
                    .any(|n| n.text().as_deref() == Some(name))
                    .then(|| import.module_path().unwrap().segments().join("."))
            })
            .collect::<Vec<_>>();
        assert_eq!(imports, [cursor_module.name.clone()]);
        let definitions = cursor_parse
            .tree()
            .fn_defs()
            .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some(name))
            .collect::<Vec<_>>();
        let [definition] = definitions.as_slice() else {
            panic!("expected one Cursor declaration for {name}")
        };
        assert!(definition.visibility().is_some());
        let export = &cursor_exports.functions[name];
        assert!(export.vars.is_empty());
        assert_eq!(
            cursor_typeck.types.get(&definition.syntax().text_range()),
            Some(&export.ty)
        );

        let calls = declaration
            .syntax()
            .descendants()
            .filter_map(|node| {
                let Expr::CallExpr(call) = Expr::cast(node)? else {
                    return None;
                };
                let Expr::NameRef(callee) = call.callee()? else {
                    return None;
                };
                (callee.text().as_deref() == Some(name)).then_some((call, callee))
            })
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), count);
        for (call, source_callee) in calls {
            let range = call.syntax().text_range();
            let callee_range = source_callee.syntax().text_range();
            assert!(
                matches!(scan_typeck.function_references.get(&callee_range), Some(FunctionReference::Imported(imported)) if imported == name)
            );
            assert_eq!(scan_typeck.types.get(&callee_range), Some(&export.ty));
            assert_eq!(scan_typeck.types.get(&range), Some(&Ty::int()));
            assert_eq!(entry.expression_types.get(&range), Some(&Ty::int()));
            let span = MirSourceSpan {
                file: MirSourceId(scan),
                span: Span::new(range.start().into(), range.end().into()),
            };
            let nodes = root
                .function
                .body
                .descendants()
                .into_iter()
                .filter(|expr| {
                    matches!(expr, MirExpr::Call { .. }) && expr.source_span() == Some(span)
                })
                .collect::<Vec<_>>();
            let [MirExpr::Call { func, args, ty, .. }] = nodes.as_slice() else {
                panic!("expected exactly one lowered call to {name} at {range:?}");
            };
            // Follow the recorded call edge, not an invented MIR spelling.
            let target = callees[func.var_name().unwrap()];
            assert_declared_callee(fixture, cursor, definition, target);
            assert_eq!(target.signature, &export.ty);
            assert_eq!(
                func.ty(),
                &MirType::FnPtr(
                    target
                        .function
                        .params
                        .iter()
                        .map(|(_, ty)| ty.clone())
                        .collect(),
                    Box::new(target.function.return_type.clone()),
                )
            );
            assert_eq!(args.len(), call.args().len());
            assert_eq!(args.len(), target.function.params.len());
            assert_eq!(ty, &MirType::Int);
            assert_eq!(&target.function.return_type, ty);
            assert_get_sites(
                cursor_parse,
                cursor_typeck,
                target.lowering.unwrap(),
                target.function,
                1,
            );
        }
    }
}

#[test]
fn authentic_hex_end_observes_checked_list_field_and_get_without_admission() {
    assert!(exact_source(
        HEX,
        "43a91570edc3f51ffd1312ace42d5da0a48dd00965b69cee2df99ca1509dc69c"
    ));
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let law = &fixture.law;
    assert_eq!(
        serde_json::to_value(&law.entry).unwrap(),
        serde_json::json!({
            "target": {"package": "bind-parser", "module": "ParserRuntime.Scan", "function": "hex_end", "arity": 3, "signature": "(ScanInput, Int, Int) -> Int"},
            "access": "private",
            "requirement_digest": "163ac40474c85a36fd6f4cecf97e961b5d1cd86c75f18f4f107746b35e7610cf",
            "location": {"path": "law-candidates-t213/hex-end.law", "start": 309, "end": 1197, "line": 7, "column": 1},
            "declaration": {"path": "parser_runtime/scan.mpl", "start": 999, "end": 1314, "line": 63, "column": 1}
        })
    );
    let scan = &fixture.project.module_sources[law.module_id.0 as usize];
    assert!(exact_source(scan, SCAN_HASH));
    let stale = scan.replacen("byte(src, at) == 48", "byte(src, at) == 49", 1);
    assert_ne!(scan.as_str(), stale.as_str());
    assert_eq!(scan.len(), stale.len());
    assert!(!exact_source(&stale, SCAN_HASH));
    let stale_requirement = HEX.replacen("at) == 48", "at) == 49", 1);
    assert_ne!(HEX, stale_requirement.as_str());
    let path = "law-candidates-t213/hex-end.law";
    let source = SourceFile::new(PathBuf::from(path), stale_requirement.clone());
    let stale_bound = bind_file(
        "bind-parser",
        path,
        &source,
        mesh_parser::law::parse(&stale_requirement).unwrap(),
        &fixture.project,
        &fixture.checked,
    )
    .unwrap();
    assert_eq!(stale_bound.len(), 1);
    assert_ne!(
        stale_bound[0].entry.requirement_digest,
        law.entry.requirement_digest
    );
    // A comment about valid offsets is not a checked premise. The
    // list length must actually bound every index, not just src.size.
    assert!(law.premise.is_none() && law.proof.is_none());
    assert_refused(&fixture, Code::LawUnsupported, REASON);
    let cursor_index = assert_scan_input(&fixture);
    assert_ne!(cursor_index, owner_index(&fixture));
    let context = law.context.as_ref().unwrap();
    let source = MirSourceId(fixture.project.module_parses.len());
    let (expected, entries) =
        mesh_codegen::mir::lower::lower_contextual_law_to_mir_with_signatures(
            &law.expected,
            &law.expected_types,
            &context.selected,
            source,
        )
        .unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.source_name == "hex_end")
        .unwrap();
    assert_eq!(entry.source_file, Some(source));
    assert_get_sites(
        &law.expected,
        &law.expected_types,
        entry,
        lowered_function(&expected, &entry.symbol).unwrap(),
        2,
    );
    let cursor = context.nominal_owners["ScanInput"].id.0 as usize;
    let byte = fixture.signatures[cursor_index]
        .iter()
        .find(|entry| entry.source_name == "byte")
        .unwrap();
    assert_eq!(byte.source_file, Some(MirSourceId(cursor)));
    assert_get_sites(
        &fixture.project.module_parses[cursor],
        &fixture.checked.typeck[cursor],
        byte,
        lowered_function(&fixture.modules[cursor_index], &byte.symbol).unwrap(),
        1,
    );
    assert_hex_end_call_chain(&fixture, context.nominal_owners["ScanInput"].id);
    let registry = &mut fixture.law.expected_types.type_registry;
    let original = registry.struct_defs["ScanInput"].fields[1].1.clone();
    let wrong = Ty::list(Ty::bool());
    assert_eq!(
        mesh_codegen::mir::types::resolve_type(&wrong, registry),
        MirType::Ptr
    );
    registry.struct_defs.get_mut("ScanInput").unwrap().fields[1].1 = wrong;
    assert_refused(
        &fixture,
        Code::LawUnverified,
        "checked contextual nominal layout disagrees for `ScanInput`",
    );
    fixture
        .law
        .expected_types
        .type_registry
        .struct_defs
        .get_mut("ScanInput")
        .unwrap()
        .fields[1]
        .1 = original;

    let original = fixture.modules[cursor_index].clone();
    fixture.modules[cursor_index]
        .structs
        .iter_mut()
        .find(|def| def.name == "ScanInput")
        .unwrap()
        .fields
        .swap(0, 1);
    assert_refused(
        &fixture,
        Code::LawUnverified,
        "native MIR layout disagree for `ScanInput`",
    );
    fixture.modules[cursor_index] = original;
    assert_refused(&fixture, Code::LawUnsupported, REASON);

    let context = fixture.law.context.as_mut().unwrap();
    context.nominal_owners.insert(
        "ScanInput".into(),
        SelectedNominalOwner {
            id: context.owner,
            module: context.module.clone(),
            dependency: None,
        },
    );
    assert_refused(
        &fixture,
        Code::LawUnverified,
        "no unique checked public declaration",
    );
}

#[test]
fn authentic_number_end_same_module_control_keeps_list_field_refusal() {
    assert!(exact_source(
        NUMBER,
        "71a8b62935d1398e34b559b0fafb2cf6103f5e5a6a25c595e7671155ccd83ce6"
    ));
    let fixture = parser_fixture("laws-pending/number_end.law", NUMBER);
    let law = &fixture.law;
    assert_eq!(
        serde_json::to_value(&law.entry).unwrap(),
        serde_json::json!({
            "target": {"package": "bind-parser", "module": "ParserRuntime.Cursor", "function": "number_end", "arity": 4, "signature": "(ScanInput, Int, Int, Bool) -> Int"},
            "access": "public",
            "requirement_digest": "01953da6ca106ab5e24ecb7bc7cced4af833a7de06e54669e85f92a2cf0e9937",
            "location": {"path": "laws-pending/number_end.law", "start": 642, "end": 1465, "line": 11, "column": 1},
            "declaration": {"path": "parser_runtime/cursor.mpl", "start": 2459, "end": 3312, "line": 104, "column": 1}
        })
    );
    assert!(law.premise.is_none() && law.proof.is_none());
    assert_eq!(assert_scan_input(&fixture), owner_index(&fixture));
    assert_refused(&fixture, Code::LawUnsupported, REASON);
}

mod held_list_operation {
    include!("verify_held_list_operation_tests.rs");
}
