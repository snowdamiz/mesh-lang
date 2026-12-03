//! Exact checked scan_while and named predicate boundary. Native controls
//! observe real List slots; they do not execute a compiled Mesh scan function.
use super::*;
use mesh_typeck::FunctionReference;
use mesh_verify_core::held_list_universal::scan::{HeldScan, Predicate};

struct FunctionSite<'a> {
    owner: ModuleId,
    source: FnDef,
    entry: &'a LoweredSignature,
    mir: &'a MirFunction,
    reader: SiteReader<'a>,
}
fn function_site<'a>(
    fixture: &'a Fixture,
    owner: ModuleId,
    name: &str,
) -> ReadResult<FunctionSite<'a>> {
    let id = owner.0 as usize;
    let module = fixture.project.graph.get(owner);
    let index = module_index(fixture, owner);
    let definitions = fixture.project.module_parses[id]
        .tree()
        .fn_defs()
        .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some(name))
        .collect::<Vec<_>>();
    let [source] = definitions.as_slice() else {
        return Err("wrong unique scan declaration");
    };
    let entries = fixture.signatures[index]
        .iter()
        .filter(|entry| {
            entry.source_name == name
                && entry.source_file == Some(MirSourceId(id))
                && entry.declaration == source.syntax().text_range()
        })
        .collect::<Vec<_>>();
    let [entry] = entries.as_slice() else {
        return Err("wrong checked scan declaration");
    };
    let entry = *entry;
    let typeck = &fixture.checked.typeck[id];
    require!(
        typeck.types.get(&entry.declaration) == Some(&entry.signature),
        "stale checked scan declaration type"
    );
    let callees = verify_proof::checked_callees(
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
    );
    let callee = callees
        .get(entry.symbol.as_str())
        .ok_or("missing checked scan MIR")?;
    require!(
        std::ptr::eq(callee.registry, &typeck.type_registry) && callee.lowering == Some(entry),
        "wrong scan declaring registry"
    );
    let mir = callee.function;
    verify_proof::require_unambiguous_definition(&fixture.modules, mir)
        .map_err(|_| "ambiguous scan definition")?;
    let symbol = fixture.modules[index]
        .symbols
        .get(&entry.symbol)
        .ok_or("missing scan symbol")?;
    require!(
        symbol.source_name == format!("{}.{}", module.name, name)
            && source
                .name()
                .is_some_and(|n| symbol.definition == Some(source_span(owner, n.syntax()))),
        "wrong scan declaration owner"
    );
    if source.visibility().is_some() {
        let export = fixture.checked.exports[id]
            .as_ref()
            .and_then(|e| e.functions.get(name))
            .ok_or("missing scan export")?;
        require!(
            export.vars.is_empty() && export.ty == entry.signature,
            "stale scan export"
        );
    }
    require!(source.guard().is_none(), "unexpected scan function guard");
    Ok(FunctionSite {
        owner,
        source: source.clone(),
        entry,
        mir,
        reader: SiteReader {
            id: owner,
            nominal: "ScanInput",
            field: "bytes",
            ty: typeck,
            entry,
        },
    })
}

