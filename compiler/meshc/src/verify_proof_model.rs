//! Admit checked executable raw MIR into a typed model with a Lean reference adapter.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

use mesh_codegen::mir::lower::LoweredSignature;
use mesh_codegen::mir::types::{mangle_type_name, resolve_type};
use mesh_codegen::mir::{
    sum_type_base, BinOp, MirExpr, MirFunction, MirLiteral, MirMatchArm, MirModule, MirPattern,
    MirSourceId, MirSourceSpan, MirType, UnaryOp,
};
use mesh_common::module_graph::ModuleId;
use mesh_parser::ast::item::Item;
use mesh_pkg::project::{DirectPathContextOwner, ProjectData};
use mesh_typeck::ty::{NatIndex, Ty, TyCon, TyVar};
use mesh_typeck::{TypeRegistry, VariantFieldInfo};
use sha2::{Digest, Sha256};

use crate::verify_solver::EncodingError;

pub(super) struct KernelModel {
    pub definitions: String,
    pub parameter_types: Vec<String>,
    // IDs into the originating session, not names in the reference artifact.
    pub(super) actual: DefinitionId,
    pub(super) expected: DefinitionId,
    pub(super) parameter_models: Vec<ModelType>,
}

/// Successfully admitted contextual roots and their checked types.
/// The caller must retain the originating session; this is not proof evidence.
pub(crate) struct AdmittedContextualResult {
    pub(super) model: KernelModel,
    pub(super) result: ModelType,
    pub(super) premise: Option<DefinitionId>,
    pub(crate) digest: [u8; 32],
    pub(super) selected: BTreeSet<String>,
}

/// A concrete source-to-MIR binding, not a proof model or evidence.
#[derive(Clone, Copy)]
pub(crate) struct CheckedContextualResult<'a> {
    selected: &'a TypeRegistry,
    cross_module: bool,
    actual: CheckedCallee<'a>,
    expected: CheckedCallee<'a>,
    premise: Option<CheckedCallee<'a>>,
    owner_module: &'a MirModule,
    expected_module: &'a MirModule,
}

/// Symbols whose native calls or argument ABI can change if a project
/// declaration shadows them. Validate these before translating a project.
pub(super) const TRUSTED_BUILTINS: &[&str] = &[
    "mesh_gc_alloc_actor",
    "mesh_list_new",
    "mesh_list_from_array",
    "mesh_list_concat",
    "mesh_list_length",
    "mesh_list_head",
    "mesh_list_tail",
    "__mesh_make_tuple",
    "mesh_tuple_first",
    "mesh_tuple_second",
    "mesh_tuple_nth",
    "mesh_tuple_size",
];

#[cfg(test)]
pub(super) fn translate(
    target: &MirFunction,
    expected: &MirFunction,
    signature: &Ty,
) -> Result<KernelModel, EncodingError> {
    let registry = TypeRegistry::default();
    ModelSession::new(&[], &[]).translate(
        target,
        &registry,
        CheckedCallee {
            function: expected,
            registry: &registry,
            signature,
            lowering: None,
        },
    )
}

#[cfg(test)]
pub(super) fn translate_definition(
    function: &MirFunction,
    signature: &Ty,
    symbol: &str,
) -> Result<String, EncodingError> {
    ModelSession::new(&[], &[]).definition(function, signature, &TypeRegistry::default(), symbol)
}

/// Source ownership comes from the checked project's declarations, including
/// private declarations. Imported copies in registries have no owner ID.
/// This is an ambiguity check. The caller resolves names and visibility in
/// each source's checked scope before handing its types to the model.
pub(crate) struct NominalDeclaration<'a> {
    pub name: String,
    pub registry: &'a TypeRegistry,
}

/// The source-selected nominal owner, independently checked against the
/// project's declaration inventory, checked registry, and defining MIR.
pub(crate) struct ContextualNominalOwner<'a> {
    pub id: ModuleId,
    pub module: &'a str,
    pub dependency: Option<&'a DirectPathContextOwner>,
    pub registry: &'a TypeRegistry,
}

/// One uniquely resolved top-level MIR body and its exact checked signature.
#[derive(Clone, Copy)]
pub(crate) struct CheckedCallee<'a> {
    pub function: &'a MirFunction,
    pub signature: &'a Ty,
    pub registry: &'a TypeRegistry,
    pub lowering: Option<&'a LoweredSignature>,
}

impl<'a> CheckedCallee<'a> {
    fn checked_lowering(self) -> Result<Option<&'a LoweredSignature>, EncodingError> {
        if self.lowering.is_some_and(|entry| {
            entry.symbol != self.function.name || &entry.signature != self.signature
        }) {
            return Err(format!("conflicting checked binding for `{}`", self.function.name).into());
        }
        Ok(self.lowering)
    }
}

#[derive(Clone)]
struct Helper {
    definition: DefinitionId,
    symbol: String,
    params: Vec<ModelType>,
    result: ModelType,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefinitionScope {
    Project,
    StandaloneLaw,
    Parametric,
}

/// Package and module names, never filesystem paths or session ordinals.
struct ModuleOwner {
    package: String,
    module: String,
    local_context: bool,
}

struct ProjectOwners {
    modules: Vec<Result<ModuleOwner, String>>,
    lowering_order: Vec<ModuleId>,
    nominals: BTreeMap<String, Option<ModuleId>>,
    direct_path_context_owners: Vec<Option<DirectPathContextOwner>>,
}

impl ProjectOwners {
    fn new(project: &ProjectData, package: &str) -> Self {
        let modules = project
            .graph
            .modules
            .iter()
            .map(|module| {
                // Source discovery records the owning dependency root even
                // for inline modules. Paths and nearest manifests are not
                // authoritative ownership metadata.
                let package = if let Some(owner) = project.direct_path_context_owner(module.id) {
                    owner.package.clone()
                } else if let Some(root) = &module.dependency_root {
                    mesh_pkg::manifest::Manifest::from_file(&root.join("mesh.toml"))
                        .map_err(|error| crate::diagnostic_reason(&error))?
                        .package
                        .name
                } else {
                    package.to_owned()
                };
                Ok(ModuleOwner {
                    package,
                    module: module.name.clone(),
                    local_context: module.dependency_root.is_none()
                        && !module.path.is_absolute()
                        && !module.is_entry,
                })
            })
            .collect();
        let mut nominals = BTreeMap::new();
        for &id in &project.compilation_order {
            for item in project.module_parses[id.0 as usize].tree().items() {
                let name = match item {
                    Item::StructDef(record) => record.name(),
                    Item::SumTypeDef(sum) => sum.name(),
                    _ => continue,
                };
                if let Some(name) = name.and_then(|name| name.text()) {
                    nominals
                        .entry(name)
                        .and_modify(|owner| *owner = None)
                        .or_insert(Some(id));
                }
            }
        }
        Self {
            modules,
            lowering_order: project.compilation_order.clone(),
            nominals,
            direct_path_context_owners: project
                .graph
                .modules
                .iter()
                .map(|module| project.direct_path_context_owner(module.id).cloned())
                .collect(),
        }
    }

    fn module(&self, id: ModuleId) -> Result<&ModuleOwner, EncodingError> {
        self.modules
            .get(id.0 as usize)
            .ok_or("missing project model module owner")?
            .as_ref()
            .map_err(|reason| EncodingError::from(reason.clone()))
    }
}

struct ParametricBinding {
    module: ModuleId,
    /// Checked rigid aliases and native variants, respectively, in symbol order.
    rigid: Vec<(String, Ty)>,
    native: Vec<(String, Ty)>,
}

/// Project identity extends the canonical structural digest. The additional
/// specialization signatures are not executable terms (in particular an
/// indexed native variant may still have erased Nat inference variables).
struct ProjectIdentity<'a> {
    owners: Option<&'a ProjectOwners>,
    hash: Sha256,
    remaining: usize,
}

impl ProjectIdentity<'_> {
    fn number(&mut self, value: usize) {
        self.hash.update((value as u64).to_le_bytes());
    }

    fn field(&mut self, value: &str) {
        self.number(value.len());
        self.hash.update(value.as_bytes());
    }

    fn tag(&mut self, tag: u8) {
        self.hash.update([tag]);
    }

    fn owner(&mut self, owner: &ModuleOwner) {
        self.field(&owner.package);
        self.field(&owner.module);
    }

    fn variants(
        &mut self,
        variants: &[(String, Ty)],
        rigid: &[String],
    ) -> Result<(), EncodingError> {
        self.number(variants.len());
        for (symbol, signature) in variants {
            self.field(symbol);
            self.signature(signature, rigid, &mut Vec::new(), 0)?;
        }
        Ok(())
    }

    fn signature(
        &mut self,
        ty: &Ty,
        rigid: &[String],
        variables: &mut Vec<TyVar>,
        depth: usize,
    ) -> Result<(), EncodingError> {
        if depth >= 64 || self.remaining == 0 {
            return Err("project specialization identity budget exceeded".into());
        }
        self.remaining -= 1;
        match ty {
            Ty::Con(head) => {
                if head.indexed_origin.is_none() {
                    if let Some(position) = rigid.iter().position(|name| name == &head.name) {
                        self.tag(0);
                        self.number(position);
                        return Ok(());
                    }
                }
                self.tag(1);
                self.field(&head.name);
                self.tag(u8::from(head.indexed_origin.is_some()));
                if let Some(origin) = &head.indexed_origin {
                    self.field(origin);
                }
                // Some verified aliases can name a concrete type that does
                // not occur in the root template. Bind those owners as well.
                let nominal_owner = self
                    .owners
                    .and_then(|owners| owners.nominals.get(&head.name).map(|id| (owners, *id)));
                self.tag(u8::from(nominal_owner.is_some()));
                if let Some((owners, id)) = nominal_owner {
                    let id = id.ok_or("ambiguous checked specialization nominal owner")?;
                    self.owner(owners.module(id)?);
                }
            }
            Ty::Nat(index) => {
                self.tag(2);
                let (leaf, successors) = index_parts(index)?;
                match leaf {
                    NatIndex::Literal(value) => {
                        self.tag(0);
                        self.hash
                            .update((u128::from(*value) + successors).to_le_bytes());
                    }
                    NatIndex::Parameter(name) => {
                        self.tag(1);
                        let position = rigid
                            .iter()
                            .position(|parameter| parameter == name)
                            .ok_or("unbound specialization index parameter")?;
                        self.number(position);
                        self.hash.update(successors.to_le_bytes());
                    }
                    NatIndex::Variable(var) => {
                        self.tag(2);
                        let position = variables
                            .iter()
                            .position(|previous| previous == var)
                            .unwrap_or_else(|| {
                                variables.push(*var);
                                variables.len() - 1
                            });
                        self.number(position);
                        self.hash.update(successors.to_le_bytes());
                    }
                    NatIndex::Succ(_) => unreachable!("index_parts removes successors"),
                }
            }
            Ty::Fun(params, result) => {
                self.tag(3);
                self.number(params.len());
                for param in params {
                    self.signature(param, rigid, variables, depth + 1)?;
                }
                self.signature(result, rigid, variables, depth + 1)?;
            }
            Ty::App(head, args) => {
                self.tag(4);
                self.signature(head, rigid, variables, depth + 1)?;
                self.number(args.len());
                for arg in args {
                    self.signature(arg, rigid, variables, depth + 1)?;
                }
            }
            Ty::Tuple(fields) => {
                self.tag(5);
                self.number(fields.len());
                for field in fields {
                    self.signature(field, rigid, variables, depth + 1)?;
                }
            }
            Ty::Never => self.tag(6),
            Ty::Var(_) => return Err("unresolved specialization runtime type".into()),
        }
        Ok(())
    }
}

/// One Lean artifact's shared nominal declarations. Registries must come from
/// the checked contexts that produced the types and functions being encoded.
/// The caller checks native function resolution and builtin shadowing before
/// importing any body.
pub(crate) struct ModelSession<'a> {
    #[cfg(test)]
    guarded_probe: bool,
    #[cfg(test)]
    guarded_flow_probe: bool,
    #[cfg(test)]
    guarded_tuple_probe: bool,
    #[cfg(test)]
    guarded_sum_probe: bool,
    modules: &'a [MirModule],
    declarations: &'a [NominalDeclaration<'a>],
    nominals: BTreeMap<String, NominalDef>,
    families: BTreeMap<String, CheckedNominal>,
    active_families: Vec<String>,
    prelude: String,
    family_parts: Vec<(String, usize)>,
    callees: BTreeMap<&'a str, CheckedCallee<'a>>,
    active_functions: Vec<String>,
    helpers: BTreeMap<&'a str, Helper>,
    next_helper: usize,
    helper_definitions: String,
    definitions: Vec<Definition>,
    family_definitions: Vec<FamilyDefinition>,
    project_owners: Option<ProjectOwners>,
    parametric_bindings: BTreeMap<usize, ParametricBinding>,
}

