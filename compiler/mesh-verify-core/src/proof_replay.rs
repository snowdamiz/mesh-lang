//! Experimental positive replay for the first-order proof core.
//!
//! The payload is raw syntax, not an authentication of the checked project.
//! Only the checked APIs establish that the supplied evidence proves the
//! stated model; project replay additionally requires a regenerated model.

use crate::proof::{
    self, CheckedEnvironment, Declaration, DeclarationId, Evidence, Proposition, Sort, Term,
};
use crate::replay::{Requirement, MAX_REQUIREMENT_FIELD_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
};

pub mod closed_string;
pub mod symbolic_string;

pub const FORMAT: &str = "mesh-native-proof-replay";
pub const ARTIFACT_VERSION: u32 = 2;
pub const MODEL_VERSION: u32 = 1;
pub const SEMANTICS_VERSION: u32 = 1;
pub const EVIDENCE_VERSION: u32 = 1;
pub const VERIFIER_VERSION: u32 = 1;
pub const EVIDENCE_KIND: &str = "first-order-proof";
pub const HASH_ALGORITHM: &str = "sha256";
pub const MAX_ARTIFACT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 96;
pub const MAX_JSON_TOKENS: usize = 1_000_000;
pub const MAX_AST_DEPTH: usize = 44;
pub const MAX_AST_NODES: usize = 100_000;
pub const MAX_DECLARATIONS: usize = 4096;
pub const MAX_REQUIREMENTS: usize = 4096;

const OBLIGATION_DOMAIN: &[u8] = b"mesh-first-order-obligation-v2\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofRequirement {
    pub requirement: Requirement,
    pub theorem: DeclarationId,
}

/// Raw, mutable replay payload. Use checked APIs after any mutation.
/// Unlike raw AST nodes, this type does not implement generic deserialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProofArtifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    evidence_version: u32,
    verifier_version: u32,
    evidence_kind: String,
    hash_algorithm: String,
    /// Opaque executable source-model identity, not proof evidence.
    pub source_model_digest: Option<[u8; 32]>,
    pub requirements: Vec<ProofRequirement>,
    pub declarations: Vec<Declaration>,
    pub obligation_digest: String,
}

// Private remote derive: recursive AST deserialization is only reached
// after the nonrecursive wire preflight in decode.
#[derive(Deserialize)]
#[serde(remote = "ProofArtifact", deny_unknown_fields)]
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
    declarations: Vec<Declaration>,
    obligation_digest: String,
}

#[derive(Debug)]
pub enum ProofReplayError {
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Json(serde_json::Error),
    NonCanonical,
    UnsupportedHeader(&'static str),
    InvalidRequirement(&'static str),
    DuplicateRequirement,
    DuplicateDeclaration(DeclarationId),
    DuplicateTheoremBinding(DeclarationId),
    MissingTheorem(DeclarationId),
    OmittedTheorem(DeclarationId),
    ObligationDigestMismatch,
    ProjectSourceModelMismatch,
    ProjectRequirementMismatch,
    ProjectDeclarationMismatch,
    UnadmittedGroundString,
    UnadmittedSymbolicString,
    MissingSymbolicString,
    Evidence(proof::CheckError),
}

impl fmt::Display for ProofReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded { resource, limit } => {
                write!(f, "proof replay {resource} limit exceeded ({limit})")
            }
            Self::Json(error) => write!(f, "invalid proof replay JSON: {error}"),
            Self::NonCanonical => write!(f, "proof replay JSON is not canonical"),
            Self::UnsupportedHeader(field) => write!(f, "unsupported proof replay {field}"),
            Self::InvalidRequirement(field) => {
                write!(f, "invalid proof replay requirement {field}")
            }
            Self::DuplicateRequirement => write!(f, "duplicate proof replay requirement target"),
            Self::DuplicateDeclaration(id) => {
                write!(f, "duplicate proof replay declaration {id:?}")
            }
            Self::DuplicateTheoremBinding(id) => {
                write!(f, "duplicate proof replay theorem binding {id:?}")
            }
            Self::MissingTheorem(id) => write!(
                f,
                "proof replay requirement refers to missing theorem {id:?}"
            ),
            Self::OmittedTheorem(id) => write!(f, "proof replay theorem has no requirement {id:?}"),
            Self::ObligationDigestMismatch => write!(f, "proof replay obligation digest mismatch"),
            Self::ProjectSourceModelMismatch => write!(
                f,
                "proof replay source model digest does not match the checked project"
            ),
            Self::ProjectRequirementMismatch => write!(
                f,
                "proof replay requirements do not match the checked project"
            ),
            Self::ProjectDeclarationMismatch => write!(
                f,
                "proof replay declarations do not match the checked project"
            ),
            Self::UnadmittedGroundString => write!(
                f,
                "closed String equality is not admitted by this proof artifact format"
            ),
            Self::UnadmittedSymbolicString => write!(
                f,
                "symbolic String syntax is not admitted by this proof artifact format"
            ),
            Self::MissingSymbolicString => write!(
                f,
                "symbolic String proof artifact requires symbolic String syntax"
            ),
            Self::Evidence(error) => write!(f, "invalid proof replay evidence: {error}"),
        }
    }
}

impl std::error::Error for ProofReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Evidence(error) => Some(error),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, ProofReplayError>;

fn limit(resource: &'static str, length: usize, bound: usize) -> Result<()> {
    if length > bound {
        return Err(ProofReplayError::LimitExceeded {
            resource,
            limit: bound,
        });
    }
    Ok(())
}

// Before Serde sees an AST, bound bytes, nested containers, and total lexical
// tokens. Every key, container opener and scalar value costs a token; counting
// raw tokens also bounds duplicate/unknown syntax. This is NOT a JSON parser:
// Serde subsequently checks grammar, types and EOF, and canonical reencoding
// checks the exact wire representation. No recursion or allocations here.
fn preflight(bytes: &[u8]) -> Result<()> {
    preflight_bounded(bytes, MAX_ARTIFACT_BYTES, MAX_JSON_DEPTH)
}

