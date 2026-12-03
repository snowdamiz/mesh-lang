use super::*;
use mesh_verify_core::{
    proof::{CheckError, CheckedEnvironment, Evidence, Limits, Proposition as P, Sort, Term},
    proof_independent::{self, IndependentProofError},
    proof_replay::{closed_string::ClosedStringArtifact, ProofArtifact},
};
use std::fs;

const REFLEXIVE: &str =
    "logic\ntheorem identity(x :: String) do x == x end\nproof identity do refl end\n";
const WITNESS: &str = r#"logic
# é
theorem witness() do exists y :: String do y == "é\0" end end
proof witness do witness "\u{e9}\0" do refl end end
"#;

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new(source: &str) -> Self {
        let fixture = Self(tempfile::tempdir().unwrap());
        fixture.manifest("1.0.0");
        fs::create_dir(fixture.root().join("laws")).unwrap();
        fs::write(fixture.root().join("main.mpl"), "fn main() do\n  0\nend\n").unwrap();
        fixture.source(source);
        fixture
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn manifest(&self, version: &str) {
        fs::write(self.root().join("mesh.toml"), format!(
            "[package]\nname = \"symbolic_owner\"\nversion = {version:?}\n[verify]\nlaw_roots = [\"laws\"]\n"
        )).unwrap();
    }

    fn source(&self, source: &str) {
        fs::write(self.root().join("laws/symbolic.law"), source).unwrap();
    }
}

fn slice(source: &str, span: Span) -> &str {
    &source[span.start as usize..span.end as usize]
}

fn check_roundtrip(source: &str) -> Subject {
    let fixture = Fixture::new(source);
    let subject = Subject::prepare(fixture.root()).unwrap();
    let bytes = subject.artifact.encode().unwrap();
    let decoded = SymbolicStringArtifact::decode(&bytes).unwrap();
    assert_eq!(decoded, subject.artifact);
    Subject::replay(fixture.root(), &bytes).unwrap();
    assert!(ProofArtifact::decode(&bytes).is_err());
    assert!(ClosedStringArtifact::decode(&bytes).is_err());
    subject
}

#[test]
fn held_owner_bound_parameter_and_quantifier_reflexivity() {
    let subject = check_roundtrip(REFLEXIVE);
    let [Declaration::Theorem {
        id,
        proposition,
        evidence,
    }] = subject.artifact.declarations()
    else {
        panic!("expected exactly one typed theorem");
    };
    assert_eq!(
        *proposition,
        P::Forall(Sort::String, Box::new(P::Equal(Term::Var(0), Term::Var(0))))
    );
    assert_eq!(*evidence, Evidence::ForallIntro(Box::new(Evidence::Refl)));
    assert_eq!(id.ordinal, 0);
    // Independently framed owner, canonical typed statement and source model.
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(&id.module),
        "f84135626c3df70ad0dca7997cd2534a5af71e55023faa7063a27f98fb37a8e0"
    );
    assert_eq!(
        subject.entry.requirement_digest,
        "55a24ee371271e2b88eb1d896516d2b19428c4c900ee59baf7fc38f40a94aac8"
    );
    assert_eq!(
        hex(&subject.artifact.source_model_digest().unwrap()),
        "87a98017cb19128b95b0795d172de846ee70db8745eefb422786d379212d879d"
    );
    let req = &subject.artifact.requirements()[0];
    assert_eq!(req.theorem, *id);
    assert_eq!(req.requirement, subject.entry.native_requirement());
    assert_eq!(req.requirement.package, "symbolic_owner");
    assert_eq!(req.requirement.module, ROOT_LOGIC_MODULE);
    assert_eq!(req.requirement.function, "identity");
    assert_eq!(req.requirement.arity, 1);
    assert_eq!(req.requirement.signature, "Prop");
    assert_eq!(req.requirement.access, "theorem");
    assert_eq!(
        slice(REFLEXIVE, subject.entry.location.span()),
        "theorem identity(x :: String) do x == x end"
    );
    assert_eq!(
        slice(REFLEXIVE, subject.proof_location.span()),
        "proof identity do refl end"
    );

    let nested = check_roundtrip("logic\ntheorem nested() do forall x :: String do forall x :: String do x == x end end end\nproof nested do intro outer do intro inner do refl end end end\n");
    let [Declaration::Theorem { proposition, .. }] = nested.artifact.declarations() else {
        panic!("expected theorem")
    };
    assert_eq!(
        *proposition,
        P::Forall(
            Sort::String,
            Box::new(P::Forall(
                Sort::String,
                Box::new(P::Equal(Term::Var(1), Term::Var(1)))
            ))
        )
    );
}

