// Scoped, test-only source-to-dependent-term refinement. Never admits a law.
use super::*;
use mesh_codegen::mir::UnaryOp;
use mesh_verify_core::dependent::{
    self, Budget, Declaration, Expr as CoreExpr, GlobalId, Limits, Node,
};
use mesh_verify_core::held_list_domain::{HeldListCondition, HeldListDomain};
use mesh_verify_core::held_list_universal::HeldListUniversal;

const SOURCE: &str = include_str!("../tests/fixtures/context/held_list_operation/projection.mpl");
const SOURCE_HASH: &str = "ad3e265cb790a88925a2a8a1a8844b403c8d2f3ce90e4cdf6f24ac3d99333631";

type ReadResult<T> = Result<T, &'static str>;
macro_rules! require {
    ($test:expr, $why:literal) => {
        if !$test {
            return Err($why);
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    LogicalLength,
    StoredSize,
    Eager,
}

#[derive(Debug, PartialEq, Eq)]
struct CheckedSite {
    owner: ModuleId,
    nominal: String,
    field_ordinal: usize,
    declaration: MirSourceSpan,
    get: MirSourceSpan,
    fallback: MirSourceSpan,
    guard_span: Option<MirSourceSpan>,
    guard: Guard,
    identity: [u8; 32],
}

struct Scope<'a> {
    project: &'a ProjectData,
    checked: &'a CheckedProject,
    modules: &'a [MirModule],
    signatures: &'a [Vec<LoweredSignature>],
}

fn source_span(id: ModuleId, expr: &SyntaxNode) -> MirSourceSpan {
    let range = expr.text_range();
    MirSourceSpan {
        file: MirSourceId(id.0 as usize),
        span: Span::new(range.start().into(), range.end().into()),
    }
}

fn text(node: &SyntaxNode) -> String {
    node.text().to_string().split_whitespace().collect()
}
fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::NameRef(n) if n.text().as_deref() == Some(name))
}
fn source_field(expr: &Expr, field: &str) -> bool {
    matches!(expr, Expr::FieldAccess(f) if f.base().is_some_and(|e| is_name(&e,"src")) && f.field().is_some_and(|n| n.text()==field))
}
fn native_field(expr: &MirExpr, nominal: &str, field_name: &str, storage: &MirType) -> bool {
    matches!(expr, MirExpr::FieldAccess { object, field, ty, .. }
        if field == field_name && ty == storage && object.var_name() == Some("src") && object.ty() == &MirType::Struct(nominal.into()))
}
fn index(expr: &MirExpr) -> bool {
    expr.var_name() == Some("at") && expr.ty() == &MirType::Int
}
fn int_literal(expr: &MirExpr, value: i64) -> bool {
    matches!(expr, MirExpr::IntLit(n,MirType::Int) if *n==value)
}
fn minus_one(expr: &MirExpr) -> bool {
    matches!(expr, MirExpr::UnaryOp { op: UnaryOp::Neg, operand, ty: MirType::Int, .. } if int_literal(operand,1))
}