fn has_reference(reader: &SiteReader<'_>, source: &Expr, name: &str, imported: bool) -> bool {
    match reader
        .ty
        .function_references
        .get(&source.syntax().text_range())
    {
        Some(FunctionReference::Imported(n)) => imported && n == name,
        Some(FunctionReference::Defined(n)) => !imported && n == name,
        _ => false,
    }
}
fn predicate_ty() -> Ty {
    Ty::fun(vec![Ty::int()], Ty::bool())
}
fn predicate_abi() -> MirType {
    MirType::Closure(vec![MirType::Int], Box::new(MirType::Bool))
}
fn local(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    name: &str,
    ty: &Ty,
    abi: &MirType,
) -> bool {
    is_name(source, name)
        && reader.checked(source, ty)
        && mir.var_name() == Some(name)
        && mir.ty() == abi
}
fn int_var(reader: &SiteReader<'_>, source: &Expr, mir: &MirExpr, name: &str) -> bool {
    local(reader, source, mir, name, &Ty::int(), &MirType::Int)
}
fn source_int(reader: &SiteReader<'_>, source: &Expr, mir: &MirExpr, n: i64) -> bool {
    text(source.syntax()) == n.to_string()
        && reader.checked(source, &Ty::int())
        && int_literal(mir, n)
}
fn exact_fn_value(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    target: &FunctionSite<'_>,
    name: &str,
    imported: bool,
) -> ReadResult<()> {
    require!(
        is_name(source, name)
            && reader.checked(source, &target.entry.signature)
            && has_reference(reader, source, name, imported)
            && mir.var_name() == Some(target.entry.symbol.as_str())
            && mir.ty() == &predicate_abi(),
        "wrong named predicate identity"
    );
    Ok(())
}
fn direct<'a>(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &'a MirExpr,
    target: &FunctionSite<'_>,
    name: &str,
    imported: bool,
    result: &Ty,
) -> ReadResult<(Vec<Expr>, &'a [MirExpr])> {
    let Expr::CallExpr(call) = source else {
        return Err("wrong source direct scan call");
    };
    let callee = call.callee().ok_or("missing direct scan callee")?;
    let MirExpr::Call { func, args, ty, .. } = mir else {
        return Err("wrong direct scan MIR");
    };
    let abi = MirType::FnPtr(
        target.mir.params.iter().map(|(_, ty)| ty.clone()).collect(),
        Box::new(target.mir.return_type.clone()),
    );
    require!(
        is_name(&callee, name)
            && reader.checked(&callee, &target.entry.signature)
            && has_reference(reader, &callee, name, imported)
            && func.var_name() == Some(target.entry.symbol.as_str())
            && func.ty() == &abi
            && reader.lowered(source, mir, result)
            && ty == &target.mir.return_type,
        "wrong checked direct scan identity/span/ABI"
    );
    let sources = call.args();
    require!(
        sources.len() == args.len() && args.len() == target.mir.params.len(),
        "wrong scan call arity"
    );
    Ok((sources, args))
}
fn range_predicate(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    lo: i64,
    hi: i64,
) -> ReadResult<()> {
    // The parser keeps grouping as TupleExpr. Type checking and MIR
    // lowering select the sole element; the lowered operation retains the
    // inner span. Do not normalize type equality or accept the outer span.
    let elements;
    let source = if let Expr::TupleExpr(group) = source {
        elements = group.elements().collect::<Vec<_>>();
        let [inner] = elements.as_slice() else {
            return Err("wrong grouped predicate arity");
        };
        require!(
            reader.checked(source, &Ty::bool()) && reader.checked(inner, &Ty::bool()),
            "wrong checked grouped predicate type"
        );
        inner
    } else {
        source
    };
    let (left, right, ml, mr) = reader.binary(source, mir, BinOp::And, SyntaxKind::AMP_AMP)?;
    let (a, b, ma, mb) = reader.binary(&left, ml, BinOp::GtEq, SyntaxKind::GT_EQ)?;
    require!(
        int_var(reader, &a, ma, "c") && source_int(reader, &b, mb, lo),
        "wrong checked predicate lower bound"
    );
    let (a, b, ma, mb) = reader.binary(&right, mr, BinOp::LtEq, SyntaxKind::LT_EQ)?;
    require!(
        int_var(reader, &a, ma, "c") && source_int(reader, &b, mb, hi),
        "wrong checked predicate upper bound"
    );
    Ok(())
}
fn predicates(digit: &FunctionSite<'_>, hex: &FunctionSite<'_>) -> ReadResult<()> {
    for site in [digit, hex] {
        require!(
            site.entry.signature == predicate_ty()
                && site.mir.params == [("c".to_owned(), MirType::Int)]
                && site.mir.return_type == MirType::Bool
                && site.source.visibility().is_some(),
            "wrong predicate signature"
        );
    }
    let source = single(&digit.source.body().ok_or("missing digit body")?)?;
    range_predicate(&digit.reader, &source, &digit.mir.body, 48, 57)?;
    let source = single(&hex.source.body().ok_or("missing hex predicate body")?)?;
    let (first, lower, mfirst, mlower) =
        hex.reader
            .binary(&source, &hex.mir.body, BinOp::Or, SyntaxKind::PIPE_PIPE)?;
    let (digits, upper, mdigits, mupper) =
        hex.reader
            .binary(&first, mfirst, BinOp::Or, SyntaxKind::PIPE_PIPE)?;
    let (src, args) = direct(
        &hex.reader,
        &digits,
        mdigits,
        digit,
        "digit",
        false,
        &Ty::bool(),
    )?;
    require!(
        int_var(&hex.reader, &src[0], &args[0], "c"),
        "wrong digit predicate input"
    );
    range_predicate(&hex.reader, &upper, mupper, 65, 70)?;
    range_predicate(&hex.reader, &lower, mlower, 97, 102)?;
    Ok(())
}
fn increment(
    reader: &SiteReader<'_>,
    source: &Expr,
    mir: &MirExpr,
    name: &str,
    amount: i64,
) -> ReadResult<()> {
    let Expr::BinaryExpr(add) = source else {
        return Err("wrong recursive source increment");
    };
    let MirExpr::BinOp {
        op: BinOp::Add,
        lhs,
        rhs,
        ty: MirType::Int,
        ..
    } = mir
    else {
        return Err("wrong recursive MIR increment");
    };
    require!(
        add.op().is_some_and(|t| t.kind() == SyntaxKind::PLUS)
            && reader.lowered(source, mir, &Ty::int())
            && add.lhs().is_some_and(|e| int_var(reader, &e, lhs, name))
            && add
                .rhs()
                .is_some_and(|e| source_int(reader, &e, rhs, amount)),
        "wrong signed recursive offset"
    );
    Ok(())
}
fn source_record(reader: &SiteReader<'_>, source: &Expr, mir: &MirExpr) -> bool {
    is_name(source, "src")
        && reader
            .ty
            .types
            .get(&source.syntax().text_range())
            .is_some_and(|t| t.con_name() == Some("ScanInput"))
        && mir.var_name() == Some("src")
        && mir.ty() == &MirType::Struct("ScanInput".into())
}

