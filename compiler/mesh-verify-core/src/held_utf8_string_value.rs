//! Held copy of the exact qualified value boundary only (no ground proof or replay import).
//! Source: 13f790e17fcfcb85877fdb822b423fee1aafad73, ground_literal.rs
//! SHA-256 e1e9864d540ba1dcda0a130c4a8e6bf3450b43a6f000ba5892837fcc9fe42fc4.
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
