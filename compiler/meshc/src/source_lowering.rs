//! Source-to-MIR lowering of the checked project, including inferred-use
//! collection and specialization closure.

use std::collections::{HashMap, HashSet};

use mesh_codegen::mir::{MirModule, MirSourceId};
use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{Diagnostic, Severity, SourceFile};
use mesh_parser::{Parse, SyntaxNode};
use mesh_pkg::project::{CheckedProject, ProjectData};
use mesh_typeck::ty::{NatIndex, Ty};
use mesh_typeck::{ExportedSymbols, FunctionReference, TypeckResult};

/// Lower checked modules in compilation order, before pruning (verification
/// also needs unused function bodies). Deliver owned diagnostics to the
/// caller's sink, with non-errors before errors in each module. The last
/// error of a module (or a direct lowering error) is returned, not sent to
/// the sink.
/// `files` is indexed by the `MirSourceId` assigned by `source_id`.
/// This is ordinary unrestricted lowering; it does not admit an editor phase.
pub(crate) fn lower_checked_modules(
    project: &ProjectData,
    checked: &mut CheckedProject,
    source_id: impl Fn(&Parse) -> Option<MirSourceId>,
    files: &[SourceFile],
    mut verification: Option<&mut crate::VerificationLowering>,
    mut emit: impl FnMut(Diagnostic),
) -> Result<Vec<MirModule>, Diagnostic> {
    let CheckedProject {
        typeck: all_typeck,
        exports: all_exports,
    } = checked;
    let work = WorkControl::cli();
    let mut inferred_fn_usage_types = collect_initial_usage_types(
        &project.module_parses,
        all_typeck,
        all_exports,
        verification
            .as_ref()
            .map(|verification| &verification.requested),
        &work,
    )
    .expect("CLI work cannot stop");

    // A module is checked before the modules that come later, so its trait
    // registry lacks their impls (it has its own and the earlier modules').
    // Lowering specializes its generic functions for the types those modules
    // use them at (`show_it(Rect)`, `where T: Display`, with `Rect` declared
    // later), so the later modules' impls are added for it. (Adding an impl
    // twice would make a lookup see two.)
    let order = &project.compilation_order;
    for (position, &id) in order.iter().enumerate() {
        let later_impls: Vec<_> = order[position + 1..]
            .iter()
            .filter_map(|later| all_exports[later.0 as usize].as_ref())
            .flat_map(|exports| exports.trait_impls.iter().cloned())
            .collect();
        for impl_def in later_impls {
            let _ = all_typeck[id.0 as usize]
                .trait_registry
                .register_impl(impl_def);
        }
    }

    // Pub function names, for module-qualified naming (Phase 41).
    let pub_fns_of = |idx: usize| -> HashSet<String> {
        all_exports[idx]
            .as_ref()
            .map(|e| e.functions.keys().cloned().collect())
            .unwrap_or_default()
    };

    // A generic function called from another module's generic function
    // needs a specialization for each type that one is specialized at.
    for &id in project.compilation_order.iter().rev() {
        let idx = id.0 as usize;
        let requests = mesh_codegen::imported_specializations(
            &project.module_parses[idx],
            &all_typeck[idx],
            &project.graph.get(id).name,
            &pub_fns_of(idx),
            &inferred_fn_usage_types,
        );
        for (name, tys) in requests {
            for ty in &tys {
                push_usage_type(&mut inferred_fn_usage_types, &name, ty, &work)
                    .expect("CLI work cannot stop");
            }
        }
    }

    let mut mir_modules = Vec::new();
    for &id in &project.compilation_order {
        let idx = id.0 as usize;
        let parse = &project.module_parses[idx];
        let typeck = &all_typeck[idx];
        let module_name = &project.graph.get(id).name;
        let pub_fns = pub_fns_of(idx);

        let other_modules: Vec<_> = project
            .module_parses
            .iter()
            .zip(all_typeck.iter())
            .enumerate()
            .filter(|(other, _)| *other != idx)
            .map(|(_, modules)| modules)
            .collect();
        let lowered = mesh_codegen::mir::lower::lower_module_with_diagnostics(
            parse,
            typeck,
            module_name,
            &pub_fns,
            &inferred_fn_usage_types,
            &other_modules,
            &source_id,
            files,
            verification.is_some(),
        )?;
        let (mut errors, others): (Vec<_>, Vec<_>) = lowered
            .diagnostics
            .into_iter()
            .partition(|diagnostic| diagnostic.severity() == Severity::Error);
        let last_error = errors.pop();
        for diagnostic in others.into_iter().chain(errors) {
            emit(diagnostic);
        }
        if let Some(error) = last_error {
            return Err(error);
        }
        if let Some(verification) = verification.as_deref_mut() {
            verification.signatures.push(lowered.signatures);
        }
        mir_modules.push(lowered.module);
    }
    Ok(mir_modules)
}

