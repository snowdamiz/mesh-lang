//! Binds Mesh logic files to checked program declarations and their proofs.

use mesh_diagnostics::{Code, Diagnostic, SourceFile};
use mesh_pkg::project::laws::{CheckedStandaloneLogicProject, CheckedStandaloneLogicSource};
use std::{collections::HashSet, fmt::Write as _};

#[path = "verify_logic_dependent.rs"]
mod dependent;
#[path = "verify_logic_native.rs"]
mod native;
#[path = "verify_logic_render.rs"]
mod render;
#[cfg(test)]
#[path = "verify_logic_symbolic_string.rs"]
mod symbolic_string;

use mesh_codegen::mir::lower::LoweredSignature;
use mesh_parser::logic::{self, Arm, Binary, Binder, Declaration, Pattern, Proof, Term};
use mesh_typeck::ty::{NatIndex, TyCon, TyVar};
use mesh_typeck::{TypeRegistry, VariantFieldInfo};

use super::*;

#[derive(Default)]
pub(super) struct Program {
    imports: BTreeMap<String, Import>,
    specifications: BTreeMap<String, (Declaration, Location)>,
    proofs: BTreeMap<String, (Declaration, Location)>,
    embedded_theorem_modules: BTreeMap<String, String>,
    closed_string_owner: Option<CheckedStandaloneLogicSource>,
    entry_model: Option<std::sync::Arc<NativeModel>>,
    entry_dependent_model: Option<std::sync::Arc<entry_logic::DependentEntryModel>>,
}

#[path = "verify_entry_logic.rs"]
mod entry_logic;
pub(crate) use entry_logic::EntryLogic;
use entry_logic::{NativeModel, ENTRY_NAMESPACE};

#[derive(Clone)]
struct Import {
    original_signature: Option<(std::sync::Arc<TypeRegistry>, bool)>,
    syntax: logic::LogicImport,
    module: String,
    module_id: ModuleId,
    source_name: String,
    binding: ImportBinding,
    requirements: String,
    location: Location,
}

#[derive(Clone, PartialEq, Eq)]
enum ImportBinding {
    Function {
        signature: Ty,
        request_specialization: bool,
    },
    Nominal {
        ty: Ty,
        constructors: Vec<String>,
    },
    Parametric {
        signature: Ty,
        parameters: Vec<String>,
    },
    NominalFamily {
        constructors: Vec<String>,
    },
}

/// Structural identity of an admitted import, keyed by its source alias.
/// The definition IDs and nominal identities belong to the prepared model
/// session; they are not proof evidence or reference-renderer names.
pub(super) enum CheckedImport {
    Function(verify_proof::model::DefinitionId),
    Nominal(verify_proof::model::ModelType),
    NominalFamily {
        name: String,
        origin: Option<String>,
    },
}

/// Both adapters consume the same checked import preparation. The reference
/// strings retain their existing order and spelling; the dependent adapter
/// resolves the structural identities against the originating ModelSession.
pub(super) struct PreparedImports {
    compiled: render::NativeImports,
    pub(super) aliases: String,
    pub(super) templates: String,
    pub(super) imports: BTreeMap<String, CheckedImport>,
    /// Keys are (source import alias, source constructor spelling).
    /// Concrete indexed types expose only their feasible constructors, with
    /// original family ordinals rather than renumbered positions.
    pub(super) constructors: BTreeMap<(String, String), verify_proof::model::ConstructorRef>,
}

pub(super) struct Theorem {
    pub(super) entry: InventoryEntry,
    pub(super) proof_location: Option<Location>,
}

pub(super) struct ProofFailure {
    pub(super) code: Code,
    pub(super) reason: String,
    pub(super) location: Option<Location>,
}

/// Dependency-ordered, kernel-checked declarations and their source theorem
/// associations. The IDs are local to this admitted logic program, not
/// globally authenticated declaration identities.
pub(super) type NativeEvidence = (
    Vec<mesh_verify_core::proof::Declaration>,
    BTreeMap<String, mesh_verify_core::proof::DeclarationId>,
);

pub(super) enum SelectedNativeEvidence {
    FirstOrder(NativeEvidence),
    Dependent(dependent::DependentEvidence, Option<[u8; 32]>),
}

impl From<String> for ProofFailure {
    fn from(reason: String) -> Self {
        Self {
            code: Code::LawUnsupported,
            reason,
            location: None,
        }
    }
}

impl From<verify_solver::EncodingError> for ProofFailure {
    fn from(error: verify_solver::EncodingError) -> Self {
        Self {
            code: error.code,
            reason: error.reason,
            location: None,
        }
    }
}

impl Program {
    pub(super) fn add_file(
        &mut self,
        project: &ProjectData,
        checked: &CheckedProject,
        path: &str,
        source: &SourceFile,
        parsed: logic::LogicFile,
    ) -> Result<(), Diagnostic> {
        let lines = LineIndex::new(source.text().expect("logic source text"));
        self.add_parsed(project, checked, None, parsed, source, |span| {
            Location::new(path, &lines, span)
        })
    }
}

impl Program {
    /// Admit only a freshly discovered, checked singleton source owner.
    /// The actual Program and its own inventory are constructed before
    /// the ordinary parser's refusal may be retired. No proof truth is
    /// checked here; the selected verifier owns the verdict.
    pub(super) fn from_closed_string_project(
        checked: CheckedStandaloneLogicProject,
    ) -> Result<(Self, mesh_pkg::frontend::Analysis), String> {
        let (owner, analysis) = checked.into_parts();
        let manifest = analysis
            .manifest
            .as_ref()
            .ok_or("missing checked manifest")?;
        if manifest.package.name != owner.package()
            || manifest.package.version != owner.version()
            || !manifest.dependencies.is_empty()
            || manifest.native.is_some()
            || analysis
                .project
                .graph
                .modules
                .iter()
                .any(|module| module.dependency_root.is_some())
            || analysis
                .project
                .module_parses
                .iter()
                .any(|parse| parse.tree().logic_blocks().next().is_some())
        {
            return Err("closed String owner does not match the checked project scope".into());
        }
        let parsed = logic::closed_string::parse(owner.text()).map_err(|error| error.message)?;
        let path = portable_path(owner.path())?;
        let file = SourceFile::new(owner.root().join(owner.path()), owner.text());
        let mut program = Self::default();
        program
            .add_file(
                &analysis.project,
                &analysis.checked,
                &path,
                &file,
                parsed.logic().clone(),
            )
            .map_err(|error| error.message().to_owned())?;
        program.closed_string_owner = Some(owner);
        let owner = program
            .closed_string_owner
            .as_ref()
            .expect("attached owner");
        let inventory = program.inventory_for_package(owner.package(), None)?;
        // Validate the actual inventory subject, canonical wire field
        // bounds, and shared reference rendering before source admission.
        program.closed_string_subject(&inventory)?;
        Ok((program, analysis))
    }

    pub(super) fn has_closed_string_owner(&self) -> bool {
        self.closed_string_owner.is_some()
    }

    fn has_closed_string_syntax(&self) -> bool {
        self.specifications.values().any(|(declaration, _)| {
            matches!(
                declaration,
                Declaration::Theorem {
                    proposition: Term::ClosedStringEqual(_),
                    ..
                }
            )
        })
    }

    pub(super) fn closed_string_subject(
        &self,
        theorems: &[Theorem],
    ) -> Result<render::project_string::Subject, String> {
        let owner = self
            .closed_string_owner
            .as_ref()
            .ok_or("missing discovered closed String source owner")?;
        self.validate_closed_string_owner(owner.package(), None)?;
        let [theorem] = theorems else {
            return Err("closed String inventory must contain exactly one theorem".into());
        };
        let proof = theorem
            .proof_location
            .as_ref()
            .ok_or("missing closed String proof location")?;
        render::project_string::Subject::from_inventory(owner, &theorem.entry, proof)
    }

