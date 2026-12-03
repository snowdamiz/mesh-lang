//! Held, versioned replay for first-order symbolic String proofs.
//!
//! This is a semantic replay API, not named-source admission. Both existing
//! kernels check the decoded declarations in dependency order. Binding an
//! opaque digest does not authenticate its extraction; expected-context replay
//! must also compare the complete independently supplied semantic declarations
//! and inventory. No production compiler or CLI dispatch uses this domain.

use super::{
    bound_ast_in_domain, bounded_json_with_limit, match_expected_semantics, preflight_bounded,
    target, validate_bindings, validate_requirement_fields_all, AstDomain, ProofReplayError,
    ProofRequirement, HASH_ALGORITHM,
};
use crate::{
    proof::{self, CheckedEnvironment, Declaration},
    proof_independent,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

mod wire;

pub const FORMAT: &str = "mesh-native-symbolic-string-proof-replay";
pub const ARTIFACT_VERSION: u32 = 1;
pub const MODEL_VERSION: u32 = 1;
pub const SEMANTICS_VERSION: u32 = 1;
pub const EVIDENCE_VERSION: u32 = 1;
pub const VERIFIER_VERSION: u32 = 1;
pub const EVIDENCE_KIND: &str = "symbolic-string-first-order-proof";
pub const MAX_ARTIFACT_BYTES: usize = 2 * 1024 * 1024;
// Remote adapters add recursive frames; leave headroom relative to the
// legacy JSON depth limit. The shared postdecode AST limits also apply.
pub const MAX_JSON_DEPTH: usize = 64;
pub const MAX_TOTAL_LITERAL_BYTES: usize = 100_000;
const OBLIGATION_DOMAIN: &[u8] = b"mesh-symbolic-string-proof-obligation-v1\0";

#[derive(Debug)]
pub enum SymbolicStringReplayError {
    Replay(ProofReplayError),
    Independent(proof_independent::IndependentProofError),
}

impl From<ProofReplayError> for SymbolicStringReplayError {
    fn from(error: ProofReplayError) -> Self {
        Self::Replay(error)
    }
}

impl fmt::Display for SymbolicStringReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replay(error) => error.fmt(f),
            Self::Independent(error) => write!(f, "independent symbolic String replay: {error}"),
        }
    }
}

impl std::error::Error for SymbolicStringReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Replay(error) => Some(error),
            Self::Independent(error) => Some(error),
        }
    }
}

type Result<T> = std::result::Result<T, SymbolicStringReplayError>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    requirements: Vec<ProofRequirement>,
    #[serde(with = "wire::declarations")]
    declarations: Vec<Declaration>,
    obligation_digest: String,
}

/// Opaque, checked artifact. Only this domain's bounded decoder can construct
/// it from external bytes. Neither generic AST nor legacy artifact Serde
/// gains any symbolic String support.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolicStringArtifact {
    wire: WireArtifact,
}

impl WireArtifact {
    fn check_structure(&self) -> Result<()> {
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
        if self.obligation_digest.len() != 64
            || !self
                .obligation_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ProofReplayError::ObligationDigestMismatch.into());
        }
        bound_ast_in_domain(
            &self.declarations,
            AstDomain::SymbolicString {
                found: false,
                literal_bytes: 0,
            },
        )?;
        validate_bindings(&self.requirements, &self.declarations)?;
        Ok(())
    }

    fn digest(&self) -> Result<String> {
        let semantic: Vec<_> = self.declarations.iter().map(wire::Semantic::from).collect();
        let payload = bounded_json_with_limit(
            &(self.source_model_digest, &self.requirements, semantic),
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
        let bytes = bounded_json_with_limit(self, MAX_ARTIFACT_BYTES)?;
        preflight_bounded(&bytes, MAX_ARTIFACT_BYTES, MAX_JSON_DEPTH)?;
        Ok(bytes)
    }

    fn check_evidence(&self) -> Result<()> {
        if self.obligation_digest != self.digest()? {
            return Err(ProofReplayError::ObligationDigestMismatch.into());
        }
        let limits = proof::Limits::default();
        let primary = CheckedEnvironment::check_declarations(&self.declarations, limits);
        let independent = proof_independent::check_declarations(&self.declarations, limits);
        primary.map_err(ProofReplayError::Evidence)?;
        independent.map_err(SymbolicStringReplayError::Independent)?;
        Ok(())
    }
}