pub(crate) fn collect_initial_usage_types(
    parses: &[Parse],
    typecks: &[TypeckResult],
    exports: &[Option<ExportedSymbols>],
    requested: Option<&HashMap<String, Vec<Ty>>>,
    work: &WorkControl<'_>,
) -> Result<HashMap<String, Vec<Ty>>, WorkStopped> {
    work.checkpoint()?;
    let mut candidates = HashSet::new();
    for module in exports {
        work.charge(1)?;
        if let Some(module) = module {
            for (name, scheme) in &module.functions {
                work.charge(1)?;
                if has_runtime_type_variables(&scheme.ty, work)? {
                    candidates.insert(name.clone());
                }
            }
        }
    }

    let mut usage = HashMap::new();
    if !candidates.is_empty() {
        for ((parse, typeck), module_exports) in parses.iter().zip(typecks).zip(exports) {
            work.charge(1)?;
            collect_syntax_usage(
                &parse.syntax(),
                typeck,
                module_exports.as_ref(),
                &candidates,
                &mut usage,
                work,
            )?;
        }
    }
    if let Some(requested) = requested {
        for (name, types) in requested {
            work.charge(1)?;
            for ty in types {
                push_usage_type(&mut usage, name, ty, work)?;
            }
        }
    }
    work.checkpoint()?;
    Ok(usage)
}

/// Visit nodes in the same preorder as descendants(), charging each child
/// token and iterator advance (including leaving a node). An explicit stack
/// avoids adding recursion to the original stackless syntax walk.
fn collect_syntax_usage(
    root: &SyntaxNode,
    typeck: &TypeckResult,
    exports: Option<&ExportedSymbols>,
    candidates: &HashSet<String>,
    usage: &mut HashMap<String, Vec<Ty>>,
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    collect_node_usage(root, typeck, exports, candidates, usage, work)?;
    let mut stack = vec![root.children_with_tokens()];
    while let Some(children) = stack.last_mut() {
        work.charge(1)?;
        match children.next() {
            Some(child) => {
                if let Some(node) = child.into_node() {
                    collect_node_usage(&node, typeck, exports, candidates, usage, work)?;
                    stack.push(node.children_with_tokens());
                }
            }
            None => {
                stack.pop();
            }
        }
    }
    Ok(())
}