struct SiteReader<'a> {
    id: ModuleId,
    nominal: &'a str,
    field: &'a str,
    ty: &'a mesh_typeck::TypeckResult,
    entry: &'a LoweredSignature,
}
impl SiteReader<'_> {
    fn checked(&self, expr: &Expr, ty: &Ty) -> bool {
        self.ty.types.get(&expr.syntax().text_range()) == Some(ty)
    }
    fn lowered(&self, expr: &Expr, mir: &MirExpr, ty: &Ty) -> bool {
        self.checked(expr, ty)
            && self.entry.expression_types.get(&expr.syntax().text_range()) == Some(ty)
            && mir.source_span() == Some(source_span(self.id, expr.syntax()))
    }
    fn projection(
        &self,
        src: &Expr,
        mir: &MirExpr,
        field: &str,
        ty: &Ty,
        storage: &MirType,
    ) -> bool {
        source_field(src, field)
            && self.lowered(src, mir, ty)
            && native_field(mir, self.nominal, field, storage)
            && matches!(src, Expr::FieldAccess(f) if f.base().is_some_and(|r| self.ty.types.get(&r.syntax().text_range()).is_some_and(|t| t.con_name()==Some(self.nominal))))
    }
    fn index(&self, source: &Expr, mir: &MirExpr) -> bool {
        is_name(source, "at") && self.checked(source, &Ty::int()) && index(mir)
    }
    fn operation(&self, source: &Expr, mir: &MirExpr, get: bool) -> ReadResult<()> {
        let Expr::CallExpr(call) = source else {
            return Err("not a source call");
        };
        let Some(Expr::FieldAccess(callee)) = call.callee() else {
            return Err("not a qualified builtin");
        };
        let member = if get { "get" } else { "length" };
        require!(
            callee.base().is_some_and(|base| is_name(&base, "List"))
                && callee.field().is_some_and(|n| n.text() == member),
            "wrong source builtin"
        );
        require!(
            !self
                .ty
                .function_references
                .contains_key(&callee.syntax().text_range()),
            "not the unshadowed builtin"
        );
        let list_ty = Ty::list(Ty::int());
        let params = if get {
            vec![list_ty.clone(), Ty::int()]
        } else {
            vec![list_ty.clone()]
        };
        require!(
            self.ty.types.get(&callee.syntax().text_range()) == Some(&Ty::fun(params, Ty::int())),
            "wrong checked builtin signature"
        );
        require!(
            self.lowered(source, mir, &Ty::int()),
            "stale checked operation span/type"
        );
        let MirExpr::Call {
            func,
            args,
            ty: MirType::Int,
            ..
        } = mir
        else {
            return Err("not a direct MIR operation");
        };
        let (symbol, abi) = if get {
            (
                "mesh_list_get",
                MirType::FnPtr(vec![MirType::Ptr, MirType::Int], Box::new(MirType::Ptr)),
            )
        } else {
            (
                "mesh_list_length",
                MirType::FnPtr(vec![MirType::Ptr], Box::new(MirType::Int)),
            )
        };
        require!(
            func.var_name() == Some(symbol) && func.ty() == &abi,
            "wrong native builtin identity/ABI"
        );
        let src_args = call.args();
        require!(
            src_args.len() == (if get { 2 } else { 1 }) && src_args.len() == args.len(),
            "wrong operation arity"
        );
        require!(
            self.projection(&src_args[0], &args[0], self.field, &list_ty, &MirType::Ptr),
            "wrong checked list projection"
        );
        if get {
            require!(
                self.index(&src_args[1], &args[1]),
                "wrong signed index binding"
            );
        }
        Ok(())
    }
    fn binary<'a>(
        &self,
        source: &Expr,
        mir: &'a MirExpr,
        op: BinOp,
        syntax: SyntaxKind,
    ) -> ReadResult<(Expr, Expr, &'a MirExpr, &'a MirExpr)> {
        let Expr::BinaryExpr(bin) = source else {
            return Err("wrong source guard shape");
        };
        let MirExpr::BinOp {
            op: actual,
            lhs,
            rhs,
            ty: MirType::Bool,
            ..
        } = mir
        else {
            return Err("wrong MIR guard shape");
        };
        require!(
            *actual == op
                && bin.op().is_some_and(|o| o.kind() == syntax)
                && self.lowered(source, mir, &Ty::bool()),
            "wrong checked guard operator/span"
        );
        Ok((
            bin.lhs().ok_or("missing left guard")?,
            bin.rhs().ok_or("missing right guard")?,
            lhs,
            rhs,
        ))
    }
    fn guard(&self, source: &Expr, mir: &MirExpr) -> ReadResult<Guard> {
        let (lo, hi, mlo, mhi) = self.binary(source, mir, BinOp::Or, SyntaxKind::PIPE_PIPE)?;
        let (a, z, ma, mz) = self.binary(&lo, mlo, BinOp::Lt, SyntaxKind::LT)?;
        require!(
            self.index(&a, ma)
                && self.checked(&z, &Ty::int())
                && text(z.syntax()) == "0"
                && int_literal(mz, 0),
            "wrong lower index bound"
        );
        let (a, b, ma, mb) = self.binary(&hi, mhi, BinOp::GtEq, SyntaxKind::GT_EQ)?;
        require!(self.index(&a, ma), "wrong upper index binding");
        if source_field(&b, "size") {
            require!(
                self.projection(&b, mb, "size", &Ty::int(), &MirType::Int),
                "wrong stored size projection"
            );
            Ok(Guard::StoredSize)
        } else {
            self.operation(&b, mb, false)?;
            Ok(Guard::LogicalLength)
        }
    }
    fn fallback(&self, src: &Expr, mir: &MirExpr) -> bool {
        text(src.syntax()) == "-1" && self.lowered(src, mir, &Ty::int()) && minus_one(mir)
    }
}

fn single(block: &Block) -> ReadResult<Expr> {
    let nodes = block.syntax().children().collect::<Vec<_>>();
    let [node] = nodes.as_slice() else {
        return Err("not one source expression");
    };
    Expr::cast(node.clone()).ok_or("not one source expression")
}