/// Canonical requirement identity for a caller's typed named theorem.
/// This uses exactly the symbolic artifact's semantic projection (including
/// the owner-bound declaration ID), not Debug formatting or proof evidence.
/// The result does not establish theorem truth, owner or source authority.
/// The bounded artifact constructor must still check the complete declaration.
pub fn theorem_statement_digest(
    name: &str,
    arity: usize,
    declaration: &Declaration,
) -> Result<String> {
    let Declaration::Theorem { .. } = declaration else {
        return Err(ProofReplayError::InvalidRequirement("expected theorem declaration").into());
    };
    super::limit(
        "theorem name bytes",
        name.len(),
        crate::replay::MAX_REQUIREMENT_FIELD_BYTES,
    )?;
    if name.is_empty() || arity > super::MAX_AST_DEPTH {
        return Err(ProofReplayError::InvalidRequirement("theorem name or arity").into());
    }
    bound_ast_in_domain(
        std::slice::from_ref(declaration),
        AstDomain::SymbolicString {
            found: false,
            literal_bytes: 0,
        },
    )?;
    let payload = bounded_json_with_limit(
        &(name, arity, wire::Semantic::from(declaration)),
        MAX_ARTIFACT_BYTES,
    )?;
    preflight_bounded(&payload, MAX_ARTIFACT_BYTES, MAX_JSON_DEPTH)?;
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-symbolic-string-specification-v1\0");
    hash.update(MODEL_VERSION.to_le_bytes());
    hash.update(SEMANTICS_VERSION.to_le_bytes());
    hash.update((payload.len() as u32).to_le_bytes());
    hash.update(payload);
    Ok(format!("{:x}", hash.finalize()))
}

impl SymbolicStringArtifact {
    pub fn new(
        requirements: Vec<ProofRequirement>,
        declarations: Vec<Declaration>,
    ) -> Result<Self> {
        Self::new_with_source_model(requirements, declarations, None)
    }

    /// Caller-supplied model identity is provenance, not evidence of extraction.
    pub fn new_bound(
        requirements: Vec<ProofRequirement>,
        declarations: Vec<Declaration>,
        digest: [u8; 32],
    ) -> Result<Self> {
        Self::new_with_source_model(requirements, declarations, Some(digest))
    }

    fn new_with_source_model(
        mut requirements: Vec<ProofRequirement>,
        declarations: Vec<Declaration>,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<Self> {
        validate_requirement_fields_all(&requirements)?;
        requirements.sort_by(|a, b| target(a).cmp(&target(b)));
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
            requirements,
            declarations,
            obligation_digest: "0".repeat(64),
        };
        wire.check_structure()?;
        wire.obligation_digest = wire.digest()?;
        wire.canonical_bytes()?;
        wire.check_evidence()?;
        Ok(Self { wire })
    }

    /// Nonrecursive byte/token/depth preflight precedes external recursive
    /// deserialization. After decode the actual core AST is structurally
    /// bounded, checked for canonical bytes and replayed by both kernels.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        preflight_bounded(bytes, MAX_ARTIFACT_BYTES, MAX_JSON_DEPTH)?;
        let wire: WireArtifact = serde_json::from_slice(bytes).map_err(ProofReplayError::Json)?;
        wire.check_structure()?;
        if wire.canonical_bytes()? != bytes {
            return Err(ProofReplayError::NonCanonical.into());
        }
        wire.check_evidence()?;
        Ok(Self { wire })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.wire.check_structure()?;
        let bytes = self.wire.canonical_bytes()?;
        self.wire.check_evidence()?;
        Ok(bytes)
    }

    pub fn check(&self) -> Result<()> {
        self.encode().map(|_| ())
    }

    pub fn requirements(&self) -> &[ProofRequirement] {
        &self.wire.requirements
    }

    pub fn declarations(&self) -> &[Declaration] {
        &self.wire.declarations
    }

    pub fn obligation_digest(&self) -> &str {
        &self.wire.obligation_digest
    }

    pub fn source_model_digest(&self) -> Option<[u8; 32]> {
        self.wire.source_model_digest
    }

    /// Check saved evidence against the full expected semantic context. As
    /// in legacy replay, this does not check regenerated proof scripts.
    /// The caller must establish the authority of the expected context.
    pub fn check_expected(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
    ) -> Result<()> {
        if self.wire.source_model_digest.is_some() {
            return Err(ProofReplayError::ProjectSourceModelMismatch.into());
        }
        self.check_expected_semantic(requirements, declarations)
    }

    /// Additionally require an exact expected source-model digest. Both the
    /// digest and the independently supplied semantic context must match.
    pub fn check_expected_bound(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
        digest: [u8; 32],
    ) -> Result<()> {
        if self.wire.source_model_digest != Some(digest) {
            return Err(ProofReplayError::ProjectSourceModelMismatch.into());
        }
        self.check_expected_semantic(requirements, declarations)
    }

    fn check_expected_semantic(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
    ) -> Result<()> {
        self.check()?;
        match_expected_semantics(
            &self.wire.requirements,
            &self.wire.declarations,
            requirements,
            declarations,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
