use super::*;
use crate::{
    ground_literal::{GroundStringEquality, StringLiteral, MAX_GROUND_STRING_BYTES},
    proof::{CheckError, DeclarationId, Evidence as E, Proposition as P, Sort, Term as T},
    proof_independent::IndependentProofError,
    proof_replay::{closed_string::ClosedStringArtifact, ProofArtifact, MAX_AST_DEPTH},
    replay::Requirement,
};

fn b<A>(value: A) -> Box<A> {
    Box::new(value)
}

fn id(ordinal: u32) -> DeclarationId {
    DeclarationId {
        module: [7; 32],
        ordinal,
    }
}

fn req(name: &str, ordinal: u32, arity: usize) -> ProofRequirement {
    ProofRequirement {
        requirement: Requirement {
            package: "example".into(),
            module: "Symbolic".into(),
            function: name.into(),
            arity,
            signature: "Prop".into(),
            access: "theorem".into(),
            requirement_digest: "a".repeat(64),
        },
        theorem: id(ordinal),
    }
}

fn lit(bytes: &[u8]) -> T {
    T::StringLiteral(StringLiteral::from_bytes(bytes).unwrap())
}

fn all(body: P) -> P {
    P::Forall(Sort::String, b(body))
}

fn intro(evidence: E) -> E {
    E::ForallIntro(b(evidence))
}

fn theorem(ordinal: u32, proposition: P, evidence: E) -> Declaration {
    Declaration::Theorem {
        id: id(ordinal),
        proposition,
        evidence,
    }
}

fn witness() -> SymbolicStringArtifact {
    let value = lit("é\0🎉".as_bytes());
    SymbolicStringArtifact::new(
        vec![req("witness", 0, 0)],
        vec![theorem(
            0,
            P::Exists(Sort::String, b(P::Equal(T::Var(0), value.clone()))),
            E::ExistsIntro {
                witness: value,
                evidence: b(E::Refl),
            },
        )],
    )
    .unwrap()
}

fn fixture() -> SymbolicStringArtifact {
    let value = lit("é\0🎉".as_bytes());
    let definition = T::Definition(id(0));
    let same = P::Equal(T::Var(0), T::Var(0));
    let declarations = vec![
        Declaration::Definition {
            id: id(0),
            sort: Sort::String,
            body: T::If(b(T::Bool(true)), b(value.clone()), b(lit(b"other"))),
        },
        theorem(1, all(same.clone()), intro(E::Refl)),
        theorem(
            2,
            P::Equal(definition.clone(), definition.clone()),
            E::Instantiate {
                sort: Sort::String,
                body: same,
                universal: b(E::Theorem(id(1))),
                witness: definition,
            },
        ),
        theorem(
            3,
            P::Exists(Sort::String, b(P::Equal(T::Var(0), value.clone()))),
            E::ExistsIntro {
                witness: value,
                evidence: b(E::Refl),
            },
        ),
        theorem(
            4,
            all(all(P::Implies(
                b(P::Equal(T::Var(0), T::Var(1))),
                b(P::Equal(T::Var(1), T::Var(0))),
            ))),
            intro(intro(E::ImpliesIntro(b(E::Transport {
                sort: Sort::String,
                from: T::Var(0),
                to: T::Var(1),
                predicate: P::Equal(T::Var(2), T::Var(0)),
                equality: b(E::Assumption(0)),
                evidence: b(E::Refl),
            })))),
        ),
        theorem(
            5,
            P::And(b(P::True), b(P::Equal(T::Nat(u64::MAX), T::Nat(u64::MAX)))),
            E::AndIntro(b(E::Truth), b(E::Refl)),
        ),
    ];
    SymbolicStringArtifact::new(
        vec![
            req("universal", 1, 1),
            req("instantiate", 2, 0),
            req("witness", 3, 0),
            req("symmetry", 4, 3),
            req("scalar", 5, 0),
        ],
        declarations,
    )
    .unwrap()
}

fn evidence_mut(wire: &mut WireArtifact, at: usize) -> &mut E {
    let Declaration::Theorem { evidence, .. } = &mut wire.declarations[at] else {
        panic!("expected theorem")
    };
    evidence
}

fn proposition_mut(wire: &mut WireArtifact, at: usize) -> &mut P {
    let Declaration::Theorem { proposition, .. } = &mut wire.declarations[at] else {
        panic!("expected theorem")
    };
    proposition
}