impl Scope<'_> {
    fn bind(
        &self,
        owner: ModuleId,
        nominal: &str,
        name: &str,
        field: &str,
    ) -> ReadResult<CheckedSite> {
        // Only the defining module's concrete public helpers are in this slice.
        // No inferred cross-module owner from a native name or short spelling.
        let id = owner.0 as usize;
        let parse = self
            .project
            .module_parses
            .get(id)
            .ok_or("missing source owner")?;
        let module = self
            .project
            .graph
            .modules
            .get(id)
            .ok_or("missing graph owner")?;
        require!(
            module.id == owner
                && self.project.graph.resolve(&module.name) == Some(owner)
                && module.dependency_root.is_none()
                && !module.is_entry,
            "wrong graph owner"
        );
        require!(
            parse.syntax().text().to_string() == self.project.module_sources[id],
            "stale project source"
        );
        let registry = &self
            .checked
            .typeck
            .get(id)
            .ok_or("missing checked owner")?
            .type_registry;
        let names = contextual_declared_names(self.project);
        require!(
            names.get(nominal) == Some(&1),
            "not a unique checked nominal"
        );
        require!(
            !["List", "Int", "Bool", "Bytes"]
                .iter()
                .any(|name| names.contains_key(*name)),
            "shadowed builtin type"
        );
        let owners = self
            .project
            .module_parses
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.tree()
                    .items()
                    .filter_map(move |item| match item {
                        Item::StructDef(d)
                            if d.name().and_then(|n| n.text()).as_deref() == Some(nominal) =>
                        {
                            Some((i, d))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let [(decl_owner, def)] = owners.as_slice() else {
            return Err("not a unique checked nominal");
        };
        require!(
            *decl_owner == id && def.visibility().is_some(),
            "wrong declaring owner"
        );
        require!(
            !registry.is_resource_name(nominal) && !registry.plaintext_types.contains(nominal),
            "resource projection unsupported"
        );
        let checked_def = registry
            .struct_defs
            .get(nominal)
            .ok_or("missing checked struct")?;
        let export = self.checked.exports[id]
            .as_ref()
            .and_then(|exports| exports.struct_defs.get(nominal))
            .ok_or("missing checked exported struct")?;
        require!(
            checked_def.fields == export.fields
                && checked_def.generic_params.is_empty()
                && export.generic_params.is_empty()
                && checked_def.schema.is_none()
                && export.schema.is_none(),
            "stale checked owner/type/layout"
        );
        let source_fields = def
            .fields()
            .map(|f| Some((f.name()?.text()?, text(f.type_annotation()?.syntax()))))
            .collect::<Option<Vec<_>>>()
            .ok_or("missing declared field annotation")?;
        let expected_fields = checked_def
            .fields
            .iter()
            .map(|(name, ty)| {
                (
                    name.clone(),
                    format!("::{ty}").split_whitespace().collect::<String>(),
                )
            })
            .collect::<Vec<_>>();
        require!(
            source_fields == expected_fields,
            "stale declaring field order/type"
        );
        let Some(ordinal) = checked_def.fields.iter().position(|(n, _)| n == field) else {
            return Err("missing member");
        };
        require!(
            checked_def.fields[ordinal].1 == Ty::list(Ty::int()),
            "wrong declared list element type"
        );
        let declarations = verify_proof::nominal_declarations(self.project, self.checked);
        let mut session = verify_proof::ModelSession::new(self.modules, &declarations);
        require!(
            matches!(session.checked_type(&checked_def.fields[ordinal].1,registry),Ok(verify_proof::model::ModelType::List(element)) if *element==verify_proof::model::ModelType::Int),
            "not the structural List<Int> model type"
        );
        let index = self
            .project
            .compilation_order
            .iter()
            .position(|m| *m == owner)
            .ok_or("missing MIR owner")?;
        let layout = self.modules[index]
            .structs
            .iter()
            .filter(|d| d.name == nominal)
            .collect::<Vec<_>>();
        let [layout] = layout.as_slice() else {
            return Err("missing/ambiguous defining MIR layout");
        };
        let expected = checked_def
            .fields
            .iter()
            .map(|(n, t)| {
                (
                    n.clone(),
                    mesh_codegen::mir::types::resolve_type(t, registry),
                )
            })
            .collect::<Vec<_>>();
        require!(layout.fields == expected, "stale native layout");
        for m in self.modules {
            for d in &m.structs {
                if d.name == nominal {
                    require!(d.fields == expected, "stale imported MIR layout");
                }
            }
        }
        let typeck = &self.checked.typeck[id];
        require!(typeck.errors.is_empty(), "owner typecheck failed");
        let fns = parse
            .tree()
            .fn_defs()
            .filter(|f| f.name().and_then(|n| n.text()).as_deref() == Some(name))
            .collect::<Vec<_>>();
        let [f] = fns.as_slice() else {
            return Err("not a unique function declaration");
        };
        let range = f.syntax().text_range();
        let entries = self.signatures[index]
            .iter()
            .filter(|e| {
                e.source_name == name
                    && e.source_file == Some(MirSourceId(id))
                    && e.declaration == range
            })
            .collect::<Vec<_>>();
        let [entry] = entries.as_slice() else {
            return Err("missing/ambiguous checked function lowering");
        };
        let Some(Ty::Fun(params, result)) = typeck.types.get(&range) else {
            return Err("missing checked signature");
        };
        require!(
            params.len() == 2
                && params[0].con_name() == Some(nominal)
                && params[1] == Ty::int()
                && **result == Ty::int()
                && typeck.types.get(&range) == Some(&entry.signature),
            "wrong checked parameter/result type"
        );
        let names = f
            .param_list()
            .ok_or("missing parameters")?
            .params()
            .map(|p| p.name().map(|n| n.text().to_string()).unwrap_or_default())
            .collect::<Vec<_>>();
        require!(
            names == ["src", "at"] && f.guard().is_none() && f.visibility().is_some(),
            "unsupported source function shape"
        );
        let exports = self.checked.exports[id]
            .as_ref()
            .and_then(|e| e.functions.get(name))
            .ok_or("missing function export")?;
        require!(
            exports.vars.is_empty() && exports.ty == entry.signature,
            "stale public checked signature"
        );
        let callees = verify_proof::checked_callees(
            self.project,
            self.checked,
            self.modules,
            self.signatures,
        );
        let callee = callees
            .get(entry.symbol.as_str())
            .ok_or("missing checked MIR function")?;
        require!(
            std::ptr::eq(callee.registry, registry) && callee.lowering == Some(*entry),
            "stale lowering owner"
        );
        verify_proof::require_unambiguous_definition(self.modules, callee.function)
            .map_err(|_| "ambiguous actual MIR function")?;
        let mir = callee.function;
        require!(
            mir.params
                == [
                    ("src".to_owned(), MirType::Struct(nominal.into())),
                    ("at".to_owned(), MirType::Int)
                ]
                && mir.return_type == MirType::Int,
            "stale function ABI"
        );
        let symbol = self.modules[index]
            .symbols
            .get(&entry.symbol)
            .ok_or("missing defining source symbol")?;
        require!(
            symbol.source_name == format!("{}.{}", module.name, name)
                && f.name()
                    .is_some_and(|n| symbol.definition == Some(source_span(owner, n.syntax()))),
            "stale MIR source declaration"
        );
        require!(
            !self
                .project
                .graph
                .modules
                .iter()
                .any(|m| m.name.rsplit('.').next() == Some("List"))
                && !typeck.qualified_modules.contains_key("List"),
            "shadowed List module"
        );
        require!(
            !self.modules.iter().any(|m| m
                .functions
                .iter()
                .any(|f| matches!(f.name.as_str(), "mesh_list_get" | "mesh_list_length"))
                || m.native_functions.iter().any(|f| matches!(
                    f.name.as_str(),
                    "mesh_list_get" | "mesh_list_length"
                ) || matches!(
                    f.symbol.as_str(),
                    "mesh_list_get" | "mesh_list_length"
                ))),
            "shadowed runtime operation"
        );
        let reader = SiteReader {
            id: owner,
            nominal,
            field,
            ty: typeck,
            entry,
        };
        let block = f.body().ok_or("missing block")?;
        let parts = block.syntax().children().collect::<Vec<_>>();
        let (guard, get, fallback, guard_span) = match (parts.as_slice(), &mir.body) {
            (
                [node],
                MirExpr::If {
                    cond,
                    then_body,
                    else_body,
                    ty: MirType::Int,
                    ..
                },
            ) => {
                let Some(Expr::IfExpr(branch)) = Expr::cast(node.clone()) else {
                    return Err("wrong source conditional");
                };
                let branch_expr = Expr::IfExpr(branch.clone());
                require!(
                    reader.lowered(&branch_expr, &mir.body, &Ty::int()),
                    "stale conditional span/type"
                );
                let condition = branch.condition().ok_or("missing checked guard")?;
                let guard = reader.guard(&condition, cond)?;
                let yes = single(&branch.then_branch().ok_or("missing then")?)?;
                require!(reader.fallback(&yes, then_body), "wrong selected fallback");
                let no = single(
                    &branch
                        .else_branch()
                        .and_then(|b| b.block())
                        .ok_or("missing else")?,
                )?;
                reader.operation(&no, else_body, true)?;
                (
                    guard,
                    source_span(owner, no.syntax()),
                    source_span(owner, yes.syntax()),
                    Some(source_span(owner, condition.syntax())),
                )
            }
            (
                [binding, tail],
                MirExpr::Let {
                    name,
                    ty: MirType::Int,
                    value,
                    body,
                },
            ) => {
                let binding =
                    LetBinding::cast(binding.clone()).ok_or("wrong eager source binding")?;
                require!(
                    binding.name().and_then(|n| n.text()).as_deref() == Some(name.as_str())
                        && name == "ignored",
                    "wrong eager binding identity"
                );
                let init = binding.initializer().ok_or("missing eager initializer")?;
                reader.operation(&init, value, true)?;
                let tail = Expr::cast(tail.clone()).ok_or("wrong eager source tail")?;
                require!(reader.fallback(&tail, body), "wrong eager fallback");
                (
                    Guard::Eager,
                    source_span(owner, init.syntax()),
                    source_span(owner, tail.syntax()),
                    None,
                )
            }
            _ => return Err("unsupported checked execution shape"),
        };
        // Opaque frontend identity, not a certificate. Derive only after the
        // exact graph, declared and checked field order/types, native layout,
        // parameter names/types and source/MIR operation checks above succeed.
        // The fixed scope versions the checked builtin, ABI and guard rules.
        let declaration = source_span(owner, f.syntax());
        let nominal_declaration = source_span(owner, def.syntax());
        let mut hash = Sha256::new();
        hash.update(b"mesh-held-list-operation-v2\0");
        for part in [
            module.name.as_str(),
            self.project.module_sources[id].as_str(),
            nominal,
            name,
            field,
        ] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        hash.update((ordinal as u64).to_le_bytes());
        hash.update([match guard {
            Guard::LogicalLength => 0,
            Guard::StoredSize => 1,
            Guard::Eager => 2,
        }]);
        for span in [
            Some(nominal_declaration),
            Some(declaration),
            Some(get),
            Some(fallback),
            guard_span,
        ] {
            match span {
                Some(span) => {
                    hash.update([1]);
                    hash.update(span.span.start.to_le_bytes());
                    hash.update(span.span.end.to_le_bytes());
                }
                None => hash.update([0]),
            }
        }
        Ok(CheckedSite {
            owner,
            nominal: nominal.into(),
            field_ordinal: ordinal,
            declaration,
            get,
            fallback,
            guard_span,
            guard,
            identity: hash.finalize().into(),
        })
    }
}

// The source site is lowered only to a function over its *projected logical
// list*, signed index and independent stored size. No ScanInput constructor,
// raw Bytes, native pointer or physical view backing enters this model.
fn core(node: Node) -> CoreExpr {
    CoreExpr::new(node).unwrap()
}
fn int(n: i64) -> CoreExpr {
    core(Node::IntLit(n as u64))
}
fn application(id: GlobalId, args: impl IntoIterator<Item = CoreExpr>) -> CoreExpr {
    args.into_iter()
        .fold(core(Node::Global(id)), |f, a| core(Node::App(f, a)))
}
fn test_budget() -> Budget {
    Budget::new(Limits::default()).unwrap()
}

struct Refinement {
    domain: HeldListDomain,
    declarations: Vec<Declaration>,
    operation: GlobalId,
    obligation: GlobalId,
}
impl Refinement {
    fn new(site: &CheckedSite) -> Self {
        use verify_proof::dependent_builtins as builtin;
        let reserved = |ordinal| GlobalId {
            owner: [242; 32],
            ordinal,
        };
        let domain = HeldListDomain {
            list: builtin::LIST,
            outcome: reserved(0),
            missing: reserved(1),
            present: reserved(2),
            length: reserved(3),
            get: reserved(4),
        };
        // Consume the same actual structural LIST family used by the existing
        // compiler adapter. No new list evaluator or new core/replay syntax.
        let mut declarations = builtin::declarations()
            .unwrap()
            .into_iter()
            .filter(|d| matches!(d,Declaration::Inductive(f) if f.id==builtin::LIST))
            .collect::<Vec<_>>();
        assert_eq!(declarations.len(), 1);
        declarations.extend(domain.declarations().unwrap());
        let owner = site.identity;
        assert_ne!(owner, [242; 32]);
        assert_ne!(owner, builtin::OWNER);
        let operation = GlobalId { owner, ordinal: 0 };
        let obligation = GlobalId { owner, ordinal: 1 };
        let condition = match site.guard {
            Guard::LogicalLength => HeldListCondition::LogicalLength,
            Guard::StoredSize => HeldListCondition::StoredSize,
            Guard::Eager => HeldListCondition::Eager,
        };
        let generated = domain
            .refinement(condition, -1, operation, obligation, &mut test_budget())
            .unwrap();
        declarations.extend([generated.operation, generated.obligation]);
        dependent::check_environment(&declarations, &mut test_budget()).unwrap();
        mesh_verify_core::dependent_independent::check_declarations(&declarations).unwrap();
        Self {
            domain,
            declarations,
            operation,
            obligation,
        }
    }
    fn universal(&self) -> HeldListUniversal {
        use verify_proof::dependent_builtins as builtin;
        // Keep theorem declarations associated with the exact checked site,
        // but disjoint from the held operation and its obligation.
        let mut hash = Sha256::new();
        hash.update(b"mesh-held-list-universal-v1\0");
        hash.update(self.operation.owner);
        let owner = hash.finalize().into();
        assert_ne!(owner, self.operation.owner);
        assert_ne!(owner, [242; 32]);
        assert_ne!(owner, builtin::OWNER);
        HeldListUniversal {
            domain: self.domain,
            nil: builtin::LIST_NIL,
            cons: builtin::LIST_CONS,
            owner,
        }
    }
    fn logical_list(items: &[i64]) -> CoreExpr {
        use verify_proof::dependent_builtins as builtin;
        items.iter().rev().fold(
            application(builtin::LIST_NIL, [core(Node::Int)]),
            |tail, item| application(builtin::LIST_CONS, [core(Node::Int), int(*item), tail]),
        )
    }
    fn expect(&self, items: &[i64], at: i64, size: i64, expected: Option<i64>) {
        let args = [Self::logical_list(items), int(at), int(size)];
        let actual = application(self.operation, args.clone());
        let condition = application(self.obligation, args);
        let expected_value = match expected {
            Some(n) => self.domain.present(core(Node::Int), int(n)).unwrap(),
            None => self.domain.missing(core(Node::Int)).unwrap(),
        };
        let defined = core(Node::BoolLit(expected.is_some()));
        let mut decls = self.declarations.clone();
        for (ordinal, ty, a, b) in [
            (
                2,
                self.domain.outcome_type(core(Node::Int)).unwrap(),
                actual.clone(),
                expected_value,
            ),
            (3, core(Node::Bool), condition.clone(), defined),
            (
                4,
                core(Node::Bool),
                self.domain.defined(actual).unwrap(),
                condition,
            ),
        ] {
            decls.push(Declaration::Theorem {
                id: GlobalId {
                    owner: self.operation.owner,
                    ordinal,
                },
                proposition: core(Node::Eq(ty.clone(), a, b.clone())),
                evidence: core(Node::Refl(ty, b)),
            });
        }
        dependent::check_environment(&decls, &mut test_budget()).unwrap();
        mesh_verify_core::dependent_independent::check_declarations(&decls).unwrap();
    }
}

struct SourceFixture {
    _directory: tempfile::TempDir,
    project: ProjectData,
    checked: CheckedProject,
    modules: Vec<MirModule>,
    signatures: Vec<Vec<LoweredSignature>>,
}
impl SourceFixture {
    fn new() -> Self {
        assert!(exact_source(SOURCE, SOURCE_HASH));
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("mesh.toml"),
            "[package]\nname = \"held-list-fixture\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(directory.path().join("projection.mpl"), SOURCE).unwrap();
        let project = load_modules(directory.path(), None, &[], false, &read_file).unwrap();
        let mut checked = check_project(&project, false);
        assert!(checked.typeck.iter().all(|t| t.errors.is_empty()));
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
        Self {
            _directory: directory,
            project,
            checked,
            modules,
            signatures: lowering.signatures,
        }
    }
    fn scope(&self) -> Scope<'_> {
        Scope {
            project: &self.project,
            checked: &self.checked,
            modules: &self.modules,
            signatures: &self.signatures,
        }
    }
    fn owner(&self) -> ModuleId {
        self.project.graph.resolve("Projection").unwrap()
    }
}
fn authentic_scope(fixture: &Fixture) -> Scope<'_> {
    Scope {
        project: &fixture.project,
        checked: &fixture.checked,
        modules: &fixture.modules,
        signatures: &fixture.signatures,
    }
}