    fn validate_closed_string_owner(
        &self,
        package: &str,
        dependency: Option<&Path>,
    ) -> Result<(), String> {
        let owner = self
            .closed_string_owner
            .as_ref()
            .ok_or("missing discovered closed String source owner")?;
        if package != owner.package()
            || dependency.is_some()
            || !self.embedded_theorem_modules.is_empty()
            || !self.imports.is_empty()
            || self.specifications.len() != 1
            || self.proofs.len() != 1
            || self.entry_model.is_some()
            || self.entry_dependent_model.is_some()
        {
            return Err(
                "closed String equality requires its discovered isolated standalone logic owner"
                    .into(),
            );
        }
        let parsed = logic::closed_string::parse(owner.text()).map_err(|error| error.message)?;
        let path = portable_path(owner.path())?;
        let lines = LineIndex::new(owner.text());
        let [specification, proof] = parsed.logic().declarations.as_slice() else {
            return Err("invalid discovered closed String declarations".into());
        };
        let (name, span) = name_and_span(specification);
        let (proof_name, proof_span) = name_and_span(proof);
        if name != proof_name
            || !self
                .specifications
                .get(name)
                .is_some_and(|(actual, location)| {
                    actual == specification && *location == Location::new(&path, &lines, span)
                })
            || !self.proofs.get(name).is_some_and(|(actual, location)| {
                actual == proof && *location == Location::new(&path, &lines, proof_span)
            })
        {
            return Err(
                "closed String Program declarations do not match the exact discovered source"
                    .into(),
            );
        }
        // Claiming a source owner never substitutes for the ordinary binder.
        let declarations = self.ordered_declarations()?;
        render::binding_plan(&declarations, &render::NativeImports::default())?;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct PackagePrograms {
    pub(super) root: Program,
    dependencies: BTreeMap<PathBuf, Program>,
}

pub(super) struct PackageTheorems<'a> {
    pub(super) program: &'a Program,
    pub(super) theorems: Vec<Theorem>,
}

impl PackagePrograms {
    pub(super) fn install_closed_string(&mut self, program: Program) -> Result<(), String> {
        if !program.has_closed_string_owner()
            || !self.dependencies.is_empty()
            || !self.root.specifications.is_empty()
            || !self.root.proofs.is_empty()
            || !self.root.imports.is_empty()
            || !self.root.embedded_theorem_modules.is_empty()
            || self.root.entry_model.is_some()
            || self.root.entry_dependent_model.is_some()
            || self.root.has_closed_string_owner()
        {
            return Err(
                "closed String Program cannot replace another checked logic program".into(),
            );
        }
        self.root = program;
        Ok(())
    }

    pub(super) fn inventory(&self, package: &str) -> Result<Vec<PackageTheorems<'_>>, String> {
        let mut groups = Vec::new();
        for (owner, program) in std::iter::once((None, &self.root)).chain(
            self.dependencies
                .iter()
                .map(|(root, program)| (Some(root), program)),
        ) {
            let theorems = match owner {
                None => program.inventory_for_package(package, None)?,
                Some(root) => {
                    let manifest = mesh_pkg::Manifest::from_file(&root.join("mesh.toml"))
                        .map_err(|error| error.message().to_string())?;
                    program.inventory_for_package(&manifest.package.name, Some(root))?
                }
            };
            if !theorems.is_empty() {
                groups.push(PackageTheorems { program, theorems });
            }
        }
        let mut targets = BTreeSet::new();
        for theorem in groups.iter().flat_map(|group| &group.theorems) {
            if !targets.insert(&theorem.entry.target) {
                return Err(format!(
                    "Ambiguous theorem target `{}`",
                    theorem.entry.target
                ));
            }
        }
        Ok(groups)
    }

    pub(super) fn programs(&self) -> impl Iterator<Item = &Program> {
        self.dependencies
            .values()
            .chain(std::iter::once(&self.root))
    }

    pub(super) fn verification_lowering(&self) -> crate::VerificationLowering {
        let mut lowering = crate::VerificationLowering::default();
        for program in self.programs() {
            program.request_specializations(&mut lowering);
        }
        lowering
    }

    pub(super) fn add_project_blocks(
        &mut self,
        project: &ProjectData,
        checked: &CheckedProject,
        files: &[SourceFile],
    ) -> Result<(), Diagnostic> {
        for &id in &project.compilation_order {
            let index = id.0 as usize;
            let tree = project.module_parses[index].tree();
            let mut blocks = tree.logic_blocks().peekable();
            if blocks.peek().is_none() {
                continue;
            }
            let module = project.graph.get(id);
            let path = portable_path(&module.path)
                .map_err(|error| Diagnostic::new(Code::PathNotFound, error))?;
            let source = &project.module_sources[index];
            let lines = LineIndex::new(source);
            let owner = module.dependency_root.as_deref();
            let program = match owner {
                Some(root) => self.dependencies.entry(root.to_owned()).or_default(),
                None => &mut self.root,
            };
            for block in blocks {
                let range = block.body_range().ok_or_else(|| {
                    Diagnostic::internal(format!("Invalid logic block in {path}"))
                })?;
                let start = u32::from(range.start());
                let end = u32::from(range.end());
                let body = &source[start as usize..end as usize];
                let at = |span: Span| {
                    Location::new(
                        &path,
                        &lines,
                        Span::new(start + span.start, start + span.end),
                    )
                };
                // The frontend reports a syntax error in the block first.
                let parsed = logic::parse_body(body).map_err(|error| {
                    Diagnostic::internal(format!("{}: {}", at(error.span), error.message))
                })?;
                for declaration in &parsed.declarations {
                    if let Declaration::Theorem { name, .. } = declaration {
                        program
                            .embedded_theorem_modules
                            .insert(name.clone(), module.name.clone());
                    }
                }
                program.add_parsed(project, checked, owner, parsed, &files[index], at)?;
            }
        }
        Ok(())
    }
}

impl Program {
    fn add_parsed(
        &mut self,
        project: &ProjectData,
        checked: &CheckedProject,
        owner: Option<&Path>,
        parsed: logic::LogicFile,
        source: &SourceFile,
        at: impl Fn(Span) -> Location,
    ) -> Result<(), Diagnostic> {
        for import in parsed.imports {
            let name = import.alias.as_ref().unwrap_or(&import.name).clone();
            if self.is_entry_import(&name) {
                let previous = &self.imports[&name];
                if previous.matches_entry_import(&import) {
                    continue;
                }
                return Err(Diagnostic::in_file(
                    Code::LawBindingUnresolved,
                    source,
                    format!(
                        "Logic import `{name}` is ambiguous with the entry import at {}",
                        previous.location
                    ),
                )
                .at(at(import.span).span(), ""));
            }
            let candidate = bind_import(project, checked, owner, &import, at(import.span), source)?;
            if let Some((_, previous)) = self.specifications.get(&name) {
                return Err(Diagnostic::in_file(
                    Code::LawBindingUnresolved,
                    source,
                    format!("Logic import `{name}` conflicts with the declaration at {previous}"),
                )
                .at(candidate.location.span(), ""));
            }
            if let Some(previous) = self.imports.get(&name) {
                if previous.module_id != candidate.module_id
                    || previous.source_name != candidate.source_name
                    || previous.binding != candidate.binding
                {
                    return Err(Diagnostic::in_file(
                        Code::LawBindingUnresolved,
                        source,
                        format!(
                            "Logic import `{name}` is ambiguous with the import at {}",
                            previous.location
                        ),
                    )
                    .at(candidate.location.span(), ""));
                }
            } else {
                self.imports.insert(name, candidate);
            }
        }
        for declaration in parsed.declarations {
            let (name, span) = name_and_span(&declaration);
            let name = name.to_owned();
            let location = at(span);
            let collection = if matches!(declaration, Declaration::Proof { .. }) {
                &mut self.proofs
            } else {
                if let Some(previous) = self.imports.get(&name) {
                    return Err(Diagnostic::in_file(
                        Code::LawBindingUnresolved,
                        source,
                        format!(
                            "Logic declaration `{name}` conflicts with the import at {}",
                            previous.location
                        ),
                    )
                    .at(location.span(), ""));
                }
                &mut self.specifications
            };
            if let Some((_, previous)) = collection.get(&name) {
                return Err(Diagnostic::in_file(
                    Code::LawBindingUnresolved,
                    source,
                    format!("Duplicate logic declaration `{name}` at {previous}"),
                )
                .at(location.span(), ""));
            }
            collection.insert(name, (declaration, location));
        }
        Ok(())
    }

    #[cfg(test)]
    fn inventory(&self, package: &str) -> Result<Vec<Theorem>, String> {
        self.inventory_for_package(package, None)
    }

