//! Checked-source authority for direct scalar adjacent-divmod artifacts.
//! Shared by selected ordinary native issuance and fresh project replay.
//! No caller premise or helpers; reference verification is separate.
use super::*;
use mesh_verify_core::replay::{BindingTrace, MAX_ARTIFACT_BYTES};
use mesh_verify_core::scalar::Model;

pub(super) struct Obligation {
    pub(super) requirement: Requirement,
    pub(super) model: Model,
    pub(super) bindings: BindingTrace,
    pub(super) source_digest: [u8; 32],
}

pub(super) fn checked_obligation(
    law: &BoundLaw,
    project: &ProjectData,
    checked: &CheckedProject,
    modules: &[MirModule],
    signatures: &[Vec<mesh_codegen::mir::lower::LoweredSignature>],
) -> Result<Obligation, verify_solver::EncodingError> {
    let refuse = |reason| verify_native::replay_error(reason);
    if law.context.is_some()
        || law.premise.is_some()
        || law.proof.is_some()
        || !law.helpers.is_empty()
        || !law
            .expected_types
            .layout_only_nominal_constructors()
            .is_empty()
        || law
            .expected_types
            .function_references
            .values()
            .any(|reference| matches!(reference, mesh_typeck::FunctionReference::LawHelper(_)))
        || !law
            .signature
            .parts()
            .all(|ty| *ty == Ty::int() || *ty == Ty::bool())
    {
        return Err(refuse(
            "adjacent replay requires an automatic direct scalar law without a premise",
        ));
    }
    let owner = law.module_id.0 as usize;
    if project.compilation_order.len() != modules.len()
        || signatures.len() != modules.len()
        || owner >= project.module_sources.len()
        || owner >= checked.typeck.len()
    {
        return Err(refuse(
            "adjacent replay checked owner or lowering order disagrees",
        ));
    }
    let info = project
        .graph
        .modules
        .get(owner)
        .ok_or_else(|| refuse("missing checked adjacent target module"))?;
    if info.id != law.module_id
        || info.name != law.entry.target.module
        || project.graph.resolve(&info.name) != Some(law.module_id)
    {
        return Err(refuse("adjacent replay target module owner disagrees"));
    }
    // link() appends every synthesized inline module after its carrier,
    // copying that carrier's path and dependency root. An earlier module
    // with the same carrier identity makes this owner ineligible. This
    // deliberately does not authenticate a whitespace-blanked source view.
    if project.graph.modules[..owner]
        .iter()
        .any(|carrier| carrier.path == info.path && carrier.dependency_root == info.dependency_root)
    {
        return Err(refuse(
            "adjacent replay does not support synthesized inline module owners",
        ));
    }
    let index = project
        .compilation_order
        .iter()
        .position(|id| *id == law.module_id)
        .ok_or_else(|| refuse("missing lowered adjacent target module"))?;
    let actual = lowered_function(&modules[index], &law.symbol)?;
    verify_proof::require_unambiguous_definition(modules, actual)?;
    let callees = verify_proof::checked_callees(project, checked, modules, signatures);
    let callee = callees
        .get(law.symbol.as_str())
        .copied()
        .ok_or_else(|| refuse("missing unique checked adjacent target"))?;
    let entry = callee
        .lowering
        .ok_or_else(|| refuse("missing checked adjacent target lowering"))?;
    if !std::ptr::eq(callee.function, actual)
        || !std::ptr::eq(callee.registry, &checked.typeck[owner].type_registry)
        || callee.signature != &law.signature
        || entry.signature != law.signature
        || checked.typeck[owner].types.get(&entry.declaration) != Some(&law.signature)
        || (matches!(law.entry.access, Access::Public)
            && !checked
                .exports
                .get(owner)
                .and_then(Option::as_ref)
                .and_then(|exports| exports.functions.get(&law.source_symbol))
                .is_some_and(|scheme| scheme.vars.is_empty() && scheme.ty == law.signature))
        || entry.symbol != law.symbol
        || entry.source_name != law.source_symbol
        || entry.source_file != Some(MirSourceId(owner))
        || u32::from(entry.declaration.start()) != law.entry.declaration.start
        || u32::from(entry.declaration.end()) != law.entry.declaration.end
    {
        return Err(refuse(
            "lowered adjacent target does not match its checked declaration",
        ));
    }
    let expected_source = MirSourceId(project.module_parses.len());
    let (module, entries) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
        &law.expected,
        &law.expected_types,
        "",
        &Default::default(),
        &Default::default(),
        &[],
        |_| Some(expected_source),
    )?;
    let symbol = mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
    let expected = lowered_function(&module, &symbol)?;
    let mut entries = entries.iter().filter(|entry| entry.symbol == symbol);
    let entry = entries
        .next()
        .ok_or_else(|| refuse("missing checked adjacent expected lowering"))?;
    let range = law
        .expected
        .tree()
        .fn_defs()
        .next()
        .ok_or_else(|| refuse("missing checked adjacent expected declaration"))?
        .syntax()
        .text_range();
    if entries.next().is_some()
        || entry.source_file != Some(expected_source)
        || entry.declaration != range
        || entry.source_name != law.source_symbol
        || entry.signature != law.signature
        || law.expected_types.types.get(&range) != Some(&law.signature)
    {
        return Err(refuse(
            "lowered adjacent expected expression does not match checked law",
        ));
    }
    // The existing partial scalar extractor is the only model authority.
    // In particular, its erases_evaluation refusal remains unchanged.
    let (model, _, bindings) = verify_solver::extract_bound(modules, actual, expected)?;
    if bindings.frames.len() != 2 {
        return Err(refuse(
            "adjacent source binding requires exactly two direct roots",
        ));
    }
    // There are no helper frames to authenticate. Bind the exact checked
    // owner module bytes, exact selected original import and law declaration
    // bytes, relative paths and coordinates. The parse substitutes 'fn'
    // for 'law'; use original bound source instead of the synthesized text.
    let actual_source = project.module_sources[owner].as_bytes();
    let law_file = law
        .law_source
        .text()
        .ok_or_else(|| refuse("missing checked law source"))?;
    let import = law.target_import_span;
    let import_text = law_file
        .get(import.start as usize..import.end as usize)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| refuse("invalid checked target import span"))?;
    let law_text = law_file
        .get(law.entry.location.start as usize..law.entry.location.end as usize)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| refuse("invalid checked law declaration span"))?;
    let parts = [
        info.name.as_bytes(),
        law.entry.declaration.path.as_bytes(),
        actual_source,
        law.entry.location.path.as_bytes(),
        import_text.as_bytes(),
        law_text.as_bytes(),
    ];
    let total = parts
        .iter()
        .try_fold(0usize, |total, part| total.checked_add(part.len()))
        .ok_or_else(|| refuse("adjacent source identity bytes exceed limit"))?;
    if total > MAX_ARTIFACT_BYTES {
        return Err(refuse("adjacent source identity bytes exceed limit"));
    }
    let mut hash = Sha256::new();
    hash.update(b"mesh-checked-adjacent-source-v2\0");
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    for span in [
        law.entry.declaration.start,
        law.entry.declaration.end,
        law.entry.location.start,
        law.entry.location.end,
        import.start,
        import.end,
    ] {
        hash.update(span.to_le_bytes());
    }
    Ok(Obligation {
        requirement: law.entry.native_requirement(),
        model,
        bindings,
        source_digest: hash.finalize().into(),
    })
}
