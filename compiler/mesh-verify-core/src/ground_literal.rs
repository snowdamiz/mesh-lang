//! Exact String values and bounded, untrusted literal syntax.
//!
//! Closed equality has its own admitted source/artifact fragment. Symbolic
//! String terms are first-order proof syntax with a separate held replay
//! domain; dependent, executable, named-source and legacy wire domains do
//! not admit them.

use crate::proof::{Sort, Term};

/// The String carrier is not any of the established scalar sorts. The
/// compatibility Scalar wrapper is emitted only for Bool, Int and Nat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundSort {
    Scalar(Sort),
    String,
}

/// An exact, immutable sequence of Unicode scalars in canonical UTF-8.
/// The borrow makes validation and equality allocation-free. Invalid,
/// overlong, surrogate and incomplete byte sequences cannot inhabit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StringValue<'a>(&'a str);

impl<'a> StringValue<'a> {
    pub fn from_utf8(bytes: &'a [u8]) -> Result<Self, std::str::Utf8Error> {
        std::str::from_utf8(bytes).map(Self)
    }

    pub fn from_str(value: &'a str) -> Self {
        Self(value)
    }

    pub fn as_str(self) -> &'a str {
        self.0
    }

    pub fn as_bytes(self) -> &'a [u8] {
        self.0.as_bytes()
    }
}

/// Closed literals only; no variables, expressions, or untyped byte lists.
#[derive(Clone, Copy, Debug)]
pub enum GroundValue<'a> {
    Bool(bool),
    Int(i64),
    Nat(u64),
    String(StringValue<'a>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotGroundLiteral;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortMismatch {
    pub left: GroundSort,
    pub right: GroundSort,
}

impl<'a> TryFrom<&'a Term> for GroundValue<'a> {
    type Error = NotGroundLiteral;

    fn try_from(term: &'a Term) -> Result<Self, Self::Error> {
        match term {
            Term::Bool(value) => Ok(Self::Bool(*value)),
            Term::Int(value) => Ok(Self::Int(*value)),
            Term::Nat(value) => Ok(Self::Nat(*value)),
            Term::StringLiteral(value) => StringValue::from_utf8(value.bytes())
                .map(Self::String)
                .map_err(|_| NotGroundLiteral),
            _ => Err(NotGroundLiteral),
        }
    }
}

impl GroundValue<'_> {
    pub fn sort(self) -> GroundSort {
        match self {
            Self::Bool(_) => GroundSort::Scalar(Sort::Bool),
            Self::Int(_) => GroundSort::Scalar(Sort::Int),
            Self::Nat(_) => GroundSort::Scalar(Sort::Nat),
            Self::String(_) => GroundSort::String,
        }
    }

    /// Decide closed literal equality at one exact carrier. Unequal values
    /// give false; a mixed carrier is an error, not a false equivalence.
    /// This result is not evidence and cannot be replayed as a proof.
    pub fn checked_eq(self, other: Self) -> Result<bool, SortMismatch> {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => Ok(a == b),
            (Self::Int(a), Self::Int(b)) => Ok(a == b),
            (Self::Nat(a), Self::Nat(b)) => Ok(a == b),
            (Self::String(a), Self::String(b)) => Ok(a.as_bytes() == b.as_bytes()),
            _ => Err(SortMismatch {
                left: self.sort(),
                right: other.sort(),
            }),
        }
    }
}

/// Maximum bytes per String literal in the in-memory judgments. This
/// is a proof resource limit, not a restriction on Mesh String values.
pub const MAX_GROUND_STRING_BYTES: usize = 16 * 1024;

/// Untrusted, explicitly String-tagged literal syntax. Bound the bytes
/// before allocation; both proof checkers independently validate UTF-8
/// before admitting the term. No generic serialization is provided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StringLiteral(std::sync::Arc<[u8]>);

impl StringLiteral {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GroundStringInputError> {
        if bytes.len() > MAX_GROUND_STRING_BYTES {
            return Err(GroundStringInputError::TooLarge);
        }
        Ok(Self(bytes.into()))
    }

    pub fn from_value(value: StringValue<'_>) -> Result<Self, GroundStringInputError> {
        Self::from_bytes(value.as_bytes())
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn byte_cost(&self) -> u64 {
        self.0.len() as u64
    }
}

/// Untrusted closed String-equality syntax. Both checkers independently
/// validate the UTF-8; private, immutable operands bound allocation before
/// admission and cannot be confused with scalar terms or variables.
/// Deliberately not serializable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundStringEquality {
    left: std::sync::Arc<[u8]>,
    right: std::sync::Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundStringInputError {
    TooLarge,
    ExpectedStrings { left: GroundSort, right: GroundSort },
}

impl GroundStringEquality {
    /// Raw bytes carry an explicit String tag, not a claim of valid UTF-8.
    /// Reject excessive size before allocating. Neither this constructor
    /// nor the value constructor confers checked evidence.
    pub fn from_byte_literals(left: &[u8], right: &[u8]) -> Result<Self, GroundStringInputError> {
        if left.len() > MAX_GROUND_STRING_BYTES || right.len() > MAX_GROUND_STRING_BYTES {
            return Err(GroundStringInputError::TooLarge);
        }
        Ok(Self {
            left: left.into(),
            right: right.into(),
        })
    }

    pub fn from_values(
        left: GroundValue<'_>,
        right: GroundValue<'_>,
    ) -> Result<Self, GroundStringInputError> {
        match (left, right) {
            (GroundValue::String(a), GroundValue::String(b)) => {
                Self::from_byte_literals(a.as_bytes(), b.as_bytes())
            }
            _ => Err(GroundStringInputError::ExpectedStrings {
                left: left.sort(),
                right: right.sort(),
            }),
        }
    }

