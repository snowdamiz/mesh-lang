use super::*;
use crate::{ground_literal::GroundValue, proof::Term, replay::Requirement};

fn id(ordinal: u32) -> DeclarationId {
    DeclarationId {
        module: [0; 32],
        ordinal,
    }
}

fn requirement() -> ProofRequirement {
    ProofRequirement {
        requirement: Requirement {
            package: "example".into(),
            module: "<logic>".into(),
            function: "closed".into(),
            arity: 0,
            signature: "Prop".into(),
            access: "theorem".into(),
            requirement_digest: "a".repeat(64),
        },
        theorem: id(7),
    }
}

fn declaration(left: &[u8], right: &[u8]) -> Declaration {
    Declaration::Theorem {
        id: id(7),
        proposition: Proposition::GroundStringEqual(
            GroundStringEquality::from_byte_literals(left, right).unwrap(),
        ),
        evidence: Evidence::Refl,
    }
}

fn sample() -> ClosedStringArtifact {
    let text = "é\0🎉".as_bytes();
    ClosedStringArtifact::new(requirement(), &declaration(text, text)).unwrap()
}

fn unchecked_bytes(wire: &WireArtifact) -> Vec<u8> {
    serde_json::to_vec(wire).unwrap()
}

fn retag(mut wire: WireArtifact) -> WireArtifact {
    wire.obligation_digest = wire.digest().unwrap();
    wire
}

#[test]
fn golden_closed_string_wire_and_domain_are_exact() {
    // Independently computed with compact UTF-8 JSON and SHA-256 over
    // the domain, five little-endian u32 versions, payload length, payload.
    let wire_id = r#"{"module":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"ordinal":7}"#;
    let digest = "860f832745c3119ef9440c3ad56cf34ca412f78126278853a5c54b7b15c54c25";
    let golden = format!(
        concat!(
            r#"{{"format":"mesh-native-closed-string-proof-replay","artifact_version":1,"model_version":1,"semantics_version":1,"evidence_version":1,"verifier_version":1,"evidence_kind":"closed-string-refl","hash_algorithm":"sha256","source_model_digest":null,"#,
            r#""requirement":{{"requirement":{{"package":"example","module":"<logic>","function":"closed","arity":0,"signature":"Prop","access":"theorem","requirement_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}},"theorem":{id}}},"#,
            r#""theorem":{{"id":{id},"proposition":{{"GroundStringEqual":{{"left":"é\u0000🎉","right":"é\u0000🎉"}}}},"evidence":"Refl"}},"obligation_digest":"{digest}"}}"#
        ),
        id = wire_id,
        digest = digest,
    );
    let artifact = sample();
    assert_eq!(artifact.obligation_digest(), digest);
    assert_eq!(artifact.encode().unwrap(), golden.as_bytes());
    assert_eq!(
        ClosedStringArtifact::decode(golden.as_bytes()).unwrap(),
        artifact
    );
    assert!(super::super::ProofArtifact::decode(golden.as_bytes()).is_err());

    let legacy = super::super::ProofArtifact::new(
        vec![requirement()],
        vec![Declaration::Theorem {
            id: id(7),
            proposition: Proposition::True,
            evidence: Evidence::Truth,
        }],
    )
    .unwrap();
    assert!(ClosedStringArtifact::decode(&legacy.encode().unwrap()).is_err());
}

#[test]
fn canonical_roundtrip_preserves_exact_typed_bytes() {
    for text in [
        "",
        "é",
        "e\u{301}",
        "a\0b",
        "a\r\nb",
        "\u{d7ff}\u{e000}\u{10ffff}",
        "🎉",
        "\u{fe0f}",
    ] {
        let d = declaration(text.as_bytes(), text.as_bytes());
        let artifact = ClosedStringArtifact::new(requirement(), &d).unwrap();
        let decoded = ClosedStringArtifact::decode(&artifact.encode().unwrap()).unwrap();
        assert_eq!(decoded.wire.theorem.declaration().unwrap(), d);
        assert_eq!(decoded.requirement(), &requirement());
        decoded.check_model(&requirement(), &d).unwrap();
    }

    let composed =
        ClosedStringArtifact::new(requirement(), &declaration("é".as_bytes(), "é".as_bytes()))
            .unwrap();
    let decomposed = declaration("e\u{301}".as_bytes(), "e\u{301}".as_bytes());
    let alternative = ClosedStringArtifact::new(requirement(), &decomposed).unwrap();
    assert_ne!(
        composed.obligation_digest(),
        alternative.obligation_digest()
    );
    assert!(matches!(
        composed.check_model(&requirement(), &decomposed),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectDeclarationMismatch
        ))
    ));
}

