//! Replay format for one closed String equality proved by Refl.
//!
//! The library format does not authenticate source extraction or named-theorem
//! admission. The compiler must establish its own discovered-source authority.
//! Its model-bound checks compare the exact
//! caller-supplied requirement and regenerated declaration, optionally bound
//! to a caller-supplied source-model identity. Both existing proof checkers
//! must accept the reconstructed declaration on every successful replay.
//! The existing first-order artifact format remains unchanged and rejects
//! String propositions.

use super::{
    bounded_json, limit, preflight, validate_bindings, validate_requirement_fields,
    ProofReplayError, ProofRequirement, HASH_ALGORITHM,
};
use crate::{
    ground_literal::{GroundStringEquality, StringValue, MAX_GROUND_STRING_BYTES},
    proof::{self, CheckedEnvironment, Declaration, DeclarationId, Evidence, Proposition},
    proof_independent,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const FORMAT: &str = "mesh-native-closed-string-proof-replay";
pub const ARTIFACT_VERSION: u32 = 1;
pub const MODEL_VERSION: u32 = 1;
pub const SEMANTICS_VERSION: u32 = 1;
pub const EVIDENCE_VERSION: u32 = 1;
pub const VERIFIER_VERSION: u32 = 1;
pub const EVIDENCE_KIND: &str = "closed-string-refl";
pub const MAX_ARTIFACT_BYTES: usize = 256 * 1024;
/// Total unescaped requirement field bytes, separate from the legacy limit.
/// Together with the literal bounds this fits even worst-case JSON escaping
/// within the held artifact byte bound.
pub const MAX_REQUIREMENT_BYTES: usize = 8 * 1024;
const OBLIGATION_DOMAIN: &[u8] = b"mesh-closed-string-proof-obligation-v1\0";

#[derive(Debug)]
pub enum ClosedStringReplayError {
    Replay(ProofReplayError),
    UnsupportedJudgement,
    InvalidUtf8,
    Independent(proof_independent::IndependentProofError),
}

impl From<ProofReplayError> for ClosedStringReplayError {
    fn from(error: ProofReplayError) -> Self {
        Self::Replay(error)
    }
}

impl fmt::Display for ClosedStringReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replay(error) => error.fmt(f),
            Self::UnsupportedJudgement => write!(
                f,
                "expected exactly one closed String equality theorem with Refl evidence"
            ),
            Self::InvalidUtf8 => write!(f, "invalid UTF-8 in closed String literal"),
            Self::Independent(error) => write!(f, "independent closed String replay: {error}"),
        }
    }
}

impl std::error::Error for ClosedStringReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Replay(error) => Some(error),
            Self::Independent(error) => Some(error),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, ClosedStringReplayError>;

