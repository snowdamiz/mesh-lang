//! Mesh type checker: Hindley-Milner type inference with extensions.
//!
//! This crate implements type checking and inference for the Mesh language.
//! It builds on the parser's CST/AST to assign types to all expressions,
//! detect type errors, and support features like:
//!
//! - Hindley-Milner type inference with let-polymorphism
//! - Unification with occurs check
//! - Type annotations (explicit and inferred)
//! - Generic functions and data types
//! - Option/Result sugar types
//!
//! # Architecture
//!
//! - [`ty`]: Core type representation (Ty, TyCon, TyVar, Scheme)
//! - [`unify`]: Unification engine with occurs check and level-based generalization
//! - [`env`]: Type environment with scope stack
//! - [`builtins`]: Built-in type and operator registration
//! - [`error`]: Type error types with provenance tracking
//! - [`infer`]: Algorithm J inference engine

// A `TypeError` is built once per reported error while the checker's hot
// path returns `Ok`, so boxing it would cost every signature for nothing;
// several inference passes thread their state through many parameters.
#![allow(clippy::result_large_err, clippy::too_many_arguments)]

pub mod builtins;
mod diagnostics;
pub mod env;
pub mod error;
pub mod exhaustiveness;
pub mod infer;
mod ownership;
mod plaintext;
mod proof_values;
pub mod traits;
pub mod ty;
pub mod unify;

use rowan::TextRange;
use rustc_hash::{FxHashMap, FxHashSet};

use mesh_parser::ast::item::ParamOwnership;

use crate::error::TypeError;
use crate::traits::{ImplDef as TraitImplDef, TraitDef};
use crate::ty::{Scheme, Ty};

// Re-export type registry types for downstream crate consumption (codegen).
pub use crate::infer::{
    default_schema_table, register_variant_constructors, FnConstraints, IndexedSumTypeInfo,
    IndexedVariantInfo, NominalContainment, SchemaInfo, StructDefInfo, SumTypeDefInfo,
    TypeAliasInfo, TypeRegistry, VariantFieldInfo, VariantInfo,
};
// Re-export trait registry for downstream trait resolution (codegen dispatch).
pub use crate::traits::TraitRegistry;
// What a module's `declassify` calls and `@display` exports are, for the
// plaintext build report.
pub use crate::plaintext::{DeclassifySite, DisplayExport, PlaintextFacts};

// ── Cross-Module Type Checking Types ────────────────────────────────────

/// Context built by the driver from already-checked dependency modules.
/// Pre-seeds the type checker's environments before inference begins.
#[derive(Debug, Default)]
pub struct ImportContext {
    /// Exported symbols keyed by full module path.
    pub module_exports: FxHashMap<String, ModuleExports>,

    /// Short qualifiers declared by whole-module imports.
    pub module_qualifiers: FxHashMap<String, String>,

    /// Trait definitions from ALL processed modules (globally visible).
    pub all_trait_defs: Vec<TraitDef>,

    /// Trait impls from ALL processed modules (globally visible, XMOD-05).
    pub all_trait_impls: Vec<TraitImplDef>,

    /// The name of the current module being type-checked (e.g., "Geometry").
    /// None for single-file mode (backward compat). Used to name clustered
    /// route handlers.
    pub current_module: Option<String>,

    /// Whether compiler-provided test-only builtins are available.
    pub test_builtins: bool,

    /// The full names of the project's modules, to tell a module used
    /// without its import from an unknown name.
    pub project_modules: Vec<String>,
}

impl ImportContext {
    /// Create an empty import context (for single-file / backward compat).
    pub fn empty() -> Self {
        Self::default()
    }

    pub(crate) fn module_at_path(&self, path: &str) -> Option<&ModuleExports> {
        self.module_exports.get(path).or_else(|| {
            let short = path.rsplit('.').next()?;
            self.module_exports
                .get(short)
                .filter(|exports| exports.module_name == path)
        })
    }

    pub(crate) fn module_at_qualifier(&self, qualifier: &str) -> Option<&ModuleExports> {
        if let Some(path) = self.module_qualifiers.get(qualifier) {
            return self.module_at_path(path);
        }
        let mut matches = self
            .module_exports
            .iter()
            .filter(|(path, _)| path.rsplit('.').next() == Some(qualifier))
            .map(|(_, exports)| exports);
        let only = matches.next()?;
        matches.next().is_none().then_some(only)
    }
}

/// Exports from a single module.
#[derive(Debug, Default, Clone)]
pub struct ModuleExports {
    /// The full module name (e.g., "Math.Vector").
    pub module_name: String,

    /// Function/value type schemes, keyed by unqualified name.
    pub functions: FxHashMap<String, Scheme>,

    /// Struct definitions exported by this module.
    pub struct_defs: FxHashMap<String, StructDefInfo>,

    /// Sum type definitions exported by this module.
    pub sum_type_defs: FxHashMap<String, SumTypeDefInfo>,

    /// Service definitions exported by this module.
    pub service_defs: FxHashMap<String, ServiceExportInfo>,

    /// Actor definitions exported by this module (name -> type scheme).
    /// Actors are always exported (no `pub` prefix in grammar, same as services).
    pub actor_defs: FxHashMap<String, Scheme>,

