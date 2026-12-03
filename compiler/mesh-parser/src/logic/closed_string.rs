//! Explicitly held, restricted named-source String equality syntax.
//!
//! Uses the actual named-logic parser's marker, theorem envelope, declaration
//! boundaries and proof grammar. Ordinary parser entry points remain closed;
//! the compiler separately establishes the exact discovered owner.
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

/// A typed proposition with exactly two decoded, ordinary String literals.
/// Construction is private to the held theorem parser. It cannot represent
/// String variables, operations, or arbitrary terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Equality {
    left: Literal,
    right: Literal,
}

impl Equality {
    pub fn operands(&self) -> (&Literal, &Literal) {
        (&self.left, &self.right)
    }
}

/// The actual named AST, with the exact source retained for checked replay.
/// The restricted shape is validated after the common declaration parser.
#[derive(Debug)]
pub struct ClosedStringFile<'src> {
    source: &'src str,
    logic: LogicFile,
}

impl<'src> ClosedStringFile<'src> {
    pub fn source(&self) -> &'src str {
        self.source
    }

    pub fn logic(&self) -> &LogicFile {
        &self.logic
    }

    fn theorem(&self) -> (&str, Span, &Equality) {
        let Declaration::Theorem {
            name,
            span,
            proposition: Term::ClosedStringEqual(eq),
            ..
        } = &self.logic.declarations[0]
        else {
            unreachable!("validated held theorem shape")
        };
        (name, *span, eq)
    }

    pub fn name(&self) -> &str {
        self.theorem().0
    }

    pub fn theorem_span(&self) -> Span {
        self.theorem().1
    }

    pub fn operands(&self) -> (&Literal, &Literal) {
        self.theorem().2.operands()
    }

    pub fn proof(&self) -> &Declaration {
        &self.logic.declarations[1]
    }
}

/// Parse a single private unparameterized closed literal equality theorem
/// followed by its ordinary proof syntax. Use the common LogicFile parser,
/// including ordinary declaration boundaries and proof grammar. Production
/// parse()/parse_body() never enable the closed theorem proposition.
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
    parser.held_closed_string = true;
    let logic = parse_declarations(&mut parser)?;
    if !logic.imports.is_empty()
        || !matches!(logic.declarations.as_slice(),
            [Declaration::Theorem {
                public: false, params, proposition: Term::ClosedStringEqual(_), ..
            }, Declaration::Proof { .. }] if params.is_empty())
    {
        return Err(ParseError::new(
            Code::LogicSyntax,
            "expected exactly one private closed String equality theorem and proof",
            Span::new(0, 0),
        ));
    }
    Ok(ClosedStringFile { source, logic })
}

pub(super) fn equality(parser: &mut Parser<'_>) -> Result<Equality, ParseError> {
    let left = quoted_literal(parser)?;
    parser.expect(TokenKind::EqEq, "==")?;
    let right = quoted_literal(parser)?;
    Ok(Equality { left, right })
}

pub(super) fn quoted_literal(parser: &mut Parser<'_>) -> Result<Literal, ParseError> {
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