    fn inventory_for_package(
        &self,
        package: &str,
        dependency: Option<&Path>,
    ) -> Result<Vec<Theorem>, String> {
        if self.has_closed_string_owner() || self.has_closed_string_syntax() {
            self.validate_closed_string_owner(package, dependency)?;
        }
        let scope = self.dependency_scope();
        if self.specifications.values().any(|(declaration, _)| {
            matches!(declaration, Declaration::Theorem { public: true, .. })
        }) {
            for sort in ["Nat", "Prop"] {
                if scope.globals.contains(sort) || scope.constructors.contains_key(sort) {
                    return Err(format!(
                        "Logic name `{sort}` shadows a builtin sort used by exported proof values"
                    ));
                }
            }
        }
        for (name, (_, location)) in &self.proofs {
            if !matches!(
                self.specifications.get(name),
                Some((Declaration::Theorem { .. }, _))
            ) {
                return Err(format!(
                    "{location}: Proof `{name}` has no corresponding theorem"
                ));
            }
        }
        let mut theorems = Vec::new();
        for (name, (declaration, location)) in &self.specifications {
            let Declaration::Theorem { params, .. } = declaration else {
                continue;
            };
            let (module, previous_module) = match dependency {
                None => (ROOT_LOGIC_MODULE.to_owned(), None),
                Some(root) => {
                    let owner = &self.embedded_theorem_modules[name];
                    let relative = Path::new(&location.path).strip_prefix(root).map_err(|_| {
                        format!(
                            "Theorem in `{}` is outside dependency `{}`",
                            location.path,
                            root.display()
                        )
                    })?;
                    let carrier = format!("<dependency-logic:{}>", portable_path(relative)?);
                    (format!("<dependency-logic:{owner}>"), Some(carrier))
                }
            };
            let target = Target::named_theorem(package, module, name, params.len());
            let legacy_target = previous_module.map(|module| Target {
                module,
                ..target.clone()
            });
            theorems.push(Theorem {
                entry: InventoryEntry::named_theorem(
                    target,
                    legacy_target,
                    self.requirement_digest(name, &scope),
                    location.clone(),
                ),
                proof_location: self.proofs.get(name).map(|(_, location)| location.clone()),
            });
        }
        if theorems.is_empty() && (!self.specifications.is_empty() || !self.imports.is_empty()) {
            return Err("Logic declarations need at least one theorem".into());
        }
        Ok(theorems)
    }

    /// Elaborate and check the native logic environment.
    #[cfg(test)]
    pub(super) fn verify_native(&self) -> Result<(), ProofFailure> {
        self.native_evidence().map(|_| ())
    }

    /// Elaborate and check the complete no-import native logic environment.
    /// No declarations or theorem associations are returned on failure.
    pub(super) fn native_evidence(&self) -> Result<NativeEvidence, ProofFailure> {
        native::evidence(self)
    }

