//! Lean reference adapter for the name-bound Mesh logic plan.

use mesh_parser::logic::{Binary, Declaration};
use std::collections::BTreeMap;
use std::fmt::{Display, Write};

#[path = "verify_logic_model.rs"]
pub(super) mod model;
pub(super) use model::builtin_constructor;
use model::*;
#[path = "verify_logic_string_render.rs"]
mod string_render;

#[path = "verify_logic_closed_string.rs"]
mod closed_string;
use super::super::inventory;
#[path = "verify_logic_project_string.rs"]
pub(super) mod project_string;

const SIGNED_INT_ORDER: &str = "
local instance (priority := high) : LT (BitVec 64) where
  lt left right := _root_.BitVec.slt left right = true
local instance (priority := high) : LE (BitVec 64) where
  le left right := _root_.BitVec.sle left right = true
local instance (left right : BitVec 64) : Decidable (left < right) :=
  inferInstanceAs (Decidable (_root_.BitVec.slt left right = true))
local instance (left right : BitVec 64) : Decidable (left ≤ right) :=
  inferInstanceAs (Decidable (_root_.BitVec.sle left right = true))

";

pub(super) struct Rendered {
    pub source: String,
    pub theorem_symbols: Vec<String>,
}

#[derive(Default)]
pub(super) struct NativeImports {
    pub(super) names: BTreeMap<String, String>,
    pub(super) constructors: BTreeMap<(String, String), NativeConstructor>,
}

#[derive(Clone)]
pub(super) struct NativeConstructor {
    pub(super) symbol: String,
    pub(super) term_alias: Option<String>,
}

impl NativeImports {
    fn binding_imports(&self) -> Result<ImportBindings, String> {
        let mut bindings = ImportBindings::default();
        let mut alias_ids = BTreeMap::new();
        let mut families = BTreeMap::new();
        for (name, symbol) in &self.names {
            let symbol = unroot(symbol);
            if !symbol.split('.').all(is_lean_identifier) {
                return Err(format!("invalid checked symbol for import `{name}`"));
            }
            alias_ids.insert(name.as_str(), ImportId(bindings.names.len()));
            // The current importer supplies a checked emitted symbol. Retain
            // that exact key (rather than just the user-facing name) until the
            // importer supplies a backend-independent declaration identity.
            bindings.names.push(BoundImport {
                alias: name.clone(),
                checked_key: symbol.to_owned(),
            });
        }
        for ((owner, variant), imported) in &self.constructors {
            let symbol = unroot(&imported.symbol);
            if !self.names.contains_key(owner) || !symbol.split('.').all(is_lean_identifier) {
                return Err(format!("invalid checked constructor `{owner}.{variant}`"));
            }
            let (family, _) = symbol.rsplit_once('.').ok_or_else(|| {
                format!("missing checked family for constructor `{owner}.{variant}`")
            })?;
            if let Some(term) = &imported.term_alias {
                if !unroot(term).split('.').all(is_lean_identifier) {
                    return Err(format!(
                        "invalid checked constructor term `{owner}.{variant}`"
                    ));
                }
            }
            let family = match family {
                "List" => Family::Builtin("List"),
                "Nat" => Family::Builtin("Nat"),
                "Bool" => Family::Builtin("Bool"),
                "And" => Family::Builtin("And"),
                "Or" => Family::Builtin("Or"),
                "Exists" => Family::Builtin("Exists"),
                "Eq" => Family::Builtin("Eq"),
                "True" => Family::Builtin("True"),
                "Unit" => Family::Builtin("Unit"),
                "Prod" => Family::Builtin("Prod"),
                "Sigma" => Family::Builtin("Sigma"),
                "Subtype" => Family::Builtin("Subtype"),
                "List.Pairwise" => Family::Builtin("List.Pairwise"),
                "List.Perm" => Family::Builtin("List.Perm"),
                family => {
                    let next = families.len();
                    Family::Import(*families.entry(family).or_insert(next))
                }
            };
            bindings.constructors.insert(
                (alias_ids[owner.as_str()], variant.clone()),
                ImportedConstructor {
                    family,
                    checked_key: symbol.to_owned(),
                    term_key: imported
                        .term_alias
                        .as_deref()
                        .map(unroot)
                        .map(str::to_owned),
                },
            );
        }
        Ok(bindings)
    }
}

pub(super) fn render(
    declarations: &[Declaration],
    compiled: &NativeImports,
) -> Result<Rendered, String> {
    let plan = binding_plan(declarations, compiled)?;
    Renderer::render(&plan)
}

/// Bind the ordered parser declarations against the checked import table.
/// This does not establish that the declarations or proofs are well typed.
pub(super) fn binding_plan(
    declarations: &[Declaration],
    compiled: &NativeImports,
) -> Result<BindingPlan, String> {
    model::bind(
        declarations,
        &compiled.names.keys().map(String::as_str).collect(),
        || compiled.binding_imports(),
    )
}

fn unroot(symbol: &str) -> &str {
    symbol.strip_prefix("_root_.").unwrap_or(symbol)
}

fn is_lean_identifier(part: &str) -> bool {
    let mut bytes = part.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'\''))
        && part != "_"
}

fn local_symbol(id: LocalId) -> String {
    format!("_mesh_logic_local_{}", id.ordinal)
}

struct Renderer<'a> {
    source: String,
    imports: &'a ImportBindings,
    uses_ordering: bool,
}