fn scan_body(site: &FunctionSite<'_>) -> ReadResult<()> {
    let reader = &site.reader;
    let Ty::Fun(params, result) = &site.entry.signature else {
        return Err("wrong scan signature");
    };
    require!(
        params.len() == 4
            && params[0].con_name() == Some("ScanInput")
            && params[1..] == [Ty::int(), Ty::int(), predicate_ty()]
            && **result == Ty::int()
            && site.mir.params
                == [
                    ("src".to_owned(), MirType::Struct("ScanInput".into())),
                    ("at".to_owned(), MirType::Int),
                    ("limit".to_owned(), MirType::Int),
                    ("accepts".to_owned(), predicate_abi())
                ]
            && site.mir.return_type == MirType::Int
            && site.source.visibility().is_some(),
        "wrong scan signature/closure ABI"
    );
    let source = single(&site.source.body().ok_or("missing scan source body")?)?;
    let Expr::IfExpr(branch) = &source else {
        return Err("wrong scan source conditional");
    };
    let MirExpr::If {
        cond,
        then_body,
        else_body,
        ty: MirType::Int,
        ..
    } = &site.mir.body
    else {
        return Err("wrong scan MIR conditional");
    };
    require!(
        reader.lowered(&source, &site.mir.body, &Ty::int()),
        "wrong scan conditional span"
    );
    let condition = branch.condition().ok_or("missing scan guard")?;
    let (left, right, ml, mr) =
        reader.binary(&condition, cond, BinOp::Or, SyntaxKind::PIPE_PIPE)?;
    let (at, limit, ma, mlim) = reader.binary(&left, ml, BinOp::GtEq, SyntaxKind::GT_EQ)?;
    require!(
        int_var(reader, &at, ma, "at") && int_var(reader, &limit, mlim, "limit"),
        "wrong scan limit guard"
    );
    let Expr::UnaryExpr(unary) = &right else {
        return Err("wrong scan predicate negation");
    };
    let MirExpr::UnaryOp {
        op: UnaryOp::Not,
        operand,
        ty: MirType::Bool,
        ..
    } = mr
    else {
        return Err("wrong scan predicate negation");
    };
    require!(
        unary.op().is_some_and(|t| t.kind() == SyntaxKind::BANG)
            && reader.lowered(&right, mr, &Ty::bool()),
        "wrong checked scan predicate negation"
    );
    let acc = unary.operand().ok_or("missing scan predicate call")?;
    let Expr::CallExpr(call) = &acc else {
        return Err("wrong predicate source call");
    };
    let callee = call.callee().ok_or("missing accepts binding")?;
    let MirExpr::ClosureCall {
        closure,
        args,
        ty: MirType::Bool,
        ..
    } = operand.as_ref()
    else {
        return Err("wrong selected closure call");
    };
    require!(
        local(
            reader,
            &callee,
            closure,
            "accepts",
            &predicate_ty(),
            &predicate_abi()
        ) && !reader
            .ty
            .function_references
            .contains_key(&callee.syntax().text_range())
            && reader.lowered(&acc, operand, &Ty::bool())
            && args.len() == 1
            && call.args().len() == 1,
        "wrong selected accepts identity/ABI"
    );
    reader.operation(&call.args()[0], &args[0], true)?;
    let yes = single(&branch.then_branch().ok_or("missing selected stop")?)?;
    require!(
        int_var(reader, &yes, then_body, "at"),
        "wrong selected scan stop"
    );
    let no = single(
        &branch
            .else_branch()
            .and_then(|b| b.block())
            .ok_or("missing scan recursion")?,
    )?;
    let Expr::CallExpr(call) = &no else {
        return Err("wrong source recursive scan call");
    };
    let callee = call.callee().ok_or("missing recursive scan callee")?;
    // After TCE the target is implicit in the authenticated containing
    // function, and ty() is Never; the stored result type is still Int.
    let MirExpr::TailCall { args, ty, .. } = else_body.as_ref() else {
        return Err("wrong recursive scan MIR");
    };
    require!(
        site.entry.source_name == "scan_while"
            && site.mir.name == site.entry.symbol
            && is_name(&callee, "scan_while")
            && reader.checked(&callee, &site.entry.signature)
            && has_reference(reader, &callee, "scan_while", false)
            && site.mir.has_tail_calls,
        "wrong checked recursive scan identity/flag"
    );
    require!(
        reader.lowered(&no, else_body, &Ty::int())
            && ty == &MirType::Int
            && ty == &site.mir.return_type,
        "wrong checked recursive scan span/result"
    );
    let src = call.args();
    require!(
        src.len() == 4 && args.len() == 4 && args.len() == site.mir.params.len(),
        "wrong recursive scan arity"
    );
    require!(
        source_record(reader, &src[0], &args[0])
            && int_var(reader, &src[2], &args[2], "limit")
            && local(
                reader,
                &src[3],
                &args[3],
                "accepts",
                &predicate_ty(),
                &predicate_abi()
            ),
        "wrong recursive scan lineage"
    );
    increment(reader, &src[1], &args[1], "at", 1)?;
    Ok(())
}

fn import_owner(fixture: &Fixture, from: ModuleId, name: &str, to: ModuleId) -> bool {
    let imports = fixture.project.module_parses[from.0 as usize]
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
    imports == [fixture.project.graph.get(to).name.clone()]
        && fixture.project.graph.get(from).dependencies.contains(&to)
}

