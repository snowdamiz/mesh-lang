use super::*;
use mesh_verify_core::proof::{Evidence, Proposition};
use std::fs;

const SOURCE: &str = r#"logic
theorem held() do "é\0" == "\u{e9}\u{0}" end
proof held do refl end
"#;

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new(package: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let fixture = Self { directory };
        fixture.manifest(package, "1.0.0", "laws");
        fixture.write("main.mpl", "fn main() do\n  0\nend\n");
        fs::create_dir(fixture.root().join("laws")).unwrap();
        fixture.write("laws/held.law", SOURCE);
        fixture
    }

    fn root(&self) -> &Path {
        self.directory.path()
    }

    fn write(&self, path: &str, source: &str) {
        fs::write(self.root().join(path), source).unwrap();
    }

    fn manifest(&self, package: &str, version: &str, root: &str) {
        self.write(
            "mesh.toml",
            &format!("[package]\nname = {package:?}\nversion = {version:?}\n[verify]\nlaw_roots = [{root:?}]\n"),
        );
    }
}

#[test]
fn fresh_checked_owner_and_source_regenerate_exact_artifact() {
    let f = Fixture::new("literal_owner");
    let a = prepare_project(f.root()).unwrap();
    assert_eq!(a.requirement.requirement.package, "literal_owner");
    assert_eq!(a.requirement.requirement.module, ROOT_LOGIC_MODULE);
    assert_eq!(a.requirement.requirement.function, "held");
    assert_eq!(a.requirement.requirement.access, "theorem");
    assert_eq!(a.requirement.requirement.signature, "Prop");
    assert_eq!(a.requirement.requirement.arity, 0);
    // Independently recomputed SHA-256 vectors: frame the exact fixture
    // fields and explicit byte spans (6..51, 52..74, 24..30, 34..47).
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(&a.requirement.theorem.module),
        "4907c75519428812b8d9fa5c41d6cb7a23c92590273d4574371a19dc1ac863d8"
    );
    assert_eq!(
        a.requirement.requirement.requirement_digest,
        "19754cd090a2bfe49a9986e2804b1775d94ac8b964c94385c6cc571237ab4f5f"
    );
    assert_eq!(
        hex(&a.source_model),
        "011bb039f3f3604eac7d239e711c0326c0866d4f8767e9f5605108e5f3bccc72"
    );
    let Declaration::Theorem {
        id,
        proposition: Proposition::GroundStringEqual(eq),
        evidence: Evidence::Refl,
    } = &a.declaration
    else {
        panic!("expected genuine closed String proof");
    };
    assert_eq!(*id, a.requirement.theorem);
    assert_eq!(eq.operands(), ("é\0".as_bytes(), "é\0".as_bytes()));
    let bytes = export(f.root()).unwrap();
    replay(f.root(), &bytes).unwrap();
    assert_eq!(export(f.root()).unwrap(), bytes);
    // Logical package identities are portable between identical checkouts.
    let other = Fixture::new("literal_owner");
    replay(other.root(), &bytes).unwrap();
    assert_eq!(export(other.root()).unwrap(), bytes);
    // This has not changed actual named grammar admission.
    assert_eq!(
        mesh_parser::logic::parse(SOURCE).unwrap_err().code,
        mesh_diagnostics::Code::LogicSyntax
    );
}

#[test]
fn respelling_or_changed_owner_requires_fresh_model_binding() {
    let f = Fixture::new("literal_owner");
    let bytes = export(f.root()).unwrap();
    let original = prepare_project(f.root()).unwrap();
    // Same theorem and decoded values, different exact source and spans.
    f.write("laws/held.law", &SOURCE.replace("é", "\\u{e9}"));
    let respelled = prepare_project(f.root()).unwrap();
    assert_eq!(original.declaration, respelled.declaration);
    assert_eq!(original.requirement, respelled.requirement);
    assert_ne!(original.source_model, respelled.source_model);
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("source model"));
    f.write("laws/held.law", SOURCE);

    // Name, package version, source file owner and effective roots are derived
    // from a fresh loaded project, not passed by an artifact or its caller.
    f.manifest("other_owner", "1.0.0", "laws");
    assert_ne!(
        prepare_project(f.root())
            .unwrap()
            .requirement
            .theorem
            .module,
        original.requirement.theorem.module
    );
    assert!(replay(f.root(), &bytes).is_err());
    f.manifest("literal_owner", "2.0.0", "laws");
    assert!(replay(f.root(), &bytes).is_err());
    f.manifest("literal_owner", "1.0.0", "laws");
    fs::rename(
        f.root().join("laws/held.law"),
        f.root().join("laws/moved.law"),
    )
    .unwrap();
    let moved = prepare_project(f.root()).unwrap();
    assert_ne!(
        moved.requirement.theorem.module,
        original.requirement.theorem.module
    );
    assert!(replay(f.root(), &bytes).is_err());
    fs::rename(
        f.root().join("laws/moved.law"),
        f.root().join("laws/held.law"),
    )
    .unwrap();
    f.manifest("literal_owner", "1.0.0", ".");
    assert!(replay(f.root(), &bytes).is_err());
    f.manifest("literal_owner", "1.0.0", "laws");
    replay(f.root(), &bytes).unwrap();
}