// For adversarial raw input only. Recompute the digest to isolate evidence
// and structural rejection from the untrusted hash on the payload.
fn forged_bytes(mut wire: WireArtifact) -> Vec<u8> {
    wire.obligation_digest = wire.digest().unwrap();
    wire.canonical_bytes().unwrap()
}

fn assert_dual_refusal(wire: WireArtifact) {
    let primary =
        CheckedEnvironment::check_declarations(&wire.declarations, proof::Limits::default());
    let independent =
        proof_independent::check_declarations(&wire.declarations, proof::Limits::default());
    assert!(primary.is_err(), "primary accepted invalid proof");
    assert!(independent.is_err(), "independent accepted invalid proof");
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(wire)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::Evidence(_)
        ))
    ));
}

#[test]
fn symbolic_wire_golden_and_exact_utf8_identity() {
    let artifact = witness();
    let digest = "b460dc03b4f89aceabc9976e3d417d898903bee793f0f31f4e4bb648e92fb3a8";
    // Independent domain vector: SHA-256 of domain, five LE version u32s,
    // LE payload length, and canonical [binding, requirements, semantic].
    assert_eq!(artifact.obligation_digest(), digest);
    let id = format!(r#"{{"module":[{}],"ordinal":0}}"#, ["7"; 32].join(","));
    let requirement = format!(
        r#"{{"requirement":{{"package":"example","module":"Symbolic","function":"witness","arity":0,"signature":"Prop","access":"theorem","requirement_digest":"{}"}},"theorem":{id}}}"#,
        "a".repeat(64)
    );
    let golden = format!(
        concat!(
            r#"{{"format":"mesh-native-symbolic-string-proof-replay","artifact_version":1,"model_version":1,"semantics_version":1,"evidence_version":1,"verifier_version":1,"evidence_kind":"symbolic-string-first-order-proof","hash_algorithm":"sha256","source_model_digest":null,"requirements":[{requirement}],"declarations":[{{"Theorem":{{"id":{id},"proposition":{{"Exists":["String",{{"Equal":[{{"Var":0}},{{"StringLiteral":"é\u0000🎉"}}]}}]}},"evidence":{{"ExistsIntro":{{"witness":{{"StringLiteral":"é\u0000🎉"}},"evidence":"Refl"}}}}}}}}],"obligation_digest":"{digest}"}}"#
        ),
        requirement = requirement,
        id = id,
        digest = digest
    );
    assert_eq!(artifact.encode().unwrap(), golden.as_bytes());
    assert_eq!(
        SymbolicStringArtifact::decode(golden.as_bytes()).unwrap(),
        artifact
    );
    // Equivalent JSON escaping is not a second canonical byte encoding.
    let aliases = golden.replace("é", r"\u00e9");
    assert!(matches!(
        SymbolicStringArtifact::decode(aliases.as_bytes()),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::NonCanonical
        ))
    ));
    let changed = golden.replace("é", "e\u{301}");
    assert!(matches!(
        SymbolicStringArtifact::decode(changed.as_bytes()),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));
}

#[test]
fn symbolic_wire_replays_quantifiers_witness_transport_and_dependencies() {
    let artifact = fixture();
    let bytes = artifact.encode().unwrap();
    let decoded = SymbolicStringArtifact::decode(&bytes).unwrap();
    assert_eq!(decoded, artifact);
    assert_eq!(decoded.encode().unwrap(), bytes);
    assert_eq!(decoded.source_model_digest(), None);
    assert_eq!(decoded.declarations(), artifact.declarations());
    decoded
        .check_expected(artifact.requirements(), artifact.declarations())
        .unwrap();
    let mut unsorted = artifact.requirements().to_vec();
    unsorted.reverse();
    assert_eq!(
        SymbolicStringArtifact::new(unsorted, artifact.declarations().to_vec()).unwrap(),
        artifact
    );

    // A scalar theorem may genuinely need a String-only proof annotation.
    // The legacy domain refuses this even though its semantic goal is True.
    let annotation = SymbolicStringArtifact::new(
        vec![req("annotated", 0, 0)],
        vec![theorem(
            0,
            P::True,
            E::Instantiate {
                sort: Sort::String,
                body: P::True,
                universal: b(intro(E::Truth)),
                witness: lit(b"x"),
            },
        )],
    )
    .unwrap();
    assert_eq!(
        SymbolicStringArtifact::decode(&annotation.encode().unwrap()).unwrap(),
        annotation
    );
    assert!(matches!(
        ProofArtifact::new(
            annotation.requirements().to_vec(),
            annotation.declarations().to_vec()
        ),
        Err(ProofReplayError::UnadmittedSymbolicString)
    ));
}

