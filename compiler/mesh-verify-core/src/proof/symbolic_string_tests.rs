use super::*;
use crate::proof_independent::{self, IndependentProofError};
use Evidence as E;
use Proposition as P;
use Term as T;

fn b<T>(value: T) -> Box<T> {
    Box::new(value)
}

fn literal(bytes: &[u8]) -> T {
    T::StringLiteral(StringLiteral::from_bytes(bytes).unwrap())
}

fn text(value: &str) -> T {
    T::StringLiteral(StringLiteral::from_value(StringValue::from_str(value)).unwrap())
}

fn all(sort: Sort, body: P) -> P {
    P::Forall(sort, b(body))
}

fn eq(left: T, right: T) -> P {
    P::Equal(left, right)
}

fn intro(evidence: E) -> E {
    E::ForallIntro(b(evidence))
}

fn id(ordinal: u32) -> DeclarationId {
    DeclarationId {
        module: [7; 32],
        ordinal,
    }
}

fn theorem(ordinal: u32, proposition: P, evidence: E) -> Declaration {
    Declaration::Theorem {
        id: id(ordinal),
        proposition,
        evidence,
    }
}

fn check_both(declarations: &[Declaration], limits: Limits, expected: bool) {
    let primary = CheckedEnvironment::check_declarations(declarations, limits);
    let independent = proof_independent::check_declarations(declarations, limits);
    assert_eq!(primary.is_ok(), expected, "primary: {:?}", primary.err());
    assert_eq!(
        independent.is_ok(),
        expected,
        "independent: {independent:?}"
    );
}

fn check(goal: P, proof: E, expected: bool) {
    check_both(&[theorem(0, goal, proof)], Limits::default(), expected)
}

#[test]
fn symbolic_string_literals_and_universal_reflexivity_are_typed() {
    check(
        all(Sort::String, eq(T::Var(0), T::Var(0))),
        intro(E::Refl),
        true,
    );
    for (left, right, equal) in [
        ("", "", true),
        ("é\0🎉", "é\0🎉", true),
        ("é", "e\u{301}", false),
        ("a\0b", "a\0", false),
        (
            "\u{d7ff}\u{e000}\u{10ffff}",
            "\u{d7ff}\u{e000}\u{10ffff}",
            true,
        ),
        ("A", "a", false),
    ] {
        let a = text(left);
        let b = literal(right.as_bytes());
        let actual = GroundValue::try_from(&a).unwrap();
        assert_eq!(actual.sort(), crate::ground_literal::GroundSort::String);
        assert_eq!(
            actual.checked_eq(GroundValue::try_from(&b).unwrap()),
            Ok(equal)
        );
        check(eq(a, b), E::Refl, equal);
    }
    // Different variables have the same sort, not the same identity.
    check(
        all(Sort::String, all(Sort::String, eq(T::Var(0), T::Var(1)))),
        intro(intro(E::Refl)),
        false,
    );
    check(
        all(Sort::String, all(Sort::String, eq(T::Var(0), T::Var(0)))),
        intro(intro(E::Refl)),
        true,
    );
}

#[test]
fn symbolic_string_instantiation_preserves_outer_and_nested_binder_identity() {
    let universal_body = all(Sort::Bool, eq(T::Var(0), T::Var(0)));
    let universal = theorem(
        0,
        all(Sort::String, universal_body.clone()),
        intro(intro(E::Refl)),
    );
    let literal = text("é\0");
    let closed = theorem(
        1,
        all(Sort::Bool, eq(literal.clone(), literal.clone())),
        E::Instantiate {
            sort: Sort::String,
            body: universal_body,
            universal: b(E::Theorem(id(0))),
            witness: literal.clone(),
        },
    );
    let open = |body| {
        theorem(
            2,
            all(Sort::String, all(Sort::Bool, eq(T::Var(0), T::Var(0)))),
            intro(E::Instantiate {
                sort: Sort::String,
                body,
                universal: b(E::Theorem(id(0))),
                witness: T::Var(0),
            }),
        )
    };
    let correct = open(all(Sort::Bool, eq(T::Var(1), T::Var(1))));
    check_both(
        &[universal.clone(), closed, correct],
        Limits::default(),
        true,
    );
    // The outer witness is not the bound variable of the appealed theorem.
    // Merely getting the same instantiated goal cannot justify the annotation.
    let forged = open(all(Sort::Bool, eq(T::Var(0), T::Var(0))));
    check_both(&[universal, forged], Limits::default(), false);

    check(
        all(
            Sort::String,
            P::Exists(Sort::String, b(eq(T::Var(1), T::Var(0)))),
        ),
        intro(E::ExistsIntro {
            witness: T::Var(0),
            evidence: b(E::Refl),
        }),
        true,
    );
    check(
        P::Exists(Sort::String, b(eq(T::Var(0), literal))),
        E::ExistsIntro {
            witness: T::Int(0),
            evidence: b(E::Refl),
        },
        false,
    );
}