    /// Select the calculus from the declared syntax, never by retrying a
    /// proof rejected by another checker.
    pub(super) fn requires_dependent_native(&self) -> bool {
        fn dependent_term(term: &Term) -> bool {
            match term {
                Term::Name(parts) => parts.first().is_some_and(|name| {
                    matches!(
                        name.as_str(),
                        "Type" | "Prop" | "List" | "Unit" | "Empty" | "Prod" | "Sigma" | "Subtype"
                    )
                }),
                Term::Binary(Binary::Arrow, _, _)
                | Term::Lambda(..)
                | Term::Pair(..)
                | Term::Match(..) => true,
                Term::Binary(_, a, b) | Term::Annotate(a, b) => {
                    dependent_term(a) || dependent_term(b)
                }
                Term::Call(head, args) => dependent_term(head) || args.iter().any(dependent_term),
                Term::Forall(binder, body) | Term::Exists(binder, body) => {
                    dependent_term(&binder.ty) || dependent_term(body)
                }
                Term::Let(binder, value, body) => {
                    dependent_term(&binder.ty) || dependent_term(value) || dependent_term(body)
                }
                Term::If(c, a, b) => dependent_term(c) || dependent_term(a) || dependent_term(b),
                Term::Nat(_)
                | Term::Bool(_)
                | Term::ClosedStringEqual(_)
                | Term::StringLiteral(_) => false,
            }
        }
        fn dependent_proof(proof: &Proof, scope: &SortHints) -> bool {
            let needs_dependent =
                |term| dependent_term(term) || scalar_extension(term, None, scope);
            match proof {
                Proof::Induction(..) | Proof::Branch(..) | Proof::Unfold(..) => true,
                Proof::Cases(_, arms) => arms.iter().any(|arm| {
                    !matches!(arm.pattern, Pattern::Bool(_)) || dependent_proof(&arm.body, scope)
                }),
                Proof::Exact(term) => needs_dependent(term),
                Proof::Intro(name, proof) => {
                    let mut inner = scope.clone();
                    inner.remove(name);
                    dependent_proof(proof, &inner)
                }
                Proof::Left(proof) | Proof::Right(proof) => dependent_proof(proof, scope),
                Proof::Split(a, b) => dependent_proof(a, scope) || dependent_proof(b, scope),
                Proof::Witness(term, proof)
                | Proof::Rewrite(term, proof)
                | Proof::Change(term, proof) => {
                    needs_dependent(term) || dependent_proof(proof, scope)
                }
                Proof::Refl | Proof::Goal => false,
            }
        }
        // The first-order checker has Int arithmetic/ordering, but not
        // mathematical Nat arithmetic or Bool ordering. Select the dependent
        // checker from contextual sort hints before checking any proof.
        type SortHints = BTreeMap<String, &'static str>;
        fn scalar(ty: &Term) -> Option<&'static str> {
            match ty {
                Term::Name(parts) if parts.len() == 1 => match parts[0].as_str() {
                    "Int" => Some("Int"),
                    "Nat" => Some("Nat"),
                    "Bool" => Some("Bool"),
                    _ => None,
                },
                _ => None,
            }
        }
        fn hint(term: &Term, scope: &SortHints) -> Option<&'static str> {
            match term {
                Term::Name(parts) if parts.len() == 1 => scope.get(&parts[0]).copied(),
                Term::Call(head, args) if args.is_empty() => hint(head, scope),
                Term::Bool(_) => Some("Bool"),
                Term::Annotate(_, ty) => scalar(ty),
                Term::Binary(Binary::Add | Binary::Sub | Binary::Mul, a, b) | Term::If(_, a, b) => {
                    hint(a, scope).or_else(|| hint(b, scope))
                }
                Term::Binary(
                    Binary::Lt
                    | Binary::Le
                    | Binary::Gt
                    | Binary::Ge
                    | Binary::Eq
                    | Binary::Ne
                    | Binary::And
                    | Binary::Or,
                    ..,
                ) => Some("Bool"),
                _ => None,
            }
        }
        fn bind(scope: &mut SortHints, binder: &Binder) {
            // Even a non-scalar local shadows a previously declared value.
            scope.remove(&binder.name);
            if let Some(sort) = scalar(&binder.ty) {
                scope.insert(binder.name.clone(), sort);
            }
        }
        fn scalar_extension(
            term: &Term,
            expected: Option<&'static str>,
            scope: &SortHints,
        ) -> bool {
            match term {
                Term::Binary(op, a, b) => {
                    let hinted = hint(a, scope).or_else(|| hint(b, scope));
                    let operand = match op {
                        Binary::Add | Binary::Sub | Binary::Mul => {
                            let sort = expected.or(hinted);
                            if sort != Some("Int") {
                                return true;
                            }
                            sort
                        }
                        Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge => {
                            if hinted != Some("Int") {
                                return true;
                            }
                            hinted
                        }
                        Binary::Eq | Binary::Ne => hinted,
                        _ => None,
                    };
                    scalar_extension(a, operand, scope) || scalar_extension(b, operand, scope)
                }
                Term::If(c, a, b) => {
                    let branch = expected
                        .or_else(|| hint(a, scope))
                        .or_else(|| hint(b, scope));
                    scalar_extension(c, Some("Bool"), scope)
                        || scalar_extension(a, branch, scope)
                        || scalar_extension(b, branch, scope)
                }
                Term::Annotate(value, ty) => {
                    scalar_extension(value, scalar(ty), scope) || scalar_extension(ty, None, scope)
                }
                Term::Forall(binder, body)
                | Term::Exists(binder, body)
                | Term::Lambda(binder, body) => {
                    let mut inner = scope.clone();
                    bind(&mut inner, binder);
                    scalar_extension(&binder.ty, None, scope)
                        || scalar_extension(body, None, &inner)
                }
                Term::Let(binder, value, body) => {
                    let mut inner = scope.clone();
                    bind(&mut inner, binder);
                    scalar_extension(&binder.ty, None, scope)
                        || scalar_extension(value, scalar(&binder.ty), scope)
                        || scalar_extension(body, expected, &inner)
                }
                Term::Call(head, args) => {
                    scalar_extension(head, None, scope)
                        || args.iter().any(|a| scalar_extension(a, None, scope))
                }
                Term::Pair(a, b) => {
                    scalar_extension(a, None, scope) || scalar_extension(b, None, scope)
                }
                _ => false,
            }
        }
        if !self.imports.is_empty()
            || self
                .specifications
                .values()
                .any(|(declaration, _)| match declaration {
                    Declaration::Inductive { .. } => true,
                    Declaration::Definition {
                        params,
                        result,
                        body,
                        ..
                    } => !params.is_empty() || dependent_term(result) || dependent_term(body),
                    Declaration::Theorem {
                        params,
                        proposition,
                        ..
                    } => {
                        params.iter().any(|b| dependent_term(&b.ty)) || dependent_term(proposition)
                    }
                    Declaration::Proof { .. } => false,
                })
        {
            return true;
        }
        let globals: SortHints = self
            .specifications
            .values()
            .filter_map(|(decl, _)| match decl {
                Declaration::Definition {
                    name,
                    params,
                    result,
                    ..
                } if params.is_empty() => scalar(result).map(|sort| (name.clone(), sort)),
                _ => None,
            })
            .collect();
        self.specifications.iter().any(|(name, (decl, _))| {
            let (params, body, expected) = match decl {
                Declaration::Definition { params, result, body, .. } => (params, body, scalar(result)),
                Declaration::Theorem { params, proposition, .. } => (params, proposition, None),
                _ => return false,
            };
            let mut scope = globals.clone();
            for binder in params {
                if scalar_extension(&binder.ty, None, &scope) {
                    return true;
                }
                bind(&mut scope, binder);
            }
            scalar_extension(body, expected, &scope)
                || self.proofs.get(name).is_some_and(|(declaration, _)| {
                    matches!(declaration, Declaration::Proof { term, .. } if dependent_proof(term, &scope))
                })
        }) || self.proofs.iter().any(|(name, (declaration, _))| {
            !self.specifications.contains_key(name)
                && matches!(declaration, Declaration::Proof { term, .. } if dependent_proof(term, &globals))
        })
    }

    pub(super) fn native_selected_evidence(
        &self,
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        package: &str,
    ) -> Result<SelectedNativeEvidence, ProofFailure> {
        if !self.imports.is_empty() || self.entry_dependent_model.is_some() {
            let declarations = verify_proof::nominal_declarations(project, checked);
            let callees = verify_proof::checked_callees(project, checked, modules, signatures);
            let mut session = verify_proof::ModelSession::new(modules, &declarations)
                .with_callees(callees)
                .with_project_owners(project, package);
            let prepared =
                self.prepare_imports(project, checked, modules, signatures, &mut session)?;
            let roots: Vec<_> = prepared
                .imports
                .values()
                .filter_map(|import| match import {
                    CheckedImport::Function(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let source_digest = session.project_model_digest(&roots)?;
            let mut budget =
                mesh_verify_core::dependent::Budget::new(mesh_verify_core::dependent::Limits {
                    steps: 2_000_000,
                    ..Default::default()
                })
                .map_err(|error| format!("dependent model budget: {error:?}"))?;
            let model = verify_proof::dependent_model::translate(&session, &mut budget).map_err(
                |error| ProofFailure {
                    code: error.code,
                    reason: error.reason,
                    location: error
                        .location
                        .and_then(|span| project_expression_location(project, span)),
                },
            )?;
            if let Some(entry) = &self.entry_dependent_model {
                return entry
                    .compose(
                        self,
                        project,
                        checked,
                        &session,
                        &prepared,
                        model,
                        source_digest,
                        package,
                    )
                    .map_err(|failure| self.with_logic_location(failure));
            }
            dependent::evidence_with_imports(self, &prepared, model)
                .map(|evidence| SelectedNativeEvidence::Dependent(evidence, Some(source_digest)))
                .map_err(|failure| self.with_logic_location(failure))
        } else if self.requires_dependent_native() {
            dependent::evidence(self)
                .map(|evidence| SelectedNativeEvidence::Dependent(evidence, None))
                .map_err(|failure| self.with_logic_location(failure))
        } else {
            self.native_evidence()
                .map(SelectedNativeEvidence::FirstOrder)
        }
    }

    pub(super) fn verify(
        &self,
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        settings: verify_proof::Settings<'_>,
    ) -> Result<(), ProofFailure> {
        if self.has_closed_string_owner() || self.has_closed_string_syntax() {
            let package = self
                .closed_string_owner
                .as_ref()
                .map(CheckedStandaloneLogicSource::package)
                .unwrap_or("");
            self.validate_closed_string_owner(package, None)
                .map_err(|reason| ProofFailure {
                    code: Code::LawBindingUnresolved,
                    reason,
                    location: None,
                })?;
        }
        let native = Self::native_model(
            project,
            checked,
            modules,
            signatures,
            self.imports
                .iter()
                .filter(|(name, _)| !self.is_entry_import(name)),
        )?;
        let mut compiled = native.symbols;
        let mut source = verify_proof::PRELUDE.to_owned();
        if let Some(entry) = &self.entry_model {
            let mut known = BTreeMap::new();
            for (owner, family) in &entry.families {
                known.insert(&family.name, (owner, family));
                source.push_str(&family.source);
            }
            for (owner, family) in &native.families {
                match known.get(&family.name) {
                    Some(previous) if *previous == (owner, family) => {}
                    Some(_) => {
                        return Err(format!(
                            "Conflicting shared proof type `{}` in the application and tests",
                            family.name
                        )
                        .into())
                    }
                    None => source.push_str(&family.source),
                }
            }
            writeln!(
                source,
                "namespace {ENTRY_NAMESPACE}\n{}\nend {ENTRY_NAMESPACE}",
                entry.source
            )
            .unwrap();
            compiled.names.extend(entry.symbols.names.clone());
            compiled
                .constructors
                .extend(entry.symbols.constructors.clone());
        } else {
            for (_, family) in &native.families {
                source.push_str(&family.source);
            }
        }
        let declarations = self
            .ordered_declarations()
            .map_err(|reason| self.with_logic_location(reason.into()))?;
        let rendered = render::render(&declarations, &compiled)
            .map_err(|reason| self.with_logic_location(reason.into()))?;
        source.push_str(&native.source);
        source.push_str(&rendered.source);
        verify_proof::check_artifact(source, &rendered.theorem_symbols, settings)
            .map_err(Into::into)
    }

    /// The shared binder reports declaration-relative parser spans. Multiple
    /// logic files/inline blocks can have identical spans; only restore an
    /// exact original location when the association is unique.
    fn with_logic_location(&self, mut failure: ProofFailure) -> ProofFailure {
        if failure.location.is_none() {
            let mut matches = self
                .specifications
                .values()
                .chain(self.proofs.values())
                .filter_map(|(declaration, location)| {
                    let (_, span) = name_and_span(declaration);
                    (failure.reason.starts_with(&format!("{location}:"))
                        || failure
                            .reason
                            .starts_with(&format!("source bytes {}..{}:", span.start, span.end)))
                    .then_some(location)
                });
            if let (Some(location), None) = (matches.next(), matches.next()) {
                failure.location = Some(location.clone());
            }
        }
        failure
    }

    fn is_entry_import(&self, name: &str) -> bool {
        self.entry_model
            .as_ref()
            .is_some_and(|model| model.symbols.names.contains_key(name))
            || self
                .entry_dependent_model
                .as_ref()
                .is_some_and(|model| model.contains_import(name))
    }

    fn native_model<'a>(
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        imports: impl Iterator<Item = (&'a String, &'a Import)>,
    ) -> Result<NativeModel, ProofFailure> {
        let declarations = verify_proof::nominal_declarations(project, checked);
        let callees = verify_proof::checked_callees(project, checked, modules, signatures);
        let mut model =
            verify_proof::ModelSession::new(modules, &declarations).with_callees(callees);
        let prepared = Self::prepare_import_subset(
            project, checked, modules, signatures, &mut model, imports,
        )?;
        let source = [
            prepared.aliases.as_str(),
            model.helper_definitions(),
            &prepared.templates,
        ]
        .concat();
        let owners: std::collections::HashMap<_, _> = project
            .graph
            .modules
            .iter()
            .zip(&checked.typeck)
            .map(|(module, result)| (std::ptr::from_ref(&result.type_registry), &module.name))
            .collect();
        let declared: BTreeMap<_, _> = declarations
            .iter()
            .map(|decl| {
                (
                    decl.name.as_str(),
                    owners[&std::ptr::from_ref(decl.registry)],
                )
            })
            .collect();
        let families = model
            .into_families()
            .into_iter()
            .map(|family| (declared[family.name.as_str()].clone(), family))
            .collect();
        Ok(NativeModel {
            families,
            source,
            symbols: prepared.compiled,
        })
    }

    /// Prepare the imports in source-alias order, checking executable bodies,
    /// native layouts and generic specialization correspondence before either
    /// backend can consume their identities. Use the result only on success;
    /// the session can retain earlier dependencies after an admission error.
    pub(super) fn prepare_imports(
        &self,
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        model: &mut verify_proof::ModelSession<'_>,
    ) -> Result<PreparedImports, ProofFailure> {
        Self::prepare_import_subset(
            project,
            checked,
            modules,
            signatures,
            model,
            self.imports
                .iter()
                .filter(|(name, _)| !self.is_entry_import(name)),
        )
    }

    fn prepare_import_subset<'a>(
        project: &ProjectData,
        checked: &CheckedProject,
        modules: &[MirModule],
        signatures: &[Vec<LoweredSignature>],
        model: &mut verify_proof::ModelSession<'_>,
        selected: impl Iterator<Item = (&'a String, &'a Import)>,
    ) -> Result<PreparedImports, ProofFailure> {
        let mut compiled = render::NativeImports::default();
        let mut aliases = String::new();
        let mut templates = String::new();
        let mut imports = BTreeMap::new();
        let mut constructors = BTreeMap::new();
        for (name, import) in selected {
            let registry = &checked.typeck[import.module_id.0 as usize].type_registry;
            let at_import = |error: verify_solver::EncodingError| ProofFailure {
                code: error.code,
                reason: format!("{}: {}", import.location, error.reason),
                location: error
                    .location
                    .and_then(|span| project_expression_location(project, span))
                    .or_else(|| Some(import.location.clone())),
            };
            match &import.binding {
                ImportBinding::Function { signature, .. } => {
                    let idx = project
                        .compilation_order
                        .iter()
                        .position(|id| *id == import.module_id)
                        .ok_or_else(|| {
                            format!("{}: No lowered module `{}`", import.location, import.module)
                        })?;
                    let entries = signatures[idx]
                        .iter()
                        .filter(|entry| {
                            entry.source_name == import.source_name && &entry.signature == signature
                        })
                        .collect::<Vec<_>>();
                    let [entry] = entries.as_slice() else {
                        return Err(format!(
                            "{}: Expected one checked body for `{}.{}` at {signature}, found {}",
                            import.location,
                            import.module,
                            import.source_name,
                            entries.len()
                        )
                        .into());
                    };
                    let function = lowered_function(&modules[idx], &entry.symbol)?;
                    verify_proof::require_unambiguous_definition(modules, function)
                        .map_err(at_import)?;
                    let id = model.import_definition(&entry.symbol).map_err(at_import)?;
                    let emitted = model.definitions()[id.0].display_name.clone();
                    compiled.names.insert(name.clone(), emitted);
                    imports.insert(name.clone(), CheckedImport::Function(id));
                }
                ImportBinding::Nominal { ty, .. } => {
                    let alias = format!("mesh_imported_type_{}", compiled.names.len());
                    let ty_expression = model.source_type(ty, registry).map_err(at_import)?;
                    writeln!(aliases, "abbrev {alias} := {ty_expression}").unwrap();
                    let (model_type, variants) = model
                        .checked_nominal_constructors(ty, registry)
                        .map_err(at_import)?;
                    for (variant, reference, fields) in variants {
                        let emitted = reference.lean();
                        let term =
                            format!("mesh_imported_constructor_{}", compiled.constructors.len());
                        write!(aliases, "abbrev {term}").unwrap();
                        for (index, field) in fields.iter().enumerate() {
                            write!(aliases, " (field{index} : {field})").unwrap();
                        }
                        write!(aliases, " : {alias} := {emitted}").unwrap();
                        for index in 0..fields.len() {
                            write!(aliases, " field{index}").unwrap();
                        }
                        aliases.push('\n');
                        let key = (name.clone(), variant);
                        constructors.insert(key.clone(), reference);
                        compiled.constructors.insert(
                            key,
                            render::NativeConstructor {
                                symbol: emitted,
                                term_alias: Some(term),
                            },
                        );
                    }
                    compiled.names.insert(name.clone(), alias);
                    imports.insert(name.clone(), CheckedImport::Nominal(model_type));
                }
                ImportBinding::NominalFamily { .. } => {
                    let (family, head, variants) = model
                        .checked_nominal_family(&import.source_name, registry)
                        .map_err(at_import)?;
                    compiled.names.insert(name.clone(), family);
                    imports.insert(
                        name.clone(),
                        CheckedImport::NominalFamily {
                            name: head.name,
                            origin: head.indexed_origin.as_deref().cloned(),
                        },
                    );
                    for (variant, reference) in variants {
                        let symbol = reference.lean();
                        let key = (name.clone(), variant);
                        constructors.insert(key.clone(), reference);
                        compiled.constructors.insert(
                            key,
                            render::NativeConstructor {
                                symbol,
                                term_alias: None,
                            },
                        );
                    }
                }
                ImportBinding::Parametric {
                    signature,
                    parameters,
                } => {
                    let idx = project
                        .compilation_order
                        .iter()
                        .position(|id| *id == import.module_id)
                        .ok_or_else(|| {
                            format!("{}: No lowered module `{}`", import.location, import.module)
                        })?;
                    let (template, entries) = lower_template(project, checked, import, signature)?;
                    let mut roots = entries.iter().filter(|entry| &entry.signature == signature);
                    let (Some(entry), None) = (roots.next(), roots.next()) else {
                        return Err(format!(
                            "{}: Expected one checked template for `{}.{}`",
                            import.location, import.module, import.source_name
                        )
                        .into());
                    };
                    let function = lowered_function(&template, &entry.symbol)?;
                    let mut rigid = Vec::new();
                    for candidate in &entries {
                        let definition = lowered_function(&template, &candidate.symbol)?;
                        verify_proof::require_unambiguous_definition(
                            std::slice::from_ref(&template),
                            definition,
                        )
                        .map_err(at_import)?;
                        rigid.push((definition, candidate));
                    }
                    verify_proof::require_unshadowed_runtime(modules).map_err(at_import)?;
                    let mut native = Vec::new();
                    let indexed = parameters
                        .iter()
                        .any(|name| name.starts_with("\0mesh_index_"));
                    for actual in signatures[idx].iter().filter(|actual| {
                        actual.source_name == import.source_name
                            && !crate::has_runtime_type_variables(&actual.signature)
                    }) {
                        let concrete = lowered_function(&modules[idx], &actual.symbol)?;
                        verify_proof::require_unambiguous_definition(modules, concrete)
                            .map_err(at_import)?;
                        if indexed {
                            model
                                .validate_indexed_native_layouts(actual, registry)
                                .map_err(at_import)?;
                        } else {
                            model.import(&actual.symbol).map_err(at_import)?;
                        }
                        native.push((concrete, actual));
                    }
                    let aliases = crate::verify_parametric::check_specializations(
                        (function, entry),
                        &rigid,
                        &native,
                        parameters,
                        registry,
                    )
                    .map_err(|reason| {
                        format!(
                        "{}: Specializations of `{}.{}` differ from its generic template: {reason}",
                        import.location, import.module, import.source_name
                    )
                    })?;
                    let symbol = format!("mesh_generic_{}", compiled.names.len());
                    let (id, rendered) = model
                        .checked_parametric_definition_with_recursive_aliases(
                            function, entry, registry, parameters, &symbol, &aliases,
                        )
                        .map_err(at_import)?;
                    model.bind_parametric_owner(id, import.module_id, &rigid, &native);
                    templates.push_str(&rendered);
                    compiled.names.insert(name.clone(), symbol);
                    imports.insert(name.clone(), CheckedImport::Function(id));
                }
            }
        }
        Ok(PreparedImports {
            compiled,
            aliases,
            templates,
            imports,
            constructors,
        })
    }

    fn request_specializations(&self, lowering: &mut crate::VerificationLowering) {
        for (name, import) in &self.imports {
            if self.is_entry_import(name) {
                continue;
            }
            if let ImportBinding::Function {
                signature,
                request_specialization: true,
            } = &import.binding
            {
                crate::push_usage_type(&mut lowering.requested, &import.source_name, signature);
            }
        }
    }

    fn dependency_scope(&self) -> DependencyScope<'_> {
        let globals = self
            .specifications
            .keys()
            .chain(self.imports.keys())
            .map(String::as_str)
            .collect();
        let mut constructors: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (name, (declaration, _)) in &self.specifications {
            if let Declaration::Inductive {
                constructors: variants,
                ..
            } = declaration
            {
                for variant in variants {
                    constructors.entry(&variant.name).or_default().insert(name);
                }
            }
        }
        for (name, import) in &self.imports {
            if let ImportBinding::Nominal {
                constructors: variants,
                ..
            }
            | ImportBinding::NominalFamily {
                constructors: variants,
            } = &import.binding
            {
                for variant in variants {
                    constructors.entry(variant).or_default().insert(name);
                }
            }
        }
        DependencyScope {
            globals,
            constructors,
        }
    }

    fn requirement_digest(&self, name: &str, scope: &DependencyScope<'_>) -> String {
        if let Some((
            Declaration::Theorem {
                proposition: Term::ClosedStringEqual(eq),
                ..
            },
            _,
        )) = self.specifications.get(name)
        {
            let (left, right) = eq.operands();
            return closed_string_requirement_digest(
                name,
                left.decoded().as_bytes(),
                right.decoded().as_bytes(),
            );
        }
        // A statement includes every specification definition and concrete
        // import it depends on. Proof bodies and source locations are excluded.
        let mut dependencies = BTreeSet::new();
        let mut pending = vec![name.to_owned()];
        while let Some(name) = pending.pop() {
            if dependencies.insert(name.clone()) {
                if let Some((declaration, _)) = self.specifications.get(&name) {
                    pending.extend(references(declaration, scope, &[]));
                }
            }
        }
        let mut hash = Sha256::new();
        hash.update(b"mesh-logic-specification-v1\0");
        for name in dependencies {
            if let Some((declaration, _)) = self.specifications.get(&name) {
                hash.update(specification_text(declaration));
                hash.update([0]);
            }
            if let Some(import) = self.imports.get(&name) {
                hash.update(format!(
                    "import {}.{} {}",
                    import.module, import.source_name, import.requirements
                ));
                hash.update([0]);
            }
        }
        format!("{:x}", hash.finalize())
    }

    fn ordered_declarations(&self) -> Result<Vec<Declaration>, String> {
        let scope = self.dependency_scope();
        let dependencies: BTreeMap<_, _> = self
            .specifications
            .iter()
            .map(|(name, (declaration, _))| {
                let mut needs = references(declaration, &scope, &[]);
                if let (Some((proof, _)), Declaration::Theorem { params, .. }) =
                    (self.proofs.get(name), declaration)
                {
                    needs.extend(references(proof, &scope, params));
                }
                needs.retain(|needed| self.specifications.contains_key(needed));
                // Recursive definition bodies are checked for totality by Lean.
                if matches!(
                    declaration,
                    Declaration::Definition { .. } | Declaration::Inductive { .. }
                ) {
                    needs.remove(name);
                }
                (name, needs)
            })
            .collect();
        let mut ordered = Vec::new();
        let mut done = BTreeSet::new();
        while done.len() < dependencies.len() {
            let Some((name, _)) = dependencies.iter().find(|(name, needs)| {
                !done.contains(name.as_str())
                    && needs.iter().all(|dependency| done.contains(dependency))
            }) else {
                let stuck = dependencies
                    .keys()
                    .find(|name| !done.contains(name.as_str()))
                    .unwrap();
                return Err(format!(
                    "{}: Cyclic logic dependency involving `{stuck}`",
                    self.specifications[*stuck].1
                ));
            };
            done.insert((*name).clone());
            ordered.push(self.specifications[*name].0.clone());
            if let Some((proof, _)) = self.proofs.get(*name) {
                ordered.push(proof.clone());
            }
        }
        Ok(ordered)
    }
}