#[test]
fn symbolic_wire_preserves_other_existing_rules_and_annotations() {
    use crate::scalar::{BinaryOp, UnaryOp};

    let value = lit(b"same");
    let same = P::Equal(value.clone(), value.clone());
    let scalar = T::Binary(
        BinaryOp::Add,
        b(T::Int(2)),
        b(T::Unary(UnaryOp::Neg, b(T::Int(1)))),
    );
    let cases = vec![
        (
            P::True,
            E::Apply {
                premise: same.clone(),
                implication: b(E::ImpliesIntro(b(E::Truth))),
                argument: b(E::Refl),
            },
        ),
        (
            same.clone(),
            E::AndLeft {
                right: same.clone(),
                conjunction: b(E::AndIntro(b(E::Refl), b(E::Refl))),
            },
        ),
        (
            same.clone(),
            E::AndRight {
                left: same.clone(),
                conjunction: b(E::AndIntro(b(E::Refl), b(E::Refl))),
            },
        ),
        (
            same.clone(),
            E::OrElim {
                left: same.clone(),
                right: same.clone(),
                disjunction: b(E::OrLeft(b(E::Refl))),
                left_case: b(E::Assumption(0)),
                right_case: b(E::Assumption(0)),
            },
        ),
        (P::Or(b(P::False), b(same.clone())), E::OrRight(b(E::Refl))),
        (
            P::Implies(b(P::False), b(same)),
            E::ImpliesIntro(b(E::FalseElim(b(E::Assumption(0))))),
        ),
        (
            P::Forall(
                Sort::Bool,
                b(P::Equal(
                    T::If(b(T::Var(0)), b(value.clone()), b(value.clone())),
                    value,
                )),
            ),
            intro(E::BoolCases {
                variable: 0,
                on_false: b(E::Refl),
                on_true: b(E::Refl),
            }),
        ),
        (P::Equal(scalar, T::Int(1)), E::Refl),
    ];
    let declarations: Vec<_> = cases
        .into_iter()
        .enumerate()
        .map(|(i, (p, e))| theorem(i as u32, p, e))
        .collect();
    let requirements = (0..declarations.len())
        .map(|i| req(&format!("rule{i}"), i as u32, 0))
        .collect();
    let artifact = SymbolicStringArtifact::new(requirements, declarations).unwrap();
    assert_eq!(
        SymbolicStringArtifact::decode(&artifact.encode().unwrap()).unwrap(),
        artifact
    );
}

#[test]
fn symbolic_wire_rejects_scope_type_theorem_and_assumption_forgery() {
    let artifact = fixture();
    // Keep the requirement arity and sort tag valid; fail the kernel binder check.
    let mut changed = artifact.wire.clone();
    *proposition_mut(&mut changed, 1) = all(P::Equal(T::Var(1), T::Var(1)));
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *proposition_mut(&mut changed, 1) = all(all(P::Equal(T::Var(0), T::Var(1))));
    *evidence_mut(&mut changed, 1) = intro(intro(E::Refl));
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *proposition_mut(&mut changed, 1) = all(P::Equal(T::Var(0), T::Int(0)));
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 3) = E::ExistsIntro {
        witness: T::Bool(true),
        evidence: b(E::Refl),
    };
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 2) = E::Theorem(id(99));
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 4) = intro(intro(E::ImpliesIntro(b(E::Transport {
        sort: Sort::String,
        from: T::Var(0),
        to: T::Var(1),
        predicate: P::Equal(T::Var(2), T::Var(0)),
        equality: b(E::Assumption(1)),
        evidence: b(E::Refl),
    }))));
    assert_dual_refusal(changed);

    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 4) = intro(intro(E::ImpliesIntro(b(E::Transport {
        sort: Sort::Int,
        from: T::Var(0),
        to: T::Var(1),
        predicate: P::Equal(T::Var(2), T::Var(0)),
        equality: b(E::Assumption(0)),
        evidence: b(E::Refl),
    }))));
    assert_dual_refusal(changed);

    let mut changed = witness().wire;
    *evidence_mut(&mut changed, 0) = E::ExistsIntro {
        witness: lit("e\u{301}\0🎉".as_bytes()),
        evidence: b(E::Refl),
    };
    assert_dual_refusal(changed);
}