#[test]
fn symbolic_string_transport_and_assumption_weakening_use_existing_rules() {
    let premise = eq(T::Var(0), T::Var(1));
    let goal = all(
        Sort::String,
        all(
            Sort::String,
            P::Implies(b(premise), b(eq(T::Var(1), T::Var(0)))),
        ),
    );
    let proof = |equality| {
        intro(intro(E::ImpliesIntro(b(E::Transport {
            sort: Sort::String,
            from: T::Var(0),
            to: T::Var(1),
            predicate: eq(T::Var(2), T::Var(0)),
            equality: b(equality),
            evidence: b(E::Refl),
        }))))
    };
    check(goal.clone(), proof(E::Assumption(0)), true);
    check(goal.clone(), proof(E::Assumption(1)), false);
    check(goal, proof(E::Refl), false);

    // Premise formed before the Bool and String binders keeps its own
    // nested quantifier, and must survive both Boolean specializations.
    let premise = all(Sort::String, eq(T::Var(0), T::Var(0)));
    let goal = all(
        Sort::String,
        P::Implies(
            b(premise),
            b(all(Sort::Bool, all(Sort::String, eq(T::Var(0), T::Var(0))))),
        ),
    );
    check(
        goal,
        intro(E::ImpliesIntro(b(intro(E::BoolCases {
            variable: 1,
            on_false: b(E::Assumption(0)),
            on_true: b(E::Assumption(0)),
        })))),
        true,
    );
}

#[test]
fn symbolic_string_definitions_and_conditionals_are_not_scalar_operations() {
    let value = text("é\0");
    let definition = Declaration::Definition {
        id: id(0),
        sort: Sort::String,
        body: value.clone(),
    };
    let goal = theorem(1, eq(T::Definition(id(0)), value.clone()), E::Refl);
    check_both(&[definition, goal], Limits::default(), true);
    let selected = T::If(b(T::Var(0)), b(value.clone()), b(T::Var(1)));
    check(
        all(
            Sort::Bool,
            all(Sort::String, eq(selected.clone(), selected)),
        ),
        intro(intro(E::BoolCases {
            variable: 0,
            on_false: b(E::Refl),
            on_true: b(E::Refl),
        })),
        true,
    );
    let mixed = T::If(b(T::Bool(true)), b(value.clone()), b(T::Int(0)));
    check(eq(mixed.clone(), mixed), E::Refl, false);
    for other in [T::Int(0), T::Nat(0), T::Bool(false)] {
        check(eq(value.clone(), other.clone()), E::Refl, false);
        check(eq(other, value.clone()), E::Refl, false);
    }
    for op in [UnaryOp::Neg, UnaryOp::Not] {
        let t = T::Unary(op, b(value.clone()));
        check(eq(t.clone(), t), E::Refl, false);
    }
    for op in [
        BinaryOp::Eq,
        BinaryOp::NotEq,
        BinaryOp::And,
        BinaryOp::Or,
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::Lt,
        BinaryOp::Gt,
        BinaryOp::LtEq,
        BinaryOp::GtEq,
    ] {
        let t = T::Binary(op, b(value.clone()), b(value.clone()));
        check(eq(t.clone(), t), E::Refl, false);
    }
    check_both(
        &[Declaration::Definition {
            id: id(0),
            sort: Sort::Int,
            body: value,
        }],
        Limits::default(),
        false,
    );
    check(
        all(Sort::String, eq(T::Var(0), T::Var(0))),
        intro(E::BoolCases {
            variable: 0,
            on_false: b(E::Refl),
            on_true: b(E::Refl),
        }),
        false,
    );
}