struct ScanSite {
    identity: [u8; 32],
    owner: ModuleId,
    module_index: usize,
    symbol: String,
}
fn bind_scan(fixture: &Fixture) -> ReadResult<ScanSite> {
    let context = fixture.law.context.as_ref().ok_or("missing scan context")?;
    let owner = context
        .nominal_owners
        .get("ScanInput")
        .ok_or("missing checked scan owner")?
        .id;
    require!(
        fixture.project.graph.resolve("ParserRuntime.Cursor") == Some(owner),
        "wrong checked scan owner"
    );
    let byte = authentic_scope(fixture).bind(owner, "ScanInput", "byte", "bytes")?;
    require!(
        byte.guard == Guard::StoredSize
            && exact_source(
                &fixture.project.module_sources[owner.0 as usize],
                CURSOR_HASH
            ),
        "stale checked Cursor source"
    );
    require!(
        fixture.law.premise.is_none() && fixture.law.proof.is_none(),
        "unexpected actual checked law premise"
    );
    let root_owner = fixture.law.module_id;
    let scan = function_site(fixture, owner, "scan_while")?;
    scan_body(&scan)?;
    let digit = function_site(fixture, owner, "digit")?;
    let hex = function_site(fixture, owner, "hex_digit")?;
    predicates(&digit, &hex)?;
    let root_name = fixture.law.entry.target.function.as_str();
    let (target, predicate_name, starts) = match root_name {
        "hex_end" => {
            require!(
                root_owner != owner
                    && fixture.project.graph.get(root_owner).name == "ParserRuntime.Scan"
                    && exact_source(
                        &fixture.project.module_sources[root_owner.0 as usize],
                        SCAN_HASH
                    )
                    && import_owner(fixture, root_owner, "scan_while", owner)
                    && import_owner(fixture, root_owner, "hex_digit", owner),
                "wrong imported scan/predicate owner"
            );
            (&hex, "hex_digit", &["start"][..])
        }
        "number_end" => {
            require!(root_owner == owner, "wrong same-module number scan owner");
            (&digit, "digit", &["start", "digits+2", "exp_start"][..])
        }
        _ => return Err("wrong authentic scan root"),
    };
    let root = function_site(fixture, root_owner, root_name)?;
    require!(
        root.entry.symbol == fixture.law.symbol
            && root.entry.signature == fixture.law.signature
            && u32::from(root.entry.declaration.start()) == fixture.law.entry.declaration.start
            && u32::from(root.entry.declaration.end()) == fixture.law.entry.declaration.end,
        "wrong scan target declaration"
    );
    let calls=root.source.syntax().descendants().filter_map(Expr::cast).filter(|e|
        matches!(e,Expr::CallExpr(call) if call.callee().is_some_and(|c|is_name(&c,"scan_while")))).collect::<Vec<_>>();
    require!(
        calls.len() == starts.len(),
        "wrong authentic scan call count"
    );
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-exact-scan-while-v1\0");
    hash.update(byte.identity);
    hash.update(fixture.project.module_sources[owner.0 as usize].as_bytes());
    hash.update(fixture.project.module_sources[root_owner.0 as usize].as_bytes());
    hash.update(fixture.law.entry.requirement_digest.as_bytes());
    for (source, start) in calls.iter().zip(starts.iter()) {
        let span = source_span(root_owner, source.syntax());
        let found = root
            .mir
            .body
            .descendants()
            .into_iter()
            .filter(|e| e.source_span() == Some(span) && matches!(e, MirExpr::Call { .. }))
            .collect::<Vec<_>>();
        let [mir] = found.as_slice() else {
            return Err("missing exact scan call span");
        };
        let (src, args) = direct(
            &root.reader,
            source,
            mir,
            &scan,
            "scan_while",
            root_owner != owner,
            &Ty::int(),
        )?;
        require!(
            source_record(&root.reader, &src[0], &args[0])
                && int_var(&root.reader, &src[2], &args[2], "limit"),
            "wrong scan call list/limit"
        );
        if *start == "digits+2" {
            increment(&root.reader, &src[1], &args[1], "digits", 2)?
        } else {
            require!(
                int_var(&root.reader, &src[1], &args[1], start),
                "wrong scan actual start"
            );
        }
        exact_fn_value(
            &root.reader,
            &src[3],
            &args[3],
            target,
            predicate_name,
            root_owner != owner,
        )?;
        hash.update(span.span.start.to_le_bytes());
        hash.update(span.span.end.to_le_bytes());
        let span = source_span(root_owner, src[3].syntax());
        hash.update(span.span.start.to_le_bytes());
        hash.update(span.span.end.to_le_bytes());
    }
    for site in [&scan, &digit, &hex] {
        require!(site.owner == owner, "wrong predicate or recursive owner");
        hash.update(site.entry.symbol.as_bytes());
        hash.update(u32::from(site.entry.declaration.start()).to_le_bytes());
        hash.update(u32::from(site.entry.declaration.end()).to_le_bytes());
    }
    hash.update(native_source_identity(&byte));
    for (source, expected) in [
        (
            include_str!("../../mesh-parser/src/parser/expressions.rs"),
            "696480f0c69a5a677d59bcf53c7214f2e8a1ac9d579e341dfa77319021fc7083",
        ),
        (
            include_str!("../../mesh-parser/src/ast/expr.rs"),
            "e17f0e6d15e9e637b684cc0ea5a25f342100d9eea82d6a17bb1f4a8e9c0cc583",
        ),
        (
            include_str!("../../mesh-codegen/src/mir/mod.rs"),
            "8cc95336373672a85be6fb2541f267759b93ee0d7d324ea7d70b45ac12a995c5",
        ),
        (
            include_str!("../../mesh-typeck/src/env.rs"),
            "a0f4aaff57ac073161ab2ef54c951b3bfeb9bcb62656bb6f8c2312a45fcd82b8",
        ),
        (
            include_str!("../../mesh-typeck/src/infer.rs"),
            "b6ff489d20b855596efb0bbbba10733d4c41d2b4cc14c11402cfc20482e9cdfd",
        ),
        (
            include_str!("../../mesh-rt/src/bytes.rs"),
            "e7a327cc08374a26b6992cbf8ab9ea84812c276984dbcd511fc953c0cbdfbbe7",
        ),
        (
            include_str!("../../mesh-rt/src/string.rs"),
            "509b6489f4ce98e2c6f37889bf950b809a00a6e36e2f5e3bc012bae6ba4f04e3",
        ),
    ] {
        require!(
            exact_source(source, expected),
            "stale scan owning implementation"
        );
        hash.update(Sha256::digest(source.as_bytes()));
    }
    Ok(ScanSite {
        identity: hash.finalize().into(),
        owner,
        module_index: module_index(fixture, owner),
        symbol: scan.entry.symbol.clone(),
    })
}

// Legitimate native slot observations, with an independently written host
// control for the two exact checked pure predicates. Not execution of Mesh
// scan_while, and not a model of native stack or closure allocation.
fn native_stop(raw: *mut u8, at: i64, limit: i64, predicate: Predicate) -> i64 {
    use mesh_rt::{mesh_list_get, mesh_list_length};
    assert!(0 <= at && at <= limit && limit <= mesh_list_length(raw));
    let mut index = at;
    while index < limit {
        let value = mesh_list_get(raw, index) as i64;
        let digit = (48..=57).contains(&value);
        let accepts = match predicate {
            Predicate::Digit => digit,
            Predicate::HexDigit => {
                digit || (65..=70).contains(&value) || (97..=102).contains(&value)
            }
        };
        if !accepts {
            break;
        }
        index = index.checked_add(1).unwrap();
    }
    index
}