fn preflight_bounded(bytes: &[u8], max_bytes: usize, max_depth: usize) -> Result<()> {
    limit("artifact bytes", bytes.len(), max_bytes)?;
    let mut depth = 0usize;
    let mut tokens = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => {
                depth += 1;
                limit("JSON depth", depth, max_depth)?;
                tokens += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1).ok_or(ProofReplayError::NonCanonical)?;
                i += 1;
            }
            b'"' => {
                tokens += 1;
                i += 1;
                loop {
                    match bytes.get(i) {
                        Some(b'\\') => i += 2,
                        Some(b'"') => {
                            i += 1;
                            break;
                        }
                        Some(_) => i += 1,
                        None => return Err(ProofReplayError::NonCanonical),
                    }
                }
            }
            b' ' | b'\r' | b'\n' | b'\t' | b',' | b':' => i += 1,
            _ => {
                tokens += 1;
                i += 1;
                while i < bytes.len()
                    && !matches!(
                        bytes[i],
                        b'{' | b'}'
                            | b'['
                            | b']'
                            | b'"'
                            | b' '
                            | b'\r'
                            | b'\n'
                            | b'\t'
                            | b','
                            | b':'
                    )
                {
                    i += 1;
                }
            }
        }
        limit("JSON tokens", tokens, MAX_JSON_TOKENS)?;
    }
    if depth != 0 {
        return Err(ProofReplayError::NonCanonical);
    }
    Ok(())
}

// Bound output allocation even for mutated in-memory artifacts. AST limits
// additionally bound serializer recursion before this writer is used.
struct BoundedWriter {
    bytes: Vec<u8>,
    limit: usize,
}

impl io::Write for BoundedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::Error::other("proof replay bytes limit exceeded"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn bounded_json(value: &impl Serialize) -> Result<Vec<u8>> {
    bounded_json_with_limit(value, MAX_ARTIFACT_BYTES)
}

fn bounded_json_with_limit(value: &impl Serialize, max_bytes: usize) -> Result<Vec<u8>> {
    let mut output = BoundedWriter {
        bytes: Vec::new(),
        limit: max_bytes,
    };
    serde_json::to_writer(&mut output, value).map_err(|error| {
        if error.is_io() {
            ProofReplayError::LimitExceeded {
                resource: "artifact bytes",
                limit: max_bytes,
            }
        } else {
            ProofReplayError::Json(error)
        }
    })?;
    Ok(output.bytes)
}

// All recursive AST positions, including evidence annotations, share one
// structural budget. Traversal is iterative to reject deep in-memory values
// before calling derived serialization, equality, or the checker.
enum Node<'a> {
    Term(&'a Term),
    Proposition(&'a Proposition),
    Evidence(&'a Evidence),
}

// The explicit legacy gate stays independent of the Serde representation.
// The symbolic domain visits exactly the same AST positions, including proof
// annotations, and imposes a cumulative budget on literal bytes.
enum AstDomain {
    Legacy,
    SymbolicString { found: bool, literal_bytes: usize },
}

impl AstDomain {
    fn sort(&mut self, sort: Sort) -> Result<()> {
        if sort == Sort::String {
            self.symbolic(0)?;
        }
        Ok(())
    }

    fn symbolic(&mut self, bytes: usize) -> Result<()> {
        match self {
            Self::Legacy => Err(ProofReplayError::UnadmittedSymbolicString),
            Self::SymbolicString {
                found,
                literal_bytes,
            } => {
                *found = true;
                *literal_bytes += bytes;
                limit(
                    "symbolic String literal bytes",
                    *literal_bytes,
                    symbolic_string::MAX_TOTAL_LITERAL_BYTES,
                )
            }
        }
    }

    fn finish(self) -> Result<()> {
        match self {
            Self::SymbolicString { found: false, .. } => {
                Err(ProofReplayError::MissingSymbolicString)
            }
            _ => Ok(()),
        }
    }
}

fn bound_ast(declarations: &[Declaration]) -> Result<()> {
    bound_ast_in_domain(declarations, AstDomain::Legacy)
}

fn bound_ast_in_domain(declarations: &[Declaration], mut domain: AstDomain) -> Result<()> {
    limit("declarations", declarations.len(), MAX_DECLARATIONS)?;
    use Node::{Evidence as E, Proposition as P, Term as T};
    let mut nodes = 0;
    let mut pending = Vec::new();
    for declaration in declarations {
        match declaration {
            Declaration::Definition { sort, body, .. } => {
                domain.sort(*sort)?;
                pending.push((T(body), 1));
            }
            Declaration::Theorem {
                proposition,
                evidence,
                ..
            } => {
                pending.push((P(proposition), 1));
                pending.push((E(evidence), 1));
            }
        }
        while let Some((node, depth)) = pending.pop() {
            nodes += 1;
            limit("AST nodes", nodes, MAX_AST_NODES)?;
            limit("AST depth", depth, MAX_AST_DEPTH)?;
            let mut push = |child| pending.push((child, depth + 1));
            match node {
                T(Term::If(c, a, b)) => {
                    push(T(c));
                    push(T(a));
                    push(T(b));
                }
                T(Term::Unary(_, arg)) => push(T(arg)),
                T(Term::Binary(_, a, b)) => {
                    push(T(a));
                    push(T(b));
                }
                T(Term::StringLiteral(value)) => domain.symbolic(value.bytes().len())?,
                T(
                    Term::Bool(_)
                    | Term::Int(_)
                    | Term::Nat(_)
                    | Term::Var(_)
                    | Term::Definition(_),
                ) => {}
                P(Proposition::Equal(a, b)) => {
                    push(T(a));
                    push(T(b));
                }
                P(Proposition::Forall(sort, body) | Proposition::Exists(sort, body)) => {
                    domain.sort(*sort)?;
                    push(P(body));
                }
                P(Proposition::Implies(a, b) | Proposition::And(a, b) | Proposition::Or(a, b)) => {
                    push(P(a));
                    push(P(b));
                }
                P(Proposition::GroundStringEqual(_)) => {
                    return Err(ProofReplayError::UnadmittedGroundString)
                }
                P(Proposition::True | Proposition::False) => {}
                E(
                    Evidence::Truth
                    | Evidence::Refl
                    | Evidence::Assumption(_)
                    | Evidence::Theorem(_),
                ) => {}
                E(
                    Evidence::ForallIntro(e)
                    | Evidence::ImpliesIntro(e)
                    | Evidence::OrLeft(e)
                    | Evidence::OrRight(e)
                    | Evidence::FalseElim(e),
                ) => push(E(e)),
                E(Evidence::AndIntro(a, b)) => {
                    push(E(a));
                    push(E(b));
                }
                E(Evidence::ExistsIntro { witness, evidence }) => {
                    push(T(witness));
                    push(E(evidence));
                }
                E(Evidence::Apply {
                    premise,
                    implication,
                    argument,
                }) => {
                    push(P(premise));
                    push(E(implication));
                    push(E(argument));
                }
                E(Evidence::Instantiate {
                    sort,
                    body,
                    universal,
                    witness,
                }) => {
                    domain.sort(*sort)?;
                    push(P(body));
                    push(E(universal));
                    push(T(witness));
                }
                E(
                    Evidence::AndLeft { right, conjunction }
                    | Evidence::AndRight {
                        left: right,
                        conjunction,
                    },
                ) => {
                    push(P(right));
                    push(E(conjunction));
                }
                E(Evidence::OrElim {
                    left,
                    right,
                    disjunction,
                    left_case,
                    right_case,
                }) => {
                    push(P(left));
                    push(P(right));
                    push(E(disjunction));
                    push(E(left_case));
                    push(E(right_case));
                }
                E(Evidence::Transport {
                    sort,
                    from,
                    to,
                    predicate,
                    equality,
                    evidence,
                }) => {
                    domain.sort(*sort)?;
                    push(T(from));
                    push(T(to));
                    push(P(predicate));
                    push(E(equality));
                    push(E(evidence));
                }
                E(Evidence::BoolCases {
                    on_false, on_true, ..
                }) => {
                    push(E(on_false));
                    push(E(on_true));
                }
            }
        }
    }
    domain.finish()
}

fn target(r: &ProofRequirement) -> (&str, &str, &str, usize, &str) {
    let r = &r.requirement;
    (&r.package, &r.module, &r.function, r.arity, &r.signature)
}

fn validate_requirement_fields(r: &Requirement) -> Result<usize> {
    let mut bytes = 0;
    for (field, value) in [
        ("package", &r.package),
        ("module", &r.module),
        ("function", &r.function),
        ("signature", &r.signature),
        ("access", &r.access),
        ("requirement_digest", &r.requirement_digest),
    ] {
        limit(field, value.len(), MAX_REQUIREMENT_FIELD_BYTES)?;
        bytes += value.len();
        if value.is_empty() {
            return Err(ProofReplayError::InvalidRequirement(field));
        }
    }
    if !matches!(r.access.as_str(), "theorem" | "public" | "private") {
        return Err(ProofReplayError::InvalidRequirement("access"));
    }
    if r.requirement_digest.len() != 64
        || !r
            .requirement_digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ProofReplayError::InvalidRequirement("requirement_digest"));
    }
    if r.arity > MAX_AST_DEPTH {
        return Err(ProofReplayError::InvalidRequirement("arity"));
    }
    Ok(bytes)
}

fn validate_requirement_fields_all(requirements: &[ProofRequirement]) -> Result<()> {
    limit("requirements", requirements.len(), MAX_REQUIREMENTS)?;
    let mut bytes = 0usize;
    for requirement in requirements {
        bytes += validate_requirement_fields(&requirement.requirement)?;
        limit("requirement bytes", bytes, MAX_ARTIFACT_BYTES)?;
    }
    Ok(())
}

fn validate_arity(r: &Requirement, proposition: &Proposition) -> Result<()> {
    // Named theorem source parameters may be value binders or hypotheses.
    // Additional logical connectives in the declared body are indistinguishable
    // from parameters in this model, so this establishes only a lower bound.
    // Public/private result laws use only value parameters.
    let mut p = proposition;
    for _ in 0..r.arity {
        p = match p {
            Proposition::Forall(_, body) => body,
            Proposition::Implies(_, body) if r.access == "theorem" => body,
            _ => return Err(ProofReplayError::InvalidRequirement("arity")),
        };
    }
    if r.access != "theorem" && matches!(p, Proposition::Forall(..)) {
        return Err(ProofReplayError::InvalidRequirement("arity"));
    }
    Ok(())
}

fn validate_bindings(
    requirements: &[ProofRequirement],
    declarations: &[Declaration],
) -> Result<()> {
    validate_requirement_fields_all(requirements)?;
    if requirements.is_empty() {
        return Err(ProofReplayError::InvalidRequirement("empty inventory"));
    }
    let mut ids = BTreeSet::new();
    let mut theorems = BTreeMap::new();
    for declaration in declarations {
        let id = match declaration {
            Declaration::Definition { id, .. } => id,
            Declaration::Theorem {
                id, proposition, ..
            } => {
                theorems.insert(*id, proposition);
                id
            }
        };
        if !ids.insert(*id) {
            return Err(ProofReplayError::DuplicateDeclaration(*id));
        }
    }
    let mut previous = None;
    for requirement in requirements {
        let key = target(requirement);
        if let Some(prior) = previous {
            if prior == key {
                return Err(ProofReplayError::DuplicateRequirement);
            }
            if prior > key {
                return Err(ProofReplayError::NonCanonical);
            }
        }
        previous = Some(key);
        let prop = theorems
            .get(&requirement.theorem)
            .ok_or(ProofReplayError::MissingTheorem(requirement.theorem))?;
        validate_arity(&requirement.requirement, prop)?;
    }
    let mut bound = BTreeSet::new();
    for requirement in requirements {
        if !bound.insert(requirement.theorem) {
            return Err(ProofReplayError::DuplicateTheoremBinding(
                requirement.theorem,
            ));
        }
    }
    if let Some(id) = theorems.keys().find(|id| !bound.contains(*id)) {
        return Err(ProofReplayError::OmittedTheorem(*id));
    }
    Ok(())
}

// Dedicated borrowed semantic projection: every semantic field is included,
// only theorem evidence is excluded. Do not normalize or reindex declarations.
#[derive(Serialize, PartialEq, Eq)]
enum SemanticDeclaration<'a> {
    Definition {
        id: DeclarationId,
        sort: proof::Sort,
        body: &'a Term,
    },
    Theorem {
        id: DeclarationId,
        proposition: &'a Proposition,
    },
}