    /// Public supervisor starters (name -> type scheme).
    pub supervisor_defs: FxHashMap<String, Scheme>,

    /// Names of private (non-pub) items, for distinguishing "private" from "nonexistent" in errors.
    pub private_names: FxHashSet<String>,

    /// Type aliases exported by this module (pub type only).
    pub type_aliases: FxHashMap<String, TypeAliasInfo>,

    /// Source-visible affine resource type names exported by this module.
    pub resource_types: FxHashSet<String>,

    /// Semantic layout and resource facts, not additional source exports.
    pub nominal_containment: NominalContainment,

    /// Exported structs and sum types that hold plaintext.
    pub plaintext_types: FxHashSet<String>,

    /// Exported functions with no exits, which `Plaintext.map` may apply.
    pub pure_functions: FxHashSet<String>,

    /// Parameter ownership modes for exported functions.
    pub function_ownership: FxHashMap<String, Vec<ParamOwnership>>,

    /// What exported functions require of a call's arguments beyond their
    /// types: a where-clause, the bounds a body infers of them.
    pub function_constraints: FxHashMap<String, FnConstraints>,

    /// Names of the public interfaces this module declares.
    pub interfaces: FxHashSet<String>,
}

impl ModuleExports {
    /// What an importer of `module_name` sees of its `exports`.
    pub fn new(module_name: String, exports: &ExportedSymbols) -> Self {
        let mut module = Self {
            module_name,
            functions: exports.functions.clone(),
            struct_defs: exports.struct_defs.clone(),
            sum_type_defs: exports.sum_type_defs.clone(),
            service_defs: exports.service_defs.clone(),
            actor_defs: exports.actor_defs.clone(),
            supervisor_defs: exports.supervisor_defs.clone(),
            private_names: exports.private_names.clone(),
            type_aliases: exports.type_aliases.clone(),
            resource_types: exports.resource_types.clone(),
            nominal_containment: exports.nominal_containment.clone(),
            plaintext_types: exports.plaintext_types.clone(),
            pure_functions: exports.pure_functions.clone(),
            function_ownership: exports.function_ownership.clone(),
            function_constraints: exports.function_constraints.clone(),
            interfaces: exports
                .trait_defs
                .iter()
                .map(|interface| interface.name.clone())
                .collect(),
        };
        // A file checked in isolation has no module name yet. When its
        // exports become an importable module, attach that identity to its
        // indexed families and every signature that names one.
        let name = &module.module_name;
        let name_origin = |ty: &mut Ty| ty.assign_indexed_origin(name);
        for scheme in module
            .functions
            .values_mut()
            .chain(module.actor_defs.values_mut())
            .chain(module.supervisor_defs.values_mut())
            .chain(
                module
                    .service_defs
                    .values_mut()
                    .flat_map(|service| service.helpers.values_mut()),
            )
        {
            name_origin(&mut scheme.ty);
        }
        for def in module.struct_defs.values_mut() {
            for (_, ty) in &mut def.fields {
                name_origin(ty);
            }
        }
        for def in module.sum_type_defs.values_mut() {
            if let Some(indexed) = &mut def.indexed {
                if indexed.origin.is_empty() {
                    indexed.origin = name.clone();
                }
            }
            for variant in &mut def.variants {
                if let Some(indexed) = &mut variant.indexed {
                    name_origin(&mut indexed.result);
                }
                for field in &mut variant.fields {
                    match field {
                        VariantFieldInfo::Positional(ty) | VariantFieldInfo::Named(_, ty) => {
                            name_origin(ty)
                        }
                    }
                }
            }
        }
        for def in module.type_aliases.values_mut() {
            name_origin(&mut def.aliased_type);
        }
        for (name, constraints) in &module.function_constraints {
            assert!(
                module
                    .functions
                    .get(name)
                    .is_some_and(|scheme| constraints.matches_exported_signature(&scheme.ty)),
                "constraints for exported function `{name}` do not match its signature"
            );
        }
        for (name, ownership) in &module.function_ownership {
            assert!(
                module.functions.get(name).is_some_and(|scheme| matches!(&scheme.ty, Ty::Fun(params, _) if params.len() == ownership.len())),
                "ownership for exported function `{name}` does not match its signature"
            );
        }
        module
    }
}

/// The declared name and source range of an ordinary exported function,
/// together with the exact key used in the module's function export table.
#[derive(Debug, Clone)]
pub struct ExportedFunctionDeclaration {
    pub name: String,
    pub name_range: TextRange,
    pub symbol: String,
}