#[test]
fn checked_logical_guard_and_eager_source_lower_to_different_obligations() {
    let fixture = SourceFixture::new();
    let owner = fixture.owner();
    let checked = fixture
        .scope()
        .bind(owner, "CheckedList", "guarded", "bytes")
        .unwrap();
    assert_eq!(checked.owner, owner);
    assert_eq!(checked.field_ordinal, 0);
    assert_eq!(checked.guard, Guard::LogicalLength);
    let eager = fixture
        .scope()
        .bind(owner, "CheckedList", "eager", "bytes")
        .unwrap();
    assert_eq!(eager.guard, Guard::Eager);
    assert_ne!(checked.identity, eager.identity);
    let guarded = Refinement::new(&checked);
    let eager = Refinement::new(&eager);
    // Logical view values only, irrespective of the backing storage or stored size.
    guarded.expect(&[20, 30], 1, 0, Some(30));
    guarded.expect(&[20, 30], 2, 4, Some(-1));
    guarded.expect(&[], 0, 4, Some(-1));
    guarded.expect(&[20, 30], i64::MIN, 4, Some(-1));
    eager.expect(&[20, 30], 1, 0, Some(-1));
    eager.expect(&[20, 30], 2, 4, None);
    eager.expect(&[], 0, 4, None);
    eager.expect(&[20, 30], -1, 4, None);
}

