//! Application-entry proof declarations used when a test replaces the native entry.
use super::*;
use mesh_verify_core::dependent::{Budget, GlobalId, Limits};
use std::sync::Arc;
use verify_proof::dependent_model::{self, DependentModel, OwnedFamily};

pub(super) const ENTRY_NAMESPACE: &str = "MeshApplicationEntry";

pub(super) struct NativeModel {
    pub(super) families: Vec<(String, verify_proof::FamilyDeclaration)>,
    pub(super) source: String,
    pub(super) symbols: render::NativeImports,
}

/// An owned, structural snapshot of imports whose checked definitions belong
/// to the entry being displaced. Source aliases resolve before the original
/// checked project and its lowering are dropped.
pub(super) struct DependentEntryModel {
    model: DependentModel,
    owners: BTreeMap<GlobalId, OwnedFamily>,
    imports: dependent::NamedImports,
    digest: [u8; 32],
}

impl DependentEntryModel {
    fn capture<'a>(
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        imports: impl Iterator<Item = (&'a String, &'a Import)>,
        paths: &[&Path],
        package: &str,
    ) -> Result<Self, ProofFailure> {
        let declarations = verify_proof::nominal_declarations(project, checked);
        let callees = verify_proof::checked_callees(project, checked, modules, signatures);
        let mut session = verify_proof::ModelSession::new(modules, &declarations)
            .with_callees(callees)
            .with_project_owners(project, package);
        let prepared = Program::prepare_import_subset(
            project,
            checked,
            modules,
            signatures,
            &mut session,
            imports,
        )?;
        let roots: Vec<_> = prepared
            .imports
            .values()
            .filter_map(|import| match import {
                CheckedImport::Function(id) => Some(*id),
                _ => None,
            })
            .collect();
        let digest = session.project_model_digest(&roots)?;
        let mut budget = Budget::new(Limits {
            steps: 2_000_000,
            ..Default::default()
        })
        .map_err(|error| format!("dependent entry model budget: {error:?}"))?;
        let model =
            dependent_model::translate(&session, &mut budget).map_err(|error| ProofFailure {
                code: error.code,
                reason: error.reason,
                location: error
                    .location
                    .and_then(|span| project_expression_location(project, span)),
            })?;
        let owners = dependent_model::checked_family_owners(
            project, checked, package, paths, &session, &model,
        )?;
        let imports = dependent::resolve_imports(&prepared, &model)?;
        Ok(Self {
            model,
            owners,
            imports,
            digest,
        })
    }

    pub(super) fn contains_import(&self, name: &str) -> bool {
        self.imports.contains(name)
    }

    /// Both sessions' executable declarations have already been translated
    /// and kernel checked. Compose exact original declarations and staged
    /// declarations (sharing only identical, source-owned nominal families),
    /// then check every composed declaration and every authored proof again.
    pub(super) fn compose(
        &self,
        program: &Program,
        project: &ProjectData,
        checked: &CheckedProject,
        session: &verify_proof::ModelSession<'_>,
        prepared: &PreparedImports,
        model: DependentModel,
        staged_digest: [u8; 32],
        package: &str,
    ) -> Result<SelectedNativeEvidence, ProofFailure> {
        let staged_imports = dependent::resolve_imports(prepared, &model)?;
        let owners = dependent_model::checked_family_owners(
            project,
            checked,
            package,
            &[],
            session,
            &model,
        )?;
        let (declarations, ids) =
            dependent_model::compose_entry_models(&self.model, &self.owners, &model, &owners)?;
        let imports = self.imports.merge(staged_imports, &ids)?;
        let evidence = dependent::evidence_with_composed_imports(program, declarations, &imports)?;
        // Distinct semantic identity for a composed project. Each subdigest
        // binds checked source ownership and the corresponding root list.
        let mut hash = Sha256::new();
        hash.update(b"mesh-dependent-entry-composition-v1\0");
        hash.update(self.digest);
        hash.update(staged_digest);
        Ok(SelectedNativeEvidence::Dependent(
            evidence,
            Some(hash.finalize().into()),
        ))
    }
}

#[derive(Default)]
pub(crate) struct EntryLogic {
    imports: BTreeMap<String, Import>,
    specifications: BTreeMap<String, (Declaration, Location)>,
    proofs: BTreeMap<String, (Declaration, Location)>,
    sources: BTreeMap<String, SourceFile>,
    native: Option<Arc<NativeModel>>,
    dependent: Option<Arc<DependentEntryModel>>,
}