/// Symbols exported by a module after type checking.
#[derive(Debug, Default, Clone)]
pub struct ExportedSymbols {
    /// Function type schemes (name -> scheme).
    pub functions: FxHashMap<String, Scheme>,
    pub public_function_declarations: Vec<ExportedFunctionDeclaration>,
    /// Struct definitions.
    pub struct_defs: FxHashMap<String, StructDefInfo>,
    /// Sum type definitions.
    pub sum_type_defs: FxHashMap<String, SumTypeDefInfo>,
    /// Service definitions with helper function info.
    pub service_defs: FxHashMap<String, ServiceExportInfo>,
    /// Actor definitions (name -> type scheme).
    pub actor_defs: FxHashMap<String, Scheme>,
    /// Public supervisor definitions (name -> starter type scheme).
    pub supervisor_defs: FxHashMap<String, Scheme>,
    /// Trait definitions declared in this module.
    pub trait_defs: Vec<TraitDef>,
    /// Trait impls declared in this module.
    pub trait_impls: Vec<TraitImplDef>,
    /// Names of private (non-pub) items, for distinguishing "private" from "nonexistent" in errors.
    pub private_names: FxHashSet<String>,
    /// Type alias definitions exported by this module (pub type only).
    pub type_aliases: FxHashMap<String, TypeAliasInfo>,
    /// Source-visible affine resource type names exported by this module.
    pub resource_types: FxHashSet<String>,
    /// Semantic layout and resource facts, not additional source exports.
    pub nominal_containment: NominalContainment,
    /// Exported structs and sum types that hold plaintext.
    pub plaintext_types: FxHashSet<String>,
    /// Exported functions with no exits, which `Plaintext.map` may apply.
    pub pure_functions: FxHashSet<String>,
    /// Parameter ownership modes for exported functions.
    pub function_ownership: FxHashMap<String, Vec<ParamOwnership>>,
    /// What exported functions require of a call's arguments beyond their
    /// types: a where-clause, the bounds a body infers of them.
    pub function_constraints: FxHashMap<String, FnConstraints>,
}

impl ExportedSymbols {
    /// Publish one declaration under its resolved export name, replacing any
    /// earlier scheme and all its metadata, including absent sidecars.
    fn insert_exported_function(
        &mut self,
        name: String,
        scheme: Scheme,
        constraints: Option<FnConstraints>,
        ownership: Option<Vec<ParamOwnership>>,
    ) {
        if let Some(constraints) = &constraints {
            assert!(
                constraints.matches_exported_signature(&scheme.ty),
                "constraints for exported function `{name}` do not match its signature"
            );
        }
        if let Some(ownership) = &ownership {
            assert!(
                matches!(&scheme.ty, Ty::Fun(params, _) if params.len() == ownership.len()),
                "ownership for exported function `{name}` does not match its signature"
            );
        }
        match constraints {
            Some(constraints) => {
                self.function_constraints.insert(name.clone(), constraints);
            }
            None => {
                self.function_constraints.remove(&name);
            }
        }
        match ownership {
            Some(ownership) => {
                self.function_ownership.insert(name.clone(), ownership);
            }
            None => {
                self.function_ownership.remove(&name);
            }
        }
        self.functions.insert(name, scheme);
    }
}

#[cfg(test)]
mod exported_function_tests {
    use super::*;

    #[test]
    fn replacement_by_a_value_clears_both_function_sidecars() {
        let parse = mesh_parser::parse(
            "pub fn shown<T>(x :: T) -> Int where T: Display = 1\n\
             logic do\n  pub theorem two() do 2 == 2 end\n  proof two do refl end\nend",
        );
        let result = check(&parse);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let mut exports = collect_exports(&parse, &result);
        assert!(exports.function_constraints.contains_key("shown"));
        assert!(exports.function_ownership.contains_key("shown"));
        let proof = exports.functions["two"].clone();
        exports.insert_exported_function("shown".into(), proof.clone(), None, None);
        let module = ModuleExports::new("Example".into(), &exports);
        assert_eq!(module.functions["shown"].ty, proof.ty);
        assert!(!module.function_constraints.contains_key("shown"));
        assert!(!module.function_ownership.contains_key("shown"));
    }
}

/// Information about an exported service, containing the helper function
/// signatures and method mappings needed by importing modules.
#[derive(Debug, Default, Clone)]
pub struct ServiceExportInfo {
    /// Service name (e.g., "Counter").
    pub name: String,
    /// Helper functions: maps unqualified name (e.g., "start", "increment")
    /// to their type scheme. These are registered as ServiceName.method in
    /// the importing module's type environment.
    pub helpers: FxHashMap<String, Scheme>,
    /// Method names with their generated function names for MIR resolution.
    /// Maps (method_name, generated_fn_name), e.g., ("start", "__service_counter_start").
    pub methods: Vec<(String, String)>,
}