fn bind_import(
    project: &ProjectData,
    checked: &CheckedProject,
    owner: Option<&Path>,
    import: &logic::LogicImport,
    location: Location,
    source: &SourceFile,
) -> Result<Import, Diagnostic> {
    let module_name = &import.module;
    let name = import.name.as_str();
    let reference = format!("{module_name}.{name}");
    let at = |code, reason: &str| {
        Diagnostic::in_file(code, source, format!("Logic import `{reference}` {reason}"))
            .at(location.span(), "")
    };
    let invalid = |reason| at(Code::LawBindingUnresolved, reason);
    let signature_mismatch = |reason| at(Code::LawSignatureMismatch, reason);
    let module_id = project
        .graph
        .resolve(module_name)
        .ok_or_else(|| invalid("has no module"))?;
    let idx = module_id.0 as usize;
    let module = project.graph.get(module_id);
    if module.dependency_root.as_deref() != owner {
        return Err(invalid("must belong to this package"));
    }
    let exports = checked.exports[idx]
        .as_ref()
        .ok_or_else(|| invalid("has no checked module"))?;
    if checked.typeck[idx].overloaded_fn_names.contains(name) {
        return Err(invalid("cannot select an overloaded function"));
    }
    let (binding, requirements) = if let Some(function) = exports.functions.get(name) {
        if function.ty.is_proof() || function.ty.is_callable_theorem() {
            return Err(invalid(
                "selects proof evidence without a native function body",
            ));
        }
        if !import.arguments.is_empty() {
            return Err(invalid("selects a function with nominal type arguments"));
        }
        let registry = &checked.typeck[idx].type_registry;
        let specialized = function.ty.has_type_vars();
        let signature = match &import.signature {
            Some((params, result)) => {
                let chosen = explicit_import_type(params, result, registry).ok_or_else(|| {
                    signature_mismatch("has an unsupported type in its signature")
                })?;
                if !signature_instance(&function.ty, &chosen, &mut BTreeMap::new()) {
                    return Err(signature_mismatch(
                        "has a signature that is not an instance of its checked declaration",
                    ));
                }
                chosen
            }
            None if specialized => {
                if exports.function_constraints.contains_key(name) {
                    return Err(signature_mismatch(
                        "needs an explicit concrete signature for its constrained type parameters",
                    ));
                }
                let (parameters, signature) = rigid_signature(&function.ty, &function.vars)
                    .ok_or_else(|| {
                        signature_mismatch(
                            "needs an explicit concrete signature for its type parameters",
                        )
                    })?;
                return Ok(Import {
                    original_signature: None,
                    syntax: import.clone(),
                    module: module.name.clone(),
                    module_id,
                    source_name: name.to_owned(),
                    binding: ImportBinding::Parametric {
                        signature,
                        parameters,
                    },
                    requirements: declaration_requirements(&function.ty, registry),
                    location,
                });
            }
            None => function.ty.clone(),
        };
        let requirements = declaration_requirements(&signature, registry);
        // A concrete signature alone cannot satisfy a trait constraint.
        // Constrained functions must already have a matching checked use.
        let request_specialization =
            specialized && !exports.function_constraints.contains_key(name);
        (
            ImportBinding::Function {
                signature,
                request_specialization,
            },
            requirements,
        )
    } else {
        if import.signature.is_some() {
            return Err(invalid("has no public function for the supplied signature"));
        }
        let (arity, constructors) = if let Some(sum) = exports.sum_type_defs.get(name) {
            (
                sum.generic_params.len(),
                sum.variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect(),
            )
        } else if let Some(record) = exports.struct_defs.get(name) {
            (record.generic_params.len(), vec!["mk".to_owned()])
        } else {
            return Err(invalid("has no public function or inductive type"));
        };
        if arity > 0 && import.arguments.is_empty() {
            let registry = &checked.typeck[idx].type_registry;
            return Ok(Import {
                original_signature: None,
                syntax: import.clone(),
                module: module.name.clone(),
                module_id,
                source_name: name.to_owned(),
                binding: ImportBinding::NominalFamily { constructors },
                requirements: declaration_requirements(
                    &nominal_type(name, Vec::new(), registry),
                    registry,
                ),
                location,
            });
        }
        if import.arguments.len() != arity {
            return Err(at(
                Code::LawSignatureMismatch,
                &format!("needs {arity} concrete type arguments"),
            ));
        }
        let registry = &checked.typeck[idx].type_registry;
        let args = nominal_arguments(name, &import.arguments, registry)
            .ok_or_else(|| invalid("has an unsupported type argument"))?;
        let ty = nominal_type(name, args, registry);
        let requirements = declaration_requirements(&ty, registry);
        (ImportBinding::Nominal { ty, constructors }, requirements)
    };
    Ok(Import {
        original_signature: None,
        syntax: import.clone(),
        module: module.name.clone(),
        module_id,
        source_name: name.to_owned(),
        binding,
        requirements,
        location,
    })
}