impl<'a> Renderer<'a> {
    fn render(plan: &'a BindingPlan) -> Result<Rendered, String> {
        if plan.symbolic_strings {
            return Err("symbolic String reference rendering remains held".into());
        }
        let mut renderer = Self {
            source: String::new(),
            imports: &plan.imports,
            uses_ordering: false,
        };
        let mut theorem_symbols = Vec::new();
        for declaration in &plan.declarations {
            let symbol = declaration_symbol(declaration.id);
            let binders = renderer.binders(&declaration.params);
            match &declaration.kind {
                BoundDeclarationKind::Inductive { kind, constructors } => {
                    let mut target = symbol.clone();
                    for binder in &declaration.params {
                        write!(target, " {}", local_symbol(binder.id)).unwrap();
                    }
                    let kind = kind
                        .as_ref()
                        .map(|kind| renderer.term(kind))
                        .unwrap_or_else(|| "Type".into());
                    renderer.line(
                        0,
                        format_args!("inductive {symbol}{binders} : {kind} where"),
                    );
                    for (ordinal, constructor) in constructors.iter().enumerate() {
                        let fields = renderer.binders(&constructor.fields);
                        let result = constructor
                            .result
                            .as_ref()
                            .map(|term| renderer.term(term))
                            .unwrap_or_else(|| target.clone());
                        let tag = format!("mesh_logic_ctor_{}_{ordinal}", declaration.id.0);
                        renderer.line(2, format_args!("| {tag}{fields} : {result}"));
                    }
                }
                BoundDeclarationKind::Definition { result, body } => {
                    let result = renderer.term(result);
                    let body = renderer.term(body);
                    renderer.line(0, format_args!("def {symbol}{binders} : {result} :="));
                    renderer.line(2, body);
                }
                BoundDeclarationKind::ClosedStringTheorem { equality, .. } => {
                    let (source, theorem_symbol) = string_render::render(declaration.id, equality)?;
                    renderer.source.push_str(&source);
                    theorem_symbols.push(theorem_symbol);
                }
                BoundDeclarationKind::Theorem {
                    proposition, proof, ..
                } => {
                    let goal = renderer.term(proposition);
                    renderer.line(0, format_args!("theorem {symbol}{binders} : {goal} := by"));
                    renderer.proof(proof, 2);
                    theorem_symbols.push(symbol);
                }
            }
        }
        if renderer.uses_ordering {
            renderer.source.insert_str(0, SIGNED_INT_ORDER);
        }
        Ok(Rendered {
            source: renderer.source,
            theorem_symbols,
        })
    }

    fn line(&mut self, indent: usize, value: impl Display) {
        writeln!(self.source, "{:indent$}{value}", "").unwrap();
    }

    fn binders(&mut self, binders: &[Binder]) -> String {
        let mut result = String::new();
        for binder in binders {
            let ty = self.term(&binder.ty);
            write!(result, " ({} : {ty})", local_symbol(binder.id)).unwrap();
        }
        result
    }

    fn constructor(&self, reference: &ConstructorRef) -> String {
        match reference {
            ConstructorRef::Decl(id, ordinal) => format!(
                "{}.mesh_logic_ctor_{}_{ordinal}",
                declaration_symbol(*id),
                id.0
            ),
            ConstructorRef::Import(id, variant) => format!(
                "_root_.{}",
                self.imports.constructors[&(*id, variant.clone())].checked_key
            ),
            ConstructorRef::Builtin(family, tag) => format!("_root_.{family}.{tag}"),
        }
    }

    fn reference(&self, reference: &Reference) -> String {
        match reference {
            Reference::Local(id) => local_symbol(*id),
            Reference::Decl(id) => declaration_symbol(*id),
            Reference::Import(id) => format!("_root_.{}", self.imports.names[id.0].checked_key),
            Reference::Constructor(reference) => {
                if let ConstructorRef::Import(id, variant) = reference {
                    if let Some(alias) =
                        &self.imports.constructors[&(*id, variant.clone())].term_key
                    {
                        return format!("_root_.{alias}");
                    }
                }
                self.constructor(reference)
            }
            Reference::Builtin(value) => builtin_value(*value).into(),
        }
    }

    fn term(&mut self, term: &BoundTerm) -> String {
        use BoundTerm as B;
        match term {
            B::Name(reference) => self.reference(reference),
            B::Nat(value) => value.to_string(),
            B::Bool(value) => format!("_root_.Bool.{value}"),
            B::StringLiteral { .. } => unreachable!("ordinary binding excludes held String terms"),
            B::Call(function, arguments) => {
                let mut function = self.term(function);
                if arguments.is_empty() {
                    return function;
                }
                for argument in arguments {
                    write!(function, " {}", self.term(argument)).unwrap();
                }
                format!("({function})")
            }
            B::Binary(operator, left, right) => {
                let left = self.term(left);
                let right = self.term(right);
                self.uses_ordering |=
                    matches!(operator, Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge);
                let op = match operator {
                    Binary::Eq => "=",
                    Binary::Ne => "≠",
                    Binary::And => "∧",
                    Binary::Or => "∨",
                    Binary::Implies | Binary::Arrow => "→",
                    Binary::Add => "+",
                    Binary::Sub => "-",
                    Binary::Mul => "*",
                    Binary::Lt => "<",
                    Binary::Le => "≤",
                    Binary::Gt => ">",
                    Binary::Ge => "≥",
                };
                format!("({left} {op} {right})")
            }
            B::Forall(binder, body) | B::Exists(binder, body) | B::Lambda(binder, body) => {
                let ty = self.term(&binder.ty);
                let local = local_symbol(binder.id);
                let body = self.term(body);
                match term {
                    B::Forall(..) => format!("(∀ ({local} : {ty}), {body})"),
                    B::Exists(..) => format!("(∃ ({local} : {ty}), {body})"),
                    B::Lambda(..) => format!("(fun ({local} : {ty}) => {body})"),
                    _ => unreachable!(),
                }
            }
            B::Annotate(value, ty) => format!("({} : {})", self.term(value), self.term(ty)),
            B::Let(binder, value, body) => {
                let value = self.term(value);
                let ty = self.term(&binder.ty);
                let local = local_symbol(binder.id);
                let body = self.term(body);
                format!("(let {local} : {ty} := {value}; {body})")
            }
            B::Pair(left, right) => format!("⟨{}, {}⟩", self.term(left), self.term(right)),
            B::If(condition, yes, no) => format!(
                "(if {} then {} else {})",
                self.term(condition),
                self.term(yes),
                self.term(no)
            ),
            B::Match(subject, arms) => {
                let mut result = format!("(match {} with", self.term(subject));
                for arm in arms {
                    let pattern = self.pattern(&arm.pattern);
                    write!(result, " | {pattern} => {}", self.term(&arm.body)).unwrap();
                }
                result.push(')');
                result
            }
        }
    }