impl<'a> ModelSession<'a> {
    pub(crate) fn new(
        modules: &'a [MirModule],
        declarations: &'a [NominalDeclaration<'a>],
    ) -> Self {
        Self {
            #[cfg(test)]
            guarded_probe: false,
            #[cfg(test)]
            guarded_flow_probe: false,
            #[cfg(test)]
            guarded_tuple_probe: false,
            #[cfg(test)]
            guarded_sum_probe: false,
            modules,
            declarations,
            nominals: BTreeMap::new(),
            families: BTreeMap::new(),
            active_families: Vec::new(),
            prelude: String::new(),
            family_parts: Vec::new(),
            callees: BTreeMap::new(),
            active_functions: Vec::new(),
            helpers: BTreeMap::new(),
            next_helper: 0,
            helper_definitions: String::new(),
            definitions: Vec::new(),
            family_definitions: Vec::new(),
            project_owners: None,
            parametric_bindings: BTreeMap::new(),
        }
    }

    pub(crate) fn with_callees(mut self, callees: BTreeMap<&'a str, CheckedCallee<'a>>) -> Self {
        self.callees = callees;
        self
    }

    /// Attach exact owners from the checked project, in lowering order. The
    /// reference path does not require the additional project replay identity.
    pub(crate) fn with_project_owners(mut self, project: &ProjectData, package: &str) -> Self {
        self.project_owners = Some(ProjectOwners::new(project, package));
        self
    }

    /// Retain the identities of the variant signatures whose correspondence
    /// to the template was checked by the caller. The normalized template
    /// signature and each variant signature together determine its substitution.
    pub(crate) fn bind_parametric_owner(
        &mut self,
        id: DefinitionId,
        module: ModuleId,
        rigid: &[(&MirFunction, &LoweredSignature)],
        native: &[(&MirFunction, &LoweredSignature)],
    ) {
        if self.project_owners.is_none() {
            return;
        }
        let definition = &self.definitions[id.0];
        let collect = |entries: &[(&MirFunction, &LoweredSignature)], aliases_only: bool| {
            let mut variants = entries
                .iter()
                .filter(|(_, entry)| {
                    !aliases_only || definition.recursive_aliases.contains(&entry.symbol)
                })
                .map(|(_, entry)| (entry.symbol.clone(), entry.signature.clone()))
                .collect::<Vec<_>>();
            variants.sort_by(|a, b| a.0.cmp(&b.0));
            variants
        };
        self.parametric_bindings.insert(
            id.0,
            ParametricBinding {
                module,
                rigid: collect(rigid, true),
                native: collect(native, false),
            },
        );
    }

    /// Successfully admitted definitions, in dependency order. IDs are session-local
    /// positions, not printed Lean names; recursion refers to the containing definition.
    /// Earlier successful dependencies may remain even after a later extraction
    /// error. Only use this model for a successfully admitted obligation.
    /// This is extraction output, not independently checked proof evidence.
    pub(crate) fn definitions(&self) -> &[Definition] {
        &self.definitions
    }

    /// Admitted family signatures in reference declaration order. A nominal
    /// constructor's ordinal indexes the corresponding family's constructors.
    pub(crate) fn family_definitions(&self) -> &[FamilyDefinition] {
        &self.family_definitions
    }

    /// Session-local structural identity of the admitted executable environment.
    /// Roots must be supplied in obligation order. This does not establish
    /// project-bound replay freshness or independently validate the model.
    pub(crate) fn canonical_digest(
        &self,
        roots: &[DefinitionId],
    ) -> Result<[u8; 32], EncodingError> {
        #[cfg(test)]
        if self.guarded_probe {
            return Err("guarded contextual probe has no production model digest".into());
        }
        canonical_model_digest(self.family_definitions(), self.definitions(), roots)
    }

    /// Project replay additionally binds the checked package/module owners
    /// of admitted families, bodies, and verified specialization groups.
    /// Source spans and file ordinals are not part of this identity.
    pub(crate) fn project_model_digest(
        &self,
        roots: &[DefinitionId],
    ) -> Result<[u8; 32], EncodingError> {
        self.project_model_digest_in_domain(b"mesh-project-proof-model-v2\0", || {
            self.canonical_digest(roots)
        })
    }

    fn project_model_digest_in_domain(
        &self,
        domain: &[u8],
        executable_digest: impl FnOnce() -> Result<[u8; 32], EncodingError>,
    ) -> Result<[u8; 32], EncodingError> {
        let owners = self
            .project_owners
            .as_ref()
            .ok_or("missing checked project model owners")?;
        if owners.lowering_order.len() != self.modules.len() {
            return Err("project model lowering order disagrees with checked project".into());
        }
        let mut encoder = ProjectIdentity {
            owners: Some(owners),
            hash: Sha256::new(),
            remaining: 200_000,
        };
        encoder.hash.update(domain);
        encoder.hash.update(executable_digest()?);
        encoder.number(self.family_definitions.len());
        for family in &self.family_definitions {
            let id = owners
                .nominals
                .get(&family.name)
                .copied()
                .flatten()
                .ok_or_else(|| {
                    format!(
                        "missing unique project model owner for nominal `{}`",
                        family.name
                    )
                })?;
            encoder.owner(owners.module(id)?);
            encoder.field(&family.name);
        }
        encoder.number(self.definitions.len());
        for (index, definition) in self.definitions.iter().enumerate() {
            match definition.scope {
                DefinitionScope::StandaloneLaw => {
                    encoder.tag(0);
                    continue;
                }
                DefinitionScope::Project => {
                    encoder.tag(1);
                    let callee = self
                        .callees
                        .get(definition.native_symbol.as_str())
                        .ok_or_else(|| {
                            format!(
                                "missing checked project model body `{}`",
                                definition.native_symbol
                            )
                        })?;
                    let lowering = callee
                        .checked_lowering()?
                        .ok_or("missing checked project model signature")?;
                    let mut module_indices =
                        self.modules
                            .iter()
                            .enumerate()
                            .filter_map(|(index, module)| {
                                module
                                    .functions
                                    .iter()
                                    .any(|function| std::ptr::eq(function, callee.function))
                                    .then_some(index)
                            });
                    let index = module_indices
                        .next()
                        .ok_or("missing checked project model body owner")?;
                    if module_indices.next().is_some() {
                        return Err("ambiguous checked project model body owner".into());
                    }
                    encoder.owner(owners.module(owners.lowering_order[index])?);
                    encoder.field(&lowering.source_name);
                    encoder.field(&lowering.symbol);
                }
                DefinitionScope::Parametric => {
                    encoder.tag(2);
                    let binding = self
                        .parametric_bindings
                        .get(&index)
                        .ok_or("missing checked parametric project model binding")?;
                    let source = definition
                        .checked_source
                        .as_ref()
                        .ok_or("missing checked parametric project model source")?;
                    encoder.owner(owners.module(binding.module)?);
                    encoder.field(&source.name);
                    encoder.field(&definition.native_symbol);
                    encoder.variants(&binding.rigid, &definition.rigid_parameters)?;
                    encoder.variants(&binding.native, &[])?;
                }
            }
        }
        Ok(encoder.hash.finalize().into())
    }

    /// Concrete instances whose declared native layout has been checked. The
    /// cache keys are extraction implementation details, not replay identities.
    #[cfg(test)]
    pub(crate) fn nominal_instances(&self) -> impl Iterator<Item = &NominalDef> {
        self.nominals.values()
    }

    /// Get a resolved helper's identity without interpreting its reference name.
    pub(crate) fn import_definition(&mut self, name: &str) -> Result<DefinitionId, EncodingError> {
        Ok(self.helper(name, 0)?.definition)
    }

    /// Prepend this once, after translating every import in the artifact.
    pub(crate) fn prelude(&self) -> &str {
        &self.prelude
    }

    pub(crate) fn into_families(mut self) -> Vec<FamilyDeclaration> {
        let mut start = 0;
        self.family_parts
            .into_iter()
            .map(|(name, end)| {
                let source = self.prelude[start..end].to_owned();
                start = end;
                let checked = self
                    .families
                    .remove(&name)
                    .expect("a rendered family is checked");
                FamilyDeclaration {
                    name,
                    source,
                    checked,
                }
            })
            .collect()
    }

    /// Append after the type prelude and before the requested definitions.
    pub(crate) fn helper_definitions(&self) -> &str {
        &self.helper_definitions
    }

    /// Resolve explicit imports through the same cache as calls from checked code.
    pub(crate) fn import(&mut self, name: &str) -> Result<String, EncodingError> {
        let id = self.import_definition(name)?;
        Ok(self.definitions[id.0].display_name.clone())
    }

    /// Render the checked type, including arguments to a generic family.
    pub(crate) fn source_type(
        &mut self,
        ty: &Ty,
        registry: &TypeRegistry,
    ) -> Result<String, EncodingError> {
        Ok(self.checked_type(ty, registry)?.lean())
    }

    /// Admit a checked source type with its exact native layout where applicable.
    pub(crate) fn checked_type(
        &mut self,
        ty: &Ty,
        registry: &TypeRegistry,
    ) -> Result<ModelType, EncodingError> {
        TypeScope::new(self, registry).source(ty)
    }

    /// Validate the native nominal layouts used by an indexed specialization.
    /// Its checked Nat variables remain distinct even though native code erases
    /// them. Other nominal instances in the specialization need the same ABI
    /// checks as the indexed ones.
    pub(crate) fn validate_indexed_native_layouts(
        &mut self,
        entry: &LoweredSignature,
        registry: &TypeRegistry,
    ) -> Result<(), EncodingError> {
        fn rigid_index_name(var: TyVar) -> String {
            format!("\0mesh_layout_index_{}", var.0)
        }

        fn rigid_indices(ty: &Ty) -> Ty {
            match ty {
                Ty::Nat(index) => Ty::Nat(index.map_leaf(|leaf| match leaf {
                    NatIndex::Variable(var) => NatIndex::Parameter(rigid_index_name(*var)),
                    _ => leaf.clone(),
                })),
                _ => ty.map_parts(rigid_indices),
            }
        }

        let mut expressions: Vec<_> = entry.expression_types.iter().collect();
        expressions.sort_unstable_by_key(|(range, _)| (range.start(), range.end()));
        let mut pending: Vec<_> = std::iter::once((&entry.signature, 0))
            .chain(expressions.into_iter().map(|(_, ty)| (ty, 0)))
            .collect();
        let mut instances = Vec::new();
        let mut parameters = BTreeSet::new();
        while let Some((ty, depth)) = pending.pop() {
            if depth >= 64 {
                return Err("native indexed layout source type depth exceeded".into());
            }
            if ty.con().is_some_and(|con| {
                con.indexed_origin.is_some()
                    || registry.sum_type_defs.contains_key(&con.name)
                    || registry.struct_defs.contains_key(&con.name)
            }) {
                instances.push(ty);
            }
            match ty {
                Ty::App(_, args) => pending.extend(args.iter().map(|arg| (arg, depth + 1))),
                Ty::Nat(index) => {
                    if let NatIndex::Variable(var) = index_parts(index)?.0 {
                        parameters.insert(rigid_index_name(*var));
                    }
                }
                _ => pending.extend(ty.parts().map(|part| (part, depth + 1))),
            }
        }
        let parameters: Vec<_> = parameters.into_iter().collect();
        let mut scope = TypeScope::new(self, registry);
        scope.parameters = &parameters;
        scope.rigid_kinds = vec![ParameterKind::Nat; parameters.len()];
        for ty in instances {
            scope
                .source(&rigid_indices(ty))?
                .require_mir(&resolve_type(ty, registry))?;
        }
        Ok(())
    }

    /// Expose each feasible constructor's spelling, Lean symbol, and explicit fields.
    #[cfg(test)]
    pub(crate) fn nominal_constructors(
        &mut self,
        ty: &Ty,
        registry: &TypeRegistry,
    ) -> Result<Vec<(String, String, Vec<String>)>, EncodingError> {
        let (_, constructors) = self.checked_nominal_constructors(ty, registry)?;
        Ok(constructors
            .into_iter()
            .map(|(name, reference, fields)| (name, reference.lean(), fields))
            .collect())
    }

    /// Admit the concrete nominal and return only its feasible constructors.
    /// Ordinals are the original checked family ordinals, not positions in the
    /// filtered list (an impossible indexed constructor still owns its tag).
    pub(crate) fn checked_nominal_constructors(
        &mut self,
        ty: &Ty,
        registry: &TypeRegistry,
    ) -> Result<(ModelType, Vec<(String, ConstructorRef, Vec<String>)>), EncodingError> {
        let model = self.checked_type(ty, registry)?;
        let ModelType::Nominal(ty) = &model else {
            return Err("kernel model constructors require a checked nominal type".into());
        };
        let constructors = self.nominals[&ty.key]
            .constructors
            .iter()
            .enumerate()
            .filter_map(|(index, ctor)| {
                let fields = ctor.values.as_ref()?.iter().map(ModelType::lean).collect();
                Some((
                    ctor.name.clone(),
                    ConstructorRef {
                        family: ty.head.clone(),
                        ordinal: index,
                        display_family: ty.family.clone(),
                    },
                    fields,
                ))
            })
            .collect();
        Ok((model, constructors))
    }

    /// Sum constructors use their checked spelling. A struct uses "mk".
    #[cfg(test)]
    pub(crate) fn constructor(
        &mut self,
        ty: &Ty,
        registry: &TypeRegistry,
        variant: &str,
    ) -> Result<String, EncodingError> {
        let ModelType::Nominal(ty) = TypeScope::new(self, registry).source(ty)? else {
            return Err("kernel model constructor requires a checked nominal type".into());
        };
        let (symbol, _) = self.nominals[&ty.key].constructor(variant)?;
        Ok(symbol.lean())
    }

    /// Return the Lean family and its constructors in checked declaration order.
    #[cfg(test)]
    pub(crate) fn nominal_family(
        &mut self,
        name: &str,
        registry: &TypeRegistry,
    ) -> Result<(String, Vec<(String, String)>), EncodingError> {
        let (family, _, constructors) = self.checked_nominal_family(name, registry)?;
        Ok((
            family,
            constructors
                .into_iter()
                .map(|(name, reference)| (name, reference.lean()))
                .collect(),
        ))
    }

    /// Admit an unapplied family, retaining its exact checked source identity
    /// and all constructor identities independently of reference aliases.
    pub(crate) fn checked_nominal_family(
        &mut self,
        name: &str,
        registry: &TypeRegistry,
    ) -> Result<(String, TyCon, Vec<(String, ConstructorRef)>), EncodingError> {
        let family = TypeScope::new(self, registry).load_family(name)?;
        let checked = &self.families[name];
        let mut head = TyCon::new(name);
        head.indexed_origin = checked.origin.clone().map(std::sync::Arc::new);
        let constructors = checked
            .constructors
            .iter()
            .enumerate()
            .map(|(index, ctor)| {
                (
                    ctor.name.clone(),
                    ConstructorRef {
                        family: head.clone(),
                        ordinal: index,
                        display_family: family.clone(),
                    },
                )
            })
            .collect();
        let family = if checked.reorders_arguments() {
            format!("{family}_source")
        } else {
            family
        };
        Ok((family, head, constructors))
    }

    /// Encode a raw lowering at the caller-supplied rigid Type and Nat parameters.
    /// Lean binders follow the given parameter order. The caller checks the
    /// template's correspondence with each native specialization.
    #[cfg(test)]
    pub(crate) fn parametric_definition(
        &mut self,
        function: &MirFunction,
        entry: &LoweredSignature,
        registry: &TypeRegistry,
        parameters: &[String],
        emitted: &str,
    ) -> Result<String, EncodingError> {
        self.encode_parametric(function, entry, registry, parameters, emitted, None)
            .map(|(_, rendered)| rendered)
    }

    /// The caller must establish that each alias is a checked variant of this
    /// same declaration and has the corresponding executable recursive body.
    #[cfg(test)]
    pub(crate) fn parametric_definition_with_recursive_aliases(
        &mut self,
        function: &MirFunction,
        entry: &LoweredSignature,
        registry: &TypeRegistry,
        parameters: &[String],
        emitted: &str,
        recursive_aliases: &HashSet<String>,
    ) -> Result<String, EncodingError> {
        self.checked_parametric_definition_with_recursive_aliases(
            function,
            entry,
            registry,
            parameters,
            emitted,
            recursive_aliases,
        )
        .map(|(_, rendered)| rendered)
    }

    /// Return the session-local identity of the admitted rigid template
    /// alongside its unchanged reference rendering. As above, correspondence
    /// with native specializations and recursive aliases is the caller's duty.
    pub(crate) fn checked_parametric_definition_with_recursive_aliases(
        &mut self,
        function: &MirFunction,
        entry: &LoweredSignature,
        registry: &TypeRegistry,
        parameters: &[String],
        emitted: &str,
        recursive_aliases: &HashSet<String>,
    ) -> Result<(DefinitionId, String), EncodingError> {
        self.encode_parametric(
            function,
            entry,
            registry,
            parameters,
            emitted,
            (!recursive_aliases.is_empty()).then_some(recursive_aliases),
        )
    }

    fn encode_parametric(
        &mut self,
        function: &MirFunction,
        entry: &LoweredSignature,
        registry: &TypeRegistry,
        parameters: &[String],
        emitted: &str,
        recursive_aliases: Option<&HashSet<String>>,
    ) -> Result<(DefinitionId, String), EncodingError> {
        (|| {
            if entry.symbol != function.name {
                return Err("conflicting checked binding for the rigid MIR template".into());
            }
            if parameters.is_empty()
                || parameters.iter().any(|name| !name.starts_with('\0'))
                || parameters.iter().collect::<BTreeSet<_>>().len() != parameters.len()
            {
                return Err("invalid rigid kernel model parameters".into());
            }
            let mut scope = TypeScope::new(self, registry);
            scope.parameters = parameters;
            scope.rigid_kinds = rigid_parameter_kinds(&entry.signature, parameters)?;
            scope.recursive_aliases = recursive_aliases;
            let (params, result) = scope.signature(&entry.signature)?;
            Encoder::define(
                function,
                emitted,
                &entry.signature,
                &params,
                &result,
                &mut scope,
                0,
                DefinitionScope::Parametric,
                Some(entry),
            )
            .map(|definition| {
                let id = DefinitionId(scope.session.definitions.len());
                (id, scope.session.record_definition(definition))
            })
        })()
        .map_err(|mut error: EncodingError| {
            error.location = error.location.or(function.body.source_span());
            error
        })
    }

    #[cfg(test)]
    pub(crate) fn definition(
        &mut self,
        function: &MirFunction,
        signature: &Ty,
        registry: &TypeRegistry,
        symbol: &str,
    ) -> Result<String, EncodingError> {
        self.checked_definition(
            function,
            signature,
            registry,
            symbol,
            DefinitionScope::Project,
            None,
        )
        .map(|(definition, _)| definition)
        .map_err(|mut error| {
            error.location = error.location.or(function.body.source_span());
            error
        })
    }

    fn checked_definition(
        &mut self,
        function: &MirFunction,
        signature: &Ty,
        registry: &TypeRegistry,
        symbol: &str,
        definition_scope: DefinitionScope,
        law_lowering: Option<&LoweredSignature>,
    ) -> Result<(String, Vec<ModelType>), EncodingError> {
        let lowering = if definition_scope == DefinitionScope::Project {
            self.callees
                .get(function.name.as_str())
                .map(|callee| {
                    if !std::ptr::eq(callee.function, function) || callee.signature != signature {
                        return Err(EncodingError::from(format!(
                            "conflicting checked binding for `{}`",
                            function.name
                        )));
                    }
                    callee.checked_lowering()
                })
                .transpose()?
                .flatten()
        } else {
            law_lowering
        };
        let (params, result) = TypeScope::new(self, registry).signature(signature)?;
        let definition = self.encode_function(
            function,
            registry,
            symbol,
            signature,
            &params,
            &result,
            0,
            definition_scope,
            lowering,
        )?;
        Ok((definition, params))
    }

    fn encode_function(
        &mut self,
        function: &MirFunction,
        registry: &TypeRegistry,
        symbol: &str,
        signature: &Ty,
        params: &[ModelType],
        result: &ModelType,
        depth: usize,
        definition_scope: DefinitionScope,
        lowering: Option<&LoweredSignature>,
    ) -> Result<String, EncodingError> {
        self.active_functions.push(function.name.clone());
        let mut scope = TypeScope::new(self, registry);
        let definition = Encoder::define(
            function,
            symbol,
            signature,
            params,
            result,
            &mut scope,
            depth,
            definition_scope,
            lowering,
        );
        self.active_functions.pop();
        definition.map(|definition| self.record_definition(definition))
    }

    fn record_definition(&mut self, definition: Definition) -> String {
        #[cfg(test)]
        if self.guarded_probe {
            self.definitions.push(definition);
            return String::new();
        }
        let rendered = definition.lean();
        self.definitions.push(definition);
        rendered
    }

    fn helper(&mut self, name: &str, depth: usize) -> Result<Helper, EncodingError> {
        let Some((&symbol, &callee)) = self.callees.get_key_value(name) else {
            return Err(format!("unsupported MIR call to `{name}`: no unique checked body").into());
        };
        if callee.function.name != symbol {
            return Err(format!("MIR symbol disagrees with checked helper `{name}`").into());
        }
        if let Some(start) = self
            .active_functions
            .iter()
            .position(|active| active == name)
        {
            let cycle = self.active_functions[start..].join(" -> ");
            return Err(format!("cyclic kernel model helper calls: {cycle} -> {name}").into());
        }
        if let Some(helper) = self.helpers.get(symbol) {
            return Ok(helper.clone());
        }

        let helper = (|| {
            let (params, result) =
                TypeScope::new(self, callee.registry).signature(callee.signature)?;
            let emitted = format!("mesh_helper_{}", self.next_helper);
            self.next_helper += 1;
            let definition = self.encode_function(
                callee.function,
                callee.registry,
                &emitted,
                callee.signature,
                &params,
                &result,
                depth,
                DefinitionScope::Project,
                callee.checked_lowering()?,
            )?;
            self.helper_definitions.push_str(&definition);
            Ok(Helper {
                definition: DefinitionId(self.definitions.len() - 1),
                symbol: emitted,
                params,
                result,
            })
        })()
        .map_err(|mut error: EncodingError| {
            error.reason = format!("helper `{name}`: {}", error.reason);
            error.location = error.location.or(callee.function.body.source_span());
            error
        })?;
        self.helpers.insert(symbol, helper.clone());
        Ok(helper)
    }

    /// Validate the exact source binding and concrete native representations,
    /// without constructing any proof-model types. The expected module is
    /// deliberately outside the project MIR and must carry its own layouts.
    pub(crate) fn check_contextual_result<'b>(
        &self,
        owner_id: ModuleId,
        module_name: &str,
        package: &str,
        selected: &'b TypeRegistry,
        nominal_owners: &BTreeMap<String, ContextualNominalOwner<'_>>,
        actual: CheckedCallee<'b>,
        expected: CheckedCallee<'b>,
        premise: Option<CheckedCallee<'b>>,
        expected_module: &'b MirModule,
    ) -> Result<CheckedContextualResult<'b>, EncodingError>
    where
        'a: 'b,
    {
        self.check_contextual_result_impl(
            owner_id,
            module_name,
            package,
            selected,
            nominal_owners,
            actual,
            expected,
            premise,
            &[],
            expected_module,
        )
    }

    /// Check the same concrete nominal/source/MIR gate for a mixed law.
    /// Deliberately return no model-admission handle: helper calls cannot
    /// enter an authored proof or replay path through this entry point.
    pub(crate) fn check_contextual_helper_result<'b>(
        &self,
        owner_id: ModuleId,
        module_name: &str,
        package: &str,
        selected: &'b TypeRegistry,
        nominal_owners: &BTreeMap<String, ContextualNominalOwner<'_>>,
        actual: CheckedCallee<'b>,
        expected: CheckedCallee<'b>,
        helpers: &[CheckedCallee<'b>],
        expected_module: &'b MirModule,
    ) -> Result<(), EncodingError>
    where
        'a: 'b,
    {
        if helpers.is_empty() {
            return Err("missing checked contextual private helpers".into());
        }
        self.check_contextual_result_impl(
            owner_id,
            module_name,
            package,
            selected,
            nominal_owners,
            actual,
            expected,
            None,
            helpers,
            expected_module,
        )
        .map(|_| ())
    }

    fn check_contextual_result_impl<'b>(
        &self,
        owner_id: ModuleId,
        module_name: &str,
        package: &str,
        selected: &'b TypeRegistry,
        nominal_owners: &BTreeMap<String, ContextualNominalOwner<'_>>,
        actual: CheckedCallee<'b>,
        expected: CheckedCallee<'b>,
        premise: Option<CheckedCallee<'b>>,
        helpers: &[CheckedCallee<'b>],
        expected_module: &'b MirModule,
    ) -> Result<CheckedContextualResult<'b>, EncodingError>
    where
        'a: 'b,
    {
        let owners = self
            .project_owners
            .as_ref()
            .ok_or("missing contextual project owners")?;
        let owner = owners.module(owner_id)?;
        if owner.module != module_name
            || owner.package != package
            || !owner.local_context
            || owners.lowering_order.len() != self.modules.len()
        {
            return Err("contextual model project owner disagrees with checked binding".into());
        }
        let owner_index = owners
            .lowering_order
            .iter()
            .position(|id| *id == owner_id)
            .ok_or("missing contextual model owner MIR")?;
        let modules = self.modules;
        let owner_module = &modules[owner_index];
        let callee = self
            .callees
            .get(actual.function.name.as_str())
            .ok_or("missing actual contextual model callee")?;
        if !std::ptr::eq(callee.function, actual.function)
            || !std::ptr::eq(callee.registry, actual.registry)
            || callee.lowering != actual.lowering
            || !owner_module
                .functions
                .iter()
                .any(|f| std::ptr::eq(f, actual.function))
            || !expected_module
                .functions
                .iter()
                .any(|f| std::ptr::eq(f, expected.function))
            || self
                .modules
                .iter()
                .any(|module| std::ptr::eq(module, expected_module))
        {
            return Err("contextual model body owner disagrees with checked binding".into());
        }
        super::require_unambiguous_definition(
            std::slice::from_ref(expected_module),
            expected.function,
        )?;
        actual
            .checked_lowering()?
            .ok_or("missing actual contextual model signature")?;
        expected
            .checked_lowering()?
            .ok_or("missing expected contextual model signature")?;
        if actual.signature != expected.signature || actual.signature != callee.signature {
            return Err("contextual model signatures disagree".into());
        }

        if !self.definitions.is_empty() || !self.families.is_empty() || !self.nominals.is_empty() {
            return Err("contextual model admission requires a fresh session".into());
        }
        check_contextual_semantic_layouts(
            selected,
            actual.registry,
            expected.registry,
            premise.is_some(),
        )?;
        let names = contextual_nominal_names(selected);
        if names.len() != nominal_owners.len() {
            return Err("contextual nominal owner set disagrees with selection".into());
        }
        let mut defining_modules = BTreeMap::new();
        for &name in &names {
            let binding = nominal_owners
                .get(name)
                .ok_or("missing selected contextual nominal owner")?;
            let source_owner = owners.module(binding.id)?;
            let dependency = owners
                .direct_path_context_owners
                .get(binding.id.0 as usize)
                .ok_or("missing contextual dependency owner slot")?
                .as_ref();
            let package_agrees = match (binding.dependency, dependency) {
                (None, None) => source_owner.local_context && source_owner.package == package,
                (Some(bound), Some(current)) => {
                    !source_owner.local_context
                        && bound == current
                        && current.parent_package == package
                        && current.package == source_owner.package
                }
                _ => false,
            };
            if !package_agrees
                || source_owner.module != binding.module
                || owners.nominals.get(name) != Some(&Some(binding.id))
            {
                return Err(
                    format!("contextual nominal `{name}` has a different checked owner").into(),
                );
            }
            let mut declarations = self.declarations.iter().filter(|decl| decl.name == name);
            if !matches!(declarations.next(), Some(decl) if std::ptr::eq(decl.registry, binding.registry))
                || declarations.next().is_some()
            {
                return Err(format!(
                    "contextual nominal `{name}` has a different checked owner registry"
                )
                .into());
            }
            check_contextual_nominal_layout(name, selected, binding.registry)?;
            let index = owners
                .lowering_order
                .iter()
                .position(|id| *id == binding.id)
                .ok_or("missing contextual nominal defining module MIR")?;
            defining_modules.insert(name, &modules[index]);
        }

        if !helpers.is_empty() && premise.is_some() {
            return Err("mixed private helper and premise admission is unsupported".into());
        }
        let mut helper_symbols = BTreeSet::new();
        for helper in helpers {
            let bound = self
                .callees
                .get(helper.function.name.as_str())
                .ok_or("missing checked contextual private helper callee")?;
            let entry = helper
                .checked_lowering()?
                .ok_or("missing contextual private helper lowering")?;
            if !helper_symbols.insert(helper.function.name.as_str())
                || std::ptr::eq(helper.function, actual.function)
                || !std::ptr::eq(helper.registry, actual.registry)
                || !std::ptr::eq(bound.function, helper.function)
                || !std::ptr::eq(bound.registry, helper.registry)
                || bound.signature != helper.signature
                || bound.lowering != helper.lowering
                || entry.source_file != Some(MirSourceId(owner_id.0 as usize))
                || !owner_module
                    .functions
                    .iter()
                    .any(|f| std::ptr::eq(f, helper.function))
            {
                return Err(
                    "contextual private helper owner, identity or signature disagrees".into(),
                );
            }
        }

        if let Some(predicate) = premise {
            let bound = self
                .callees
                .get(predicate.function.name.as_str())
                .ok_or("missing checked premise model callee")?;
            let entry = predicate
                .checked_lowering()?
                .ok_or("missing checked premise lowering")?;
            let Ty::Fun(params, _) = actual.signature else {
                return Err("missing contextual target function signature".into());
            };
            if std::ptr::eq(predicate.function, actual.function)
                || !std::ptr::eq(predicate.registry, actual.registry)
                || !std::ptr::eq(bound.function, predicate.function)
                || !std::ptr::eq(bound.registry, predicate.registry)
                || bound.signature != predicate.signature
                || bound.lowering != predicate.lowering
                || entry.source_file != Some(MirSourceId(owner_id.0 as usize))
                || predicate.signature != &Ty::Fun(params.clone(), Box::new(Ty::bool()))
                || !owner_module
                    .functions
                    .iter()
                    .any(|f| std::ptr::eq(f, predicate.function))
            {
                return Err("checked premise model owner, identity or signature disagrees".into());
            }
        }
        check_contextual_representations_with_helpers(
            selected,
            actual,
            expected,
            premise,
            helpers,
            modules,
            owner_module,
            &defining_modules,
            nominal_owners,
            expected_module,
            self.declarations,
        )?;
        Ok(CheckedContextualResult {
            selected,
            cross_module: nominal_owners
                .values()
                .any(|binding| binding.id != owner_id),
            actual,
            expected,
            premise,
            owner_module,
            expected_module,
        })
    }

    /// Admit the actual predicate independently of the target's result type.
    /// No substitute result or evidence is constructed on an unsupported path.
    pub(crate) fn check_contextual_premise(
        &mut self,
        checked: &CheckedContextualResult<'_>,
    ) -> Result<Option<DefinitionId>, EncodingError> {
        if let Some(predicate) = checked.premise {
            let entry = predicate
                .checked_lowering()?
                .ok_or("missing checked premise lowering")?;
            let (params, result) =
                TypeScope::new(self, predicate.registry).signature(predicate.signature)?;
            let selected_names = contextual_nominal_names(checked.selected)
                .into_iter()
                .map(str::to_owned)
                .collect();
            if result != ModelType::Bool {
                return Err("checked premise model result is not Bool".into());
            }
            let id = self.import_definition(predicate.function.name.as_str())?;
            let def = &self.definitions[id.0];
            // The call-free predicate is imported first; no executable
            // dependency may appear ahead of it. An actual caller can
            // subsequently share this same cached checked definition.
            if id.0 != 0
                || self.definitions.len() != 1
                || def.scope != DefinitionScope::Project
                || def.native_symbol != predicate.function.name
                || &def.signature != predicate.signature
                || def.params != params
                || def.result != ModelType::Bool
                || !def.checked_source.as_ref().is_some_and(|source| {
                    source.name == entry.source_name
                        && source.file == entry.source_file
                        && source.start == u32::from(entry.declaration.start())
                        && source.end == u32::from(entry.declaration.end())
                })
            {
                return Err(
                    "admitted premise model signature, identity or dependencies disagree".into(),
                );
            }
            super::contextual::check_predicate(self, &selected_names, id)?;
            Ok(Some(id))
        } else {
            Ok(None)
        }
    }

    /// Extract a proof model only after the concrete semantic binding passed.
    pub(crate) fn admit_contextual_result(
        &mut self,
        checked: CheckedContextualResult<'_>,
    ) -> Result<AdmittedContextualResult, EncodingError> {
        #[cfg(test)]
        if self.guarded_probe {
            return Err("guarded contextual probe cannot enter proof admission".into());
        }
        self.extract_contextual_result(checked)
    }

    fn extract_contextual_result(
        &mut self,
        checked: CheckedContextualResult<'_>,
    ) -> Result<AdmittedContextualResult, EncodingError> {
        let CheckedContextualResult {
            selected,
            cross_module,
            actual,
            expected,
            premise,
            owner_module,
            expected_module,
        } = checked;
        if cross_module {
            return Err("cross-module nominal proof-model admission is unsupported".into());
        }
        check_contextual_nominal_layouts(
            selected,
            actual.registry,
            expected.registry,
            premise.is_some(),
        )?;
        let names = contextual_nominal_names(selected);
        for &name in &names {
            let ty = Ty::Con(TyCon::new(name));
            let actual_ty = TypeScope::new(self, actual.registry).source(&ty)?;
            let expected_ty = TypeScope::new(self, expected.registry).source(&ty)?;
            let ModelType::Nominal(nominal) = &actual_ty else {
                return Err(format!(
                    "contextual selection `{name}` did not resolve to a nominal model type"
                )
                .into());
            };
            if actual_ty != expected_ty {
                return Err(format!("contextual model types disagree for `{name}`").into());
            }
            // TypeScope already checked every real module which carries this
            // layout. Require the concrete defining module itself to carry it,
            // and check the isolated law's layout separately, including tags.
            let definition = &self.nominals[&nominal.key];
            definition.require_layout(std::slice::from_ref(owner_module))?;
            definition.require_layout(std::slice::from_ref(expected_module))?;
        }

        let actual_types = TypeScope::new(self, actual.registry).signature(actual.signature)?;
        let expected_types =
            TypeScope::new(self, expected.registry).signature(expected.signature)?;
        if actual_types != expected_types
            || actual_types
                .0
                .iter()
                .chain(std::iter::once(&actual_types.1))
                .any(|ty| !contextual_model_type(ty, &names))
        {
            return Err("typed contextual model signatures disagree or are unsupported".into());
        }
        let premise = self.check_contextual_premise(&checked)?;
        let selected_names = names.iter().map(|name| (*name).to_owned()).collect();
        let model = self.translate(actual.function, actual.registry, expected)?;
        let actual_def = &self.definitions[model.actual.0];
        let expected_def = &self.definitions[model.expected.0];
        if model.actual == model.expected
            || premise.is_some_and(|id| id.0 >= model.actual.0)
            || actual_def.params != actual_types.0
            || actual_def.result != actual_types.1
            || expected_def.params != expected_types.0
            || expected_def.result != expected_types.1
            || actual_def.scope != DefinitionScope::Project
            || expected_def.scope != DefinitionScope::StandaloneLaw
        {
            return Err("admitted contextual model signatures or scopes disagree".into());
        }
        // This first slice is restricted to the selected nominal families.
        // In particular an implementation's hidden families do not become
        // law context via the shared session's nominal cache.
        if self
            .families
            .keys()
            .any(|name| !names.contains(name.as_str()))
        {
            return Err("contextual model uses an unselected nominal family".into());
        }
        let mut roots = vec![model.actual, model.expected];
        roots.extend(premise);
        #[cfg(test)]
        let digest = if self.guarded_sum_probe {
            self.project_model_digest_in_domain(
                b"mesh-project-contextual-sum-flow-probe-v1\0",
                || {
                    ir::sum_flow_probe_model_digest(
                        self.family_definitions(),
                        self.definitions(),
                        &roots,
                    )
                },
            )?
        } else if self.guarded_tuple_probe {
            self.project_model_digest_in_domain(
                b"mesh-project-contextual-tuple-flow-probe-v1\0",
                || {
                    ir::tuple_flow_probe_model_digest(
                        self.family_definitions(),
                        self.definitions(),
                        &roots,
                    )
                },
            )?
        } else if self.guarded_flow_probe {
            self.project_model_digest_in_domain(
                b"mesh-project-contextual-checked-flow-probe-v1\0",
                || {
                    ir::flow_probe_model_digest(
                        self.family_definitions(),
                        self.definitions(),
                        &roots,
                    )
                },
            )?
        } else if self.guarded_probe {
            self.project_model_digest_in_domain(
                b"mesh-project-contextual-definedness-probe-v1\0",
                || ir::probe_model_digest(self.family_definitions(), self.definitions(), &roots),
            )?
        } else {
            self.project_model_digest(&roots)?
        };
        #[cfg(not(test))]
        let digest = self.project_model_digest(&roots)?;
        Ok(AdmittedContextualResult {
            model,
            result: actual_types.1,
            digest,
            premise,
            selected: selected_names,
        })
    }

    pub(super) fn translate(
        &mut self,
        actual: &MirFunction,
        actual_registry: &TypeRegistry,
        expected: CheckedCallee<'_>,
    ) -> Result<KernelModel, EncodingError> {
        let signature = expected.signature;
        let mut definitions = String::new();
        let mut parameter_types = Vec::new();
        let mut parameter_models = Vec::new();
        let mut roots = Vec::new();
        for (function, registry, symbol, label, definition_scope, lowering) in [
            (
                actual,
                actual_registry,
                "mesh_actual",
                "implementation",
                DefinitionScope::Project,
                None,
            ),
            (
                expected.function,
                expected.registry,
                "mesh_expected",
                "expected expression",
                DefinitionScope::StandaloneLaw,
                expected.checked_lowering()?,
            ),
        ] {
            let (definition, params) = self
                .checked_definition(
                    function,
                    signature,
                    registry,
                    symbol,
                    definition_scope,
                    lowering,
                )
                .map_err(|mut error| {
                    error.reason = format!("{label}: {}", error.reason);
                    error.location = error.location.or(function.body.source_span());
                    error
                })?;
            parameter_types = params.iter().map(ModelType::lean).collect();
            parameter_models = params;
            roots.push(DefinitionId(self.definitions.len() - 1));
            definitions.push_str(&definition);
        }
        Ok(KernelModel {
            definitions: format!(
                "{}{}{definitions}",
                self.prelude(),
                self.helper_definitions()
            ),
            parameter_types,
            parameter_models,
            actual: roots[0],
            expected: roots[1],
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NominalKind {
    Struct,
    Sum,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NominalType {
    pub(crate) head: TyCon,
    pub(crate) arguments: Vec<Ty>,
    pub(crate) model_arguments: Vec<ModelArgument>,
    pub(crate) abi_name: String,
    pub(crate) kind: NominalKind,
    pub(crate) family: String,
    pub(crate) key: String,
}

impl NominalType {
    fn source(&self) -> Ty {
        let head = Ty::Con(self.head.clone());
        if self.arguments.is_empty() {
            head
        } else {
            Ty::App(Box::new(head), self.arguments.clone())
        }
    }

    fn lean(&self) -> String {
        let mut ty = self.family.clone();
        if self.model_arguments.is_empty() {
            return ty;
        }
        for argument in &self.model_arguments {
            write!(ty, " ({})", argument.lean()).unwrap();
        }
        format!("({ty})")
    }

    fn mir(&self) -> MirType {
        match self.kind {
            NominalKind::Struct => MirType::Struct(self.abi_name.clone()),
            NominalKind::Sum => MirType::SumType(self.abi_name.clone()),
        }
    }
}

// Encode checked constructor identities and argument trees, ignoring
// display prefixes just as Ty equality does.
fn nominal_symbol(
    name: &str,
    origin: Option<&str>,
    args: &[Ty],
    parameters: &[String],
    depth: usize,
) -> Result<String, EncodingError> {
    fn write_name(output: &mut String, name: &str) {
        for byte in name.bytes() {
            write!(output, "{byte:02x}").unwrap();
        }
    }
    fn write_type(
        output: &mut String,
        ty: &Ty,
        parameters: &[String],
        depth: usize,
    ) -> Result<(), EncodingError> {
        if depth >= 64 {
            return Err("kernel model source type depth exceeded".into());
        }
        match ty {
            Ty::Con(con) => {
                if let Some(origin) = &con.indexed_origin {
                    output.push('i');
                    write_name(output, origin);
                    output.push('_');
                } else {
                    output.push('c');
                }
                write_name(output, &con.name);
                if let Some(index) = parameters.iter().position(|name| name == &con.name) {
                    write!(output, "p{index}").unwrap();
                }
                output.push('_');
            }
            Ty::Nat(index) => match IndexForm::read(index)? {
                IndexForm::Ground(value) => write!(output, "n{value}_").unwrap(),
                IndexForm::Rigid(name, successors) => {
                    write!(output, "s{successors}p").unwrap();
                    write_name(output, name);
                    if let Some(position) = parameters.iter().position(|param| param == name) {
                        write!(output, "p{position}").unwrap();
                    }
                    output.push('_');
                }
            },
            Ty::App(head, args) if matches!(head.as_ref(), Ty::Con(_)) => {
                write!(output, "a{}_", args.len()).unwrap();
                write_type(output, head, parameters, depth + 1)?;
                for arg in args {
                    write_type(output, arg, parameters, depth + 1)?;
                }
            }
            Ty::Tuple(fields) => {
                write!(output, "t{}_", fields.len()).unwrap();
                for field in fields {
                    write_type(output, field, parameters, depth + 1)?;
                }
            }
            _ => return Err(format!("unsupported kernel model type argument {ty}").into()),
        }
        Ok(())
    }

    let mut output = String::from("_mesh_nominal_");
    write_name(&mut output, name);
    if let Some(origin) = origin {
        output.push_str("_i");
        write_name(&mut output, origin);
    }
    if !args.is_empty() {
        output.push('_');
        for arg in args {
            write_type(&mut output, arg, parameters, depth + 1)?;
        }
    }
    Ok(output)
}

fn index_parts(mut index: &NatIndex) -> Result<(&NatIndex, u128), EncodingError> {
    let mut successors = 0;
    while let NatIndex::Succ(inner) = index {
        successors += 1;
        if successors >= 64 {
            return Err("kernel model Nat index depth exceeded".into());
        }
        index = inner;
    }
    Ok((index, successors))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParameterKind {
    Type,
    Nat,
}

fn rigid_parameter_kinds(
    signature: &Ty,
    parameters: &[String],
) -> Result<Vec<ParameterKind>, EncodingError> {
    fn record(
        ty: &Ty,
        parameters: &[String],
        kinds: &mut [Option<ParameterKind>],
        depth: usize,
    ) -> Result<(), EncodingError> {
        if depth >= 64 {
            return Err("kernel model source type depth exceeded".into());
        }
        let occurrence = match ty {
            Ty::Con(con) if con.indexed_origin.is_none() && con.name.starts_with('\0') => {
                Some((&con.name, ParameterKind::Type))
            }
            Ty::Nat(index) => match index_parts(index)?.0 {
                NatIndex::Literal(_) => None,
                NatIndex::Parameter(name) if name.starts_with('\0') => {
                    Some((name, ParameterKind::Nat))
                }
                _ => return Err("open Nat index in checked rigid function signature".into()),
            },
            _ => None,
        };
        if let Some((name, kind)) = occurrence {
            let position = parameters
                .iter()
                .position(|parameter| parameter == name)
                .ok_or("undeclared rigid kernel model parameter")?;
            if kinds[position].is_some_and(|prior| prior != kind) {
                return Err("rigid kernel model parameter occurs at both Type and Nat kind".into());
            }
            kinds[position] = Some(kind);
        }
        for part in ty.parts() {
            record(part, parameters, kinds, depth + 1)?;
        }
        Ok(())
    }

    let mut kinds = vec![None; parameters.len()];
    record(signature, parameters, &mut kinds, 0)?;
    kinds
        .into_iter()
        .map(|kind| kind.ok_or_else(|| "unused rigid kernel model parameter".into()))
        .collect()
}

// Fold successors into a ground value, or retain the exact rigid identity and
// its number of successors. u128 leaves room beyond the largest source literal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexForm<'a> {
    Ground(u128),
    Rigid(&'a str, u128),
}

impl<'a> IndexForm<'a> {
    fn read(index: &'a NatIndex) -> Result<Self, EncodingError> {
        let (leaf, successors) = index_parts(index)?;
        match leaf {
            NatIndex::Literal(n) => Ok(Self::Ground(u128::from(*n) + successors)),
            NatIndex::Parameter(name) => Ok(Self::Rigid(name, successors)),
            _ => Err("open Nat index in kernel model type".into()),
        }
    }

    fn lower_bound(self) -> u128 {
        match self {
            Self::Ground(value) | Self::Rigid(_, value) => value,
        }
    }

    fn disjoint(self, other: Self) -> bool {
        match (self, other) {
            (Self::Ground(a), Self::Ground(b)) => a != b,
            (Self::Rigid(a, da), Self::Rigid(b, db)) => a == b && da != db,
            (Self::Ground(value), Self::Rigid(_, successors))
            | (Self::Rigid(_, successors), Self::Ground(value)) => value < successors,
        }
    }

    fn subtract(self, successors: u128) -> Option<Self> {
        let remaining = self.lower_bound().checked_sub(successors)?;
        Some(match self {
            Self::Ground(_) => Self::Ground(remaining),
            Self::Rigid(name, _) => Self::Rigid(name, remaining),
        })
    }

    fn into_index(self) -> NatIndex {
        let (mut index, remaining) = match self {
            Self::Ground(value) => {
                let literal = value.min(u128::from(u64::MAX));
                (NatIndex::Literal(literal as u64), value - literal)
            }
            Self::Rigid(name, successors) => (NatIndex::Parameter(name.into()), successors),
        };
        for _ in 0..remaining {
            index = NatIndex::Succ(Box::new(index));
        }
        index
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct FamilyDeclaration {
    pub name: String,
    pub source: String,
    checked: CheckedNominal,
}

#[derive(PartialEq, Eq)]
struct CheckedNominal {
    kind: NominalKind,
    parameters: Vec<String>,
    origin: Option<String>,
    index_positions: Vec<usize>,
    constructors: Vec<CheckedConstructor>,
}

#[derive(PartialEq, Eq)]
struct CheckedConstructor {
    name: String,
    fields: Vec<(Option<String>, Ty)>,
    indexed: Option<IndexedConstructor>,
}

#[derive(PartialEq, Eq)]
struct IndexedConstructor {
    parameters: Vec<String>,
    result: Ty,
}

enum ConstructorIndices {
    Exact(BTreeMap<String, Ty>),
    Impossible,
    RefinementRequired,
}

impl IndexedConstructor {
    fn bindings(&self, args: &[Ty]) -> Result<ConstructorIndices, EncodingError> {
        let Ty::App(_, result) = &self.result else {
            return Err("invalid checked indexed constructor result".into());
        };
        let mut bindings = BTreeMap::new();
        let mut needs_refinement = false;
        for (wanted, actual) in result.iter().zip(args) {
            let (Ty::Nat(wanted), Ty::Nat(actual)) = (wanted, actual) else {
                continue;
            };
            let (leaf, successors) = index_parts(wanted)?;
            let actual = IndexForm::read(actual)?;
            match leaf {
                NatIndex::Literal(n) => {
                    let wanted = IndexForm::Ground(u128::from(*n) + successors);
                    if wanted.disjoint(actual) {
                        return Ok(ConstructorIndices::Impossible);
                    }
                    needs_refinement |= wanted != actual;
                }
                NatIndex::Parameter(name) if self.parameters.contains(name) => {
                    let Some(value) = actual.subtract(successors) else {
                        if matches!(actual, IndexForm::Ground(_)) {
                            return Ok(ConstructorIndices::Impossible);
                        }
                        needs_refinement = true;
                        continue;
                    };
                    if let Some(prior) = bindings.get(name) {
                        if value.disjoint(*prior) {
                            return Ok(ConstructorIndices::Impossible);
                        }
                        needs_refinement |= *prior != value;
                    } else {
                        bindings.insert(name.clone(), value);
                    }
                }
                _ => return Err("unmodeled indexed constructor result".into()),
            }
        }
        if needs_refinement {
            return Ok(ConstructorIndices::RefinementRequired);
        }
        if bindings.len() != self.parameters.len() {
            return Err("missing exact binding for a constructor's Nat index".into());
        }
        Ok(ConstructorIndices::Exact(
            bindings
                .into_iter()
                .map(|(name, value)| (name, Ty::Nat(value.into_index())))
                .collect(),
        ))
    }
}

impl CheckedNominal {
    fn reorders_arguments(&self) -> bool {
        let types = self.parameters.len() - self.index_positions.len();
        self.index_positions
            .first()
            .is_some_and(|&first| first < types)
    }

    fn read(name: &str, registry: &TypeRegistry) -> Result<Self, EncodingError> {
        let checked = Self::read_semantic(name, registry)?;
        if checked.constructors.is_empty() || checked.constructors.len() > 256 {
            return Err(format!("invalid number of native constructors for `{name}`").into());
        }
        Ok(checked)
    }

    fn read_semantic(name: &str, registry: &TypeRegistry) -> Result<Self, EncodingError> {
        let source = Ty::Con(TyCon::new(name));
        if registry.is_resource_type(&source) || registry.is_plaintext_type(&source) {
            return Err(format!(
                "kernel model nominal type `{name}` is resource-bearing or plaintext"
            )
            .into());
        }
        let sum = registry.sum_type_defs.get(name);
        let indexed = sum.and_then(|def| def.indexed.as_ref());
        let (kind, parameters, constructors) = match (registry.struct_defs.get(name), sum) {
            (Some(def), None) if def.name == name => (
                NominalKind::Struct,
                &def.generic_params,
                vec![CheckedConstructor {
                    name: "mk".into(),
                    fields: def
                        .fields
                        .iter()
                        .map(|(name, ty)| (Some(name.clone()), ty.clone()))
                        .collect(),
                    indexed: None,
                }],
            ),
            (None, Some(def)) if def.name == name => (
                NominalKind::Sum,
                &def.generic_params,
                def.variants
                    .iter()
                    .map(|variant| CheckedConstructor {
                        name: variant.name.clone(),
                        fields: variant
                            .fields
                            .iter()
                            .map(|field| match field {
                                VariantFieldInfo::Positional(ty) => (None, ty.clone()),
                                VariantFieldInfo::Named(name, ty) => {
                                    (Some(name.clone()), ty.clone())
                                }
                            })
                            .collect(),
                        indexed: variant.indexed.as_ref().map(|variant| IndexedConstructor {
                            parameters: variant.index_params.clone(),
                            result: variant.result.clone(),
                        }),
                    })
                    .collect(),
            ),
            _ => return Err(format!("missing or ambiguous checked type `{name}`").into()),
        };
        if parameters.iter().collect::<BTreeSet<_>>().len() != parameters.len() {
            return Err(format!("duplicate checked type parameter in `{name}`").into());
        }
        let origin = indexed.map(|info| info.origin.clone());
        let index_positions = indexed.map_or_else(Vec::new, |info| info.index_positions.clone());
        if origin.is_some()
            && (index_positions.is_empty()
                || index_positions.windows(2).any(|pair| pair[0] >= pair[1])
                || index_positions
                    .iter()
                    .any(|&position| position >= parameters.len()))
        {
            return Err(format!("invalid checked index positions for `{name}`").into());
        }
        let mut names = BTreeSet::new();
        for ctor in &constructors {
            let mut fields = BTreeSet::new();
            if !names.insert(&ctor.name)
                || ctor
                    .fields
                    .iter()
                    .filter_map(|(name, _)| name.as_ref())
                    .any(|name| !fields.insert(name))
            {
                return Err(format!("duplicate checked constructor or field in `{name}`").into());
            }
            match (&origin, &ctor.indexed) {
                (None, None) => {}
                (Some(origin), Some(indexed)) => {
                    let Ty::App(head, args) = &indexed.result else {
                        return Err(
                            format!("invalid checked constructor result for `{name}`").into()
                        );
                    };
                    if !matches!(head.as_ref(), Ty::Con(con) if con.name == name && con.indexed_origin.as_deref() == Some(origin))
                        || args.len() != parameters.len()
                        || indexed.parameters.iter().collect::<BTreeSet<_>>().len()
                            != indexed.parameters.len()
                        || args.iter().zip(parameters).enumerate().any(
                            |(position, (arg, parameter))| {
                                if index_positions.contains(&position) {
                                    !matches!(arg, Ty::Nat(_))
                                } else {
                                    *arg != Ty::Con(TyCon::new(parameter))
                                }
                            },
                        )
                    {
                        return Err(
                            format!("invalid checked constructor result for `{name}`").into()
                        );
                    }
                }
                _ => return Err(format!("inconsistent checked index metadata for `{name}`").into()),
            }
        }
        Ok(Self {
            kind,
            parameters: parameters.clone(),
            origin,
            index_positions,
            constructors,
        })
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct NativeConstructor {
    pub(crate) name: String,
    pub(crate) fields: Vec<(Option<String>, MirType)>,
    // An infeasible constructor still occupies its declared native tag and storage.
    pub(crate) values: Option<Vec<ModelType>>,
    pub(crate) needs_refinement: bool,
}

#[derive(PartialEq, Eq)]
pub(crate) struct NominalDef {
    pub(crate) ty: NominalType,
    pub(crate) constructors: Vec<NativeConstructor>,
}

struct NominalField {
    ty: ModelType,
    storage: MirType,
}

impl NominalDef {
    fn constructor(
        &self,
        name: &str,
    ) -> Result<(ConstructorRef, Vec<(Option<String>, NominalField)>), EncodingError> {
        let (index, ctor) = self
            .constructors
            .iter()
            .enumerate()
            .find(|(_, ctor)| ctor.name == name)
            .ok_or_else(|| format!("unknown checked constructor `{}.{name}`", self.ty.head.name))?;
        let values = ctor.values.as_ref().ok_or_else(|| {
            if ctor.needs_refinement {
                return format!(
                    "constructor `{}.{name}` needs a Nat index refinement for {}",
                    self.ty.head.name,
                    self.ty.lean()
                );
            }
            format!(
                "constructor `{}.{name}` cannot inhabit {}",
                self.ty.head.name,
                self.ty.lean()
            )
        })?;
        let fields = ctor
            .fields
            .iter()
            .zip(values)
            .map(|((name, storage), ty)| {
                (
                    name.clone(),
                    NominalField {
                        ty: ty.clone(),
                        storage: storage.clone(),
                    },
                )
            })
            .collect();
        Ok((
            ConstructorRef {
                family: self.ty.head.clone(),
                ordinal: index,
                display_family: self.ty.family.clone(),
            },
            fields,
        ))
    }

    fn has_pointer_layout(&self) -> bool {
        // Native sums use a pointer-aligned record exactly when all
        // nonempty variants have a single pointer slot.
        self.constructors.iter().any(|ctor| !ctor.fields.is_empty())
            && self
                .constructors
                .iter()
                .all(|ctor| match ctor.fields.as_slice() {
                    [] => true,
                    [(_, storage)] => matches!(storage, MirType::Ptr | MirType::Struct(_)),
                    _ => false,
                })
    }

    fn require_layout(&self, modules: &[MirModule]) -> Result<(), EncodingError> {
        let name = match self.ty.kind {
            NominalKind::Struct => &self.ty.abi_name,
            NominalKind::Sum => &self.ty.head.name,
        };
        let mut found = false;
        for module in modules {
            let mut structs = module.structs.iter().filter(|def| &def.name == name);
            let mut sums = module.sum_types.iter().filter(|def| &def.name == name);
            let agrees = match (self.ty.kind, structs.next(), sums.next()) {
                (_, None, None) => continue,
                (NominalKind::Struct, Some(def), None) => {
                    let ctor = &self.constructors[0];
                    def.fields.len() == ctor.fields.len()
                        && def.fields.iter().zip(&ctor.fields).all(
                            |((field, storage), (checked_name, checked))| {
                                Some(field) == checked_name.as_ref() && storage == checked
                            },
                        )
                }
                (NominalKind::Sum, None, Some(def)) => {
                    def.variants.len() == self.constructors.len()
                        && def.variants.iter().zip(&self.constructors).enumerate().all(
                            |(tag, (variant, ctor))| {
                                variant.name == ctor.name
                                    && usize::from(variant.tag) == tag
                                    && variant
                                        .fields
                                        .iter()
                                        .eq(ctor.fields.iter().map(|(_, storage)| storage))
                            },
                        )
                }
                _ => false,
            };
            if !agrees || structs.next().is_some() || sums.next().is_some() {
                return Err(format!(
                    "checked declaration and native MIR layout disagree for `{name}`"
                )
                .into());
            }
            found = true;
        }
        if !found {
            return Err(format!("missing exact native MIR layout for `{name}`").into());
        }
        Ok(())
    }
}

/// Validation is scoped to the checked registry of a single translation.
/// A shared Lean declaration never stands in for validation in a new scope.
struct TypeScope<'session, 'project, 'registry> {
    session: &'session mut ModelSession<'project>,
    registry: &'registry TypeRegistry,
    parameters: &'registry [String],
    rigid_kinds: Vec<ParameterKind>,
    recursive_aliases: Option<&'registry HashSet<String>>,
    index_parameters: &'registry [String],
    arm_binder: Option<(String, LocalId)>,
    // Rendering a checked family does not require a layout for abstract values.
    family_owner: Option<&'registry str>,
    validated: BTreeMap<String, NominalType>,
    active: Vec<NominalType>,
}

impl<'session, 'project, 'registry> TypeScope<'session, 'project, 'registry> {
    fn new(
        session: &'session mut ModelSession<'project>,
        registry: &'registry TypeRegistry,
    ) -> Self {
        Self {
            session,
            registry,
            parameters: &[],
            rigid_kinds: Vec::new(),
            recursive_aliases: None,
            index_parameters: &[],
            arm_binder: None,
            family_owner: None,
            validated: BTreeMap::new(),
            active: Vec::new(),
        }
    }

    fn substitute(
        &mut self,
        ty: &ModelType,
        name: &str,
        replacement: &Ty,
    ) -> Result<ModelType, EncodingError> {
        match ty {
            ModelType::Nominal(nominal) => {
                let source = nominal.source();
                let substituted = source.replace_cons(&mut |con| {
                    (con.indexed_origin.is_none() && con.name == name).then(|| replacement.clone())
                });
                if source == substituted {
                    return Ok(ty.clone());
                }
                self.source(&substituted)
            }
            ModelType::List(element) => Ok(ModelType::List(Box::new(self.substitute(
                element,
                name,
                replacement,
            )?))),
            ModelType::Tuple(fields) => Ok(ModelType::Tuple(
                fields
                    .iter()
                    .map(|ty| self.substitute(ty, name, replacement))
                    .collect::<Result<_, _>>()?,
            )),
            _ => Ok(ty.clone()),
        }
    }

    fn signature(&mut self, signature: &Ty) -> Result<(Vec<ModelType>, ModelType), EncodingError> {
        let Ty::Fun(params, result) = signature else {
            return Err("expected a checked function signature for the kernel model".into());
        };
        let params = params
            .iter()
            .map(|ty| self.source(ty))
            .collect::<Result<_, _>>()?;
        Ok((params, self.source(result)?))
    }

    fn source(&mut self, ty: &Ty) -> Result<ModelType, EncodingError> {
        self.source_at(ty, 0)
    }

    fn source_at(&mut self, ty: &Ty, depth: usize) -> Result<ModelType, EncodingError> {
        if depth >= 64 {
            return Err("kernel model source type depth exceeded".into());
        }
        // A checked project declaration may share a builtin's bare name.
        // Its appearance must not acquire the builtin's Lean meaning.
        let builtin = |name: &str| {
            !self.registry.is_resource_name(name)
                && !self.registry.plaintext_types.contains(name)
                && !self.registry.struct_defs.contains_key(name)
                && !self.registry.sum_type_defs.contains_key(name)
                && !self
                    .session
                    .declarations
                    .iter()
                    .any(|decl| decl.name == name)
        };
        match ty {
            Ty::Con(con)
                if con.indexed_origin.is_none()
                    && (self.parameters.contains(&con.name) || con.name.starts_with('\0')) =>
            {
                let index = self
                    .parameters
                    .iter()
                    .position(|name| name == &con.name)
                    .ok_or("undeclared rigid kernel model type parameter")?;
                if self.rigid_kinds.get(index) == Some(&ParameterKind::Nat) {
                    return Err("rigid Nat parameter used as a kernel model type".into());
                }
                let abi = MirType::Struct(con.name.clone());
                if self.family_owner.is_none() && resolve_type(ty, self.registry) != abi {
                    return Err("rigid kernel model type has a runtime ABI override".into());
                }
                Ok(ModelType::Parameter { index, abi })
            }
            Ty::Con(con)
                if con.indexed_origin.is_none() && con.name == "Bool" && builtin("Bool") =>
            {
                Ok(ModelType::Bool)
            }
            Ty::Con(con) if con.indexed_origin.is_none() && con.name == "Int" && builtin("Int") => {
                Ok(ModelType::Int)
            }
            Ty::Con(con)
                if con.indexed_origin.is_none()
                    && matches!(con.name.as_str(), "Unit" | "()")
                    && builtin(&con.name) =>
            {
                Ok(ModelType::Unit)
            }
            Ty::Tuple(elements) if elements.is_empty() => Ok(ModelType::Unit),
            Ty::Tuple(elements) if elements.len() >= 2 => {
                let elements = elements
                    .iter()
                    .map(|ty| self.source_at(ty, depth + 1))
                    .collect::<Result<_, _>>()?;
                Ok(ModelType::Tuple(elements))
            }
            Ty::Con(con) => self
                .load(&con.name, &[], ty, depth + 1)
                .map(ModelType::Nominal),
            Ty::App(head, args) => {
                let Ty::Con(con) = head.as_ref() else {
                    return Err(format!("unsupported kernel model source type {ty}").into());
                };
                if con.indexed_origin.is_none()
                    && (con.name.starts_with('\0') || self.parameters.contains(&con.name))
                {
                    return Err(format!("unsupported kernel model type application {ty}").into());
                }
                if con.indexed_origin.is_none() && !args.is_empty() && builtin(&con.name) {
                    if let ("List", [element]) = (con.name.as_str(), args.as_slice()) {
                        return Ok(ModelType::List(Box::new(
                            self.source_at(element, depth + 1)?,
                        )));
                    }
                    return Err(format!("unsupported kernel model source type {ty}").into());
                }
                self.load(&con.name, args, ty, depth + 1)
                    .map(ModelType::Nominal)
            }
            _ => Err(format!("unsupported kernel model source type {ty}").into()),
        }
    }

    fn checked_nominal(
        &self,
        name: &str,
    ) -> Result<(CheckedNominal, &'project TypeRegistry), EncodingError> {
        let mut owners = self
            .session
            .declarations
            .iter()
            .filter(|decl| decl.name == name);
        let owner = owners.next().ok_or_else(|| {
            format!("missing checked source owner for kernel model type `{name}`")
        })?;
        if owners.next().is_some() {
            return Err(
                format!("ambiguous checked source owners for kernel model type `{name}`").into(),
            );
        }
        let checked = CheckedNominal::read(name, self.registry)?;
        if checked != CheckedNominal::read(name, owner.registry)? {
            return Err(
                format!("nominal type `{name}` disagrees with its checked source owner").into(),
            );
        }
        Ok((checked, owner.registry))
    }

    fn load_family(&mut self, name: &str) -> Result<String, EncodingError> {
        let family = nominal_symbol(name, None, &[], &[], 0)?;
        let (checked, registry) = self.checked_nominal(name)?;
        if let Some(previous) = self.session.families.get(name) {
            if previous != &checked {
                return Err(format!("conflicting checked family for nominal type `{name}`").into());
            }
            return Ok(family);
        }
        if self
            .session
            .active_families
            .iter()
            .any(|active| active == name)
        {
            return Err(
                format!("unsupported mutually recursive kernel model type `{name}`").into(),
            );
        }
        if self.session.active_families.len() >= 64 {
            return Err("kernel model nominal family depth exceeded".into());
        }

        self.session.active_families.push(name.to_owned());
        let mut template = TypeScope::new(self.session, registry);
        let type_parameters: Vec<_> = checked
            .parameters
            .iter()
            .enumerate()
            .filter_map(|(position, name)| {
                (!checked.index_positions.contains(&position)).then_some(name.clone())
            })
            .collect();
        template.parameters = &type_parameters;
        template.family_owner = Some(name);
        let definition = (|| {
            let mut constructors = Vec::new();
            for ctor in &checked.constructors {
                template.index_parameters = ctor
                    .indexed
                    .as_ref()
                    .map_or(&[], |info| info.parameters.as_slice());
                let fields = ctor
                    .fields
                    .iter()
                    .map(|(name, field)| Ok((name.clone(), template.source(field)?)))
                    .collect::<Result<Vec<_>, EncodingError>>()?;
                let result = ctor
                    .indexed
                    .as_ref()
                    .map(|indexed| template.source(&indexed.result))
                    .transpose()?;
                constructors.push(FamilyConstructor {
                    name: ctor.name.clone(),
                    index_parameters: template.index_parameters.to_vec(),
                    fields,
                    indexed_result: result,
                });
            }
            Ok::<_, EncodingError>(FamilyDefinition {
                name: name.to_owned(),
                origin: checked.origin.clone(),
                kind: checked.kind,
                display_family: family.clone(),
                parameters: checked.parameters.clone(),
                index_positions: checked.index_positions.clone(),
                constructors,
            })
        })();
        self.session.active_families.pop();
        let definition = definition?;
        self.session.prelude.push_str(&definition.lean());
        self.session.family_definitions.push(definition);
        self.session
            .family_parts
            .push((name.to_owned(), self.session.prelude.len()));
        self.session.families.insert(name.to_owned(), checked);
        Ok(family)
    }

    fn model_index(&self, ty: &Ty) -> Result<ModelIndex, EncodingError> {
        let Ty::Nat(index) = ty else {
            return Err(format!("expected a checked Nat index, found {ty}").into());
        };
        let (leaf, successors) = index_parts(index)?;
        if let NatIndex::Literal(n) = leaf {
            return Ok(ModelIndex::Ground(u128::from(*n) + successors));
        }
        if let NatIndex::Parameter(name) = leaf {
            let position = if self.family_owner.is_some() {
                self.index_parameters.iter().position(|param| param == name)
            } else {
                self.parameters
                    .iter()
                    .zip(&self.rigid_kinds)
                    .position(|(param, kind)| param == name && *kind == ParameterKind::Nat)
            };
            let value = position.map(IndexBinder::Parameter).or_else(|| {
                let (binder, symbol) = self.arm_binder.as_ref()?;
                (binder == name).then_some(IndexBinder::Arm(*symbol))
            });
            if let Some(binder) = value {
                return Ok(ModelIndex::Bound { binder, successors });
            }
        }
        Err("open Nat index in kernel model type".into())
    }

    fn registries(&self) -> impl Iterator<Item = &TypeRegistry> + Clone {
        std::iter::once(self.registry)
            .chain(self.session.declarations.iter().map(|decl| decl.registry))
    }

    fn require_native_name(&self, base: &str, abi: &str) -> Result<(), EncodingError> {
        require_native_name(base, abi, self.registries(), self.session.declarations)
    }

    fn require_sum_fallback(&self, base: &str, abi: &str) -> Result<(), EncodingError> {
        if base == abi {
            return Ok(());
        }
        // Codegen tries the exact name before falling back to its encoded base.
        self.require_native_name(base, abi)?;
        if sum_type_base(abi) != base
            || self.session.modules.iter().any(|module| {
                module.sum_types.iter().any(|def| def.name == abi)
                    || module.structs.iter().any(|def| def.name == abi)
            })
        {
            return Err(format!(
                "native MIR layout for `{abi}` does not uniquely fall back to `{base}`"
            )
            .into());
        }
        Ok(())
    }

    fn sum_storage(
        &self,
        owner: &NominalType,
        template: &Ty,
        direct_parameter: bool,
        value: Option<&ModelType>,
    ) -> Result<MirType, EncodingError> {
        let value_abi = value.map(ModelType::mir);
        if direct_parameter {
            // The base sum layout lowers a bare type parameter to a pointer.
            // Codegen stores an existing pointer or boxes the concrete scalar
            // or aggregate. The pattern column then recovers its concrete type.
            return match value_abi {
                None
                | Some(
                    MirType::Int
                    | MirType::Bool
                    | MirType::Ptr
                    | MirType::Struct(_)
                    | MirType::SumType(_),
                ) => Ok(MirType::Ptr),
                _ => Err(format!("unsupported boxed kernel model payload {template}").into()),
            };
        }

        let template_abi = match resolve_type(template, self.registry) {
            MirType::Tuple(_) => MirType::Ptr,
            mir => mir,
        };
        if let (MirType::SumType(template_name), Some(head)) = (&template_abi, template.con()) {
            if value.is_none_or(|value| {
                matches!(value, ModelType::Nominal(inner)
                if inner.kind == NominalKind::Sum && inner.head == *head)
            }) {
                // Both names resolve to the same validated native sum record.
                self.require_sum_fallback(&head.name, template_name)?;
                if *head == owner.head {
                    return Ok(MirType::Ptr);
                }
                return Ok(template_abi);
            }
        }
        if value_abi.as_ref().is_none_or(|abi| *abi == template_abi) {
            return Ok(template_abi);
        }
        Err(format!(
            "unsupported native storage for `{}` payload {template} as {}",
            owner.head.name,
            value
                .expect("the concrete payload disagrees with its template ABI")
                .lean()
        )
        .into())
    }

    fn load(
        &mut self,
        name: &str,
        args: &[Ty],
        source: &Ty,
        depth: usize,
    ) -> Result<NominalType, EncodingError> {
        let head = source
            .con()
            .ok_or("expected a checked nominal constructor")?;
        let origin = head.indexed_origin.as_deref().map(String::as_str);
        let key = nominal_symbol(name, origin, args, self.parameters, depth)?;
        if let Some(ty) = self.validated.get(&key) {
            return Ok(ty.clone());
        }
        if let Some(ty) = self.active.last().filter(|ty| ty.key == key) {
            return Ok(ty.clone());
        }
        if self.active.iter().any(|ty| ty.key == key) {
            return Err(
                format!("unsupported mutually recursive kernel model type `{name}`").into(),
            );
        }
        let (checked, _) = self.checked_nominal(name)?;
        if checked.origin.as_deref() != origin {
            return Err(format!(
                "kernel model type `{name}` disagrees with its checked indexed origin"
            )
            .into());
        }
        if origin.is_none() && self.active.iter().any(|ty| ty.head.name == name) {
            return Err(format!(
                "unsupported polymorphically recursive kernel model type `{name}`"
            )
            .into());
        }
        if args.len() != checked.parameters.len() {
            return Err(
                format!("kernel model type `{name}` requires concrete type arguments").into(),
            );
        }
        let (indices, type_arguments): (Vec<_>, Vec<_>) = args
            .iter()
            .enumerate()
            .partition(|(position, _)| checked.index_positions.contains(position));
        let mut model_arguments = Vec::with_capacity(args.len());
        for (_, arg) in &type_arguments {
            model_arguments.push(ModelArgument::Type(self.source_at(arg, depth)?));
        }
        for (_, index) in indices {
            model_arguments.push(ModelArgument::Index(self.model_index(index)?));
        }
        let family = if self.family_owner == Some(name) {
            if !type_arguments.iter().zip(self.parameters).all(|((_, arg), parameter)| {
                matches!(arg, Ty::Con(con) if con.name == *parameter && con.indexed_origin.is_none())
            }) {
                return Err(format!("unsupported polymorphically recursive kernel model type `{name}`").into());
            }
            nominal_symbol(name, None, &[], &[], depth)?
        } else {
            self.load_family(name)?
        };
        let ty = NominalType {
            head: head.clone(),
            arguments: args
                .iter()
                .map(|arg| arg.replace_cons(&mut |_| None))
                .collect(),
            model_arguments,
            abi_name: if self.family_owner.is_some() {
                name.to_owned()
            } else {
                mangle_type_name(name, args, self.registry)
            },
            kind: checked.kind,
            family,
            key,
        };
        if self.family_owner.is_some() {
            return Ok(ty);
        }
        if origin.is_some() && self.active.len() + self.validated.len() >= 256 {
            return Err("kernel model nominal instance budget exhausted".into());
        }
        if ty.mir() != resolve_type(source, self.registry) {
            return Err(
                format!("kernel model nominal type `{name}` has a runtime ABI override").into(),
            );
        }
        if ty.kind == NominalKind::Sum && !args.is_empty() {
            self.require_sum_fallback(name, &ty.abi_name)?;
        } else {
            self.require_native_name(name, &ty.abi_name)?;
        }

        let substitutions: BTreeMap<_, _> = type_arguments
            .into_iter()
            .map(|(position, arg)| (&checked.parameters[position], arg))
            .collect();
        self.active.push(ty.clone());
        let definition = (|| {
            let mut constructors = Vec::new();
            for ctor in checked.constructors {
                let binding = match &ctor.indexed {
                    Some(indexed) => indexed.bindings(args)?,
                    None => ConstructorIndices::Exact(BTreeMap::new()),
                };
                let indices = match &binding {
                    ConstructorIndices::Exact(indices) => Some(indices),
                    _ => None,
                };
                let mut fields = Vec::new();
                let mut values = Vec::new();
                for (field, template) in ctor.fields {
                    let value = if let Some(indices) = indices {
                        let instantiated = template.replace_cons(&mut |con| {
                            if con.indexed_origin.is_some() {
                                return None;
                            }
                            substitutions
                                .get(&con.name)
                                .copied()
                                .or_else(|| indices.get(&con.name))
                                .cloned()
                        });
                        Some(self.source_at(&instantiated, depth)?)
                    } else {
                        None
                    };
                    let storage = match ty.kind {
                        NominalKind::Struct => {
                            let value = value.as_ref().expect("struct constructors have no Nat indices");
                            if matches!(value, ModelType::Nominal(inner) if *inner == ty) {
                                return Err(format!("native struct `{name}` holds itself by value").into());
                            }
                            value.mir()
                        }
                        NominalKind::Sum => self.sum_storage(
                            &ty,
                            &template,
                            matches!(&template, Ty::Con(con) if con.indexed_origin.is_none() && substitutions.contains_key(&con.name)),
                            value.as_ref(),
                        )?,
                    };
                    fields.push((field, storage));
                    if let Some(value) = value {
                        values.push(value);
                    }
                }
                constructors.push(NativeConstructor {
                    name: ctor.name,
                    fields,
                    values: indices.map(|_| values),
                    needs_refinement: matches!(binding, ConstructorIndices::RefinementRequired),
                });
            }
            Ok::<_, EncodingError>(NominalDef {
                ty: ty.clone(),
                constructors,
            })
        })();
        self.active.pop();
        let definition = definition?;
        match self.session.nominals.get(&ty.key) {
            Some(previous) if previous != &definition => {
                return Err(
                    format!("conflicting checked binding for nominal type {source}").into(),
                );
            }
            Some(_) => {}
            None => {
                definition.require_layout(self.session.modules)?;
                self.session.nominals.insert(ty.key.clone(), definition);
            }
        }
        self.validated.insert(ty.key.clone(), ty.clone());
        Ok(ty)
    }

    fn construction_type(
        &mut self,
        mir: &MirType,
        checked: Option<&ModelType>,
    ) -> Result<NominalType, EncodingError> {
        match checked {
            Some(ModelType::Nominal(ty)) if ty.mir() == *mir => {
                let source = ty.source();
                let validated = self.load(&ty.head.name, &ty.arguments, &source, 0)?;
                if validated == *ty {
                    return Ok(validated);
                }
                return Err(
                    format!("conflicting checked binding for construction of {source}").into(),
                );
            }
            Some(_) => {
                return Err(format!(
                    "checked construction type disagrees with native MIR type {mir}"
                )
                .into())
            }
            None => {}
        }
        let (MirType::SumType(name) | MirType::Struct(name)) = mir else {
            return Err("kernel model construction requires an exact nominal MIR type".into());
        };
        // Only an exact nongeneric source declaration is recoverable from MIR.
        // A mangled generic name only encodes ABI, even within one function.
        if !self
            .session
            .declarations
            .iter()
            .any(|decl| decl.name == *name)
        {
            return Err(format!(
                "missing exact checked expression type for native construction `{name}`"
            )
            .into());
        }
        let source = Ty::Con(TyCon::new(name));
        let ty = self.load(name, &[], &source, 0)?;
        if ty.mir() != *mir {
            return Err(format!("wrong native MIR kind for checked nominal type `{name}`").into());
        }
        Ok(ty)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ModelType {
    Bool,
    Int,
    Unit,
    Parameter { index: usize, abi: MirType },
    List(Box<ModelType>),
    Tuple(Vec<ModelType>),
    Nominal(NominalType),
}

fn contextual_nominal_names(selected: &TypeRegistry) -> BTreeSet<&str> {
    selected
        .struct_defs
        .keys()
        .chain(selected.sum_type_defs.keys())
        .map(String::as_str)
        .collect()
}

/// Compare the selected source definitions against both independent
/// checked registries, including field types and constructor order.
/// A type's absence from the proof model must not change its source identity.
pub(crate) fn check_contextual_semantic_layouts(
    selected: &TypeRegistry,
    actual: &TypeRegistry,
    expected: &TypeRegistry,
    allow_empty: bool,
) -> Result<(), EncodingError> {
    let names = contextual_nominal_names(selected);
    if names.is_empty() && !allow_empty {
        return Err("missing selected contextual nominal layouts".into());
    }
    for name in names {
        for registry in [selected, actual, expected] {
            check_contextual_nominal_layout(name, selected, registry)?;
        }
    }
    Ok(())
}

pub(crate) fn check_contextual_nominal_layout(
    name: &str,
    selected: &TypeRegistry,
    registry: &TypeRegistry,
) -> Result<(), EncodingError> {
    let checked = CheckedNominal::read_semantic(name, selected)?;
    if registry
        .struct_defs
        .get(name)
        .is_some_and(|def| def.schema.is_some())
        || CheckedNominal::read_semantic(name, registry)? != checked
    {
        return Err(format!("checked contextual nominal layout disagrees for `{name}`").into());
    }
    Ok(())
}

fn require_native_name<'r>(
    base: &str,
    abi: &str,
    registries: impl Iterator<Item = &'r TypeRegistry> + Clone,
    declarations: &[NominalDeclaration<'_>],
) -> Result<(), EncodingError> {
    // A checked exact name can shadow the lowered name of a generic
    // instance. Different generic bases can also produce the same name.
    let generic_base = |name: &str| {
        registries.clone().any(|registry| {
            registry
                .struct_defs
                .get(name)
                .is_some_and(|def| !def.generic_params.is_empty())
                || registry
                    .sum_type_defs
                    .get(name)
                    .is_some_and(|def| !def.generic_params.is_empty())
        })
    };
    let exact_shadow = base != abi
        && (declarations.iter().any(|decl| decl.name == abi)
            || registries.clone().any(|registry| {
                registry.struct_defs.contains_key(abi) || registry.sum_type_defs.contains_key(abi)
            }));
    if exact_shadow
        || abi.match_indices('_').any(|(separator, _)| {
            let prefix = &abi[..separator];
            prefix != base && generic_base(prefix)
        })
    {
        return Err(format!("nominal type `{abi}` collides with a generic native ABI name").into());
    }
    Ok(())
}

/// Native storage for the closed contextual value fragment. Unlike
/// ModelType, this can describe String, Bytes and opaque collections.
fn contextual_storage(ty: &Ty, registry: &TypeRegistry) -> MirType {
    match resolve_type(ty, registry) {
        MirType::Tuple(_) => MirType::Ptr,
        mir => mir,
    }
}

/// Only sum-to-sum payload edges participate in recursive sum boxing.
/// Every user-defined nominal reachable through these edges must already
/// have been selected by the closed source binding.
fn contextual_sum_reaches(registry: &TypeRegistry, start: &str, target: &str) -> bool {
    let mut pending = vec![start];
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if name == target {
            return true;
        }
        if seen.insert(name) {
            if let Some(sum) = registry.sum_type_defs.get(name) {
                pending.extend(
                    sum.variants
                        .iter()
                        .flat_map(|variant| &variant.fields)
                        .filter_map(|field| match field {
                            VariantFieldInfo::Positional(ty) | VariantFieldInfo::Named(_, ty) => {
                                ty.con_name()
                            }
                        })
                        .filter(|name| registry.sum_type_defs.contains_key(*name)),
                );
            }
        }
    }
    false
}

/// Compute a selected aggregate field's native slot. Generic builtin
/// payloads and direct recursive sum payloads are boxed by ordinary lowering.
fn contextual_field_storage(
    name: &str,
    checked: &CheckedNominal,
    ty: &Ty,
    registry: &TypeRegistry,
) -> MirType {
    if checked.kind == NominalKind::Sum
        && (matches!(ty, Ty::Con(con) if checked.parameters.contains(&con.name))
            || ty.con_name().is_some_and(|inner| {
                registry.sum_type_defs.contains_key(inner)
                    && contextual_sum_reaches(registry, inner, name)
            }))
    {
        MirType::Ptr
    } else {
        contextual_storage(ty, registry)
    }
}

/// Compare a concrete type layout with every emitted copy, independently of
/// proof extraction. Also require the defining module and the isolated
/// expected module to have emitted that layout.
fn check_contextual_layout(
    name: &str,
    checked: &CheckedNominal,
    registry: &TypeRegistry,
    modules: &[MirModule],
    owner: &MirModule,
    expected: &MirModule,
) -> Result<(), EncodingError> {
    let fields = |ctor: &CheckedConstructor| {
        ctor.fields
            .iter()
            .map(|(field, ty)| {
                let storage = contextual_field_storage(name, checked, ty, registry);
                (field.clone(), storage)
            })
            .collect::<Vec<_>>()
    };
    let layouts: Vec<_> = checked.constructors.iter().map(fields).collect();
    for module in modules.iter().chain(std::iter::once(expected)) {
        let mut structs = module.structs.iter().filter(|def| def.name == name);
        let mut sums = module.sum_types.iter().filter(|def| def.name == name);
        let agrees = match (checked.kind, structs.next(), sums.next()) {
            (_, None, None) if !std::ptr::eq(module, owner) && !std::ptr::eq(module, expected) => {
                continue
            }
            (NominalKind::Struct, Some(def), None) => {
                def.fields.len() == layouts[0].len()
                    && def.fields.iter().zip(&layouts[0]).all(
                        |((field, storage), (source, abi))| {
                            Some(field) == source.as_ref() && storage == abi
                        },
                    )
            }
            (NominalKind::Sum, None, Some(def)) => {
                def.variants.len() == checked.constructors.len()
                    && def
                        .variants
                        .iter()
                        .zip(checked.constructors.iter().zip(&layouts))
                        .enumerate()
                        .all(|(tag, (variant, (ctor, fields)))| {
                            variant.name == ctor.name
                                && usize::from(variant.tag) == tag
                                && variant.fields.iter().eq(fields.iter().map(|(_, abi)| abi))
                        })
            }
            _ => false,
        };
        if !agrees || structs.next().is_some() || sums.next().is_some() {
            return Err(
                format!("checked declaration and native MIR layout disagree for `{name}`").into(),
            );
        }
    }
    Ok(())
}

/// Check finite aggregate storage using actual native field slots. A
/// struct-to-sum-to-struct cycle is just as unsized as a struct-only cycle.
/// Lists, queues, tuples and boxed recursive sum payloads are pointer
/// edges, not by-value edges. Their element types are checked separately.
fn check_contextual_aggregate_sizes(
    selected: &TypeRegistry,
    registry: &TypeRegistry,
) -> Result<(), EncodingError> {
    let names = contextual_nominal_names(selected);
    let mut edges = BTreeMap::new();
    for &name in &names {
        let checked = CheckedNominal::read_semantic(name, selected)?;
        let fields = checked
            .constructors
            .iter()
            .flat_map(|ctor| &ctor.fields)
            .filter_map(
                |(_, ty)| match contextual_field_storage(name, &checked, ty, registry) {
                    MirType::Struct(name) | MirType::SumType(name)
                        if names.contains(name.as_str()) =>
                    {
                        Some(name)
                    }
                    _ => None,
                },
            )
            .collect::<Vec<_>>();
        edges.insert(name, fields);
    }
    for &start in &names {
        let mut pending = edges[start].clone();
        let mut seen = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if name == start {
                let kind = if selected.struct_defs.contains_key(start) {
                    "struct"
                } else {
                    "sum"
                };
                return Err(format!("native {kind} `{start}` holds itself by value").into());
            }
            if seen.insert(name.clone()) {
                pending.extend(edges[name.as_str()].iter().cloned());
            }
        }
    }
    Ok(())
}

/// Require exact function slots from the checked signature, not a model
/// approximation of an unsupported source type.
fn check_contextual_function_representation(
    callee: CheckedCallee<'_>,
) -> Result<(), EncodingError> {
    let Ty::Fun(params, result) = callee.signature else {
        return Err("missing checked contextual function signature".into());
    };
    let function = callee.function;
    let result_abi = contextual_storage(result, callee.registry);
    let value_abi = |mut value: &MirExpr| {
        while let MirExpr::Let { body, .. } = value {
            value = body;
        }
        match value.ty() {
            MirType::Tuple(_) => MirType::Ptr,
            ty => ty.clone(),
        }
    };
    let result_agrees = |value: &MirExpr| {
        matches!(value_abi(value), MirType::Never) || value_abi(value) == result_abi
    };
    let mut names = BTreeSet::new();
    if function.is_closure_fn
        || !function.captures.is_empty()
        || function.params.len() != params.len()
        || function.params.iter().zip(params).any(|((name, mir), ty)| {
            !names.insert(name) || *mir != contextual_storage(ty, callee.registry)
        })
        || function.return_type != result_abi
        || !result_agrees(&function.body)
        || function
            .body
            .descendants()
            .into_iter()
            .any(|expr| matches!(expr, MirExpr::Return(value, _) if !result_agrees(value)))
    {
        return Err(format!(
            "checked signature and native MIR representation disagree for `{}`",
            function.name
        )
        .into());
    }
    Ok(())
}

/// Private helper admission shares the checked native representation gate,
/// but does not create a contextual proof model or a synthetic predicate.
pub(crate) fn check_private_helper_representations(
    actual: CheckedCallee<'_>,
    expected: CheckedCallee<'_>,
    helpers: &[CheckedCallee<'_>],
    modules: &[MirModule],
    owner: &MirModule,
    expected_module: &MirModule,
    declarations: &[NominalDeclaration<'_>],
) -> Result<(), EncodingError> {
    check_contextual_representations_with_helpers(
        &TypeRegistry::default(),
        actual,
        expected,
        None,
        helpers,
        modules,
        owner,
        &BTreeMap::new(),
        &BTreeMap::new(),
        expected_module,
        declarations,
    )
}

fn check_contextual_representations_with_helpers(
    selected: &TypeRegistry,
    actual: CheckedCallee<'_>,
    expected: CheckedCallee<'_>,
    premise: Option<CheckedCallee<'_>>,
    helpers: &[CheckedCallee<'_>],
    modules: &[MirModule],
    owner: &MirModule,
    defining_modules: &BTreeMap<&str, &MirModule>,
    nominal_owners: &BTreeMap<String, ContextualNominalOwner<'_>>,
    expected_module: &MirModule,
    declarations: &[NominalDeclaration<'_>],
) -> Result<(), EncodingError> {
    let registries = [actual.registry, expected.registry]
        .into_iter()
        .chain(declarations.iter().map(|decl| decl.registry));
    for callee in [Some(actual), Some(expected), premise]
        .into_iter()
        .flatten()
        .chain(helpers.iter().copied())
    {
        check_contextual_function_representation(callee)?;
    }
    check_contextual_aggregate_sizes(selected, actual.registry)?;
    let mut pending: Vec<_> = actual
        .signature
        .parts()
        .map(|ty| (ty, actual.registry))
        .chain(helpers.iter().flat_map(|helper| {
            helper
                .signature
                .parts()
                .map(move |ty| (ty, helper.registry))
        }))
        .collect();
    for name in contextual_nominal_names(selected) {
        let source_registry = nominal_owners
            .get(name)
            .ok_or("missing contextual nominal declaring registry")?
            .registry;
        // The source binding accepts declarations independently of their
        // native tag range. The representation does not: tags are u8.
        let checked = CheckedNominal::read(name, selected)?;
        if !checked.parameters.is_empty() || checked.origin.is_some() {
            return Err(format!("invalid contextual concrete declaration `{name}`").into());
        }
        require_native_name(name, name, registries.clone(), declarations)?;
        let source = Ty::Con(TyCon::new(name));
        let abi = match checked.kind {
            NominalKind::Struct => MirType::Struct(name.to_owned()),
            NominalKind::Sum => MirType::SumType(name.to_owned()),
        };
        if resolve_type(&source, actual.registry) != abi
            || resolve_type(&source, expected.registry) != abi
            || resolve_type(&source, source_registry) != abi
        {
            return Err(format!("contextual nominal `{name}` has a runtime ABI override").into());
        }
        check_contextual_layout(
            name,
            &checked,
            actual.registry,
            modules,
            defining_modules
                .get(name)
                .copied()
                .ok_or("missing contextual nominal defining module MIR")?,
            expected_module,
        )?;
        // Use the original registry's fields so their references outlive
        // the local declaration used to check the layout.
        if let Some(def) = selected.struct_defs.get(name) {
            pending.extend(def.fields.iter().map(|(_, ty)| (ty, source_registry)));
        }
        if let Some(def) = selected.sum_type_defs.get(name) {
            pending.extend(def.variants.iter().flat_map(|ctor| &ctor.fields).map(
                |field| match field {
                    VariantFieldInfo::Positional(ty) | VariantFieldInfo::Named(_, ty) => {
                        (ty, source_registry)
                    }
                },
            ));
        }
    }

    // Builtin Result/Option instances use a mangled type name at their
    // slots, but their concrete tag and boxed payload layout is the base
    // sum. Check both and refuse any exact-name override of the fallback.
    let mut checked_bases = BTreeSet::new();
    while let Some((ty, source_registry)) = pending.pop() {
        let actual_abi = contextual_storage(ty, actual.registry);
        if actual_abi != contextual_storage(ty, expected.registry)
            || actual_abi != contextual_storage(ty, source_registry)
        {
            return Err(
                format!("checked contextual native representations disagree for `{ty}`").into(),
            );
        }
        let invalid = || {
            EncodingError::from(format!(
                "invalid contextual native representation for `{ty}`"
            ))
        };
        match ty {
            Ty::Con(con) if con.indexed_origin.is_none() => {
                let abi = match con.name.as_str() {
                    "Int" => MirType::Int,
                    "Bool" => MirType::Bool,
                    "String" => MirType::String,
                    "Bytes" => MirType::Ptr,
                    "Float" => MirType::Float,
                    name if selected.struct_defs.contains_key(name) => {
                        MirType::Struct(name.to_owned())
                    }
                    name if selected.sum_type_defs.contains_key(name) => {
                        MirType::SumType(name.to_owned())
                    }
                    _ => return Err(invalid()),
                };
                if actual_abi != abi {
                    return Err(invalid());
                }
            }
            Ty::App(head, args) if matches!(head.as_ref(), Ty::Con(con) if con.indexed_origin.is_none()) =>
            {
                pending.extend(args.iter().map(|ty| (ty, source_registry)));
                match (head.con_name(), args.len()) {
                    (Some("List" | "Set" | "Queue"), 1) | (Some("Map"), 2)
                        if actual_abi == MirType::Ptr => {}
                    (Some("Option"), 1) | (Some("Result"), 2) => {}
                    (Some(name), 0)
                        if selected.struct_defs.contains_key(name)
                            && actual_abi == MirType::Struct(name.to_owned())
                            || selected.sum_type_defs.contains_key(name)
                                && actual_abi == MirType::SumType(name.to_owned()) =>
                    {
                        // The concrete selected declaration is checked above.
                    }
                    _ => return Err(invalid()),
                }

                if let Some(base @ ("Option" | "Result")) = head.con_name() {
                    let MirType::SumType(abi) = actual_abi else {
                        return Err(format!(
                            "invalid contextual native sum representation for `{ty}`"
                        )
                        .into());
                    };
                    require_native_name(base, &abi, registries.clone(), declarations)?;
                    if abi == base
                        || sum_type_base(&abi) != base
                        || modules
                            .iter()
                            .chain(std::iter::once(expected_module))
                            .any(|module| {
                                module.structs.iter().any(|def| def.name == abi)
                                    || module.sum_types.iter().any(|def| def.name == abi)
                            })
                    {
                        return Err(format!(
                            "native MIR layout for `{abi}` does not uniquely fall back to `{base}`"
                        )
                        .into());
                    }
                    let checked = CheckedNominal::read(base, actual.registry)?;
                    if checked != CheckedNominal::read(base, source_registry)? {
                        return Err(format!(
                            "checked contextual declaring builtin layout disagrees for `{base}`"
                        )
                        .into());
                    }
                    if checked_bases.insert(base) {
                        if checked != CheckedNominal::read(base, expected.registry)?
                            || checked.kind != NominalKind::Sum
                            || checked.origin.is_some()
                            || checked.parameters.len() != args.len()
                        {
                            return Err(format!(
                                "checked contextual builtin layout disagrees for `{base}`"
                            )
                            .into());
                        }
                        check_contextual_layout(
                            base,
                            &checked,
                            actual.registry,
                            modules,
                            owner,
                            expected_module,
                        )?;
                    }
                }
            }
            Ty::Tuple(parts) => {
                pending.extend(parts.iter().map(|ty| (ty, source_registry)));
                if actual_abi
                    != if parts.is_empty() {
                        MirType::Unit
                    } else {
                        MirType::Ptr
                    }
                {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

/// Retain the proof model's existing admission restrictions independently
/// of the wider ordinary type-binding fragment.
pub(crate) fn check_contextual_nominal_layouts(
    selected: &TypeRegistry,
    actual: &TypeRegistry,
    expected: &TypeRegistry,
    allow_empty: bool,
) -> Result<(), EncodingError> {
    check_contextual_semantic_layouts(selected, actual, expected, allow_empty)?;
    for name in contextual_nominal_names(selected) {
        let checked = CheckedNominal::read(name, selected)?;
        if !checked.parameters.is_empty()
            || checked.origin.is_some()
            || checked
                .constructors
                .iter()
                .any(|ctor| ctor.fields.iter().any(|(_, ty)| !contextual_field_type(ty)))
        {
            return Err(format!("unsupported contextual nominal layout for `{name}`").into());
        }
    }
    Ok(())
}

fn contextual_field_type(ty: &Ty) -> bool {
    *ty == Ty::int()
        || *ty == Ty::bool()
        || matches!(ty, Ty::Tuple(parts) if parts.len() >= 2 && parts.iter().all(contextual_field_type))
}

fn contextual_model_type(ty: &ModelType, names: &BTreeSet<&str>) -> bool {
    match ty {
        ModelType::Int | ModelType::Bool => true,
        ModelType::Tuple(parts) => parts.iter().all(|ty| contextual_model_type(ty, names)),
        ModelType::Nominal(nominal) => {
            nominal.arguments.is_empty() && names.contains(nominal.head.name.as_str())
        }
        _ => false,
    }
}

fn parameter_symbol(index: usize) -> String {
    format!("_mesh_t{index}")
}

fn index_symbol(index: usize) -> String {
    format!("_mesh_n{index}")
}

impl ModelType {
    fn lean(&self) -> String {
        match self {
            Self::Bool => "Bool".into(),
            Self::Int => "BitVec 64".into(),
            Self::Unit => "Unit".into(),
            Self::Parameter { index, .. } => parameter_symbol(*index),
            Self::Nominal(ty) => ty.lean(),
            Self::List(element) => match element.as_ref() {
                Self::Int | Self::List(_) => format!("List ({})", element.lean()),
                _ => format!("List {}", element.lean()),
            },
            // Lean's product notation is right associative. Parenthesize
            // each Mesh tuple to preserve nesting in any nonfinal position.
            Self::Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(Self::lean)
                    .collect::<Vec<_>>()
                    .join(" × ")
            ),
        }
    }

    fn mir(&self) -> MirType {
        match self {
            Self::Bool => MirType::Bool,
            Self::Int => MirType::Int,
            Self::List(_) | Self::Tuple(_) => MirType::Ptr,
            Self::Unit => MirType::Unit,
            Self::Parameter { abi, .. } => abi.clone(),
            Self::Nominal(ty) => ty.mir(),
        }
    }

    fn require_mir(&self, mir: &MirType) -> Result<(), EncodingError> {
        if self.mir() == *mir {
            Ok(())
        } else {
            Err(format!(
                "kernel model type {} disagrees with MIR type {mir}",
                self.lean()
            )
            .into())
        }
    }

    fn matches_call_slot(&self, mir: &MirType) -> bool {
        // A direct callee's FnPtr can retain a source tuple's shape. Its
        // declared parameter or result uses the boxed Ptr representation.
        match (self, mir) {
            (Self::Tuple(checked), MirType::Tuple(fields)) => {
                checked.len() == fields.len()
                    && checked
                        .iter()
                        .zip(fields)
                        .all(|(ty, field)| ty.matches_call_slot(field))
            }
            _ => *mir == self.mir(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StructuralOrigin {
    Parameter(usize),
    Smaller(usize),
}

impl StructuralOrigin {
    fn smaller(self) -> Self {
        let (Self::Parameter(index) | Self::Smaller(index)) = self;
        Self::Smaller(index)
    }
}

// The admitted executable model is constructed directly from checked MIR.
// Keep the reference printer out of the extraction rules.
#[path = "verify_proof_ir.rs"]
mod ir;
pub(crate) use ir::*;
#[cfg(test)]
#[path = "verify_proof_guarded_flow.rs"]
mod guarded_flow;
#[cfg(test)]
#[path = "verify_proof_guarded_probe.rs"]
pub(crate) mod guarded_probe;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PatternStorage {
    Standalone,
    Inline,
    TupleColumns,
}

struct Encoder<'a, 'session, 'project, 'registry> {
    function: &'a MirFunction,
    name: &'a str,
    params: &'a [ModelType],
    result: &'a ModelType,
    types: &'a mut TypeScope<'session, 'project, 'registry>,
    definition_scope: DefinitionScope,
    source_file: Option<MirSourceId>,
    expression_types: BTreeMap<(u32, u32), &'a Ty>,
    locals: Vec<(&'a str, Term)>,
    next_local: usize,
    decreasing_params: Option<Vec<usize>>,
    arm_refinement: Option<(String, Ty)>,
    arm_variable: Option<TyVar>,
    remaining: usize,
}

impl<'a, 'session, 'project, 'registry> Encoder<'a, 'session, 'project, 'registry> {
    fn define(
        function: &'a MirFunction,
        name: &'a str,
        signature: &Ty,
        params: &'a [ModelType],
        result: &'a ModelType,
        types: &'a mut TypeScope<'session, 'project, 'registry>,
        depth: usize,
        definition_scope: DefinitionScope,
        lowering: Option<&'a LoweredSignature>,
    ) -> Result<Definition, EncodingError> {
        if function.is_closure_fn || !function.captures.is_empty() {
            return Err("unsupported closure function".into());
        }
        if params.len() != function.params.len() {
            return Err("kernel model signature and MIR parameter counts differ".into());
        }
        result.require_mir(&function.return_type)?;
        let mut encoder = Self {
            function,
            name,
            params,
            result,
            types,
            definition_scope,
            source_file: lowering.and_then(|entry| entry.source_file),
            expression_types: lowering
                .into_iter()
                .flat_map(|entry| entry.expression_types.iter())
                .map(|(range, ty)| ((range.start().into(), range.end().into()), ty))
                .collect(),
            locals: Vec::new(),
            next_local: 0,
            decreasing_params: None,
            arm_refinement: None,
            arm_variable: None,
            remaining: 20_000,
        };

        for (index, ((local, mir), ty)) in function.params.iter().zip(params).enumerate() {
            ty.require_mir(mir)?;
            if encoder.lookup(local).is_some() {
                return Err("duplicate kernel model parameter".into());
            }
            let mut term = Term::new(TermKind::Local(LocalId::Parameter(index)), ty.clone());
            if matches!(ty, ModelType::List(_) | ModelType::Nominal(_)) {
                term.origin = Some(StructuralOrigin::Parameter(index));
            }
            encoder.locals.push((local, term));
        }
        #[cfg(test)]
        let body = if encoder.types.session.guarded_flow_probe
            && function
                .body
                .descendants()
                .iter()
                .any(|expr| matches!(expr, MirExpr::Return(..)))
        {
            encoder.probe_function_body(&function.body, depth)?
        } else {
            encoder.expression(&function.body, Some(result), depth)?
        };
        #[cfg(not(test))]
        let body = encoder.expression(&function.body, Some(result), depth)?;
        let mut recursive_aliases: Vec<_> = encoder
            .types
            .recursive_aliases
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        recursive_aliases.sort_unstable();
        Ok(Definition {
            recursive_aliases,
            native_symbol: function.name.clone(),
            signature: signature.clone(),
            scope: definition_scope,
            display_name: name.to_owned(),
            checked_source: lowering.map(|entry| CheckedSource {
                name: entry.source_name.clone(),
                file: entry.source_file,
                start: entry.declaration.start().into(),
                end: entry.declaration.end().into(),
            }),
            rigid_parameters: encoder.types.parameters.to_vec(),
            rigid_kinds: encoder.types.rigid_kinds.clone(),
            params: params.to_vec(),
            result: result.clone(),
            body,
            decreasing_parameter: encoder.decreasing_params.map(|indices| indices[0]),
        })
    }

    fn check_call_abi(
        name: &str,
        params: &[ModelType],
        result: &ModelType,
        mir_params: &[MirType],
        mir_result: &MirType,
    ) -> Result<(), EncodingError> {
        if params.len() != mir_params.len()
            || !params
                .iter()
                .zip(mir_params)
                .all(|(ty, mir)| ty.matches_call_slot(mir))
            || !result.matches_call_slot(mir_result)
        {
            return Err(format!("MIR call ABI disagrees with checked function `{name}`").into());
        }
        Ok(())
    }

    fn lookup(&self, name: &str) -> Option<&Term> {
        self.locals
            .iter()
            .rev()
            .find(|(local, _)| *local == name)
            .map(|(_, term)| term)
    }

    fn fresh(&mut self) -> LocalId {
        let name = LocalId::Generated(self.next_local);
        self.next_local += 1;
        name
    }

    fn checked_arm_type(&mut self, ty: &Ty) -> Result<Ty, EncodingError> {
        let Some((name, value)) = &self.arm_refinement else {
            return Ok(ty.clone());
        };
        fn bind(
            ty: &Ty,
            binder: Option<&str>,
            identity: &mut Option<TyVar>,
        ) -> Result<Ty, EncodingError> {
            match ty {
                Ty::Nat(index) => {
                    let (leaf, _) = index_parts(index)?;
                    if let NatIndex::Variable(var) = leaf {
                        let binder =
                            binder.ok_or("open Nat index in a ground kernel model case arm")?;
                        if identity.is_some_and(|prior| prior != *var) {
                            return Err(
                                "multiple checked Nat witnesses for one kernel model case arm"
                                    .into(),
                            );
                        }
                        *identity = Some(*var);
                        return Ok(Ty::Nat(
                            index.map_leaf(|_| NatIndex::Parameter(binder.into())),
                        ));
                    }
                    Ok(ty.clone())
                }
                _ => {
                    let mut error = None;
                    let result = ty.map_parts(|part| match bind(part, binder, identity) {
                        Ok(ty) => ty,
                        Err(reason) => {
                            error = Some(reason);
                            part.clone()
                        }
                    });
                    error.map_or(Ok(result), Err)
                }
            }
        }
        let ty = ty.replace_cons(&mut |con| {
            (con.indexed_origin.is_none() && con.name == *name).then(|| value.clone())
        });
        bind(
            &ty,
            self.types
                .arm_binder
                .as_ref()
                .map(|(binder, _)| binder.as_str()),
            &mut self.arm_variable,
        )
    }

    fn expression(
        &mut self,
        expr: &'a MirExpr,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let mut translate = || {
            if depth >= 96 || self.remaining == 0 {
                return Err("kernel model MIR encoding budget exhausted".into());
            }
            self.remaining -= 1;
            let checked = expr
                .source_span()
                .filter(|location| Some(location.file) == self.source_file)
                .and_then(|location| {
                    self.expression_types
                        .get(&(location.span.start, location.span.end))
                        .copied()
                })
                .map(|ty| {
                    let ty = self.checked_arm_type(ty)?;
                    self.types.source(&ty)
                })
                .transpose()?;
            if let (Some(checked), Some(expected)) = (&checked, expected) {
                if checked != expected {
                    return Err(format!(
                        "conflicting checked expression type {}, expected {}",
                        checked.lean(),
                        expected.lean(),
                    )
                    .into());
                }
            }
            let expected = checked.as_ref().or(expected);
            let mut term = self.encode(expr, expected, depth + 1)?;
            term.location = expr.source_span().or(term.location);
            match expr {
                // A let stores its initializer's MIR type and returns its continuation.
                MirExpr::Let { .. } => {}
                // MIR reports Never for the jump. The stored call type is its final
                // result when represented as a Lean call.
                MirExpr::TailCall { ty, .. } => term.ty.require_mir(ty)?,
                _ => term.ty.require_mir(expr.ty())?,
            }
            if let Some(expected) = expected.filter(|&ty| &term.ty != ty) {
                return Err(format!(
                    "expected kernel model type {}, got {}",
                    expected.lean(),
                    term.ty.lean()
                )
                .into());
            }
            Ok(term)
        };
        translate().map_err(|mut error: EncodingError| {
            error.location = error.location.or(expr.source_span());
            error
        })
    }

    fn encode(
        &mut self,
        expr: &'a MirExpr,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        Ok(match expr {
            MirExpr::BoolLit(value, _) => Term::new(TermKind::Bool(*value), ModelType::Bool),
            MirExpr::IntLit(value, _) => Term::new(TermKind::Int(*value), ModelType::Int),
            MirExpr::Unit => Term::new(TermKind::Unit, ModelType::Unit),
            MirExpr::Var(name, _) => {
                let term = self
                    .lookup(name)
                    .cloned()
                    .ok_or("unsupported non-local MIR value")?;
                if let Some((index, value)) = &self.arm_refinement {
                    if self.types.substitute(&term.ty, index, value)? != term.ty {
                        return Err("unsupported reference to a dependent local outside its kernel model case arm".into());
                    }
                }
                term
            }
            MirExpr::UnaryOp { op, operand, .. } => {
                let ty = match op {
                    UnaryOp::Neg => ModelType::Int,
                    UnaryOp::Not => ModelType::Bool,
                };
                let operand = self.expression(operand, Some(&ty), depth)?;
                Term::new(TermKind::Unary(*op, Box::new(operand)), ty)
            }
            MirExpr::BinOp {
                op: BinOp::Concat,
                lhs,
                rhs,
                ..
            } => self.list_concat(lhs, rhs, expected, depth)?,
            MirExpr::BinOp { op, lhs, rhs, .. } => self.binary(*op, lhs, rhs, depth)?,
            MirExpr::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                let cond = self.expression(cond, Some(&ModelType::Bool), depth)?;
                let yes = self.expression(then_body, expected, depth)?;
                let no = self.expression(else_body, Some(&yes.ty), depth)?;
                let ty = yes.ty.clone();
                Term::new(
                    TermKind::If(Box::new(cond), Box::new(yes), Box::new(no)),
                    ty,
                )
            }
            MirExpr::Let {
                name,
                ty,
                value,
                body,
            } => {
                let value = self.expression(value, None, depth)?;
                value.ty.require_mir(ty)?;
                let symbol = self.fresh();
                let mut local = Term::new(TermKind::Local(symbol), value.ty.clone());
                local.origin = value.origin;
                self.locals.push((name, local));
                let body = self.expression(body, expected, depth);
                self.locals.pop();
                let body = body?;
                let ty = body.ty.clone();
                Term::new(TermKind::Let(symbol, Box::new(value), Box::new(body)), ty)
            }
            MirExpr::Block(expressions, _) => {
                let Some((last, discarded)) = expressions.split_last() else {
                    return Ok(Term::new(TermKind::Unit, ModelType::Unit));
                };
                let mut block = Vec::new();
                for step in discarded {
                    block.push(self.expression(step, None, depth)?);
                }
                let last = self.expression(last, expected, depth)?;
                let ty = last.ty.clone();
                block.push(last);
                Term::new(TermKind::Block(block), ty)
            }
            MirExpr::ListLit { elements, .. } => self.list_literal(elements, expected, depth)?,
            MirExpr::ConstructVariant {
                type_name,
                variant,
                fields,
                ty,
                ..
            } => {
                let nominal = self.types.construction_type(ty, expected)?;
                if nominal.kind != NominalKind::Sum || nominal.abi_name != *type_name {
                    return Err(
                        "kernel model variant construction disagrees with its nominal type".into(),
                    );
                }
                let (symbol, types) =
                    self.types.session.nominals[&nominal.key].constructor(variant)?;
                if types.len() != fields.len() {
                    return Err(
                        "kernel model variant construction has the wrong field count".into(),
                    );
                }
                let mut values = Vec::new();
                for (field, (_, checked)) in fields.iter().zip(&types) {
                    values.push(self.expression(field, Some(&checked.ty), depth)?);
                }
                Term::new(
                    TermKind::Construct(symbol, values),
                    ModelType::Nominal(nominal),
                )
            }
            MirExpr::StructLit {
                name, fields, ty, ..
            } => self.struct_literal(name, fields, ty, expected, depth)?,
            MirExpr::FieldAccess { object, field, .. } => {
                self.field_access(object, field, depth)?
            }
            #[cfg(test)]
            MirExpr::Match {
                scrutinee, arms, ..
            } if self.types.session.guarded_tuple_probe
                && arms
                    .iter()
                    .any(|arm| matches!(&arm.pattern, MirPattern::Tuple(_))) =>
            {
                self.probe_tuple_value(scrutinee, arms, expected, depth)?
            }
            MirExpr::Match {
                scrutinee, arms, ..
            } => self.match_expression(scrutinee, arms, expected, depth)?,
            MirExpr::Call { func, args, .. } => {
                let MirExpr::Var(name, MirType::FnPtr(params, result)) = func.as_ref() else {
                    return Err("unsupported indirect MIR call".into());
                };
                if self.lookup(name).is_some() {
                    return Err("unsupported MIR call through a local binding".into());
                }
                if name == "mesh_list_new" && params.is_empty() && **result == MirType::Ptr {
                    if self.function.name == *name || !args.is_empty() {
                        return Err("invalid kernel model empty list call".into());
                    }
                    Self::empty_list(expected)?
                } else if name == "mesh_list_concat"
                    && params.as_slice() == [MirType::Ptr, MirType::Ptr]
                    && **result == MirType::Ptr
                {
                    let [left, right] = args.as_slice() else {
                        return Err("invalid kernel model list concatenation call".into());
                    };
                    self.list_concat(left, right, expected, depth)?
                } else if name == "__mesh_make_tuple" {
                    if args.len() < 2
                        || params.len() != args.len()
                        || !(params.iter().all(|ty| *ty == MirType::Int)
                            || params.iter().eq(args.iter().map(MirExpr::ty)))
                        || **result != MirType::Ptr
                    {
                        return Err("invalid kernel model tuple allocation intrinsic".into());
                    }
                    self.tuple_literal(args, expected, depth)?
                } else if matches!(
                    name.as_str(),
                    "mesh_tuple_first" | "mesh_tuple_second" | "mesh_tuple_nth" | "mesh_tuple_size"
                ) && **result == MirType::Int
                {
                    self.tuple_access(name, params, args, depth)?
                } else if name.starts_with("mesh_") || name.starts_with("__mesh_") {
                    // Native codegen intercepts runtime and intrinsic names before direct calls.
                    return Err(format!("unsupported MIR call to `{name}`").into());
                } else if name == &self.function.name
                    || self
                        .types
                        .recursive_aliases
                        .is_some_and(|aliases| aliases.contains(name))
                {
                    Self::check_call_abi(name, self.params, self.result, params, result)?;
                    self.recur(args, depth)?
                } else {
                    if self.definition_scope != DefinitionScope::Project {
                        return Err(format!("unsupported MIR call to `{name}`").into());
                    }
                    if args.len() != params.len() {
                        return Err(format!("MIR call to `{name}` has the wrong arity").into());
                    }
                    let helper = self.types.session.helper(name, depth)?;
                    Self::check_call_abi(name, &helper.params, &helper.result, params, result)?;
                    // Native calls evaluate every argument, even when the callee ignores it.
                    let arguments = args
                        .iter()
                        .zip(&helper.params)
                        .map(|(arg, ty)| self.expression(arg, Some(ty), depth))
                        .collect::<Result<_, _>>()?;
                    Term::new(
                        TermKind::Call {
                            definition: helper.definition,
                            display: helper.symbol,
                            arguments,
                        },
                        helper.result,
                    )
                }
            }
            MirExpr::TailCall { args, .. } if self.function.has_tail_calls => {
                self.recur(args, depth)?
            }
            MirExpr::Shaped { value, .. } => self.expression(value, expected, depth)?,
            _ => {
                return Err(format!(
                    "unsupported kernel model MIR expression of type {}",
                    expr.ty()
                )
                .into());
            }
        })
    }

    fn struct_literal(
        &mut self,
        name: &str,
        fields: &'a [(String, MirExpr)],
        mir: &MirType,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let nominal = self.types.construction_type(mir, expected)?;
        if nominal.kind != NominalKind::Struct || nominal.abi_name != name {
            return Err("kernel model struct construction disagrees with its nominal type".into());
        }
        let (symbol, types) = self.types.session.nominals[&nominal.key].constructor("mk")?;
        if fields.len() != types.len() {
            return Err(
                "kernel model struct literal must initialize every field exactly once".into(),
            );
        }
        let mut values = vec![None; fields.len()];
        let mut bindings = Vec::new();
        for (name, field) in fields {
            let index = types
                .iter()
                .position(|(declared, _)| declared.as_ref() == Some(name))
                .ok_or_else(|| format!("unknown kernel model struct field `{name}`"))?;
            if values[index].is_some() {
                return Err(format!("duplicate kernel model struct field `{name}`").into());
            }
            let field = self.expression(field, Some(&types[index].1.ty), depth)?;
            let local = self.fresh();
            values[index] = Some(Term::new(TermKind::Local(local), field.ty.clone()));
            bindings.push((local, field));
        }
        Ok(Term::new(
            TermKind::Struct {
                constructor: symbol,
                bindings,
                fields: values.into_iter().map(Option::unwrap).collect(),
            },
            ModelType::Nominal(nominal),
        ))
    }

    fn field_access(
        &mut self,
        object: &'a MirExpr,
        field: &str,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let object_ty = object.ty();
        let value = self.expression(object, None, depth)?;
        value.ty.require_mir(object_ty)?;
        let ModelType::Nominal(nominal) = &value.ty else {
            return Err("kernel model field access requires an exact checked struct type".into());
        };
        if nominal.kind != NominalKind::Struct {
            return Err("kernel model field access is only defined on structs".into());
        }
        let (symbol, types) = self.types.session.nominals[&nominal.key].constructor("mk")?;
        let selected = types
            .iter()
            .position(|(name, _)| name.as_deref() == Some(field))
            .ok_or_else(|| format!("unknown kernel model struct field `{field}`"))?;
        let ty = types[selected].1.ty.clone();
        let local = self.fresh();
        Ok(Term::new(
            TermKind::Field {
                object: Box::new(value),
                constructor: symbol,
                field: selected,
                arity: types.len(),
                local,
            },
            ty,
        ))
    }

    fn binary(
        &mut self,
        op: BinOp,
        lhs: &'a MirExpr,
        rhs: &'a MirExpr,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let left = self.expression(lhs, None, depth)?;
        let right = self.expression(rhs, Some(&left.ty), depth)?;
        #[cfg(test)]
        if self.types.session.guarded_probe {
            use BinOp::*;
            if left.ty == ModelType::Int && matches!(op, Div | Mod) {
                let operator = if op == Div {
                    BinaryOperator::ProbeDiv
                } else {
                    BinaryOperator::ProbeRem
                };
                return Ok(Term::new(
                    TermKind::Binary(operator, Box::new(left), Box::new(right)),
                    ModelType::Int,
                ));
            }
            if left.ty == ModelType::Bool {
                // Only the selected RHS is evaluated for native boolean
                // operators. Do not conflate these with strict comparisons.
                let literal = |b| Box::new(Term::new(TermKind::Bool(b), ModelType::Bool));
                let (yes, no) = match op {
                    And => (Box::new(right), literal(false)),
                    Or => (literal(true), Box::new(right)),
                    Lt | Gt | LtEq | GtEq => {
                        return Err("guarded contextual probe refuses Bool ordering".into());
                    }
                    _ => {
                        return self.total_binary(op, left, right);
                    }
                };
                return Ok(Term::new(
                    TermKind::If(Box::new(left), yes, no),
                    ModelType::Bool,
                ));
            }
        }
        self.total_binary(op, left, right)
    }

    fn total_binary(&mut self, op: BinOp, left: Term, right: Term) -> Result<Term, EncodingError> {
        use BinOp::*;
        // Native Bool values order false before true. Admit both checked
        // operands and normalize comparisons to the existing logical terms,
        // matching the scalar DAG without extending any proof calculus.
        if left.ty == ModelType::Bool && matches!(op, Lt | Gt | LtEq | GtEq) {
            let (negated, other, operator) = match op {
                Lt => (left, right, BinaryOperator::And),
                Gt => (right, left, BinaryOperator::And),
                LtEq => (left, right, BinaryOperator::Or),
                GtEq => (right, left, BinaryOperator::Or),
                _ => unreachable!(),
            };
            let not = Term::new(
                TermKind::Unary(UnaryOp::Not, Box::new(negated)),
                ModelType::Bool,
            );
            return Ok(Term::new(
                TermKind::Binary(operator, Box::new(not), Box::new(other)),
                ModelType::Bool,
            ));
        }
        let (operator, result) = match (op, &left.ty) {
            (Eq, ModelType::Bool | ModelType::Int) => (BinaryOperator::Eq, ModelType::Bool),
            (NotEq, ModelType::Bool | ModelType::Int) => (BinaryOperator::NotEq, ModelType::Bool),
            (And, ModelType::Bool) => (BinaryOperator::And, ModelType::Bool),
            (Or, ModelType::Bool) => (BinaryOperator::Or, ModelType::Bool),
            (Add, ModelType::Int) => (BinaryOperator::Add, ModelType::Int),
            (Sub, ModelType::Int) => (BinaryOperator::Sub, ModelType::Int),
            (Mul, ModelType::Int) => (BinaryOperator::Mul, ModelType::Int),
            (Lt, ModelType::Int) => (BinaryOperator::SignedLt, ModelType::Bool),
            (Gt, ModelType::Int) => (BinaryOperator::SignedGt, ModelType::Bool),
            (LtEq, ModelType::Int) => (BinaryOperator::SignedLe, ModelType::Bool),
            (GtEq, ModelType::Int) => (BinaryOperator::SignedGe, ModelType::Bool),
            _ => return Err(format!("unsupported kernel model binary operator {op:?}").into()),
        };
        Ok(Term::new(
            TermKind::Binary(operator, Box::new(left), Box::new(right)),
            result,
        ))
    }

    fn empty_list(expected: Option<&ModelType>) -> Result<Term, EncodingError> {
        let Some(ty @ ModelType::List(_)) = expected else {
            return Err("empty list needs a concrete List<T> context".into());
        };
        Ok(Term::new(TermKind::List(Vec::new()), ty.clone()))
    }

    fn list_literal(
        &mut self,
        elements: &'a [MirExpr],
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let Some((first, rest)) = elements.split_first() else {
            return Self::empty_list(expected);
        };
        let hint = match expected {
            Some(ModelType::List(element)) => Some(element.as_ref()),
            _ => None,
        };
        let first = self.expression(first, hint, depth)?;
        let first_ty = first.ty.clone();
        let mut elements = vec![first];
        for element in rest {
            elements.push(self.expression(element, Some(&first_ty), depth)?);
        }
        Ok(Term::new(
            TermKind::List(elements),
            ModelType::List(Box::new(first_ty)),
        ))
    }

    fn list_concat(
        &mut self,
        lhs: &'a MirExpr,
        rhs: &'a MirExpr,
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let left = self.expression(lhs, expected, depth)?;
        if !matches!(left.ty, ModelType::List(_)) {
            return Err("kernel model concatenation requires lists".into());
        }
        let right = self.expression(rhs, Some(&left.ty), depth)?;
        let ty = left.ty.clone();
        Ok(Term::new(
            TermKind::Concat(Box::new(left), Box::new(right)),
            ty,
        ))
    }

    fn tuple_literal(
        &mut self,
        elements: &'a [MirExpr],
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let hints = match expected {
            Some(ModelType::Tuple(fields)) if fields.len() == elements.len() => Some(fields),
            Some(_) => return Err("kernel model tuple construction disagrees with its type".into()),
            None => None,
        };
        let mut values = Vec::new();
        let mut types = Vec::new();
        for (index, element) in elements.iter().enumerate() {
            let field = self.expression(element, hints.map(|fields| &fields[index]), depth)?;
            types.push(field.ty.clone());
            values.push(field);
        }
        Ok(Term::new(TermKind::Tuple(values), ModelType::Tuple(types)))
    }

    fn tuple_access(
        &mut self,
        name: &str,
        params: &[MirType],
        args: &'a [MirExpr],
        depth: usize,
    ) -> Result<Term, EncodingError> {
        let (object, index) = match (name, params, args) {
            ("mesh_tuple_first", [MirType::Ptr], [object]) => (object, Some(0)),
            ("mesh_tuple_second", [MirType::Ptr], [object]) => (object, Some(1)),
            ("mesh_tuple_size", [MirType::Ptr], [object]) => (object, None),
            (
                "mesh_tuple_nth",
                [MirType::Ptr, MirType::Int],
                [object, MirExpr::IntLit(i, MirType::Int)],
            ) => {
                let index = usize::try_from(*i).map_err(|_| "invalid kernel model tuple index")?;
                (object, Some(index))
            }
            _ => {
                return Err(
                    "kernel model tuple access requires the native ABI and a constant index".into(),
                )
            }
        };
        let tuple = self.expression(object, None, depth)?;
        let ModelType::Tuple(fields) = &tuple.ty else {
            return Err("kernel model tuple access requires a concrete tuple".into());
        };
        let Some(index) = index else {
            let size = fields.len();
            return Ok(Term::new(
                TermKind::TupleSize(Box::new(tuple), size),
                ModelType::Int,
            ));
        };
        let selected = fields
            .get(index)
            .ok_or("kernel model tuple index out of bounds")?
            .clone();
        Ok(Term::new(
            TermKind::TupleField(Box::new(tuple), index),
            selected,
        ))
    }

    fn match_expression(
        &mut self,
        scrutinee: &'a MirExpr,
        arms: &'a [MirMatchArm],
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        if arms.is_empty() {
            return Err("empty kernel model case".into());
        }
        let subject = self.expression(scrutinee, None, depth)?;
        subject.ty.require_mir(scrutinee.ty())?;
        if let ModelType::Nominal(nominal) = &subject.ty {
            let definition = &self.types.session.nominals[&nominal.key];
            if arms.iter().any(|arm| {
                matches!(&arm.pattern, MirPattern::Constructor { variant, .. }
                    if definition.constructors.iter().any(|ctor| ctor.name == *variant && ctor.needs_refinement))
            }) {
                return self.dependent_match(scrutinee, &subject, nominal, arms, expected, depth);
            }
        }
        let storage = match scrutinee {
            // Native codegen can put a direct tuple scrutinee's inputs
            // in inline stack columns instead of allocating a boxed tuple.
            MirExpr::Call { func, .. } if matches!(func.as_ref(), MirExpr::Var(name, _) if name == "__mesh_make_tuple") => {
                PatternStorage::TupleColumns
            }
            _ => PatternStorage::Standalone,
        };
        let mut branches = Vec::new();
        let mut result = expected.cloned();
        for arm in arms {
            if let Some(guard) = &arm.guard {
                return Err(EncodingError {
                    code: mesh_diagnostics::Code::LawUnsupported,
                    reason: "unsupported guard on a kernel model pattern".into(),
                    location: guard.source_span(),
                });
            }
            let count = self.locals.len();
            let pattern = self.pattern(
                &arm.pattern,
                &subject.ty,
                subject.origin,
                storage,
                count,
                depth,
            )?;
            let body = self.expression(&arm.body, result.as_ref(), depth);
            self.locals.truncate(count);
            let body = body?;
            result = Some(body.ty.clone());
            branches.push((pattern, body));
        }
        Ok(Term::new(
            TermKind::Match(Box::new(subject), branches),
            result.expect("each arm determines a type"),
        ))
    }

    fn dependent_match(
        &mut self,
        scrutinee: &'a MirExpr,
        subject: &Term,
        nominal: &NominalType,
        arms: &'a [MirMatchArm],
        expected: Option<&ModelType>,
        depth: usize,
    ) -> Result<Term, EncodingError> {
        if self.arm_refinement.is_some() {
            return Err(
                "nested dependent Nat index refinements are unsupported in the kernel model".into(),
            );
        }
        let result =
            expected.ok_or("a dependent kernel model case needs an exact checked result type")?;
        let (family, _) = self.types.checked_nominal(&nominal.head.name)?;
        let [position] = family.index_positions.as_slice() else {
            return Err("dependent kernel model cases require exactly one Nat index".into());
        };
        let Ty::Nat(NatIndex::Parameter(name)) = &nominal.arguments[*position] else {
            return Err("dependent kernel model cases require a bare rigid Nat index".into());
        };
        let index = self.types.model_index(&nominal.arguments[*position])?;
        let mut branches = Vec::new();
        for arm in arms {
            if let Some(guard) = &arm.guard {
                return Err(EncodingError {
                    code: mesh_diagnostics::Code::LawUnsupported,
                    reason: "unsupported guard on a dependent kernel model pattern".into(),
                    location: guard.source_span(),
                });
            }
            let MirPattern::Constructor { variant, .. } = &arm.pattern else {
                return Err(
                    "dependent kernel model cases require explicit constructor arms".into(),
                );
            };
            let constructor = family
                .constructors
                .iter()
                .find(|ctor| ctor.name == *variant)
                .and_then(|ctor| ctor.indexed.as_ref())
                .ok_or("missing checked indexed constructor in a dependent kernel model case")?;
            let Ty::App(_, constructor_args) = &constructor.result else {
                return Err(
                    "invalid checked constructor result in a dependent kernel model case".into(),
                );
            };
            let Ty::Nat(constructor_index) = &constructor_args[*position] else {
                return Err(
                    "missing checked constructor Nat index in a dependent kernel model case".into(),
                );
            };
            let (index_pattern, replacement) = match IndexForm::read(constructor_index)? {
                ground @ IndexForm::Ground(value) => {
                    (IndexPattern::Ground(value), Ty::Nat(ground.into_index()))
                }
                IndexForm::Rigid(parameter, successors)
                    if constructor.parameters.as_slice() == [parameter] =>
                {
                    let symbol = self.fresh();
                    let binder = format!("\0mesh_model_arm{symbol}");
                    if self.types.parameters.contains(&binder) {
                        return Err(
                            "rigid kernel model parameter collides with a case arm binder".into(),
                        );
                    }
                    let index_pattern = IndexPattern::Successors(symbol, successors);
                    let replacement = Ty::Nat(IndexForm::Rigid(&binder, successors).into_index());
                    self.types.arm_binder = Some((binder, symbol));
                    (index_pattern, replacement)
                }
                _ => {
                    return Err(
                        "unsupported constructor Nat witnesses in a dependent kernel model case"
                            .into(),
                    )
                }
            };
            self.arm_refinement = Some((name.clone(), replacement.clone()));
            let scope = self.locals.len();
            let branch = (|| {
                let ty = self.types.substitute(&subject.ty, name, &replacement)?;
                let ModelType::Nominal(refined) = &ty else {
                    unreachable!("an index substitution preserves the nominal head");
                };
                if nominal
                    .arguments
                    .iter()
                    .zip(&refined.arguments)
                    .enumerate()
                    .any(|(arg, (before, after))| arg != *position && before != after)
                {
                    return Err("dependent kernel model case refines a family type argument".into());
                }
                let mut pattern = self.pattern(
                    &arm.pattern,
                    &ty,
                    subject.origin,
                    PatternStorage::Standalone,
                    scope,
                    depth,
                )?;
                if let Some(local) = scrutinee.var_name() {
                    let symbol = self.fresh();
                    pattern = Pattern {
                        ty: ty.clone(),
                        kind: PatternKind::Alias(symbol, Box::new(pattern)),
                    };
                    self.locals.insert(
                        scope,
                        (
                            local,
                            Term {
                                kind: TermKind::Local(symbol),
                                location: None,
                                ty,
                                origin: subject.origin,
                            },
                        ),
                    );
                }
                let result = self.types.substitute(result, name, &replacement)?;
                let body = self.expression(&arm.body, Some(&result), depth)?;
                Ok::<_, EncodingError>((pattern, body))
            })();
            self.locals.truncate(scope);
            self.arm_refinement = None;
            self.arm_variable = None;
            self.types.arm_binder = None;
            let (pattern, body) = branch?;
            branches.push((index_pattern, pattern, body));
        }
        Ok(Term::new(
            TermKind::DependentMatch {
                subject: Box::new(subject.clone()),
                index,
                index_parameter: name.clone(),
                branches,
            },
            result.clone(),
        ))
    }

    fn pattern(
        &mut self,
        pattern: &'a MirPattern,
        ty: &ModelType,
        origin: Option<StructuralOrigin>,
        storage: PatternStorage,
        scope: usize,
        depth: usize,
    ) -> Result<Pattern, EncodingError> {
        if depth >= 96 || self.remaining == 0 {
            return Err("kernel model MIR encoding budget exhausted".into());
        }
        self.remaining -= 1;
        let kind = match (pattern, ty) {
            (MirPattern::Wildcard, _) => PatternKind::Wildcard,
            (MirPattern::Var(local, mir), _) => {
                ty.require_mir(mir)?;
                if self.locals[scope..].iter().any(|(name, _)| *name == local) {
                    return Err("duplicate kernel model pattern binding".into());
                }
                let symbol = self.fresh();
                self.locals.push((
                    local,
                    Term {
                        kind: TermKind::Local(symbol),
                        location: None,
                        ty: ty.clone(),
                        origin,
                    },
                ));
                PatternKind::Bind(symbol)
            }
            (MirPattern::Literal(MirLiteral::Bool(value)), ModelType::Bool) => {
                PatternKind::Bool(*value)
            }
            (MirPattern::Literal(MirLiteral::Int(value)), ModelType::Int) => {
                PatternKind::Int(*value)
            }
            (MirPattern::ListNil, ModelType::List(_)) => PatternKind::Nil,
            (
                MirPattern::ListCons {
                    head,
                    tail,
                    elem_ty,
                },
                ModelType::List(element),
            ) => {
                element.require_mir(elem_ty)?;
                // The native decision tree tests length before loading either field.
                let head = self.pattern(
                    head,
                    element,
                    None,
                    PatternStorage::Standalone,
                    scope,
                    depth + 1,
                )?;
                let tail_origin = origin.map(StructuralOrigin::smaller);
                let tail = self.pattern(
                    tail,
                    ty,
                    tail_origin,
                    PatternStorage::Standalone,
                    scope,
                    depth + 1,
                )?;
                PatternKind::Cons(Box::new(head), Box::new(tail))
            }
            (MirPattern::Tuple(fields), ModelType::Tuple(types)) if fields.len() == types.len() => {
                let element_storage = if storage == PatternStorage::TupleColumns {
                    PatternStorage::Inline
                } else {
                    PatternStorage::Standalone
                };
                let fields = fields
                    .iter()
                    .zip(types)
                    .map(|(field, ty)| {
                        self.pattern(field, ty, None, element_storage, scope, depth + 1)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                PatternKind::Tuple(fields)
            }
            (MirPattern::Tuple(fields), ModelType::Unit) if fields.is_empty() => PatternKind::Unit,
            (
                MirPattern::Constructor {
                    type_name,
                    variant,
                    fields,
                    ..
                },
                ModelType::Nominal(nominal),
            ) if nominal.kind == NominalKind::Sum && nominal.abi_name == *type_name => {
                let definition = &self.types.session.nominals[&nominal.key];
                let (symbol, types) = definition.constructor(variant)?;
                if types.len() != fields.len() {
                    return Err("kernel model constructor pattern has the wrong field count".into());
                }
                let byte_overlay =
                    storage == PatternStorage::Inline && !definition.has_pointer_layout();
                let mut patterns = Vec::new();
                for (pattern, (_, field)) in fields.iter().zip(&types) {
                    let field_ty = &field.ty;
                    // An embedded byte-backed sum has ABI alignment one even
                    // when a variant overlay requires an aligned payload load.
                    if byte_overlay && !matches!(pattern, MirPattern::Wildcard) {
                        let needs_alignment = match (&field.storage, field_ty) {
                            (MirType::Bool | MirType::Unit, _) => false,
                            (MirType::SumType(_), ModelType::Nominal(inner)) => {
                                self.types.session.nominals[&inner.key].has_pointer_layout()
                            }
                            _ => true,
                        };
                        if needs_alignment {
                            return Err(format!("native inline payload of `{type_name}.{variant}` has no guaranteed alignment").into());
                        }
                    }
                    let field_storage = if matches!(field.storage, MirType::SumType(_)) {
                        PatternStorage::Inline
                    } else {
                        PatternStorage::Standalone
                    };
                    let same_family = matches!(field_ty, ModelType::Nominal(inner)
                        if nominal.head.indexed_origin.is_some() && nominal.head == inner.head
                        && nominal.arguments.iter().filter(|arg| !matches!(arg, Ty::Nat(_)))
                        .eq(inner.arguments.iter().filter(|arg| !matches!(arg, Ty::Nat(_)))));
                    let field_origin = if ty == field_ty || same_family {
                        origin.map(StructuralOrigin::smaller)
                    } else {
                        None
                    };
                    patterns.push(self.pattern(
                        pattern,
                        field_ty,
                        field_origin,
                        field_storage,
                        scope,
                        depth + 1,
                    )?);
                }
                PatternKind::Constructor(symbol, patterns)
            }
            (MirPattern::Struct { name, fields }, ModelType::Nominal(nominal))
                if nominal.kind == NominalKind::Struct && nominal.abi_name == *name =>
            {
                let (symbol, types) =
                    self.types.session.nominals[&nominal.key].constructor("mk")?;
                if types.len() != fields.len() {
                    return Err("kernel model struct pattern has the wrong field count".into());
                }
                let mut patterns = Vec::new();
                for ((field, mir, pattern), (declared, checked)) in fields.iter().zip(&types) {
                    if Some(field) != declared.as_ref() {
                        return Err(
                            "kernel model struct pattern disagrees with field layout".into()
                        );
                    }
                    checked.ty.require_mir(mir)?;
                    patterns.push(self.pattern(
                        pattern,
                        &checked.ty,
                        None,
                        PatternStorage::Inline,
                        scope,
                        depth + 1,
                    )?);
                }
                PatternKind::Constructor(symbol, patterns)
            }
            _ => return Err(format!("unsupported kernel model pattern for {}", ty.lean()).into()),
        };
        Ok(Pattern {
            ty: ty.clone(),
            kind,
        })
    }

    fn recur(&mut self, args: &'a [MirExpr], depth: usize) -> Result<Term, EncodingError> {
        if args.len() != self.params.len() {
            return Err("kernel model recursive call has the wrong arity".into());
        }
        let substitution = if let Some((name, refined)) = &self.arm_refinement {
            let mut recursive_index = None;
            for (position, (arg, param)) in args.iter().zip(self.params).enumerate() {
                let Some(local) = arg.var_name().and_then(|local| self.lookup(local)) else {
                    continue;
                };
                if !matches!(local.origin, Some(StructuralOrigin::Smaller(root)) if root == position)
                {
                    continue;
                }
                let (ModelType::Nominal(original), ModelType::Nominal(smaller)) =
                    (param, &local.ty)
                else {
                    continue;
                };
                for (before, after) in original.arguments.iter().zip(&smaller.arguments) {
                    if matches!(before, Ty::Nat(NatIndex::Parameter(parameter)) if parameter == name)
                    {
                        if recursive_index.is_some_and(|other| other != after) {
                            return Err(
                                "recursive kernel model call has conflicting Nat indices".into()
                            );
                        }
                        recursive_index = Some(after);
                    }
                }
            }
            Some((name.clone(), recursive_index.unwrap_or(refined).clone()))
        } else {
            None
        };
        let mut rigid_arguments = Vec::new();
        for (position, parameter) in self.types.parameters.iter().enumerate() {
            let argument = match &substitution {
                Some((name, index)) if parameter == name => {
                    RigidArgument::Index(self.types.model_index(index)?)
                }
                _ => RigidArgument::Parameter(position, self.types.rigid_kinds[position]),
            };
            rigid_arguments.push(argument);
        }
        let mut arguments = Vec::new();
        let mut decreasing = Vec::new();
        for (index, (argument, ty)) in args.iter().zip(self.params).enumerate() {
            let ty = match &substitution {
                Some((name, value)) => self.types.substitute(ty, name, value)?,
                None => ty.clone(),
            };
            let argument = self.expression(argument, Some(&ty), depth)?;
            if matches!(argument.origin, Some(StructuralOrigin::Smaller(root)) if root == index) {
                decreasing.push(index);
            }
            arguments.push(argument);
        }
        // Require the same structural parameter to decrease at every recursive
        // call. Lean independently checks the chosen parameter on elaboration.
        if let Some(previous) = &self.decreasing_params {
            decreasing.retain(|index| previous.contains(index));
        }
        if decreasing.is_empty() {
            return Err(
                "kernel model recursion must decrease a common parameter by taking its list tail or a recursive constructor field"
                    .into(),
            );
        }
        self.decreasing_params = Some(decreasing);
        let result = match &substitution {
            Some((name, value)) => self.types.substitute(self.result, name, value)?,
            None => self.result.clone(),
        };
        Ok(Term::new(
            TermKind::Recur {
                display: self.name.to_owned(),
                rigid_arguments,
                arguments,
            },
            result,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_parser::ast::item::FnDef;
    use mesh_parser::AstNode;

    fn checked_program(source: &str) -> (MirModule, TypeRegistry, BTreeMap<String, Ty>) {
        let parsed = mesh_parser::parse(source);
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let signatures = parsed
            .tree()
            .syntax()
            .children()
            .filter_map(FnDef::cast)
            .map(|declaration| {
                let symbol = declaration.name().unwrap().text().unwrap();
                (
                    symbol,
                    checked.types[&declaration.syntax().text_range()].clone(),
                )
            })
            .collect();
        let module = mesh_codegen::mir::lower::lower_to_mir(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        (module, checked.type_registry, signatures)
    }

    fn lower(source: &str) -> (MirFunction, Ty) {
        let (module, _, mut signatures) = checked_program(source);
        let (name, signature) = signatures.pop_first().unwrap();
        (function(&module, &name).clone(), signature)
    }

    fn function<'a>(module: &'a MirModule, name: &str) -> &'a MirFunction {
        module.functions.iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn project_model_owner_uses_dependency_root_not_path_spelling() {
        let mut project = mesh_pkg::project::single_source_project("fn f() -> Int = 1").unwrap();
        let dependency = tempfile::tempdir().unwrap();
        std::fs::write(
            dependency.path().join("mesh.toml"),
            "[package]\nname = \"dependency\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let id = project.compilation_order[0];
        let module = &mut project.graph.modules[id.0 as usize];
        module.path = dependency.path().join("inline.mpl");
        let root_owners = ProjectOwners::new(&project, "root");
        assert_eq!(root_owners.module(id).unwrap().package, "root");

        let module = &mut project.graph.modules[id.0 as usize];
        module.path = "inline.mpl".into();
        module.dependency_root = Some(dependency.path().to_owned());
        let dependency_owners = ProjectOwners::new(&project, "root");
        assert_eq!(dependency_owners.module(id).unwrap().package, "dependency");
        assert_eq!(
            dependency_owners.module(id).unwrap().module,
            root_owners.module(id).unwrap().module
        );
    }

    #[test]
    fn scalar_model_uses_constructive_equality_and_normalized_bool_ordering() {
        for (operator, rendering) in [
            ("==", "(decide (_mesh_p0 = _mesh_p1))"),
            ("!=", "(!decide (_mesh_p0 = _mesh_p1))"),
        ] {
            let (function, signature) = lower(&format!(
                "fn compare(a :: Int, b :: Int) -> Bool = a {operator} b\n"
            ));
            let definition = translate_definition(&function, &signature, "compare").unwrap();
            assert!(definition.contains(rendering), "{definition}");
        }
        for (operator, rendering, normalized) in [
            ("<", "((!_mesh_p0) && _mesh_p1)", "(!a) && b"),
            (">", "((!_mesh_p1) && _mesh_p0)", "(!b) && a"),
            ("<=", "((!_mesh_p0) || _mesh_p1)", "(!a) || b"),
            (">=", "((!_mesh_p1) || _mesh_p0)", "(!b) || a"),
        ] {
            let (actual, signature) = lower(&format!(
                "fn compare(a :: Bool, b :: Bool) -> Bool = a {operator} b\n"
            ));
            let (expected, _) = lower(&format!(
                "fn expected(a :: Bool, b :: Bool) -> Bool = {normalized}\n"
            ));
            let definition = translate_definition(&actual, &signature, "compare").unwrap();
            assert!(definition.contains(rendering), "{definition}");
            let registry = TypeRegistry::default();
            assert_eq!(
                super::super::check_native(
                    &mut ModelSession::new(&[], &[]),
                    (&actual, &registry),
                    (&expected, &registry),
                    &signature,
                    &mesh_parser::law::ProofTerm::Refl,
                ),
                Ok(crate::verify_solver::Verdict::Verified)
            );
        }
    }

    #[test]
    fn family_capture_matches_typed_dependency_order_and_deduplicates() {
        let (_, registry, _) = checked_program(
            "struct Inner do\n  value :: Int\nend\nstruct Outer do\n  inner :: Inner\nend\n",
        );
        let declarations = ["Inner", "Outer"].map(|name| NominalDeclaration {
            name: name.into(),
            registry: &registry,
        });
        let mut session = ModelSession::new(&[], &declarations);
        session.checked_nominal_family("Outer", &registry).unwrap();
        session.checked_nominal_family("Inner", &registry).unwrap();
        session.checked_nominal_family("Outer", &registry).unwrap();
        let prelude = session.prelude().to_owned();
        let typed = session
            .family_definitions()
            .iter()
            .map(|family| (family.name.clone(), family.lean()))
            .collect::<Vec<_>>();
        let captured = session.into_families();
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0].name, "Inner");
        assert_eq!(captured[1].name, "Outer");
        assert!(captured
            .iter()
            .zip(&typed)
            .all(|(family, (name, source))| &family.name == name && &family.source == source));
        assert_eq!(
            captured
                .iter()
                .map(|family| family.source.as_str())
                .collect::<String>(),
            prelude
        );
    }

    #[test]
    fn project_model_binds_checked_owners_not_source_positions() {
        use mesh_pkg::project::{check_project, load_modules, read_file};

        // Public functions have unqualified native symbols. Ordinary nominal
        // families likewise have bare names in the structural model.
        let digest = |function_module: &str,
                      family_module: &str,
                      package: &str,
                      shifted: bool,
                      dependency: Option<&str>| {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join("app");
            std::fs::create_dir(&root).unwrap();
            let mut manifest = format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\n");
            let function_root = if let Some(name) = dependency {
                let dependency_root = directory.path().join("dependency");
                std::fs::create_dir(&dependency_root).unwrap();
                std::fs::write(
                    dependency_root.join("mesh.toml"),
                    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
                )
                .unwrap();
                manifest.push_str(&format!(
                    "\n[dependencies]\n{name} = {{ path = \"../dependency\" }}\n"
                ));
                dependency_root
            } else {
                root.clone()
            };
            std::fs::write(root.join("mesh.toml"), manifest).unwrap();
            let prefix = if shifted { "\n\n\n" } else { "" };
            if shifted {
                std::fs::write(root.join("aaa.mpl"), "fn unused() -> Int = 7\n").unwrap();
            }
            std::fs::write(
                function_root.join(function_module),
                format!("{prefix}pub fn identity(value :: Int) -> Int = value\n"),
            )
            .unwrap();
            std::fs::write(
                root.join(family_module),
                format!("{prefix}struct Parcel do\n  value :: Int\nend\n"),
            )
            .unwrap();

            let project = load_modules(&root, None, &[], false, &read_file).unwrap();
            let mut checked = check_project(&project, false);
            for result in &checked.typeck {
                assert!(result.errors.is_empty(), "{:?}", result.errors);
            }
            let mut verification = crate::VerificationLowering::default();
            let modules = crate::lower_checked_modules(
                &project,
                &mut checked,
                |parse| {
                    project
                        .module_parses
                        .iter()
                        .position(|candidate| std::ptr::eq(candidate, parse))
                        .map(MirSourceId)
                },
                &[],
                Some(&mut verification),
                &mut mesh_diagnostics::Reporter::stderr(mesh_diagnostics::Format::Json),
            )
            .unwrap();
            let declarations = super::super::nominal_declarations(&project, &checked);
            let callees = super::super::checked_callees(
                &project,
                &checked,
                &modules,
                &verification.signatures,
            );
            let mut session = ModelSession::new(&modules, &declarations)
                .with_callees(callees)
                .with_project_owners(&project, package);
            let identity = session.import_definition("identity").unwrap();
            session
                .checked_nominal_family("Parcel", declarations[0].registry)
                .unwrap();
            let roots = [identity];
            (
                session.canonical_digest(&roots).unwrap(),
                session.project_model_digest(&roots).unwrap(),
            )
        };
        let baseline = digest("logic.mpl", "records.mpl", "sample", false, None);
        assert_eq!(
            baseline,
            digest("logic.mpl", "records.mpl", "sample", true, None)
        );
        for rebound in [
            digest("helpers.mpl", "records.mpl", "sample", false, None),
            digest("logic.mpl", "containers.mpl", "sample", false, None),
            digest("logic.mpl", "records.mpl", "different", false, None),
            digest("logic.mpl", "records.mpl", "sample", false, Some("dep")),
        ] {
            assert_eq!(baseline.0, rebound.0);
            assert_ne!(baseline.1, rebound.1);
        }
        let dependency = digest("logic.mpl", "records.mpl", "sample", false, Some("dep"));
        assert_eq!(
            dependency,
            digest("logic.mpl", "records.mpl", "sample", true, Some("dep"))
        );
        let rebound = digest("logic.mpl", "records.mpl", "sample", false, Some("other"));
        assert_eq!(dependency.0, rebound.0);
        assert_ne!(dependency.1, rebound.1);
    }

    #[test]
    fn project_model_binds_the_checked_parametric_specialization_signature() {
        use mesh_codegen::mir::lower::lower_module_to_mir_with_signatures;
        use mesh_pkg::project::{check_project, single_source_project};

        let project =
            single_source_project("pub fn retain<T>(items :: List<T>) -> List<T> = items\n")
                .unwrap();
        let checked = check_project(&project, false);
        let id = project.compilation_order[0];
        let parse = &project.module_parses[id.0 as usize];
        let types = &checked.typeck[id.0 as usize];
        assert!(types.errors.is_empty(), "{:?}", types.errors);
        let registry = &types.type_registry;
        let parameters = ["\0mesh_type_0".to_owned()];
        let signature = |element: &str| {
            let list = Ty::App(
                Box::new(Ty::Con(TyCon::new("List"))),
                vec![Ty::Con(TyCon::new(element))],
            );
            Ty::fun(vec![list.clone()], list)
        };
        let lower = |element: &str| {
            let requests = [("retain".into(), vec![signature(element)])].into();
            lower_module_to_mir_with_signatures(
                parse,
                types,
                &project.graph.get(id).name,
                &["retain".into()].into(),
                &requests,
                &[],
                |_| Some(MirSourceId(id.0 as usize)),
            )
            .unwrap()
        };
        let (template, entries) = lower(&parameters[0]);
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "retain")
            .unwrap();
        let root = function(&template, &entry.symbol);
        let rigid = [(root, entry)];
        let digest = |element: &str| {
            let (module, entries) = lower(element);
            let actual = entries
                .iter()
                .find(|entry| entry.source_name == "retain")
                .unwrap();
            let native = [(function(&module, &actual.symbol), actual)];
            let aliases = crate::verify_parametric::check_specializations(
                (root, entry),
                &rigid,
                &native,
                &parameters,
                registry,
            )
            .unwrap();
            let mut session = ModelSession::new(std::slice::from_ref(&module), &[])
                .with_project_owners(&project, "sample");
            let (root, _) = session
                .checked_parametric_definition_with_recursive_aliases(
                    root,
                    entry,
                    registry,
                    &parameters,
                    "retain",
                    &aliases,
                )
                .unwrap();
            assert!(session.project_model_digest(&[root]).is_err());
            session.bind_parametric_owner(root, id, &rigid, &native);
            (
                session.canonical_digest(&[root]).unwrap(),
                session.project_model_digest(&[root]).unwrap(),
            )
        };
        let ints = digest("Int");
        let bools = digest("Bool");
        assert_eq!(ints.0, bools.0);
        assert_ne!(ints.1, bools.1);
    }

    #[test]
    fn project_specialization_indices_ignore_inference_variable_ordinals() {
        let digest = |a, b| {
            let ty = Ty::Tuple(vec![
                Ty::Nat(NatIndex::Variable(TyVar(a))),
                Ty::Nat(NatIndex::Succ(Box::new(NatIndex::Variable(TyVar(b))))),
            ]);
            let mut encoder = ProjectIdentity {
                owners: None,
                hash: Sha256::new(),
                remaining: 200_000,
            };
            encoder.signature(&ty, &[], &mut Vec::new(), 0).unwrap();
            let result: [u8; 32] = encoder.hash.finalize().into();
            result
        };
        assert_eq!(digest(0, 1), digest(42, 3));
        assert_ne!(digest(0, 1), digest(42, 42));
    }

    #[test]
    fn structural_model_keeps_definition_and_local_identity_and_reference_bytes() {
        let int = Ty::Con(TyCon::new("Int"));
        let signature = Ty::Fun(vec![int.clone()], Box::new(int));
        let helper = MirFunction {
            name: "increment".into(),
            params: vec![("value".into(), MirType::Int)],
            return_type: MirType::Int,
            body: MirExpr::BinOp {
                source_span: None,
                op: BinOp::Add,
                lhs: Box::new(MirExpr::Var("value".into(), MirType::Int)),
                rhs: Box::new(MirExpr::IntLit(-1, MirType::Int)),
                ty: MirType::Int,
            },
            is_closure_fn: false,
            captures: vec![],
            has_tail_calls: false,
        };
        let mut actual = helper.clone();
        actual.name = "target".into();
        actual.body = MirExpr::Call {
            source_span: None,
            func: Box::new(MirExpr::Var(
                helper.name.clone(),
                MirType::FnPtr(vec![MirType::Int], Box::new(MirType::Int)),
            )),
            args: vec![MirExpr::Var("value".into(), MirType::Int)],
            ty: MirType::Int,
        };
        // A standalone law can have the same MIR name as a project declaration;
        // the two definitions still occupy distinct identities.
        let mut expected = helper.clone();
        expected.name = actual.name.clone();
        let registry = TypeRegistry::default();
        let callees = BTreeMap::from([(
            helper.name.as_str(),
            CheckedCallee {
                function: &helper,
                signature: &signature,
                registry: &registry,
                lowering: None,
            },
        )]);
        let mut session = ModelSession::new(&[], &[]).with_callees(callees);
        let model = session
            .translate(
                &actual,
                &registry,
                CheckedCallee {
                    function: &expected,
                    registry: &registry,
                    signature: &signature,
                    lowering: None,
                },
            )
            .unwrap();
        assert_eq!(model.actual, DefinitionId(1));
        assert_eq!(model.expected, DefinitionId(2));
        assert!(matches!(
            model.parameter_models.as_slice(),
            [ModelType::Int]
        ));
        let definitions = session.definitions();
        assert_eq!(definitions.len(), 3);
        assert_eq!(definitions[0].native_symbol, "increment");
        assert_eq!(definitions[1].native_symbol, definitions[2].native_symbol);
        assert!(definitions[1].scope == DefinitionScope::Project);
        assert!(definitions[2].scope == DefinitionScope::StandaloneLaw);
        assert_eq!(definitions[1].signature, signature);
        assert!(matches!(
            &definitions[1].body.kind,
            TermKind::Call { definition: DefinitionId(0), arguments, .. }
                if matches!(arguments.as_slice(), [Term { kind: TermKind::Local(LocalId::Parameter(0)), .. }])
        ));
        assert!(matches!(
            &definitions[2].body.kind,
            TermKind::Binary(BinaryOperator::Add, lhs, rhs)
                if matches!(&lhs.kind, TermKind::Local(LocalId::Parameter(0)))
                    && matches!(&rhs.kind, TermKind::Int(-1))
        ));
        assert_eq!(
            model.definitions,
            concat!(
                "def mesh_helper_0 (_mesh_p0 : BitVec 64) : BitVec 64 :=\n",
                "  (_mesh_p0 + 18446744073709551615#64)\n\n",
                "def mesh_actual (_mesh_p0 : BitVec 64) : BitVec 64 :=\n",
                "  (mesh_helper_0 (_mesh_p0))\n\n",
                "def mesh_expected (_mesh_p0 : BitVec 64) : BitVec 64 :=\n",
                "  (_mesh_p0 + 18446744073709551615#64)\n\n",
            )
        );
        assert_eq!(
            session.import_definition("increment").unwrap(),
            DefinitionId(0)
        );
        assert_eq!(session.definitions().len(), 3);
        let digest = session
            .canonical_digest(&[model.actual, model.expected])
            .unwrap();
        assert_eq!(
            digest,
            session
                .canonical_digest(&[model.actual, model.expected])
                .unwrap()
        );
        assert_ne!(
            digest,
            session
                .canonical_digest(&[model.expected, model.actual])
                .unwrap()
        );
    }

    #[test]
    fn checked_helper_closure_across_modules_computes_in_lean() {
        use mesh_pkg::project::{check_project, load_modules, read_file};

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(
            root.join("helpers.mpl"),
            r#"
struct Parcel do
  rows :: List<List<Int>>
end

pub fn keep<T>(items :: List<T>) -> List<T> = items

fn copy(items :: List<Int>) -> List<Int> do
  case items do
    [] -> []
    head :: rest -> [head] ++ copy(rest)
  end
end

fn pack(rows :: List<List<Int>>) -> Parcel do
  Parcel { rows: [copy([1])] ++ keep(rows) }
end

pub fn payload(rows :: List<List<Int>>) -> (List<List<Int>>, List<Bool>) do
  let first = pack(rows)
  let second = pack([])
  (first.rows ++ second.rows, keep([true]))
end
"#,
        )
        .unwrap();
        std::fs::write(
            root.join("entry.mpl"),
            r#"
import Helpers

fn payload(rows :: List<List<Int>>) -> List<List<Int>> = [] ++ rows

pub fn run(rows :: List<List<Int>>) -> (List<List<Int>>, List<Bool>) do
  Helpers.payload(payload(Helpers.keep(rows)))
end
"#,
        )
        .unwrap();
        let lower_project = || {
            let project = load_modules(root, None, &[], false, &read_file).unwrap();
            let mut checked = check_project(&project, false);
            for result in &checked.typeck {
                assert!(result.errors.is_empty(), "{:?}", result.errors);
            }
            let mut verification = crate::VerificationLowering::default();
            let modules = crate::lower_checked_modules(
                &project,
                &mut checked,
                |_| None,
                &[],
                Some(&mut verification),
                &mut mesh_diagnostics::Reporter::stderr(mesh_diagnostics::Format::Json),
            )
            .unwrap();
            (project, checked, modules, verification.signatures)
        };

        let (project, checked, modules, signatures) = lower_project();
        let declarations = super::super::nominal_declarations(&project, &checked);
        let callees = super::super::checked_callees(&project, &checked, &modules, &signatures);
        let run = callees["run"];
        let mut session = ModelSession::new(&modules, &declarations).with_callees(callees);
        let error = session
            .translate(run.function, run.registry, run)
            .err()
            .unwrap();
        assert!(error
            .reason
            .contains("expected expression: unsupported MIR call to `payload`"));

        let (expected, _) = lower(
            "fn expected(rows :: List<List<Int>>) -> (List<List<Int>>, List<Bool>) = \
                ([[1]] ++ rows ++ [[1]], [true])",
        );
        let model = session
            .translate(
                run.function,
                run.registry,
                CheckedCallee {
                    function: &expected,
                    registry: &TypeRegistry::default(),
                    signature: run.signature,
                    lowering: None,
                },
            )
            .unwrap();
        // A private and a public `payload`, `pack`, structural `copy`, and two
        // `keep` instances with the same pointer ABI are each emitted once.
        assert_eq!(
            session
                .helper_definitions()
                .matches("def mesh_helper_")
                .count(),
            6
        );
        assert!(session
            .helper_definitions()
            .contains("termination_by structural _mesh_p0"));
        assert!(model.definitions.starts_with(session.prelude()));
        assert!(
            model.definitions[session.prelude().len()..].starts_with(session.helper_definitions())
        );

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{}\ntheorem helper_computation : mesh_actual [[2#64]] = ([[1#64], [2#64], [1#64]], [true]) := rfl\n\
                 theorem legacy_model : mesh_actual [[2#64]] = mesh_expected [[2#64]] := rfl\n",
                super::super::PRELUDE,
                model.definitions,
            );
            super::super::check_artifact(
                source,
                &["helper_computation".into(), "legacy_model".into()],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }

        std::fs::write(
            root.join("collision.mpl"),
            "pub fn Entry__payload(rows :: List<List<Bool>>) -> List<List<Bool>> = rows\n",
        )
        .unwrap();
        let (project, checked, modules, signatures) = lower_project();
        let declarations = super::super::nominal_declarations(&project, &checked);
        let callees = super::super::checked_callees(&project, &checked, &modules, &signatures);
        let run = callees["run"];
        let error = ModelSession::new(&modules, &declarations)
            .with_callees(callees)
            .definition(run.function, run.signature, run.registry, "mesh_actual")
            .unwrap_err();
        assert!(
            error
                .reason
                .contains("`Entry__payload`: no unique checked body"),
            "{error:?}"
        );
    }

    fn checked_helper_error(source: &str) -> EncodingError {
        use mesh_codegen::mir::lower::lower_module_to_mir_with_signatures;
        use mesh_codegen::mir::MirSourceId;

        let parse = mesh_parser::parse(source);
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        let checked = mesh_typeck::check(&parse);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let (module, signatures) = lower_module_to_mir_with_signatures(
            &parse,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let callees: BTreeMap<_, _> = signatures
            .iter()
            .map(|entry| {
                (
                    entry.symbol.as_str(),
                    CheckedCallee {
                        function: function(&module, &entry.symbol),
                        signature: &entry.signature,
                        registry: &checked.type_registry,
                        lowering: Some(entry),
                    },
                )
            })
            .collect();
        let root = callees["target"];
        ModelSession::new(std::slice::from_ref(&module), &[])
            .with_callees(callees)
            .definition(root.function, root.signature, root.registry, "mesh_actual")
            .unwrap_err()
    }

    #[test]
    fn helper_admission_checks_discarded_branches_and_native_arguments() {
        let source = r#"
fn dirty() -> Int do
  println("effect")
  2
end

fn ignore(value :: Int) -> Int = 7

fn helper(flag :: Bool) -> Int do
  if flag do
    ignore(dirty())
  else
    1
  end
  4
end

fn target() -> Int = helper(false)
"#;
        let error = checked_helper_error(source);
        assert!(
            error.reason.contains(
                "helper `helper`: helper `dirty`: unsupported MIR call to `mesh_println`"
            ),
            "{error:?}"
        );
        let location = error.location.unwrap();
        assert_eq!(location.file.0, 0);
        assert_eq!(
            location.span.start as usize,
            source.find("println").unwrap()
        );
    }

    #[test]
    fn cyclic_helper_admission_reports_the_back_edge() {
        let source = r#"
fn third(value :: Int) -> Int = target(value)
fn second(value :: Int) -> Int = third(value)
fn target(value :: Int) -> Int = second(value)
"#;
        let error = checked_helper_error(source);
        assert!(
            error.reason.contains("target -> second -> third -> target"),
            "{error:?}"
        );
        assert_eq!(
            error.location.unwrap().span.start as usize,
            source.find("target(value)").unwrap()
        );
    }

    #[test]
    fn native_nominal_payloads_and_recursive_fields_compute_in_lean() {
        let (module, registry, signatures) = checked_program(
            r#"
type Chain do
  Done
  Step(Int, Chain)
end

struct Packet do
  amount :: Int
  ready :: Bool
end

type Arrival do
  Missing
  Present(Packet)
end

fn total(chain :: Chain) -> Int do
  case chain do
    Step(amount, rest) -> amount + total(rest)
    Done -> 0
  end
end

fn last(chain :: Chain) -> Int do
  case chain do
    Step(amount, Done) -> amount
    Step(_, rest) -> last(rest)
    Done -> 0
  end
end

fn extend(amount :: Int, rest :: Chain) -> Chain do
  Step(amount, rest)
end

fn arrival(amount :: Int, ready :: Bool) -> Arrival do
  Present(Packet { ready: ready, amount: amount })
end

fn unpack(value :: Arrival) -> Int do
  case value do
    Present(Packet { amount: 0, ready: true }) -> 2
    Present(Packet { amount, ready: true }) -> amount
    Present(Packet { ready: false }) -> 0
    Missing -> 1
  end
end

fn read(packet :: Packet) -> Int do
  packet.amount
end
"#,
        );
        let names = ["total", "last", "extend", "arrival", "unpack", "read"];
        let native =
            mesh_codegen::merge_mir_modules(vec![module.clone()], 0, &names.map(str::to_owned));
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&output).unwrap();
        let ir = tempfile::NamedTempFile::new_in(output).unwrap();
        mesh_codegen::compile_mir_to_llvm_ir(
            mesh_codegen::CodegenInput::new(&native),
            ir.path(),
            0,
            None,
        )
        .unwrap();

        let declarations = ["Packet", "Chain", "Arrival"].map(|name| NominalDeclaration {
            name: name.into(),
            registry: &registry,
        });
        let mut session = ModelSession::new(std::slice::from_ref(&module), &declarations);
        let mut definitions = String::new();
        for name in names {
            let definition = session
                .definition(function(&module, name), &signatures[name], &registry, name)
                .unwrap();
            definitions.push_str(&definition);
        }
        let done = session
            .constructor(&Ty::Con(TyCon::new("Chain")), &registry, "Done")
            .unwrap();
        let packet_type = Ty::Con(TyCon::new("Packet"));
        let packet = session.constructor(&packet_type, &registry, "mk").unwrap();
        let packet_type = session.source_type(&packet_type, &registry).unwrap();
        assert_eq!(session.prelude().matches("inductive ").count(), 3);

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let artifact = format!(
                "{}{}{definitions}
theorem model_total : total (extend 7#64 (extend 5#64 {done})) = 12#64 := rfl
theorem model_last : last (extend 7#64 (extend 5#64 {done})) = 5#64 := rfl
theorem model_unpacked : unpack (arrival 9#64 true) = 9#64 ∧
    unpack (arrival 9#64 false) = 0#64 ∧
    unpack (arrival 0#64 true) = 2#64 := ⟨rfl, rfl, rfl⟩
theorem model_read (amount : BitVec 64) (ready : Bool) :
    read ({packet} amount ready : {packet_type}) = amount := rfl",
                super::super::PRELUDE,
                session.prelude(),
            );
            super::super::check_artifact(
                artifact,
                &[
                    "model_total".into(),
                    "model_last".into(),
                    "model_unpacked".into(),
                    "model_read".into(),
                ],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn generic_nominals_preserve_checked_types_with_shared_native_layouts() {
        use mesh_codegen::mir::lower::lower_module_to_mir_with_signatures;

        let parsed = mesh_parser::parse(
            r#"
type Tree<T> do
  Leaf(T)
  Fork(Tree<T>, Tree<T>)
end

struct TreeBox<T> do
  item :: T
end

fn firstInts(tree :: Tree<List<Int>>) -> List<Int> do
  case tree do
    Leaf(items) -> items
    Fork(left, _) -> firstInts(left)
  end
end

fn firstBools(tree :: Tree<List<Bool>>) -> List<Bool> do
  case tree do
    Leaf(items) -> items
    Fork(left, _) -> firstBools(left)
  end
end

fn isSeven(tree :: Tree<Int>) -> Bool do
  case tree do
    Leaf(7) -> true
    _ -> false
  end
end

fn sample(i :: Int, ready :: Bool) -> (List<Int>, List<Bool>, Bool) do
  let ints = Leaf([i])
  let bools = Leaf([ready])
  let intBox = TreeBox { item: Fork(ints, ints) }
  let boolBox = TreeBox { item: Fork(bools, bools) }
  let seven = Leaf(7)
  case boolBox do
    TreeBox { item } -> (firstInts(intBox.item), firstBools(item), isSeven(seven))
  end
end
"#,
        );
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let (module, signatures) = lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        assert_eq!(
            function(&module, "firstInts").params[0].1,
            MirType::SumType("Tree_Ptr".into())
        );
        assert_eq!(
            function(&module, "firstInts").params,
            function(&module, "firstBools").params
        );
        assert!(module.sum_types.iter().any(|def| def.name == "Tree"));
        assert!(!module.sum_types.iter().any(|def| def.name == "Tree_Ptr"));
        assert!(module
            .structs
            .iter()
            .any(|def| def.name == "TreeBox_Tree_Ptr"));

        let native = mesh_codegen::merge_mir_modules(vec![module.clone()], 0, &["sample".into()]);
        let ir = tempfile::NamedTempFile::new().unwrap();
        mesh_codegen::compile_mir_to_llvm_ir(
            mesh_codegen::CodegenInput::new(&native),
            ir.path(),
            0,
            None,
        )
        .unwrap();
        let llvm = std::fs::read_to_string(ir.path()).unwrap();
        assert!(llvm.contains("@firstInts(") && llvm.contains("@firstBools("));

        let registry = &checked.type_registry;
        let declarations = ["Tree", "TreeBox"].map(|name| NominalDeclaration {
            name: name.into(),
            registry,
        });
        let callees: BTreeMap<_, _> = signatures
            .iter()
            .map(|entry| {
                (
                    entry.symbol.as_str(),
                    CheckedCallee {
                        function: function(&module, &entry.symbol),
                        signature: &entry.signature,
                        registry,
                        lowering: Some(entry),
                    },
                )
            })
            .collect();
        let root = callees["sample"];
        let mut session =
            ModelSession::new(std::slice::from_ref(&module), &declarations).with_callees(callees);
        let model = session
            .definition(root.function, root.signature, registry, "sample")
            .unwrap();
        let int_tree = callee_param(&signatures, "firstInts");
        let bool_tree = callee_param(&signatures, "firstBools");
        let int_symbol = session.source_type(int_tree, registry).unwrap();
        let bool_symbol = session.source_type(bool_tree, registry).unwrap();
        assert_ne!(int_symbol, bool_symbol);
        assert_eq!(
            session.constructor(int_tree, registry, "Leaf").unwrap(),
            session.constructor(bool_tree, registry, "Leaf").unwrap(),
        );
        assert_eq!(session.prelude().matches("inductive ").count(), 2);

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{}{}{model}\ntheorem generic_computation : sample 5#64 true = ([5#64], [true], true) := rfl\n",
                super::super::PRELUDE,
                session.prelude(),
                session.helper_definitions(),
            );
            super::super::check_artifact(
                source,
                &["generic_computation".into()],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }

        let error = ModelSession::new(std::slice::from_ref(&module), &declarations)
            .definition(root.function, root.signature, registry, "sample")
            .unwrap_err();
        assert!(
            error
                .reason
                .contains("missing exact checked expression type"),
            "{error:?}"
        );

        let mut conflicting = root.lowering.unwrap().clone();
        let leaf = parsed
            .syntax()
            .descendants()
            .find(|node| {
                node.kind() == mesh_parser::SyntaxKind::CALL_EXPR && node.text() == "Leaf([i])"
            })
            .unwrap();
        *conflicting
            .expression_types
            .get_mut(&leaf.text_range())
            .unwrap() = bool_tree.clone();
        let conflicting_root = CheckedCallee {
            lowering: Some(&conflicting),
            ..root
        };
        let error = ModelSession::new(std::slice::from_ref(&module), &declarations)
            .with_callees(BTreeMap::from([("sample", conflicting_root)]))
            .definition(root.function, root.signature, registry, "sample")
            .unwrap_err();
        assert!(
            error.reason.contains("conflicting checked expression type"),
            "{error:?}"
        );

        let mut shadowed = module.clone();
        let mut exact = module
            .sum_types
            .iter()
            .find(|def| def.name == "Tree")
            .unwrap()
            .clone();
        exact.name = "Tree_Ptr".into();
        shadowed.sum_types.push(exact);
        let error = ModelSession::new(std::slice::from_ref(&shadowed), &declarations)
            .source_type(int_tree, registry)
            .unwrap_err();
        assert!(
            error.reason.contains("does not uniquely fall back"),
            "{error:?}"
        );
    }

    #[test]
    fn native_indexed_families_keep_ground_fields_and_shared_layouts() {
        let parsed = mesh_parser::parse(
            r#"
pub type Indexed_Vec<n :: Nat, T> do
  Empty -> Indexed_Vec<0, T>
  Push<k :: Nat>(T, Indexed_Vec<k, T>) -> Indexed_Vec<Succ<k>, T>
end

fn first(values :: Indexed_Vec<1, Int>) -> Int do
  case values do
    Push(head, _) -> head
  end
end

fn rest(values :: Indexed_Vec<1, Int>) -> Indexed_Vec<0, Int> do
  case values do
    Push(_, tail) -> tail
  end
end

fn singleton(value :: Int) -> Indexed_Vec<1, Int> do
  Push(value, Empty)
end
"#,
        );
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let (module, signatures) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let registry = &checked.type_registry;
        let declarations = [NominalDeclaration {
            name: "Indexed_Vec".into(),
            registry,
        }];
        let callees: BTreeMap<_, _> = signatures
            .iter()
            .map(|entry| {
                let callee = CheckedCallee {
                    function: function(&module, &entry.symbol),
                    signature: &entry.signature,
                    registry,
                    lowering: Some(entry),
                };
                (entry.symbol.as_str(), callee)
            })
            .collect();
        let first = callees["first"];
        let rest = callees["rest"];
        let Ty::Fun(params, empty) = rest.signature else {
            panic!("expected rest's signature")
        };
        let one = &params[0];
        assert_eq!(resolve_type(one, registry), resolve_type(empty, registry));
        let mut session =
            ModelSession::new(std::slice::from_ref(&module), &declarations).with_callees(callees);
        let first = session.import(&first.function.name).unwrap();
        let rest = session.import(&rest.function.name).unwrap();
        let singleton = session.import("singleton").unwrap();
        let push = session.constructor(one, registry, "Push").unwrap();
        let empty_ctor = session.constructor(empty, registry, "Empty").unwrap();
        let rendered_empty = session.source_type(empty, registry).unwrap();
        let (source_family, _) = session.nominal_family("Indexed_Vec", registry).unwrap();
        let family = &session.family_definitions()[0];
        assert_eq!(family.name, "Indexed_Vec");
        assert_eq!(family.index_positions, [0]);
        assert_eq!(family.constructors[0].name, "Empty");
        assert!(matches!(
            &family.constructors[1].indexed_result,
            Some(ModelType::Nominal(ty))
                if matches!(ty.model_arguments.as_slice(),
                    [ModelArgument::Type(ModelType::Parameter { index: 0, .. }),
                     ModelArgument::Index(ModelIndex::Bound { binder: IndexBinder::Parameter(0), successors: 1 })])
        ));
        let instances: Vec<_> = session.nominal_instances().collect();
        assert!(instances.iter().any(|instance| {
            matches!(
                instance.ty.model_arguments.as_slice(),
                [
                    ModelArgument::Type(ModelType::Int),
                    ModelArgument::Index(ModelIndex::Ground(0))
                ]
            ) && instance.constructors[0].values.is_some()
                && instance.constructors[1].values.is_none()
        }));
        let singleton_id = session.import_definition("singleton").unwrap();
        let singleton_definition = &session.definitions()[singleton_id.0];
        let source = singleton_definition.checked_source.as_ref().unwrap();
        assert_eq!(source.file, Some(MirSourceId(0)));
        assert!(source.start < source.end);
        assert!(session.canonical_digest(&[singleton_id]).is_ok());

        assert!(session.prelude().contains(" : Nat → Type where"));
        assert_eq!(session.prelude().matches("inductive ").count(), 1);
        assert_eq!(
            session.nominal_constructors(empty, registry).unwrap(),
            [("Empty".into(), empty_ctor.clone(), vec![])]
        );
        assert_eq!(
            session.nominal_constructors(one, registry).unwrap(),
            [(
                "Push".into(),
                push.clone(),
                vec!["BitVec 64".into(), rendered_empty.clone()]
            )]
        );
        // Imported indexed instances must retain the constructor's original
        // ordinal even when an earlier constructor cannot inhabit the type.
        let (one_model, one_constructors) =
            session.checked_nominal_constructors(one, registry).unwrap();
        let (empty_model, empty_constructors) = session
            .checked_nominal_constructors(empty, registry)
            .unwrap();
        let (family_alias, head, all_constructors) = session
            .checked_nominal_family("Indexed_Vec", registry)
            .unwrap();
        assert_eq!(family_alias, source_family);
        assert_eq!(head.name, "Indexed_Vec");
        assert_eq!(
            head.indexed_origin.as_deref(),
            session.family_definitions()[0].origin.as_ref()
        );
        assert!(head.indexed_origin.is_some());
        assert!(matches!(&one_model, ModelType::Nominal(ty) if ty.head == head));
        assert!(matches!(&empty_model, ModelType::Nominal(ty) if ty.head == head));
        assert_ne!(one_model.lean(), empty_model.lean());
        assert_eq!(one_constructors.len(), 1);
        assert_eq!(one_constructors[0].0, "Push");
        assert_eq!(one_constructors[0].1.ordinal, 1);
        assert_eq!(one_constructors[0].1.family, head);
        assert_eq!(one_constructors[0].1.lean(), push);
        assert_eq!(empty_constructors.len(), 1);
        assert_eq!(empty_constructors[0].0, "Empty");
        assert_eq!(empty_constructors[0].1.ordinal, 0);
        assert_eq!(empty_constructors[0].1.family, head);
        assert_eq!(empty_constructors[0].1.lean(), empty_ctor);
        assert_eq!(all_constructors.len(), 2);
        assert_eq!(all_constructors[0].1.family, head);
        assert_eq!(all_constructors[0].1.ordinal, 0);
        assert_eq!(all_constructors[1].1.family, head);
        assert_eq!(all_constructors[1].1.ordinal, 1);
        assert_eq!(all_constructors[1].1.lean(), push);
        assert!(session
            .constructor(one, registry, "Empty")
            .unwrap_err()
            .reason
            .contains("cannot inhabit"));
        assert!(session
            .constructor(empty, registry, "Push")
            .unwrap_err()
            .reason
            .contains("cannot inhabit"));

        let mut open = one.clone();
        let Ty::App(_, arguments) = &mut open else {
            panic!("expected Vec application")
        };
        arguments[0] = Ty::Nat(NatIndex::Parameter("n".into()));
        assert!(session
            .source_type(&open, registry)
            .unwrap_err()
            .reason
            .contains("open Nat index"));

        let mut bad_layout = module.clone();
        let native_vec = bad_layout
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Indexed_Vec")
            .unwrap();
        native_vec.variants[1].fields[0] = MirType::Int;
        let error = ModelSession::new(&[bad_layout], &declarations)
            .source_type(empty, registry)
            .unwrap_err();
        assert!(
            error.reason.contains("native MIR layout disagree"),
            "{error:?}"
        );

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{}{}
theorem indexed_first (head : BitVec 64) (tail : {source_family} 0 (BitVec 64)) :
    {first} ({push} head tail) = head := rfl
theorem indexed_rest (head : BitVec 64) :
    {rest} ({singleton} head) = ({empty_ctor} : {rendered_empty}) := rfl
",
                super::super::PRELUDE,
                session.prelude(),
                session.helper_definitions(),
            );
            super::super::check_artifact(
                source,
                &["indexed_first".into(), "indexed_rest".into()],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn rigid_indexed_functions_preserve_constructor_field_types() {
        let parsed = mesh_parser::parse(
            r#"
type IndexedVec<T, n :: Nat> do
  Empty -> IndexedVec<T, 0>
  Push<k :: Nat>(T, IndexedVec<T, k>) -> IndexedVec<T, Succ<k>>
end

fn first<T, n :: Nat>(values :: IndexedVec<T, Succ<n>>) -> T do
  case values do
    Push(head, _) -> head
  end
end

fn rest<T, n :: Nat>(values :: IndexedVec<T, Succ<n>>) -> IndexedVec<T, n> do
  case values do
    Push(_, tail) -> tail
  end
end

fn rebuild<T, n :: Nat>(values :: IndexedVec<T, n>) -> IndexedVec<T, n> do
  case values do
    Empty -> Empty
    Push(head, tail) -> Push(head, tail)
  end
end

fn copy_int<n :: Nat>(values :: IndexedVec<Int, n>) -> IndexedVec<Int, n> do
  case values do
    Empty -> Empty
    Push(head, tail) -> Push(head, copy_int(tail))
  end
end

fn copy<T, n :: Nat>(values :: IndexedVec<T, n>) -> IndexedVec<T, n> do
  case values do
    Empty -> Empty
    Push(head, tail) -> Push(head, copy(tail))
  end
end
"#,
        );
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let parameters = ["\0mesh_type_0".to_owned(), "\0mesh_index_1".to_owned()];
        let element = Ty::Con(TyCon::new(parameters[0].as_str()));
        let n = NatIndex::Parameter(parameters[1].clone());
        let vector = |element, index| {
            let registry = &checked.type_registry;
            Ty::App(
                Box::new(Ty::Con(registry.sum_type_defs["IndexedVec"].head())),
                vec![element, Ty::Nat(index)],
            )
        };
        let nonempty = vector(element.clone(), NatIndex::Succ(Box::new(n.clone())));
        let any = vector(element.clone(), n.clone());
        let int_vec = vector(Ty::Con(TyCon::new("Int")), n);
        let copy_signature = Ty::fun(vec![any.clone()], any.clone());
        let signatures = [
            (
                "first".into(),
                vec![Ty::fun(vec![nonempty.clone()], element.clone())],
            ),
            ("rest".into(), vec![Ty::fun(vec![nonempty], any.clone())]),
            ("rebuild".into(), vec![Ty::fun(vec![any.clone()], any)]),
            (
                "copy_int".into(),
                vec![Ty::fun(vec![int_vec.clone()], int_vec)],
            ),
            ("copy".into(), vec![copy_signature.clone()]),
        ]
        .into();
        let (module, entries) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &signatures,
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let registry = &checked.type_registry;
        let declarations = [NominalDeclaration {
            name: "IndexedVec".into(),
            registry,
        }];
        let mut session = ModelSession::new(std::slice::from_ref(&module), &declarations);
        let (family, constructors) = session.nominal_family("IndexedVec", registry).unwrap();
        let push = &constructors[1].1;
        let mut definitions = String::new();
        for name in ["first", "rest", "rebuild"] {
            let entry = entries
                .iter()
                .find(|entry| entry.source_name == name)
                .unwrap();
            let function = function(&module, &entry.symbol);
            let definition = session
                .parametric_definition(function, entry, registry, &parameters, name)
                .unwrap_or_else(|error| panic!("{name}: {error:?}"));
            assert!(definition.contains("(_mesh_t0 : Type) (_mesh_n1 : Nat)"));
            definitions.push_str(&definition);
        }
        let copy = entries
            .iter()
            .find(|entry| entry.source_name == "copy_int")
            .unwrap();
        let body = session
            .parametric_definition(
                function(&module, &copy.symbol),
                copy,
                registry,
                &parameters[1..],
                "copyInt",
            )
            .unwrap_or_else(|error| panic!("copy_int: {error:?}"));
        assert!(body.contains("termination_by structural _mesh_p0"));
        definitions.push_str(&body);

        let variants: Vec<_> = entries
            .iter()
            .filter(|entry| entry.source_name == "copy")
            .map(|entry| (function(&module, &entry.symbol), entry))
            .collect();
        let (copy, entry) = *variants
            .iter()
            .find(|(_, entry)| entry.signature == copy_signature)
            .unwrap();
        let aliases = crate::verify_parametric::check_specializations(
            (copy, entry),
            &variants,
            &[],
            &parameters,
            registry,
        )
        .unwrap();
        assert!(!aliases.is_empty());
        let error = session
            .parametric_definition_with_recursive_aliases(
                copy,
                entry,
                registry,
                &parameters,
                "copy",
                &HashSet::new(),
            )
            .unwrap_err();
        assert!(error.reason.contains("unsupported MIR call"), "{error:?}");
        let (root, body) = session
            .checked_parametric_definition_with_recursive_aliases(
                copy,
                entry,
                registry,
                &parameters,
                "copy",
                &aliases,
            )
            .unwrap_or_else(|error| panic!("copy: {error:?}"));
        assert!(body.contains("termination_by structural _mesh_p0"));
        assert_eq!(root, DefinitionId(session.definitions().len() - 1));
        assert_eq!(session.definitions()[root.0].display_name, "copy");
        assert_eq!(session.definitions()[root.0].lean(), body);
        definitions.push_str(&body);
        // Covers rigid Type/Nat binders, dependent match arm indices and
        // recursive calls in a genuinely admitted executable environment.
        let digest = session.canonical_digest(&[root]).unwrap();
        assert_eq!(digest, session.canonical_digest(&[root]).unwrap());
        let decreasing = session.definitions[root.0].decreasing_parameter.take();
        assert!(session.canonical_digest(&[root]).is_err());
        session.definitions[root.0].decreasing_parameter = decreasing;
        let alias = session.definitions[root.0].recursive_aliases.pop().unwrap();
        assert_ne!(digest, session.canonical_digest(&[root]).unwrap());
        session.definitions[root.0].recursive_aliases.push(alias);
        assert_eq!(digest, session.canonical_digest(&[root]).unwrap());

        let (native, native_entries) =
            mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
                &parsed,
                &checked,
                "",
                &Default::default(),
                &Default::default(),
                &[],
                |_| Some(MirSourceId(0)),
            )
            .unwrap();
        let native_copy = native_entries
            .iter()
            .find(|entry| entry.source_name == "copy_int")
            .unwrap();
        assert!(native_copy.signature.has_type_vars());
        ModelSession::new(std::slice::from_ref(&native), &declarations)
            .validate_indexed_native_layouts(native_copy, registry)
            .unwrap();
        let mut shadowed = native.clone();
        let mut shadow = native
            .sum_types
            .iter()
            .find(|ty| ty.name == "IndexedVec")
            .unwrap()
            .clone();
        shadow.name = "IndexedVec_Int".into();
        shadowed.sum_types.push(shadow);
        // The open indexed types in the checked expressions independently
        // require the exact native layout even without a signature mention.
        let mut layout_probe = native_copy.clone();
        layout_probe.signature = Ty::fun(vec![Ty::int()], Ty::int());
        let error = ModelSession::new(&[shadowed], &declarations)
            .validate_indexed_native_layouts(&layout_probe, registry)
            .unwrap_err();
        assert!(
            error.reason.contains("does not uniquely fall back"),
            "{error:?}"
        );

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{}{definitions}
theorem rigid_first (T : Type) (n : Nat) (head : T) (tail : {family} T n) :
    first T n ({push} head tail) = head := rfl
theorem rigid_rest (T : Type) (n : Nat) (head : T) (tail : {family} T n) :
    rest T n ({push} head tail) = tail := rfl
theorem rigid_rebuild (T : Type) (n : Nat) (values : {family} T n) :
    rebuild T n values = values := by
  cases values with
  | ctor0 => rfl
  | ctor1 head tail => rfl
theorem rigid_copy_int (n : Nat) (values : {family} (BitVec 64) n) :
    copyInt n values = values := by
  induction values with
  | ctor0 => rfl
  | @ctor1 k head tail ih => simp only [copyInt, ih]
theorem rigid_copy (T : Type) (n : Nat) (values : {family} T n) :
    copy T n values = values := by
  induction values with
  | ctor0 => rfl
  | @ctor1 k head tail ih => simp only [copy, ih]
",
                super::super::PRELUDE,
                session.prelude(),
            );
            super::super::check_artifact(
                source,
                &[
                    "rigid_first".into(),
                    "rigid_rest".into(),
                    "rigid_rebuild".into(),
                    "rigid_copy_int".into(),
                    "rigid_copy".into(),
                ],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn generic_mirror_proves_involution_in_lean_at_every_element_type() {
        let parsed = mesh_parser::parse(
            r#"
type Tree<T> do
  Leaf(T)
  Node(Tree<T>, Tree<T>)
end

fn mirror<T>(tree :: Tree<T>) -> Tree<T> do
  case tree do
    Leaf(value) -> Leaf(value)
    Node(left, right) -> Node(mirror(right), mirror(left))
  end
end
"#,
        );
        assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
        let checked = mesh_typeck::check(&parsed);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let parameters = ["\0mesh_test_T".to_owned()];
        let tree = Ty::App(
            Box::new(Ty::Con(TyCon::new("Tree"))),
            vec![Ty::Con(TyCon::new(&parameters[0]))],
        );
        let signature = Ty::fun(vec![tree.clone()], tree);
        let (module, entries) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &parsed,
            &checked,
            "",
            &Default::default(),
            &[("mirror".into(), vec![signature])].into(),
            &[],
            |_| Some(MirSourceId(0)),
        )
        .unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.source_name == "mirror")
            .unwrap();
        let function = function(&module, &entry.symbol);
        let registry = &checked.type_registry;
        let declarations = [NominalDeclaration {
            name: "Tree".into(),
            registry,
        }];
        let mut session = ModelSession::new(std::slice::from_ref(&module), &declarations);
        let (family, constructors) = session.nominal_family("Tree", registry).unwrap();
        assert_eq!(
            constructors,
            [
                ("Leaf".into(), format!("{family}.ctor0")),
                ("Node".into(), format!("{family}.ctor1")),
            ]
        );
        let body = session
            .parametric_definition(function, entry, registry, &parameters, "mirror")
            .unwrap();
        assert!(body.contains("def mirror (_mesh_t0 : Type)"));
        assert!(body.contains("(mirror _mesh_t0 "));
        assert_eq!(session.prelude().matches("inductive ").count(), 1);
        let error = session
            .parametric_definition(function, entry, registry, &["\0unknown".into()], "mirror")
            .unwrap_err();
        assert!(error.reason.contains("undeclared rigid"), "{error:?}");

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{}{body}\n\
theorem mirror_involutive (T : Type) (tree : {family} T) : mirror T (mirror T tree) = tree := by\n  \
induction tree with\n  \
| ctor0 value => rfl\n  \
| ctor1 left right ihLeft ihRight => simp only [mirror, ihLeft, ihRight]\n",
                super::super::PRELUDE,
                session.prelude(),
            );
            super::super::check_artifact(
                source,
                &["mirror_involutive".into()],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    fn callee_param<'a>(signatures: &'a [LoweredSignature], name: &str) -> &'a Ty {
        let entry = signatures
            .iter()
            .find(|entry| entry.symbol == name)
            .unwrap();
        let Ty::Fun(params, _) = &entry.signature else {
            panic!("expected a checked function")
        };
        &params[0]
    }

    #[test]
    fn nominal_models_reject_missing_ownership_conflicting_layouts_and_wrong_scope() {
        let (mut module, registry, signatures) = checked_program(
            r#"
type Event do
  Ready(List<Bool>)
  Idle
end
fn identity(event :: Event) -> Event do
  event
end
"#,
        );
        let signature = &signatures["identity"];
        let owners = [NominalDeclaration {
            name: "Event".into(),
            registry: &registry,
        }];
        let mut other = registry.clone();
        other.sum_type_defs.get_mut("Event").unwrap().variants[0].fields[0] =
            VariantFieldInfo::Positional(Ty::list(Ty::int()));
        {
            let mut session = ModelSession::new(std::slice::from_ref(&module), &owners);
            let identity = function(&module, "identity");
            session
                .translate(
                    identity,
                    &registry,
                    CheckedCallee {
                        function: identity,
                        registry: &registry.clone(),
                        signature,
                        lowering: None,
                    },
                )
                .unwrap();
            let error = session
                .definition(identity, signature, &other, "wrongScope")
                .unwrap_err();
            assert!(error
                .reason
                .contains("disagrees with its checked source owner"));

            let mut resource = registry.clone();
            resource.register_resource_type("Event");
            let error = session
                .definition(identity, signature, &resource, "resource")
                .unwrap_err();
            assert!(error.reason.contains("resource-bearing"));

            let mut unknown = ModelSession::new(std::slice::from_ref(&module), &[]);
            let error = unknown
                .definition(identity, signature, &registry, "unknown")
                .unwrap_err();
            assert!(error.reason.contains("missing checked source owner"));
        }
        let duplicate = ["Event", "Event"].map(|name| NominalDeclaration {
            name: name.into(),
            registry: &registry,
        });
        let error = ModelSession::new(std::slice::from_ref(&module), &duplicate)
            .definition(
                function(&module, "identity"),
                signature,
                &registry,
                "ambiguous",
            )
            .unwrap_err();
        assert!(error.reason.contains("ambiguous checked source owners"));

        let clean = module.clone();
        let layout = module
            .sum_types
            .iter_mut()
            .find(|def| def.name == "Event")
            .unwrap();
        layout.variants[1].tag = 0;
        let modules = [clean, module];
        let error = ModelSession::new(&modules, &owners)
            .definition(
                function(&modules[0], "identity"),
                signature,
                &registry,
                "duplicateTag",
            )
            .unwrap_err();
        assert!(error.reason.contains("native MIR layout disagree"));
    }

    #[test]
    fn same_type_is_insufficient_for_a_recursive_argument() {
        let (module, registry, signatures) = checked_program(
            r#"
type Count do
  Zero
  More(Count)
end
fn stuck(count :: Count) -> Int do
  case count do
    Zero -> 0
    More(_) -> stuck(count)
  end
end
"#,
        );
        let owners = [NominalDeclaration {
            name: "Count".into(),
            registry: &registry,
        }];
        let error = ModelSession::new(std::slice::from_ref(&module), &owners)
            .definition(
                function(&module, "stuck"),
                &signatures["stuck"],
                &registry,
                "stuck",
            )
            .unwrap_err();
        assert!(error.reason.contains("must decrease a common parameter"));
    }

    #[test]
    fn a_monomorphic_type_cannot_claim_a_generic_instance_abi() {
        let (module, registry, signatures) = checked_program(
            r#"
struct ParcelBox<T> do
  value :: T
end
struct ParcelBox_Int do
  value :: Int
end
fn unbox(box :: ParcelBox_Int) -> Int do
  box.value
end
"#,
        );
        let owners = ["ParcelBox", "ParcelBox_Int"].map(|name| NominalDeclaration {
            name: name.into(),
            registry: &registry,
        });
        let error = ModelSession::new(std::slice::from_ref(&module), &owners)
            .definition(
                function(&module, "unbox"),
                &signatures["unbox"],
                &registry,
                "unbox",
            )
            .unwrap_err();
        assert!(error
            .reason
            .contains("collides with a generic native ABI name"));
    }

    #[test]
    fn inline_sum_tags_are_safe_but_byte_overlay_payloads_may_be_unaligned() {
        let (module, registry, signatures) = checked_program(
            r#"
type Event do
  Empty
  Value(Int)
end
struct Envelope do
  flag :: Bool
  event :: Event
end
fn nested(envelope :: Envelope) -> Int do
  case envelope do
    Envelope { event: Value(n) } -> n
    Envelope { event: Empty } -> 0
  end
end
fn hasValue(envelope :: Envelope) -> Bool do
  case envelope do
    Envelope { event: Value(_) } -> true
    Envelope { event: Empty } -> false
  end
end
fn projected(envelope :: Envelope) -> Int do
  case envelope.event do
    Value(n) -> n
    Empty -> 0
  end
end
"#,
        );
        let owners = ["Event", "Envelope"].map(|name| NominalDeclaration {
            name: name.into(),
            registry: &registry,
        });
        let mut session = ModelSession::new(std::slice::from_ref(&module), &owners);
        let encode = |session: &mut ModelSession<'_>, name| {
            session.definition(function(&module, name), &signatures[name], &registry, name)
        };
        assert!(encode(&mut session, "nested")
            .unwrap_err()
            .reason
            .contains("no guaranteed alignment"));
        let tagged = encode(&mut session, "hasValue").unwrap();
        let projected = encode(&mut session, "projected").unwrap();
        let event = session
            .constructor(&Ty::Con(TyCon::new("Event")), &registry, "Value")
            .unwrap();
        let envelope = session
            .constructor(&Ty::Con(TyCon::new("Envelope")), &registry, "mk")
            .unwrap();
        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let artifact = format!(
                "{}{}{tagged}{projected}
theorem model_payload : hasValue ({envelope} true ({event} 4#64)) = true ∧
    projected ({envelope} true ({event} 4#64)) = 4#64 := ⟨rfl, rfl⟩",
                super::super::PRELUDE,
                session.prelude(),
            );
            super::super::check_artifact(
                artifact,
                &["model_payload".into()],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn nested_lists_and_tuples_use_checked_types_and_native_mir() {
        let (pack, signature) = lower(
            r#"
fn pack(packet :: (List<List<Int>>, Bool, List<Int>)) -> List<(Bool, List<List<Int>>)> do
  case packet do
    (rows, flag, extra) -> [(flag, [[], extra] ++ rows)]
  end
end
"#,
        );
        let model = translate(&pack, &pack, &signature).unwrap();
        assert_eq!(
            model.parameter_types,
            ["(List (List (BitVec 64)) × Bool × List (BitVec 64))"]
        );
        let packing = translate_definition(&pack, &signature, "pack").unwrap();
        assert!(packing.contains("([] : List (BitVec 64))"));

        let (copy, signature) = lower(
            r#"
fn copy(packets :: List<(Bool, List<List<Int>>)>) -> List<(Bool, List<List<Int>>)> do
  case packets do
    (flag, rows) :: rest -> [(flag, rows)] ++ copy(rest)
    [] -> []
  end
end
"#,
        );
        let copying = translate_definition(&copy, &signature, "copyPackets").unwrap();
        assert!(copying.contains("termination_by structural _mesh_p0"));

        let (select, signature) = lower(
            r#"
fn select(packet :: (List<List<Int>>, Bool, List<Int>)) -> (Bool, List<Int>, Int) do
  (Tuple.second(packet), Tuple.nth(packet, 2), Tuple.size(packet))
end
"#,
        );
        let selecting = translate_definition(&select, &signature, "select").unwrap();

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{}{packing}{copying}{selecting}{}",
                super::super::PRELUDE,
                r#"
theorem pack_fields (rows : List (List (BitVec 64))) (flag : Bool) (extra : List (BitVec 64)) :
    pack (rows, flag, extra) = [(flag, [] :: extra :: rows)] := rfl

theorem copy_fields (packets : List (Bool × List (List (BitVec 64)))) :
    copyPackets packets = packets := by
  induction packets with
  | nil => rfl
  | cons head tail ih =>
    cases head with
    | mk flag rows => exact congrArg (List.cons (flag, rows)) ih

theorem select_fields (rows : List (List (BitVec 64))) (flag : Bool) (extra : List (BitVec 64)) :
    select (rows, flag, extra) = (flag, extra, 3#64) := rfl
"#,
            );
            super::super::check_artifact(
                source,
                &[
                    "pack_fields".into(),
                    "copy_fields".into(),
                    "select_fields".into(),
                ],
                super::super::Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn pointer_abi_does_not_unify_distinct_source_types() {
        let (identity, _) = lower("fn identity(values :: List<Int>) -> List<Int> do values end");
        let (_, different) =
            lower("fn different(values :: List<Int>) -> (Int, Bool) do (1, true) end");
        let error = translate_definition(&identity, &different, "badIdentity").unwrap_err();
        assert!(error.reason.contains("expected kernel model type"));
        assert!(error.reason.contains("got List (BitVec 64)"));

        let (opaque, signature) =
            lower("fn opaque(value :: Map<Int, Bool>) -> Map<Int, Bool> do value end");
        let error = translate_definition(&opaque, &signature, "opaque").unwrap_err();
        assert!(error
            .reason
            .contains("unsupported kernel model source type Map<Int, Bool>"));
    }
}
