//! Explicitly held, restricted named-source String equality syntax.
//!
//! Uses the actual named-logic parser's marker, theorem envelope, declaration
//! boundaries and proof grammar. It never changes production Term admission.
//! A successful parse is syntax only, not a resolved theorem or requirement.

use super::*;
use crate::string_literal::{decode_quoted_string, QuotedStringError};

pub const MAX_HELD_SOURCE_BYTES: usize = 256 * 1024;

/// A decoded ordinary string literal and its original byte range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal {
    decoded: String,
    span: Span,
}

impl Literal {
    pub fn decoded(&self) -> &str {
        &self.decoded
    }

    pub fn span(&self) -> Span {
        self.span
    }
}

/// One explicitly held private theorem and one ordinary proof declaration.
/// Preserve the exact borrowed source for future checked source authority.
#[derive(Debug)]
pub struct ClosedStringFile<'src> {
    source: &'src str,
    name: String,
    theorem_span: Span,
    left: Literal,
    right: Literal,
    proof: Declaration,
}

impl<'src> ClosedStringFile<'src> {
    pub fn source(&self) -> &'src str {
        self.source
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn theorem_span(&self) -> Span {
        self.theorem_span
    }

    pub fn operands(&self) -> (&Literal, &Literal) {
        (&self.left, &self.right)
    }

    /// The actual ordinary named-logic proof syntax, not a synthesized Refl.
    pub fn proof(&self) -> &Declaration {
        &self.proof
    }
}

/// Parse only a standalone `logic` file carrying one unparameterized private
/// theorem followed by one proof. The proposition must be bare equality of
/// two ordinary quoted literals. No imports, extra declarations, String
/// variables/sorts/operators, or embedded/public theorem export are admitted.
/// The ordinary name binder must still associate and check the proof.
pub fn parse(source: &str) -> Result<ClosedStringFile<'_>, ParseError> {
    if source.len() > MAX_HELD_SOURCE_BYTES {
        return Err(ParseError::new(
            Code::LogicTooLarge,
            "held closed String source exceeds the byte limit",
            Span::new(0, 0),
        ));
    }
    let mut parser = Parser::new(source)?;
    parser.marker()?;
    parser.separators();
    if !parser.at_word("theorem") {
        return Err(parser.error("expected a private closed String theorem"));
    }

    let start = parser.current.span.start;
    let theorem = parser.theorem(start, false, |parser| {
        let left = quoted_literal(parser)?;
        parser.expect(TokenKind::EqEq, "==")?;
        let right = quoted_literal(parser)?;
        Ok((left, right))
    })?;
    if !theorem.params.is_empty() {
        return Err(ParseError::new(
            Code::LogicSyntax,
            "held closed String theorem must have no parameters",
            theorem.span,
        ));
    }
    parser.statement_end(TokenKind::Eof)?;
    if !parser.at_word("proof") {
        return Err(parser.error("expected the closed String theorem proof"));
    }
    let proof = parser.declaration()?;
    parser.statement_end(TokenKind::Eof)?;
    if !parser.at(TokenKind::Eof) {
        return Err(parser.error("expected the end of the closed String file"));
    }

    Ok(ClosedStringFile {
        source,
        name: theorem.name,
        theorem_span: theorem.span,
        left: theorem.proposition.0,
        right: theorem.proposition.1,
        proof,
    })
}

fn quoted_literal(parser: &mut Parser<'_>) -> Result<Literal, ParseError> {
    parser.newlines();
    let start = parser.current.span.start;
    if !parser.at(TokenKind::StringStart) || parser.text() != "\"" {
        return Err(parser.error("expected an ordinary double-quoted String literal"));
    }
    parser.advance();
    parser.eat(TokenKind::StringContent);
    parser.expect(TokenKind::StringEnd, "closing quote without interpolation")?;
    let span = Span::new(start, parser.previous_end);
    let spelling = &parser.source[span.start as usize..span.end as usize];
    let decoded = decode_quoted_string(spelling).map_err(|error| match error {
        QuotedStringError::Syntax(error) => ParseError::new(
            Code::LogicSyntax,
            error.message,
            Span::new(start + error.span.start, start + error.span.end),
        ),
        _ => ParseError::new(
            Code::LogicSyntax,
            "expected one complete ordinary String literal",
            span,
        ),
    })?;
    Ok(Literal { decoded, span })
}