// A distinct, closed type/tag: no general terms, variables, scalar coercions,
// proof recursion or other evidence can be decoded in this format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum WireProposition {
    GroundStringEqual { left: String, right: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum WireEvidence {
    Refl,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireTheorem {
    id: DeclarationId,
    proposition: WireProposition,
    evidence: WireEvidence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireArtifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    evidence_version: u32,
    verifier_version: u32,
    evidence_kind: String,
    hash_algorithm: String,
    source_model_digest: Option<[u8; 32]>,
    requirement: ProofRequirement,
    theorem: WireTheorem,
    obligation_digest: String,
}

/// Opaque checked artifact. Generic Serde access is intentionally unavailable;
/// bytes can enter only through the bounded, canonical replay decoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedStringArtifact {
    wire: WireArtifact,
}

/// Preflight the exact requirement shape and wire field bounds without
/// establishing proof truth. Used before admitting discovered source syntax.
pub fn validate_requirement(r: &crate::replay::Requirement) -> Result<()> {
    let bytes = validate_requirement_fields(r)?;
    limit(
        "closed String requirement bytes",
        bytes,
        MAX_REQUIREMENT_BYTES,
    )?;
    if r.access != "theorem" {
        return Err(ProofReplayError::InvalidRequirement("access").into());
    }
    if r.signature != "Prop" {
        return Err(ProofReplayError::InvalidRequirement("signature").into());
    }
    if r.arity != 0 {
        return Err(ProofReplayError::InvalidRequirement("arity").into());
    }
    Ok(())
}

fn requirement_fields(r: &ProofRequirement) -> Result<()> {
    validate_requirement(&r.requirement)
}

fn operand_bytes(left: &[u8], right: &[u8]) -> Result<()> {
    limit(
        "left String literal bytes",
        left.len(),
        MAX_GROUND_STRING_BYTES,
    )?;
    limit(
        "right String literal bytes",
        right.len(),
        MAX_GROUND_STRING_BYTES,
    )?;
    Ok(())
}

impl WireTheorem {
    fn from_declaration(declaration: &Declaration) -> Result<Self> {
        let Declaration::Theorem {
            id,
            proposition: Proposition::GroundStringEqual(eq),
            evidence: Evidence::Refl,
        } = declaration
        else {
            return Err(ClosedStringReplayError::UnsupportedJudgement);
        };
        let (left, right) = eq.operands();
        operand_bytes(left, right)?;
        let value = |bytes| {
            StringValue::from_utf8(bytes)
                .map(|value| value.as_str().to_owned())
                .map_err(|_| ClosedStringReplayError::InvalidUtf8)
        };
        Ok(Self {
            id: *id,
            proposition: WireProposition::GroundStringEqual {
                left: value(left)?,
                right: value(right)?,
            },
            evidence: WireEvidence::Refl,
        })
    }

    fn declaration(&self) -> Result<Declaration> {
        let WireProposition::GroundStringEqual { left, right } = &self.proposition;
        operand_bytes(left.as_bytes(), right.as_bytes())?;
        let eq = GroundStringEquality::from_byte_literals(left.as_bytes(), right.as_bytes())
            .map_err(|_| ClosedStringReplayError::UnsupportedJudgement)?;
        Ok(Declaration::Theorem {
            id: self.id,
            proposition: Proposition::GroundStringEqual(eq),
            evidence: match self.evidence {
                WireEvidence::Refl => Evidence::Refl,
            },
        })
    }
}

impl WireArtifact {
    fn check_header(&self) -> Result<()> {
        for (field, valid) in [
            ("format", self.format == FORMAT),
            (
                "artifact_version",
                self.artifact_version == ARTIFACT_VERSION,
            ),
            ("model_version", self.model_version == MODEL_VERSION),
            (
                "semantics_version",
                self.semantics_version == SEMANTICS_VERSION,
            ),
            (
                "evidence_version",
                self.evidence_version == EVIDENCE_VERSION,
            ),
            (
                "verifier_version",
                self.verifier_version == VERIFIER_VERSION,
            ),
            ("evidence_kind", self.evidence_kind == EVIDENCE_KIND),
            ("hash_algorithm", self.hash_algorithm == HASH_ALGORITHM),
        ] {
            if !valid {
                return Err(ProofReplayError::UnsupportedHeader(field).into());
            }
        }
        Ok(())
    }

    fn structural_declaration(&self) -> Result<Declaration> {
        self.check_header()?;
        requirement_fields(&self.requirement)?;
        let declaration = self.theorem.declaration()?;
        validate_bindings(
            std::slice::from_ref(&self.requirement),
            std::slice::from_ref(&declaration),
        )?;
        Ok(declaration)
    }

    // Exactly the semantic subject and caller source-model binding. Evidence
    // is checked separately and excluded, as in the existing proof format.
    // Explicitly bind all version fields to the distinct domain.
    fn digest(&self) -> Result<String> {
        let payload = bounded_json(&(
            self.source_model_digest,
            &self.requirement,
            self.theorem.id,
            &self.theorem.proposition,
        ))?;
        limit(
            "closed String obligation bytes",
            payload.len(),
            MAX_ARTIFACT_BYTES,
        )?;
        let mut hash = Sha256::new();
        hash.update(OBLIGATION_DOMAIN);
        for version in [
            self.artifact_version,
            self.model_version,
            self.semantics_version,
            self.evidence_version,
            self.verifier_version,
        ] {
            hash.update(version.to_le_bytes());
        }
        hash.update((payload.len() as u32).to_le_bytes());
        hash.update(payload);
        Ok(format!("{:x}", hash.finalize()))
    }

    fn canonical_bytes(&self) -> Result<Vec<u8>> {
        if self.obligation_digest.len() != 64
            || !self
                .obligation_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ProofReplayError::ObligationDigestMismatch.into());
        }
        let bytes = bounded_json(self)?;
        limit(
            "closed String artifact bytes",
            bytes.len(),
            MAX_ARTIFACT_BYTES,
        )?;
        preflight(&bytes)?;
        Ok(bytes)
    }

    fn check_evidence(&self, declaration: &Declaration) -> Result<()> {
        if self.obligation_digest != self.digest()? {
            return Err(ProofReplayError::ObligationDigestMismatch.into());
        }
        let declarations = std::slice::from_ref(declaration);
        // Both judgments are recomputed from the same reconstructed syntax,
        // including on a well-formed but false goal. Neither checker trusts
        // the other's result.
        let primary =
            CheckedEnvironment::check_declarations(declarations, proof::Limits::default());
        let independent =
            proof_independent::check_declarations(declarations, proof::Limits::default());
        primary.map_err(ProofReplayError::Evidence)?;
        independent.map_err(ClosedStringReplayError::Independent)?;
        Ok(())
    }
}