pub const DEFAULT_CLUSTERED_ROUTE_REPLICATION_COUNT: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusteredRouteReplicationCountSource {
    Default,
    Explicit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClusteredRouteReplicationCount {
    pub value: u32,
    pub source: ClusteredRouteReplicationCountSource,
}

impl ClusteredRouteReplicationCount {
    pub fn defaulted() -> Self {
        Self {
            value: DEFAULT_CLUSTERED_ROUTE_REPLICATION_COUNT,
            source: ClusteredRouteReplicationCountSource::Default,
        }
    }

    pub fn explicit(value: u32) -> Self {
        Self {
            value,
            source: ClusteredRouteReplicationCountSource::Explicit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusteredRouteWrapperMetadata {
    pub handler_name: String,
    pub defining_module: Option<String>,
    pub runtime_name: String,
    pub handler_span: TextRange,
    pub replication_count: ClusteredRouteReplicationCount,
}

// ── TypeckResult ────────────────────────────────────────────────────────

/// The test assertions whose direct calls the compiler expands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestAssertion {
    Assert,
    Equal,
    NotEqual,
    Raises,
    FailMessage,
}

impl TestAssertion {
    pub fn name(self) -> &'static str {
        match self {
            Self::Assert => "assert",
            Self::Equal => "assert_eq",
            Self::NotEqual => "assert_ne",
            Self::Raises => "assert_raises",
            Self::FailMessage => "test_fail_msg",
        }
    }
}

#[derive(Clone, Debug)]
pub enum FunctionReference {
    Defined(String),
    Imported(String),
    /// A supervisor starter already starts the supervisor and returns its PID.
    Supervisor(String),
    /// A direct reference to a registered test assertion, not a user function.
    TestAssertion(TestAssertion),
    /// An explicitly selected, already checked law-only helper's exact MIR symbol.
    LawHelper(String),
}

impl FunctionReference {
    pub fn name(&self) -> &str {
        match self {
            Self::Defined(name)
            | Self::Imported(name)
            | Self::Supervisor(name)
            | Self::LawHelper(name) => name,
            Self::TestAssertion(assertion) => assertion.name(),
        }
    }
}

/// The result of type checking a Mesh program.
///
/// Contains a mapping from source ranges to their inferred types, plus
/// any type errors encountered during checking. Also includes the type
/// registry with struct/sum type/alias definitions needed by codegen
/// to determine memory layouts, and the trait registry for trait method
/// dispatch resolution during MIR lowering.
pub struct TypeckResult {
    // Nominal/variant pairs whose complete layouts were retained but whose
    // conflicting lexical bindings were withheld in an isolated law.
    pub(crate) layout_only_nominal_constructors: Vec<(String, String)>,
    /// References resolved to a top-level function, selected arity or direct test assertion.
    pub function_references: FxHashMap<TextRange, FunctionReference>,
    /// Each name reference bound by a named let, mapped to that declaration.
    pub let_references: FxHashMap<TextRange, TextRange>,
    /// Local proof-value bindings with types checked against their embedded theorem statements.
    pub proof_values: FxHashMap<String, Ty>,
    /// Map from source text ranges to their inferred types.
    pub types: FxHashMap<TextRange, Ty>,
    /// Type errors found during checking.
    pub errors: Vec<TypeError>,
    /// Warnings found during checking (e.g. redundant match arms).
    pub warnings: Vec<TypeError>,
    /// The inferred type of the last expression/item in the program.
    /// `None` if the program has no items or only produces errors.
    pub result_type: Option<Ty>,
    /// Registry of all struct, sum type, and type alias definitions.
    /// Used by codegen to determine memory layouts and variant tags.
    pub type_registry: TypeRegistry,
    /// Registry of all trait definitions and impl registrations.
    /// Used by codegen for trait method dispatch resolution.
    pub trait_registry: TraitRegistry,
    /// Default method bodies from interface definitions.
    /// Keyed by `(trait_name, method_name)`, value is the text range of the
    /// INTERFACE_METHOD node that contains the default body. The lowerer
    /// uses this range to find the method's AST node from the parse tree.
    pub default_method_bodies: FxHashMap<(String, String), TextRange>,
    /// Qualified module names used by this module via `import` declarations.
    /// Maps namespace name (e.g., "Math") to the list of exported function names.
    /// Used by the MIR lowerer to resolve qualified access (e.g., Math.add).
    pub qualified_modules: FxHashMap<String, Vec<String>>,
    /// Function names imported via `from Module import name1, name2` (selective imports).
    /// These names are directly callable without qualification.
    /// Used by the MIR lowerer to skip trait dispatch for imported functions.
    pub imported_functions: Vec<String>,
    /// Names imported from a standard module, each with its module
    /// (`sqrt` -> `Math`).
    pub stdlib_imports: FxHashMap<String, String>,
    /// Service method mappings imported from other modules.
    /// Maps service_name -> Vec<(method_name, generated_fn_name)>.
    /// Used by the MIR lowerer to populate service_modules for cross-module calls.
    pub imported_service_methods: FxHashMap<String, Vec<(String, String)>>,
    /// Locally-defined service export info (for collect_exports).
    /// Maps service_name -> ServiceExportInfo with resolved helper types.
    /// Populated during infer_service_def, consumed by collect_exports.
    pub local_service_exports: FxHashMap<String, ServiceExportInfo>,
    /// Maps call-site TextRange -> mangled callee name (e.g. "slugify__2").
    /// Non-empty only when a call reaches an arity-overloaded fn.
    /// Consumed by the MIR lowerer to emit the correct mangled function reference.
    pub overloaded_call_targets: FxHashMap<TextRange, String>,
    /// Top-level fn names this module defines at more than one arity: each
    /// arity is its own function, named `name__N`.
    pub overloaded_fn_names: FxHashSet<String>,
    /// Metadata for `HTTP.clustered(...)` wrappers keyed by wrapper call range.
    /// Consumed by later lowering so clustered routes reuse declared-handler
    /// runtime-name/count truth instead of inventing an HTTP-only path.
    pub clustered_route_wrappers: FxHashMap<TextRange, ClusteredRouteWrapperMetadata>,
    /// Ranges of function arguments passed where a callback returning `()` is
    /// expected, whose own non-unit result is discarded. Lowering wraps each in
    /// an adapter that calls it and returns `()`.
    pub discarded_callback_results: FxHashSet<TextRange>,
    /// Ranges of `Json` arguments passed where a `String` is expected. Lowering
    /// passes each one's encoded text (`Json.encode`).
    pub json_text_arguments: FxHashSet<TextRange>,
    /// Ownership modes keyed by the direct callee spelling/symbol used by lowering.
    pub function_ownership: FxHashMap<String, Vec<ParamOwnership>>,
    /// What each function requires of a call's arguments beyond their types
    /// (its where-clause, the bounds its body infers of them), by declaration
    /// range, matching the type that `collect_exports` exports.
    pub fn_constraints: FxHashMap<TextRange, FnConstraints>,
    /// Associated types reached through a type parameter: (the variable
    /// standing for the type, trait, associated type name, receiver type).
    /// A specialization knows the receiver, and so the associated type.
    pub assoc_projections: Vec<(Ty, String, String, Ty)>,
    /// The module's `declassify` calls, `@display` exports and functions
    /// with no exits.
    pub plaintext: PlaintextFacts,
}

impl TypeckResult {
    /// Nominal/variant pairs admitted for layout checking only.
    pub fn layout_only_nominal_constructors(&self) -> &[(String, String)] {
        &self.layout_only_nominal_constructors
    }

    /// Every error and then every warning, as diagnostics in `file`, the
    /// source that was checked.
    pub fn diagnostics<'a>(
        &'a self,
        file: &'a mesh_diagnostics::SourceFile,
    ) -> impl Iterator<Item = mesh_diagnostics::Diagnostic> + 'a {
        self.errors
            .iter()
            .chain(&self.warnings)
            .map(move |error| error.to_diagnostic(file))
    }
}