    fn pattern(&self, pattern: &BoundPattern) -> String {
        match pattern {
            BoundPattern::Constructor(reference, bindings) => format!(
                "{}{}",
                self.constructor(reference),
                pattern_bindings(bindings)
            ),
            BoundPattern::Wildcard => "_".into(),
            BoundPattern::Bool(value) => format!("_root_.Bool.{value}"),
            BoundPattern::Nat(value) => value.to_string(),
        }
    }

    fn proof(&mut self, proof: &BoundProof, indent: usize) {
        use BoundProof as B;
        match proof {
            B::Refl => self.line(indent, "rfl"),
            B::Goal => {
                self.line(indent, "trace_state");
                self.line(indent, "fail \"open Mesh proof goal\"");
            }
            B::Exact(term) => {
                let term = self.term(term);
                self.line(indent, format_args!("exact {term}"));
            }
            B::Intro(local, rest) => {
                self.line(indent, format_args!("intro {}", local_symbol(*local)));
                self.proof(rest, indent);
            }
            B::Split(left, right) => {
                self.line(indent, "refine _root_.And.intro ?_ ?_");
                self.line(indent, "·");
                self.proof(left, indent + 2);
                self.line(indent, "·");
                self.proof(right, indent + 2);
            }
            B::Witness(term, rest) => {
                let term = self.term(term);
                self.line(indent, format_args!("refine _root_.Exists.intro {term} ?_"));
                self.proof(rest, indent);
            }
            B::Cases(subject, arms) => {
                let subject = local_symbol(*subject);
                if arms.is_empty() {
                    self.line(indent, format_args!("exact nomatch {subject}"));
                    return;
                }
                self.line(indent, format_args!("match {subject} with"));
                for arm in arms {
                    let pattern = self.pattern(&arm.pattern);
                    self.line(indent, format_args!("| {pattern} =>"));
                    self.proof(&arm.body, indent + 2);
                }
            }
            B::Induction(subject, arms) => {
                let subject = local_symbol(*subject);
                let family = arms.iter().find_map(|arm| match &arm.pattern {
                    BoundPattern::Constructor(reference, _) => {
                        let constructor = self.constructor(reference);
                        Some(
                            constructor
                                .rsplit_once('.')
                                .expect("checked constructor family")
                                .0
                                .to_owned(),
                        )
                    }
                    _ => None,
                });
                if let Some(family) = family {
                    self.line(
                        indent,
                        format_args!("induction {subject} using {family}.rec with"),
                    );
                } else {
                    self.line(indent, format_args!("induction {subject} with"));
                }
                for arm in arms {
                    let pattern = match &arm.pattern {
                        BoundPattern::Constructor(reference, bindings) => {
                            let constructor = self.constructor(reference);
                            let tag = constructor
                                .rsplit_once('.')
                                .expect("checked constructor tag")
                                .1;
                            format!("{tag}{}", pattern_bindings(bindings))
                        }
                        BoundPattern::Wildcard => "_".into(),
                        _ => unreachable!("induction uses constructor patterns"),
                    };
                    self.line(indent, format_args!("| {pattern} =>"));
                    self.proof(&arm.body, indent + 2);
                }
            }
            B::Rewrite(term, rest) => {
                let term = self.term(term);
                self.line(indent, format_args!("rewrite [{term}]"));
                self.proof(rest, indent);
            }
            B::Branch {
                condition,
                positive,
                negative,
            } => {
                let condition = self.term(condition);
                self.line(
                    indent,
                    format_args!("by_cases {} : {condition}", local_symbol(positive.0)),
                );
                for proof in [&positive.1, &negative.1] {
                    self.line(indent, "·");
                    self.proof(proof, indent + 2);
                }
            }
            B::Change(goal, rest) => {
                let goal = self.term(goal);
                self.line(indent, format_args!("change {goal}"));
                self.proof(rest, indent);
            }
            B::Unfold(reference, rest) => {
                let definition = self.reference(reference);
                self.line(indent, format_args!("unfold {definition}"));
                self.proof(rest, indent);
            }
            B::Left(rest) | B::Right(rest) => {
                let side = if matches!(proof, B::Left(_)) {
                    "inl"
                } else {
                    "inr"
                };
                self.line(indent, format_args!("refine _root_.Or.{side} ?_"));
                self.proof(rest, indent);
            }
        }
    }
}

fn pattern_bindings(bindings: &[Option<LocalId>]) -> String {
    let mut result = String::new();
    for binding in bindings {
        let local = binding.map(local_symbol).unwrap_or_else(|| "_".into());
        write!(result, " {local}").unwrap();
    }
    result
}