struct ScanBinding {
    digest: [u8; 32],
    requirements: Vec<DependentRequirement>,
    declarations: Vec<Declaration>,
    wrong_models: Vec<Vec<Declaration>>,
}
fn regenerate_scan() -> ScanBinding {
    let hex = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let number = parser_fixture("laws-pending/number_end.law", NUMBER);
    assert_scan_input(&hex);
    assert_scan_input(&number);
    let mut hash = Sha256::new();
    hash.update(bind_scan(&hex).unwrap().identity);
    hash.update(bind_scan(&number).unwrap().identity);
    let positive = SourceFixture::new();
    let logical = positive
        .scope()
        .bind(positive.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    hash.update(logical.identity);
    let digest: [u8; 32] = hash.finalize().into();
    let owner = |label: &[u8]| {
        let mut h = Sha256::new();
        h.update(digest);
        h.update(label);
        let owner: [u8; 32] = h.finalize().into();
        owner
    };
    let model = Refinement::new(&logical);
    let list = model.universal();
    let mut declarations = model.declarations;
    declarations.extend(list.declarations(model.operation, -1).unwrap());
    let scan = HeldScan {
        list,
        owner: owner(b"scan"),
    };
    declarations.extend(scan.declarations());
    let requirements=[
        ("prefix",6,scan.prefix_theorem(),"forall exact witnessed interval and named predicate. longest accepted prefix until limit or first false"),
        ("defined",6,scan.defined_theorem(),"forall exact witnessed interval and named predicate. bounded recursion is defined"),
        ("fuel",5,scan.fuel_theorem(),"forall witnessed window. fuel length equals limit-at"),
        ("selected_lookup",6,scan.selected_lookup_theorem(),"forall witnessed window with representable list. only selected lookup needs index in bounds"),
    ].into_iter().map(|(name,arity,theorem,statement)|DependentRequirement{theorem,requirement:Requirement{
        package:"held-bind-scan".into(),module:"ParserRuntime.Cursor".into(),function:name.into(),arity,signature:statement.into(),access:"theorem".into(),
        requirement_digest:format!("{:x}",Sha256::digest(statement.as_bytes()))}
    }).collect::<Vec<_>>();
    // Real Bytes -> List projection from legitimate UTF8 construction. No
    // ScanInput record is fabricated, and no equality involving raw or size
    // is a premise about arbitrary public records.
    mesh_rt::mesh_rt_init();
    let text = "c09Afg1b";
    let values = text.bytes().map(i64::from).collect::<Vec<_>>();
    let raw = mesh_rt::bytes::mesh_bytes_from_utf8(mesh_rt::mesh_string_new(
        text.as_ptr(),
        text.len() as u64,
    ));
    let native_root = mesh_rt::bytes::mesh_bytes_to_list(raw);
    let native_view = mesh_rt::mesh_list_drop(native_root, 1);
    let view = LogicalWindow::owned(&values).unwrap().drop(1);
    let empty = mesh_rt::mesh_list_drop(native_view, i64::MAX);
    let signed = [i64::MIN, 48];
    let words = signed.map(|v| v as u64);
    let native_signed = mesh_rt::mesh_list_from_array(words.as_ptr(), 2);
    let cases = [
        (native_view, view, 0, 6, Predicate::HexDigit, 4),
        (native_view, view, 0, 6, Predicate::Digit, 2),
        (native_view, view, 2, 4, Predicate::HexDigit, 4),
        (native_view, view, 4, 6, Predicate::HexDigit, 4),
        (native_view, view, 7, 7, Predicate::HexDigit, 7),
        (empty, view.drop(i64::MAX), 0, 0, Predicate::Digit, 0),
        (
            native_signed,
            LogicalWindow::owned(&signed).unwrap(),
            0,
            2,
            Predicate::HexDigit,
            0,
        ),
    ];
    let mut wrong = None;
    for (n, (native, w, at, limit, p, expected)) in cases.into_iter().enumerate() {
        assert_eq!(mesh_rt::mesh_list_length(native), w.length());
        for (j, &word) in w.values().iter().enumerate() {
            assert_eq!(mesh_rt::mesh_list_get(native, j as i64) as i64, word)
        }
        // Reify the whole bounded interval as an auxiliary witness, separate
        // from the selected scan trace, which stops before the rejected tail.
        let fuel = (at..limit)
            .map(|j| mesh_rt::mesh_list_get(native, j) as i64)
            .collect::<Vec<_>>();
        let stop = native_stop(native, at, limit, p);
        assert_eq!(stop, expected);
        let instance = owner(format!("instance-{n}").as_bytes());
        let start = declarations.len();
        declarations.extend(
            scan.observation_declarations(instance, w, at, limit, p, &fuel, stop)
                .unwrap(),
        );
        if n == 0 {
            let other = (0..6)
                .map(|j| mesh_rt::mesh_list_get(native_root, j) as i64)
                .collect::<Vec<_>>();
            let other_stop = native_stop(native, at, limit, Predicate::Digit);
            wrong = Some((
                start..declarations.len(),
                [
                    scan.observation_declarations(instance, w, at, limit, p, &other, stop)
                        .unwrap(),
                    scan.observation_declarations(instance, w, at, limit, p, &fuel, other_stop)
                        .unwrap(),
                    scan.observation_declarations(
                        instance,
                        w,
                        at,
                        limit,
                        Predicate::Digit,
                        &fuel,
                        stop,
                    )
                    .unwrap(),
                ],
            ));
        }
    }
    for (at, limit, fuel) in [
        (-1, 1, &[][..]),
        (0, 8, &[][..]),
        (4, 3, &[][..]),
        (0, 6, &[48][..]),
    ] {
        assert!(scan
            .observation_declarations(
                owner(b"bad-bounds"),
                view,
                at,
                limit,
                Predicate::Digit,
                fuel,
                0
            )
            .is_err());
    }
    let (range, alternatives) = wrong.unwrap();
    let wrong_models = alternatives
        .into_iter()
        .map(|other| {
            let mut wrong = declarations.clone();
            assert_eq!(range.len(), other.len());
            wrong.splice(range.clone(), other);
            wrong
        })
        .collect();
    ScanBinding {
        digest,
        requirements,
        declarations,
        wrong_models,
    }
}

#[test]
fn authentic_scan_while_exact_predicate_window_refines_and_replays() {
    let first = regenerate_scan();
    check_model(&first.declarations);
    let artifact =
        DependentArtifact::new_bound(first.requirements, first.declarations, first.digest).unwrap();
    let recovered = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let rebound = regenerate_scan();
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

#[test]
fn authentic_scan_while_rejects_wrong_predicate_guard_recursion_and_owner() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let site = bind_scan(&fixture).unwrap();
    let original = fixture.modules[site.module_index].clone();
    for kind in 0..3 {
        let body = &mut fixture.modules[site.module_index]
            .functions
            .iter_mut()
            .find(|f| f.name == site.symbol)
            .unwrap()
            .body;
        let MirExpr::If {
            cond, else_body, ..
        } = body
        else {
            panic!("scan conditional")
        };
        if kind == 0 {
            let MirExpr::BinOp { op, .. } = cond.as_mut() else {
                panic!("OR guard")
            };
            *op = BinOp::And;
        } else {
            let MirExpr::TailCall { args, .. } = else_body.as_mut() else {
                panic!("recursive tail call")
            };
            if kind == 1 {
                let MirExpr::BinOp { rhs, .. } = &mut args[1] else {
                    panic!("increment")
                };
                **rhs = MirExpr::IntLit(2, MirType::Int)
            } else {
                args[3] = MirExpr::Var("other".into(), predicate_abi())
            }
        }
        let expected = [
            "wrong checked guard operator/span",
            "wrong signed recursive offset",
            "wrong recursive scan lineage",
        ][kind];
        assert_eq!(bind_scan(&fixture).err(), Some(expected));
        fixture.modules[site.module_index] = original.clone();
    }
    let hex = function_site(&fixture, site.owner, "hex_digit")
        .unwrap()
        .entry
        .symbol
        .clone();
    let predicate = fixture.modules[site.module_index]
        .functions
        .iter_mut()
        .find(|f| f.name == hex)
        .unwrap();
    fn alter_bound(expr: &mut MirExpr) -> bool {
        if let MirExpr::IntLit(value, MirType::Int) = expr {
            if *value == 70 {
                *value = 71;
                return true;
            }
        }
        expr.children_mut().into_iter().any(alter_bound)
    }
    assert!(alter_bound(&mut predicate.body));
    assert_eq!(
        bind_scan(&fixture).err(),
        Some("wrong checked predicate upper bound")
    );
    fixture.modules[site.module_index] = original;
    let root_index = module_index(&fixture, fixture.law.module_id);
    let original = fixture.modules[root_index].clone();
    let digit = function_site(&fixture, site.owner, "digit")
        .unwrap()
        .entry
        .symbol
        .clone();
    let root_symbol = fixture.law.symbol.clone();
    let function = fixture.modules[root_index]
        .functions
        .iter_mut()
        .find(|f| f.name == root_symbol)
        .unwrap();
    fn substitute(expr: &mut MirExpr, symbol: &str, digit: &str) -> bool {
        if let MirExpr::Call { func, args, .. } = expr {
            if func.var_name() == Some(symbol) {
                args[3] = MirExpr::Var(digit.into(), predicate_abi());
                return true;
            }
        }
        expr.children_mut()
            .into_iter()
            .any(|child| substitute(child, symbol, digit))
    }
    assert!(substitute(&mut function.body, &site.symbol, &digit));
    assert_eq!(
        bind_scan(&fixture).err(),
        Some("wrong named predicate identity")
    );
    fixture.modules[root_index] = original;
    let wrong_owner = fixture.law.module_id;
    let context = fixture.law.context.as_mut().unwrap();
    let old = context.nominal_owners["ScanInput"].id;
    context.nominal_owners.get_mut("ScanInput").unwrap().id = wrong_owner;
    assert_eq!(bind_scan(&fixture).err(), Some("wrong checked scan owner"));
    fixture
        .law
        .context
        .as_mut()
        .unwrap()
        .nominal_owners
        .get_mut("ScanInput")
        .unwrap()
        .id = old;
    assert!(bind_scan(&fixture).is_ok());
    let original_source = fixture.project.module_sources[site.owner.0 as usize].clone();
    fixture.project.module_sources[site.owner.0 as usize].push_str("\n");
    assert!(bind_scan(&fixture).is_err());
    fixture.project.module_sources[site.owner.0 as usize] = original_source;
    assert!(bind_scan(&fixture).is_ok());
}

#[test]
fn authentic_scan_while_requires_exact_self_tail_call() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let owner = fixture
        .project
        .graph
        .resolve("ParserRuntime.Cursor")
        .unwrap();
    let index = module_index(&fixture, owner);
    let check = |fixture: &Fixture| {
        let site = function_site(fixture, owner, "scan_while")?;
        scan_body(&site)
    };
    // Stop at the recursive edge: this positive control does not depend on
    // the later grouped predicates, root call binding or native observation.
    assert_eq!(check(&fixture), Ok(()));
    let site = function_site(&fixture, owner, "scan_while").unwrap();
    let symbol = site.entry.symbol.clone();
    let source = single(&site.source.body().unwrap()).unwrap();
    let Expr::IfExpr(branch) = source else {
        panic!("scan conditional")
    };
    let source = single(&branch.else_branch().unwrap().block().unwrap()).unwrap();
    let Expr::CallExpr(call) = &source else {
        panic!("recursive source call")
    };
    let callee_range = call.callee().unwrap().syntax().text_range();
    let call_range = source.syntax().text_range();
    let wrong_span = source_span(owner, call.callee().unwrap().syntax());
    let MirExpr::If { else_body, .. } = &site.mir.body else {
        panic!("scan conditional")
    };
    assert!(matches!(else_body.as_ref(), MirExpr::TailCall { .. }));
    assert_eq!(
        direct(
            &site.reader,
            &source,
            else_body,
            &site,
            "scan_while",
            false,
            &Ty::int(),
        )
        .err(),
        Some("wrong direct scan MIR")
    );
    let function_index = fixture.modules[index]
        .functions
        .iter()
        .position(|f| f.name == symbol)
        .unwrap();
    let entry_index = fixture.signatures[index]
        .iter()
        .position(|entry| entry.symbol == symbol)
        .unwrap();
    let original = fixture.modules[index].functions[function_index].clone();
    for (kind, expected) in [
        ("direct", "wrong recursive scan MIR"),
        ("flag", "wrong checked recursive scan identity/flag"),
        ("result", "wrong checked recursive scan span/result"),
        ("span", "wrong checked recursive scan span/result"),
        ("missing span", "wrong checked recursive scan span/result"),
        ("short", "wrong recursive scan arity"),
        ("long", "wrong recursive scan arity"),
        ("src", "wrong recursive scan lineage"),
        ("at", "wrong signed recursive offset"),
        ("limit", "wrong recursive scan lineage"),
        ("accepts", "wrong recursive scan lineage"),
    ] {
        let function = &mut fixture.modules[index].functions[function_index];
        let MirExpr::If { else_body, .. } = &mut function.body else {
            panic!("scan conditional")
        };
        let MirExpr::TailCall {
            source_span,
            args,
            ty,
        } = else_body.as_mut()
        else {
            panic!("recursive tail call")
        };
        match kind {
            "direct" => {
                // A pre-TCE Call with the exact target, arguments, type and
                // span must not pass the post-TCE recursive edge check.
                **else_body = MirExpr::Call {
                    func: Box::new(MirExpr::Var(
                        symbol.clone(),
                        MirType::FnPtr(
                            original.params.iter().map(|(_, ty)| ty.clone()).collect(),
                            Box::new(original.return_type.clone()),
                        ),
                    )),
                    source_span: *source_span,
                    args: args.clone(),
                    ty: ty.clone(),
                };
            }
            "flag" => function.has_tail_calls = false,
            "result" => *ty = MirType::Never,
            "span" => *source_span = Some(wrong_span),
            "missing span" => *source_span = None,
            "short" => {
                args.pop().unwrap();
            }
            "long" => args.push(MirExpr::IntLit(0, MirType::Int)),
            "src" => args[0] = MirExpr::Var("other".into(), MirType::Struct("ScanInput".into())),
            "at" => {
                let MirExpr::BinOp { lhs, .. } = &mut args[1] else {
                    panic!("recursive increment")
                };
                **lhs = MirExpr::Var("limit".into(), MirType::Int);
            }
            "limit" => args[2] = MirExpr::Var("at".into(), MirType::Int),
            "accepts" => args[3] = MirExpr::Var("other".into(), predicate_abi()),
            _ => unreachable!(),
        }
        assert_eq!(check(&fixture), Err(expected), "{kind}");
        fixture.modules[index].functions[function_index] = original.clone();
    }

    let id = owner.0 as usize;
    for wrong in [
        Some(FunctionReference::Imported("scan_while".into())),
        Some(FunctionReference::Defined("digit".into())),
        Some(FunctionReference::LawHelper(symbol)),
        None,
    ] {
        let references = &mut fixture.checked.typeck[id].function_references;
        let old = references.remove(&callee_range).unwrap();
        if let Some(wrong) = wrong {
            references.insert(callee_range, wrong);
        }
        assert_eq!(
            check(&fixture),
            Err("wrong checked recursive scan identity/flag")
        );
        fixture.checked.typeck[id]
            .function_references
            .insert(callee_range, old);
    }
    for (range, expected) in [
        (callee_range, "wrong checked recursive scan identity/flag"),
        (call_range, "wrong checked recursive scan span/result"),
    ] {
        for wrong in [Some(Ty::bool()), None] {
            let types = &mut fixture.checked.typeck[id].types;
            let old = types.remove(&range).unwrap();
            if let Some(wrong) = wrong {
                types.insert(range, wrong);
            }
            assert_eq!(check(&fixture), Err(expected));
            fixture.checked.typeck[id].types.insert(range, old);
        }
    }
    for wrong in [Some(Ty::bool()), None] {
        let types = &mut fixture.signatures[index][entry_index].expression_types;
        let old = types.remove(&call_range).unwrap();
        if let Some(wrong) = wrong {
            types.insert(call_range, wrong);
        }
        assert_eq!(
            check(&fixture),
            Err("wrong checked recursive scan span/result")
        );
        fixture.signatures[index][entry_index]
            .expression_types
            .insert(call_range, old);
    }
    assert_eq!(check(&fixture), Ok(()));
}