fn rigid_signature(signature: &Ty, vars: &[TyVar]) -> Option<(Vec<String>, Ty)> {
    fn nat_variables(ty: &Ty, found: &mut HashSet<TyVar>) {
        if let Ty::Nat(index) = ty {
            let mut inner = index;
            while let NatIndex::Succ(predecessor) = inner {
                inner = predecessor;
            }
            if let NatIndex::Variable(var) = inner {
                found.insert(*var);
            }
        }
        for part in ty.parts() {
            nat_variables(part, found);
        }
    }
    let mut indices = HashSet::new();
    nat_variables(signature, &mut indices);
    let parameters: Vec<_> = vars
        .iter()
        .enumerate()
        .map(|(index, var)| {
            let kind = if indices.contains(var) {
                "index"
            } else {
                "type"
            };
            format!("\0mesh_{kind}_{index}")
        })
        .collect();
    fn rigid(ty: &Ty, variables: &[TyVar], parameters: &[String]) -> Ty {
        let name = |var: &TyVar| {
            variables
                .iter()
                .position(|candidate| candidate == var)
                .map(|index| &parameters[index])
        };
        match ty {
            Ty::Var(var) => name(var)
                .map(|name| TyCon::new(name))
                .map(Ty::Con)
                .unwrap_or_else(|| ty.clone()),
            Ty::Nat(index) => Ty::Nat(index.map_leaf(|leaf| {
                match leaf {
                    NatIndex::Variable(var) => name(var)
                        .map(|name| NatIndex::Parameter(name.clone()))
                        .unwrap_or_else(|| leaf.clone()),
                    _ => leaf.clone(),
                }
            })),
            _ => ty.map_parts(|part| rigid(part, variables, parameters)),
        }
    }
    let signature = rigid(signature, vars, &parameters);
    (!parameters.is_empty() && !signature.has_type_vars()).then_some((parameters, signature))
}