#[test]
fn held_literal_witness_and_hypothesis_use_exact_decoded_identity() {
    let subject = check_roundtrip(WITNESS);
    let [Declaration::Theorem {
        proposition,
        evidence: Evidence::ExistsIntro { witness, evidence },
        ..
    }] = subject.artifact.declarations()
    else {
        panic!("expected existential witness");
    };
    let Term::StringLiteral(value) = witness else {
        panic!("expected String witness")
    };
    assert_eq!(value.bytes(), "é\0".as_bytes());
    assert_eq!(
        *proposition,
        P::Exists(
            Sort::String,
            Box::new(P::Equal(Term::Var(0), witness.clone()))
        )
    );
    assert_eq!(**evidence, Evidence::Refl);
    let parsed = logic::symbolic_string::parse(WITNESS).unwrap();
    assert_eq!(
        parsed
            .literal_spans()
            .iter()
            .map(|s| slice(WITNESS, *s))
            .collect::<Vec<_>>(),
        vec![r#""é\0""#, r#""\u{e9}\0""#]
    );

    let hypothesis = check_roundtrip(
        r#"logic
theorem carried(x :: String, h :: x == "é") do x == "\u{e9}" end
proof carried do exact h end
"#,
    );
    let [Declaration::Theorem {
        evidence: Evidence::ForallIntro(e),
        ..
    }] = hypothesis.artifact.declarations()
    else {
        panic!("expected parameter evidence")
    };
    assert_eq!(
        **e,
        Evidence::ImpliesIntro(Box::new(Evidence::Assumption(0)))
    );
}

#[test]
fn held_source_rewrite_reuses_existing_equality_transport() {
    let subject = check_roundtrip("logic\ntheorem symmetry(x :: String, y :: String, same :: x == y) do y == x end\nproof symmetry do rewrite same do refl end end\n");
    let [Declaration::Theorem {
        evidence: Evidence::ForallIntro(a),
        ..
    }] = subject.artifact.declarations()
    else {
        panic!("expected theorem")
    };
    let Evidence::ForallIntro(b) = a.as_ref() else {
        panic!("expected second binder")
    };
    let Evidence::ImpliesIntro(c) = b.as_ref() else {
        panic!("expected assumption")
    };
    assert!(matches!(
        c.as_ref(),
        Evidence::Transport {
            sort: Sort::String,
            ..
        }
    ));
}

#[test]
fn held_false_goals_are_refused_by_each_kernel() {
    for source in [
        "logic\ntheorem bad(x :: String, y :: String) do x == y end\nproof bad do refl end\n",
        r#"logic
theorem bad() do exists x :: String do x == "é" end end
proof bad do witness "e\u{301}" do refl end end
"#,
    ] {
        let fixture = Fixture::new(source);
        let owner = CheckedStandaloneLogicSource::load(fixture.root()).unwrap();
        let parsed = logic::symbolic_string::parse(owner.text()).unwrap();
        let module = owner_module(
            &owner,
            ROOT_LOGIC_MODULE,
            &portable_path(owner.path()).unwrap(),
        );
        let declaration = native::held_symbolic_declaration(&parsed, module).unwrap();
        assert!(matches!(
            CheckedEnvironment::check_declarations(std::slice::from_ref(&declaration),Limits::default()),
            Err(CheckError::InDeclaration { cause, .. }) if *cause == CheckError::GoalMismatch
        ));
        assert!(matches!(
            proof_independent::check_declarations(std::slice::from_ref(&declaration),Limits::default()),
            Err(IndependentProofError::InDeclaration { cause, .. }) if *cause == IndependentProofError::GoalMismatch
        ));
        assert!(Subject::prepare(fixture.root()).is_err());
    }
}

#[test]
fn held_binding_and_type_errors_do_not_generate_a_subject() {
    for source in [
        "logic\ntheorem bad(x :: String) do x == 1 end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: String) do x == true end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: String) do y == x end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: String) do x == x end\nproof other do refl end\n",
        "logic\ntheorem bad(x :: String) do x == x end\nproof bad do exact x end\n",
        "logic\ntheorem bad(x :: String) do x + x == x end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: String) do x.length() == 0 end\nproof bad do refl end\n",
        r#"logic
theorem bad() do exists x :: String do x == "ok" end end
proof bad do witness 1 do refl end end
"#,
        r#"logic
theorem bad(x :: String) do x == "\u{d800}" end
proof bad do refl end
"#,
        "logic\ntheorem bad() do \"same\" == \"same\" end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: Nat) do x == x end\nproof bad do refl end\n",
        "logic\ntheorem bad(x :: String) do x == x end\nproof bad do goal end\n",
    ] {
        let fixture = Fixture::new(source);
        assert!(Subject::prepare(fixture.root()).is_err(), "{source}");
    }
    let source = format!(
        "logic\ntheorem bad(x :: String) do x == \"{}\" end\nproof bad do refl end\n",
        "x".repeat(mesh_verify_core::ground_literal::MAX_GROUND_STRING_BYTES + 1)
    );
    let fixture = Fixture::new(&source);
    assert!(Subject::prepare(fixture.root()).is_err());
}

#[test]
fn held_owner_and_current_authored_source_are_required_for_fresh_replay() {
    let fixture = Fixture::new(WITNESS);
    let original = Subject::prepare(fixture.root()).unwrap();
    let bytes = original.artifact.encode().unwrap();
    Subject::replay(fixture.root(), &bytes).unwrap();

    // Spelling is not typed requirement identity, but exact authored source
    // is bound separately and must be checked again on project replay.
    fixture.source(&WITNESS.replace(r#""é\0""#, r#""\u{e9}\0""#));
    let equivalent = Subject::prepare(fixture.root()).unwrap();
    assert_eq!(
        original.entry.requirement_digest,
        equivalent.entry.requirement_digest
    );
    assert_ne!(
        original.artifact.source_model_digest(),
        equivalent.artifact.source_model_digest()
    );
    assert!(Subject::replay(fixture.root(), &bytes).is_err());
    fixture.source(&WITNESS.replace("refl", "goal"));
    assert!(Subject::replay(fixture.root(), &bytes).is_err());
    fixture.source(WITNESS);

    fixture.manifest("1.0.1");
    assert!(Subject::replay(fixture.root(), &bytes).is_err());
    fixture.manifest("1.0.0");
    fs::rename(
        fixture.root().join("laws/symbolic.law"),
        fixture.root().join("laws/moved.law"),
    )
    .unwrap();
    assert!(Subject::replay(fixture.root(), &bytes).is_err());
    fs::rename(
        fixture.root().join("laws/moved.law"),
        fixture.root().join("laws/symbolic.law"),
    )
    .unwrap();
    fs::write(fixture.root().join("laws/second.law"), WITNESS).unwrap();
    assert!(Subject::replay(fixture.root(), &bytes).is_err());
    fs::remove_file(fixture.root().join("laws/second.law")).unwrap();
    Subject::replay(fixture.root(), &bytes).unwrap();
}

#[test]
fn ordinary_source_and_binder_remain_closed_to_symbolic_terms() {
    use super::super::render::{binding_plan, NativeImports};
    assert_eq!(
        logic::parse(WITNESS).unwrap_err().code,
        mesh_diagnostics::Code::LogicSyntax
    );
    let parsed = logic::parse(REFLEXIVE).unwrap();
    assert!(binding_plan(&parsed.declarations, &NativeImports::default()).is_err());

    let held = logic::symbolic_string::parse(WITNESS).unwrap();
    assert!(binding_plan(&held.logic().declarations, &NativeImports::default()).is_err());
    assert!(
        super::super::render::render(&held.logic().declarations, &NativeImports::default())
            .is_err()
    );
}