impl<'a> From<&'a Declaration> for SemanticDeclaration<'a> {
    fn from(d: &'a Declaration) -> Self {
        match d {
            Declaration::Definition { id, sort, body } => Self::Definition {
                id: *id,
                sort: *sort,
                body,
            },
            Declaration::Theorem {
                id, proposition, ..
            } => Self::Theorem {
                id: *id,
                proposition,
            },
        }
    }
}

fn obligation_digest(
    requirements: &[ProofRequirement],
    declarations: &[Declaration],
    source_model_digest: Option<[u8; 32]>,
) -> Result<String> {
    let semantic: Vec<_> = declarations.iter().map(SemanticDeclaration::from).collect();
    let payload = bounded_json(&(source_model_digest, requirements, semantic))?;
    let mut hash = Sha256::new();
    hash.update(OBLIGATION_DOMAIN);
    hash.update(MODEL_VERSION.to_le_bytes());
    hash.update(SEMANTICS_VERSION.to_le_bytes());
    hash.update((payload.len() as u32).to_le_bytes());
    hash.update(payload);
    Ok(format!("{:x}", hash.finalize()))
}

// Compare against a freshly supplied semantic context, never trust a digest
// alone. The saved side has already been structurally bounded and checked.
fn match_expected_semantics(
    saved_requirements: &[ProofRequirement],
    saved_declarations: &[Declaration],
    requirements: &[ProofRequirement],
    declarations: &[Declaration],
) -> Result<()> {
    if requirements.len() != saved_requirements.len() {
        return Err(ProofReplayError::ProjectRequirementMismatch);
    }
    validate_requirement_fields_all(requirements)
        .map_err(|_| ProofReplayError::ProjectRequirementMismatch)?;
    let mut ordered: Vec<_> = requirements.iter().collect();
    ordered.sort_by(|a, b| target(a).cmp(&target(b)));
    if !saved_requirements.iter().eq(ordered) {
        return Err(ProofReplayError::ProjectRequirementMismatch);
    }
    // The artifact side is already depth/size bounded. Structural
    // comparison visits only matching prefixes of the regenerated trees.
    if declarations.len() != saved_declarations.len()
        || !saved_declarations
            .iter()
            .map(SemanticDeclaration::from)
            .eq(declarations.iter().map(SemanticDeclaration::from))
    {
        return Err(ProofReplayError::ProjectDeclarationMismatch);
    }
    Ok(())
}

