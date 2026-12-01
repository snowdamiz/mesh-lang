//! Experimental positive replay of concrete list result laws.
//!
//! Detached replay checks the stated model, not its source provenance.
//! Project-bound replay additionally compares the exact regenerated semantic
//! obligation and its source-model digest.
//! Both use the existing list checker; neither searches nor supplies an
//! independent verdict.

use crate::list_proof::{self, Definition, Evidence, Goal, Term, Type};
use crate::replay::{Requirement, MAX_REQUIREMENT_FIELD_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt, io};

pub const FORMAT: &str = "mesh-native-list-replay";
pub const ARTIFACT_VERSION: u32 = 2;
pub const MODEL_VERSION: u32 = 1;
pub const SEMANTICS_VERSION: u32 = 1;
pub const EVIDENCE_VERSION: u32 = 1;
pub const VERIFIER_VERSION: u32 = 1;
pub const EVIDENCE_KIND: &str = "list-proof";
pub const HASH_ALGORITHM: &str = "sha256";
pub const MAX_ARTIFACT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 96;
pub const MAX_JSON_TOKENS: usize = 1_000_000;
pub const MAX_AST_DEPTH: usize = 44;
pub const MAX_AST_NODES: usize = 100_000;
pub const MAX_DEFINITIONS: usize = 4096;
pub const MAX_PARAMS: usize = 4096;

const OBLIGATION_DOMAIN: &[u8] = b"mesh-list-obligation-v2\0";

/// Untrusted mutable payload. Use checked APIs after any mutation.
/// Generic deserialization of recursive syntax is not a replay API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListArtifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    evidence_version: u32,
    verifier_version: u32,
    evidence_kind: String,
    hash_algorithm: String,
    pub requirement: Requirement,
    pub definitions: Vec<Definition>,
    pub goal: Goal,
    /// Digest of the admitted source model, absent for standalone models.
    pub source_model_digest: Option<[u8; 32]>,
    pub evidence: Evidence,
    pub obligation_digest: String,
}

// Keep the artifact deserializer private; decode must preflight first.
#[derive(Deserialize)]
#[serde(remote = "ListArtifact", deny_unknown_fields)]
struct WireArtifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    evidence_version: u32,
    verifier_version: u32,
    evidence_kind: String,
    hash_algorithm: String,
    requirement: Requirement,
    definitions: Vec<Definition>,
    goal: Goal,
    source_model_digest: Option<[u8; 32]>,
    evidence: Evidence,
    obligation_digest: String,
}

#[derive(Debug)]
pub enum ListReplayError {
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Json(serde_json::Error),
    NonCanonical,
    UnsupportedHeader(&'static str),
    InvalidRequirement(&'static str),
    InvalidGoal(&'static str),
    ObligationDigestMismatch,
    ProjectRequirementMismatch,
    ProjectDefinitionMismatch,
    ProjectGoalMismatch,
    ProjectSourceModelDigestMismatch,
    Evidence(list_proof::CheckError),
}

impl fmt::Display for ListReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded { resource, limit } => {
                write!(f, "list replay {resource} limit exceeded ({limit})")
            }
            Self::Json(error) => write!(f, "invalid list replay JSON: {error}"),
            Self::NonCanonical => write!(f, "list replay JSON is not canonical"),
            Self::UnsupportedHeader(field) => write!(f, "unsupported list replay {field}"),
            Self::InvalidRequirement(field) => write!(f, "invalid list replay requirement {field}"),
            Self::InvalidGoal(reason) => write!(f, "invalid list replay goal: {reason}"),
            Self::ObligationDigestMismatch => write!(f, "list replay obligation digest mismatch"),
            Self::ProjectRequirementMismatch => {
                write!(
                    f,
                    "list replay requirement does not match the checked project"
                )
            }
            Self::ProjectDefinitionMismatch => {
                write!(
                    f,
                    "list replay definitions do not match the checked project"
                )
            }
            Self::ProjectGoalMismatch => {
                write!(f, "list replay goal does not match the checked project")
            }
            Self::ProjectSourceModelDigestMismatch => {
                write!(
                    f,
                    "list replay source model digest is missing or does not match the checked project"
                )
            }
            Self::Evidence(error) => write!(f, "invalid list replay evidence: {error}"),
        }
    }
}

impl std::error::Error for ListReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Evidence(error) => Some(error),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, ListReplayError>;