#[test]
fn symbolic_string_invalid_literals_and_scope_fail_in_each_checker() {
    for raw in [
        &[0x80][..],
        &[0xc0, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf4, 0x90, 0x80, 0x80],
        &[0xe2, 0x82],
    ] {
        let value = literal(raw);
        assert!(GroundValue::try_from(&value).is_err());
        let decl = theorem(0, eq(value.clone(), value), E::Refl);
        assert!(
            matches!(CheckedEnvironment::check_declarations(std::slice::from_ref(&decl), Limits::default()).err(),
            Some(CheckError::InDeclaration { cause, .. }) if *cause == CheckError::InvalidGroundString)
        );
        assert!(
            matches!(proof_independent::check_declarations(&[decl], Limits::default()),
            Err(IndependentProofError::InDeclaration { cause, .. }) if *cause == IndependentProofError::InvalidGroundString)
        );
    }
    let bad = theorem(
        0,
        all(Sort::String, eq(T::Var(1), T::Var(1))),
        intro(E::Refl),
    );
    assert!(
        matches!(CheckedEnvironment::check_declarations(std::slice::from_ref(&bad), Limits::default()).err(),
        Some(CheckError::InDeclaration { cause, .. }) if *cause == CheckError::UnboundVariable(1))
    );
    assert!(
        matches!(proof_independent::check_declarations(&[bad], Limits::default()),
        Err(IndependentProofError::InDeclaration { cause, .. }) if *cause == IndependentProofError::UnboundVariable(1))
    );
    assert_eq!(
        StringLiteral::from_bytes(&vec![
            b'a';
            crate::ground_literal::MAX_GROUND_STRING_BYTES + 1
        ]),
        Err(crate::ground_literal::GroundStringInputError::TooLarge)
    );
}

#[test]
fn symbolic_string_literal_work_is_cumulative_and_depth_bounded() {
    let bytes = vec![b'a'; crate::ground_literal::MAX_GROUND_STRING_BYTES];
    let value = literal(&bytes);
    let one = theorem(0, eq(value.clone(), value.clone()), E::Refl);
    check_both(std::slice::from_ref(&one), Limits::default(), true);
    let limits = Limits {
        steps: 40_000,
        depth: MAX_DEPTH,
    };
    check_both(std::slice::from_ref(&one), limits, false);
    let many = (0..3)
        .map(|i| theorem(i, eq(value.clone(), value.clone()), E::Refl))
        .collect::<Vec<_>>();
    let primary = CheckedEnvironment::check_declarations(&many, Limits::default()).err();
    let independent = proof_independent::check_declarations(&many, Limits::default());
    assert!(
        matches!(primary, Some(CheckError::InDeclaration { cause, .. }) if *cause == CheckError::StepLimit)
    );
    assert!(
        matches!(independent, Err(IndependentProofError::InDeclaration { cause, .. }) if *cause == IndependentProofError::StepLimit)
    );
    // Reusing one checked String definition must not turn repeated
    // literal equality into unmetered arena-handle or Arc comparisons.
    let mut reused = vec![Declaration::Definition {
        id: id(0),
        sort: Sort::String,
        body: literal(&vec![b'b'; 4096]),
    }];
    reused.extend(
        (1..=3).map(|i| theorem(i, eq(T::Definition(id(0)), T::Definition(id(0))), E::Refl)),
    );
    check_both(&reused, Limits::default(), true);
    check_both(
        &reused,
        Limits {
            steps: 30_000,
            depth: MAX_DEPTH,
        },
        false,
    );

    std::thread::Builder::new()
        .stack_size(768 * 1024)
        .spawn(|| {
            let depth = 24;
            let goal = (0..depth).fold(eq(T::Var(0), T::Var(0)), |body, _| all(Sort::String, body));
            let proof = (0..depth).fold(E::Refl, |proof, _| intro(proof));
            let nested = theorem(0, goal, proof);
            check_both(std::slice::from_ref(&nested), Limits::default(), true);
            check_both(
                &[nested],
                Limits {
                    steps: 100_000,
                    depth: 16,
                },
                false,
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
