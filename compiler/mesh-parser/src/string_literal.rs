//! Ordinary quoted literal decoding, shared with MIR lowering.
//!
//! This is not a named-logic grammar or proof admission path.

use crate::{parse_expr, ParseError, SyntaxKind};

#[derive(Debug, Clone, PartialEq)]
pub enum QuotedStringError {
    TooLarge,
    Syntax(ParseError),
    NotExactLiteral,
}

/// Decode exactly one ordinary, non-interpolated double-quoted literal.
/// No leading/trailing trivia, heredoc, interpolation, or other expression
/// is admitted. Ordinary parser diagnostics, including invalid escape
/// diagnostics, are retained. The output is the decoded UTF-8 spelling
/// (never normalized, dedented, or case folded).
pub fn decode_quoted_string(source: &str) -> Result<String, QuotedStringError> {
    use SyntaxKind::{STRING_CONTENT, STRING_END, STRING_EXPR, STRING_START};

    if u32::try_from(source.len()).is_err() {
        return Err(QuotedStringError::TooLarge);
    }
    let parsed = parse_expr(source);
    if let Some(error) = parsed.errors().first() {
        return Err(QuotedStringError::Syntax(error.clone()));
    }
    let root = parsed.syntax();
    let mut nodes = root.children();
    let node = nodes.next().ok_or(QuotedStringError::NotExactLiteral)?;
    if node.kind() != STRING_EXPR || nodes.next().is_some() {
        return Err(QuotedStringError::NotExactLiteral);
    }
    // parse_expr intentionally recovers/consumes trailing input. Require the
    // literal's actual token ranges to cover the entire input instead.
    let mut children = node.children_with_tokens();
    let opening = children
        .next()
        .and_then(|child| child.into_token())
        .filter(|token| {
            token.kind() == STRING_START
                && token.text() == "\""
                && u32::from(token.text_range().start()) == 0
        })
        .ok_or(QuotedStringError::NotExactLiteral)?;
    let next = children
        .next()
        .and_then(|child| child.into_token())
        .ok_or(QuotedStringError::NotExactLiteral)?;
    let (content, closing) = if next.kind() == STRING_CONTENT
        && next.text_range().start() == opening.text_range().end()
    {
        let closing = children
            .next()
            .and_then(|child| child.into_token())
            .filter(|token| token.text_range().start() == next.text_range().end())
            .ok_or(QuotedStringError::NotExactLiteral)?;
        (Some(next), closing)
    } else if next.text_range().start() == opening.text_range().end() {
        (None, next)
    } else {
        return Err(QuotedStringError::NotExactLiteral);
    };
    if closing.kind() != STRING_END
        || closing.text() != "\""
        || u32::from(closing.text_range().end()) as usize != source.len()
        || children.next().is_some()
    {
        return Err(QuotedStringError::NotExactLiteral);
    }

    Ok(content.map_or_else(String::new, |token| {
        unescape_string_for_lowering(token.text())
    }))
}

