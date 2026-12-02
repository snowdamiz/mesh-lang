//! Test-only syntax boundary for exact, ordinary double-quoted String terms.
//! No production Term variant, grammar admission, decoding or proof meaning.

use super::*;

#[derive(Debug, PartialEq, Eq)]
struct QuotedStringLiteral<'src> {
    // The original, validated spelling, not the decoded String value.
    escaped_content: &'src str,
    span: Span,
    content_span: Span,
}

fn quoted_string_literal<'src>(
    parser: &mut Parser<'src>,
) -> Result<QuotedStringLiteral<'src>, ParseError> {
    let opening = parser.current.span;
    if !parser.at(TokenKind::StringStart) || parser.text() != "\"" {
        return Err(parser.error("expected an ordinary double-quoted string literal"));
    }
    parser.advance();

    // Ordinary Mesh lexing emits one content token (or none) for a
    // non-interpolated string. The next token must close the literal.
    let content_span = if parser.at(TokenKind::StringContent) {
        let span = parser.current.span;
        parser.advance();
        span
    } else {
        Span::new(opening.end, opening.end)
    };
    if !parser.at(TokenKind::StringEnd) {
        return Err(parser.error("expected a closing quote without interpolation"));
    }
    let span = Span::new(opening.start, parser.current.span.end);
    parser.advance();

    // Delegate escape validation to the ordinary expression parser, including
    // Unicode scalar validation. Only pass the exact lexer-delimited literal,
    // not the remaining logic source. Do not implement a second escape grammar.
    let spelling = &parser.source[span.start as usize..span.end as usize];
    let ordinary = crate::parse_expr(spelling);
    if let Some(error) = ordinary.errors().first() {
        return Err(ParseError::new(
            Code::LogicSyntax,
            error.message.clone(),
            Span::new(span.start + error.span.start, span.start + error.span.end),
        ));
    }
    Ok(QuotedStringLiteral {
        escaped_content: &parser.source[content_span.start as usize..content_span.end as usize],
        span,
        content_span,
    })
}

#[test]
fn preserves_exact_spelling_spans_and_next_token() {
    for content in [
        "",
        "literal missing",
        "incomplete lexeme before following literal",
        "hole did not match",
        "expected quote",
        "unclosed quote",
        "expected JSON object or array",
        "unclosed JSON",
        "until requires a literal",
        "<email>",
        "<email:abc>",
        "<private_key>",
        "<unknown:abc>",
        "<user:~0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef>",
        "<",
        ">",
        ":",
        "é",
        r"\u{e9}",
        r"\\",
        r#"\""#,
        r#"\n\r\t\0\\\"\$\#\u{1F389}"#,
        r"\${literal}\#{literal}",
        "raw\nnewline",
    ] {
        // Include non-ASCII text before the literal to test byte, rather
        // than character, offsets. The following ')' must remain unconsumed.
        let prefix = "# é\nErr(";
        let source = format!("{prefix}\"{content}\")");
        let mut parser = Parser::new(&source).unwrap();
        parser.newlines();
        assert_eq!(parser.text(), "Err");
        parser.advance();
        parser.expect(TokenKind::LParen, "(").unwrap();

        let literal = quoted_string_literal(&mut parser).unwrap();
        let start = prefix.len() as u32;
        let end = start + content.len() as u32 + 2;
        assert_eq!(
            literal,
            QuotedStringLiteral {
                escaped_content: content,
                span: Span::new(start, end),
                content_span: Span::new(start + 1, end - 1),
            }
        );
        assert_eq!(
            &source[literal.span.start as usize..literal.span.end as usize],
            format!("\"{content}\"")
        );
        assert!(parser.at(TokenKind::RParen));
        assert_eq!(parser.current.span, Span::new(end, end + 1));
        parser.advance();
        assert!(parser.at(TokenKind::Eof));
    }
}

#[test]
fn reports_ordinary_escape_errors_at_absolute_byte_spans() {
    for spelling in [
        r#""bad\q""#,
        r#""é\💡""#,
        r#""\u{}""#,
        r#""\u{d800}""#,
        r#""\u{110000}""#,
        r#""\u{1234567}""#,
        r#""\u{xyz}""#,
        r#""\u{123""#,
    ] {
        let prefix = "# é\n";
        let source = format!("{prefix}{spelling}");
        let ordinary = crate::parse_expr(spelling);
        let expected = ordinary.errors().first().expect("ordinary invalid escape");
        let mut parser = Parser::new(&source).unwrap();
        parser.newlines();
        let error = quoted_string_literal(&mut parser).unwrap_err();
        assert_eq!(error.code, Code::LogicSyntax);
        assert_eq!(error.message, expected.message);
        assert_eq!(
            error.span,
            Span::new(
                prefix.len() as u32 + expected.span.start,
                prefix.len() as u32 + expected.span.end
            )
        );
    }
}

#[test]
fn rejects_non_literal_delimiters_interpolation_and_unclosed_strings() {
    for (source, offending) in [
        ("name", "name"),
        (r#""""heredoc""""#, r#"""""#),
        (r#""${value}""#, "${"),
        (r#""prefix #{value}""#, "#{"),
        (r#""\\${value}""#, "${"),
        (r#""\\#{value}""#, "#{"),
        ("\"unterminated", ""),
        ("\"dangling\\", ""),
    ] {
        let mut parser = Parser::new(source).unwrap();
        let error = quoted_string_literal(&mut parser).unwrap_err();
        assert_eq!(error.code, Code::LogicSyntax, "{source}");
        assert_eq!(
            &source[error.span.start as usize..error.span.end as usize],
            offending,
            "{source}"
        );
    }
}

#[test]
fn production_named_grammar_still_rejects_string_terms_before_binding() {
    // These are syntax probes only, not requirements, and must never become
    // inventory entries or be handed to resolution/proof checking.
    for body in [
        r#"theorem probe() do Err("literal missing") end"#,
        r#"theorem probe() do CapturedText("<email:abc>") end"#,
        r#"fn probe() -> Int do "é" end"#,
        r#"proof probe do exact "unclosed JSON" end"#,
        r#"from M import F<"x">
theorem probe() do true end"#,
        r#"theorem probe(x :: "x") do true end"#,
        r#"theorem probe() do match x do "x" -> true end end"#,
        r#"theorem probe() do "bad\q" end"#,
        r#"theorem probe() do "${x}" end"#,
        r#"theorem probe() do """x""" end"#,
    ] {
        for (source, parsed) in [
            (body.to_owned(), parse_body(body)),
            (format!("logic\n{body}"), parse(&format!("logic\n{body}"))),
        ] {
            let error = parsed.unwrap_err();
            assert_eq!(error.code, Code::LogicSyntax, "{source}: {error}");
            assert_eq!(error.span.start as usize, source.find('"').unwrap());
            assert!(
                matches!(
                    &source[error.span.start as usize..error.span.end as usize],
                    "\"" | "\"\"\""
                ),
                "{source}: {error}"
            );
        }
    }
}