#[test]
fn authentic_byte_size_guard_does_not_supply_logical_length_premise() {
    let fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let context = fixture.law.context.as_ref().unwrap();
    let owner = context.nominal_owners["ScanInput"].id;
    assert!(exact_source(
        &fixture.project.module_sources[owner.0 as usize],
        CURSOR_HASH
    ));
    assert!(fixture.law.premise.is_none() && fixture.law.proof.is_none());
    let site = authentic_scope(&fixture)
        .bind(owner, "ScanInput", "byte", "bytes")
        .unwrap();
    assert_eq!(site.owner, owner);
    assert_eq!(site.field_ordinal, 1);
    assert_eq!(site.guard, Guard::StoredSize);
    let model = Refinement::new(&site);
    model.expect(&[], 0, 2, None);
    model.expect(&[20, 30], 2, 4, None);
    model.expect(&[20, 30], 0, 4, Some(20));
    model.expect(&[20, 30], 1, 1, Some(-1));
    model.expect(&[20, 30], -1, 4, Some(-1));
    assert_refused(&fixture, Code::LawUnsupported, REASON);
}

#[test]
fn checked_boundary_rejects_stale_owner_type_layout_source_and_index() {
    let mut fixture = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    let cursor = fixture.law.context.as_ref().unwrap().nominal_owners["ScanInput"].id;
    let id = cursor.0 as usize;
    assert_eq!(
        authentic_scope(&fixture).bind(fixture.law.module_id, "ScanInput", "byte", "bytes"),
        Err("wrong declaring owner")
    );
    assert_eq!(
        authentic_scope(&fixture).bind(cursor, "ScanInput", "byte", "raw"),
        Err("wrong declared list element type")
    );
    let registry = &mut fixture.checked.typeck[id].type_registry;
    let original = registry.struct_defs["ScanInput"].fields[1].1.clone();
    registry.struct_defs.get_mut("ScanInput").unwrap().fields[1].1 = Ty::list(Ty::bool());
    assert_eq!(
        authentic_scope(&fixture).bind(cursor, "ScanInput", "byte", "bytes"),
        Err("stale checked owner/type/layout")
    );
    fixture.checked.typeck[id]
        .type_registry
        .struct_defs
        .get_mut("ScanInput")
        .unwrap()
        .fields[1]
        .1 = original;
    let index = module_index(&fixture, cursor);
    let original = fixture.modules[index].clone();
    fixture.modules[index]
        .structs
        .iter_mut()
        .find(|d| d.name == "ScanInput")
        .unwrap()
        .fields
        .swap(0, 1);
    assert_eq!(
        authentic_scope(&fixture).bind(cursor, "ScanInput", "byte", "bytes"),
        Err("stale native layout")
    );
    fixture.modules[index] = original;
    let original = fixture.project.module_sources[id].clone();
    fixture.project.module_sources[id] = original.replacen("at < 0", "at < 1", 1);
    assert_ne!(fixture.project.module_sources[id], original);
    assert_eq!(
        authentic_scope(&fixture).bind(cursor, "ScanInput", "byte", "bytes"),
        Err("stale project source")
    );
    fixture.project.module_sources[id] = original;
    assert!(authentic_scope(&fixture)
        .bind(cursor, "ScanInput", "byte", "bytes")
        .is_ok());

    let mut positive = SourceFixture::new();
    let owner = positive.owner();
    let index = positive
        .project
        .compilation_order
        .iter()
        .position(|id| *id == owner)
        .unwrap();
    let entry = positive.signatures[index]
        .iter()
        .find(|e| e.source_name == "guarded")
        .unwrap();
    let original = positive.modules[index].clone();
    let function = positive.modules[index]
        .functions
        .iter_mut()
        .find(|f| f.name == entry.symbol)
        .unwrap();
    let MirExpr::If { else_body, .. } = &mut function.body else {
        panic!("expected checked conditional")
    };
    let MirExpr::Call { args, .. } = else_body.as_mut() else {
        panic!("expected checked list get")
    };
    args[1] = MirExpr::IntLit(0, MirType::Int);
    assert_eq!(
        positive
            .scope()
            .bind(owner, "CheckedList", "guarded", "bytes"),
        Err("wrong signed index binding")
    );
    positive.modules[index] = original.clone();
    let function = positive.modules[index]
        .functions
        .iter_mut()
        .find(|f| f.name == entry.symbol)
        .unwrap();
    let MirExpr::If { cond, .. } = &mut function.body else {
        panic!("expected checked conditional")
    };
    let MirExpr::BinOp { rhs, .. } = cond.as_mut() else {
        panic!("expected checked disjunction")
    };
    let MirExpr::BinOp { op, .. } = rhs.as_mut() else {
        panic!("expected checked upper index comparison")
    };
    *op = BinOp::Gt;
    assert_eq!(
        positive
            .scope()
            .bind(owner, "CheckedList", "guarded", "bytes"),
        Err("wrong checked guard operator/span")
    );
    positive.modules[index] = original;
    assert!(positive
        .scope()
        .bind(owner, "CheckedList", "guarded", "bytes")
        .is_ok());
}