/// Type-check a parsed Mesh program.
///
/// This is the main entry point for the type checker. It walks the AST,
/// infers types for all expressions, checks type annotations, and reports
/// errors.
pub fn check(parse: &mesh_parser::Parse) -> TypeckResult {
    infer::infer(parse)
}

/// Type-check a parsed Mesh program with pre-resolved imports.
///
/// This is the multi-module entry point. The ImportContext contains
/// symbols from already-type-checked dependency modules.
pub fn check_with_imports(parse: &mesh_parser::Parse, import_ctx: &ImportContext) -> TypeckResult {
    infer::infer_with_imports(parse, import_ctx)
}

/// Type-check an expected law body with explicitly selected checked nominal
/// exports. Ordinary nominal constructors use unqualified registry keys;
/// unlike normal imports, this entry point rejects name collisions before
/// seeding that registry, except for an unused, withheld builtin-conflicting
/// constructor recorded explicitly as layout-only.
///
/// The caller must supply only public, already-resolved nominal exports with
/// established declaration identity. An error names the nominal and conflicting
/// symbol so the law binder can diagnose the import rather than the body.
pub fn check_with_nominal_context(
    parse: &mesh_parser::Parse,
    import_ctx: &ImportContext,
) -> Result<TypeckResult, (String, String)> {
    infer::infer_with_nominal_context(parse, import_ctx)
}

/// Bind an isolated expected law to concrete helper signatures selected by
/// the verifier. These are lexical bindings, never ordinary module exports.
pub fn check_with_law_helpers(
    parse: &mesh_parser::Parse,
    helpers: &[(String, String, Ty)],
) -> Result<TypeckResult, (String, String)> {
    infer::infer_with_law_helpers(parse, helpers)
}

/// Check one isolated expected law with both explicitly selected checked
/// nominal layouts and law-local helper signatures. The helper bindings do
/// not enter the ordinary module export table.
pub fn check_with_nominal_context_and_law_helpers(
    parse: &mesh_parser::Parse,
    import_ctx: &ImportContext,
    helpers: &[(String, String, Ty)],
) -> Result<TypeckResult, (String, String)> {
    infer::infer_with_nominal_context_and_law_helpers(parse, import_ctx, helpers)
}