fn builtin_value(value: BuiltinValue) -> &'static str {
    match value {
        BuiltinValue::Type => "Type",
        BuiltinValue::Prop => "Prop",
        BuiltinValue::Nat => "_root_.Nat",
        BuiltinValue::Int => "(_root_.BitVec 64)",
        BuiltinValue::Bool => "_root_.Bool",
        BuiltinValue::String => unreachable!("ordinary binding excludes held String sorts"),
        BuiltinValue::List => "_root_.List",
        BuiltinValue::Unit => "_root_.Unit",
        BuiltinValue::Empty => "_root_.Empty",
        BuiltinValue::Prod => "_root_.Prod",
        BuiltinValue::Sigma => "_root_.Sigma",
        BuiltinValue::SigmaFst => "_root_.Sigma.fst",
        BuiltinValue::SigmaSnd => "_root_.Sigma.snd",
        BuiltinValue::Subtype => "_root_.Subtype",
        BuiltinValue::SubtypeVal => "_root_.Subtype.val",
        BuiltinValue::SubtypeProperty => "_root_.Subtype.property",
        BuiltinValue::True => "_root_.True",
        BuiltinValue::False => "_root_.False",
        BuiltinValue::And => "_root_.And",
        BuiltinValue::Or => "_root_.Or",
        BuiltinValue::Eq => "_root_.Eq",
        BuiltinValue::Not => "_root_.Not",
        BuiltinValue::Congr => "_root_.congrArg",
        BuiltinValue::EqSymm => "_root_.Eq.symm",
        BuiltinValue::EqTrans => "_root_.Eq.trans",
        BuiltinValue::AndLeft => "_root_.And.left",
        BuiltinValue::AndRight => "_root_.And.right",
        BuiltinValue::FalseElim => "_root_.False.elim",
        BuiltinValue::EmptyElim => "_root_.Empty.elim",
        BuiltinValue::ListAppend => "_root_.List.append",
        BuiltinValue::ListLength => "_root_.List.length",
        BuiltinValue::ListPairwise => "_root_.List.Pairwise",
        BuiltinValue::ListPairwiseOfCons => "_root_.List.Pairwise.of_cons",
        BuiltinValue::ListRelOfPairwiseCons => "_root_.List.rel_of_pairwise_cons",
        BuiltinValue::ListPerm => "_root_.List.Perm",
        BuiltinValue::ListPermRefl => "_root_.List.Perm.refl",
        BuiltinValue::ListPermMemIff => "_root_.List.Perm.mem_iff",
        BuiltinValue::ListMem => "_root_.List.Mem",
        BuiltinValue::ListEqOrMemOfMemCons => "_root_.List.eq_or_mem_of_mem_cons",
        BuiltinValue::IffMp => "_root_.Iff.mp",
        BuiltinValue::IffMpr => "_root_.Iff.mpr",
        BuiltinValue::Mt => "_root_.mt",
        BuiltinValue::IteEqLeft => "_root_.ite_eq_left",
        BuiltinValue::IteEqRight => "_root_.ite_eq_right",
        BuiltinValue::BitVecSle => "_root_.BitVec.sle",
        BuiltinValue::BitVecSleIffToIntLe => "_root_.BitVec.sle_iff_toInt_le",
        BuiltinValue::IntLeTrans => "_root_.Int.le_trans",
        BuiltinValue::IntLeOfNotLe => "_root_.Int.le_of_not_le",
        BuiltinValue::ProdFst => "_root_.Prod.fst",
        BuiltinValue::ProdSnd => "_root_.Prod.snd",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify_proof::{check_artifact, Settings, PRELUDE};
    use mesh_parser::logic::parse;

    #[test]
    fn held_closed_string_uses_existing_reference_checker_when_available() {
        if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
            return;
        }
        for (right, expected) in [(r#""\u{e9}\0""#, true), (r#""e\u{301}\0""#, false)] {
            let source =
                format!("logic\ntheorem held() do \"é\\0\" == {right} end\nproof held do refl end");
            let parsed = mesh_parser::logic::closed_string::parse(&source).unwrap();
            let prepared = closed_string::prepare(&parsed).unwrap();
            assert_eq!(prepared.source().source(), source);
            assert!(prepared.proof_span().start < prepared.proof_span().end);
            assert!(matches!(
                prepared.declaration(),
                mesh_verify_core::proof::Declaration::Theorem { .. }
            ));
            assert_eq!(prepared.check_native().is_ok(), expected);
            let (source, symbol) = prepared.render_reference().unwrap();
            let rendered = render(&parsed.logic().declarations, &NativeImports::default()).unwrap();
            assert_eq!(rendered.source, source);
            assert_eq!(rendered.theorem_symbols, vec![symbol]);
            let checked = check_artifact(
                format!("{PRELUDE}{}", rendered.source),
                &rendered.theorem_symbols,
                Settings {
                    emit: None,
                    verdict: false,
                },
            );
            if expected {
                checked.expect("pinned Lean must check the true String equality");
            } else {
                let error = checked.expect_err("pinned Lean must reject unequal String Refl");
                assert_eq!(error.code, mesh_diagnostics::Code::ProofRejected);
                assert!(
                    error
                        .reason
                        .starts_with("proof did not check with the permitted axioms: ")
                        && error.reason.contains("error:")
                        && error.reason.contains("rfl")
                        && error.reason.contains("not definitionally equal"),
                    "expected the actual Lean rfl diagnostic, not a tool failure: {error:?}"
                );
            }
        }
    }

    #[test]
    fn held_ast_reaches_real_checked_program_inventory_and_reference_route() {
        use super::super::{PackagePrograms, Program};
        use mesh_pkg::project::laws::CheckedStandaloneLogicSource;
        use mesh_verify_core::proof_replay::closed_string::ClosedStringArtifact;
        use std::fs;

        let project_dir = tempfile::tempdir().unwrap();
        let root = project_dir.path();
        fs::write(root.join("mesh.toml"), "[package]\nname = \"closed_owner\"\nversion = \"1.0.0\"\n[verify]\nlaw_roots = [\"laws\"]\n").unwrap();
        fs::write(root.join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();
        fs::create_dir(root.join("laws")).unwrap();
        let path = root.join("laws/held.law");
        let source = r#"logic
theorem held() do "é\0" == "\u{e9}\u{0}" end
proof held do refl end
"#;
        fs::write(&path, source).unwrap();
        let checked = CheckedStandaloneLogicSource::load_with_analysis(root).unwrap();
        let package = checked.owner().package().to_owned();
        let (program, analysis) = Program::from_closed_string_project(checked).unwrap();
        // Directly injected held syntax is not an owning Program.
        let injected = mesh_parser::logic::closed_string::parse(source).unwrap();
        let mut unowned = PackagePrograms::default();
        unowned
            .root
            .add_file(
                &analysis.project,
                &analysis.checked,
                "laws/held.law",
                &mesh_diagnostics::SourceFile::new(&path, source),
                injected.logic().clone(),
            )
            .unwrap();
        assert!(unowned
            .inventory(&package)
            .err()
            .unwrap()
            .contains("missing discovered"));

        let mut programs = PackagePrograms::default();
        programs.install_closed_string(program).unwrap();
        let groups = programs.inventory(&package).unwrap();
        let [group] = groups.as_slice() else {
            panic!("one actual Program inventory group")
        };
        let [theorem] = group.theorems.as_slice() else {
            panic!("one actual theorem row")
        };
        let subject = programs
            .root
            .closed_string_subject(&group.theorems)
            .unwrap();
        let bytes = subject.artifact().unwrap().encode().unwrap();
        let artifact = ClosedStringArtifact::decode(&bytes).unwrap();
        assert_eq!(
            theorem.entry.native_requirement(),
            artifact.requirement().requirement
        );
        assert_eq!(theorem.entry.location.path, "laws/held.law");
        assert_eq!(
            theorem.entry.location.span(),
            mesh_common::span::Span::new(6, 51)
        );
        assert_eq!(
            theorem.proof_location.as_ref().unwrap().span(),
            mesh_common::span::Span::new(52, 74)
        );
        subject.replay(&artifact).unwrap();
        assert!(!programs.root.requires_dependent_native());
        assert!(programs
            .root
            .native_evidence()
            .err()
            .unwrap()
            .reason
            .contains("legacy native logic is not admitted"));
        assert!(super::super::dependent::evidence(&programs.root)
            .err()
            .unwrap()
            .reason
            .contains("not admitted to the dependent kernel"));

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let settings = Settings {
                emit: None,
                verdict: false,
            };
            programs
                .root
                .verify(&analysis.project, &analysis.checked, &[], &[], settings)
                .unwrap_or_else(|error| {
                    panic!("reference proof: {:?}: {}", error.code, error.reason)
                });
            let emitted = tempfile::tempdir().unwrap();
            programs
                .root
                .verify(
                    &analysis.project,
                    &analysis.checked,
                    &[],
                    &[],
                    Settings {
                        emit: Some(emitted.path()),
                        verdict: true,
                    },
                )
                .unwrap_or_else(|error| {
                    panic!(
                        "independent reference verdict: {:?}: {}",
                        error.code, error.reason
                    )
                });
            for extension in ["lean", "ndjson"] {
                assert!(fs::read_dir(emitted.path()).unwrap().any(|entry| {
                    let path = entry.unwrap().path();
                    path.extension().is_some_and(|ext| ext == extension)
                        && fs::metadata(path).unwrap().len() > 0
                }));
            }
        }
        let unequal = source.replace(r#""\u{e9}\u{0}""#, r#""e\u{301}\0""#);
        fs::write(&path, unequal).unwrap();
        let (program, analysis) = Program::from_closed_string_project(
            CheckedStandaloneLogicSource::load_with_analysis(root).unwrap(),
        )
        .unwrap();
        let mut unequal_program = PackagePrograms::default();
        unequal_program.install_closed_string(program).unwrap();
        let inventory = unequal_program.inventory(&package).unwrap();
        let current = unequal_program
            .root
            .closed_string_subject(&inventory[0].theorems)
            .unwrap();
        assert!(current.artifact().is_err());
        assert!(current.replay(&artifact).is_err());
        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let error = unequal_program
                .root
                .verify(
                    &analysis.project,
                    &analysis.checked,
                    &[],
                    &[],
                    Settings {
                        emit: None,
                        verdict: false,
                    },
                )
                .err()
                .expect("unequal proof must fail");
            assert_eq!(error.code, mesh_diagnostics::Code::ProofRejected);
            assert!(
                error.reason.contains("not definitionally equal") && error.reason.contains("rfl")
            );
        }
        // The noneligible shapes never mint an admitted Program.
        fs::write(&path, source.replace("do refl end", "do goal end")).unwrap();
        assert!(Program::from_closed_string_project(
            CheckedStandaloneLogicSource::load_with_analysis(root).unwrap()
        )
        .is_err());
        fs::write(&path, source).unwrap();
        fs::write(
            root.join("laws/other.law"),
            "logic\ntheorem other() do 1 == 1 end\nproof other do refl end",
        )
        .unwrap();
        assert!(CheckedStandaloneLogicSource::load(root).is_err());
    }

    #[test]
    fn renders_and_checks_recursive_and_dependent_logic() {
        let program = parse(
            r#"logic
inductive Tree(T :: Type) do
  Leaf(value :: T)
  Branch(left :: Tree<T>, right :: Tree<T>)
end
fn copy(T :: Type, tree :: Tree<T>) -> Tree<T> do
  match tree do
    Leaf(value) -> Tree.Leaf(value)
    Branch(a, b) -> Tree.Branch(copy(T, a), copy(T, b))
  end
end
theorem copy_id(T :: Type, tree :: Tree<T>) do copy(T, tree) == tree end
proof copy_id do
  induction tree do
    Leaf(value) -> refl
    Tree.Branch(a, b, ih_a, ih_b) -> exact Eq.trans(
      congr(fn x :: Tree<T> -> Tree.Branch(x, copy(T, b)) end, ih_a),
      congr(Tree.Branch(a), ih_b),
    )
  end
end
theorem copied_leaf(value :: Nat) do copy(Nat, Tree.Leaf(value)) == Tree.Leaf(value) end
proof copied_leaf do exact copy_id(Nat, Tree.Leaf(value)) end
theorem dependent(n :: Nat, h :: n == 0) do n == 0 end
proof dependent do cases n do
  0 -> exact h
  Nat.succ(k) -> exact h
end end
theorem quantified(x :: Nat) do
  forall y :: Nat do x == y => (exists z :: Nat do z == x end) && (x != y || x == y) end
end
proof quantified do
  intro y do intro equal do
    split do
      witness y do rewrite equal do refl end end,
      right do exact equal end
    end
  end end
end
theorem signed_order() do
  external(18446744073709551615) < 0 &&
    (if external(18446744073709551615) <= 0 do true else false end) == true
end
proof signed_order do split do refl, refl end end
"#,
        )
        .unwrap();
        let compiled = NativeImports {
            names: BTreeMap::from([("external".into(), "mesh_import_0".into())]),
            ..Default::default()
        };
        let rendered =
            render(&program.declarations, &compiled).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            rendered.theorem_symbols,
            [
                "mesh_logic_decl_2",
                "mesh_logic_decl_4",
                "mesh_logic_decl_6",
                "mesh_logic_decl_8",
                "mesh_logic_decl_10",
            ]
        );
        assert!(!rendered.source.contains("#print"));
        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let source = format!(
                "{PRELUDE}def mesh_import_0 (a : BitVec 64) := a\n{}",
                rendered.source
            );
            check_artifact(
                source,
                &rendered.theorem_symbols,
                Settings {
                    emit: None,
                    verdict: false,
                },
            )
            .unwrap_or_else(|error| panic!("{error}"));
        }
    }

    #[test]
    fn checks_indexed_constructors_induction_and_empty_elimination() {
        let program = r#"logic
inductive Vec(T :: Type) -> Nat -> Type do
  End -> Vec<T, 0>
  Push(n :: Nat, head :: T, tail :: Vec<T, n>) -> Vec<T, Nat.succ(n)>
end

fn vec_head(T :: Type, n :: Nat, values :: Vec<T, n>, fallback :: T) -> T do
  match values do
    Vec.End -> fallback
    Vec.Push(_, head, _) -> head
  end
end

theorem head_of_push(T :: Type, head :: T, fallback :: T) do
  vec_head(T, 1, Vec.Push(0, head, Vec.End()), fallback) == head
end
proof head_of_push do refl end

theorem vec_induction(T :: Type, n :: Nat, values :: Vec<T, n>) do values == values end
proof vec_induction do
  induction values do
    Vec.End -> refl
    Vec.Push(k, head, tail, ih) -> exact congr(Vec.Push(k, head), ih)
  end
end

inductive Positive -> Nat -> Prop do
  One -> Positive<1>
  Step(n :: Nat, prev :: Positive<n>) -> Positive<Nat.succ(n)>
end

theorem positive_induction(n :: Nat, h :: Positive<n>) do True end
proof positive_induction do
  induction h do
    Positive.One -> exact True.intro
    Positive.Step(k, prev, ih) -> exact ih
  end
end

theorem zero_is_impossible(h :: Positive<0>) do False end
proof zero_is_impossible do cases h do end end

theorem empty_cases(h :: Empty) do False end
proof empty_cases do cases h do end end

theorem empty_elim(h :: Empty) do False end
proof empty_elim do exact Empty.elim(h) end
"#;
        let render_program = |source| {
            let file = parse(source).unwrap();
            render(&file.declarations, &NativeImports::default())
        };
        let rendered = render_program(program).unwrap();
        let wrong_family = program.replace("End -> Vec<T, 0>", "End -> Nat");
        let error = render_program(&wrong_family).err().unwrap();
        assert!(error.starts_with("source bytes "), "{error}");
        assert!(
            error.ends_with("constructor `Vec.End` must return `Vec`"),
            "{error}"
        );

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            let check = |rendered: Rendered| {
                check_artifact(
                    format!("{PRELUDE}{}", rendered.source),
                    &rendered.theorem_symbols,
                    Settings {
                        emit: None,
                        verdict: false,
                    },
                )
            };
            check(rendered).unwrap_or_else(|error| panic!("{error}"));
            let inhabited =
                render_program(&program.replace("h :: Positive<0>", "h :: Positive<1>")).unwrap();
            let error = check(inhabited).unwrap_err();
            assert!(error.reason.contains("Missing cases:"), "{error}");
        }
    }

    #[test]
    fn rejects_invalid_names_and_proof_associations_with_source_ranges() {
        for (declarations, message) in [
            ("theorem t() do True end", "missing proof for theorem `t`"),
            ("proof t do refl end", "proof has no theorem named `t`"),
            (
                "theorem t() do True end\nproof t do refl end\nproof t do refl end",
                "duplicate proof for `t`",
            ),
            (
                "theorem t() do True end\nfn t() -> Nat do 0 end",
                "duplicate declaration `t`",
            ),
            (
                "theorem t() do False end\nproof t do exact Lean.sorryAx(False) end",
                "unknown logic name `Lean.sorryAx`",
            ),
            (
                concat!(
                    "theorem t() do True end\nproof t do exact later() end\n",
                    "theorem later() do True end\nproof later do exact True.intro end",
                ),
                "unknown logic name `later`",
            ),
        ] {
            let file = parse(&format!("logic\n{declarations}")).unwrap();
            let error = render(&file.declarations, &NativeImports::default())
                .err()
                .expect("invalid declarations rendered");
            assert!(error.starts_with("source bytes "), "{error}");
            assert!(error.ends_with(message), "{error}");
        }
        let compiled = NativeImports {
            names: BTreeMap::from([("unsafe".into(), "helper\naxiom injected".into())]),
            ..Default::default()
        };
        assert!(render(&[], &compiled).is_err());
    }
}

