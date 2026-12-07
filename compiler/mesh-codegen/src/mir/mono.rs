//! Monomorphization pass.
//!
//! Takes a MIR module and ensures all functions use only concrete types.
//! Since the type checker already resolves concrete types at each call site,
//! this pass primarily:
//! 1. Collects all reachable functions starting from the entry point.
//! 2. Removes unreachable functions.
//! 3. In future: creates specialized copies of generic functions for each
//!    concrete type instantiation.
//!
//! For Phase 5, all types are already concrete after lowering (the type checker
//! resolves all generics), so monomorphization is mainly a reachability pass.

use std::collections::{HashMap, HashSet};

use mesh_common::work_control::{WorkControl, WorkStopped};

use super::{MirExpr, MirModule, MirResourceMoveSource};

/// Run the monomorphization pass on a MIR module.
///
/// This collects all reachable functions starting from the entry point
/// (or all top-level functions if no entry point exists), plus any explicit
/// extra roots that the caller needs to preserve, and removes any unreachable
/// functions. In the future, this will also specialize generic functions for each
/// concrete type instantiation.
pub fn monomorphize(module: &mut MirModule) {
    monomorphize_with_roots(module, &[]);
}

/// Run the monomorphization pass while preserving additional root symbols.
pub fn monomorphize_with_roots(module: &mut MirModule, extra_roots: &[String]) {
    prune_with_work(module, extra_roots, &WorkControl::cli()).expect("CLI work cannot stop");
}

/// The controlled merge owns this intermediate module; it must discard it
/// on stop, including during pruning. No partial module is a result.
pub(crate) fn prune_with_work(
    module: &mut MirModule,
    extra_roots: &[String],
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    let reachable = collect_reachable_functions(module, extra_roots, work)?;

    for function in std::mem::take(&mut module.functions) {
        work.charge(1)?;
        if reachable.contains(&function.name) {
            module.functions.push(function);
        }
    }
    for function in std::mem::take(&mut module.native_functions) {
        work.charge(1)?;
        if reachable.contains(&function.name) {
            module.native_functions.push(function);
        }
    }
    work.checkpoint()
}

/// Collect the names of all reachable functions starting from the entry point.
fn collect_reachable_functions(
    module: &MirModule,
    extra_roots: &[String],
    work: &WorkControl<'_>,
) -> Result<HashSet<String>, WorkStopped> {
    work.checkpoint()?;
    let mut reachable = HashSet::new();
    let mut worklist: Vec<String> = Vec::new();
    // As with the former linear lookup, the first definition wins.
    let mut functions = HashMap::new();
    for function in &module.functions {
        work.charge(1)?;
        functions.entry(function.name.as_str()).or_insert(function);
    }

    // Start from the entry function, or all functions if no entry.
    if let Some(ref entry) = module.entry_function {
        work.charge(1)?;
        worklist.push(entry.clone());
    } else if extra_roots.is_empty() {
        for f in &module.functions {
            work.charge(1)?;
            worklist.push(f.name.clone());
        }
        for function in &module.native_functions {
            work.charge(1)?;
            worklist.push(function.name.clone());
        }
    }
    for root in extra_roots {
        work.charge(1)?;
        worklist.push(root.clone());
    }
    for actor in &module.actors {
        work.charge(1)?;
        worklist.push(actor.entry.clone());
    }

    while let Some(name) = worklist.pop() {
        work.charge(1)?;
        if reachable.contains(&name) {
            continue;
        }
        reachable.insert(name.clone());

        // Service loop bodies are Unit; codegen calls their dispatch handlers.
        if let Some((call_handlers, cast_handlers)) = module.service_dispatch.get(&name) {
            for (_, handler_fn, _) in call_handlers.iter().chain(cast_handlers) {
                work.charge(1)?;
                if !reachable.contains(handler_fn) {
                    worklist.push(handler_fn.clone());
                }
            }
        }

        if let Some(func) = functions.get(name.as_str()) {
            // Actor wrapper bodies are called by codegen, not referenced in MIR.
            if func.params.len() == 1 && func.params[0].0 == "__args_ptr" {
                let body_fn_name = format!("__actor_{}_body", name);
                if functions.contains_key(body_fn_name.as_str())
                    && !reachable.contains(&body_fn_name)
                {
                    worklist.push(body_fn_name);
                }
            }

            let mut refs = Vec::new();
            collect_function_refs(&func.body, &mut refs, work)?;
            for r in refs {
                work.charge(1)?;
                if !reachable.contains(&r) {
                    worklist.push(r);
                }
            }
        }
    }

    work.checkpoint()?;
    Ok(reachable)
}

