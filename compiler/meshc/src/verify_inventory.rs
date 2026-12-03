//! Shared verification inventory identities. The root named-logic owner is a
//! logical package module, not a runtime module graph index.

use mesh_common::span::{LineIndex, Span};
use mesh_verify_core::replay::Requirement;
use serde::{Deserialize, Serialize};
use std::{fmt, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Target {
    pub(super) package: String,
    pub(super) module: String,
    pub(super) function: String,
    pub(super) arity: usize,
    pub(super) signature: String,
}

impl Target {
    pub(super) fn named_theorem(package: &str, module: String, name: &str, arity: usize) -> Self {
        Self {
            package: package.to_owned(),
            module,
            function: name.to_owned(),
            arity,
            signature: "Prop".to_owned(),
        }
    }
}

pub(crate) const ROOT_LOGIC_MODULE: &str = "<logic>";

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}::{}.{}/{} {}",
            self.package, self.module, self.function, self.arity, self.signature
        )
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Location {
    pub(super) path: String,
    pub(super) line: u32,
    pub(super) column: u32,
    pub(super) start: u32,
    pub(super) end: u32,
}

impl Location {
    pub(super) fn new(path: &str, lines: &LineIndex, span: Span) -> Self {
        let (line, column) = lines.line_col(span.start);
        Self {
            path: path.to_owned(),
            line,
            column,
            start: span.start,
            end: span.end,
        }
    }

    pub(super) fn span(&self) -> Span {
        Span::new(self.start, self.end)
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.path, self.line, self.column)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct InventoryEntry {
    pub(super) target: Target,
    #[serde(skip)]
    pub(super) legacy_target: Option<Target>,
    pub(super) access: Access,
    pub(super) requirement_digest: String,
    pub(super) location: Location,
    pub(super) declaration: Location,
}

impl InventoryEntry {
    pub(super) fn named_theorem(
        target: Target,
        legacy_target: Option<Target>,
        requirement_digest: String,
        location: Location,
    ) -> Self {
        Self {
            legacy_target,
            target,
            access: Access::Theorem,
            requirement_digest,
            declaration: location.clone(),
            location,
        }
    }

    pub(super) fn native_requirement(&self) -> Requirement {
        Requirement {
            package: self.target.package.clone(),
            module: self.target.module.clone(),
            function: self.target.function.clone(),
            arity: self.target.arity,
            signature: self.target.signature.clone(),
            access: self.access.as_str().to_owned(),
            requirement_digest: self.requirement_digest.clone(),
        }
    }

    pub(super) fn is_replay_target(&self, requirement: &Requirement) -> bool {
        self.target.package == requirement.package
            && self.target.module == requirement.module
            && self.target.function == requirement.function
            && self.target.arity == requirement.arity
            && self.target.signature == requirement.signature
    }
}

#[derive(Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Access {
    Public,
    Private,
    Theorem,
}

impl Access {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Theorem => "theorem",
        }
    }
}

pub(super) fn portable_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| format!("Law path '{}' is not UTF-8", path.display()))?;
    Ok(path.replace(std::path::MAIN_SEPARATOR, "/"))
}

// The held typed statement's domain is independent of ordinary Debug syntax
// and source spans. Both the Program inventory and held replay use it.
pub(super) fn closed_string_requirement_digest(name: &str, left: &[u8], right: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-closed-string-specification-v1\0");
    for field in [name.as_bytes(), b"String.eq:Prop", left, right] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    format!("{:x}", hash.finalize())
}