impl ClosedStringArtifact {
    pub fn new(requirement: ProofRequirement, declaration: &Declaration) -> Result<Self> {
        Self::new_with_source_model(requirement, declaration, None)
    }

    /// Bind to an opaque caller-supplied model digest. This is identity, not
    /// evidence of source-model extraction or project authority.
    pub fn new_bound(
        requirement: ProofRequirement,
        declaration: &Declaration,
        digest: [u8; 32],
    ) -> Result<Self> {
        Self::new_with_source_model(requirement, declaration, Some(digest))
    }

    fn new_with_source_model(
        requirement: ProofRequirement,
        declaration: &Declaration,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<Self> {
        requirement_fields(&requirement)?;
        let mut wire = WireArtifact {
            format: FORMAT.into(),
            artifact_version: ARTIFACT_VERSION,
            model_version: MODEL_VERSION,
            semantics_version: SEMANTICS_VERSION,
            evidence_version: EVIDENCE_VERSION,
            verifier_version: VERIFIER_VERSION,
            evidence_kind: EVIDENCE_KIND.into(),
            hash_algorithm: HASH_ALGORITHM.into(),
            source_model_digest,
            requirement,
            theorem: WireTheorem::from_declaration(declaration)?,
            obligation_digest: String::new(),
        };
        let checked = wire.structural_declaration()?;
        wire.obligation_digest = wire.digest()?;
        wire.canonical_bytes()?;
        wire.check_evidence(&checked)?;
        Ok(Self { wire })
    }

    /// Strict, bounded, canonical decoding followed by both proof checkers.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        limit(
            "closed String artifact bytes",
            bytes.len(),
            MAX_ARTIFACT_BYTES,
        )?;
        preflight(bytes)?;
        let wire: WireArtifact = serde_json::from_slice(bytes).map_err(ProofReplayError::Json)?;
        let decl = wire.structural_declaration()?;
        if wire.canonical_bytes()? != bytes {
            return Err(ProofReplayError::NonCanonical.into());
        }
        wire.check_evidence(&decl)?;
        Ok(Self { wire })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let decl = self.wire.structural_declaration()?;
        let bytes = self.wire.canonical_bytes()?;
        self.wire.check_evidence(&decl)?;
        Ok(bytes)
    }

    pub fn check(&self) -> Result<()> {
        self.encode().map(|_| ())
    }

    pub fn requirement(&self) -> &ProofRequirement {
        &self.wire.requirement
    }

    /// This flag does not authenticate the model digest. Detached callers
    /// cannot establish source provenance; fresh project replay must do so.
    pub fn is_source_bound(&self) -> bool {
        self.wire.source_model_digest.is_some()
    }

    pub fn obligation_digest(&self) -> &str {
        &self.wire.obligation_digest
    }

    /// Compare a regenerated closed logic subject supplied by the caller.
    /// Not a production project-authority or source-extraction API.
    pub fn check_model(
        &self,
        requirement: &ProofRequirement,
        declaration: &Declaration,
    ) -> Result<()> {
        self.check_model_with_digest(requirement, declaration, None)
    }

    /// Compare the exact regenerated subject and exact caller-supplied source
    /// identity. A bound subject cannot replay through the unbound entry point.
    pub fn check_model_bound(
        &self,
        requirement: &ProofRequirement,
        declaration: &Declaration,
        digest: [u8; 32],
    ) -> Result<()> {
        self.check_model_with_digest(requirement, declaration, Some(digest))
    }

    fn check_model_with_digest(
        &self,
        requirement: &ProofRequirement,
        declaration: &Declaration,
        digest: Option<[u8; 32]>,
    ) -> Result<()> {
        self.check()?;
        if self.wire.source_model_digest != digest {
            return Err(ProofReplayError::ProjectSourceModelMismatch.into());
        }
        requirement_fields(requirement)
            .map_err(|_| ProofReplayError::ProjectRequirementMismatch)?;
        if &self.wire.requirement != requirement {
            return Err(ProofReplayError::ProjectRequirementMismatch.into());
        }
        let regenerated = WireTheorem::from_declaration(declaration)
            .map_err(|_| ProofReplayError::ProjectDeclarationMismatch)?;
        if self.wire.theorem != regenerated {
            return Err(ProofReplayError::ProjectDeclarationMismatch.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