#[test]
fn symbolic_wire_expected_context_is_not_caller_digest_authority() {
    let model = fixture();
    let bound = SymbolicStringArtifact::new_bound(
        model.requirements().to_vec(),
        model.declarations().to_vec(),
        [9; 32],
    )
    .unwrap();
    let decoded = SymbolicStringArtifact::decode(&bound.encode().unwrap()).unwrap();
    assert_ne!(decoded.obligation_digest(), model.obligation_digest());
    assert_eq!(decoded.source_model_digest(), Some([9; 32]));
    decoded
        .check_expected_bound(model.requirements(), model.declarations(), [9; 32])
        .unwrap();
    for bad in [
        decoded.check_expected(model.requirements(), model.declarations()),
        decoded.check_expected_bound(model.requirements(), model.declarations(), [8; 32]),
        model.check_expected_bound(model.requirements(), model.declarations(), [9; 32]),
    ] {
        assert!(matches!(
            bad,
            Err(SymbolicStringReplayError::Replay(
                ProofReplayError::ProjectSourceModelMismatch
            ))
        ));
    }

    let mut requirements = model.requirements().to_vec();
    requirements[0].requirement.module = "Moved".into();
    assert!(matches!(
        decoded.check_expected_bound(&requirements, model.declarations(), [9; 32]),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::ProjectRequirementMismatch
        ))
    ));
    let mut requirements = model.requirements().to_vec();
    requirements[0].requirement.requirement_digest = "b".repeat(64);
    assert!(decoded
        .check_expected_bound(&requirements, model.declarations(), [9; 32])
        .is_err());
    let mut requirements = model.requirements().to_vec();
    requirements[0].theorem.module = [8; 32];
    assert!(decoded
        .check_expected_bound(&requirements, model.declarations(), [9; 32])
        .is_err());

    for declarations in [
        // Different typed subject even at a true proposition.
        {
            let mut declarations = model.declarations().to_vec();
            let Declaration::Theorem { proposition, .. } = &mut declarations[1] else {
                unreachable!()
            };
            *proposition = P::Forall(Sort::Int, b(P::Equal(T::Var(0), T::Var(0))));
            declarations
        },
        {
            let mut declarations = model.declarations().to_vec();
            let Declaration::Definition { body, .. } = &mut declarations[0] else {
                unreachable!()
            };
            *body = lit(b"changed definition");
            declarations
        },
        {
            let mut declarations = model.declarations().to_vec();
            let Declaration::Theorem { id, .. } = &mut declarations[1] else {
                unreachable!()
            };
            id.module = [8; 32];
            declarations
        },
        {
            let mut declarations = model.declarations().to_vec();
            declarations.swap(1, 2);
            declarations
        },
    ] {
        assert!(matches!(
            decoded.check_expected_bound(model.requirements(), &declarations, [9; 32]),
            Err(SymbolicStringReplayError::Replay(
                ProofReplayError::ProjectDeclarationMismatch
            ))
        ));
    }
    // Regenerated proof scripts are not part of semantic identity. The
    // saved proof is always rechecked; source extraction remains external.
    let mut regenerated = model.declarations().to_vec();
    let Declaration::Theorem { evidence, .. } = &mut regenerated[1] else {
        unreachable!()
    };
    *evidence = E::Truth;
    decoded
        .check_expected_bound(model.requirements(), &regenerated, [9; 32])
        .unwrap();

    let mut stale = decoded.wire.clone();
    stale.source_model_digest = Some([8; 32]);
    assert!(matches!(
        SymbolicStringArtifact::decode(&stale.canonical_bytes().unwrap()),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::ObligationDigestMismatch
        ))
    ));

    let mut wrong = decoded.wire.clone();
    wrong.requirements[0].theorem = id(99);
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(wrong)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::MissingTheorem(_)
        ))
    ));
    let mut duplicate = decoded.wire.clone();
    duplicate
        .requirements
        .insert(0, duplicate.requirements[0].clone());
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(duplicate)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::DuplicateRequirement
        ))
    ));
    let mut omitted = decoded.wire;
    omitted.requirements.remove(0);
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(omitted)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::OmittedTheorem(_)
        ))
    ));
}