#[cfg(test)]
mod binding_tests {
    use super::*;
    use mesh_parser::logic::parse;

    #[test]
    fn plan_preserves_declaration_proof_and_import_identity() {
        let file = parse(
            r#"logic
inductive Local do
  Make
end
fn choose(x :: Nat) -> Nat do
  let x :: Nat = external(x);
  x
end
theorem imported() do external(0) == choose(0) end
proof imported do exact refl_name end
theorem later() do external(0) == choose(0) end
proof later do exact imported() end
"#,
        )
        .unwrap();
        let imports = NativeImports {
            names: BTreeMap::from([
                ("external".into(), "checked_external".into()),
                ("refl_name".into(), "_root_.checked_refl".into()),
            ]),
            ..Default::default()
        };
        let plan = binding_plan(&file.declarations, &imports).unwrap();
        let again = binding_plan(&file.declarations, &imports).unwrap();
        assert_eq!(plan, again);
        assert_eq!(
            plan.declarations.iter().map(|d| d.id).collect::<Vec<_>>(),
            [DeclId(0), DeclId(1), DeclId(2), DeclId(4)]
        );
        assert_eq!(plan.imports.names[0].alias, "external");
        assert_eq!(plan.imports.names[0].checked_key, "checked_external");

        let choose = &plan.declarations[1];
        let BoundDeclarationKind::Definition { body, .. } = &choose.kind else {
            panic!()
        };
        let BoundTerm::Let(binder, value, body) = body else {
            panic!()
        };
        let BoundTerm::Call(function, arguments) = value.as_ref() else {
            panic!()
        };
        assert_eq!(
            function.as_ref(),
            &BoundTerm::Name(Reference::Import(ImportId(0)))
        );
        assert_eq!(
            arguments,
            &[BoundTerm::Name(Reference::Local(choose.params[0].id))]
        );
        assert_ne!(binder.id, choose.params[0].id);
        assert_eq!(body.as_ref(), &BoundTerm::Name(Reference::Local(binder.id)));

        let BoundDeclarationKind::Theorem {
            proof_index,
            proof_span,
            proof,
            ..
        } = &plan.declarations[2].kind
        else {
            panic!()
        };
        let Declaration::Proof { span, .. } = file.declarations[3] else {
            panic!()
        };
        assert_eq!((*proof_index, *proof_span), (3, span));
        assert_eq!(
            proof,
            &BoundProof::Exact(BoundTerm::Name(Reference::Import(ImportId(1))))
        );
        let BoundDeclarationKind::Theorem { proof, .. } = &plan.declarations[3].kind else {
            panic!()
        };
        assert_eq!(
            proof,
            &BoundProof::Exact(BoundTerm::Call(
                Box::new(BoundTerm::Name(Reference::Decl(DeclId(2)))),
                vec![]
            ))
        );

        // Different checked import targets must not compare equal merely
        // because the source aliases and syntax are the same.
        let mut imports = imports;
        imports
            .names
            .insert("external".into(), "other_checked_external".into());
        assert_ne!(plan, binding_plan(&file.declarations, &imports).unwrap());
    }