/// Collect what a type-checked module exports: its public functions (each
/// arity of an overloaded one), structs, sum types, aliases and interfaces,
/// its actors and services, and the impls it declares or derives, with the
/// names of the definitions it keeps private.
pub fn collect_exports(parse: &mesh_parser::Parse, typeck: &TypeckResult) -> ExportedSymbols {
    use mesh_parser::ast::{item::Item, AstNode};

    let tree = parse.tree();
    let mut exports = ExportedSymbols {
        nominal_containment: typeck.type_registry.nominal_containment(),
        ..ExportedSymbols::default()
    };
    for (name, ty) in &typeck.proof_values {
        exports.insert_exported_function(name.clone(), Scheme::mono(ty.clone()), None, None);
    }

    // What the module makes public, and the names of what it keeps private
    // (an import of one is "private", not "not found"). Actors and services
    // have no `pub` and are always exported; `Option`, `Result` and
    // `Ordering` are the built-in types, whatever a module says.
    let registry = &typeck.type_registry;
    for item in tree.items() {
        let (name, public) = match &item {
            Item::FnDef(def) => (def.name(), def.visibility().is_some()),
            Item::StructDef(def) => (def.name(), def.visibility().is_some()),
            Item::SumTypeDef(def) => (def.name(), def.visibility().is_some()),
            Item::TypeAliasDef(def) => (def.name(), def.visibility().is_some()),
            Item::InterfaceDef(def) => (def.name(), def.visibility().is_some()),
            Item::ActorDef(def) => (def.name(), true),
            Item::SupervisorDef(def) => (def.name(), def.visibility().is_some()),
            _ => continue,
        };
        let Some((name, name_range)) =
            name.and_then(|node| node.text().map(|text| (text, node.syntax().text_range())))
        else {
            continue;
        };
        if matches!(item, Item::SumTypeDef(_))
            && ["Option", "Result", "Ordering"].contains(&name.as_str())
        {
            continue;
        }
        if !public {
            exports.private_names.insert(name);
            continue;
        }
        // Both nominal aggregate kinds carry their checked containment facts
        // across an import boundary, even when their payload types are private
        // or not directly imported by the next module.
        if matches!(&item, Item::StructDef(_) | Item::SumTypeDef(_)) {
            if registry.is_resource_name(&name) {
                exports.resource_types.insert(name.clone());
            }
            if registry.plaintext_types.contains(&name) {
                exports.plaintext_types.insert(name.clone());
            }
        }
        let item_range = item.syntax().text_range();
        let ty = typeck.types.get(&item_range);
        match item {
            Item::FnDef(fn_def) => {
                let Some(ty) = ty else {
                    continue;
                };
                // Each arity of an overloaded name is its own function.
                let params = fn_def.param_list();
                if typeck.plaintext.pure_functions.contains(&name) {
                    exports.pure_functions.insert(name.clone());
                }
                let export_name = if typeck.overloaded_fn_names.contains(&name) {
                    let arity = params.iter().flat_map(|list| list.params()).count();
                    format!("{name}__{arity}")
                } else {
                    name.clone()
                };
                exports
                    .public_function_declarations
                    .push(ExportedFunctionDeclaration {
                        name,
                        name_range,
                        symbol: export_name.clone(),
                    });
                let ownership = params
                    .iter()
                    .flat_map(|list| list.params())
                    .map(|parameter| parameter.ownership())
                    .collect();
                exports.insert_exported_function(
                    export_name,
                    Scheme::normalize_from_ty(ty.clone()),
                    typeck.fn_constraints.get(&item_range).cloned(),
                    Some(ownership),
                );
            }
            Item::StructDef(_) => {
                let def = registry.struct_defs.get(&name).cloned();
                exports.struct_defs.extend(def.map(|def| (name, def)));
            }
            Item::SumTypeDef(_) => {
                let def = registry.sum_type_defs.get(&name).cloned();
                exports.sum_type_defs.extend(def.map(|def| (name, def)));
            }
            Item::TypeAliasDef(_) => {
                let def = registry.type_aliases.get(&name).cloned();
                exports.type_aliases.extend(def.map(|def| (name, def)));
            }
            Item::InterfaceDef(_) => {
                let def = typeck.trait_registry.get_trait(&name).cloned();
                exports.trait_defs.extend(def);
            }
            Item::SupervisorDef(_) => {
                let scheme = ty.map(|ty| (name, Scheme::normalize_from_ty(ty.clone())));
                exports.supervisor_defs.extend(scheme);
            }
            Item::ActorDef(_) => {
                let scheme = ty.map(|ty| (name, Scheme::normalize_from_ty(ty.clone())));
                exports.actor_defs.extend(scheme);
            }
            _ => unreachable!("only exportable items reach this match"),
        }
    }
    for (name, info) in &typeck.local_service_exports {
        exports.service_defs.insert(name.clone(), info.clone());
    }

    // For trait impls: collect from explicit `impl Trait for Type` AST nodes,
    // plus impls generated by `deriving(...)` clauses on structs/sum types.
    let mut local_impl_traits: Vec<(String, String)> = Vec::new(); // (trait_name, type_name)

    // 1. Explicit impl blocks in the AST.
    for item in tree.items() {
        if let Item::ImplDef(ref impl_def) = item {
            let trait_name = impl_def.interface_name().map(|t| t.text().to_string());
            let type_name = impl_def.type_name().map(|t| t.text().to_string());

            if let (Some(tn), Some(ty)) = (trait_name, type_name) {
                local_impl_traits.push((tn, ty));
            }
        }
    }

    // 2. Impls generated by deriving(...) clauses on structs and sum types.
    //    These don't have explicit ImplDef AST nodes but are registered in
    //    the trait registry during struct/sum type processing.
    for item in tree.items() {
        // Without a deriving clause a type gets the default derives (the
        // loop below exports only those the registry actually holds).
        let defaults = |traits: &[&str]| traits.iter().map(|t| t.to_string()).collect();
        let (type_name, derive_traits) = match &item {
            Item::StructDef(struct_def) => {
                let name = struct_def.name().and_then(|n| n.text());
                let traits = if struct_def.has_deriving_clause() {
                    struct_def.deriving_traits()
                } else {
                    defaults(&["Debug", "Eq", "Ord", "Hash"])
                };
                (name, traits)
            }
            Item::SumTypeDef(sum_def) => {
                let name = sum_def.name().and_then(|n| n.text());
                let traits = if sum_def.has_deriving_clause() {
                    sum_def.deriving_traits()
                } else {
                    defaults(&["Debug", "Eq", "Ord"])
                };
                (name, traits)
            }
            _ => (None, vec![]),
        };
        if let Some(type_name) = type_name {
            for trait_name in derive_traits {
                // Map user-facing derive names to internal trait names.
                // "Json" derives both ToJson and FromJson.
                let internal_traits: &[&str] = match trait_name.as_str() {
                    "Json" => &["ToJson", "FromJson"],
                    "Row" => &["FromRow"],
                    _ => {
                        // For Eq, Ord, Display, Debug, Hash, Schema etc.
                        // store the name directly -- we'll match below.
                        &[] // handled by pushing single name
                    }
                };
                if internal_traits.is_empty() {
                    local_impl_traits.push((trait_name, type_name.clone()));
                } else {
                    for &t in internal_traits {
                        local_impl_traits.push((t.to_string(), type_name.clone()));
                    }
                }
            }
        }
    }

    for impl_def in typeck.trait_registry.all_impls() {
        for (tn, ty) in &local_impl_traits {
            if impl_def.trait_name == *tn && impl_def.impl_type_name == *ty {
                // Avoid duplicates (explicit impl + deriving could overlap)
                if !exports.trait_impls.iter().any(|i| {
                    i.trait_name == impl_def.trait_name
                        && i.impl_type_name == impl_def.impl_type_name
                }) {
                    exports.trait_impls.push(impl_def.clone());
                }
            }
        }
    }

    exports
}