#[cfg(test)]
mod library_tests {
    use super::*;
    use crate::mir::{MirFunction, MirType};

    fn function(name: &str) -> MirFunction {
        MirFunction {
            name: name.to_string(),
            params: vec![],
            return_type: MirType::Unit,
            body: MirExpr::Unit,
            is_closure_fn: false,
            captures: vec![],
            has_tail_calls: false,
        }
    }

    #[test]
    fn explicit_library_roots_prune_unrelated_functions_without_main() {
        let mut module = MirModule {
            functions: vec![function("exported"), function("unrelated")],
            native_functions: vec![],
            structs: vec![],
            sum_types: vec![],
            entry_function: None,
            service_dispatch: std::collections::HashMap::new(),
            actors: Vec::new(),
            symbols: Default::default(),
        };
        monomorphize_with_roots(&mut module, &["exported".to_string()]);
        assert_eq!(
            module
                .functions
                .iter()
                .map(|function| function.name.as_str())
                .collect::<Vec<_>>(),
            ["exported"]
        );
    }

    /// Another node may spawn an actor by name that nothing here spawns.
    #[test]
    fn actors_are_kept_though_nothing_here_spawns_them() {
        let mut module = MirModule {
            functions: vec![function("main"), function("relay"), function("unused")],
            native_functions: vec![],
            structs: vec![],
            sum_types: vec![],
            entry_function: Some("main".to_string()),
            service_dispatch: std::collections::HashMap::new(),
            actors: vec![crate::mir::MirActor {
                entry: "relay".to_string(),
                terminate: None,
            }],
            symbols: Default::default(),
        };
        monomorphize(&mut module);
        let kept: Vec<_> = module.functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(kept, ["main", "relay"]);
    }
}