    #[test]
    fn branch_hypotheses_have_distinct_ids_but_preserve_reference_symbols() {
        let file = parse(
            r#"logic
theorem branch_example(p :: Prop) do p || Not(p) end
proof branch_example do branch p do
  yes(h) -> left do exact h end
  no(h) -> right do exact h end
end end
"#,
        )
        .unwrap();
        let imports = NativeImports::default();
        let plan = binding_plan(&file.declarations, &imports).unwrap();
        let BoundDeclarationKind::Theorem { proof, .. } = &plan.declarations[0].kind else {
            panic!()
        };
        let BoundProof::Branch {
            positive, negative, ..
        } = proof
        else {
            panic!()
        };
        assert_ne!(positive.0, negative.0);
        assert_eq!(positive.0.ordinal, negative.0.ordinal);
        assert_eq!(
            positive.1.as_ref(),
            &BoundProof::Left(Box::new(BoundProof::Exact(BoundTerm::Name(
                Reference::Local(positive.0)
            ))))
        );
        assert_eq!(
            negative.1.as_ref(),
            &BoundProof::Right(Box::new(BoundProof::Exact(BoundTerm::Name(
                Reference::Local(negative.0)
            ))))
        );
        assert_eq!(render(&file.declarations, &imports).unwrap().source, concat!(
            "theorem mesh_logic_decl_0 (_mesh_logic_local_0 : Prop) : (_mesh_logic_local_0 ∨ (_root_.Not _mesh_logic_local_0)) := by\n",
            "  by_cases _mesh_logic_local_1 : _mesh_logic_local_0\n",
            "  ·\n",
            "    refine _root_.Or.inl ?_\n",
            "    exact _mesh_logic_local_1\n",
            "  ·\n",
            "    refine _root_.Or.inr ?_\n",
            "    exact _mesh_logic_local_1\n",
        ));
    }