#[cfg(test)]
mod law_helper_binding_tests {
    use super::*;

    fn nominal_imports(sources: &[(&str, &str)]) -> ImportContext {
        let mut imports = ImportContext::empty();
        for &(module, source) in sources {
            let parse = mesh_parser::parse(source);
            assert!(parse.ok(), "{:?}", parse.errors());
            let types = check(&parse);
            assert!(types.errors.is_empty(), "{:?}", types.errors);
            imports.module_exports.insert(
                module.into(),
                ModuleExports::new(module.into(), &collect_exports(&parse, &types)),
            );
        }
        imports
    }

    #[test]
    fn isolated_context_withholds_only_an_unused_conflicting_variant_binding() {
        let source = "pub type Value do
  Whole(Int)
  Decimal(Float)
  Text(String)
end
";
        let imports = nominal_imports(&[("Owner", source)]);
        let identity = mesh_parser::parse("fn keep(value :: Value) -> Value = value");
        let checked = check_with_nominal_context(&identity, &imports).unwrap();
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        assert_eq!(
            checked.layout_only_nominal_constructors(),
            &[("Value".to_owned(), "Text".to_owned())]
        );
        let variants = &checked.type_registry.sum_type_defs["Value"].variants;
        assert_eq!(
            variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["Whole", "Decimal", "Text"]
        );
        assert!(matches!(
            variants[2].fields.as_slice(),
            [VariantFieldInfo::Positional(ty)] if *ty == Ty::string()
        ));
        let other_ctor = mesh_parser::parse("fn make() -> Value = Value.Whole(4)");
        assert!(check_with_nominal_context(&other_ctor, &imports)
            .unwrap()
            .errors
            .is_empty());

        for body in [
            r#"fn make() -> Value = Text("value")"#,
            r#"fn make() -> Value = Value.Text("value")"#,
            r#"fn make() -> DbValue = DbValue.Text("value")"#,
            r#"fn make() -> Value do
  let make = Text
  make("value")
end"#,
            "fn match_value(v :: Value) -> Bool do case v do Text(_) -> true\n _ -> false end end",
            "fn match_value(v :: Value) -> Bool do case v do Value.Text(_) -> true\n _ -> false end end",
            "fn match_value(v :: Value) -> Bool do case v do Text -> true\n _ -> false end end",
            "fn match_value(v :: Value) -> Bool do case v do Value.Text -> true\n _ -> false end end",
            "fn match_value(v :: DbValue) -> Bool do case v do DbValue.Text(_) -> true\n _ -> false end end",
            r##"fn render() -> String = "#{Value.Text("value")}" "##,
        ] {
            let expected = mesh_parser::parse(body);
            assert!(expected.ok(), "{body}: {:?}", expected.errors());
            assert_eq!(
                check_with_nominal_context(&expected, &imports).err(),
                Some(("Value".to_owned(), "Text".to_owned())),
                "{body}"
            );
        }
        let helper = [(
            "Text".into(),
            "Owner__Text".into(),
            Ty::fun(vec![], Ty::int()),
        )];
        assert_eq!(
            check_with_nominal_context_and_law_helpers(&identity, &imports, &helper).err(),
            Some(("Value".to_owned(), "Text".to_owned()))
        );

        // Ordinary checking retains both local and builtin qualified
        // constructors. The strict context's exception is not a new rule
        // for ordinary modules.
        let ordinary = check(&mesh_parser::parse(&format!(
            r#"{source}
fn value() -> Value = Text("v")
fn db() -> DbValue = DbValue.Text("d")
fn qualified() -> Value = Value.Text("q")
"#
        )));
        assert!(ordinary.errors.is_empty(), "{:?}", ordinary.errors);
        assert!(ordinary.layout_only_nominal_constructors().is_empty());
    }

