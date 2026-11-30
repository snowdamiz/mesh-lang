//! Application-entry proof declarations used when a test replaces the native entry.
use super::*;
use std::sync::Arc;

pub(super) const ENTRY_NAMESPACE: &str = "MeshApplicationEntry";

pub(super) struct NativeModel {
    pub(super) families: Vec<(String, verify_proof::FamilyDeclaration)>,
    pub(super) source: String,
    pub(super) symbols: render::NativeImports,
}

#[derive(Default)]
pub(crate) struct EntryLogic {
    imports: BTreeMap<String, Import>,
    specifications: BTreeMap<String, (Declaration, Location)>,
    proofs: BTreeMap<String, (Declaration, Location)>,
    sources: BTreeMap<String, SourceFile>,
    native: Option<Arc<NativeModel>>,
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
        let mut paths = BTreeMap::new();
        for (relative, file) in &entry.sources {
            paths.insert(relative.clone(), portable_path(file.path())?);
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
            if let Some(original) = paths.get(&location.path) {
                location.path.clone_from(original);
            }
        }
        entry.sources = entry
            .sources
            .into_iter()
            .map(|(relative, file)| (paths[&relative].clone(), file))
            .collect();
        let mut imports = entry
            .imports
            .iter()
            .filter(|(_, import)| from_entry(import))
            .peekable();
        if imports.peek().is_some() {
            let mut native = Program::native_model(project, checked, modules, signatures, imports)?;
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
            let mut registries = BTreeMap::new();
            for (name, symbol) in &mut native.symbols.names {
                qualify(symbol);
                let import = entry.imports.get_mut(name).expect("compiled entry import");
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
            for constructor in native.symbols.constructors.values_mut() {
                qualify(&mut constructor.symbol);
                if let Some(alias) = &mut constructor.term_alias {
                    qualify(alias);
                }
            }
            entry.native = Some(Arc::new(native));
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