#[test]
fn changed_subject_rehashed_false_goal_and_wrong_evidence_refused() {
    let artifact = sample();
    let original = artifact.wire.theorem.declaration().unwrap();
    let mut wire = artifact.wire.clone();
    let WireProposition::GroundStringEqual { left, right } = &mut wire.theorem.proposition;
    *left = "a".into();
    *right = "a".into();
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&wire)),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));
    // A rehashed different true subject is a valid detached proof of a
    // different proposition, never replay for the original subject.
    let changed = ClosedStringArtifact::decode(&unchecked_bytes(&retag(wire.clone()))).unwrap();
    assert!(matches!(
        changed.check_model(&requirement(), &original),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectDeclarationMismatch
        ))
    ));
    let WireProposition::GroundStringEqual { right, .. } = &mut wire.theorem.proposition;
    *right = "b".into();
    let wire = retag(wire);
    let false_declaration = wire.structural_declaration().unwrap();
    assert!(CheckedEnvironment::check_declarations(
        std::slice::from_ref(&false_declaration),
        proof::Limits::default()
    )
    .is_err());
    assert!(
        proof_independent::check_declarations(&[false_declaration], proof::Limits::default())
            .is_err()
    );
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&wire)),
        Err(ClosedStringReplayError::Replay(ProofReplayError::Evidence(
            _
        )))
    ));
    assert!(matches!(
        ClosedStringArtifact::new(requirement(), &declaration(b"a", b"aa")),
        Err(ClosedStringReplayError::Replay(ProofReplayError::Evidence(
            _
        )))
    ));

    let mut wrong = original;
    let Declaration::Theorem { evidence, .. } = &mut wrong else {
        unreachable!()
    };
    *evidence = Evidence::Truth;
    assert!(matches!(
        ClosedStringArtifact::new(requirement(), &wrong),
        Err(ClosedStringReplayError::UnsupportedJudgement)
    ));
    assert!(artifact.check_model(&requirement(), &wrong).is_err());

    let scalar = Declaration::Theorem {
        id: id(7),
        proposition: Proposition::Equal(Term::Int(1), Term::Int(1)),
        evidence: Evidence::Refl,
    };
    assert!(matches!(
        ClosedStringArtifact::new(requirement(), &scalar),
        Err(ClosedStringReplayError::UnsupportedJudgement)
    ));
    assert!(GroundStringEquality::from_values(
        GroundValue::String(StringValue::from_str("1")),
        GroundValue::Int(1)
    )
    .is_err());
}