/// Process escape sequences in a raw string token, converting `\"` → `"`,
/// `\\` → `\`, `\n` → newline, `\t` → tab, `\r` → carriage return, and
/// `\0` → null. Any other `\X` sequence passes through `X` literally.
///
/// Historical lowering helper, not a checked input boundary. It retains
/// the behavior of lowering raw lexer tokens (including legacy patterns).
/// It may panic for malformed content. For untrusted literal source use
/// [decode_quoted_string], which checks complete ordinary expression admission.
#[doc(hidden)]
pub fn unescape_string_for_lowering(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            result.push(c);
            continue;
        }
        // The lexer ends no string content with a lone backslash, and the
        // parser admits only the escapes below (`\$` and `\#` are the
        // character itself).
        match chars.next().expect("a backslash escapes a character") {
            'n' => result.push('\n'),
            't' => result.push('\t'),
            'r' => result.push('\r'),
            '0' => result.push('\0'),
            // `\u{1F389}`.
            'u' => {
                let rest = chars.as_str();
                let (digits, _) = rest
                    .strip_prefix('{')
                    .and_then(|r| r.split_once('}'))
                    .expect("the parser admits only a well-formed unicode escape");
                result.extend(
                    u32::from_str_radix(digits, 16)
                        .ok()
                        .and_then(char::from_u32),
                );
                for _ in 0..digits.len() + 2 {
                    chars.next();
                }
            }
            other => result.push(other),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_verify_core::ground_literal::{GroundValue, StringValue};

    #[test]
    fn ordinary_spelling_decodes_to_exact_typed_ground_values() {
        for (spelling, expected) in [
            (r#""""#, ""),
            (r#""literal missing""#, "literal missing"),
            (r#""<email:abc>""#, "<email:abc>"),
            (
                r#""<user:~0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef>""#,
                "<user:~0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef>",
            ),
            (r#""é""#, "é"),
            (r#""\u{e9}""#, "é"),
            (r#""\u{0000E9}""#, "é"),
            (r#""\u{+e9}""#, "é"), // existing parser/lowering accept the radix sign
            (r#""\u{10FFFF}""#, "\u{10ffff}"),
            (r#""\u{1F389}""#, "🎉"),
            (
                r#""\u{41}\u{D7FF}\u{E000}\u{0}\u{10FFFF}""#,
                "A\u{d7ff}\u{e000}\0\u{10ffff}",
            ),
            (
                r#""a\nb\tc\rd\0e\\f\"g\$h\#i\u{1F389}""#,
                "a\nb\tc\rd\0e\\f\"g$h#i🎉",
            ),
            (r#""\${value}\#{value}""#, "${value}#{value}"),
            (r#""\\\"""#, "\\\""),
            ("\"a\r\nb\"", "a\r\nb"),
            ("\"\0\"", "\0"),
        ] {
            let decoded = decode_quoted_string(spelling).unwrap();
            assert_eq!(decoded.as_bytes(), expected.as_bytes(), "{spelling}");
            let actual = GroundValue::String(StringValue::from_utf8(decoded.as_bytes()).unwrap());
            let expected = GroundValue::String(StringValue::from_str(expected));
            assert_eq!(actual.checked_eq(expected), Ok(true), "{spelling}");
        }
        let composed = decode_quoted_string(r#""\u{e9}""#).unwrap();
        let decomposed = decode_quoted_string(r#""e\u{301}""#).unwrap();
        let a = GroundValue::String(StringValue::from_str(&composed));
        let b = GroundValue::String(StringValue::from_str(&decomposed));
        assert_eq!(a.checked_eq(b), Ok(false));
        assert!(a.checked_eq(GroundValue::Int(233)).is_err());
    }

    #[test]
    fn ordinary_decoded_literals_reach_both_closed_proof_checkers_only_in_tests() {
        use mesh_verify_core::ground_literal::GroundStringEquality;
        use mesh_verify_core::proof::{
            CheckedEnvironment, Declaration, DeclarationId, Evidence, Limits, Proposition,
        };

        for (left, right, expected) in [
            (r#""é""#, r#""\u{e9}""#, true),
            (r#""é""#, r#""e\u{301}""#, false),
            (r#""a\0b""#, r#""a\u{0}b""#, true),
            (r#""a\0b""#, r#""a""#, false),
        ] {
            let a = decode_quoted_string(left).unwrap();
            let b = decode_quoted_string(right).unwrap();
            let proposition = Proposition::GroundStringEqual(
                GroundStringEquality::from_values(
                    GroundValue::String(StringValue::from_str(&a)),
                    GroundValue::String(StringValue::from_str(&b)),
                )
                .unwrap(),
            );
            let declaration = Declaration::Theorem {
                id: DeclarationId {
                    module: [0; 32],
                    ordinal: 0,
                },
                proposition,
                evidence: Evidence::Refl,
            };
            assert_eq!(
                CheckedEnvironment::check_declarations(
                    std::slice::from_ref(&declaration),
                    Limits::default()
                )
                .is_ok(),
                expected
            );
            assert_eq!(
                mesh_verify_core::proof_independent::check_declarations(
                    &[declaration],
                    Limits::default()
                )
                .is_ok(),
                expected
            );
        }
    }

    #[test]
    fn ordinary_decoder_symbolic_string_instantiation_is_test_only() {
        use mesh_verify_core::ground_literal::StringLiteral;
        use mesh_verify_core::proof::{
            CheckedEnvironment, Declaration, DeclarationId, Evidence, Limits, Proposition, Sort,
            Term,
        };
        let raw = decode_quoted_string(r#""é\0""#).unwrap();
        let witness =
            Term::StringLiteral(StringLiteral::from_value(StringValue::from_str(&raw)).unwrap());
        let body = Proposition::Equal(Term::Var(0), Term::Var(0));
        let id = DeclarationId {
            module: [0; 32],
            ordinal: 0,
        };
        let universal = Declaration::Theorem {
            id,
            proposition: Proposition::Forall(Sort::String, Box::new(body.clone())),
            evidence: Evidence::ForallIntro(Box::new(Evidence::Refl)),
        };
        for (spelling, expected) in [(r#""\u{e9}\u{0}""#, true), (r#""e\u{301}\0""#, false)] {
            let decoded = decode_quoted_string(spelling).unwrap();
            let other = Term::StringLiteral(
                StringLiteral::from_value(StringValue::from_str(&decoded)).unwrap(),
            );
            let instantiated = Declaration::Theorem {
                id: DeclarationId { ordinal: 1, ..id },
                proposition: Proposition::Equal(witness.clone(), other),
                evidence: Evidence::Instantiate {
                    sort: Sort::String,
                    body: body.clone(),
                    universal: Box::new(Evidence::Theorem(id)),
                    witness: witness.clone(),
                },
            };
            let declarations = [universal.clone(), instantiated];
            assert_eq!(
                CheckedEnvironment::check_declarations(&declarations, Limits::default()).is_ok(),
                expected
            );
            assert_eq!(
                mesh_verify_core::proof_independent::check_declarations(
                    &declarations,
                    Limits::default()
                )
                .is_ok(),
                expected
            );
        }
        let source = r#"logic
theorem symbolic(s :: String) do s == "literal" end
proof symbolic do refl end
"#;
        assert_eq!(
            crate::logic::parse(source).unwrap_err().code,
            mesh_diagnostics::Code::LogicSyntax
        );
    }

    #[test]
    fn rejects_unadmitted_or_partial_source_instead_of_decoding_a_prefix() {
        for source in [
            "",
            "word",
            r#""a" "b""#,
            r#""a" trailing"#,
            r#""a" + "b""#,
            r#"("a")"#,
            " \"a\"",
            "\"a\" ",
            "\"a\"\n",
            "\"a\" # comment",
            "# comment\n\"a\"",
            r#""""heredoc""""#,
            r#""${value}""#,
            r#""prefix #{value}""#,
            r#""\\${value}""#,
            "\"unclosed",
            "\"dangling\\",
            r#""bad\q""#,
            r#""\u{}""#,
            r#""\u{d800}""#,
            r#""\u{110000}""#,
            r#""\u{1234567}""#,
            r#""\u{123""#,
            r#""\u{é}""#,
        ] {
            assert!(decode_quoted_string(source).is_err(), "{source:?}");
        }
    }

    #[test]
    fn invalid_escapes_preserve_ordinary_diagnostic() {
        for source in [r#""é\💡""#, r#""\u{d800}""#, r#""\u{110000}""#] {
            let parse = parse_expr(source);
            let ordinary = parse.errors().first().unwrap();
            assert_eq!(
                decode_quoted_string(source),
                Err(QuotedStringError::Syntax(ordinary.clone()))
            );
        }
    }
}