#[test]
fn symbolic_wire_domains_remain_disjoint() {
    let artifact = witness();
    let bytes = artifact.encode().unwrap();
    assert!(ProofArtifact::decode(&bytes).is_err());
    assert!(ClosedStringArtifact::decode(&bytes).is_err());
    assert!(serde_json::to_vec(&Sort::String).is_err());
    assert!(serde_json::from_str::<Sort>(r#""String""#).is_err());
    assert!(serde_json::to_vec(&lit(b"x")).is_err());
    assert!(serde_json::from_str::<T>(r#"{"StringLiteral":"x"}"#).is_err());

    let old =
        ProofArtifact::new(vec![req("old", 0, 0)], vec![theorem(0, P::True, E::Truth)]).unwrap();
    assert!(SymbolicStringArtifact::decode(&old.encode().unwrap()).is_err());
    // Reheadering even with a newly recomputed digest cannot migrate a
    // legacy-only model into the symbolic domain.
    let mut changed = artifact.wire.clone();
    changed.requirements = old.requirements;
    changed.declarations = old.declarations;
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(changed)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::MissingSymbolicString
        ))
    ));

    let ground = theorem(
        0,
        P::GroundStringEqual(GroundStringEquality::from_byte_literals(b"a", b"a").unwrap()),
        E::Refl,
    );
    let closed = ClosedStringArtifact::new(req("closed", 0, 0), &ground).unwrap();
    assert!(SymbolicStringArtifact::decode(&closed.encode().unwrap()).is_err());
    assert!(matches!(
        SymbolicStringArtifact::new(vec![req("closed", 0, 0)], vec![ground.clone()]),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::UnadmittedGroundString
        ))
    ));
    // The closed judgment is forbidden even inside symbolic annotations.
    let Declaration::Theorem { proposition, .. } = ground else {
        unreachable!()
    };
    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 0) = E::Apply {
        premise: proposition,
        implication: b(E::ImpliesIntro(b(E::Truth))),
        argument: b(E::Refl),
    };
    assert!(matches!(
        changed.check_structure(),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::UnadmittedGroundString
        ))
    ));
}