impl ProofArtifact {
    /// Construct an unbound artifact for a pure logic model.
    pub fn new(
        requirements: Vec<ProofRequirement>,
        declarations: Vec<Declaration>,
    ) -> Result<Self> {
        Self::new_with_source_model(requirements, declarations, None)
    }

    /// Construct an artifact carrying the caller's extracted source-model
    /// identity. The digest does not establish the validity of extraction.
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
        let mut artifact = Self {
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
        artifact.check_structure()?;
        artifact.obligation_digest = obligation_digest(
            &artifact.requirements,
            &artifact.declarations,
            artifact.source_model_digest,
        )?;
        artifact.encode()?;
        Ok(artifact)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        preflight(bytes)?;
        let mut deserializer = serde_json::Deserializer::from_slice(bytes);
        let artifact =
            WireArtifact::deserialize(&mut deserializer).map_err(ProofReplayError::Json)?;
        deserializer.end().map_err(ProofReplayError::Json)?;
        artifact.check_structure()?;
        let canonical = artifact.canonical_json()?;
        if canonical != bytes {
            return Err(ProofReplayError::NonCanonical);
        }
        artifact.check_digest_and_evidence()?;
        Ok(artifact)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check_structure()?;
        let bytes = self.canonical_json()?;
        self.check_digest_and_evidence()?;
        Ok(bytes)
    }

    pub fn check(&self) -> Result<()> {
        self.encode().map(|_| ())
    }

    /// Semantic-only replay for a regenerated named logic model with no
    /// executable imports. The caller must enforce that restriction.
    /// Bound artifacts require `check_project_bound` instead.
    /// This does not establish that a current project proof script is valid.
    pub fn check_project(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
    ) -> Result<()> {
        if self.source_model_digest.is_some() {
            return Err(ProofReplayError::ProjectSourceModelMismatch);
        }
        self.check_project_semantic(requirements, declarations)
    }

    /// Replay saved evidence against the complete regenerated semantic model
    /// and freshly extracted executable source-model digest. A missing or
    /// differing binding is rejected. The digest is provenance, not evidence.
    /// This does not establish that a current project proof script is valid.
    pub fn check_project_bound(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
        digest: [u8; 32],
    ) -> Result<()> {
        if self.source_model_digest != Some(digest) {
            return Err(ProofReplayError::ProjectSourceModelMismatch);
        }
        self.check_project_semantic(requirements, declarations)
    }