#[test]
fn authentic_hex_range_grouping_requires_checked_boolean_and_inner_mir_span() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let scan = bind_scan(&fixture).unwrap();
    let hex = function_site(&fixture, scan.owner, "hex_digit").unwrap();
    let symbol = hex.entry.symbol.clone();
    let tuple = mesh_parser::parse("fn probe() do (true, false) end");
    assert!(tuple.ok());
    let tuple_source = single(&tuple.tree().fn_defs().next().unwrap().body().unwrap()).unwrap();
    assert_eq!(
        range_predicate(&hex.reader, &tuple_source, &hex.mir.body, 65, 70),
        Err("wrong grouped predicate arity")
    );
    let groups = hex
        .source
        .syntax()
        .descendants()
        .filter_map(Expr::cast)
        .filter_map(|expr| {
            let Expr::TupleExpr(group) = expr else {
                return None;
            };
            let elements = group.elements().collect::<Vec<_>>();
            let [inner] = elements.as_slice() else {
                panic!("authentic single-element predicate group")
            };
            let group_range = group.syntax().text_range();
            let inner_range = inner.syntax().text_range();
            let group_span = source_span(scan.owner, group.syntax());
            let inner_span = source_span(scan.owner, inner.syntax());
            assert_ne!(group_range, inner_range);
            assert_eq!(hex.reader.ty.types.get(&group_range), Some(&Ty::bool()));
            assert_eq!(hex.reader.ty.types.get(&inner_range), Some(&Ty::bool()));
            assert_eq!(
                hex.entry.expression_types.get(&inner_range),
                Some(&Ty::bool())
            );
            Some((group_range, inner_range, group_span, inner_span))
        })
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 2);
    let owner = scan.owner.0 as usize;
    let original = fixture.modules[scan.module_index].clone();
    for (outer, inner, outer_span, inner_span) in groups {
        for (range, invalid) in [(outer, Ty::Tuple(vec![Ty::bool()])), (inner, Ty::int())] {
            let old = fixture.checked.typeck[owner]
                .types
                .insert(range, invalid)
                .unwrap();
            assert_eq!(
                bind_scan(&fixture).err(),
                Some("wrong checked grouped predicate type")
            );
            fixture.checked.typeck[owner].types.insert(range, old);
            let old = fixture.checked.typeck[owner].types.remove(&range).unwrap();
            assert_eq!(
                bind_scan(&fixture).err(),
                Some("wrong checked grouped predicate type")
            );
            fixture.checked.typeck[owner].types.insert(range, old);
        }
        let entry = fixture.signatures[scan.module_index]
            .iter_mut()
            .find(|e| e.symbol == symbol)
            .unwrap();
        let old = entry.expression_types.insert(inner, Ty::int()).unwrap();
        assert_eq!(
            bind_scan(&fixture).err(),
            Some("wrong checked guard operator/span")
        );
        fixture.signatures[scan.module_index]
            .iter_mut()
            .find(|e| e.symbol == symbol)
            .unwrap()
            .expression_types
            .insert(inner, old);
        let entry = fixture.signatures[scan.module_index]
            .iter_mut()
            .find(|e| e.symbol == symbol)
            .unwrap();
        let old = entry.expression_types.remove(&inner).unwrap();
        assert_eq!(
            bind_scan(&fixture).err(),
            Some("wrong checked guard operator/span")
        );
        fixture.signatures[scan.module_index]
            .iter_mut()
            .find(|e| e.symbol == symbol)
            .unwrap()
            .expression_types
            .insert(inner, old);
        fn corrupt_span(
            expr: &mut MirExpr,
            inner: MirSourceSpan,
            replacement: Option<MirSourceSpan>,
        ) -> bool {
            if expr.source_span() == Some(inner) {
                let MirExpr::BinOp { source_span, .. } = expr else {
                    panic!("inner grouped range must lower to a binary operation")
                };
                *source_span = replacement;
                return true;
            }
            expr.children_mut()
                .into_iter()
                .any(|child| corrupt_span(child, inner, replacement))
        }
        for replacement in [Some(outer_span), None] {
            let mir = fixture.modules[scan.module_index]
                .functions
                .iter_mut()
                .find(|f| f.name == symbol)
                .unwrap();
            assert!(corrupt_span(&mut mir.body, inner_span, replacement));
            assert_eq!(
                bind_scan(&fixture).err(),
                Some("wrong checked guard operator/span")
            );
            fixture.modules[scan.module_index] = original.clone();
        }
        assert!(bind_scan(&fixture).is_ok());
    }
}