#[test]
fn symbolic_wire_rejects_bad_headers_utf8_and_malformed_json() {
    let artifact = witness();
    let bytes = artifact.encode().unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    for header in [
        "artifact_version",
        "model_version",
        "semantics_version",
        "evidence_version",
        "verifier_version",
    ] {
        let bad = text.replace(&format!(r#""{header}":1"#), &format!(r#""{header}":2"#));
        assert!(matches!(
            SymbolicStringArtifact::decode(bad.as_bytes()),
            Err(SymbolicStringReplayError::Replay(
                ProofReplayError::UnsupportedHeader(_)
            ))
        ));
    }
    for bad in [
        text.replace(FORMAT, "mesh-native-proof-replay"),
        text.replace(EVIDENCE_KIND, "first-order-proof"),
        text.replace("sha256", "sha512"),
        text.replace(r#""StringLiteral""#, r#""Bytes""#),
        text.replace(r#""String""#, r#""Bytes""#),
        text.replace(
            r#""StringLiteral":"é\u0000🎉""#,
            r#""StringLiteral":[195,169,0]"#,
        ),
        text.replace("é", r"\ud800"),
        text.replace("é", r"\udc00"),
        text.replace(r#""arity":0"#, r#""arity":0,"arity":0"#),
        text.replace(
            r#""evidence":"Refl""#,
            r#""evidence":"Refl","unknown":true"#,
        ),
        text.replace(r#""Var":0"#, r#""Var":-1"#),
        text.replace(r#""ordinal":0"#, r#""ordinal":4294967296"#),
        format!("{text} "),
        format!("{text}{{}}"),
        text[..text.len() - 1].to_owned(),
    ] {
        assert!(
            SymbolicStringArtifact::decode(bad.as_bytes()).is_err(),
            "{bad}"
        );
    }
    let at = text.find('é').unwrap();
    for invalid in [
        &[0xff][..],
        &[0xc0, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf0, 0x9f],
    ] {
        let mut bad = bytes[..at].to_vec();
        bad.extend_from_slice(invalid);
        bad.extend_from_slice(&bytes[at + 'é'.len_utf8()..]);
        assert!(SymbolicStringArtifact::decode(&bad).is_err());
        let declaration = theorem(0, P::Equal(lit(invalid), lit(invalid)), E::Refl);
        let primary = CheckedEnvironment::check_declarations(
            std::slice::from_ref(&declaration),
            proof::Limits::default(),
        );
        let independent = proof_independent::check_declarations(
            std::slice::from_ref(&declaration),
            proof::Limits::default(),
        );
        assert!(primary.is_err());
        assert!(independent.is_err());
        assert!(
            SymbolicStringArtifact::new(vec![req("invalid", 0, 0)], vec![declaration]).is_err()
        );
    }
}

#[test]
fn symbolic_wire_limits_precede_replay_and_meter_repeated_literals() {
    let artifact = witness();
    let bytes = artifact.encode().unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(matches!(
        SymbolicStringArtifact::decode(&vec![0; MAX_ARTIFACT_BYTES + 1]),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "artifact bytes",
                ..
            }
        ))
    ));
    let deep = format!(
        "{}0{}",
        "[".repeat(MAX_JSON_DEPTH + 1),
        "]".repeat(MAX_JSON_DEPTH + 1)
    );
    assert!(matches!(
        SymbolicStringArtifact::decode(deep.as_bytes()),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "JSON depth",
                ..
            }
        ))
    ));
    let oversized = text.replace("é", &"x".repeat(MAX_GROUND_STRING_BYTES + 1));
    assert!(SymbolicStringArtifact::decode(oversized.as_bytes()).is_err());

    let mut changed = artifact.wire.clone();
    *evidence_mut(&mut changed, 0) = (0..MAX_AST_DEPTH).fold(E::Refl, |e, _| intro(e));
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(changed)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "AST depth",
                ..
            }
        ))
    ));

    let value = lit(&vec![b'x'; MAX_GROUND_STRING_BYTES]);
    let maximum = SymbolicStringArtifact::new(
        vec![req("max", 0, 0)],
        vec![theorem(0, P::Equal(value.clone(), value.clone()), E::Refl)],
    )
    .unwrap();
    assert_eq!(
        SymbolicStringArtifact::decode(&maximum.encode().unwrap()).unwrap(),
        maximum
    );
    let mut repeated = artifact.wire.clone();
    repeated.requirements = (0..4).map(|i| req(&format!("r{i}"), i, 0)).collect();
    repeated.declarations = (0..4)
        .map(|i| theorem(i, P::Equal(value.clone(), value.clone()), E::Refl))
        .collect();
    assert!(matches!(
        SymbolicStringArtifact::new(repeated.requirements.clone(), repeated.declarations.clone()),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "symbolic String literal bytes",
                ..
            }
        ))
    ));
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(repeated.clone())),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "symbolic String literal bytes",
                ..
            }
        ))
    ));
    let mut annotations = artifact.wire.clone();
    annotations.requirements = (0..7).map(|i| req(&format!("a{i}"), i, 0)).collect();
    annotations.declarations = (0..7)
        .map(|i| {
            theorem(
                i,
                P::True,
                E::Instantiate {
                    sort: Sort::String,
                    body: P::True,
                    universal: b(intro(E::Truth)),
                    witness: value.clone(),
                },
            )
        })
        .collect();
    assert!(matches!(
        SymbolicStringArtifact::decode(&forged_bytes(annotations)),
        Err(SymbolicStringReplayError::Replay(
            ProofReplayError::LimitExceeded {
                resource: "symbolic String literal bytes",
                ..
            }
        ))
    ));
    repeated.requirements.pop();
    repeated.declarations.pop();
    // 98304 raw literal bytes fit the wire cap, but the multiple checks
    // and comparisons exhaust each checker's cumulative work budget.
    assert!(matches!(
        CheckedEnvironment::check_declarations(&repeated.declarations,proof::Limits::default()),
        Err(CheckError::InDeclaration {cause,..}) if *cause == CheckError::StepLimit
    ));
    assert!(matches!(
        proof_independent::check_declarations(&repeated.declarations,proof::Limits::default()),
        Err(IndependentProofError::InDeclaration {cause,..}) if *cause == IndependentProofError::StepLimit
    ));
    assert_dual_refusal(repeated);
}

#[test]
fn symbolic_wire_nested_replay_on_bounded_stack() {
    std::thread::Builder::new()
        .stack_size(768 * 1024)
        .spawn(|| {
            let goal = (0..24).fold(P::Equal(T::Var(0), T::Var(0)), |p, _| all(p));
            let evidence = (0..24).fold(E::Refl, |e, _| intro(e));
            let artifact = SymbolicStringArtifact::new(
                vec![req("deep", 0, 0)],
                vec![theorem(0, goal, evidence)],
            )
            .unwrap();
            let bytes = artifact.encode().unwrap();
            assert_eq!(SymbolicStringArtifact::decode(&bytes).unwrap(), artifact);
        })
        .unwrap()
        .join()
        .unwrap();
}