fn limit(resource: &'static str, length: usize, bound: usize) -> Result<()> {
    if length > bound {
        return Err(ListReplayError::LimitExceeded {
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
    limit("artifact bytes", bytes.len(), MAX_ARTIFACT_BYTES)?;
    let mut depth = 0usize;
    let mut tokens = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => {
                depth += 1;
                limit("JSON depth", depth, MAX_JSON_DEPTH)?;
                tokens += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1).ok_or(ListReplayError::NonCanonical)?;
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
                        None => return Err(ListReplayError::NonCanonical),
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
        return Err(ListReplayError::NonCanonical);
    }
    Ok(())
}

// Bound output allocation even for mutated in-memory artifacts. AST limits
// additionally bound serializer recursion before this writer is used.
#[derive(Default)]
struct BoundedWriter(Vec<u8>);

impl io::Write for BoundedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_ARTIFACT_BYTES - self.0.len() {
            return Err(io::Error::other("list replay bytes limit exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn bounded_json(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut output = BoundedWriter::default();
    serde_json::to_writer(&mut output, value).map_err(|error| {
        if error.is_io() {
            ListReplayError::LimitExceeded {
                resource: "artifact bytes",
                limit: MAX_ARTIFACT_BYTES,
            }
        } else {
            ListReplayError::Json(error)
        }
    })?;
    Ok(output.0)
}

// Check types, terms and evidence annotations before recursive serialization,
// equality or checking. Count every position, even unused definitions and
// inactive branches. Depth is measured from each root (one-based).
enum Node<'a> {
    Type(&'a Type),
    Term(&'a Term),
    Evidence(&'a Evidence),
}

struct Shape<'a> {
    pending: Vec<(Node<'a>, usize)>,
    nodes: usize,
}

impl<'a> Shape<'a> {
    fn push(&mut self, node: Node<'a>, depth: usize) -> Result<()> {
        limit("AST depth", depth, MAX_AST_DEPTH)?;
        self.nodes += 1;
        limit("AST nodes", self.nodes, MAX_AST_NODES)?;
        self.pending.push((node, depth));
        Ok(())
    }

    fn types(&mut self, types: &'a [Type]) -> Result<()> {
        limit("parameters", types.len(), MAX_PARAMS)?;
        for ty in types {
            self.push(Node::Type(ty), 1)?;
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<()> {
        use Node::{Evidence as E, Term as T, Type as Y};
        while let Some((node, depth)) = self.pending.pop() {
            let mut push = |child| self.push(child, depth + 1);
            match node {
                Y(Type::Bool | Type::Int | Type::Unit) => {}
                Y(Type::List(element)) => push(Y(element))?,
                T(Term::Bool(_) | Term::Int(_) | Term::Unit | Term::Var(_)) => {}
                T(Term::Nil(ty)) => push(Y(ty))?,
                T(Term::Unary(_, a)) => push(T(a))?,
                T(Term::Binary(_, a, b) | Term::Cons(a, b) | Term::Concat(a, b)) => {
                    push(T(a))?;
                    push(T(b))?;
                }
                T(Term::If(c, a, b)) => {
                    push(T(c))?;
                    push(T(a))?;
                    push(T(b))?;
                }
                T(Term::Let { value, body }) => {
                    push(T(value))?;
                    push(T(body))?;
                }
                T(Term::MatchList { subject, nil, cons }) => {
                    push(T(subject))?;
                    push(T(nil))?;
                    push(T(cons))?;
                }
                T(Term::Call { args, .. }) => {
                    limit("arguments", args.len(), MAX_PARAMS)?;
                    for arg in args {
                        push(T(arg))?;
                    }
                }
                E(Evidence::Refl | Evidence::Assumption(_)) => {}
                E(Evidence::ConsCongruence { head, .. }) => push(T(head))?,
                E(Evidence::CasesBool {
                    on_false, on_true, ..
                }) => {
                    push(E(on_false))?;
                    push(E(on_true))?;
                }
                E(Evidence::InductionList { nil, cons, .. }) => {
                    push(E(nil))?;
                    push(E(cons))?;
                }
            }
        }
        Ok(())
    }
}

fn bound_ast(definitions: &[Definition], goal: &Goal, evidence: &Evidence) -> Result<()> {
    limit("definitions", definitions.len(), MAX_DEFINITIONS)?;
    let mut shape = Shape {
        pending: Vec::new(),
        nodes: 0,
    };
    for def in definitions {
        shape.types(&def.params)?;
        shape.push(Node::Type(&def.result), 1)?;
        shape.push(Node::Term(&def.body), 1)?;
        shape.drain()?;
    }
    shape.types(&goal.params)?;
    shape.push(Node::Term(&goal.actual), 1)?;
    shape.push(Node::Term(&goal.expected), 1)?;
    shape.push(Node::Evidence(evidence), 1)?;
    shape.drain()
}

fn lowercase_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// Match the checked Mesh signature display for the admitted concrete types.
// Unit has two source spellings that map to the same core type. Neither is
// normalized in the requirement identity itself.
fn consume(text: &mut &str, prefix: &str) -> bool {
    if let Some(rest) = text.strip_prefix(prefix) {
        *text = rest;
        true
    } else {
        false
    }
}

fn signature_type(text: &mut &str, ty: &Type) -> bool {
    match ty {
        Type::Int => consume(text, "Int"),
        Type::Bool => consume(text, "Bool"),
        Type::Unit => consume(text, "Unit") || consume(text, "()"),
        Type::List(inner) => {
            consume(text, "List<") && signature_type(text, inner) && consume(text, ">")
        }
    }
}

fn signature_matches(mut text: &str, params: &[Type], result: &Type) -> bool {
    consume(&mut text, "(")
        && params
            .iter()
            .enumerate()
            .all(|(i, ty)| (i == 0 || consume(&mut text, ", ")) && signature_type(&mut text, ty))
        && consume(&mut text, ") -> ")
        && signature_type(&mut text, result)
        && text.is_empty()
}

fn validate_requirement(r: &Requirement, definitions: &[Definition], goal: &Goal) -> Result<()> {
    for (field, value) in [
        ("package", &r.package),
        ("module", &r.module),
        ("function", &r.function),
        ("signature", &r.signature),
        ("access", &r.access),
        ("requirement_digest", &r.requirement_digest),
    ] {
        limit(field, value.len(), MAX_REQUIREMENT_FIELD_BYTES)?;
        if value.is_empty() {
            return Err(ListReplayError::InvalidRequirement(field));
        }
    }
    if !matches!(r.access.as_str(), "public" | "private") {
        return Err(ListReplayError::InvalidRequirement("access"));
    }
    if !lowercase_digest(&r.requirement_digest) {
        return Err(ListReplayError::InvalidRequirement("requirement_digest"));
    }
    if r.arity != goal.params.len() {
        return Err(ListReplayError::InvalidRequirement("arity"));
    }

    // Result-law artifacts bind two distinct checked roots, each applied to
    // every parameter in order. The core accepts other equalities, but they
    // are not this result-law wire format.
    let root = |term: &Term| -> Result<u32> {
        match term {
            Term::Call { definition, args }
                if args.len() == goal.params.len()
                    && args
                        .iter()
                        .enumerate()
                        .all(|(i, arg)| *arg == Term::Var(i as u32)) =>
            {
                Ok(*definition)
            }
            _ => Err(ListReplayError::InvalidGoal("expected full parameter call")),
        }
    };
    let actual = root(&goal.actual)?;
    let expected = root(&goal.expected)?;
    if actual >= expected {
        return Err(ListReplayError::InvalidGoal("invalid result root order"));
    }
    let actual = definitions
        .get(actual as usize)
        .ok_or(ListReplayError::InvalidGoal("missing implementation root"))?;
    let expected = definitions
        .get(expected as usize)
        .ok_or(ListReplayError::InvalidGoal("missing expectation root"))?;
    if actual.params != goal.params
        || expected.params != goal.params
        || actual.result != expected.result
        || !signature_matches(&r.signature, &goal.params, &actual.result)
    {
        return Err(ListReplayError::InvalidRequirement("signature"));
    }
    Ok(())
}

fn obligation_digest(
    requirement: &Requirement,
    definitions: &[Definition],
    goal: &Goal,
    source_model_digest: Option<[u8; 32]>,
) -> Result<String> {
    let payload = bounded_json(&(requirement, definitions, goal, source_model_digest))?;
    let mut hash = Sha256::new();
    hash.update(OBLIGATION_DOMAIN);
    hash.update(MODEL_VERSION.to_le_bytes());
    hash.update(SEMANTICS_VERSION.to_le_bytes());
    hash.update((payload.len() as u32).to_le_bytes());
    hash.update(payload);
    Ok(format!("{:x}", hash.finalize()))
}

impl ListArtifact {
    /// Construct a standalone semantic artifact after checking the stated
    /// result law. It has no source-model binding.
    pub fn new(
        requirement: Requirement,
        definitions: Vec<Definition>,
        goal: Goal,
        evidence: Evidence,
    ) -> Result<Self> {
        Self::new_with_source_model(requirement, definitions, goal, evidence, None)
    }

    /// Construct a checked artifact carrying the caller's admitted source
    /// model digest. The caller must obtain the digest from checked extraction.
    pub fn new_bound(
        requirement: Requirement,
        definitions: Vec<Definition>,
        goal: Goal,
        evidence: Evidence,
        digest: [u8; 32],
    ) -> Result<Self> {
        Self::new_with_source_model(requirement, definitions, goal, evidence, Some(digest))
    }

    fn new_with_source_model(
        requirement: Requirement,
        definitions: Vec<Definition>,
        goal: Goal,
        evidence: Evidence,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<Self> {
        let mut artifact = Self {
            format: FORMAT.into(),
            artifact_version: ARTIFACT_VERSION,
            model_version: MODEL_VERSION,
            semantics_version: SEMANTICS_VERSION,
            evidence_version: EVIDENCE_VERSION,
            verifier_version: VERIFIER_VERSION,
            evidence_kind: EVIDENCE_KIND.into(),
            hash_algorithm: HASH_ALGORITHM.into(),
            requirement,
            definitions,
            goal,
            source_model_digest,
            evidence,
            obligation_digest: String::new(),
        };
        artifact.check_structure()?;
        artifact.obligation_digest = obligation_digest(
            &artifact.requirement,
            &artifact.definitions,
            &artifact.goal,
            artifact.source_model_digest,
        )?;
        artifact.canonical_json()?;
        artifact.check_digest_and_evidence()?;
        Ok(artifact)
    }

    /// Accept only bounded canonical bytes and valid positive evidence.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        preflight(bytes)?;
        let mut decoder = serde_json::Deserializer::from_slice(bytes);
        let artifact = WireArtifact::deserialize(&mut decoder).map_err(ListReplayError::Json)?;
        decoder.end().map_err(ListReplayError::Json)?;
        artifact.check_structure()?;
        if artifact.canonical_json()? != bytes {
            return Err(ListReplayError::NonCanonical);
        }
        artifact.check_digest_and_evidence()?;
        Ok(artifact)
    }

    /// Encode only an artifact whose current payload still checks.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check_structure()?;
        let bytes = self.canonical_json()?;
        self.check_digest_and_evidence()?;
        Ok(bytes)
    }

    /// Replay without compiler, project or proof search.
    pub fn check(&self) -> Result<()> {
        self.encode().map(|_| ())
    }

    /// Replay saved evidence for the exact regenerated semantic requirement
    /// and model. This does not compare an independently regenerated source
    /// model digest or check the current source proof script. Use
    /// `check_project_bound` for project-bound replay.
    pub fn check_project(
        &self,
        requirement: &Requirement,
        definitions: &[Definition],
        goal: &Goal,
    ) -> Result<()> {
        // Bound our recursive trees before structural comparison. The
        // regenerated project may be larger; equality only visits matching
        // prefixes of the already bounded artifact.
        self.check_structure()?;
        if &self.requirement != requirement {
            return Err(ListReplayError::ProjectRequirementMismatch);
        }
        if self.definitions.as_slice() != definitions {
            return Err(ListReplayError::ProjectDefinitionMismatch);
        }
        if &self.goal != goal {
            return Err(ListReplayError::ProjectGoalMismatch);
        }
        self.canonical_json()?;
        self.check_digest_and_evidence()
    }

    /// Replay saved evidence for the exact regenerated semantic obligation
    /// and source model digest. The caller must obtain both from checked
    /// extraction of the current project. Standalone artifacts are rejected.
    /// This does not check the current source proof script.
    pub fn check_project_bound(
        &self,
        requirement: &Requirement,
        definitions: &[Definition],
        goal: &Goal,
        digest: [u8; 32],
    ) -> Result<()> {
        if self.source_model_digest != Some(digest) {
            return Err(ListReplayError::ProjectSourceModelDigestMismatch);
        }
        self.check_project(requirement, definitions, goal)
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
                return Err(ListReplayError::UnsupportedHeader(field));
            }
        }
        bound_ast(&self.definitions, &self.goal, &self.evidence)?;
        validate_requirement(&self.requirement, &self.definitions, &self.goal)
    }

    fn canonical_json(&self) -> Result<Vec<u8>> {
        let bytes = bounded_json(self)?;
        preflight(&bytes)?;
        Ok(bytes)
    }

    fn check_digest_and_evidence(&self) -> Result<()> {
        if !lowercase_digest(&self.obligation_digest)
            || self.obligation_digest
                != obligation_digest(
                    &self.requirement,
                    &self.definitions,
                    &self.goal,
                    self.source_model_digest,
                )?
        {
            return Err(ListReplayError::ObligationDigestMismatch);
        }
        list_proof::check(
            &self.definitions,
            &self.goal,
            &self.evidence,
            list_proof::Limits::default(),
        )
        .map_err(ListReplayError::Evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::{BinaryOp, UnaryOp};

    fn bx(term: Term) -> Box<Term> {
        Box::new(term)
    }

    fn list(ty: Type) -> Type {
        Type::List(Box::new(ty))
    }

    fn call(definition: u32, args: Vec<Term>) -> Term {
        Term::Call { definition, args }
    }

    fn requirement(arity: usize, signature: &str) -> Requirement {
        Requirement {
            package: "example".into(),
            module: "Main".into(),
            function: "empty".into(),
            arity,
            signature: signature.into(),
            access: "public".into(),
            requirement_digest: "a".repeat(64),
        }
    }

    fn roots(
        params: Vec<Type>,
        result: Type,
        actual: Term,
        expected: Term,
    ) -> (Vec<Definition>, Goal) {
        let defs = [actual, expected]
            .into_iter()
            .map(|body| Definition {
                params: params.clone(),
                result: result.clone(),
                body,
                decreasing: None,
            })
            .collect();
        let args: Vec<_> = (0..params.len() as u32).map(Term::Var).collect();
        let goal = Goal {
            params,
            actual: call(0, args.clone()),
            expected: call(1, args),
        };
        (defs, goal)
    }

    fn fixture() -> ListArtifact {
        let (defs, goal) = roots(
            vec![],
            list(Type::Int),
            Term::Nil(Type::Int),
            Term::Nil(Type::Int),
        );
        ListArtifact::new(
            requirement(0, "() -> List<Int>"),
            defs,
            goal,
            Evidence::Refl,
        )
        .unwrap()
    }

    #[test]
    fn golden_list_replay() {
        // Independently calculated SHA-256 over the framed semantic JSON.
        let golden = concat!(
            r#"{"format":"mesh-native-list-replay","artifact_version":2,"model_version":1,"semantics_version":1,"evidence_version":1,"verifier_version":1,"evidence_kind":"list-proof","hash_algorithm":"sha256","#,
            r#""requirement":{"package":"example","module":"Main","function":"empty","arity":0,"signature":"() -> List<Int>","access":"public","requirement_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"#,
            r#""definitions":[{"params":[],"result":{"List":"Int"},"body":{"Nil":"Int"},"decreasing":null},{"params":[],"result":{"List":"Int"},"body":{"Nil":"Int"},"decreasing":null}],"#,
            r#""goal":{"params":[],"actual":{"Call":{"definition":0,"args":[]}},"expected":{"Call":{"definition":1,"args":[]}}},"source_model_digest":null,"evidence":"Refl","obligation_digest":"8b36604912bb4c07c7f3e4e2044040abc6ef3c85f2b7a661cdf3ba75bf092e1b"}"#
        );
        let artifact = fixture();
        assert_eq!(artifact.source_model_digest, None);
        assert_eq!(artifact.encode().unwrap(), golden.as_bytes());
        assert_eq!(ListArtifact::decode(golden.as_bytes()).unwrap(), artifact);
        artifact
            .check_project(&artifact.requirement, &artifact.definitions, &artifact.goal)
            .unwrap();

        // Same obligation with the exact bytes 0 through 31 as a source
        // model digest. Its independent golden hash includes those bytes.
        let digest = std::array::from_fn(|i| i as u8);
        let bound = ListArtifact::new_bound(
            artifact.requirement,
            artifact.definitions,
            artifact.goal,
            artifact.evidence,
            digest,
        )
        .unwrap();
        let bound_golden = golden
            .replace(
                r#""source_model_digest":null"#,
                r#""source_model_digest":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31]"#,
            )
            .replace(
                "8b36604912bb4c07c7f3e4e2044040abc6ef3c85f2b7a661cdf3ba75bf092e1b",
                "40b301d049747f795f13f0d0e0143d7421b48a1a47afe994f6f9df065efab24c",
            );
        assert_eq!(bound.source_model_digest, Some(digest));
        assert_eq!(bound.encode().unwrap(), bound_golden.as_bytes());
        assert_eq!(
            ListArtifact::decode(bound_golden.as_bytes()).unwrap(),
            bound
        );
        let missing_digest = bound_golden.replace(
            r#""source_model_digest":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31],"#,
            "",
        );
        assert!(ListArtifact::decode(missing_digest.as_bytes()).is_err());
        let old_golden = golden
            .replace(r#""artifact_version":2"#, r#""artifact_version":1"#)
            .replace(r#""source_model_digest":null,"#, "")
            .replace(
                "8b36604912bb4c07c7f3e4e2044040abc6ef3c85f2b7a661cdf3ba75bf092e1b",
                "93d45823d54a7c7a96d7ff36ec504efa6d243ea60eee1ce4e74a13bc5da382a2",
            );
        assert!(matches!(
            ListArtifact::decode(old_golden.as_bytes()),
            Err(ListReplayError::UnsupportedHeader("artifact_version"))
        ));
        bound
            .check_project_bound(&bound.requirement, &bound.definitions, &bound.goal, digest)
            .unwrap();
    }

    #[test]
    fn recursive_append_round_trip() {
        use Term::*;
        let ty = list(Type::Int);
        let (mut defs, goal) = roots(
            vec![ty.clone(), ty.clone()],
            ty,
            MatchList {
                subject: bx(Var(0)),
                nil: bx(Var(1)),
                cons: bx(Cons(bx(Var(2)), bx(call(0, vec![Var(3), Var(1)])))),
            },
            Concat(bx(Var(0)), bx(Var(1))),
        );
        defs[0].decreasing = Some(0);
        let evidence = Evidence::InductionList {
            variable: 0,
            nil: Box::new(Evidence::Refl),
            cons: Box::new(Evidence::ConsCongruence {
                head: Var(2),
                hypothesis: 0,
            }),
        };
        let artifact = ListArtifact::new(
            requirement(2, "(List<Int>, List<Int>) -> List<Int>"),
            defs,
            goal,
            evidence,
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        assert_eq!(ListArtifact::decode(&bytes).unwrap(), artifact);
        let mut forged = artifact.clone();
        forged.evidence = Evidence::Refl;
        assert!(matches!(forged.check(), Err(ListReplayError::Evidence(_))));
        assert!(ListArtifact::decode(&serde_json::to_vec(&forged).unwrap()).is_err());

        let mut invalid_recursion = artifact;
        invalid_recursion.definitions[0].decreasing = None;
        invalid_recursion.obligation_digest = obligation_digest(
            &invalid_recursion.requirement,
            &invalid_recursion.definitions,
            &invalid_recursion.goal,
            invalid_recursion.source_model_digest,
        )
        .unwrap();
        assert!(matches!(
            invalid_recursion.check(),
            Err(ListReplayError::Evidence(_))
        ));
    }

    #[test]
    fn evidence_changes_do_not_change_identity() {
        let (defs, goal) = roots(
            vec![Type::Bool, list(Type::Bool)],
            list(Type::Bool),
            Term::Var(1),
            Term::Var(1),
        );
        let req = requirement(2, "(Bool, List<Bool>) -> List<Bool>");
        let a = ListArtifact::new(req.clone(), defs.clone(), goal.clone(), Evidence::Refl).unwrap();
        let b = ListArtifact::new(
            req,
            defs,
            goal,
            Evidence::CasesBool {
                variable: 0,
                on_false: Box::new(Evidence::Refl),
                on_true: Box::new(Evidence::Refl),
            },
        )
        .unwrap();
        assert_eq!(a.obligation_digest, b.obligation_digest);
        assert_ne!(a.encode().unwrap(), b.encode().unwrap());
        assert_eq!(ListArtifact::decode(&b.encode().unwrap()).unwrap(), b);
        a.check_project(&b.requirement, &b.definitions, &b.goal)
            .unwrap();
    }

    #[test]
    fn exact_project_binding_and_stale_identity() {
        let artifact = fixture();
        let mut changed = artifact.clone();
        changed.requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            changed.check(),
            Err(ListReplayError::ObligationDigestMismatch)
        ));
        assert!(matches!(
            artifact.check_project(&changed.requirement, &changed.definitions, &changed.goal),
            Err(ListReplayError::ProjectRequirementMismatch)
        ));

        changed = artifact.clone();
        // Equivalent, but structurally different, implementation.
        changed.definitions[0].body = Term::Let {
            value: bx(Term::Int(0)),
            body: bx(Term::Nil(Type::Int)),
        };
        assert!(matches!(
            changed.check(),
            Err(ListReplayError::ObligationDigestMismatch)
        ));
        assert!(matches!(
            artifact.check_project(&changed.requirement, &changed.definitions, &changed.goal),
            Err(ListReplayError::ProjectDefinitionMismatch)
        ));
        changed.obligation_digest = obligation_digest(
            &changed.requirement,
            &changed.definitions,
            &changed.goal,
            changed.source_model_digest,
        )
        .unwrap();
        changed.check().unwrap();
        changed.definitions[0].body = Term::Cons(bx(Term::Int(0)), bx(Term::Nil(Type::Int)));
        changed.obligation_digest = obligation_digest(
            &changed.requirement,
            &changed.definitions,
            &changed.goal,
            changed.source_model_digest,
        )
        .unwrap();
        assert!(matches!(changed.check(), Err(ListReplayError::Evidence(_))));

        let mut new_goal = artifact.goal.clone();
        new_goal.expected = call(0, vec![]);
        assert!(matches!(
            artifact.check_project(&artifact.requirement, &artifact.definitions, &new_goal),
            Err(ListReplayError::ProjectGoalMismatch)
        ));
    }

    #[test]
    fn source_model_binding_requires_exact_digest_and_semantic_obligation() {
        let standalone = fixture();
        let digest = [0; 32];
        let bound = ListArtifact::new_bound(
            standalone.requirement.clone(),
            standalone.definitions.clone(),
            standalone.goal.clone(),
            standalone.evidence.clone(),
            digest,
        )
        .unwrap();
        let check = |artifact: &ListArtifact, digest| {
            artifact.check_project_bound(
                &standalone.requirement,
                &standalone.definitions,
                &standalone.goal,
                digest,
            )
        };
        check(&bound, digest).unwrap();
        assert!(matches!(
            check(&standalone, digest),
            Err(ListReplayError::ProjectSourceModelDigestMismatch)
        ));
        assert!(matches!(
            check(&bound, [1; 32]),
            Err(ListReplayError::ProjectSourceModelDigestMismatch)
        ));
        assert_ne!(bound.obligation_digest, standalone.obligation_digest);
        // The legacy interface remains semantic-only, including for bound
        // artifacts.
        bound
            .check_project(
                &standalone.requirement,
                &standalone.definitions,
                &standalone.goal,
            )
            .unwrap();

        for changed_digest in [None, Some([1; 32])] {
            let mut changed = bound.clone();
            changed.source_model_digest = changed_digest;
            assert!(matches!(
                changed.check(),
                Err(ListReplayError::ObligationDigestMismatch)
            ));
            let wire = serde_json::to_vec(&changed).unwrap();
            assert!(matches!(
                ListArtifact::decode(&wire),
                Err(ListReplayError::ObligationDigestMismatch)
            ));
            if let Some(changed_digest) = changed_digest {
                assert!(matches!(
                    check(&changed, changed_digest),
                    Err(ListReplayError::ObligationDigestMismatch)
                ));
            }
            // Rehashing makes detached replay valid, but does not make a
            // different (or absent) source digest match the project.
            changed.obligation_digest = obligation_digest(
                &changed.requirement,
                &changed.definitions,
                &changed.goal,
                changed.source_model_digest,
            )
            .unwrap();
            changed.check().unwrap();
            assert!(matches!(
                check(&changed, digest),
                Err(ListReplayError::ProjectSourceModelDigestMismatch)
            ));
        }

        let mut changed_requirement = standalone.requirement.clone();
        changed_requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            bound.check_project_bound(
                &changed_requirement,
                &standalone.definitions,
                &standalone.goal,
                digest
            ),
            Err(ListReplayError::ProjectRequirementMismatch)
        ));
        let mut changed_defs = standalone.definitions.clone();
        changed_defs[0].body = Term::Let {
            value: bx(Term::Int(0)),
            body: bx(Term::Nil(Type::Int)),
        };
        assert!(matches!(
            bound.check_project_bound(
                &standalone.requirement,
                &changed_defs,
                &standalone.goal,
                digest
            ),
            Err(ListReplayError::ProjectDefinitionMismatch)
        ));
        let mut changed_goal = standalone.goal.clone();
        changed_goal.expected = call(0, vec![]);
        assert!(matches!(
            bound.check_project_bound(
                &standalone.requirement,
                &standalone.definitions,
                &changed_goal,
                digest
            ),
            Err(ListReplayError::ProjectGoalMismatch)
        ));
    }

    #[test]
    fn validate_requirement_and_root_signatures() {
        let artifact = fixture();
        for (field, value) in [
            ("access", "theorem"),
            ("signature", "() -> Int"),
            ("signature", "(List<Int>) -> List<Int>"),
            ("signature", "() -> List<Bool>"),
            ("signature", "() -> List<Int> "),
            ("function", ""),
            ("requirement_digest", "invalid"),
        ] {
            let mut changed = artifact.clone();
            match field {
                "access" => changed.requirement.access = value.into(),
                "signature" => changed.requirement.signature = value.into(),
                "function" => changed.requirement.function = value.into(),
                "requirement_digest" => changed.requirement.requirement_digest = value.into(),
                _ => unreachable!(),
            }
            assert!(
                matches!(changed.check(), Err(ListReplayError::InvalidRequirement(f)) if f == field)
            );
        }
        let mut changed = artifact.clone();
        changed.requirement.arity = 1;
        assert!(matches!(
            changed.check(),
            Err(ListReplayError::InvalidRequirement("arity"))
        ));
        changed = artifact.clone();
        changed.requirement.access = "private".into();
        ListArtifact::new(
            changed.requirement,
            changed.definitions,
            changed.goal,
            changed.evidence,
        )
        .unwrap();

        for expected in [
            call(0, vec![]),
            call(9, vec![]),
            call(1, vec![Term::Int(0)]),
            Term::Nil(Type::Int),
        ] {
            let mut changed = artifact.clone();
            changed.goal.expected = expected;
            assert!(matches!(
                changed.check(),
                Err(ListReplayError::InvalidGoal(_))
            ));
        }
        let mut changed = artifact.clone();
        changed.definitions[1].result = list(Type::Bool);
        assert!(matches!(
            changed.check(),
            Err(ListReplayError::InvalidRequirement("signature"))
        ));

        let (defs, mut goal) = roots(
            vec![Type::Int, Type::Int],
            Type::Int,
            Term::Var(0),
            Term::Var(1),
        );
        // Both endpoints can be made equal by duplicating parameter 0, but
        // this is not equality of the functions at all inputs.
        goal.expected = call(1, vec![Term::Var(0), Term::Var(0)]);
        assert!(matches!(
            ListArtifact::new(
                requirement(2, "(Int, Int) -> Int"),
                defs,
                goal,
                Evidence::Refl
            ),
            Err(ListReplayError::InvalidGoal(_))
        ));
    }

    #[test]
    fn noncanonical_and_malformed_wire_rejected() {
        let artifact = fixture();
        let json = String::from_utf8(artifact.encode().unwrap()).unwrap();
        for bad in [
            format!(" {json}"),
            format!("{json}\n"),
            format!("{json}{{}}"),
            json.replace("\"example\"", "\"\\u0065xample\""),
            json.replace("\"artifact_version\":2", "\"artifact_version\":1"),
            json.replace("\"model_version\":1,", ""),
            json.replace(
                "\"artifact_version\":2",
                "\"artifact_version\":2,\"artifact_version\":2",
            ),
            json.replace("\"source_model_digest\":null,", ""),
            json.replace(
                "\"source_model_digest\":null",
                "\"source_model_digest\":null,\"source_model_digest\":null",
            ),
            json.replace(
                "\"source_model_digest\":null",
                "\"source_model_digest\":[0]",
            ),
            json.replace(
                "\"source_model_digest\":null",
                &format!("\"source_model_digest\":[{}256]", "0,".repeat(31)),
            ),
            json.replace(
                "\"source_model_digest\":null",
                &format!("\"source_model_digest\":[{}0]", "0,".repeat(32)),
            ),
            json.replace("\"arity\":0", "\"arity\":0,\"extra\":0"),
            json.replace("\"definition\":0", "\"definition\":0,\"definition\":0"),
            json.replace("\"definition\":0", "\"definition\":0,\"extra\":true"),
            json.replace("\"decreasing\":null", "\"extra\":0,\"decreasing\":null"),
            json.replace(",\"decreasing\":null", ""),
            json.replace("\"Nil\":\"Int\"", "\"Bogus\":\"Int\""),
            json.replace("\"evidence\":\"Refl\"", "\"evidence\":{\"Assumption\":0}"),
            json.replace(
                "\"definition\":0,\"args\":[]",
                "\"args\":[],\"definition\":0",
            ),
            json.replace(
                "\"obligation_digest\":",
                "\"extra\":0,\"obligation_digest\":",
            ),
        ] {
            assert_ne!(bad, json);
            assert!(
                ListArtifact::decode(bad.as_bytes()).is_err(),
                "accepted {bad}"
            );
        }
        assert!(ListArtifact::decode(&[0xff]).is_err());
        assert!(ListArtifact::decode(&json.as_bytes()[..json.len() - 1]).is_err());
    }

    #[test]
    fn wire_limits_precede_recursive_decode() {
        assert!(matches!(
            ListArtifact::decode(&vec![0; MAX_ARTIFACT_BYTES + 1]),
            Err(ListReplayError::LimitExceeded {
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
            ListArtifact::decode(deep.as_bytes()),
            Err(ListReplayError::LimitExceeded {
                resource: "JSON depth",
                ..
            })
        ));
        let many = format!("[{}0]", "0,".repeat(MAX_JSON_TOKENS));
        assert!(matches!(
            ListArtifact::decode(many.as_bytes()),
            Err(ListReplayError::LimitExceeded {
                resource: "JSON tokens",
                ..
            })
        ));
        // Valid JSON nesting, but too many typed AST levels.
        let json = String::from_utf8(fixture().encode().unwrap()).unwrap();
        let nested = format!(
            "{}\"Int\"{}",
            "{\"List\":".repeat(MAX_AST_DEPTH),
            "}".repeat(MAX_AST_DEPTH)
        );
        let wire = json.replace(
            r#""result":{"List":"Int"}"#,
            &format!(r#""result":{nested}"#),
        );
        assert!(matches!(
            ListArtifact::decode(wire.as_bytes()),
            Err(ListReplayError::LimitExceeded {
                resource: "AST depth",
                ..
            })
        ));
    }

    #[test]
    fn in_memory_limits_include_annotations_and_nested_types() {
        let mut artifact = fixture();
        let mut ty = Type::Int;
        for _ in 0..MAX_AST_DEPTH {
            ty = list(ty);
        }
        artifact.evidence = Evidence::ConsCongruence {
            head: Term::Nil(ty),
            hypothesis: 0,
        };
        assert!(matches!(
            artifact.encode(),
            Err(ListReplayError::LimitExceeded {
                resource: "AST depth",
                ..
            })
        ));

        let mut artifact = fixture();
        let mut t = Term::Int(0);
        for _ in 0..17 {
            t = Term::Binary(BinaryOp::Add, bx(t.clone()), bx(t));
        }
        artifact.definitions[0].body = t;
        assert!(matches!(
            artifact.check(),
            Err(ListReplayError::LimitExceeded {
                resource: "AST nodes",
                ..
            })
        ));

        let mut artifact = fixture();
        artifact.definitions[0].params = vec![Type::Int; MAX_PARAMS + 1];
        assert!(matches!(
            artifact.check(),
            Err(ListReplayError::LimitExceeded {
                resource: "parameters",
                ..
            })
        ));
    }

    #[test]
    fn deep_bounded_type_and_exact_primitive_literals() {
        let mut ty = Type::Unit;
        let mut spelling = "()".to_string();
        for _ in 1..MAX_AST_DEPTH {
            ty = list(ty);
            spelling = format!("List<{spelling}>");
        }
        let (defs, goal) = roots(vec![ty.clone()], ty, Term::Var(0), Term::Var(0));
        let mut req = requirement(1, &format!("({spelling}) -> {spelling}"));
        req.package = "é".into();
        req.function = r#"quoted "name" [ { } ] \"#.into();
        let artifact = ListArtifact::new(req, defs, goal, Evidence::Refl).unwrap();
        assert_eq!(
            ListArtifact::decode(&artifact.encode().unwrap()).unwrap(),
            artifact
        );

        let result = list(Type::Int);
        let (defs, goal) = roots(
            vec![],
            result,
            Term::Cons(
                bx(Term::Unary(UnaryOp::Neg, bx(Term::Int(i64::MIN)))),
                bx(Term::Nil(Type::Int)),
            ),
            Term::Cons(bx(Term::Int(i64::MIN)), bx(Term::Nil(Type::Int))),
        );
        let artifact = ListArtifact::new(
            requirement(0, "() -> List<Int>"),
            defs,
            goal,
            Evidence::Refl,
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains("-9223372036854775808"));
        assert_eq!(ListArtifact::decode(&bytes).unwrap(), artifact);
    }
}