fn lower_template(
    project: &ProjectData,
    checked: &CheckedProject,
    import: &Import,
    signature: &Ty,
) -> Result<(MirModule, Vec<LoweredSignature>), String> {
    let index = import.module_id.0 as usize;
    let parse = &project.module_parses[index];
    let other_modules: Vec<_> = project
        .module_parses
        .iter()
        .zip(&checked.typeck)
        .enumerate()
        .filter_map(|(other, pair)| (other != index).then_some(pair))
        .collect();
    let public_functions = checked.exports[index]
        .as_ref()
        .map(|exports| exports.functions.keys().cloned().collect())
        .unwrap_or_default();
    let sources = source_ids(project);
    let (module, entries) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
        parse,
        &checked.typeck[index],
        &import.module,
        &public_functions,
        &[(import.source_name.clone(), vec![signature.clone()])].into(),
        &other_modules,
        |source| sources.get(&std::ptr::from_ref(source)).copied(),
    )
    .map_err(|error| {
        format!(
            "{}: Could not lower the generic template: {}",
            import.location,
            crate::diagnostic_reason(&error)
        )
    })?;
    let entries = entries
        .into_iter()
        .filter(|entry| entry.source_name == import.source_name)
        .collect();
    Ok((module, entries))
}

fn nominal_type(name: &str, args: Vec<Ty>, registry: &TypeRegistry) -> Ty {
    let head = Ty::Con(
        registry
            .sum_type_defs
            .get(name)
            .map_or_else(|| TyCon::new(name), mesh_typeck::SumTypeDefInfo::head),
    );
    if args.is_empty() {
        head
    } else {
        Ty::App(Box::new(head), args)
    }
}

fn nominal_arity(registry: &TypeRegistry, name: &str) -> Option<usize> {
    registry
        .struct_defs
        .get(name)
        .map(|record| record.generic_params.len())
        .or_else(|| {
            registry
                .sum_type_defs
                .get(name)
                .map(|sum| sum.generic_params.len())
        })
}

fn nominal_arguments(name: &str, args: &[Term], registry: &TypeRegistry) -> Option<Vec<Ty>> {
    let indices = registry
        .sum_type_defs
        .get(name)
        .and_then(|sum| sum.indexed.as_ref());
    args.iter()
        .enumerate()
        .map(|(position, arg)| {
            if indices.is_some_and(|schema| schema.index_positions.contains(&position)) {
                nat_index(arg).map(Ty::Nat)
            } else {
                source_type(arg, registry)
            }
        })
        .collect()
}

fn nat_index(term: &Term) -> Option<NatIndex> {
    match term {
        Term::Nat(value) => Some(NatIndex::Literal(*value)),
        Term::Call(head, args) => {
            let (Term::Name(path), [arg]) = (head.as_ref(), args.as_slice()) else {
                return None;
            };
            if path.as_slice() != ["Nat", "succ"] && path.as_slice() != ["Succ"] {
                return None;
            }
            match nat_index(arg)? {
                NatIndex::Literal(value) if value < u64::MAX => Some(NatIndex::Literal(value + 1)),
                index => Some(NatIndex::Succ(Box::new(index))),
            }
        }
        _ => None,
    }
}

fn explicit_import_type(params: &[Term], result: &Term, registry: &TypeRegistry) -> Option<Ty> {
    Some(Ty::Fun(
        params
            .iter()
            .map(|term| source_type(term, registry))
            .collect::<Option<_>>()?,
        Box::new(source_type(result, registry)?),
    ))
}

impl Import {
    fn matches_entry_import(&self, candidate: &logic::LogicImport) -> bool {
        if self.module != candidate.module
            || self.source_name != candidate.name
            || self.syntax.arguments != candidate.arguments
        {
            return false;
        }
        if self.syntax.signature == candidate.signature {
            return true;
        }
        let (Some((registry, monomorphic)), ImportBinding::Function { signature, .. }) =
            (&self.original_signature, &self.binding)
        else {
            return false;
        };
        match &candidate.signature {
            None => *monomorphic,
            Some((params, result)) => {
                explicit_import_type(params, result, registry).as_ref() == Some(signature)
            }
        }
    }
}

fn source_type(term: &Term, registry: &TypeRegistry) -> Option<Ty> {
    match term {
        Term::Name(parts) => {
            let [name] = parts.as_slice() else {
                return None;
            };
            match name.as_str() {
                "Int" | "Bool" => Some(Ty::Con(TyCon::new(name))),
                "Unit" => Some(Ty::Tuple(Vec::new())),
                _ if nominal_arity(registry, name) == Some(0) => {
                    Some(nominal_type(name, Vec::new(), registry))
                }
                _ => None,
            }
        }
        Term::Call(head, items) => {
            let Term::Name(parts) = head.as_ref() else {
                return None;
            };
            let [name] = parts.as_slice() else {
                return None;
            };
            let arity = match name.as_str() {
                "List" => 1,
                "Tuple" if items.len() >= 2 => items.len(),
                _ => nominal_arity(registry, name)?,
            };
            if items.len() != arity {
                return None;
            }
            let arguments = nominal_arguments(name, items, registry)?;
            Some(if name == "Tuple" {
                Ty::Tuple(arguments)
            } else {
                nominal_type(name, arguments, registry)
            })
        }
        _ => None,
    }
}