    fn check_project_semantic(
        &self,
        requirements: &[ProofRequirement],
        declarations: &[Declaration],
    ) -> Result<()> {
        self.check()?;
        match_expected_semantics(
            &self.requirements,
            &self.declarations,
            requirements,
            declarations,
        )
    }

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
                return Err(ProofReplayError::UnsupportedHeader(field));
            }
        }
        if self.obligation_digest.len() != 64
            || !self
                .obligation_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ProofReplayError::ObligationDigestMismatch);
        }
        bound_ast(&self.declarations)?;
        validate_bindings(&self.requirements, &self.declarations)
    }

    fn canonical_json(&self) -> Result<Vec<u8>> {
        let bytes = bounded_json(self)?;
        preflight(&bytes)?;
        Ok(bytes)
    }

    fn check_digest_and_evidence(&self) -> Result<()> {
        if self.obligation_digest
            != obligation_digest(
                &self.requirements,
                &self.declarations,
                self.source_model_digest,
            )?
        {
            return Err(ProofReplayError::ObligationDigestMismatch);
        }
        CheckedEnvironment::check_declarations(&self.declarations, proof::Limits::default())
            .map(|_| ())
            .map_err(ProofReplayError::Evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proof::Sort;

    fn id(ordinal: u32) -> DeclarationId {
        DeclarationId {
            module: [0; 32],
            ordinal,
        }
    }

    fn requirement(name: &str, ordinal: u32, arity: usize) -> ProofRequirement {
        ProofRequirement {
            requirement: Requirement {
                package: "example".into(),
                module: "<logic>".into(),
                function: name.into(),
                arity,
                signature: "Prop".into(),
                access: "theorem".into(),
                requirement_digest: "a".repeat(64),
            },
            theorem: id(ordinal),
        }
    }

    fn fixture() -> ProofArtifact {
        ProofArtifact::new(
            vec![requirement("z_first", 1, 1), requirement("a_second", 2, 1)],
            vec![
                Declaration::Definition {
                    id: id(0),
                    sort: Sort::Int,
                    body: Term::Int(i64::MIN),
                },
                Declaration::Theorem {
                    id: id(1),
                    proposition: Proposition::Forall(
                        Sort::Bool,
                        Box::new(Proposition::Equal(
                            Term::Definition(id(0)),
                            Term::Int(i64::MIN),
                        )),
                    ),
                    evidence: Evidence::ForallIntro(Box::new(Evidence::Refl)),
                },
                Declaration::Theorem {
                    id: id(2),
                    proposition: Proposition::Forall(
                        Sort::Bool,
                        Box::new(Proposition::Equal(
                            Term::Definition(id(0)),
                            Term::Int(i64::MIN),
                        )),
                    ),
                    evidence: Evidence::Theorem(id(1)),
                },
            ],
        )
        .unwrap()
    }

    #[test]
    fn symbolic_string_syntax_cannot_enter_legacy_artifact_domains() {
        use crate::ground_literal::StringLiteral;
        use crate::proof_independent;
        let literal = Term::StringLiteral(StringLiteral::from_bytes(b"a").unwrap());
        assert!(serde_json::to_vec(&Sort::String).is_err());
        assert!(serde_json::from_str::<Sort>(r#""String""#).is_err());
        assert!(serde_json::to_vec(&literal).is_err());
        assert!(serde_json::from_str::<Term>(r#"{"StringLiteral":"a"}"#).is_err());

        let same = Proposition::Equal(Term::Var(0), Term::Var(0));
        let refl = Evidence::ForallIntro(Box::new(Evidence::Refl));
        let cases = [
            (
                Proposition::Forall(Sort::String, Box::new(same.clone())),
                refl,
            ),
            (
                Proposition::Exists(Sort::String, Box::new(same.clone())),
                Evidence::ExistsIntro {
                    witness: literal.clone(),
                    evidence: Box::new(Evidence::Refl),
                },
            ),
            (
                Proposition::Equal(literal.clone(), literal.clone()),
                Evidence::Refl,
            ),
            // Even a scalar goal with a valid String-only evidence annotation
            // is outside the legacy artifact domain.
            (
                Proposition::True,
                Evidence::Instantiate {
                    sort: Sort::String,
                    body: Proposition::True,
                    universal: Box::new(Evidence::ForallIntro(Box::new(Evidence::Truth))),
                    witness: literal.clone(),
                },
            ),
            (
                Proposition::True,
                Evidence::Transport {
                    sort: Sort::String,
                    from: literal.clone(),
                    to: literal.clone(),
                    predicate: Proposition::True,
                    equality: Box::new(Evidence::Refl),
                    evidence: Box::new(Evidence::Truth),
                },
            ),
            (
                Proposition::True,
                Evidence::Apply {
                    premise: Proposition::Equal(literal.clone(), literal.clone()),
                    implication: Box::new(Evidence::ImpliesIntro(Box::new(Evidence::Truth))),
                    argument: Box::new(Evidence::Refl),
                },
            ),
        ];
        for (proposition, evidence) in cases {
            let declaration = Declaration::Theorem {
                id: id(0),
                proposition,
                evidence,
            };
            let declarations = vec![declaration];
            assert!(CheckedEnvironment::check_declarations(
                &declarations,
                proof::Limits::default()
            )
            .is_ok());
            assert!(
                proof_independent::check_declarations(&declarations, proof::Limits::default())
                    .is_ok()
            );
            assert!(matches!(
                ProofArtifact::new(vec![requirement("held", 0, 0)], declarations.clone()),
                Err(ProofReplayError::UnadmittedSymbolicString)
            ));
            assert!(matches!(
                ProofArtifact::new_bound(
                    vec![requirement("held", 0, 0)],
                    declarations.clone(),
                    [1; 32]
                ),
                Err(ProofReplayError::UnadmittedSymbolicString)
            ));
            assert!(matches!(
                closed_string::ClosedStringArtifact::new(
                    requirement("held", 0, 0),
                    &declarations[0]
                ),
                Err(closed_string::ClosedStringReplayError::UnsupportedJudgement)
            ));
        }
        let declaration = Declaration::Definition {
            id: id(0),
            sort: Sort::String,
            body: literal,
        };
        assert!(matches!(
            ProofArtifact::new(vec![], vec![declaration]),
            Err(ProofReplayError::UnadmittedSymbolicString)
        ));
        let old = fixture();
        let encoded = old.encode().unwrap();
        // Wire tags cannot be imported through old artifact decoders.
        let text = String::from_utf8(encoded).unwrap();
        assert!(ProofArtifact::decode(text.replace("\"Bool\"", "\"String\"").as_bytes()).is_err());
        // A regenerated symbolic theorem cannot stand in for an old
        // artifact's scalar proposition, even with the same requirement.
        let mut changed = old.declarations.clone();
        let Declaration::Theorem { proposition, .. } = &mut changed[1] else {
            panic!("expected theorem")
        };
        *proposition = Proposition::Forall(Sort::String, Box::new(same));
        assert!(matches!(
            old.check_project(&old.requirements, &changed),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
        let bound =
            ProofArtifact::new_bound(old.requirements.clone(), old.declarations.clone(), [1; 32])
                .unwrap();
        assert!(matches!(
            bound.check_project_bound(&bound.requirements, &changed, [1; 32]),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
    }

    #[test]
    fn closed_string_equality_cannot_enter_existing_artifact_formats() {
        let ground = Proposition::GroundStringEqual(
            crate::ground_literal::GroundStringEquality::from_byte_literals(b"a", b"a").unwrap(),
        );
        assert!(serde_json::to_vec(&ground).is_err());
        assert!(serde_json::from_str::<Proposition>(r#"{"GroundStringEqual":["a","a"]}"#).is_err());
        assert!(serde_json::from_str::<proof::Sort>(r#""String""#).is_err());
        assert!(serde_json::from_str::<Term>(r#"{"String":"a"}"#).is_err());

        for (proposition, evidence) in [
            (ground.clone(), Evidence::Refl),
            (
                Proposition::And(Box::new(Proposition::True), Box::new(ground.clone())),
                Evidence::AndIntro(Box::new(Evidence::Truth), Box::new(Evidence::Refl)),
            ),
            (
                Proposition::True,
                Evidence::Apply {
                    premise: ground.clone(),
                    implication: Box::new(Evidence::ImpliesIntro(Box::new(Evidence::Truth))),
                    argument: Box::new(Evidence::Refl),
                },
            ),
        ] {
            let declarations = vec![Declaration::Theorem {
                id: id(0),
                proposition,
                evidence,
            }];
            assert!(CheckedEnvironment::check_declarations(
                &declarations,
                proof::Limits::default()
            )
            .is_ok());
            assert!(matches!(
                ProofArtifact::new(vec![requirement("held", 0, 0)], declarations.clone()),
                Err(ProofReplayError::UnadmittedGroundString)
            ));
            assert!(matches!(
                ProofArtifact::new_bound(vec![requirement("held", 0, 0)], declarations, [1; 32]),
                Err(ProofReplayError::UnadmittedGroundString)
            ));
        }

        let old = ProofArtifact::new(
            vec![requirement("held", 0, 0)],
            vec![Declaration::Theorem {
                id: id(0),
                proposition: Proposition::True,
                evidence: Evidence::Truth,
            }],
        )
        .unwrap();
        let mut replaced = old.declarations.clone();
        let Declaration::Theorem { proposition, .. } = &mut replaced[0] else {
            unreachable!()
        };
        *proposition = ground;
        assert!(matches!(
            old.check_project(&old.requirements, &replaced),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
        let wire = String::from_utf8(old.encode().unwrap()).unwrap().replace(
            r#""proposition":"True""#,
            r#""proposition":{"GroundStringEqual":["a","a"]}"#,
        );
        assert!(matches!(
            ProofArtifact::decode(wire.as_bytes()),
            Err(ProofReplayError::Json(_))
        ));
    }

    // Golden vector fixes the compact externally tagged wire syntax and the
    // semantic digest independently of a fixture populated by the compiler.
    #[test]
    fn golden_proof_replay() {
        let module = "[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]";
        let wire_id = format!(r#"{{"module":{module},"ordinal":0}}"#);
        let artifact = ProofArtifact::new(
            vec![requirement("truth", 0, 0)],
            vec![Declaration::Theorem {
                id: id(0),
                proposition: Proposition::True,
                evidence: Evidence::Truth,
            }],
        )
        .unwrap();
        let golden = format!(
            concat!(
                r#"{{"format":"mesh-native-proof-replay","artifact_version":2,"model_version":1,"semantics_version":1,"evidence_version":1,"verifier_version":1,"evidence_kind":"first-order-proof","hash_algorithm":"sha256","source_model_digest":null,"#,
                r#""requirements":[{{"requirement":{{"package":"example","module":"<logic>","function":"truth","arity":0,"signature":"Prop","access":"theorem","requirement_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}},"theorem":{id}}}],"#,
                r#""declarations":[{{"Theorem":{{"id":{id},"proposition":"True","evidence":"Truth"}}}}],"obligation_digest":"ab3a1aefd2699884d4b95900ae2eee9d9d0f0ffa0c425fda8927d82a75299022"}}"#
            ),
            id = wire_id
        );
        assert_eq!(artifact.encode().unwrap(), golden.as_bytes());
        assert_eq!(ProofArtifact::decode(golden.as_bytes()).unwrap(), artifact);
        let bound =
            ProofArtifact::new_bound(artifact.requirements, artifact.declarations, [42; 32])
                .unwrap();
        let bound_golden = golden
            .replace(
                "\"source_model_digest\":null",
                &format!("\"source_model_digest\":[{}]", "42,".repeat(31) + "42"),
            )
            .replace(
                "ab3a1aefd2699884d4b95900ae2eee9d9d0f0ffa0c425fda8927d82a75299022",
                "9d1188eafcdf7d4142684c7215007b28cd15320119323ee819a703e6fc82b84f",
            );
        assert_eq!(bound.encode().unwrap(), bound_golden.as_bytes());
        assert_eq!(
            ProofArtifact::decode(bound_golden.as_bytes()).unwrap(),
            bound
        );
    }

    #[test]
    fn positive_round_trip_and_order_independent_inventory() {
        let artifact = fixture();
        assert_eq!(artifact.source_model_digest, None);
        let bytes = artifact.encode().unwrap();
        assert_eq!(ProofArtifact::decode(&bytes).unwrap(), artifact);
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains("-9223372036854775808"));
        let mut requirements = artifact.requirements.clone();
        requirements.reverse();
        artifact
            .check_project(&requirements, &artifact.declarations)
            .unwrap();
        assert_eq!(
            ProofArtifact::new(requirements, artifact.declarations.clone()).unwrap(),
            artifact
        );
    }

    #[test]
    fn evidence_is_checked_but_not_semantic_identity() {
        let artifact = fixture();
        let mut changed = artifact.declarations.clone();
        if let Declaration::Theorem { evidence, .. } = &mut changed[2] {
            *evidence = Evidence::ForallIntro(Box::new(Evidence::Refl));
        }
        let other = ProofArtifact::new(artifact.requirements.clone(), changed.clone()).unwrap();
        assert_eq!(other.obligation_digest, artifact.obligation_digest);
        assert_ne!(other.encode().unwrap(), artifact.encode().unwrap());
        artifact
            .check_project(&other.requirements, &other.declarations)
            .unwrap();

        if let Declaration::Theorem { evidence, .. } = &mut changed[2] {
            *evidence = Evidence::Truth;
        }
        let mut forged = artifact.clone();
        forged.declarations = changed;
        assert!(matches!(forged.check(), Err(ProofReplayError::Evidence(_))));
        assert!(forged.encode().is_err());
        assert!(ProofArtifact::decode(&serde_json::to_vec(&forged).unwrap()).is_err());
        // Saved proof may establish the regenerated proposition even when
        // the project proof itself is absent/invalid. Callers must not treat
        // project replay as a verification of the current script.
        artifact
            .check_project(&forged.requirements, &forged.declarations)
            .unwrap();
    }

    #[test]
    fn exact_project_identity_and_digest() {
        let artifact = fixture();
        let mut changed = artifact.clone();
        changed.requirements[0].requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            changed.check(),
            Err(ProofReplayError::ObligationDigestMismatch)
        ));
        assert!(matches!(
            artifact.check_project(&changed.requirements, &changed.declarations),
            Err(ProofReplayError::ProjectRequirementMismatch)
        ));
        changed = artifact.clone();
        if let Declaration::Definition { body, .. } = &mut changed.declarations[0] {
            *body = Term::Int(0);
        }
        assert!(matches!(
            changed.check(),
            Err(ProofReplayError::ObligationDigestMismatch)
        ));
        assert!(matches!(
            artifact.check_project(&changed.requirements, &changed.declarations),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
        // A correct digest is insufficient when the new proposition is false.
        changed.obligation_digest = obligation_digest(
            &changed.requirements,
            &changed.declarations,
            changed.source_model_digest,
        )
        .unwrap();
        assert!(matches!(
            changed.check(),
            Err(ProofReplayError::Evidence(_))
        ));
        changed = artifact.clone();
        if let Declaration::Theorem { proposition, .. } = &mut changed.declarations[2] {
            *proposition = Proposition::True;
        }
        assert!(matches!(
            artifact.check_project(&changed.requirements, &changed.declarations),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
        changed = artifact.clone();
        changed.declarations.swap(1, 2);
        assert!(matches!(
            artifact.check_project(&changed.requirements, &changed.declarations),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));
    }

    #[test]
    fn bound_project_requires_exact_source_identity_and_semantic_model() {
        let unbound = fixture();
        let digest = [42; 32];
        let bound = ProofArtifact::new_bound(
            unbound.requirements.clone(),
            unbound.declarations.clone(),
            digest,
        )
        .unwrap();
        assert_eq!(bound.source_model_digest, Some(digest));
        assert_ne!(bound.obligation_digest, unbound.obligation_digest);
        let mut requirements = bound.requirements.clone();
        requirements.reverse();
        bound
            .check_project_bound(&requirements, &bound.declarations, digest)
            .unwrap();
        assert!(matches!(
            unbound.check_project_bound(&requirements, &bound.declarations, digest),
            Err(ProofReplayError::ProjectSourceModelMismatch)
        ));
        assert!(matches!(
            bound.check_project_bound(&requirements, &bound.declarations, [43; 32]),
            Err(ProofReplayError::ProjectSourceModelMismatch)
        ));
        assert!(matches!(
            bound.check_project(&requirements, &bound.declarations),
            Err(ProofReplayError::ProjectSourceModelMismatch)
        ));

        let different_source =
            ProofArtifact::new_bound(requirements.clone(), bound.declarations.clone(), [43; 32])
                .unwrap();
        assert_ne!(different_source.obligation_digest, bound.obligation_digest);

        requirements[0].requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            bound.check_project_bound(&requirements, &bound.declarations, digest),
            Err(ProofReplayError::ProjectRequirementMismatch)
        ));
        let mut declarations = bound.declarations.clone();
        if let Declaration::Definition { body, .. } = &mut declarations[0] {
            *body = Term::Int(0);
        }
        assert!(matches!(
            bound.check_project_bound(&bound.requirements, &declarations, digest),
            Err(ProofReplayError::ProjectDeclarationMismatch)
        ));

        // Changing the proof script alone preserves the bound obligation.
        let mut declarations = bound.declarations.clone();
        if let Declaration::Theorem { evidence, .. } = &mut declarations[2] {
            *evidence = Evidence::ForallIntro(Box::new(Evidence::Refl));
        }
        let alternative =
            ProofArtifact::new_bound(bound.requirements.clone(), declarations, digest).unwrap();
        assert_eq!(alternative.obligation_digest, bound.obligation_digest);
        bound
            .check_project_bound(&alternative.requirements, &alternative.declarations, digest)
            .unwrap();

        let mut forged = bound.clone();
        if let Declaration::Theorem { evidence, .. } = &mut forged.declarations[2] {
            *evidence = Evidence::Truth;
        }
        assert!(matches!(
            forged.check_project_bound(&bound.requirements, &bound.declarations, digest),
            Err(ProofReplayError::Evidence(_))
        ));
    }

    #[test]
    fn source_model_identity_is_hashed_and_wire_is_strict() {
        let unbound = fixture();
        let bound = ProofArtifact::new_bound(
            unbound.requirements.clone(),
            unbound.declarations.clone(),
            [42; 32],
        )
        .unwrap();
        for (artifact, mutated_digest) in [
            (unbound.clone(), Some([42; 32])),
            (bound.clone(), None),
            (bound.clone(), Some([43; 32])),
        ] {
            let mut changed = artifact.clone();
            changed.source_model_digest = mutated_digest;
            assert!(matches!(
                changed.check(),
                Err(ProofReplayError::ObligationDigestMismatch)
            ));
            assert!(matches!(
                ProofArtifact::decode(&serde_json::to_vec(&changed).unwrap()),
                Err(ProofReplayError::ObligationDigestMismatch)
            ));
        }

        let json = String::from_utf8(unbound.encode().unwrap()).unwrap();
        for bad in [
            json.replace("\"source_model_digest\":null,", ""),
            json.replace(
                "\"source_model_digest\":null",
                "\"source_model_digest\":null,\"source_model_digest\":null",
            ),
        ] {
            assert_ne!(bad, json);
            assert!(ProofArtifact::decode(bad.as_bytes()).is_err());
        }
        for malformed in [
            "\"\"".into(),
            format!("\"{}\"", "2a".repeat(32)),
            "[]".into(),
            format!("[{}0]", "0,".repeat(30)),
            format!("[{}0]", "0,".repeat(32)),
            format!("[{}256]", "0,".repeat(31)),
            format!("[{}-1]", "0,".repeat(31)),
            format!("[{}0.0]", "0,".repeat(31)),
            format!("[{}null]", "0,".repeat(31)),
        ] {
            let bad = json.replace(
                "\"source_model_digest\":null",
                &format!("\"source_model_digest\":{malformed}"),
            );
            assert!(
                ProofArtifact::decode(bad.as_bytes()).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn exact_requirement_coverage() {
        let artifact = fixture();
        let make = |reqs| ProofArtifact::new(reqs, artifact.declarations.clone());
        assert!(make(vec![]).is_err());
        assert!(matches!(
            make(vec![artifact.requirements[0].clone()]),
            Err(ProofReplayError::OmittedTheorem(_))
        ));
        let mut changed = artifact.requirements.clone();
        changed[0].theorem = id(0); // definition, not theorem
        assert!(matches!(
            make(changed.clone()),
            Err(ProofReplayError::MissingTheorem(_))
        ));
        changed[0].theorem = id(9); // undeclared
        assert!(matches!(
            make(changed),
            Err(ProofReplayError::MissingTheorem(_))
        ));
        let mut changed = artifact.requirements.clone();
        changed[0].theorem = changed[1].theorem;
        assert!(matches!(
            make(changed),
            Err(ProofReplayError::DuplicateTheoremBinding(_))
        ));
        let mut changed = artifact.requirements.clone();
        changed[0].requirement = changed[1].requirement.clone();
        changed[0].requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            make(changed),
            Err(ProofReplayError::DuplicateRequirement)
        ));
        let mut declarations = artifact.declarations.clone();
        declarations.push(declarations[0].clone());
        assert!(matches!(
            ProofArtifact::new(artifact.requirements, declarations),
            Err(ProofReplayError::DuplicateDeclaration(_))
        ));
    }

    #[test]
    fn validate_arity_access_and_fields() {
        let artifact = fixture();
        for access in ["public", "private", "theorem"] {
            let mut reqs = artifact.requirements.clone();
            reqs[0].requirement.access = access.into();
            ProofArtifact::new(reqs, artifact.declarations.clone()).unwrap();
        }
        let make = |reqs| ProofArtifact::new(reqs, artifact.declarations.clone());
        for arity in [2, usize::MAX] {
            let mut reqs = artifact.requirements.clone();
            reqs[0].requirement.arity = arity;
            assert!(matches!(
                make(reqs),
                Err(ProofReplayError::InvalidRequirement("arity"))
            ));
        }
        let mut reqs = artifact.requirements.clone();
        reqs[0].requirement.access = "invalid".into();
        assert!(matches!(
            make(reqs),
            Err(ProofReplayError::InvalidRequirement("access"))
        ));
        let mut reqs = artifact.requirements.clone();
        reqs[0].requirement.requirement_digest = "A".repeat(64);
        assert!(matches!(
            make(reqs),
            Err(ProofReplayError::InvalidRequirement("requirement_digest"))
        ));
        let mut reqs = artifact.requirements.clone();
        reqs[0].requirement.module = "".into();
        assert!(matches!(
            make(reqs),
            Err(ProofReplayError::InvalidRequirement("module"))
        ));
        let mut reqs = artifact.requirements.clone();
        reqs[0].requirement.signature = "x".repeat(MAX_REQUIREMENT_FIELD_BYTES + 1);
        assert!(matches!(
            make(reqs),
            Err(ProofReplayError::LimitExceeded { .. })
        ));
    }

    #[test]
    fn reject_noncanonical_unknown_duplicate_and_unsupported_wire() {
        let artifact = fixture();
        let json = String::from_utf8(artifact.encode().unwrap()).unwrap();
        for bad in [
            format!(" {json}"),
            format!("{json}\n"),
            format!("{json}{{}}"),
            json.replace("\"example\"", "\"\\u0065xample\""),
            json.replace("\"artifact_version\":2", "\"artifact_version\":1"),
            json.replace("\"artifact_version\":2", "\"artifact_version\":3"),
            json.replace(
                "\"artifact_version\":2",
                "\"artifact_version\":2,\"artifact_version\":2",
            ),
            json.replace("\"arity\":1", "\"arity\":1,\"extra\":0"),
            json.replace("\"ordinal\":0", "\"ordinal\":0,\"ordinal\":0"),
            json.replace("\"body\":", "\"extra\":\"True\",\"body\":"),
            json.replace("\"evidence\":", "\"proposition\":\"True\",\"evidence\":"),
            json.replace("\"Refl\"", "\"UnknownRule\""),
            json.replace("\"ordinal\":0", "\"ordinal\":-0"),
            json.replace("\"model_version\":1,", ""),
            json.replace(
                "\"obligation_digest\":",
                "\"extra\":0,\"obligation_digest\":",
            ),
        ] {
            assert_ne!(bad, json);
            assert!(
                ProofArtifact::decode(bad.as_bytes()).is_err(),
                "accepted {bad}"
            );
        }
        let mut unsorted = artifact.clone();
        unsorted.requirements.reverse();
        assert!(matches!(
            ProofArtifact::decode(&serde_json::to_vec(&unsorted).unwrap()),
            Err(ProofReplayError::NonCanonical)
        ));
        assert!(ProofArtifact::decode(&[0xff]).is_err());
        assert!(ProofArtifact::decode(&json.as_bytes()[..json.len() - 1]).is_err());
    }

    #[test]
    fn bounds_precede_recursive_deserialization_and_serialization() {
        assert!(matches!(
            ProofArtifact::decode(&vec![0; MAX_ARTIFACT_BYTES + 1]),
            Err(ProofReplayError::LimitExceeded {
                resource: "artifact bytes",
                ..
            })
        ));
        let deep = format!(
            "{}0{}",
            "[".repeat(MAX_JSON_DEPTH + 1),
            "]".repeat(MAX_JSON_DEPTH + 1)
        );
        assert!(matches!(
            ProofArtifact::decode(deep.as_bytes()),
            Err(ProofReplayError::LimitExceeded {
                resource: "JSON depth",
                ..
            })
        ));
        let many = format!("[{}0]", "0,".repeat(MAX_JSON_TOKENS));
        assert!(matches!(
            ProofArtifact::decode(many.as_bytes()),
            Err(ProofReplayError::LimitExceeded {
                resource: "JSON tokens",
                ..
            })
        ));
        let mut artifact = fixture();
        let mut e = Evidence::Truth;
        for _ in 0..MAX_AST_DEPTH {
            e = Evidence::ForallIntro(Box::new(e));
        }
        if let Declaration::Theorem { evidence, .. } = &mut artifact.declarations[1] {
            *evidence = e;
        }
        assert!(matches!(
            artifact.check(),
            Err(ProofReplayError::LimitExceeded {
                resource: "AST depth",
                ..
            })
        ));
        let mut artifact = fixture();
        let mut e = Evidence::Truth;
        for _ in 0..17 {
            e = Evidence::AndIntro(Box::new(e.clone()), Box::new(e));
        }
        if let Declaration::Theorem { evidence, .. } = &mut artifact.declarations[1] {
            *evidence = e;
        }
        assert!(matches!(
            artifact.check(),
            Err(ProofReplayError::LimitExceeded {
                resource: "AST nodes",
                ..
            })
        ));
    }

    #[test]
    fn raw_recursive_input_is_bounded_before_and_after_decode() {
        let artifact = ProofArtifact::new(
            vec![requirement("truth", 0, 0)],
            vec![Declaration::Theorem {
                id: id(0),
                proposition: Proposition::True,
                evidence: Evidence::Truth,
            }],
        )
        .unwrap();
        let json = String::from_utf8(artifact.encode().unwrap()).unwrap();
        let nested = |depth: usize| {
            let evidence = format!(
                "{}\"Truth\"{}",
                "{\"ForallIntro\":".repeat(depth),
                "}".repeat(depth)
            );
            json.replace(
                "\"evidence\":\"Truth\"",
                &format!("\"evidence\":{evidence}"),
            )
        };
        let before = nested(MAX_JSON_DEPTH);
        assert!(matches!(
            ProofArtifact::decode(before.as_bytes()),
            Err(ProofReplayError::LimitExceeded {
                resource: "JSON depth",
                ..
            })
        ));
        let after = nested(MAX_AST_DEPTH);
        assert!(matches!(
            ProofArtifact::decode(after.as_bytes()),
            Err(ProofReplayError::LimitExceeded {
                resource: "AST depth",
                ..
            })
        ));
    }

    #[test]
    fn nat_literals_and_escaped_identity_are_lossless() {
        let mut req = requirement(r#"name "quoted" \ [ { ] }"#, 0, 0);
        req.requirement.package = "é".into();
        let artifact = ProofArtifact::new(
            vec![req],
            vec![Declaration::Theorem {
                id: id(0),
                proposition: Proposition::Equal(Term::Nat(u64::MAX), Term::Nat(u64::MAX)),
                evidence: Evidence::Refl,
            }],
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains("18446744073709551615"));
        assert_eq!(ProofArtifact::decode(&bytes).unwrap(), artifact);
    }

    #[test]
    fn nested_wire_near_depth_limit() {
        let mut p = Proposition::True;
        let mut e = Evidence::Truth;
        for _ in 1..MAX_AST_DEPTH {
            p = Proposition::Forall(Sort::Nat, Box::new(p));
            e = Evidence::ForallIntro(Box::new(e));
        }
        let artifact = ProofArtifact::new(
            vec![requirement("deep", 0, 0)],
            vec![Declaration::Theorem {
                id: id(0),
                proposition: p,
                evidence: e,
            }],
        )
        .unwrap();
        assert_eq!(
            ProofArtifact::decode(&artifact.encode().unwrap()).unwrap(),
            artifact
        );
    }
}