#[test]
fn fresh_project_rejects_missing_duplicate_malformed_or_unchecked_source() {
    let f = Fixture::new("literal_owner");
    let bytes = export(f.root()).unwrap();
    f.write("laws/duplicate.law", SOURCE);
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("exactly one discovered law file"));
    fs::remove_file(f.root().join("laws/duplicate.law")).unwrap();
    for altered in [
        SOURCE.replace("proof held", "proof missing"),
        SOURCE.replace("proof held do refl end", ""),
        format!("{SOURCE}proof held do refl end\n"),
        SOURCE.replace("held", "new_name"),
        SOURCE.replace(r#""\u{e9}\u{0}""#, r#""e\u{301}\0""#),
        SOURCE.replace(r#""\u{e9}\u{0}""#, "1"),
        SOURCE.replace(r#""\u{e9}\u{0}""#, r#""\q""#),
        SOURCE.replace("refl", "goal"),
        SOURCE.replace(r#""\u{e9}\u{0}""#, r#"Err("literal missing")"#),
    ] {
        f.write("laws/held.law", &altered);
        assert!(replay(f.root(), &bytes).is_err(), "{altered}");
    }
    f.write("laws/held.law", SOURCE);
    f.write("main.mpl", "fn main() do\n missing_name\nend\n");
    assert!(replay(f.root(), &bytes).is_err());
    f.write("main.mpl", "fn main() do\n  0\nend\n");
    // The actual checked frontend sees ordinary embedded named logic.
    f.write(
        "extra.mpl",
        "logic do\ntheorem other() do 1 == 1 end\nproof other do refl end\nend\n",
    );
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("embedded or dependency logic"));
    fs::remove_file(f.root().join("extra.mpl")).unwrap();
    fs::remove_file(f.root().join("laws/held.law")).unwrap();
    assert!(replay(f.root(), &bytes).is_err());
    f.write("laws/held.law", SOURCE);
    replay(f.root(), &bytes).unwrap();
}

#[test]
fn wrong_artifact_binding_and_evidence_never_replay() {
    let f = Fixture::new("literal_owner");
    let subject = prepare_project(f.root()).unwrap();
    let bytes = export(f.root()).unwrap();
    let wrong = ClosedStringArtifact::new_bound(
        subject.requirement.clone(),
        &subject.declaration,
        [42; 32],
    )
    .unwrap()
    .encode()
    .unwrap();
    assert!(replay(f.root(), &wrong)
        .unwrap_err()
        .contains("source model digest"));
    let mut requirement = subject.requirement.clone();
    requirement.requirement.requirement_digest = "0".repeat(64);
    let wrong =
        ClosedStringArtifact::new_bound(requirement, &subject.declaration, subject.source_model)
            .unwrap()
            .encode()
            .unwrap();
    assert!(replay(f.root(), &wrong)
        .unwrap_err()
        .contains("requirements do not match"));
    let unbound = ClosedStringArtifact::new(subject.requirement.clone(), &subject.declaration)
        .unwrap()
        .encode()
        .unwrap();
    assert!(replay(f.root(), &unbound)
        .unwrap_err()
        .contains("source model digest"));
    let json = String::from_utf8(bytes).unwrap();
    for alteration in [
        json.replace("\"Refl\"", "\"Truth\""),
        json.replace("\"GroundStringEqual\"", "\"Equal\""),
        json.replace("\"artifact_version\":1", "\"artifact_version\":2"),
    ] {
        assert_ne!(alteration, json);
        assert!(replay(f.root(), alteration.as_bytes()).is_err());
    }
}

#[test]
fn owner_respects_real_discovery_and_bounded_source() {
    let f = Fixture::new("literal_owner");
    let bytes = export(f.root()).unwrap();
    // An unrelated nested package is not in the actual effective law roots.
    fs::create_dir(f.root().join("laws/nested")).unwrap();
    f.write(
        "laws/nested/mesh.toml",
        "[package]\nname = \"nested\"\nversion = \"1.0.0\"\n",
    );
    f.write("laws/nested/held.law", SOURCE);
    replay(f.root(), &bytes).unwrap();

    f.write(
        "laws/held.law",
        &" ".repeat(mesh_parser::logic::closed_string::MAX_HELD_SOURCE_BYTES + 1),
    );
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("source exceeds the byte limit"));
    fs::write(f.root().join("laws/held.law"), [0xff]).unwrap();
    assert!(replay(f.root(), &bytes).unwrap_err().contains("not UTF-8"));
    f.write("laws/held.law", SOURCE);
    replay(f.root(), &bytes).unwrap();
}

#[cfg(unix)]
#[test]
fn owner_rejects_symlinked_manifest_and_law_carrier() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("literal_owner");
    let bytes = export(f.root()).unwrap();
    let external = tempfile::tempdir().unwrap();
    let manifest = f.root().join("mesh.toml");
    fs::rename(&manifest, external.path().join("mesh.toml")).unwrap();
    symlink(external.path().join("mesh.toml"), &manifest).unwrap();
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("not an owned regular file"));
    fs::remove_file(&manifest).unwrap();
    fs::rename(external.path().join("mesh.toml"), &manifest).unwrap();
    let law = f.root().join("laws/held.law");
    fs::rename(&law, external.path().join("held.law")).unwrap();
    symlink(external.path().join("held.law"), &law).unwrap();
    assert!(replay(f.root(), &bytes)
        .unwrap_err()
        .contains("must not be a symbolic link"));
}