    #[test]
    fn bound_constructor_terms_and_patterns_preserve_specialized_import_identity() {
        let file = parse(
            r#"logic
fn copy(x :: Alias) -> Alias do
  match x do
    Alias.Make -> Alias.Make()
  end
end
"#,
        )
        .unwrap();
        let imports = NativeImports {
            names: BTreeMap::from([("Alias".into(), "checked_alias".into())]),
            constructors: BTreeMap::from([(
                ("Alias".into(), "Make".into()),
                NativeConstructor {
                    symbol: "_root_.Checked.Make".into(),
                    term_alias: Some("checked_specialization".into()),
                },
            )]),
        };
        let plan = binding_plan(&file.declarations, &imports).unwrap();
        let key = (ImportId(0), "Make".into());
        let constructor = &plan.imports.constructors[&key];
        assert_eq!(constructor.checked_key, "Checked.Make");
        assert_eq!(
            constructor.term_key.as_deref(),
            Some("checked_specialization")
        );
        let reference = ConstructorRef::Import(key.0, key.1);
        let BoundDeclarationKind::Definition { body, .. } = &plan.declarations[0].kind else {
            panic!()
        };
        let BoundTerm::Match(_, arms) = body else {
            panic!()
        };
        assert_eq!(
            arms[0].pattern,
            BoundPattern::Constructor(reference.clone(), vec![])
        );
        assert_eq!(
            arms[0].body,
            BoundTerm::Call(
                Box::new(BoundTerm::Name(Reference::Constructor(reference))),
                vec![]
            )
        );
        assert_eq!(render(&file.declarations, &imports).unwrap().source, concat!(
            "def mesh_logic_decl_0 (_mesh_logic_local_0 : _root_.checked_alias) : _root_.checked_alias :=\n",
            "  (match _mesh_logic_local_0 with | _root_.Checked.Make => _root_.checked_specialization)\n",
        ));
    }