    #[test]
    fn unused_variant_exception_preserves_other_strict_context_collisions() {
        let expected = mesh_parser::parse("fn keep(n :: Int) -> Int = n");
        for (source, name, conflicting) in [
            (
                "pub struct Text do
  n :: Int
end",
                "Text",
                "Text",
            ),
            (
                "pub type Collision do
  Int
end",
                "Collision",
                "Int",
            ),
            (
                "pub type Collision do
  Some(Int)
end",
                "Collision",
                "Some",
            ),
            ("pub type Collision do\n  Fun\nend", "Collision", "Fun"),
            (
                "pub type Collision do\n  println\nend",
                "Collision",
                "println",
            ),
        ] {
            let imports = nominal_imports(&[("Owner", source)]);
            assert_eq!(
                check_with_nominal_context(&expected, &imports).err(),
                Some((name.to_owned(), conflicting.to_owned())),
                "{source}"
            );
        }
        let duplicate_types = nominal_imports(&[
            ("OwnerA", "pub type Shared do\n  Alpha\nend"),
            ("OwnerB", "pub type Shared do\n  Beta\nend"),
        ]);
        assert_eq!(
            check_with_nominal_context(&expected, &duplicate_types).err(),
            Some(("Shared".to_owned(), "Shared".to_owned()))
        );
        let first = "pub type First do
  Text(String)
end";
        let second = "pub type Second do
  Text(String)
end";
        let imports = nominal_imports(&[("OwnerA", first), ("OwnerB", second)]);
        assert_eq!(
            check_with_nominal_context(&expected, &imports).err(),
            Some(("Second".to_owned(), "Text".to_owned()))
        );
    }

    #[test]
    fn checked_nominal_context_and_helpers_share_one_collision_checked_environment() {
        let source = mesh_parser::parse(
            r#"
pub type Reading do
  Sample(Int)
end
fn read(value :: Reading) -> Int do
  case value do
    Sample(n) -> n
  end
end
"#,
        );
        let types = check(&source);
        assert!(types.errors.is_empty());
        let mut imports = ImportContext::empty();
        imports.module_exports.insert(
            "Owner".into(),
            ModuleExports::new("Owner".into(), &collect_exports(&source, &types)),
        );
        let expected = mesh_parser::parse("fn target(n :: Int) -> Int do read(Sample(n)) end");
        use mesh_parser::AstNode;
        let helper = source.tree().fn_defs().next().unwrap();
        let signature = types
            .types
            .get(&helper.syntax().text_range())
            .unwrap()
            .clone();
        let helpers = [("read".into(), "Owner__read".into(), signature.clone())];
        let checked =
            check_with_nominal_context_and_law_helpers(&expected, &imports, &helpers).unwrap();
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        assert!(checked.function_references.values().any(|reference| matches!(reference, FunctionReference::LawHelper(symbol) if symbol == "Owner__read")));
        for name in ["Reading", "Sample"] {
            let collision = [(name.into(), "Owner__read".into(), signature.clone())];
            assert!(
                check_with_nominal_context_and_law_helpers(&expected, &imports, &collision)
                    .is_err()
            );
        }
    }

    #[test]
    fn checked_helper_binds_only_in_law_environment() {
        let source = mesh_parser::parse("fn target(text :: String) -> String do local(text) end");
        let signature = Ty::Fun(vec![Ty::string()], Box::new(Ty::string()));
        let bindings = [("local".into(), "Owner__local".into(), signature.clone())];
        assert!(!check(&source).errors.is_empty());
        let result = check_with_law_helpers(&source, &bindings).unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert!(result.function_references.iter().any(|(range, reference)| {
            matches!(reference, FunctionReference::LawHelper(symbol) if symbol == "Owner__local")
                && result.types.get(range) == Some(&signature)
        }));
        let wrong = mesh_parser::parse("fn target() -> String do local(4) end");
        assert!(!check_with_law_helpers(&wrong, &bindings)
            .unwrap()
            .errors
            .is_empty());
        let shadowed = mesh_parser::parse("fn target(local :: String) -> String do local end");
        let result = check_with_law_helpers(&shadowed, &bindings).unwrap();
        assert!(result.errors.is_empty());
        assert!(!result
            .function_references
            .values()
            .any(|reference| matches!(reference, FunctionReference::LawHelper(_))));
        let collision = [("println".into(), "Owner__println".into(), signature)];
        assert!(check_with_law_helpers(&source, &collision).is_err());
    }
}
