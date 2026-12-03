//! Dependency-light held source path. Compile the actual compiler name
//! binder and held reference adapter without LLVM or the meshc consumer.

#[path = "../../meshc/src/verify_logic_closed_string.rs"]
mod closed_string;
#[allow(dead_code)]
#[path = "../../meshc/src/verify_logic_model.rs"]
mod model;

use mesh_common::span::Span;
use mesh_diagnostics::Code;
use mesh_parser::logic;
use mesh_verify_core::proof::{
    CheckError, CheckedEnvironment, Declaration, Evidence, Limits, Proposition,
};
use mesh_verify_core::proof_independent::{self, IndependentProofError};

fn file(left: &str, right: &str, proof: &str) -> String {
    format!("logic\ntheorem held() do {left} == {right} end\nproof held do {proof} end\n")
}

fn slice(source: &str, span: Span) -> &str {
    &source[span.start as usize..span.end as usize]
}

#[test]
fn actual_named_parser_binder_and_dual_checkers_agree_on_closed_judgements() {
    for (left, right, expected) in [
        (r#""é""#, r#""\u{e9}""#, true),
        (r#""é""#, r#""e\u{301}""#, false),
        (r#""é\0""#, r#""\u{e9}\0""#, true),
        (r#""é\0""#, r#""e\u{301}\0""#, false),
        (r#""a\0b""#, r#""a\u{0}b""#, true),
        (r#""a\0b""#, r#""a""#, false),
        (r#""""#, r#""""#, true),
        (r#""🎉""#, r#""\u{1f389}""#, true),
    ] {
        let source = file(left, right, "refl");
        let parsed = logic::closed_string::parse(&source).unwrap();
        let prepared = closed_string::prepare(&parsed).unwrap();
        assert_eq!(prepared.source().source().as_bytes(), source.as_bytes());
        assert_eq!(prepared.source().name(), "held");
        assert_eq!(
            slice(&source, prepared.source().theorem_span()),
            format!("theorem held() do {left} == {right} end")
        );
        assert_eq!(
            slice(&source, prepared.proof_span()),
            "proof held do refl end"
        );
        let (a, b) = parsed.operands();
        assert_eq!(slice(&source, a.span()), left);
        assert_eq!(slice(&source, b.span()), right);
        let Declaration::Theorem {
            proposition: Proposition::GroundStringEqual(eq),
            evidence: Evidence::Refl,
            id,
        } = prepared.declaration()
        else {
            panic!("expected actual closed String theorem");
        };
        assert_eq!(
            eq.operands(),
            (a.decoded().as_bytes(), b.decoded().as_bytes())
        );
        let declarations = std::slice::from_ref(prepared.declaration());
        let primary = CheckedEnvironment::check_declarations(declarations, Limits::default());
        let independent = proof_independent::check_declarations(declarations, Limits::default());
        if expected {
            assert!(primary.is_ok(), "{source}");
            assert_eq!(independent, Ok(()), "{source}");
        } else {
            assert_eq!(
                primary.err(),
                Some(CheckError::InDeclaration {
                    id: *id,
                    cause: Box::new(CheckError::GoalMismatch)
                }),
                "{source}"
            );
            assert_eq!(
                independent,
                Err(IndependentProofError::InDeclaration {
                    id: *id,
                    cause: Box::new(IndependentProofError::GoalMismatch)
                }),
                "{source}"
            );
        }
        assert_eq!(prepared.check_native().is_ok(), expected, "{source}");
        // The production dispatcher still rejects this exact file at syntax,
        // before inventory, resolver, or either proof authority.
        let production_error = logic::parse(&source).unwrap_err();
        assert_eq!(production_error.code, Code::LogicSyntax);
        assert_eq!(
            production_error.span.start as usize,
            source.find('"').unwrap()
        );
        assert_eq!(slice(&source, production_error.span), "\"");
        assert_eq!(
            logic::parse_body(source.strip_prefix("logic\n").unwrap())
                .unwrap_err()
                .code,
            Code::LogicSyntax
        );
    }
}

#[test]
fn reference_rendering_is_exact_typed_scalar_encoding_not_raw_source() {
    let source = file(r#""é\0🎉""#, r#""\u{e9}\u{0}\u{1f389}""#, "refl");
    let parsed = logic::closed_string::parse(&source).unwrap();
    let prepared = closed_string::prepare(&parsed).unwrap();
    prepared.check_native().unwrap();
    let (lean, symbol) = prepared.render_reference().unwrap();
    let operand = "(_root_.String.ofList [_root_.Char.ofNat 233, _root_.Char.ofNat 0, _root_.Char.ofNat 127881])";
    assert_eq!(symbol, model::declaration_symbol(model::DeclId(0)));
    assert_eq!(
        lean,
        format!("theorem {symbol} : ({operand} = {operand}) := by\n  rfl\n")
    );
    let source = file(r#""é""#, r#""e\u{301}""#, "refl");
    let parsed = logic::closed_string::parse(&source).unwrap();
    let prepared = closed_string::prepare(&parsed).unwrap();
    assert!(prepared.check_native().is_err());
    let (lean, _) = prepared.render_reference().unwrap();
    assert!(lean.contains("(_root_.String.ofList [_root_.Char.ofNat 233]) = (_root_.String.ofList [_root_.Char.ofNat 101, _root_.Char.ofNat 769])"));
    let source = file(
        r#""\u{d7ff}\u{e000}\u{10ffff}""#,
        r#""\u{d7ff}\u{e000}\u{10ffff}""#,
        "refl",
    );
    let parsed = logic::closed_string::parse(&source).unwrap();
    let prepared = closed_string::prepare(&parsed).unwrap();
    let (lean, _) = prepared.render_reference().unwrap();
    assert!(lean
        .contains("_root_.Char.ofNat 55295, _root_.Char.ofNat 57344, _root_.Char.ofNat 1114111"));
    let source = file(
        r#""quote \" newline \n --""#,
        r#""quote \" newline \n --""#,
        "refl",
    );
    let parsed = logic::closed_string::parse(&source).unwrap();
    let (lean, _) = closed_string::prepare(&parsed)
        .unwrap()
        .render_reference()
        .unwrap();
    assert!(!lean.contains("quote"));
    assert!(!lean.contains("--"));
    assert!(lean.contains("_root_.Char.ofNat 34"));
    assert!(lean.contains("_root_.Char.ofNat 10"));
}

#[test]
fn held_syntax_refuses_mixed_nonliteral_and_extra_dispatch_grammar() {
    for (left, right) in [
        ("1", r#""1""#),
        (r#""1""#, "1"),
        ("value", r#""x""#),
        (r#"f("x")"#, r#""x""#),
        // Authentic remaining T2.1.3 constructor/error spellings are not
        // part of the closed equality fragment.
        (r#"Err("literal missing")"#, r#"Err("literal missing")"#),
        (
            r#"CapturedText("<email:abc>")"#,
            r#"CapturedText("<email:abc>")"#,
        ),
        (
            r#"Err("until requires a literal")"#,
            r#"Err("until requires a literal")"#,
        ),
        (r#""x" + "y""#, r#""xy""#),
        (r#""x""#, r#""x" && true"#),
        (r#""""heredoc""""#, r#""x""#),
        (r#""${x}""#, r#""x""#),
        (r##""#{x}""##, r#""x""#),
        (r#""\q""#, r#""x""#),
        (r#""\u{d800}""#, r#""x""#),
        (r#""\u{110000}""#, r#""x""#),
        ("\"unterminated", r#""x""#),
    ] {
        let source = file(left, right, "refl");
        assert!(logic::closed_string::parse(&source).is_err(), "{source}");
        assert!(logic::parse(&source).is_err(), "{source}");
    }

    let good = file(r#""x""#, r#""x""#, "refl");
    for source in [
        good.replace("==", "!="),
        good.replace("==", "="),
        good.replace("held()", "held(a :: Nat)"),
        good.replace("theorem", "pub theorem"),
        good.replace("logic\n", "logic\nfrom M import F\n"),
        good.replace("proof held do refl end", ""),
        format!("{good}theorem another() do true end\n"),
        format!("{good}proof held do refl end\n"),
    ] {
        assert!(logic::closed_string::parse(&source).is_err(), "{source}");
        assert!(logic::parse(&source).is_err(), "{source}");
    }
    for proof in ["goal", "exact unknown", "exact true", "intro x do refl end"] {
        let source = file(r#""x""#, r#""x""#, proof);
        let parsed = logic::closed_string::parse(&source).unwrap();
        assert!(closed_string::prepare(&parsed).is_err(), "{source}");
    }
    let source = good.replace("proof held", "proof other");
    let parsed = logic::closed_string::parse(&source).unwrap();
    let err = closed_string::prepare(&parsed).err().unwrap();
    assert!(err.contains("proof has no theorem named `other`"));
}

#[test]
fn held_preparation_retains_exact_source_not_only_decoded_semantics() {
    let original = file(r#""é""#, r#""é""#, "refl");
    let respelled = file(r#""\u{e9}""#, r#""é""#, "refl");
    let parsed_original = logic::closed_string::parse(&original).unwrap();
    let parsed_respelled = logic::closed_string::parse(&respelled).unwrap();
    let a = closed_string::prepare(&parsed_original).unwrap();
    let b = closed_string::prepare(&parsed_respelled).unwrap();
    a.check_native().unwrap();
    b.check_native().unwrap();
    assert_eq!(a.declaration(), b.declaration());
    // Codepoint identity is not a substitute for exact source identity.
    // The adapter retains both original spellings and their ranges and never
    // manufactures a project/requirement digest from the local declaration.
    assert_ne!(
        a.source().source().as_bytes(),
        b.source().source().as_bytes()
    );
    assert_ne!(
        a.source().operands().0.span(),
        b.source().operands().0.span()
    );
    let renamed = original.replace("theorem held", "theorem other");
    let parsed = logic::closed_string::parse(&renamed).unwrap();
    assert!(closed_string::prepare(&parsed).is_err());
}

#[test]
fn actual_ordinary_binder_proof_association_and_symbol_are_unchanged() {
    use std::collections::BTreeSet;
    let ordinary =
        logic::parse("logic\ntheorem held() do 1 == 1 end\nproof held do refl end").unwrap();
    let plan = model::bind(&ordinary.declarations, &BTreeSet::new(), || {
        Ok(model::ImportBindings::default())
    })
    .unwrap();
    let [decl] = plan.declarations.as_slice() else {
        panic!("one decoded theorem")
    };
    assert_eq!(decl.name, "held");
    assert_eq!(model::declaration_symbol(decl.id), "mesh_logic_decl_0");
    assert!(matches!(
        decl.kind,
        model::BoundDeclarationKind::Theorem {
            proof: model::BoundProof::Refl,
            ..
        }
    ));
    let wrong =
        logic::parse("logic\ntheorem held() do 1 == 1 end\nproof other do refl end").unwrap();
    assert!(model::bind(&wrong.declarations, &BTreeSet::new(), || Ok(
        model::ImportBindings::default()
    ))
    .unwrap_err()
    .contains("proof has no theorem named `other`"));
}

#[test]
fn source_operand_and_reference_limits_fail_closed() {
    let huge_source = " ".repeat(logic::closed_string::MAX_HELD_SOURCE_BYTES + 1);
    assert_eq!(
        logic::closed_string::parse(&huge_source).unwrap_err().code,
        Code::LogicTooLarge
    );
    let literal = format!(
        "\"{}\"",
        "a".repeat(mesh_verify_core::ground_literal::MAX_GROUND_STRING_BYTES + 1)
    );
    let source = file(&literal, &literal, "refl");
    let parsed = logic::closed_string::parse(&source).unwrap();
    assert!(closed_string::prepare(&parsed).is_err());
    let literal = format!("\"{}\"", "é".repeat(257));
    let source = file(&literal, &literal, "refl");
    let parsed = logic::closed_string::parse(&source).unwrap();
    let prepared = closed_string::prepare(&parsed).unwrap();
    prepared.check_native().unwrap();
    assert!(prepared.render_reference().is_err());
}

#[path = "../../meshc/src/verify_logic_string_render.rs"]
mod string_render;

#[test]
fn actual_logic_ast_and_binder_hold_closed_proposition_outside_general_terms() {
    use logic::{Binary, Binder, Declaration as SyntaxDecl, Proof, Term};
    use std::collections::BTreeSet;
    let source = file(r#""é\0""#, r#""\u{e9}\u{0}""#, "refl");
    let parsed = logic::closed_string::parse(&source).unwrap();
    let [SyntaxDecl::Theorem {
        proposition: Term::ClosedStringEqual(eq),
        ..
    }, SyntaxDecl::Proof {
        term: Proof::Refl, ..
    }] = parsed.logic().declarations.as_slice()
    else {
        panic!("expected actual named theorem and proof AST")
    };
    assert_eq!(eq.operands().0.decoded(), "é\0");
    let plan = model::bind(&parsed.logic().declarations, &BTreeSet::new(), || {
        Ok(model::ImportBindings::default())
    })
    .unwrap();
    let [bound] = plan.declarations.as_slice() else {
        panic!("expected one typed theorem")
    };
    let model::BoundDeclarationKind::ClosedStringTheorem {
        equality,
        proof_index,
        proof_span,
    } = &bound.kind
    else {
        panic!("expected actual bound closed String proposition")
    };
    assert_eq!(*proof_index, 1);
    assert_eq!(*proof_span, model_span(parsed.proof()));
    assert_eq!(equality.operands(), ("é\0".as_bytes(), "é\0".as_bytes()));

    // Even manually assembled ASTs cannot turn the special proposition
    // into a general logic expression or exported proof value.
    let rejects = |declarations: &[SyntaxDecl]| {
        assert!(model::bind(declarations, &BTreeSet::new(), || Ok(
            model::ImportBindings::default()
        ))
        .is_err());
    };
    for mutation in 0..4 {
        let mut declarations = parsed.logic().declarations.clone();
        let SyntaxDecl::Theorem {
            public,
            params,
            proposition,
            ..
        } = &mut declarations[0]
        else {
            unreachable!()
        };
        match mutation {
            0 => *public = true,
            1 => params.push(Binder {
                name: "n".into(),
                ty: Term::Name(vec!["Nat".into()]),
            }),
            2 => {
                *proposition = Term::Binary(
                    Binary::And,
                    Box::new(proposition.clone()),
                    Box::new(Term::Bool(true)),
                )
            }
            _ => {
                let statement = proposition.clone();
                declarations[1] = SyntaxDecl::Proof {
                    name: parsed.name().into(),
                    term: Proof::Exact(statement),
                    span: model_span(parsed.proof()),
                };
            }
        }
        rejects(&declarations);
    }
    let mut declarations = parsed.logic().declarations.clone();
    declarations.extend(
        logic::parse("logic\ntheorem other() do 1 == 1 end\nproof other do refl end")
            .unwrap()
            .declarations,
    );
    rejects(&declarations);
    assert!(logic::parse(&source).is_err());
    assert!(logic::parse_body(source.strip_prefix("logic\n").unwrap()).is_err());
}

fn model_span(proof: &logic::Declaration) -> Span {
    let logic::Declaration::Proof { span, .. } = proof else {
        panic!("expected proof")
    };
    *span
}