#[test]
fn held_universal_logical_guard_rebinds_exact_checked_source_for_versioned_replay() {
    use mesh_verify_core::dependent_independent::check_declarations;
    use mesh_verify_core::dependent_replay::{
        DependentArtifact, DependentReplayError, CHECK_STEPS,
    };

    let regenerate = |fixture: &SourceFixture| {
        let site = fixture
            .scope()
            .bind(fixture.owner(), "CheckedList", "guarded", "bytes")
            .unwrap();
        assert_eq!(site.guard, Guard::LogicalLength);
        let model = Refinement::new(&site);
        let proof = model.universal();
        let mut declarations = model.declarations;
        declarations.extend(proof.declarations(model.operation, -1).unwrap());
        let requirements =
            vec![proof.held_requirement("held-list-fixture", "Projection", "guarded")];
        (site, requirements, declarations)
    };

    // Both source bindings are independently extracted from freshly parsed,
    // checked and lowered fixtures. The opaque digest alone proves nothing:
    // versioned replay compares the full regenerated theorem/model.
    let (site, requirements, declarations) = regenerate(&SourceFixture::new());
    let artifact = DependentArtifact::new_bound(requirements, declarations, site.identity).unwrap();
    let recovered = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    let (rebound, requirements, declarations) = regenerate(&SourceFixture::new());
    assert_eq!(site, rebound);
    recovered
        .check_project_bound(&requirements, &declarations, rebound.identity)
        .unwrap();
    check_declarations(&declarations).unwrap();
    check_declarations(&recovered.declarations).unwrap();

    // A copied correct digest does not make a different model acceptable.
    let mut altered = declarations.clone();
    altered.pop();
    assert!(matches!(
        recovered.check_project_bound(&requirements, &altered, rebound.identity),
        Err(DependentReplayError::ProjectDeclarationMismatch)
    ));

    // The authentic stored-size operation and the eager helper are both
    // checked source sites, but neither receives the selected logical guard
    // theorem, even over representable logical lists.
    let authentic = parser_fixture("law-candidates-t213/hex-end.law", HEX);
    assert!(authentic.law.premise.is_none() && authentic.law.proof.is_none());
    let owner = authentic.law.context.as_ref().unwrap().nominal_owners["ScanInput"].id;
    let byte = authentic_scope(&authentic)
        .bind(owner, "ScanInput", "byte", "bytes")
        .unwrap();
    let fixture = SourceFixture::new();
    let eager = fixture
        .scope()
        .bind(fixture.owner(), "CheckedList", "eager", "bytes")
        .unwrap();
    assert_eq!(byte.guard, Guard::StoredSize);
    assert_eq!(eager.guard, Guard::Eager);
    for wrong in [byte, eager] {
        assert!(matches!(
            recovered.check_project_bound(&requirements, &declarations, wrong.identity),
            Err(DependentReplayError::ProjectSourceModelMismatch)
        ));
        let model = Refinement::new(&wrong);
        let proof = model.universal();
        let mut wrong_model = model.declarations;
        wrong_model.extend(proof.declarations(model.operation, -1).unwrap());
        assert!(matches!(
            recovered.check_project_bound(&requirements, &wrong_model, rebound.identity),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
        let mut budget = Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap();
        assert!(matches!(
            dependent::check_environment(&wrong_model, &mut budget),
            Err(dependent::CheckError::InDeclaration(id, _)) if id == proof.guarded_theorem()
        ));
        assert!(matches!(
            check_declarations(&wrong_model),
            Err(mesh_verify_core::dependent_independent::IndependentDependentError::InDeclaration(id, _)) if id == proof.guarded_theorem()
        ));
    }
}

#[test]
fn checked_fallback_requires_exact_span_bearing_unary_operation() {
    let mut fixture = SourceFixture::new();
    let owner = fixture.owner();
    let index = fixture
        .project
        .compilation_order
        .iter()
        .position(|id| *id == owner)
        .unwrap();
    let entry = fixture.signatures[index]
        .iter()
        .find(|e| e.source_name == "guarded")
        .unwrap();
    let function = fixture.modules[index]
        .functions
        .iter_mut()
        .find(|f| f.name == entry.symbol)
        .unwrap();
    let MirExpr::If { then_body, .. } = &mut function.body else {
        panic!("expected checked conditional");
    };
    let MirExpr::UnaryOp { source_span, .. } = then_body.as_mut() else {
        panic!("expected span-bearing fallback");
    };
    assert!(source_span.take().is_some());
    assert_eq!(
        fixture
            .scope()
            .bind(owner, "CheckedList", "guarded", "bytes"),
        Err("wrong selected fallback")
    );
}

#[path = "verify_held_runtime_view_tests.rs"]
mod runtime_view;

#[path = "verify_held_bytes_construction_tests.rs"]
mod bytes_construction;

#[path = "verify_held_bytes_slice_tests.rs"]
mod bytes_slice;