fn signature_instance(signature: &Ty, chosen: &Ty, bindings: &mut BTreeMap<u32, Ty>) -> bool {
    match (signature, chosen) {
        (Ty::Var(TyVar(id)), _) => {
            return bindings.entry(*id).or_insert_with(|| chosen.clone()) == chosen
        }
        (Ty::Nat(NatIndex::Variable(TyVar(id))), Ty::Nat(_)) => {
            return bindings.entry(*id).or_insert_with(|| chosen.clone()) == chosen;
        }
        (Ty::Nat(NatIndex::Succ(inner)), Ty::Nat(index)) => {
            return index.predecessor().is_some_and(|predecessor| {
                signature_instance(
                    &Ty::Nat(inner.as_ref().clone()),
                    &Ty::Nat(predecessor),
                    bindings,
                )
            });
        }
        (Ty::Fun(params, _), Ty::Fun(other, _)) | (Ty::App(_, params), Ty::App(_, other))
            if params.len() == other.len() => {}
        (Ty::Tuple(fields), Ty::Tuple(other)) if fields.len() == other.len() => {}
        _ => return signature == chosen,
    }
    signature
        .parts()
        .zip(chosen.parts())
        .all(|(needed, supplied)| signature_instance(needed, supplied, bindings))
}

fn declaration_requirements(ty: &Ty, registry: &TypeRegistry) -> String {
    let mut definitions = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        pending.extend(ty.parts());
        let Ty::Con(con) = ty else { continue };
        if !visited.insert(&con.name) {
            continue;
        }
        if let Some(record) = registry.struct_defs.get(&con.name) {
            definitions.insert(
                &con.name,
                format!("{:?} {:?}", record.generic_params, record.fields),
            );
            pending.extend(record.fields.iter().map(|(_, field)| field));
        }
        if let Some(sum) = registry.sum_type_defs.get(&con.name) {
            definitions.insert(
                &con.name,
                format!("{:?} {:?}", sum.generic_params, sum.variants),
            );
            pending.extend(
                sum.variants
                    .iter()
                    .flat_map(|variant| &variant.fields)
                    .map(|field| match field {
                        VariantFieldInfo::Named(_, ty) | VariantFieldInfo::Positional(ty) => ty,
                    }),
            );
        }
    }
    let mut result = ty.to_string();
    for (name, definition) in definitions {
        writeln!(result, "\n{name} {definition}").unwrap();
    }
    result
}

fn name_and_span(declaration: &Declaration) -> (&str, Span) {
    match declaration {
        Declaration::Inductive { name, span, .. }
        | Declaration::Definition { name, span, .. }
        | Declaration::Theorem { name, span, .. }
        | Declaration::Proof { name, span, .. } => (name, *span),
    }
}

fn specification_text(declaration: &Declaration) -> String {
    match declaration {
        Declaration::Inductive {
            name,
            params,
            kind,
            constructors,
            ..
        } => {
            format!("type {name} {params:?} {kind:?} {constructors:?}")
        }
        Declaration::Definition {
            name,
            params,
            result,
            body,
            ..
        } => {
            format!("definition {name} {params:?} {result:?} {body:?}")
        }
        Declaration::Theorem {
            name,
            params,
            proposition,
            public,
            ..
        } => {
            let visibility = if *public { "pub " } else { "" };
            format!("{visibility}theorem {name} {params:?} {proposition:?}")
        }
        Declaration::Proof { .. } => unreachable!("proofs are not specifications"),
    }
}

fn references<'a>(
    declaration: &'a Declaration,
    scope: &DependencyScope<'a>,
    proof_params: &'a [Binder],
) -> BTreeSet<String> {
    let mut refs = References {
        scope,
        names: BTreeSet::new(),
        bindings: proof_params
            .iter()
            .map(|param| param.name.as_str())
            .collect(),
    };
    match declaration {
        Declaration::Inductive {
            params,
            kind,
            constructors,
            ..
        } => {
            refs.binders(params);
            if let Some(kind) = kind {
                refs.term(kind);
            }
            let saved = refs.bindings.len();
            for constructor in constructors {
                refs.binders(&constructor.fields);
                if let Some(result) = &constructor.result {
                    refs.term(result);
                }
                refs.bindings.truncate(saved);
            }
        }
        Declaration::Definition {
            params,
            result,
            body,
            ..
        } => {
            refs.binders(params);
            refs.term(result);
            refs.term(body);
        }
        Declaration::Theorem {
            params,
            proposition,
            ..
        } => {
            refs.binders(params);
            refs.term(proposition);
        }
        Declaration::Proof { term, .. } => refs.proof(term),
    }
    refs.names
}

struct DependencyScope<'a> {
    globals: BTreeSet<&'a str>,
    constructors: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

struct References<'a, 'scope> {
    scope: &'scope DependencyScope<'a>,
    names: BTreeSet<String>,
    bindings: Vec<&'a str>,
}

impl<'a> References<'a, '_> {
    fn name(&mut self, name: &[String]) {
        if let [name] = name {
            if self.bindings.contains(&name.as_str()) {
                return;
            }
            if self.scope.globals.contains(name.as_str()) {
                self.names.insert(name.clone());
                return;
            }
        }
        if let [owner, _, _, ..] = name {
            if self.scope.globals.contains(owner.as_str())
                && render::builtin_constructor(&name.join(".")).is_none()
            {
                self.names.insert(owner.clone());
            }
            return;
        }
        self.constructor(name);
    }

    fn constructor(&mut self, name: &[String]) {
        match name {
            [name] => {
                if let Some(owners) = self.scope.constructors.get(name.as_str()) {
                    self.names
                        .extend(owners.iter().map(|owner| (*owner).to_owned()));
                }
            }
            [owner, _] if self.scope.globals.contains(owner.as_str()) => {
                self.names.insert(owner.clone());
            }
            _ => {}
        }
    }

    fn binders(&mut self, binders: &'a [Binder]) {
        for binder in binders {
            self.term(&binder.ty);
            self.bindings.push(&binder.name);
        }
    }

    fn branches<T>(&mut self, arms: &'a [Arm<T>], body: impl Fn(&mut Self, &'a T)) {
        let saved = self.bindings.len();
        for arm in arms {
            if let Pattern::Constructor(name, bindings) = &arm.pattern {
                self.constructor(name);
                self.bindings.extend(bindings.iter().map(String::as_str));
            }
            body(self, &arm.body);
            self.bindings.truncate(saved);
        }
    }

    fn term(&mut self, term: &'a Term) {
        match term {
            Term::Name(name) => self.name(name),
            Term::Nat(_) | Term::Bool(_) | Term::ClosedStringEqual(_) | Term::StringLiteral(_) => {}
            Term::Call(function, args) => {
                self.term(function);
                for arg in args {
                    self.term(arg);
                }
            }
            Term::Binary(_, left, right)
            | Term::Annotate(left, right)
            | Term::Pair(left, right) => {
                self.term(left);
                self.term(right);
            }
            Term::Forall(binder, body)
            | Term::Exists(binder, body)
            | Term::Lambda(binder, body) => {
                self.term(&binder.ty);
                self.bindings.push(&binder.name);
                self.term(body);
                self.bindings.pop();
            }
            Term::Let(binder, value, body) => {
                self.term(&binder.ty);
                self.term(value);
                self.bindings.push(&binder.name);
                self.term(body);
                self.bindings.pop();
            }
            Term::If(condition, yes, no) => {
                self.term(condition);
                self.term(yes);
                self.term(no);
            }
            Term::Match(value, arms) => {
                self.term(value);
                self.branches(arms, Self::term);
            }
        }
    }

    fn proof(&mut self, proof: &'a Proof) {
        match proof {
            Proof::Refl | Proof::Goal => {}
            Proof::Exact(term) => self.term(term),
            Proof::Intro(binding, body) => {
                self.bindings.push(binding);
                self.proof(body);
                self.bindings.pop();
            }
            Proof::Split(left, right) => {
                self.proof(left);
                self.proof(right);
            }
            Proof::Witness(term, body) | Proof::Rewrite(term, body) | Proof::Change(term, body) => {
                self.term(term);
                self.proof(body);
            }
            Proof::Branch(condition, yes_name, yes, no_name, no) => {
                self.term(condition);
                for (name, branch) in [(yes_name, yes), (no_name, no)] {
                    self.bindings.push(name);
                    self.proof(branch);
                    self.bindings.pop();
                }
            }
            Proof::Unfold(name, body) => {
                self.name(name);
                self.proof(body);
            }
            Proof::Cases(subject, arms) | Proof::Induction(subject, arms) => {
                let enclosing = self.bindings.clone();
                self.bindings.retain(|name| *name != subject);
                self.branches(arms, Self::proof);
                self.bindings = enclosing;
            }
            Proof::Left(body) | Proof::Right(body) => self.proof(body),
        }
    }
}