#[test]
fn ordinary_named_inventory_row_contract_is_preserved() {
    let target = Target::named_theorem("sample", ROOT_LOGIC_MODULE.to_owned(), "ordinary", 1);
    let location = Location::new(
        "laws/example.law",
        &LineIndex::new("logic\nx"),
        Span::new(6, 7),
    );
    let entry = InventoryEntry::named_theorem(target, None, "ordinary-digest".to_owned(), location);
    // Existing inventory JSON order, access, logical module, both locations
    // and native requirement representation are unchanged by extraction.
    assert_eq!(
        serde_json::to_string(&entry).unwrap(),
        r#"{"target":{"package":"sample","module":"<logic>","function":"ordinary","arity":1,"signature":"Prop"},"access":"theorem","requirement_digest":"ordinary-digest","location":{"path":"laws/example.law","line":2,"column":1,"start":6,"end":7},"declaration":{"path":"laws/example.law","line":2,"column":1,"start":6,"end":7}}"#
    );
    let requirement = entry.native_requirement();
    assert!(entry.is_replay_target(&requirement));
    assert_eq!(
        serde_json::to_string(&requirement).unwrap(),
        r#"{"package":"sample","module":"<logic>","function":"ordinary","arity":1,"signature":"Prop","access":"theorem","requirement_digest":"ordinary-digest"}"#
    );
}

#[test]
fn discovered_subject_requires_exact_inventory_and_proof_locations() {
    let f = Fixture::new("literal_owner");
    let checked = CheckedStandaloneLogicSource::load_with_analysis(f.root()).unwrap();
    let (owner, analysis) = checked.into_parts();
    assert_eq!(
        analysis.manifest.as_ref().unwrap().package.name,
        owner.package()
    );
    let parsed = mesh_parser::logic::closed_string::parse(owner.text()).unwrap();
    let make_entry = || {
        let (left, right) = parsed.operands();
        InventoryEntry::named_theorem(
            Target::named_theorem(
                owner.package(),
                ROOT_LOGIC_MODULE.to_owned(),
                parsed.name(),
                0,
            ),
            None,
            closed_string_requirement_digest(
                parsed.name(),
                left.decoded().as_bytes(),
                right.decoded().as_bytes(),
            ),
            Location::new(
                "laws/held.law",
                &LineIndex::new(owner.text()),
                parsed.theorem_span(),
            ),
        )
    };
    let proof = Location::new(
        "laws/held.law",
        &LineIndex::new(owner.text()),
        Span::new(52, 74),
    );
    let correct = Subject::from_inventory(&owner, &make_entry(), &proof).unwrap();
    correct.artifact().unwrap();
    for mutation in 0..6 {
        let mut entry = make_entry();
        let mut proof = proof.clone();
        match mutation {
            0 => entry.target.package = "other".into(),
            1 => entry.target.module = "Other".into(),
            2 => entry.location.path = "laws/moved.law".into(),
            3 => entry.declaration.start += 1,
            4 => entry.requirement_digest = "0".repeat(64),
            _ => proof.end -= 1,
        }
        assert!(Subject::from_inventory(&owner, &entry, &proof).is_err());
    }
}

#[test]
fn false_but_eligible_inventory_subject_reaches_proof_check() {
    let f = Fixture::new("literal_owner");
    let source = SOURCE.replace(r#""\u{e9}\u{0}""#, r#""e\u{301}\0""#);
    f.write("laws/held.law", &source);
    let owner = CheckedStandaloneLogicSource::load(f.root()).unwrap();
    let parsed = mesh_parser::logic::closed_string::parse(owner.text()).unwrap();
    let (left, right) = parsed.operands();
    let entry = InventoryEntry::named_theorem(
        Target::named_theorem(
            owner.package(),
            ROOT_LOGIC_MODULE.to_owned(),
            parsed.name(),
            0,
        ),
        None,
        closed_string_requirement_digest(
            parsed.name(),
            left.decoded().as_bytes(),
            right.decoded().as_bytes(),
        ),
        Location::new(
            "laws/held.law",
            &LineIndex::new(owner.text()),
            parsed.theorem_span(),
        ),
    );
    let mesh_parser::logic::Declaration::Proof { span, .. } = parsed.proof() else {
        panic!("expected actual proof")
    };
    let proof = Location::new("laws/held.law", &LineIndex::new(owner.text()), *span);
    let admitted = Subject::from_inventory(&owner, &entry, &proof).unwrap();
    let error = admitted.artifact().unwrap_err();
    assert!(matches!(
        error,
        wire::ClosedStringReplayError::Replay(
            mesh_verify_core::proof_replay::ProofReplayError::Evidence(_)
        )
    ));
}