fn collect_node_usage(
    node: &SyntaxNode,
    typeck: &TypeckResult,
    exports: Option<&ExportedSymbols>,
    candidates: &HashSet<String>,
    usage: &mut HashMap<String, Vec<Ty>>,
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    work.charge(1)?;
    let range = node.text_range();
    if let Some(reference) = typeck.function_references.get(&range) {
        let name = reference.name();
        if !matches!(reference, FunctionReference::TestAssertion(_))
            && candidates.contains(name)
            && (!matches!(reference, FunctionReference::Defined(_))
                || exports.is_some_and(|exports| exports.functions.contains_key(name)))
        {
            if let Some(ty) = typeck.types.get(&range) {
                push_usage_type(usage, name, ty, work)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn has_runtime_type_variables(
    ty: &Ty,
    work: &WorkControl<'_>,
) -> Result<bool, WorkStopped> {
    work.charge(1)?;
    if matches!(ty, Ty::Var(_)) {
        return Ok(true);
    }
    for part in ty.parts() {
        if has_runtime_type_variables(part, work)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Retain the first observation of each concrete function type, as lowering
/// uses the observed order for each function's specializations.
pub(crate) fn push_usage_type(
    map: &mut HashMap<String, Vec<Ty>>,
    name: &str,
    ty: &Ty,
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    work.charge(1)?;
    if !matches!(ty, Ty::Fun(..)) || has_runtime_type_variables(ty, work)? {
        return Ok(());
    }
    if let Some(known) = map.get(name) {
        for previous in known {
            if same_type(previous, ty, work)? {
                return Ok(());
            }
        }
    }
    let ty = copy_type(ty, work)?;
    work.checkpoint()?;
    map.entry(name.to_owned()).or_default().push(ty);
    Ok(())
}

/// The same structural identity as Ty's Eq (including TyCon's own Eq).
/// Do not use an uninterruptible derived comparison of whole type trees.
fn same_type(a: &Ty, b: &Ty, work: &WorkControl<'_>) -> Result<bool, WorkStopped> {
    work.charge(1)?;
    match (a, b) {
        (Ty::Var(a), Ty::Var(b)) => Ok(a == b),
        (Ty::Con(a), Ty::Con(b)) => Ok(a == b),
        (Ty::Nat(a), Ty::Nat(b)) => same_index(a, b, work),
        (Ty::Never, Ty::Never) => Ok(true),
        (Ty::Fun(a, ar), Ty::Fun(b, br)) => Ok(same_parts(a, b, work)? && same_type(ar, br, work)?),
        (Ty::App(a, aa), Ty::App(b, ba)) => Ok(same_type(a, b, work)? && same_parts(aa, ba, work)?),
        (Ty::Tuple(a), Ty::Tuple(b)) => same_parts(a, b, work),
        _ => Ok(false),
    }
}

fn same_parts(a: &[Ty], b: &[Ty], work: &WorkControl<'_>) -> Result<bool, WorkStopped> {
    if a.len() != b.len() {
        return Ok(false);
    }
    for (a, b) in a.iter().zip(b) {
        if !same_type(a, b, work)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_index(
    mut a: &NatIndex,
    mut b: &NatIndex,
    work: &WorkControl<'_>,
) -> Result<bool, WorkStopped> {
    loop {
        work.charge(1)?;
        match (a, b) {
            (NatIndex::Succ(a_inner), NatIndex::Succ(b_inner)) => {
                a = a_inner;
                b = b_inner;
            }
            (NatIndex::Succ(_), _) | (_, NatIndex::Succ(_)) => return Ok(false),
            _ => return Ok(a == b),
        }
    }
}

fn copy_type(ty: &Ty, work: &WorkControl<'_>) -> Result<Ty, WorkStopped> {
    work.charge(1)?;
    Ok(match ty {
        Ty::Fun(params, ret) => Ty::Fun(copy_parts(params, work)?, Box::new(copy_type(ret, work)?)),
        Ty::App(con, args) => Ty::App(Box::new(copy_type(con, work)?), copy_parts(args, work)?),
        Ty::Tuple(elems) => Ty::Tuple(copy_parts(elems, work)?),
        Ty::Nat(index) => Ty::Nat(copy_index(index, work)?),
        Ty::Var(_) | Ty::Con(_) | Ty::Never => ty.clone(),
    })
}

fn copy_parts(parts: &[Ty], work: &WorkControl<'_>) -> Result<Vec<Ty>, WorkStopped> {
    parts.iter().map(|ty| copy_type(ty, work)).collect()
}

fn copy_index(index: &NatIndex, work: &WorkControl<'_>) -> Result<NatIndex, WorkStopped> {
    work.charge(1)?;
    match index {
        NatIndex::Succ(inner) => Ok(NatIndex::Succ(Box::new(copy_index(inner, work)?))),
        _ => Ok(index.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_codegen::mir::MirType;
    use mesh_pkg::frontend::{self, Analysis, CheckOptions, Target};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    const ALLOWANCE: usize = 100_000;

    fn fixture() -> (tempfile::TempDir, Analysis) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("utils.mpl"),
            "pub fn identity(value) = value\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("local.mpl"),
            "fn identity(value) = value\npub fn local_value() -> Bool = identity(true)\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.mpl"),
            r#"from Utils import identity
from Local import local_value

fn main() do
  let a = identity(7)
  let b = identity("poly")
  let c = identity((7, "poly"))
  let d = identity(8)
  (a, b, c, d, local_value())
end
"#,
        )
        .unwrap();
        let frontend = frontend::check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        assert!(!frontend.has_errors(), "{:?}", frontend.diagnostics);
        (dir, frontend.analysis.unwrap())
    }

    fn collect(
        analysis: &Analysis,
        work: &WorkControl<'_>,
    ) -> Result<HashMap<String, Vec<Ty>>, WorkStopped> {
        collect_initial_usage_types(
            &analysis.project.module_parses,
            &analysis.checked.typeck,
            &analysis.checked.exports,
            None,
            work,
        )
    }

    #[test]
    fn ordinary_lowering_with_owned_diagnostics_preserves_modules() {
        let (_dir, mut analysis) = fixture();
        let project = &analysis.project;
        let source_id = |parse: &Parse| {
            project
                .module_parses
                .iter()
                .position(|candidate| std::ptr::eq(candidate, parse))
                .map(MirSourceId)
        };
        let mut diagnostics = Vec::new();
        let modules = lower_checked_modules(
            project,
            &mut analysis.checked,
            source_id,
            &analysis.files,
            None,
            |diagnostic| diagnostics.push(diagnostic),
        )
        .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(modules.len(), project.compilation_order.len());
        for (module, &id) in modules.iter().zip(&project.compilation_order) {
            assert_eq!(
                module.entry_function.is_some(),
                project.graph.get(id).is_entry
            );
        }
        let variants: Vec<_> = modules
            .iter()
            .flat_map(|module| &module.functions)
            .filter(|function| function.name.starts_with("identity__spec__"))
            .collect();
        assert_eq!(variants.len(), 3);
        assert!(variants.iter().any(|f| f.return_type == MirType::Int));
        assert!(variants.iter().any(|f| f.return_type == MirType::String));
        assert!(variants.iter().any(|f| f.return_type == MirType::Ptr));
    }

    #[test]
    fn inferred_usage_preserves_first_use_types_and_private_shadowing() {
        let (_dir, mut analysis) = fixture();
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            ALLOWANCE,
        );
        let pair = Ty::Tuple(vec![Ty::int(), Ty::string()]);
        let expected = vec![
            Ty::fun(vec![Ty::int()], Ty::int()),
            Ty::fun(vec![Ty::string()], Ty::string()),
            Ty::fun(vec![pair.clone()], pair),
        ];
        assert_eq!(collect(&analysis, &work).unwrap()["identity"], expected);
        assert_eq!(
            collect(&analysis, &WorkControl::cli()).unwrap()["identity"],
            expected
        );

        // The unbounded CLI owner consumes the same observations. Inspect
        // actual source-lowered MIR, without emission or project execution.
        let project = &analysis.project;
        let source_id = |parse: &Parse| {
            project
                .module_parses
                .iter()
                .position(|candidate| std::ptr::eq(candidate, parse))
                .map(MirSourceId)
        };
        let mut reporter = mesh_diagnostics::Reporter::stderr(mesh_diagnostics::Format::Json);
        let modules = crate::lower_checked_modules(
            project,
            &mut analysis.checked,
            source_id,
            &analysis.files,
            None,
            &mut reporter,
        )
        .unwrap();
        let variants: Vec<_> = modules
            .iter()
            .flat_map(|module| &module.functions)
            .filter(|function| function.name.starts_with("identity__spec__"))
            .collect();
        assert_eq!(variants.len(), 3);
        assert!(variants.iter().any(|f| f.return_type == MirType::Int));
        assert!(variants.iter().any(|f| f.return_type == MirType::String));
        assert!(variants.iter().any(|f| f.return_type == MirType::Ptr));
    }

    #[test]
    fn sc5_fixture_source_preparation_without_emission() {
        let dir = tempfile::tempdir().unwrap();
        let source = include_str!("../../../tests/e2e/comprehensive.mpl");
        std::fs::write(dir.path().join("main.mpl"), source).unwrap();
        let frontend = frontend::check(Target::Project { root: dir.path() }, &CheckOptions::cli());
        assert!(!frontend.has_errors(), "{:?}", frontend.diagnostics);
        let mut analysis = frontend.analysis.unwrap();
        let work = WorkControl::cli();
        let expected = collect(&analysis, &work).unwrap();
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            ALLOWANCE,
        );
        assert_eq!(collect(&analysis, &work).unwrap(), expected);

        let project = &analysis.project;
        let source_id = |parse: &Parse| {
            project
                .module_parses
                .iter()
                .position(|candidate| std::ptr::eq(candidate, parse))
                .map(MirSourceId)
        };
        let mut reporter = mesh_diagnostics::Reporter::stderr(mesh_diagnostics::Format::Json);
        let modules = crate::lower_checked_modules(
            project,
            &mut analysis.checked,
            source_id,
            &analysis.files,
            None,
            &mut reporter,
        )
        .unwrap();
        assert!(modules.iter().any(|module| module.entry_function.is_some()));
    }

    #[test]
    fn initial_usage_spends_shared_allowance_inside_project_scan() {
        let (_dir, analysis) = fixture();
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            ALLOWANCE,
        );
        collect(&analysis, &work).unwrap();
        let used = ALLOWANCE - work.remaining_allowance().unwrap();
        assert!(used > 100);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            used - 1,
        );
        assert_eq!(collect(&analysis, &work), Err(WorkStopped::Allowance));
        assert_eq!(work.checkpoint(), Err(WorkStopped::Allowance));

        // A preceding operation and the scan consume one job's allowance.
        let work = WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), used);
        work.charge(1).unwrap();
        assert_eq!(collect(&analysis, &work), Err(WorkStopped::Allowance));
    }

    #[test]
    fn usage_type_walks_stop_during_recursive_copy_and_duplicate_comparison() {
        let pair = Ty::Tuple(vec![Ty::int(), Ty::string()]);
        let ty = Ty::fun(vec![pair.clone()], pair);
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut usage = HashMap::new();
        // One insertion charge and seven type-variable predicate charges,
        // then only the root of the copy fits.
        let work = WorkControl::editor(&cancelled, deadline, 9);
        assert_eq!(
            push_usage_type(&mut usage, "identity", &ty, &work),
            Err(WorkStopped::Allowance)
        );
        assert!(usage.is_empty());
        push_usage_type(&mut usage, "identity", &ty, &WorkControl::cli()).unwrap();
        let work = WorkControl::editor(&cancelled, deadline, 10);
        assert_eq!(
            push_usage_type(&mut usage, "identity", &ty, &work),
            Err(WorkStopped::Allowance)
        );
        assert_eq!(usage["identity"], vec![ty]);
    }

    #[test]
    fn indexed_type_identity_and_copy_retain_existing_semantics() {
        use mesh_typeck::ty::{TyCon, TyVar};
        let work = WorkControl::cli();
        let indexed = Ty::App(
            Box::new(Ty::Con(TyCon::with_module("Vector", "Math"))),
            vec![Ty::Nat(NatIndex::Succ(Box::new(NatIndex::Variable(
                TyVar(1),
            ))))],
        );
        let other = Ty::App(
            Box::new(Ty::Con(TyCon::new("Vector"))),
            vec![Ty::Nat(NatIndex::Succ(Box::new(NatIndex::Variable(
                TyVar(1),
            ))))],
        );
        assert!(!has_runtime_type_variables(&indexed, &work).unwrap());
        assert_eq!(
            same_type(&indexed, &other, &work).unwrap(),
            indexed == other
        );
        let copied = copy_type(&indexed, &work).unwrap();
        assert_eq!(copied, indexed);
        assert_eq!(
            copied.con().unwrap().display_prefix.as_deref(),
            Some("Math")
        );
        let different = Ty::App(
            Box::new(Ty::Con(TyCon::new("Vector"))),
            vec![Ty::Nat(NatIndex::Literal(1))],
        );
        assert!(!same_type(&indexed, &different, &work).unwrap());
    }

    #[test]
    fn initial_usage_observes_barrier_cancellation_and_deadline() {
        let (_dir, analysis) = fixture();
        let cancelled = AtomicBool::new(false);
        assert_eq!(
            collect(
                &analysis,
                &WorkControl::editor(&cancelled, Instant::now(), ALLOWANCE)
            ),
            Err(WorkStopped::Deadline)
        );
        // The syntax tree stays on this worker; only the cancellation flag is
        // shared. Stop a later real usage traversal after a first one succeeds.
        let entered = Barrier::new(2);
        let resume = Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                entered.wait();
                cancelled.store(true, Ordering::Release);
                resume.wait();
            });
            let work = WorkControl::editor(
                &cancelled,
                Instant::now() + Duration::from_secs(60),
                ALLOWANCE,
            );
            collect(&analysis, &work).unwrap();
            entered.wait();
            resume.wait();
            assert_eq!(collect(&analysis, &work), Err(WorkStopped::Cancelled));
        });
    }
}