    pub fn operands(&self) -> (&[u8], &[u8]) {
        (&self.left, &self.right)
    }

    pub(crate) fn byte_cost(&self) -> u64 {
        (self.left.len() + self.right.len()) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(value: &str) -> GroundValue<'_> {
        GroundValue::String(StringValue::from_str(value))
    }

    #[test]
    fn canonical_utf8_preserves_scalars_and_exact_bytes() {
        // Explicit byte and scalar vectors, not generated by the implementation.
        for (bytes, scalars) in [
            (&[][..], &[][..]),
            (&[0, 0x61, 0x7f][..], &[0, 0x61, 0x7f][..]),
            (&[0xc2, 0x80, 0xdf, 0xbf][..], &[0x80, 0x7ff][..]),
            (
                &[0xe0, 0xa0, 0x80, 0xed, 0x9f, 0xbf][..],
                &[0x800, 0xd7ff][..],
            ),
            (
                &[0xee, 0x80, 0x80, 0xef, 0xbf, 0xbf][..],
                &[0xe000, 0xffff][..],
            ),
            (
                &[0xf0, 0x90, 0x80, 0x80, 0xf4, 0x8f, 0xbf, 0xbf][..],
                &[0x10000, 0x10ffff][..],
            ),
        ] {
            let value = StringValue::from_utf8(bytes).unwrap();
            assert_eq!(value.as_bytes(), bytes);
            assert_eq!(
                value.as_str().chars().map(u32::from).collect::<Vec<_>>(),
                scalars
            );
            let from_scalars: String = scalars
                .iter()
                .map(|scalar| char::from_u32(*scalar).unwrap())
                .collect();
            assert_eq!(
                GroundValue::String(value).checked_eq(string(&from_scalars)),
                Ok(true)
            );
        }
    }

    #[test]
    fn invalid_or_partial_utf8_has_no_string_value() {
        for bytes in [
            &[0x80][..],
            &[0xc0, 0x80], // overlong NUL
            &[0xe0, 0x80, 0x80],
            &[0xf0, 0x80, 0x80, 0x80],
            &[0xed, 0xa0, 0x80], // surrogate
            &[0xed, 0xbf, 0xbf],
            &[0xf4, 0x90, 0x80, 0x80], // above Unicode range
            &[0xff],
            &[0xc3], // partial code point
            &[0xe2, 0x82],
            &[0xf0, 0x9f, 0x8e],
            &[0xc3, b'a'],
            &[b'a', 0, 0xff],
        ] {
            assert!(StringValue::from_utf8(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn equality_is_not_normalization_or_prefix_comparison() {
        for (a, b) in [
            ("é", "e\u{301}"),
            ("Ａ", "A"),
            ("A", "a"),
            ("a\0b", "a"),
            ("\0", ""),
            ("\r\n", "\n"),
            ("🙂", "🙃"),
            ("✌\u{fe0f}", "✌"),
        ] {
            assert_eq!(string(a).checked_eq(string(b)), Ok(false));
            assert_eq!(string(b).checked_eq(string(a)), Ok(false));
        }
        for s in ["", "a\0b", "é", "e\u{301}", "🙂", "\r\n"] {
            let independently_allocated = s.to_owned();
            assert_eq!(
                string(s).checked_eq(string(&independently_allocated)),
                Ok(true)
            );
        }
    }

    #[test]
    fn byte_equality_agrees_with_independently_compared_scalar_sequences() {
        let values = [
            "",
            "\0",
            "a",
            "a\0",
            "\0a",
            "é",
            "e\u{301}",
            "😀",
            "😃",
            "😀a",
            "a😀",
            "\u{10ffff}",
            "\u{d7ff}",
            "\u{e000}",
            "\r\n",
            "\n",
        ];
        for a in values {
            for b in values {
                // Compare independently decoded Unicode scalar streams, not
                // byte slices, and require exactly the same typed decision.
                let oracle = a.chars().eq(b.chars());
                assert_eq!(string(a).checked_eq(string(b)), Ok(oracle), "{a:?}, {b:?}");
            }
        }
    }

    #[test]
    fn new_value_is_not_admitted_as_existing_raw_proof_syntax() {
        assert!(serde_json::from_str::<Sort>(r#""String""#).is_err());
        assert!(serde_json::from_str::<Term>(r#"{"String":"a"}"#).is_err());
    }

    #[test]
    fn mixed_carriers_and_nonliteral_terms_do_not_compare_as_strings() {
        let s = string("1");
        assert_eq!(s.sort(), GroundSort::String);
        for term in [Term::Bool(true), Term::Int(1), Term::Nat(1)] {
            let scalar = GroundValue::try_from(&term).unwrap();
            assert_eq!(
                s.checked_eq(scalar),
                Err(SortMismatch {
                    left: GroundSort::String,
                    right: scalar.sort(),
                })
            );
            assert_eq!(
                scalar.checked_eq(s),
                Err(SortMismatch {
                    left: scalar.sort(),
                    right: GroundSort::String,
                })
            );
            assert_eq!(scalar.checked_eq(scalar), Ok(true));
        }
        assert!(GroundValue::Int(1).checked_eq(GroundValue::Nat(1)).is_err());
        for term in [
            Term::Var(0),
            Term::Definition(crate::proof::DeclarationId {
                module: [0; 32],
                ordinal: 0,
            }),
            Term::If(
                Box::new(Term::Bool(true)),
                Box::new(Term::Int(1)),
                Box::new(Term::Int(1)),
            ),
        ] {
            assert!(matches!(
                GroundValue::try_from(&term),
                Err(NotGroundLiteral)
            ));
        }
    }
}