fn regenerate_constructive_window() -> ([u8; 32], Vec<DependentRequirement>, Vec<Declaration>) {
    use mesh_verify_core::held_list_universal::bytes::HeldBytes;

    let hex = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    assert_scan_input(&hex);
    let scan_site = bind_scan(&hex).unwrap();
    let (byte, constructor_identity) =
        super::super::bytes_construction::constructive_window_constructor(&hex).unwrap();
    assert_eq!(byte.owner, scan_site.owner);
    assert_eq!(byte.guard, Guard::StoredSize);
    assert_refused(&hex, Code::LawUnsupported, REASON);

    let positive = SourceFixture::new();
    let logical = positive
        .scope()
        .bind(positive.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-constructive-scan-window-v1\0");
    hash.update(scan_site.identity);
    hash.update(constructor_identity);
    hash.update(logical.identity);
    let digest: [u8; 32] = hash.finalize().into();
    let owner = |label: &[u8]| {
        let mut h = Sha256::new();
        h.update(digest);
        h.update(label);
        h.finalize().into()
    };

    let model = Refinement::new(&logical);
    let stored = Refinement::new(&byte);
    let list = model.universal();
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
    declarations.extend(list.declarations(model.operation, -1).unwrap());
    let bytes = HeldBytes {
        list,
        owner: owner(b"constructor"),
    };
    declarations.extend(bytes.declarations(stored.operation));
    let scan = HeldScan {
        list,
        owner: owner(b"scan"),
    };
    declarations.extend(scan.declarations());
    declarations.extend(scan.constructive_window_declarations(bytes));

    // These targets are held mathematical statements, not the authored
    // hex_end law. The qualified binder checks the called scan and the real
    // constructor; caller-specific selection of the start is still separate.
    let requirements = [
        ("selected_slot", 2, scan.selected_slot_theorem(), "forall lookup outcomes. checked definedness constructs an exact present-value witness"),
        ("window_from_plan", 8, scan.window_from_plan_theorem(), "forall checked arithmetic interval plans, representable lists and exact logical length. exists fuel with exact count and scan window"),
        ("constructor_window", 6, scan.constructor_window_theorem(), "forall convertible Bytes and checked arithmetic interval plans on the raw length. exists exact scan window on the converted List<Int>"),
        ("constructor_hex_prefix", 6, scan.constructor_hex_prefix_theorem(), "forall convertible Bytes and checked arithmetic interval plans on the raw length. exists exact selected window and defined maximal HexDigit prefix"),
    ].into_iter().map(|(name, arity, theorem, statement)| DependentRequirement {
        theorem,
        requirement: Requirement {
            package: "held-bind-constructive-window".into(),
            module: "ParserRuntime.Cursor".into(),
            function: name.into(),
            arity,
            signature: statement.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        },
    }).collect::<Vec<_>>();
    (digest, requirements, declarations)
}

#[test]
fn authentic_constructor_and_scan_constructive_window_rebind() {
    let (digest, requirements, declarations) = regenerate_constructive_window();
    check_model(&declarations);
    let artifact = DependentArtifact::new_bound(requirements, declarations, digest).unwrap();
    let restored = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let (fresh, requirements, declarations) = regenerate_constructive_window();
    assert_eq!(fresh, digest);
    restored
        .check_project_bound(&requirements, &declarations, fresh)
        .unwrap();
    check_model(&declarations);
    check_declarations(&restored.declarations).unwrap();
    let mut stale = fresh;
    stale[0] ^= 1;
    assert!(matches!(
        restored.check_project_bound(&requirements, &declarations, stale),
        Err(DependentReplayError::ProjectSourceModelMismatch)
    ));
}