    #[test]
    fn namespace_preserves_original_entry_constructor_bindings() {
        let file = parse(
            r#"logic
fn copy(x :: Alias) -> Alias do
  match x do
    Alias.Make -> Alias.Make()
  end
end
"#,
        )
        .unwrap();
        let imports = NativeImports {
            names: BTreeMap::from([("Alias".into(), "MeshApplicationEntry.checked_alias".into())]),
            constructors: BTreeMap::from([(
                ("Alias".into(), "Make".into()),
                NativeConstructor {
                    symbol: "_root_.MeshApplicationEntry.Checked.Make".into(),
                    term_alias: Some("MeshApplicationEntry.checked_specialization".into()),
                },
            )]),
        };
        let plan = binding_plan(&file.declarations, &imports).unwrap();
        assert_eq!(
            plan.imports.constructors[&(ImportId(0), "Make".into())]
                .term_key
                .as_deref(),
            Some("MeshApplicationEntry.checked_specialization")
        );
        assert_eq!(render(&file.declarations, &imports).unwrap().source, concat!(
            "def mesh_logic_decl_0 (_mesh_logic_local_0 : _root_.MeshApplicationEntry.checked_alias) : _root_.MeshApplicationEntry.checked_alias :=\n",
            "  (match _mesh_logic_local_0 with | _root_.MeshApplicationEntry.Checked.Make => _root_.MeshApplicationEntry.checked_specialization)\n",
        ));
    }

    #[test]
    fn induction_can_use_distinct_import_aliases_of_one_checked_family() {
        let file = parse(
            r#"logic
theorem t(x :: AliasA) do True end
proof t do induction x do
  AliasA.First -> exact True.intro
  AliasB.Second -> exact True.intro
end end
"#,
        )
        .unwrap();
        let mut imports = NativeImports {
            names: BTreeMap::from([
                ("AliasA".into(), "checked_alias_a".into()),
                ("AliasB".into(), "checked_alias_b".into()),
            ]),
            constructors: BTreeMap::from([
                (
                    ("AliasA".into(), "First".into()),
                    NativeConstructor {
                        symbol: "Checked.First".into(),
                        term_alias: None,
                    },
                ),
                (
                    ("AliasB".into(), "Second".into()),
                    NativeConstructor {
                        symbol: "Checked.Second".into(),
                        term_alias: None,
                    },
                ),
            ]),
        };
        let rendered = render(&file.declarations, &imports).unwrap();
        assert!(rendered
            .source
            .contains("induction _mesh_logic_local_0 using _root_.Checked.rec with"));
        assert!(rendered.source.contains("| First =>"));
        assert!(rendered.source.contains("| Second =>"));
        imports
            .constructors
            .get_mut(&("AliasB".into(), "Second".into()))
            .unwrap()
            .symbol = "Other.Second".into();
        let error = binding_plan(&file.declarations, &imports).unwrap_err();
        assert!(
            error.ends_with("induction arms must use constructors from the same type"),
            "{error}"
        );
    }

    #[test]
    fn malformed_import_tables_do_not_create_a_binding_plan() {
        let wrong = model::bind(&[], &["alias"].into_iter().collect(), || {
            Ok(ImportBindings::default())
        });
        assert!(wrong.unwrap_err().contains("import aliases do not match"));
        let wrong = model::bind(&[], &Default::default(), || {
            Ok(ImportBindings {
                names: vec![],
                constructors: BTreeMap::from([(
                    (ImportId(0), "Make".into()),
                    ImportedConstructor {
                        family: Family::Import(0),
                        checked_key: "checked".into(),
                        term_key: None,
                    },
                )]),
            })
        });
        assert!(wrong
            .unwrap_err()
            .contains("missing checked import for constructor"));
    }

    #[test]
    fn binding_rejects_cycles_and_ambiguity_before_rendering() {
        for (source, expected) in [
            ("theorem t() do True end\nproof t do exact t() end", "unknown logic name `t`"),
            ("fn first() -> Nat do second() end\nfn second() -> Nat do first() end", "unknown logic name `second`"),
            ("inductive A do Make end\ninductive B do Make end\nfn ambiguous() -> A do Make() end", "ambiguous constructor `Make`; use a qualified name"),
            ("theorem t(x :: Nat) do True end\nproof t do cases x do 0 -> exact x end end", "unknown logic name `x`"),
        ] {
            let file = parse(&format!("logic\n{source}")).unwrap();
            let error = binding_plan(&file.declarations, &NativeImports::default()).unwrap_err();
            assert!(error.starts_with("source bytes "), "{error}");
            assert!(error.ends_with(expected), "{error}");
        }
    }
}