/// The function names an expression refers to: every variable (a callee
/// included), each closure's function, a supervisor's child start functions,
/// a `for` loop's iterator functions, and the functions that destroy the
/// resources of types holding themselves.
fn collect_function_refs(
    expr: &MirExpr,
    refs: &mut Vec<String>,
    work: &WorkControl<'_>,
) -> Result<(), WorkStopped> {
    let mut nodes = std::collections::VecDeque::from([expr]);
    while let Some(node) = nodes.pop_front() {
        work.charge(1)?;
        match node {
            MirExpr::Var(name, _) => refs.push(name.clone()),
            MirExpr::MakeClosure { fn_name, .. } => refs.push(fn_name.clone()),
            MirExpr::SupervisorStart { children, .. } => {
                for child in children {
                    work.charge(1)?;
                    refs.push(child.start_fn.clone());
                    if let Some(callback) = &child.terminate_callback {
                        refs.push(callback.clone());
                    }
                }
            }
            MirExpr::ForInIterator {
                next_fn, iter_fn, ..
            } => refs.extend(iter_fn.iter().chain([next_fn]).cloned()),
            MirExpr::ResourceDrop { destructor, .. }
            | MirExpr::ResourceDestroy { destructor, .. }
            | MirExpr::ResourceMove {
                source:
                    MirResourceMoveSource::Projection {
                        parent_destructor: destructor,
                        ..
                    },
                ..
            } => destructor.functions_with_work(refs, work)?,
            MirExpr::StructUpdate {
                resource_overrides, ..
            } => {
                for field in resource_overrides {
                    work.charge(1)?;
                    field.destructor.functions_with_work(refs, work)?;
                }
            }
            _ => {}
        }
        for child in node.children_with_work(work)? {
            work.charge(1)?;
            nodes.push_back(child);
        }
    }
    work.checkpoint()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{MirFunction, MirType};

    #[test]
    fn cooperative_reference_walk_stops_inside_ordinary_body() {
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let parse = mesh_parser::parse(
            "fn helper(x :: Int) -> Int = x + 1
fn main() do
  helper(1)
end
",
        );
        let checked = mesh_typeck::check(&parse);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let module = crate::lower_module_to_mir_raw(
            &parse,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
            &[],
        )
        .unwrap();
        let main = module
            .functions
            .iter()
            .find(|f| f.name == "mesh_main")
            .unwrap();
        let cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut refs = Vec::new();
        let work = WorkControl::editor(&cancelled, deadline, 1);
        assert_eq!(
            collect_function_refs(&main.body, &mut refs, &work),
            Err(WorkStopped::Allowance)
        );
        let mut refs = Vec::new();
        let work = WorkControl::editor(&cancelled, deadline, 1000);
        collect_function_refs(&main.body, &mut refs, &work).unwrap();
        assert!(refs.iter().any(|name| name == "helper"), "{refs:?}");
    }

    #[test]
    fn monomorphize_keeps_reachable_functions() {
        let mut module = MirModule {
            functions: vec![
                MirFunction {
                    name: "main".to_string(),
                    params: vec![],
                    return_type: MirType::Int,
                    body: MirExpr::Call {
                        source_span: None,
                        func: Box::new(MirExpr::Var(
                            "helper".to_string(),
                            MirType::FnPtr(vec![], Box::new(MirType::Int)),
                        )),
                        args: vec![],
                        ty: MirType::Int,
                    },
                    is_closure_fn: false,
                    captures: vec![],
                    has_tail_calls: false,
                },
                MirFunction {
                    name: "helper".to_string(),
                    params: vec![],
                    return_type: MirType::Int,
                    body: MirExpr::IntLit(42, MirType::Int),
                    is_closure_fn: false,
                    captures: vec![],
                    has_tail_calls: false,
                },
                MirFunction {
                    name: "unused".to_string(),
                    params: vec![],
                    return_type: MirType::Int,
                    body: MirExpr::IntLit(0, MirType::Int),
                    is_closure_fn: false,
                    captures: vec![],
                    has_tail_calls: false,
                },
            ],
            structs: vec![],
            sum_types: vec![],
            entry_function: Some("main".to_string()),
            service_dispatch: std::collections::HashMap::new(),
            actors: Vec::new(),
            native_functions: vec![],
            symbols: Default::default(),
        };

        monomorphize(&mut module);

        let names: Vec<&str> = module.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"main"));
        assert!(names.contains(&"helper"));
        assert!(
            !names.contains(&"unused"),
            "unused function should be removed"
        );
    }

    #[test]
    fn monomorphize_keeps_all_without_entry() {
        let mut module = MirModule {
            functions: vec![
                MirFunction {
                    name: "foo".to_string(),
                    params: vec![],
                    return_type: MirType::Unit,
                    body: MirExpr::Unit,
                    is_closure_fn: false,
                    captures: vec![],
                    has_tail_calls: false,
                },
                MirFunction {
                    name: "bar".to_string(),
                    params: vec![],
                    return_type: MirType::Unit,
                    body: MirExpr::Unit,
                    is_closure_fn: false,
                    captures: vec![],
                    has_tail_calls: false,
                },
            ],
            structs: vec![],
            sum_types: vec![],
            entry_function: None,
            service_dispatch: std::collections::HashMap::new(),
            actors: Vec::new(),
            native_functions: vec![crate::mir::MirNativeFunction {
                name: "native".to_string(),
                symbol: "c_native".to_string(),
                params: vec![],
                return_type: MirType::Unit,
            }],
            symbols: Default::default(),
        };

        monomorphize(&mut module);

        assert_eq!(module.functions.len(), 2);
        assert_eq!(module.native_functions.len(), 1);
    }
}