#[test]
fn exact_caller_model_requirement_and_theorem_binding() {
    let d = declaration(b"x", b"x");
    let r = requirement();
    let model = [3; 32];
    let bound = ClosedStringArtifact::new_bound(r.clone(), &d, model).unwrap();
    let bound = ClosedStringArtifact::decode(&bound.encode().unwrap()).unwrap();
    bound.check_model_bound(&r, &d, model).unwrap();
    assert!(matches!(
        bound.check_model(&r, &d),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectSourceModelMismatch
        ))
    ));
    assert!(matches!(
        bound.check_model_bound(&r, &d, [4; 32]),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectSourceModelMismatch
        ))
    ));
    let unbound = ClosedStringArtifact::new(r.clone(), &d).unwrap();
    assert_ne!(bound.obligation_digest(), unbound.obligation_digest());
    assert!(unbound.check_model_bound(&r, &d, model).is_err());

    let other = declaration(b"y", b"y");
    assert!(matches!(
        bound.check_model_bound(&r, &other, model),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectDeclarationMismatch
        ))
    ));
    for field in [
        "package",
        "module",
        "function",
        "digest",
        "arity",
        "signature",
        "access",
        "theorem",
    ] {
        let mut changed = r.clone();
        match field {
            "package" => changed.requirement.package = "another".into(),
            "module" => changed.requirement.module = "other".into(),
            "function" => changed.requirement.function = "other".into(),
            "digest" => changed.requirement.requirement_digest = "b".repeat(64),
            "arity" => changed.requirement.arity = 1,
            "signature" => changed.requirement.signature = "Bool".into(),
            "access" => changed.requirement.access = "public".into(),
            "theorem" => changed.theorem = id(8),
            _ => unreachable!(),
        }
        assert!(
            matches!(
                bound.check_model_bound(&changed, &d, model),
                Err(ClosedStringReplayError::Replay(
                    ProofReplayError::ProjectRequirementMismatch
                ))
            ),
            "{field}"
        );
    }
    let mut other = d.clone();
    let Declaration::Theorem { id: other_id, .. } = &mut other else {
        unreachable!()
    };
    *other_id = id(8);
    assert!(matches!(
        ClosedStringArtifact::new(r.clone(), &other),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::MissingTheorem(_)
        ))
    ));
    assert!(matches!(
        bound.check_model_bound(&r, &other, model),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectDeclarationMismatch
        ))
    ));
    // The digest binds the saved requirement and source-model bytes.
    let mut changed_requirement = bound.wire.clone();
    changed_requirement
        .requirement
        .requirement
        .requirement_digest = "b".repeat(64);
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&changed_requirement)),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));
    let changed =
        ClosedStringArtifact::decode(&unchecked_bytes(&retag(changed_requirement))).unwrap();
    assert!(matches!(
        changed.check_model_bound(&r, &d, model),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectRequirementMismatch
        ))
    ));
    let mut changed_source = bound.wire.clone();
    changed_source.source_model_digest = Some([4; 32]);
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&changed_source)),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));
    let changed = ClosedStringArtifact::decode(&unchecked_bytes(&retag(changed_source))).unwrap();
    assert!(matches!(
        changed.check_model_bound(&r, &d, model),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ProjectSourceModelMismatch
        ))
    ));

    // Rehashing a modified identity cannot make it match the original model.
    let mut wire = bound.wire.clone();
    wire.requirement.theorem = id(8);
    wire.theorem.id = id(8);
    let different = ClosedStringArtifact::decode(&unchecked_bytes(&retag(wire))).unwrap();
    assert!(different.check_model_bound(&r, &d, model).is_err());
}