impl EntryLogic {
    pub(in crate::verify) fn capture(
        root: &Program,
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        files: &[SourceFile],
        paths: &[&Path],
        backend: Backend,
        package: &str,
    ) -> Result<Self, ProofFailure> {
        let displaced = |path: &Path| paths.contains(&path);
        let mut entry = Self::default();
        for (module, file) in project.graph.modules.iter().zip(files) {
            if displaced(&module.path) {
                entry
                    .sources
                    .insert(portable_path(&module.path)?, file.clone());
            }
        }
        let declarations = |all: &BTreeMap<String, (Declaration, Location)>| {
            all.iter()
                .filter(|(_, (_, at))| displaced(Path::new(&at.path)))
                .map(|(name, item)| (name.clone(), item.clone()))
                .collect()
        };
        entry.specifications = declarations(&root.specifications);
        entry.proofs = declarations(&root.proofs);
        let from_entry = |import: &Import| displaced(&project.graph.get(import.module_id).path);
        for (name, import) in &root.imports {
            if from_entry(import) || displaced(Path::new(&import.location.path)) {
                entry.imports.insert(name.clone(), import.clone());
            }
        }
        let mut diagnostic_paths = BTreeMap::new();
        for (relative, file) in &entry.sources {
            diagnostic_paths.insert(relative.clone(), portable_path(file.path())?);
        }
        for location in entry
            .imports
            .values_mut()
            .map(|import| &mut import.location)
            .chain(
                entry
                    .specifications
                    .values_mut()
                    .map(|(_, location)| location),
            )
            .chain(entry.proofs.values_mut().map(|(_, location)| location))
        {
            if let Some(original) = diagnostic_paths.get(&location.path) {
                location.path.clone_from(original);
            }
        }
        entry.sources = entry
            .sources
            .into_iter()
            .map(|(relative, file)| (diagnostic_paths[&relative].clone(), file))
            .collect();
        let mut imports = entry
            .imports
            .iter()
            .filter(|(_, import)| from_entry(import))
            .peekable();
        if imports.peek().is_some() {
            match backend {
                Backend::Native => {
                    entry.dependent = Some(Arc::new(DependentEntryModel::capture(
                        project, checked, modules, signatures, imports, paths, package,
                    )?));
                }
                Backend::Reference => {
                    let mut native =
                        Program::native_model(project, checked, modules, signatures, imports)?;
                    let qualify = |symbol: &mut String| {
                        if !symbol.starts_with("_root_.") {
                            *symbol = format!("{ENTRY_NAMESPACE}.{symbol}");
                        }
                    };
                    let mut private_types = String::new();
                    native.families.retain(|(owner, family)| {
                        let private = project
                            .graph
                            .resolve(owner)
                            .is_some_and(|id| displaced(&project.graph.get(id).path));
                        if private {
                            private_types.push_str(&family.source);
                        }
                        !private
                    });
                    native.source.insert_str(0, &private_types);
                    for symbol in native.symbols.names.values_mut() {
                        qualify(symbol);
                    }
                    for constructor in native.symbols.constructors.values_mut() {
                        qualify(&mut constructor.symbol);
                        if let Some(alias) = &mut constructor.term_alias {
                            qualify(alias);
                        }
                    }
                    entry.native = Some(Arc::new(native));
                }
            }
            // Both modes retain the checked registry used to compare an
            // explicit staged re-import signature against the original.
            let mut registries = BTreeMap::new();
            for import in entry
                .imports
                .values_mut()
                .filter(|import| from_entry(import))
            {
                if matches!(import.binding, ImportBinding::Function { .. }) {
                    let idx = import.module_id.0 as usize;
                    let registry = registries
                        .entry(import.module_id.0)
                        .or_insert_with(|| Arc::new(checked.typeck[idx].type_registry.clone()));
                    let monomorphic = checked.exports[idx]
                        .as_ref()
                        .and_then(|exports| exports.functions.get(&import.source_name))
                        .is_some_and(|scheme| !scheme.ty.has_type_vars());
                    import.original_signature = Some((Arc::clone(registry), monomorphic));
                }
            }
        }
        Ok(entry)
    }

    pub(in crate::verify) fn diagnostic_sources(&self) -> &BTreeMap<String, SourceFile> {
        &self.sources
    }

    pub(in crate::verify) fn add_to(
        &self,
        root: &mut Program,
        project: &ProjectData,
        checked: &CheckedProject,
    ) -> Result<(), Diagnostic> {
        root.specifications.clone_from(&self.specifications);
        root.proofs.clone_from(&self.proofs);
        root.entry_model.clone_from(&self.native);
        root.entry_dependent_model.clone_from(&self.dependent);
        for (name, import) in &self.imports {
            let binding = if root.is_entry_import(name) {
                import.clone()
            } else {
                bind_import(
                    project,
                    checked,
                    None,
                    &import.syntax,
                    import.location.clone(),
                    &self.sources[&import.location.path],
                )?
            };
            root.imports.insert(name.clone(), binding);
        }
        Ok(())
    }
}
