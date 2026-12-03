//! Explicitly held standalone symbolic String syntax. The ordinary named
//! parser and the production closed-literal route never enable this mode.
//! This is only syntax; the actual binder and typed kernel must check it.

use super::*;

/// The actual ordinary named AST and its original source. Literal locations
/// are collected at the common lexer-delimited atom, including proof terms.
#[derive(Debug)]
pub struct SymbolicStringFile<'src> {
    source: &'src str,
    logic: LogicFile,
    literal_spans: Vec<Span>,
}

impl<'src> SymbolicStringFile<'src> {
    pub fn source(&self) -> &'src str {
        self.source
    }

    pub fn logic(&self) -> &LogicFile {
        &self.logic
    }

    pub fn literal_spans(&self) -> &[Span] {
        &self.literal_spans
    }
}

/// Parse one private theorem and its ordinary proof (no imports or other
/// declarations). Quantifier, type, term and proof syntax all use the common
/// parser. No String sort or term is checked or admitted by this entry point.
pub fn parse(source: &str) -> Result<SymbolicStringFile<'_>, ParseError> {
    if source.len() > closed_string::MAX_HELD_SOURCE_BYTES {
        return Err(ParseError::new(
            Code::LogicTooLarge,
            "held symbolic String source exceeds the byte limit",
            Span::new(0, 0),
        ));
    }
    let mut parser = Parser::new(source)?;
    parser.marker()?;
    parser.held_symbolic_literals = Some(Vec::new());
    let logic = parse_declarations(&mut parser)?;
    if !logic.imports.is_empty()
        || !matches!(
            logic.declarations.as_slice(),
            [
                Declaration::Theorem { public: false, .. },
                Declaration::Proof { .. }
            ]
        )
    {
        return Err(ParseError::new(
            Code::LogicSyntax,
            "expected exactly one private standalone theorem and proof",
            Span::new(0, 0),
        ));
    }
    Ok(SymbolicStringFile {
        source,
        logic,
        literal_spans: parser.held_symbolic_literals.expect("held parser"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_parser_uses_ordinary_quantifiers_proofs_and_decoded_literal_spans() {
        let source = r#"logic
# é
theorem witness() do exists x :: String do x == "é\0" end end
proof witness do witness "\u{e9}\0" do refl end end
"#;
        let file = parse(source).unwrap();
        let [Declaration::Theorem {
            proposition: Term::Exists(binder, body),
            ..
        }, Declaration::Proof {
            term: Proof::Witness(Term::StringLiteral(witness), _),
            ..
        }] = file.logic().declarations.as_slice()
        else {
            panic!("actual named AST expected");
        };
        assert_eq!(binder.ty, Term::Name(vec!["String".into()]));
        let Term::Binary(Binary::Eq, variable, literal) = body.as_ref() else {
            panic!("expected equality")
        };
        assert_eq!(**variable, Term::Name(vec!["x".into()]));
        let Term::StringLiteral(value) = literal.as_ref() else {
            panic!("expected literal")
        };
        assert_eq!(value.decoded(), "é\0");
        assert_eq!(witness.decoded(), value.decoded());
        assert_eq!(file.literal_spans(), &[value.span(), witness.span()]);
        assert_eq!(
            &source[value.span().start as usize..value.span().end as usize],
            r#""é\0""#
        );
        assert_eq!(
            &source[witness.span().start as usize..witness.span().end as usize],
            r#""\u{e9}\0""#
        );
        assert_eq!(
            super::super::parse(source).unwrap_err().code,
            Code::LogicSyntax
        );
    }

    #[test]
    fn held_parser_refuses_wrong_delimiters_interpolation_and_nonisolated_shapes() {
        for literal in [
            r#""${x}""#,
            r#""\u{d800}""#,
            r#""""x""""#,
            r#""unterminated"#,
        ] {
            let source = format!(
                "logic\ntheorem t(x :: String) do x == {literal} end\nproof t do refl end\n"
            );
            assert_eq!(
                parse(&source).unwrap_err().code,
                Code::LogicSyntax,
                "{literal}"
            );
        }
        for source in [
            "logic\nfrom M import value\ntheorem t(x :: String) do x == x end\nproof t do refl end\n",
            "logic\npub theorem t(x :: String) do x == x end\nproof t do refl end\n",
            "logic\ntheorem t(x :: String) do x == x end\n",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }
}