#[test]
fn versions_and_noncanonical_or_malformed_wire_rejected() {
    let artifact = sample();
    let base = artifact.encode().unwrap();
    let text = std::str::from_utf8(&base).unwrap();
    for field in [
        "artifact_version",
        "model_version",
        "semantics_version",
        "evidence_version",
        "verifier_version",
    ] {
        let mut wire = artifact.wire.clone();
        match field {
            "artifact_version" => wire.artifact_version += 1,
            "model_version" => wire.model_version += 1,
            "semantics_version" => wire.semantics_version += 1,
            "evidence_version" => wire.evidence_version += 1,
            "verifier_version" => wire.verifier_version += 1,
            _ => unreachable!(),
        }
        wire = retag(wire);
        assert_ne!(wire.obligation_digest, artifact.obligation_digest());
        assert!(
            matches!(
                ClosedStringArtifact::decode(&unchecked_bytes(&wire)),
                Err(ClosedStringReplayError::Replay(
                    ProofReplayError::UnsupportedHeader(_)
                ))
            ),
            "{field}"
        );
    }

    for (from, to) in [
        (FORMAT, super::super::FORMAT),
        (EVIDENCE_KIND, "first-order-proof"),
        ("sha256", "sha512"),
        (r#""evidence":"Refl""#, r#""evidence":"Truth""#),
        (
            r#""evidence":"Refl""#,
            r#""evidence":{"ForallIntro":"Refl"}"#,
        ),
        ("GroundStringEqual", "Equal"),
        (r#""left":"é\u0000🎉""#, r#""left":1"#),
        (r#""left":"é\u0000🎉""#, r#""left":"\ud800""#),
        (r#""left":"é\u0000🎉""#, r#""left":"\u00e9\u0000🎉""#),
        (
            r#""left":"é\u0000🎉""#,
            r#""left":"é\u0000🎉","left":"é\u0000🎉""#,
        ),
        (r#""left":"é\u0000🎉""#, r#""left":"é\u0000🎉","extra":0"#),
    ] {
        let altered = text.replace(from, to);
        assert_ne!(altered, text, "{from}");
        assert!(
            ClosedStringArtifact::decode(altered.as_bytes()).is_err(),
            "{from} -> {to}"
        );
    }
    let missing_binding = text.replace(r#""source_model_digest":null,"#, "");
    assert_ne!(missing_binding, text);
    assert!(ClosedStringArtifact::decode(missing_binding.as_bytes()).is_err());
    let mut malformed_digest = artifact.wire.clone();
    malformed_digest.obligation_digest = "A".repeat(64);
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&malformed_digest)),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));
    assert!(ClosedStringArtifact::decode(format!(" {text}").as_bytes()).is_err());
    assert!(ClosedStringArtifact::decode(&base[..base.len() - 1]).is_err());
    let mut malformed = base.clone();
    let at = malformed
        .windows(2)
        .position(|w| w == "é".as_bytes())
        .unwrap();
    malformed[at] = 0xff;
    assert!(ClosedStringArtifact::decode(&malformed).is_err());
    for bytes in [
        &[0xff][..],
        &[0xc0, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf0, 0x9f, 0x8e],
    ] {
        assert!(matches!(
            ClosedStringArtifact::new(requirement(), &declaration(bytes, bytes)),
            Err(ClosedStringReplayError::InvalidUtf8)
        ));
    }
}

#[test]
fn bounds_apply_before_kernel_allocation_and_replay() {
    // At the exact per-operand bound, even worst-case JSON escaping fits
    // the artifact cap and both kernel byte budgets.
    let max = "\0".repeat(MAX_GROUND_STRING_BYTES);
    let mut r = requirement();
    let used = validate_requirement_fields(&r.requirement).unwrap();
    r.requirement
        .package
        .push_str(&"\0".repeat(MAX_REQUIREMENT_BYTES - used));
    let artifact =
        ClosedStringArtifact::new(r, &declaration(max.as_bytes(), max.as_bytes())).unwrap();
    let bytes = artifact.encode().unwrap();
    assert!(bytes.len() <= MAX_ARTIFACT_BYTES);
    ClosedStringArtifact::decode(&bytes).unwrap();
    let mut wire = sample().wire;
    let WireProposition::GroundStringEqual { left, right } = &mut wire.theorem.proposition;
    *left = "a".repeat(MAX_GROUND_STRING_BYTES + 1);
    *right = left.clone();
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&retag(wire))),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::LimitExceeded { .. }
        ))
    ));
    assert!(GroundStringEquality::from_byte_literals(
        &vec![b'x'; MAX_GROUND_STRING_BYTES + 1],
        b"x"
    )
    .is_err());
    let mut wire = sample().wire;
    wire.requirement.requirement.package = "x".repeat(MAX_REQUIREMENT_BYTES + 1);
    assert!(matches!(
        ClosedStringArtifact::decode(&unchecked_bytes(&retag(wire))),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::LimitExceeded { .. }
        ))
    ));
    assert!(matches!(
        ClosedStringArtifact::decode(&vec![b' '; MAX_ARTIFACT_BYTES + 1]),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::LimitExceeded { .. }
        ))
    ));
    let deep = format!(
        "{}null{}",
        "[".repeat(super::super::MAX_JSON_DEPTH + 1),
        "]".repeat(super::super::MAX_JSON_DEPTH + 1)
    );
    assert!(matches!(
        ClosedStringArtifact::decode(deep.as_bytes()),
        Err(ClosedStringReplayError::Replay(
            ProofReplayError::LimitExceeded { .. }
        ))
    ));
}
