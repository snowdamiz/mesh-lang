//! Experimental positive, same-checker replay of mathematical dependent proofs.
//! See docs/native-verification/dependent-replay-format.md.

use crate::dependent::{
    self, Budget, CheckError, CheckedDeclarations, Constructor, Declaration, Elimination, Expr,
    GlobalId, InductiveFamily, Limits, Node, Primitive,
};
use crate::replay::{Requirement, MAX_REQUIREMENT_FIELD_BYTES};
use crate::scalar_certificate::Certificate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
    sync::Arc,
};

pub const FORMAT: &str = "mesh-native-dependent-replay";
pub const ARTIFACT_VERSION: u32 = 2;
pub const MODEL_VERSION: u32 = 1;
pub const SEMANTICS_VERSION: u32 = 1;
pub const EVIDENCE_VERSION: u32 = 2;
pub const VERIFIER_VERSION: u32 = 2;
pub const EVIDENCE_KIND: &str = "dependent-proof";
pub const HASH_ALGORITHM: &str = "sha256";
pub const MAX_ARTIFACT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 16;
pub const MAX_JSON_TOKENS: usize = 1_000_000;
pub const MAX_AST_NODES: usize = 100_000;
pub const MAX_DECLARATIONS: usize = 4096;
pub const MAX_REQUIREMENTS: usize = 4096;
// Two scalar proof replays reserve 68 million steps, leaving the remainder
// for translation, certificate accounting and ordinary dependent checking.
pub const CHECK_STEPS: u64 = 100_000_000;

const OBLIGATION_DOMAIN: &[u8] = b"mesh-dependent-obligation-v2\0";
const MAX_TELESCOPE: usize = dependent::MAX_TELESCOPE;
const MAX_CONSTRUCTORS: usize = dependent::MAX_CONSTRUCTORS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependentRequirement {
    pub requirement: Requirement,
    #[serde(with = "WireId")]
    pub theorem: GlobalId,
}

/// Mutable syntax. Every checked API revalidates the payload.
#[derive(Debug, Clone)]
pub struct DependentArtifact {
    /// Opaque frontend identity, not evidence of source/model correspondence.
    pub source_model_digest: Option<[u8; 32]>,
    pub requirements: Vec<DependentRequirement>,
    pub declarations: Vec<Declaration>,
    pub obligation_digest: String,
}

/// Canonical bytes of a freshly constructed, fully checked artifact.
/// Unlike mutable artifact syntax, these bytes cannot be modified through
/// this type or constructed from arbitrary bytes.
#[derive(Debug)]
pub struct CheckedDependentBytes(Vec<u8>);

impl CheckedDependentBytes {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Debug)]
pub enum DependentReplayError {
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Json(serde_json::Error),
    NonCanonical,
    UnsupportedHeader(&'static str),
    InvalidRequirement(&'static str),
    DuplicateRequirement,
    DuplicateDeclaration(GlobalId),
    DuplicateTheoremBinding(GlobalId),
    MissingTheorem(GlobalId),
    InvalidExpressionReference(u32),
    InvalidPrimitive(u8),
    InvalidElimination(u8),
    MissingEvidence,
    ObligationDigestMismatch,
    ProjectRequirementMismatch,
    ProjectDeclarationMismatch,
    ProjectSourceModelMismatch,
    Evidence(CheckError),
}

impl fmt::Display for DependentReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(f, "invalid dependent replay JSON: {error}"),
            Self::LimitExceeded { resource, limit } => {
                write!(f, "dependent replay {resource} limit exceeded ({limit})")
            }
            Self::Evidence(error) => write!(f, "invalid dependent replay evidence: {error:?}"),
            other => write!(f, "invalid dependent replay: {other:?}"),
        }
    }
}
impl std::error::Error for DependentReplayError {}

type Result<T> = std::result::Result<T, DependentReplayError>;

fn limit(resource: &'static str, length: usize, bound: usize) -> Result<()> {
    if length > bound {
        return Err(DependentReplayError::LimitExceeded {
            resource,
            limit: bound,
        });
    }
    Ok(())
}

// Before Serde sees the flat wire, bound bytes, nested containers, and total lexical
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
                depth = depth
                    .checked_sub(1)
                    .ok_or(DependentReplayError::NonCanonical)?;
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
                        None => return Err(DependentReplayError::NonCanonical),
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
        return Err(DependentReplayError::NonCanonical);
    }
    Ok(())
}

// Bound output allocation even for mutated in-memory artifacts. The wire schema has
// constant nesting depth.
#[derive(Default)]
struct BoundedWriter(Vec<u8>);

impl BoundedWriter {
    fn append(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_ARTIFACT_BYTES - self.0.len() {
            return Err(DependentReplayError::LimitExceeded {
                resource: "artifact bytes",
                limit: MAX_ARTIFACT_BYTES,
            });
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn json(&mut self, value: &impl Serialize) -> Result<()> {
        serde_json::to_writer(self, value).map_err(|error| {
            if error.is_io() {
                DependentReplayError::LimitExceeded {
                    resource: "artifact bytes",
                    limit: MAX_ARTIFACT_BYTES,
                }
            } else {
                DependentReplayError::Json(error)
            }
        })
    }
}

impl io::Write for BoundedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.append(bytes)
            .map_err(|_| io::Error::other("dependent replay bytes limit exceeded"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Reference encoding, using the derived serializers all the way down.
#[cfg(test)]
fn bounded_json(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut output = BoundedWriter::default();
    output.json(value)?;
    Ok(output.0)
}

// All variable-size wire sequences have schema-specific length limits. The
// raw byte/token preflight also bounds strings and malformed JSON.
fn bounded<'de, D, T, const N: usize>(d: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    use serde::de::{Error, IgnoredAny, SeqAccess, Visitor};
    struct V<T, const N: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for V<T, N> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a sequence of at most {N} entries")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<T>, A::Error> {
            if seq.size_hint().is_some_and(|size| size > N) {
                return Err(A::Error::invalid_length(N + 1, &self));
            }
            let mut result = Vec::new();
            while result.len() < N {
                match seq.next_element()? {
                    Some(value) => result.push(value),
                    None => return Ok(result),
                }
            }
            // Never decode or allocate another typed entry after the limit.
            if seq.next_element::<IgnoredAny>()?.is_some() {
                return Err(A::Error::invalid_length(N + 1, &self));
            }
            Ok(result)
        }
    }
    d.deserialize_seq(V::<T, N>(std::marker::PhantomData))
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "GlobalId", deny_unknown_fields)]
struct WireId {
    owner: [u8; 32],
    ordinal: u32,
}

// Keep certificates shared until the byte-limited writer serializes them.
// Cloning the full arrays per expression occurrence would let a small shared
// input allocate far beyond the artifact limit before serialization starts.
// The certificate's own typed deserializers bound both of its flat arrays.
mod wire_certificate {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        certificate: &Arc<Certificate>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        certificate.as_ref().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Arc<Certificate>, D::Error> {
        Certificate::deserialize(deserializer).map(Arc::new)
    }
}

// Explicit, versioned tags, no recursive fields. Each child is an index into
// the earlier portion of the expression table, not a nested wire expression.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
enum WireNode {
    Sort(u8),
    Local(u32),
    Global(#[serde(with = "WireId")] GlobalId),
    Pi(u32, u32),
    Lam(u32, u32),
    App(u32, u32),
    Let(u32, u32, u32),
    Bool,
    Int,
    Nat,
    BoolLit(bool),
    BoolEliminate {
        motive_sort: u8,
        motive: u32,
        subject: u32,
        on_false: u32,
        on_true: u32,
    },
    IntLit(u64),
    NatLit(u64),
    NatEliminate {
        kind: u8,
        motive_sort: u8,
        motive: u32,
        subject: u32,
        zero: u32,
        succ: u32,
    },
    Prim(
        u8,
        #[serde(deserialize_with = "bounded::<_, _, 2>")] Vec<u32>,
    ),
    Eq(u32, u32, u32),
    ScalarProof {
        proposition: u32,
        #[serde(with = "wire_certificate")]
        certificate: Arc<Certificate>,
    },
    Refl(u32, u32),
    Transport(u32, u32, u32, u32, u32, u32),
    Eliminate {
        #[serde(with = "WireId")]
        family: GlobalId,
        kind: u8,
        motive_sort: u8,
        motive: u32,
        subject: u32,
        #[serde(deserialize_with = "bounded::<_, _, MAX_CONSTRUCTORS>")]
        branches: Vec<u32>,
    },
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct WireConstructor {
    #[serde(with = "WireId")]
    id: GlobalId,
    #[serde(deserialize_with = "bounded::<_, _, MAX_TELESCOPE>")]
    fields: Vec<u32>,
    result: u32,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
enum WireDeclaration {
    Definition {
        #[serde(with = "WireId")]
        id: GlobalId,
        ty: u32,
        body: u32,
    },
    Inductive {
        #[serde(with = "WireId")]
        id: GlobalId,
        #[serde(deserialize_with = "bounded::<_, _, MAX_TELESCOPE>")]
        parameters: Vec<u32>,
        #[serde(deserialize_with = "bounded::<_, _, MAX_TELESCOPE>")]
        indices: Vec<u32>,
        sort: u8,
        #[serde(deserialize_with = "bounded::<_, _, MAX_CONSTRUCTORS>")]
        constructors: Vec<WireConstructor>,
    },
    Theorem {
        #[serde(with = "WireId")]
        id: GlobalId,
        proposition: u32,
        // Absent only in the internal semantic projection. Full artifact
        // decoding requires Some, and byte equality rules out null/defaults.
        #[serde(skip_serializing_if = "Option::is_none")]
        evidence: Option<u32>,
    },
}

#[derive(Serialize, Deserialize)]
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
    #[serde(deserialize_with = "bounded::<_, _, MAX_REQUIREMENTS>")]
    requirements: Vec<DependentRequirement>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_AST_NODES>")]
    nodes: Vec<WireNode>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_DECLARATIONS>")]
    declarations: Vec<WireDeclaration>,
    obligation_digest: String,
}

// The large numeric certificate arrays dominate serialization of scalar
// proofs. Write their fixed wire schema directly, avoiding a Serde struct
// serializer and field-name escaping for every BDD row. Keep the derived
// Serialize implementations as an independent byte-level test oracle.
// All strings and ordinary wire values still use Serde's compact formatter.
fn decimal_u32(mut value: u32, buffer: &mut [u8; 10]) -> &[u8] {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &buffer[start..];
        }
    }
}

impl BoundedWriter {
    fn certificate(&mut self, certificate: &Certificate) -> Result<()> {
        self.append(br#"{"nodes":["#)?;
        let mut digits = [0; 10];
        for (i, node) in certificate.nodes.iter().enumerate() {
            if i != 0 {
                self.append(b",")?;
            }
            self.append(br#"{"var":"#)?;
            self.append(decimal_u32(node.var, &mut digits))?;
            self.append(br#","low":"#)?;
            self.append(decimal_u32(node.low, &mut digits))?;
            self.append(br#","high":"#)?;
            self.append(decimal_u32(node.high, &mut digits))?;
            self.append(b"}")?;
        }
        self.append(br#"],"gate_roots":["#)?;
        for (i, &root) in certificate.gate_roots.iter().enumerate() {
            if i != 0 {
                self.append(b",")?;
            }
            self.append(decimal_u32(root, &mut digits))?;
        }
        self.append(b"]}")
    }

    fn wire_nodes(&mut self, nodes: &[WireNode]) -> Result<()> {
        self.append(b"[")?;
        for (i, node) in nodes.iter().enumerate() {
            if i != 0 {
                self.append(b",")?;
            }
            match node {
                WireNode::ScalarProof {
                    proposition,
                    certificate,
                } => {
                    self.append(br#"{"ScalarProof":{"proposition":"#)?;
                    self.json(proposition)?;
                    self.append(br#","certificate":"#)?;
                    self.certificate(certificate)?;
                    self.append(b"}}")?;
                }
                _ => self.json(node)?,
            }
        }
        self.append(b"]")
    }

    fn wire_artifact(&mut self, wire: &WireArtifact) -> Result<()> {
        // Keep field order synchronized with WireArtifact's derived Serialize.
        self.append(b"{")?;
        macro_rules! field {
            ($name:ident) => {{
                self.append(concat!("\"", stringify!($name), "\":").as_bytes())?;
                self.json(&wire.$name)?;
                self.append(b",")?;
            }};
        }
        field!(format);
        field!(artifact_version);
        field!(model_version);
        field!(semantics_version);
        field!(evidence_version);
        field!(verifier_version);
        field!(evidence_kind);
        field!(hash_algorithm);
        field!(source_model_digest);
        field!(requirements);
        self.append(br#""nodes":"#)?;
        self.wire_nodes(&wire.nodes)?;
        self.append(b",")?;
        field!(declarations);
        self.append(br#""obligation_digest":"#)?;
        self.json(&wire.obligation_digest)?;
        self.append(b"}")
    }

    fn finish(self) -> Result<Vec<u8>> {
        preflight(&self.0)?;
        Ok(self.0)
    }
}

fn primitive_id(op: Primitive) -> u8 {
    match op {
        Primitive::BoolNot => 0,
        Primitive::BoolAnd => 1,
        Primitive::BoolOr => 2,
        Primitive::BoolEq => 3,
        Primitive::IntNeg => 4,
        Primitive::IntAdd => 5,
        Primitive::IntSub => 6,
        Primitive::IntMul => 7,
        Primitive::IntEq => 8,
        Primitive::IntLt => 9,
        Primitive::IntLe => 10,
        Primitive::NatSucc => 11,
        Primitive::NatAdd => 12,
        Primitive::NatSub => 13,
        Primitive::NatMul => 14,
        Primitive::NatEq => 15,
        Primitive::NatLt => 16,
        Primitive::NatLe => 17,
    }
}

fn primitive(id: u8) -> Result<Primitive> {
    Ok(match id {
        0 => Primitive::BoolNot,
        1 => Primitive::BoolAnd,
        2 => Primitive::BoolOr,
        3 => Primitive::BoolEq,
        4 => Primitive::IntNeg,
        5 => Primitive::IntAdd,
        6 => Primitive::IntSub,
        7 => Primitive::IntMul,
        8 => Primitive::IntEq,
        9 => Primitive::IntLt,
        10 => Primitive::IntLe,
        11 => Primitive::NatSucc,
        12 => Primitive::NatAdd,
        13 => Primitive::NatSub,
        14 => Primitive::NatMul,
        15 => Primitive::NatEq,
        16 => Primitive::NatLt,
        17 => Primitive::NatLe,
        _ => return Err(DependentReplayError::InvalidPrimitive(id)),
    })
}

fn elimination_id(kind: Elimination) -> u8 {
    match kind {
        Elimination::Case => 0,
        Elimination::Induction => 1,
    }
}

fn elimination(id: u8) -> Result<Elimination> {
    match id {
        0 => Ok(Elimination::Case),
        1 => Ok(Elimination::Induction),
        _ => Err(DependentReplayError::InvalidElimination(id)),
    }
}

// Expand each occurrence, even when the underlying expression is shared.
// Charge before descending so pathological sharing cannot cause exponential
// traversal beyond the global allowance. Expr::new already bounds depth.
#[derive(Default)]
struct Encoder {
    visited: usize,
    nodes: Vec<WireNode>,
}

impl Encoder {
    fn expr(&mut self, expr: &Expr) -> Result<u32> {
        self.visited += 1;
        limit("expression nodes", self.visited, MAX_AST_NODES)?;
        let mut e = |expr: &Expr| self.expr(expr);
        let node = match expr.node() {
            Node::Sort(s) => WireNode::Sort(*s),
            Node::Local(i) => WireNode::Local(*i),
            Node::Global(id) => WireNode::Global(*id),
            Node::Pi(a, b) => WireNode::Pi(e(a)?, e(b)?),
            Node::Lam(a, b) => WireNode::Lam(e(a)?, e(b)?),
            Node::App(a, b) => WireNode::App(e(a)?, e(b)?),
            Node::Let(a, b, c) => WireNode::Let(e(a)?, e(b)?, e(c)?),
            Node::Bool => WireNode::Bool,
            Node::Int => WireNode::Int,
            Node::Nat => WireNode::Nat,
            Node::BoolLit(value) => WireNode::BoolLit(*value),
            Node::BoolEliminate {
                motive_sort,
                motive,
                subject,
                on_false,
                on_true,
            } => WireNode::BoolEliminate {
                motive_sort: *motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                on_false: e(on_false)?,
                on_true: e(on_true)?,
            },
            Node::IntLit(value) => WireNode::IntLit(*value),
            Node::NatLit(value) => WireNode::NatLit(*value),
            Node::NatEliminate {
                kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } => WireNode::NatEliminate {
                kind: elimination_id(*kind),
                motive_sort: *motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                zero: e(zero)?,
                succ: e(succ)?,
            },
            Node::Prim(op, args) => WireNode::Prim(
                primitive_id(*op),
                args.iter().map(&mut e).collect::<Result<_>>()?,
            ),
            Node::Eq(a, b, c) => WireNode::Eq(e(a)?, e(b)?, e(c)?),
            Node::ScalarProof {
                proposition,
                certificate,
            } => WireNode::ScalarProof {
                proposition: e(proposition)?,
                certificate: Arc::clone(certificate),
            },
            Node::Refl(a, b) => WireNode::Refl(e(a)?, e(b)?),
            Node::Transport(a, b, c, d, g, h) => {
                WireNode::Transport(e(a)?, e(b)?, e(c)?, e(d)?, e(g)?, e(h)?)
            }
            Node::Eliminate {
                family,
                kind,
                motive_sort,
                motive,
                subject,
                branches,
            } => WireNode::Eliminate {
                family: *family,
                kind: elimination_id(*kind),
                motive_sort: *motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                branches: branches.iter().map(&mut e).collect::<Result<_>>()?,
            },
        };
        let id = self.nodes.len() as u32;
        self.nodes.push(node);
        Ok(id)
    }

    fn exprs(&mut self, expressions: &[Expr]) -> Result<Vec<u32>> {
        expressions.iter().map(|expr| self.expr(expr)).collect()
    }

    fn declaration(
        &mut self,
        declaration: &Declaration,
        with_evidence: bool,
    ) -> Result<WireDeclaration> {
        Ok(match declaration {
            Declaration::Definition { id, ty, body } => WireDeclaration::Definition {
                id: *id,
                ty: self.expr(ty)?,
                body: self.expr(body)?,
            },
            Declaration::Inductive(family) => {
                limit(
                    "family telescope",
                    family.parameters.len().saturating_add(family.indices.len()),
                    MAX_TELESCOPE,
                )?;
                limit("constructors", family.constructors.len(), MAX_CONSTRUCTORS)?;
                let parameters = self.exprs(&family.parameters)?;
                let indices = self.exprs(&family.indices)?;
                let mut constructors = Vec::new();
                for ctor in &family.constructors {
                    limit(
                        "constructor telescope",
                        family.parameters.len().saturating_add(ctor.fields.len()),
                        MAX_TELESCOPE,
                    )?;
                    constructors.push(WireConstructor {
                        id: ctor.id,
                        fields: self.exprs(&ctor.fields)?,
                        result: self.expr(&ctor.result)?,
                    });
                }
                WireDeclaration::Inductive {
                    id: family.id,
                    parameters,
                    indices,
                    sort: family.sort,
                    constructors,
                }
            }
            Declaration::Theorem {
                id,
                proposition,
                evidence,
            } => WireDeclaration::Theorem {
                id: *id,
                proposition: self.expr(proposition)?,
                evidence: if with_evidence {
                    Some(self.expr(evidence)?)
                } else {
                    None
                },
            },
        })
    }
}

fn wire_model(
    declarations: &[Declaration],
    with_evidence: bool,
) -> Result<(Vec<WireNode>, Vec<WireDeclaration>)> {
    limit("declarations", declarations.len(), MAX_DECLARATIONS)?;
    let mut encoder = Encoder::default();
    let declarations = declarations
        .iter()
        .map(|d| encoder.declaration(d, with_evidence))
        .collect::<Result<_>>()?;
    Ok((encoder.nodes, declarations))
}

fn reference(nodes: &[Expr], id: u32) -> Result<Expr> {
    nodes
        .get(id as usize)
        .cloned()
        .ok_or(DependentReplayError::InvalidExpressionReference(id))
}

// Iterative wire reconstruction. A reference to self or a future node
// cannot resolve. Expr::new independently enforces unfolding size and depth.
fn decode_nodes(wire: Vec<WireNode>) -> Result<Vec<Expr>> {
    let mut nodes = Vec::with_capacity(wire.len());
    for node in wire {
        let e = |id| reference(&nodes, id);
        let node = match node {
            WireNode::Sort(s) => Node::Sort(s),
            WireNode::Local(i) => Node::Local(i),
            WireNode::Global(id) => Node::Global(id),
            WireNode::Pi(a, b) => Node::Pi(e(a)?, e(b)?),
            WireNode::Lam(a, b) => Node::Lam(e(a)?, e(b)?),
            WireNode::App(a, b) => Node::App(e(a)?, e(b)?),
            WireNode::Let(a, b, c) => Node::Let(e(a)?, e(b)?, e(c)?),
            WireNode::Bool => Node::Bool,
            WireNode::Int => Node::Int,
            WireNode::Nat => Node::Nat,
            WireNode::BoolLit(value) => Node::BoolLit(value),
            WireNode::BoolEliminate {
                motive_sort,
                motive,
                subject,
                on_false,
                on_true,
            } => Node::BoolEliminate {
                motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                on_false: e(on_false)?,
                on_true: e(on_true)?,
            },
            WireNode::IntLit(value) => Node::IntLit(value),
            WireNode::NatLit(value) => Node::NatLit(value),
            WireNode::NatEliminate {
                kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } => Node::NatEliminate {
                kind: elimination(kind)?,
                motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                zero: e(zero)?,
                succ: e(succ)?,
            },
            WireNode::Prim(op, args) => Node::Prim(
                primitive(op)?,
                args.into_iter().map(e).collect::<Result<_>>()?,
            ),
            WireNode::Eq(a, b, c) => Node::Eq(e(a)?, e(b)?, e(c)?),
            WireNode::ScalarProof {
                proposition,
                certificate,
            } => Node::ScalarProof {
                proposition: e(proposition)?,
                certificate,
            },
            WireNode::Refl(a, b) => Node::Refl(e(a)?, e(b)?),
            WireNode::Transport(a, b, c, d, g, h) => {
                Node::Transport(e(a)?, e(b)?, e(c)?, e(d)?, e(g)?, e(h)?)
            }
            WireNode::Eliminate {
                family,
                kind,
                motive_sort,
                motive,
                subject,
                branches,
            } => Node::Eliminate {
                family,
                kind: elimination(kind)?,
                motive_sort,
                motive: e(motive)?,
                subject: e(subject)?,
                branches: branches.into_iter().map(e).collect::<Result<_>>()?,
            },
        };
        nodes.push(Expr::new(node).map_err(DependentReplayError::Evidence)?);
    }
    Ok(nodes)
}

fn decode_declarations(wire: Vec<WireDeclaration>, nodes: &[Expr]) -> Result<Vec<Declaration>> {
    let e = |id| reference(nodes, id);
    let es = |ids: Vec<u32>| ids.into_iter().map(e).collect::<Result<Vec<_>>>();
    wire.into_iter()
        .map(|declaration| {
            Ok(match declaration {
                WireDeclaration::Definition { id, ty, body } => Declaration::Definition {
                    id,
                    ty: e(ty)?,
                    body: e(body)?,
                },
                WireDeclaration::Inductive {
                    id,
                    parameters,
                    indices,
                    sort,
                    constructors,
                } => {
                    limit(
                        "family telescope",
                        parameters.len() + indices.len(),
                        MAX_TELESCOPE,
                    )?;
                    let mut ctors = Vec::new();
                    for ctor in constructors {
                        limit(
                            "constructor telescope",
                            parameters.len() + ctor.fields.len(),
                            MAX_TELESCOPE,
                        )?;
                        ctors.push(Constructor {
                            id: ctor.id,
                            fields: es(ctor.fields)?,
                            result: e(ctor.result)?,
                        });
                    }
                    Declaration::Inductive(InductiveFamily {
                        id,
                        parameters: es(parameters)?,
                        indices: es(indices)?,
                        sort,
                        constructors: ctors,
                    })
                }
                WireDeclaration::Theorem {
                    id,
                    proposition,
                    evidence,
                } => Declaration::Theorem {
                    id,
                    proposition: e(proposition)?,
                    evidence: e(evidence.ok_or(DependentReplayError::MissingEvidence)?)?,
                },
            })
        })
        .collect()
}

fn target(r: &DependentRequirement) -> (&str, &str, &str, usize, &str) {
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
            return Err(DependentReplayError::InvalidRequirement(field));
        }
    }
    if !matches!(r.access.as_str(), "theorem" | "public" | "private") {
        return Err(DependentReplayError::InvalidRequirement("access"));
    }
    if r.requirement_digest.len() != 64
        || !r
            .requirement_digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(DependentReplayError::InvalidRequirement(
            "requirement_digest",
        ));
    }
    if r.arity > dependent::MAX_DEPTH {
        return Err(DependentReplayError::InvalidRequirement("arity"));
    }
    Ok(bytes)
}

fn validate_requirement_fields_all(requirements: &[DependentRequirement]) -> Result<()> {
    limit("requirements", requirements.len(), MAX_REQUIREMENTS)?;
    let mut bytes = 0usize;
    for requirement in requirements {
        bytes += validate_requirement_fields(&requirement.requirement)?;
        limit("requirement bytes", bytes, MAX_ARTIFACT_BYTES)?;
    }
    Ok(())
}

fn validate_bindings(
    requirements: &[DependentRequirement],
    declarations: &[Declaration],
) -> Result<()> {
    validate_requirement_fields_all(requirements)?;
    if requirements.is_empty() {
        return Err(DependentReplayError::InvalidRequirement("empty inventory"));
    }
    limit("declarations", declarations.len(), MAX_DECLARATIONS)?;
    let mut ids = BTreeSet::new();
    let mut theorems = BTreeMap::new();
    let mut insert = |id| {
        limit(
            "global declarations",
            ids.len() + 1,
            dependent::MAX_DECLARATIONS,
        )?;
        if !ids.insert(id) {
            return Err(DependentReplayError::DuplicateDeclaration(id));
        }
        Ok(())
    };
    for declaration in declarations {
        match declaration {
            Declaration::Definition { id, .. } => insert(*id)?,
            Declaration::Theorem {
                id, proposition, ..
            } => {
                insert(*id)?;
                theorems.insert(*id, proposition);
            }
            Declaration::Inductive(family) => {
                insert(family.id)?;
                limit("constructors", family.constructors.len(), MAX_CONSTRUCTORS)?;
                for ctor in &family.constructors {
                    insert(ctor.id)?;
                }
            }
        }
    }
    let mut previous = None;
    let mut bound = BTreeSet::new();
    for requirement in requirements {
        let key = target(requirement);
        if let Some(prior) = previous {
            if prior == key {
                return Err(DependentReplayError::DuplicateRequirement);
            }
            if prior > key {
                return Err(DependentReplayError::NonCanonical);
            }
        }
        previous = Some(key);
        if !bound.insert(requirement.theorem) {
            return Err(DependentReplayError::DuplicateTheoremBinding(
                requirement.theorem,
            ));
        }
        let mut proposition = *theorems
            .get(&requirement.theorem)
            .ok_or(DependentReplayError::MissingTheorem(requirement.theorem))?;
        // Explicit Pi binders represent both logical hypotheses and value/type
        // parameters. Exact source arity is a project correspondence check.
        for _ in 0..requirement.requirement.arity {
            match proposition.node() {
                Node::Pi(_, body) => proposition = body,
                _ => return Err(DependentReplayError::InvalidRequirement("arity")),
            }
        }
    }
    Ok(())
}

fn semantic_payload(
    source_model_digest: Option<[u8; 32]>,
    requirements: &[DependentRequirement],
    nodes: &[WireNode],
    declarations: &[WireDeclaration],
) -> Result<Vec<u8>> {
    let mut output = BoundedWriter::default();
    output.append(b"[")?;
    output.json(&source_model_digest)?;
    output.append(b",")?;
    output.json(&requirements)?;
    output.append(b",")?;
    output.wire_nodes(nodes)?;
    output.append(b",")?;
    output.json(&declarations)?;
    output.append(b"]")?;
    output.finish()
}

fn obligation_digest(
    requirements: &[DependentRequirement],
    declarations: &[Declaration],
    source_model_digest: Option<[u8; 32]>,
) -> Result<String> {
    let (nodes, declarations) = wire_model(declarations, false)?;
    let payload = semantic_payload(source_model_digest, requirements, &nodes, &declarations)?;
    let mut hash = Sha256::new();
    hash.update(OBLIGATION_DOMAIN);
    hash.update(MODEL_VERSION.to_le_bytes());
    hash.update(SEMANTICS_VERSION.to_le_bytes());
    hash.update((payload.len() as u32).to_le_bytes());
    hash.update(payload);
    Ok(format!("{:x}", hash.finalize()))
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
                return Err(DependentReplayError::UnsupportedHeader(field));
            }
        }
        Ok(())
    }
}

impl DependentArtifact {
    /// Construct an artifact without a frontend source-model binding.
    pub fn new(
        requirements: Vec<DependentRequirement>,
        declarations: Vec<Declaration>,
    ) -> Result<Self> {
        Self::new_with_source_model(requirements, declarations, None).map(|(artifact, _)| artifact)
    }

    /// Construct an artifact with the frontend's opaque source-model digest.
    /// The caller must establish source/model correspondence independently.
    pub fn new_bound(
        requirements: Vec<DependentRequirement>,
        declarations: Vec<Declaration>,
        digest: [u8; 32],
    ) -> Result<Self> {
        Self::new_with_source_model(requirements, declarations, Some(digest))
            .map(|(artifact, _)| artifact)
    }

    /// Construct and return canonical bytes, checking the entire environment
    /// before returning. Optional source-model identity is opaque metadata,
    /// just as in `new_bound`. This avoids re-encoding and rechecking an
    /// artifact when the caller only needs its freshly checked bytes.
    pub fn new_encoded(
        requirements: Vec<DependentRequirement>,
        declarations: Vec<Declaration>,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<CheckedDependentBytes> {
        Self::new_with_source_model(requirements, declarations, source_model_digest)
            .map(|(_, bytes)| bytes)
    }

    /// Export the exact declarations (including evidence) of a checked core
    /// environment, without checking them a second time. Requirements and
    /// frontend identity are validated/bound just as in `new_encoded`; the
    /// caller still establishes source/model correspondence independently.
    ///
    /// All wire limits and the fixed replay checking budget apply even when
    /// the original declarations were checked with larger or fresh budgets.
    /// Successful kernel checks used depth <= MAX_DEPTH; their deterministic
    /// cumulative charges must also fit CHECK_STEPS.
    pub fn new_encoded_from_checked(
        requirements: Vec<DependentRequirement>,
        checked: CheckedDeclarations,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<CheckedDependentBytes> {
        let (declarations, steps) = checked.into_parts();
        let artifact = Self::new_model(requirements, declarations, source_model_digest)?;
        let bytes = artifact.serialize_canonical()?;
        if steps > u128::from(CHECK_STEPS) {
            return Err(DependentReplayError::Evidence(CheckError::StepLimit));
        }
        Ok(CheckedDependentBytes(bytes))
    }

    fn new_with_source_model(
        requirements: Vec<DependentRequirement>,
        declarations: Vec<Declaration>,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<(Self, CheckedDependentBytes)> {
        let artifact = Self::new_model(requirements, declarations, source_model_digest)?;
        // The bindings were validated and the digest was freshly computed
        // from this very model. Serialize once and check *all* evidence
        // before making either the artifact or its bytes available.
        let bytes = artifact.serialize_canonical()?;
        artifact.check_evidence()?;
        Ok((artifact, CheckedDependentBytes(bytes)))
    }

    fn new_model(
        mut requirements: Vec<DependentRequirement>,
        declarations: Vec<Declaration>,
        source_model_digest: Option<[u8; 32]>,
    ) -> Result<Self> {
        validate_requirement_fields_all(&requirements)?;
        requirements.sort_by(|a, b| target(a).cmp(&target(b)));
        validate_bindings(&requirements, &declarations)?;
        Ok(Self {
            obligation_digest: obligation_digest(
                &requirements,
                &declarations,
                source_model_digest,
            )?,
            source_model_digest,
            requirements,
            declarations,
        })
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        preflight(bytes)?;
        let wire: WireArtifact =
            serde_json::from_slice(bytes).map_err(DependentReplayError::Json)?;
        wire.check_header()?;
        let nodes = decode_nodes(wire.nodes)?;
        let declarations = decode_declarations(wire.declarations, &nodes)?;
        let artifact = Self {
            source_model_digest: wire.source_model_digest,
            requirements: wire.requirements,
            declarations,
            obligation_digest: wire.obligation_digest,
        };
        // Includes unfolded-size limits; rejects sharing references, unreachable
        // nodes, non-postorder layouts, and all alternate JSON spellings.
        let canonical = artifact.canonical_json()?;
        if canonical != bytes {
            return Err(DependentReplayError::NonCanonical);
        }
        artifact.check_digest_and_evidence()?;
        Ok(artifact)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = self.canonical_json()?;
        self.check_digest_and_evidence()?;
        Ok(bytes)
    }

    pub fn check(&self) -> Result<()> {
        self.encode().map(|_| ())
    }

    /// Replay saved evidence and compare the entire regenerated ordered model
    /// structurally; evidence expressions are excluded from project identity.
    /// This is a semantic-only comparison, not a source-model identity check;
    /// use check_project_bound when a frontend source-model binding is required.
    /// Does not establish that the current project proof script itself checks.
    pub fn check_project(
        &self,
        requirements: &[DependentRequirement],
        declarations: &[Declaration],
    ) -> Result<()> {
        self.check()?;
        if requirements.len() != self.requirements.len() {
            return Err(DependentReplayError::ProjectRequirementMismatch);
        }
        validate_requirement_fields_all(requirements)
            .map_err(|_| DependentReplayError::ProjectRequirementMismatch)?;
        let mut ordered: Vec<_> = requirements.iter().collect();
        ordered.sort_by(|a, b| target(a).cmp(&target(b)));
        if !self.requirements.iter().eq(ordered) {
            return Err(DependentReplayError::ProjectRequirementMismatch);
        }
        if declarations.len() != self.declarations.len()
            || wire_model(&self.declarations, false)?
                != wire_model(declarations, false)
                    .map_err(|_| DependentReplayError::ProjectDeclarationMismatch)?
        {
            return Err(DependentReplayError::ProjectDeclarationMismatch);
        }
        Ok(())
    }

    /// Additionally require the exact freshly regenerated source-model digest.
    /// Neither missing metadata nor a mismatching digest can satisfy binding.
    /// The caller must obtain the digest from checked source, not the artifact.
    pub fn check_project_bound(
        &self,
        requirements: &[DependentRequirement],
        declarations: &[Declaration],
        digest: [u8; 32],
    ) -> Result<()> {
        if self.source_model_digest != Some(digest) {
            return Err(DependentReplayError::ProjectSourceModelMismatch);
        }
        self.check_project(requirements, declarations)
    }

    fn canonical_json(&self) -> Result<Vec<u8>> {
        validate_bindings(&self.requirements, &self.declarations)?;
        if self.obligation_digest.len() != 64
            || !self
                .obligation_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(DependentReplayError::ObligationDigestMismatch);
        }
        self.serialize_canonical()
    }

    // Private serialization helper: callers must first validate bindings
    // and supply a freshly computed digest or validate its representation.
    fn serialize_canonical(&self) -> Result<Vec<u8>> {
        let (nodes, declarations) = wire_model(&self.declarations, true)?;
        let mut output = BoundedWriter::default();
        output.wire_artifact(&WireArtifact {
            format: FORMAT.into(),
            artifact_version: ARTIFACT_VERSION,
            model_version: MODEL_VERSION,
            semantics_version: SEMANTICS_VERSION,
            evidence_version: EVIDENCE_VERSION,
            verifier_version: VERIFIER_VERSION,
            evidence_kind: EVIDENCE_KIND.into(),
            hash_algorithm: HASH_ALGORITHM.into(),
            source_model_digest: self.source_model_digest,
            requirements: self.requirements.clone(),
            nodes,
            declarations,
            obligation_digest: self.obligation_digest.clone(),
        })?;
        output.finish()
    }

    fn check_digest_and_evidence(&self) -> Result<()> {
        if self.obligation_digest
            != obligation_digest(
                &self.requirements,
                &self.declarations,
                self.source_model_digest,
            )?
        {
            return Err(DependentReplayError::ObligationDigestMismatch);
        }
        self.check_evidence()
    }

    fn check_evidence(&self) -> Result<()> {
        let mut budget = Budget::new(Limits {
            steps: CHECK_STEPS,
            depth: dependent::MAX_DEPTH,
        })
        .map_err(DependentReplayError::Evidence)?;
        dependent::check_environment(&self.declarations, &mut budget)
            .map(|_| ())
            .map_err(DependentReplayError::Evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(ordinal: u32) -> GlobalId {
        GlobalId {
            owner: [0; 32],
            ordinal,
        }
    }
    fn e(node: Node) -> Expr {
        Expr::new(node).unwrap()
    }
    fn nat(n: u64) -> Expr {
        e(Node::NatLit(n))
    }
    fn global(n: u32) -> Expr {
        e(Node::Global(id(n)))
    }
    fn req(name: &str, ordinal: u32) -> DependentRequirement {
        DependentRequirement {
            requirement: Requirement {
                package: "example".into(),
                module: "<logic>".into(),
                function: name.into(),
                arity: 0,
                signature: "Prop".into(),
                access: "theorem".into(),
                requirement_digest: "a".repeat(64),
            },
            theorem: id(ordinal),
        }
    }
    fn equality() -> Expr {
        e(Node::Eq(e(Node::Nat), nat(0), nat(0)))
    }
    fn reflexivity() -> Expr {
        e(Node::Refl(e(Node::Nat), nat(0)))
    }
    fn fixture() -> DependentArtifact {
        DependentArtifact::new(
            vec![req("z_second", 5), req("a_first", 4)],
            vec![
                Declaration::Inductive(InductiveFamily {
                    id: id(0),
                    parameters: vec![],
                    indices: vec![e(Node::Nat)],
                    sort: 1,
                    constructors: vec![Constructor {
                        id: id(1),
                        fields: vec![],
                        result: e(Node::App(global(0), nat(0))),
                    }],
                }),
                Declaration::Definition {
                    id: id(2),
                    ty: e(Node::App(global(0), nat(0))),
                    body: global(1),
                },
                Declaration::Theorem {
                    id: id(3),
                    proposition: equality(),
                    evidence: reflexivity(),
                },
                Declaration::Theorem {
                    id: id(4),
                    proposition: equality(),
                    evidence: global(3),
                },
                Declaration::Theorem {
                    id: id(5),
                    proposition: equality(),
                    evidence: global(4),
                },
            ],
        )
        .unwrap()
    }

    #[test]
    fn golden_semantic_digest_and_wire() {
        let requirements = vec![req("truth", 0)];
        let declarations = vec![Declaration::Theorem {
            id: id(0),
            proposition: equality(),
            evidence: reflexivity(),
        }];
        let wire_id = format!(r#"{{"owner":[{}],"ordinal":0}}"#, vec!["0"; 32].join(","));
        let inventory_digest = "a".repeat(64);
        let req = format!(
            r#"{{"requirement":{{"package":"example","module":"<logic>","function":"truth","arity":0,"signature":"Prop","access":"theorem","requirement_digest":"{inventory_digest}"}},"theorem":{wire_id}}}"#
        );
        for (artifact, source, digest) in [
            (
                DependentArtifact::new(requirements.clone(), declarations.clone()).unwrap(),
                "null".to_owned(),
                "5a26b7fc4ef27d9125b9601537338cad65450f2b05802eb95dabe64ef8b6917f",
            ),
            (
                DependentArtifact::new_bound(requirements.clone(), declarations.clone(), [7; 32])
                    .unwrap(),
                format!("[{}]", vec!["7"; 32].join(",")),
                "a427a27289526585b547ca5a38079fe84026ebc1c65cab85b88e984216423507",
            ),
        ] {
            let expected = format!(
                concat!(
                    r#"{{"format":"mesh-native-dependent-replay","artifact_version":2,"model_version":1,"semantics_version":1,"evidence_version":2,"verifier_version":2,"evidence_kind":"dependent-proof","hash_algorithm":"sha256","#,
                    r#""source_model_digest":{source},"requirements":[{req}],"nodes":["Nat",{{"NatLit":0}},{{"NatLit":0}},{{"Eq":[0,1,2]}},"Nat",{{"NatLit":0}},{{"Refl":[4,5]}}],"declarations":[{{"Theorem":{{"id":{wire_id},"proposition":3,"evidence":6}}}}],"obligation_digest":"{digest}"}}"#
                ),
                source = source,
                req = req,
                wire_id = wire_id,
                digest = digest
            );
            assert_eq!(artifact.obligation_digest, digest);
            assert_eq!(artifact.encode().unwrap(), expected.as_bytes());
            let encoded = DependentArtifact::new_encoded(
                requirements.clone(),
                declarations.clone(),
                artifact.source_model_digest,
            )
            .unwrap();
            assert_eq!(encoded.as_bytes(), expected.as_bytes());
            let decoded = DependentArtifact::decode(expected.as_bytes()).unwrap();
            assert_eq!(decoded.source_model_digest, artifact.source_model_digest);
            assert_eq!(decoded.encode().unwrap(), expected.as_bytes());
        }
    }

    #[test]
    fn fresh_encoded_checks_full_evidence_and_matches_existing_encoding() {
        let fixture = fixture();
        let mut requirements = fixture.requirements.clone();
        requirements.reverse(); // construction must sort bindings
        for source in [None, Some([7; 32])] {
            let artifact = match source {
                Some(digest) => DependentArtifact::new_bound(
                    requirements.clone(),
                    fixture.declarations.clone(),
                    digest,
                ),
                None => DependentArtifact::new(requirements.clone(), fixture.declarations.clone()),
            }
            .unwrap();
            let encoded = DependentArtifact::new_encoded(
                requirements.clone(),
                fixture.declarations.clone(),
                source,
            )
            .unwrap();
            assert_eq!(encoded.as_bytes(), artifact.encode().unwrap());
            let decoded = DependentArtifact::decode(encoded.as_bytes()).unwrap();
            assert_eq!(decoded.obligation_digest, artifact.obligation_digest);
            assert_eq!(decoded.source_model_digest, source);

            // Neither requested nor unrequested library theorem evidence
            // may be accepted just because the semantic digest is valid.
            for index in [2, 4] {
                let mut declarations = fixture.declarations.clone();
                if let Declaration::Theorem { evidence, .. } = &mut declarations[index] {
                    *evidence = nat(0);
                }
                assert!(matches!(
                    DependentArtifact::new_encoded(requirements.clone(), declarations, source),
                    Err(DependentReplayError::Evidence(_))
                ));
            }
            assert!(matches!(
                DependentArtifact::new_encoded(
                    vec![req("same", 4), req("same", 5)],
                    fixture.declarations.clone(),
                    source,
                ),
                Err(DependentReplayError::DuplicateRequirement)
            ));
            // Evidence-only roots also incur the full wire occurrence cap.
            let mut declarations = fixture.declarations.clone();
            let mut shared = e(Node::Nat);
            for _ in 0..16 {
                shared = e(Node::App(shared.clone(), shared));
            }
            if let Declaration::Theorem { evidence, .. } = &mut declarations[4] {
                *evidence = shared;
            }
            assert!(matches!(
                DependentArtifact::new_encoded(requirements.clone(), declarations, source),
                Err(DependentReplayError::LimitExceeded { .. })
            ));
        }
    }

    #[test]
    fn checked_export_retains_exact_evidence_and_validates_bindings() {
        let fixture = fixture();
        let mut requirements = fixture.requirements.clone();
        requirements.reverse();
        let mut declarations = fixture.declarations.clone();
        let mut fuel = Budget::new(Limits {
            depth: 64, // stricter than the fixed replay depth
            steps: CHECK_STEPS,
        })
        .unwrap();
        let checked = dependent::check_environment(&declarations, &mut fuel)
            .unwrap()
            .into_checked_declarations();
        // Change the caller's original evidence after checking. The token
        // must export the exact checked syntax, rather than the replacement.
        let Declaration::Theorem { evidence, .. } = &mut declarations[4] else {
            unreachable!()
        };
        *evidence = nat(0);
        assert!(matches!(
            DependentArtifact::new_encoded(requirements.clone(), declarations, Some([7; 32])),
            Err(DependentReplayError::Evidence(_))
        ));
        let bytes = DependentArtifact::new_encoded_from_checked(
            requirements.clone(),
            checked,
            Some([7; 32]),
        )
        .unwrap();
        let raw = DependentArtifact::new_encoded(
            requirements.clone(),
            fixture.declarations.clone(),
            Some([7; 32]),
        )
        .unwrap();
        assert_eq!(bytes.as_bytes(), raw.as_bytes());
        let decoded = DependentArtifact::decode(bytes.as_bytes()).unwrap();
        decoded
            .check_project_bound(&requirements, &fixture.declarations, [7; 32])
            .unwrap();
        assert!(matches!(
            decoded.check_project_bound(&requirements, &fixture.declarations, [8; 32]),
            Err(DependentReplayError::ProjectSourceModelMismatch)
        ));

        let make = |requirements| {
            let mut fuel = Budget::new(Limits::default()).unwrap();
            let checked = dependent::check_environment(&fixture.declarations, &mut fuel)
                .unwrap()
                .into_checked_declarations();
            DependentArtifact::new_encoded_from_checked(requirements, checked, None)
        };
        assert!(matches!(
            make(vec![req("not_a_theorem", 2)]),
            Err(DependentReplayError::MissingTheorem(_))
        ));
        assert!(matches!(
            make(vec![req("same", 4), req("same", 5)]),
            Err(DependentReplayError::DuplicateRequirement)
        ));
        assert!(matches!(
            make(vec![req("first", 4), req("second", 4)]),
            Err(DependentReplayError::DuplicateTheoremBinding(_))
        ));
        assert!(matches!(
            make(vec![]),
            Err(DependentReplayError::InvalidRequirement("empty inventory"))
        ));
        let mut bad_arity = req("first", 4);
        bad_arity.requirement.arity = 1;
        assert!(matches!(
            make(vec![bad_arity]),
            Err(DependentReplayError::InvalidRequirement("arity"))
        ));
        let detached = make(requirements).unwrap();
        assert_eq!(detached.as_bytes(), fixture.encode().unwrap());
    }

    #[test]
    fn checked_export_enforces_wire_limits() {
        // The core accepts a compactly shared term with more unfolded
        // occurrences than an artifact can encode.
        let mut body = e(Node::BoolLit(true));
        for _ in 0..16 {
            body = e(Node::Prim(Primitive::BoolAnd, vec![body.clone(), body]));
        }
        let declarations = [
            Declaration::Definition {
                id: id(0),
                ty: e(Node::Bool),
                body,
            },
            Declaration::Theorem {
                id: id(1),
                proposition: equality(),
                evidence: reflexivity(),
            },
        ];
        let mut fuel = Budget::new(Limits {
            steps: CHECK_STEPS,
            depth: dependent::MAX_DEPTH,
        })
        .unwrap();
        let checked = dependent::check_environment(&declarations, &mut fuel)
            .unwrap()
            .into_checked_declarations();
        assert!(matches!(
            DependentArtifact::new_encoded_from_checked(vec![req("proof", 1)], checked, None),
            Err(DependentReplayError::LimitExceeded { .. })
        ));
    }

    #[test]
    fn checked_export_measures_successful_work_across_fresh_budgets() {
        use crate::scalar_decision::{decide_for_profile, Decision};
        let proposition = e(Node::Pi(
            e(Node::Bool),
            e(Node::Eq(
                e(Node::Bool),
                e(Node::Local(0)),
                e(Node::Local(0)),
            )),
        ));
        let mut fuel = Budget::new(Limits::default()).unwrap();
        let mut env = dependent::check_environment(&[], &mut fuel).unwrap();
        let model = env.scalar_obligation(&proposition, &mut fuel).unwrap();
        let Decision::Equivalent(certificate) =
            decide_for_profile(&model, crate::scalar_circuit::CircuitProfile::V2).unwrap()
        else {
            panic!("expected tautology");
        };
        let evidence = e(Node::ScalarProof {
            proposition: proposition.clone(),
            certificate: Arc::new(certificate),
        });
        let decl = |ordinal| Declaration::Theorem {
            id: id(ordinal),
            proposition: proposition.clone(),
            evidence: evidence.clone(),
        };
        let mut bad = decl(0);
        if let Declaration::Theorem { evidence, .. } = &mut bad {
            *evidence = e(Node::ScalarProof {
                proposition: proposition.clone(),
                certificate: Arc::new(Certificate {
                    nodes: vec![],
                    gate_roots: vec![],
                }),
            });
        }
        let fresh = || {
            Budget::new(Limits {
                steps: CHECK_STEPS,
                depth: dependent::MAX_DEPTH,
            })
            .unwrap()
        };
        // A failed (charged) replay must not enter the retained model or
        // count toward its replay budget, nor may unrelated successful queries.
        let mut failed = fresh();
        assert!(env.append(&bad, &mut failed).is_err());
        assert!(CHECK_STEPS - failed.remaining() >= 34_000_000);
        env.check_proof(&proposition, &evidence, &mut fresh())
            .unwrap();
        for ordinal in 0..2 {
            env.append(&decl(ordinal), &mut fresh()).unwrap();
        }
        let requirements = vec![req("proof", 1)];
        let accepted = DependentArtifact::new_encoded_from_checked(
            requirements.clone(),
            env.into_checked_declarations(),
            None,
        )
        .unwrap();
        assert_eq!(
            DependentArtifact::decode(accepted.as_bytes())
                .unwrap()
                .declarations
                .len(),
            2
        );

        // Three successful scalar replays exceed the artifact's shared
        // 100M budget even though each fits its own checking request.
        let declarations = vec![decl(0), decl(1), decl(2)];
        let mut env = dependent::check_environment(&[], &mut fresh()).unwrap();
        for decl in &declarations {
            env.append(decl, &mut fresh()).unwrap();
        }
        assert!(matches!(
            DependentArtifact::new_encoded_from_checked(
                requirements.clone(),
                env.into_checked_declarations(),
                None
            ),
            Err(DependentReplayError::Evidence(CheckError::StepLimit))
        ));
        assert!(matches!(
            DependentArtifact::new_encoded(requirements, declarations, None),
            Err(DependentReplayError::Evidence(_))
        ));
    }

    #[test]
    fn bound_identity_requires_digest_and_exact_semantic_model() {
        let detached = fixture();
        let digest = [7; 32];
        let mut requirements = detached.requirements.clone();
        requirements.reverse();
        let mut declarations = detached.declarations.clone();
        let bound =
            DependentArtifact::new_bound(requirements.clone(), declarations.clone(), digest)
                .unwrap();
        assert_eq!(detached.source_model_digest, None);
        assert_eq!(bound.source_model_digest, Some(digest));
        assert_ne!(detached.obligation_digest, bound.obligation_digest);
        let different =
            DependentArtifact::new_bound(requirements.clone(), declarations.clone(), [8; 32])
                .unwrap();
        assert_ne!(different.obligation_digest, bound.obligation_digest);
        let bound = DependentArtifact::decode(&bound.encode().unwrap()).unwrap();
        bound
            .check_project_bound(&requirements, &declarations, digest)
            .unwrap();
        for artifact in [&detached, &different] {
            assert!(matches!(
                artifact.check_project_bound(&requirements, &declarations, digest),
                Err(DependentReplayError::ProjectSourceModelMismatch)
            ));
        }
        // Matching source metadata never substitutes for structural identity.
        requirements[0].requirement.requirement_digest = "b".repeat(64);
        assert!(matches!(
            bound.check_project_bound(&requirements, &declarations, digest),
            Err(DependentReplayError::ProjectRequirementMismatch)
        ));
        requirements[0].requirement.requirement_digest = "a".repeat(64);
        declarations.swap(3, 4);
        assert!(matches!(
            bound.check_project_bound(&requirements, &declarations, digest),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
        declarations.swap(3, 4);
        if let Declaration::Theorem { evidence, .. } = &mut declarations[4] {
            *evidence = reflexivity();
        }
        let fresh =
            DependentArtifact::new_bound(requirements.clone(), declarations.clone(), digest)
                .unwrap();
        assert_eq!(fresh.obligation_digest, bound.obligation_digest);
        bound
            .check_project_bound(&requirements, &declarations, digest)
            .unwrap();
        // Digest equality is not proof evidence.
        let mut invalid = bound.clone();
        if let Declaration::Theorem { evidence, .. } = &mut invalid.declarations[4] {
            *evidence = nat(0);
        }
        assert!(matches!(
            invalid.check_project_bound(&requirements, &declarations, digest),
            Err(DependentReplayError::Evidence(_))
        ));
        for source in [None, Some([8; 32])] {
            let mut changed = bound.clone();
            changed.source_model_digest = source;
            assert!(matches!(
                changed.check(),
                Err(DependentReplayError::ObligationDigestMismatch)
            ));
            assert!(matches!(
                DependentArtifact::decode(&changed.canonical_json().unwrap()),
                Err(DependentReplayError::ObligationDigestMismatch)
            ));
        }
    }

    #[test]
    fn complete_identity_and_evidence_exclusion() {
        let artifact = fixture();
        let bytes = artifact.encode().unwrap();
        let decoded = DependentArtifact::decode(&bytes).unwrap();
        assert_eq!(decoded.encode().unwrap(), bytes);
        let mut requirements = artifact.requirements.clone();
        requirements.reverse();
        artifact
            .check_project(&requirements, &artifact.declarations)
            .unwrap();
        let mut changed = artifact.declarations.clone();
        if let Declaration::Theorem { evidence, .. } = &mut changed[4] {
            *evidence = reflexivity();
        }
        let fresh = DependentArtifact::new(requirements.clone(), changed.clone()).unwrap();
        assert_eq!(fresh.obligation_digest, artifact.obligation_digest);
        assert_ne!(fresh.encode().unwrap(), bytes);
        artifact.check_project(&requirements, &changed).unwrap();
        if let Declaration::Theorem { evidence, .. } = &mut changed[4] {
            *evidence = nat(0);
        }
        // Project matching verifies saved proofs, not regenerated evidence.
        artifact.check_project(&requirements, &changed).unwrap();
        let mut forged = artifact.clone();
        forged.declarations = changed;
        assert!(matches!(
            forged.check(),
            Err(DependentReplayError::Evidence(_))
        ));
        let mut changed = artifact.declarations.clone();
        if let Declaration::Inductive(family) = &mut changed[0] {
            family.constructors[0].result = e(Node::App(global(0), nat(1)));
        }
        assert!(artifact.check_project(&requirements, &changed).is_err());
        let mut stale = artifact.clone();
        stale.declarations = changed;
        assert!(matches!(
            stale.check(),
            Err(DependentReplayError::ObligationDigestMismatch)
        ));
        assert!(artifact
            .check_project(&requirements[..1], &artifact.declarations)
            .is_err());
        let mut changed = artifact.declarations.clone();
        changed.swap(3, 4);
        assert!(artifact.check_project(&requirements, &changed).is_err());
        requirements[0].requirement.requirement_digest = "b".repeat(64);
        assert!(artifact
            .check_project(&requirements, &artifact.declarations)
            .is_err());
    }

    #[test]
    fn scalar_signed_proof_round_trip_and_tampering() {
        use crate::scalar_decision::{decide_for_profile, Decision};

        let pi = |domain, body| e(Node::Pi(domain, body));
        let le = |a, b| {
            e(Node::Prim(
                Primitive::IntLe,
                vec![e(Node::Local(a)), e(Node::Local(b))],
            ))
        };
        let asserted = |value| e(Node::Eq(e(Node::Bool), value, e(Node::BoolLit(true))));

        // Check the shared artifact budget with two certified signed-order
        // lemmas: transitivity and totality over the whole machine Int domain.
        let transitivity = pi(
            e(Node::Int),
            pi(
                e(Node::Int),
                pi(
                    e(Node::Int),
                    pi(
                        asserted(le(2, 1)),
                        pi(asserted(le(2, 1)), asserted(le(4, 2))),
                    ),
                ),
            ),
        );
        let totality = pi(
            e(Node::Int),
            pi(
                e(Node::Int),
                asserted(e(Node::Prim(Primitive::BoolOr, vec![le(1, 0), le(0, 1)]))),
            ),
        );
        let mut budget = Budget::new(Limits::default()).unwrap();
        let env = dependent::check_environment(&[], &mut budget).unwrap();
        let mut declarations = Vec::new();
        for (ordinal, proposition) in [(0, transitivity), (1, totality)] {
            let model = env.scalar_obligation(&proposition, &mut budget).unwrap();
            let Decision::Equivalent(certificate) =
                decide_for_profile(&model, crate::scalar_circuit::CircuitProfile::V2).unwrap()
            else {
                panic!("expected signed-order tautology");
            };
            declarations.push(Declaration::Theorem {
                id: id(ordinal),
                proposition: proposition.clone(),
                evidence: e(Node::ScalarProof {
                    proposition,
                    certificate: Arc::new(certificate),
                }),
            });
        }
        let requirements = vec![req("transitivity", 0), req("totality", 1)];
        let mut fuel = Budget::new(Limits {
            steps: CHECK_STEPS,
            depth: dependent::MAX_DEPTH,
        })
        .unwrap();
        let checked = dependent::check_environment(&declarations, &mut fuel)
            .unwrap()
            .into_checked_declarations();
        let encoded =
            DependentArtifact::new_encoded_from_checked(requirements.clone(), checked, None)
                .unwrap();
        let bytes = encoded.as_bytes();
        assert_eq!(
            DependentArtifact::new_encoded(requirements, declarations, None)
                .unwrap()
                .as_bytes(),
            bytes
        );
        let decoded = DependentArtifact::decode(bytes).unwrap();
        assert_eq!(decoded.encode().unwrap(), bytes);

        // The nested certificate uses the same canonical field-order rule
        // as the surrounding artifact, not an opaque blob or a normalized BDD.
        let wire: WireArtifact = serde_json::from_slice(bytes).unwrap();
        let certificate = wire
            .nodes
            .iter()
            .find_map(|node| match node {
                WireNode::ScalarProof { certificate, .. } => Some(certificate),
                _ => None,
            })
            .unwrap();
        let canonical = serde_json::to_string(certificate.as_ref()).unwrap();
        let reordered = format!(
            r#"{{"gate_roots":{},"nodes":{}}}"#,
            serde_json::to_string(&certificate.gate_roots).unwrap(),
            serde_json::to_string(&certificate.nodes).unwrap()
        );
        let noncanonical = std::str::from_utf8(bytes)
            .unwrap()
            .replacen(&canonical, &reordered, 1);
        assert!(matches!(
            DependentArtifact::decode(noncanonical.as_bytes()),
            Err(DependentReplayError::NonCanonical)
        ));

        // Mutate a gate root without changing the semantic projection: the
        // canonical wire and digest checks must pass, but the kernel must not.
        let mut wire = wire;
        let certificate = wire
            .nodes
            .iter_mut()
            .find_map(|node| match node {
                WireNode::ScalarProof { certificate, .. } => Some(certificate),
                _ => None,
            })
            .unwrap();
        Arc::make_mut(certificate).gate_roots[0] ^= 1;
        let tampered = bounded_json(&wire).unwrap();
        assert_ne!(tampered, bytes);
        assert!(matches!(
            DependentArtifact::decode(&tampered),
            Err(DependentReplayError::Evidence(CheckError::InDeclaration(_, cause)))
                if *cause == CheckError::InvalidScalarCertificate
        ));
    }

    #[test]
    fn fast_scalar_certificate_serialization_matches_serde() {
        use crate::scalar_certificate::BddNode;

        // Cross every decimal width boundary, including the unsigned limit.
        let values = [
            0,
            1,
            9,
            10,
            99,
            100,
            999,
            1_000,
            9_999,
            10_000,
            99_999,
            100_000,
            999_999,
            1_000_000,
            9_999_999,
            10_000_000,
            99_999_999,
            100_000_000,
            999_999_999,
            1_000_000_000,
            u32::MAX,
        ];
        let certificate = Arc::new(Certificate {
            nodes: values
                .windows(3)
                .map(|v| BddNode {
                    var: v[0],
                    low: v[1],
                    high: v[2],
                })
                .collect(),
            gate_roots: values.to_vec(),
        });
        let empty = Arc::new(Certificate {
            nodes: vec![],
            gate_roots: vec![],
        });

        // Compare complete artifact and semantic projection bytes with the
        // derived Serde representation. Deliberately include syntax-only
        // certificates (not kernel proofs), repeated shared occurrences,
        // other node variants, Unicode and escaped requirement strings.
        let mut wire: WireArtifact = serde_json::from_slice(&fixture().encode().unwrap()).unwrap();
        wire.requirements[0].requirement.signature = "é\n\t\u{0000}\"\\".into();
        for certificate in [certificate.clone(), empty, certificate] {
            let proposition = wire.nodes.len() as u32;
            wire.nodes.push(WireNode::BoolLit(true));
            wire.nodes.push(WireNode::ScalarProof {
                proposition,
                certificate,
            });
            wire.nodes.push(WireNode::NatLit(u64::MAX));
        }
        let mut output = BoundedWriter::default();
        output.wire_artifact(&wire).unwrap();
        assert_eq!(output.finish().unwrap(), bounded_json(&wire).unwrap());
        assert_eq!(
            semantic_payload(
                wire.source_model_digest,
                &wire.requirements,
                &wire.nodes,
                &wire.declarations,
            )
            .unwrap(),
            bounded_json(&(
                wire.source_model_digest,
                &wire.requirements,
                &wire.nodes,
                &wire.declarations,
            ))
            .unwrap()
        );
    }

    #[test]
    fn fast_scalar_certificate_serialization_retains_output_bounds() {
        use crate::scalar_certificate::BddNode;

        let certificate = Certificate {
            nodes: vec![BddNode {
                var: u32::MAX,
                low: 0,
                high: 1,
            }],
            gate_roots: vec![u32::MAX],
        };
        let expected = bounded_json(&certificate).unwrap();
        // Exact byte boundary succeeds; each smaller capacity fails without
        // ever appending past the limit, including mid-row and mid-number.
        for remaining in [0, 1, expected.len() / 2, expected.len() - 1, expected.len()] {
            let mut output = BoundedWriter(vec![0; MAX_ARTIFACT_BYTES - remaining]);
            let result = output.certificate(&certificate);
            assert!(output.0.len() <= MAX_ARTIFACT_BYTES);
            if remaining == expected.len() {
                result.unwrap();
                assert!(output.0.ends_with(&expected));
            } else {
                assert!(matches!(
                    result,
                    Err(DependentReplayError::LimitExceeded {
                        resource: "artifact bytes",
                        limit: MAX_ARTIFACT_BYTES,
                    })
                ));
            }
        }

        // Each BDD record contributes seven tokens (object, three keys,
        // three values). The surrounding certificate contributes five.
        // Exercise both sides of the same lexical bound on fast output.
        for count in [(MAX_JSON_TOKENS - 5) / 7, (MAX_JSON_TOKENS - 5) / 7 + 1] {
            let mut output = BoundedWriter::default();
            let certificate = Certificate {
                nodes: vec![
                    BddNode {
                        var: 0,
                        low: 0,
                        high: 1
                    };
                    count
                ],
                gate_roots: vec![],
            };
            output.certificate(&certificate).unwrap();
            let result = output.finish();
            if count * 7 + 5 <= MAX_JSON_TOKENS {
                result.unwrap();
            } else {
                assert!(matches!(
                    result,
                    Err(DependentReplayError::LimitExceeded {
                        resource: "JSON tokens",
                        limit: MAX_JSON_TOKENS,
                    })
                ));
            }
        }
    }

    #[test]
    fn scalar_proof_wire_identity_and_bounds() {
        use crate::scalar_certificate::{BddNode, MAX_BDD_NODES, MAX_GATE_ROOTS};

        // This is a syntax-only fixture, not a valid proof.
        let certificate = Arc::new(Certificate {
            nodes: vec![BddNode {
                var: 0,
                low: 0,
                high: 1,
            }],
            gate_roots: vec![0, 1, 2],
        });
        let proof = e(Node::ScalarProof {
            proposition: e(Node::BoolLit(true)),
            certificate: certificate.clone(),
        });
        let mut encoder = Encoder::default();
        assert_eq!(encoder.expr(&proof).unwrap(), 1);
        let expected = br#"[{"BoolLit":true},{"ScalarProof":{"proposition":0,"certificate":{"nodes":[{"var":0,"low":0,"high":1}],"gate_roots":[0,1,2]}}}]"#;
        assert_eq!(bounded_json(&encoder.nodes).unwrap(), expected);
        let decoded = decode_nodes(serde_json::from_slice(expected).unwrap()).unwrap();
        let Node::ScalarProof {
            certificate: recovered,
            ..
        } = decoded[1].node()
        else {
            panic!("expected scalar proof");
        };
        assert_eq!(recovered, &certificate);
        for bad in [1, 2, u32::MAX] {
            let malformed = String::from_utf8(expected.to_vec())
                .unwrap()
                .replace("\"proposition\":0", &format!("\"proposition\":{bad}"));
            assert!(matches!(
                decode_nodes(serde_json::from_str(&malformed).unwrap()),
                Err(DependentReplayError::InvalidExpressionReference(i)) if i == bad
            ));
        }
        // A proof in a definition body is a semantic root: the certificate
        // bytes must participate in identity, unlike theorem-only evidence.
        let model = |body| {
            vec![Declaration::Definition {
                id: id(0),
                ty: e(Node::Sort(0)),
                body,
            }]
        };
        let mut altered = certificate.as_ref().clone();
        altered.gate_roots[0] = 1;
        let altered = e(Node::ScalarProof {
            proposition: e(Node::BoolLit(true)),
            certificate: Arc::new(altered),
        });
        assert!(
            wire_model(&model(proof), false).unwrap()
                != wire_model(&model(altered), false).unwrap()
        );

        // Typed certificate bounds apply independently of JSON preflight.
        let oversized = format!(
            r#"{{"ScalarProof":{{"proposition":0,"certificate":{{"nodes":[],"gate_roots":[{}0]}}}}}}"#,
            "0,".repeat(MAX_GATE_ROOTS)
        );
        assert!(serde_json::from_str::<WireNode>(&oversized).is_err());
        let oversized = format!(
            r#"{{"ScalarProof":{{"proposition":0,"certificate":{{"nodes":[{}{{"var":0,"low":0,"high":1}}],"gate_roots":[]}}}}}}"#,
            r#"{"var":0,"low":0,"high":1},"#.repeat(MAX_BDD_NODES)
        );
        assert!(serde_json::from_str::<WireNode>(&oversized).is_err());
    }

    #[test]
    fn bindings_and_unrequested_library_evidence_are_checked() {
        let a = fixture();
        let make = |r| DependentArtifact::new(r, a.declarations.clone());
        assert!(make(vec![]).is_err());
        assert!(make(vec![req("constructor", 1)]).is_err());
        assert!(make(vec![req("definition", 2)]).is_err());
        assert!(make(vec![req("unknown", 10)]).is_err());
        assert!(make(vec![req("same", 4), req("same", 5)]).is_err());
        assert!(make(vec![req("one", 4), req("two", 4)]).is_err());
        let mut invalid = a.clone();
        if let Declaration::Theorem { evidence, .. } = &mut invalid.declarations[2] {
            *evidence = nat(0);
        }
        assert!(matches!(
            invalid.check(),
            Err(DependentReplayError::Evidence(_))
        ));
        let mut invalid = a.clone();
        if let Declaration::Inductive(family) = &mut invalid.declarations[0] {
            family.constructors[0].id = id(4);
        }
        assert!(matches!(
            invalid.check(),
            Err(DependentReplayError::DuplicateDeclaration(_))
        ));
    }

    #[test]
    fn checked_indexed_elimination_round_trip() {
        let at = |index| e(Node::App(global(0), index));
        let local = |index| e(Node::Local(index));
        let lam = |ty, body| e(Node::Lam(ty, body));
        let eq = |ty, left, right| e(Node::Eq(ty, left, right));
        let refl = |ty, value| e(Node::Refl(ty, value));
        let family = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![],
            indices: vec![e(Node::Nat)],
            sort: 1,
            constructors: vec![Constructor {
                id: id(1),
                fields: vec![],
                result: at(nat(0)),
            }],
        });
        // Motive refers to both the subject and its index.
        let motive = lam(
            e(Node::Nat),
            lam(at(local(0)), eq(at(local(1)), local(0), local(0))),
        );
        let proof = e(Node::Eliminate {
            family: id(0),
            kind: Elimination::Case,
            motive_sort: 0,
            motive,
            subject: global(1),
            branches: vec![refl(at(nat(0)), global(1))],
        });
        let theorem = Declaration::Theorem {
            id: id(2),
            proposition: eq(at(nat(0)), global(1), global(1)),
            evidence: proof,
        };
        let artifact =
            DependentArtifact::new(vec![req("indexed", 2)], vec![family, theorem]).unwrap();
        let bytes = artifact.encode().unwrap();
        DependentArtifact::decode(&bytes)
            .unwrap()
            .check_project(&artifact.requirements, &artifact.declarations)
            .unwrap();
    }

    #[test]
    fn checked_nat_induction_round_trip_and_identity() {
        let local = |i| e(Node::Local(i));
        let lam = |ty, body| e(Node::Lam(ty, body));
        let eq = |a, b| e(Node::Eq(e(Node::Nat), a, b));
        let refl = |a| e(Node::Refl(e(Node::Nat), a));
        let succ = |a| e(Node::Prim(Primitive::NatSucc, vec![a]));
        let nat_ty = e(Node::Nat);

        // Computational induction over Nat, kept in the semantic model.
        let double = |zero| Declaration::Definition {
            id: id(0),
            ty: e(Node::Pi(nat_ty.clone(), nat_ty.clone())),
            body: lam(
                nat_ty.clone(),
                e(Node::NatEliminate {
                    kind: Elimination::Induction,
                    motive_sort: 1,
                    motive: lam(nat_ty.clone(), nat_ty.clone()),
                    subject: local(0),
                    zero,
                    succ: lam(nat_ty.clone(), lam(nat_ty.clone(), succ(succ(local(0))))),
                }),
            ),
        };
        // Proof induction over Nat, using the predecessor hypothesis in
        // transport, not merely a computational case on a closed literal.
        let induction = |step| {
            lam(
                nat_ty.clone(),
                e(Node::NatEliminate {
                    kind: Elimination::Induction,
                    motive_sort: 0,
                    motive: lam(nat_ty.clone(), eq(local(0), local(0))),
                    subject: local(0),
                    zero: refl(nat(0)),
                    succ: step,
                }),
            )
        };
        let theorem = |evidence| Declaration::Theorem {
            id: id(1),
            proposition: e(Node::Pi(nat_ty.clone(), eq(local(0), local(0)))),
            evidence,
        };
        let step = lam(
            nat_ty.clone(),
            lam(
                eq(local(0), local(0)),
                e(Node::Transport(
                    nat_ty.clone(),
                    local(1),
                    local(1),
                    lam(nat_ty.clone(), eq(succ(local(2)), succ(local(0)))),
                    local(0),
                    refl(succ(local(1))),
                )),
            ),
        );
        let artifact = DependentArtifact::new(
            vec![req("nat_induction", 1)],
            vec![double(nat(0)), theorem(induction(step))],
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        let decoded = DependentArtifact::decode(&bytes).unwrap();
        assert_eq!(decoded.encode().unwrap(), bytes);
        decoded
            .check_project(&artifact.requirements, &artifact.declarations)
            .unwrap();

        let mut wire: WireArtifact = serde_json::from_slice(&bytes).unwrap();
        let (index, node) = wire
            .nodes
            .iter_mut()
            .enumerate()
            .find(|(_, node)| matches!(node, WireNode::NatEliminate { .. }))
            .unwrap();
        let WireNode::NatEliminate { succ, .. } = node else {
            unreachable!();
        };
        *succ = index as u32;
        assert!(matches!(
            DependentArtifact::decode(&bounded_json(&wire).unwrap()),
            Err(DependentReplayError::InvalidExpressionReference(i)) if i == index as u32
        ));

        let changed = vec![double(nat(1)), artifact.declarations[1].clone()];
        let fresh = DependentArtifact::new(artifact.requirements.clone(), changed.clone()).unwrap();
        assert_ne!(fresh.obligation_digest, artifact.obligation_digest);
        assert!(matches!(
            decoded.check_project(&artifact.requirements, &changed),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));

        let changed = vec![double(nat(0)), theorem(lam(nat_ty.clone(), refl(local(0))))];
        let fresh = DependentArtifact::new(artifact.requirements.clone(), changed.clone()).unwrap();
        assert_eq!(fresh.obligation_digest, artifact.obligation_digest);
        assert_ne!(fresh.encode().unwrap(), bytes);
        decoded
            .check_project(&artifact.requirements, &changed)
            .unwrap();

        // Even canonical syntax with the right semantic digest must have
        // its successor branch checked by the kernel during decoding.
        let mut invalid = artifact.clone();
        invalid.declarations[1] = theorem(induction(nat(0)));
        let invalid = invalid.canonical_json().unwrap();
        assert!(matches!(
            DependentArtifact::decode(&invalid),
            Err(DependentReplayError::Evidence(_))
        ));
    }

    #[test]
    fn checked_empty_prop_large_elimination_round_trip() {
        let empty = Declaration::Inductive(InductiveFamily {
            id: id(0),
            parameters: vec![],
            indices: vec![],
            sort: 0,
            constructors: vec![],
        });
        let absurd = e(Node::Eliminate {
            family: id(0),
            kind: Elimination::Case,
            motive_sort: 1,
            motive: e(Node::Lam(global(0), e(Node::Nat))),
            subject: e(Node::Local(0)),
            branches: vec![],
        });
        let definition = Declaration::Definition {
            id: id(1),
            ty: e(Node::Pi(global(0), e(Node::Nat))),
            body: e(Node::Lam(global(0), absurd)),
        };
        let artifact = DependentArtifact::new(
            vec![req("truth", 2)],
            vec![
                empty,
                definition,
                Declaration::Theorem {
                    id: id(2),
                    proposition: equality(),
                    evidence: reflexivity(),
                },
            ],
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        assert_eq!(
            DependentArtifact::decode(&bytes).unwrap().encode().unwrap(),
            bytes
        );
    }

    #[test]
    fn flat_encoding_does_not_depend_on_sharing() {
        let x = nat(u64::MAX);
        let shared = e(Node::Eq(e(Node::Nat), x.clone(), x));
        let separate = e(Node::Eq(e(Node::Nat), nat(u64::MAX), nat(u64::MAX)));
        let make = |proposition| {
            DependentArtifact::new(
                vec![req("equal", 0)],
                vec![Declaration::Theorem {
                    id: id(0),
                    proposition,
                    evidence: e(Node::Refl(e(Node::Nat), nat(u64::MAX))),
                }],
            )
            .unwrap()
        };
        assert_eq!(
            make(shared).encode().unwrap(),
            make(separate).encode().unwrap()
        );
    }

    #[test]
    fn all_wire_node_variants_round_trip() {
        let a = nat(0);
        let b = nat(1);
        let c = nat(2);
        let items = [
            e(Node::Sort(0)),
            e(Node::Local(5)),
            global(1),
            e(Node::Pi(a.clone(), b.clone())),
            e(Node::Lam(a.clone(), b.clone())),
            e(Node::App(a.clone(), b.clone())),
            e(Node::Let(a.clone(), b.clone(), c.clone())),
            e(Node::Bool),
            e(Node::Int),
            e(Node::Nat),
            e(Node::BoolLit(true)),
            e(Node::BoolEliminate {
                motive_sort: 1,
                motive: a.clone(),
                subject: b.clone(),
                on_false: c.clone(),
                on_true: a.clone(),
            }),
            e(Node::IntLit(u64::MAX)),
            nat(u64::MAX),
            e(Node::NatEliminate {
                kind: Elimination::Induction,
                motive_sort: 0,
                motive: a.clone(),
                subject: b.clone(),
                zero: c.clone(),
                succ: a.clone(),
            }),
            e(Node::NatEliminate {
                kind: Elimination::Case,
                motive_sort: 1,
                motive: a.clone(),
                subject: b.clone(),
                zero: c.clone(),
                succ: a.clone(),
            }),
            e(Node::Eq(a.clone(), b.clone(), c.clone())),
            e(Node::Refl(a.clone(), b.clone())),
            e(Node::Transport(
                a.clone(),
                b.clone(),
                c.clone(),
                a.clone(),
                b.clone(),
                c.clone(),
            )),
            e(Node::Eliminate {
                family: id(2),
                kind: Elimination::Induction,
                motive_sort: 0,
                motive: a.clone(),
                subject: b.clone(),
                branches: vec![c.clone(), a.clone()],
            }),
            e(Node::Eliminate {
                family: id(2),
                kind: Elimination::Case,
                motive_sort: 1,
                motive: a.clone(),
                subject: b.clone(),
                branches: vec![],
            }),
        ];
        for expr in items
            .into_iter()
            .chain((0..18).map(|i| e(Node::Prim(primitive(i).unwrap(), vec![a.clone()]))))
        {
            let mut encoder = Encoder::default();
            let root = encoder.expr(&expr).unwrap();
            let bytes = bounded_json(&encoder.nodes).unwrap();
            let decoded = decode_nodes(serde_json::from_slice(&bytes).unwrap()).unwrap();
            let mut encoder = Encoder::default();
            encoder.expr(&decoded[root as usize]).unwrap();
            assert_eq!(bounded_json(&encoder.nodes).unwrap(), bytes);
        }
    }

    #[test]
    fn nat_elimination_stable_tag_and_reference_bounds() {
        for (kind, code) in [(Elimination::Case, 0), (Elimination::Induction, 1)] {
            let mut encoder = Encoder::default();
            let root = encoder
                .expr(&e(Node::NatEliminate {
                    kind,
                    motive_sort: 2,
                    motive: nat(4),
                    subject: nat(5),
                    zero: nat(6),
                    succ: nat(7),
                }))
                .unwrap();
            assert_eq!(root, 4);
            let expected = format!(
                r#"[{{"NatLit":4}},{{"NatLit":5}},{{"NatLit":6}},{{"NatLit":7}},{{"NatEliminate":{{"kind":{code},"motive_sort":2,"motive":0,"subject":1,"zero":2,"succ":3}}}}]"#
            );
            assert_eq!(bounded_json(&encoder.nodes).unwrap(), expected.as_bytes());
            let decoded = decode_nodes(serde_json::from_str(&expected).unwrap()).unwrap();
            let Node::NatEliminate {
                kind: actual_kind,
                motive_sort,
                motive,
                subject,
                zero,
                succ,
            } = decoded[root as usize].node()
            else {
                panic!("expected Nat eliminator");
            };
            assert_eq!(*actual_kind, kind);
            assert_eq!(*motive_sort, 2);
            for (expr, literal) in [(motive, 4), (subject, 5), (zero, 6), (succ, 7)] {
                assert!(matches!(expr.node(), Node::NatLit(n) if *n == literal));
            }

            for (field, index) in [("motive", 0), ("subject", 1), ("zero", 2), ("succ", 3)] {
                for bad in [4, 5, u32::MAX] {
                    let malformed = expected.replace(
                        &format!("\"{field}\":{index}"),
                        &format!("\"{field}\":{bad}"),
                    );
                    assert!(matches!(
                        decode_nodes(serde_json::from_str(&malformed).unwrap()),
                        Err(DependentReplayError::InvalidExpressionReference(i)) if i == bad
                    ));
                }
            }
            let malformed = expected.replace(&format!("\"kind\":{code}"), "\"kind\":2");
            assert!(matches!(
                decode_nodes(serde_json::from_str(&malformed).unwrap()),
                Err(DependentReplayError::InvalidElimination(2))
            ));
        }
    }

    #[test]
    fn nat_elimination_counts_every_child_toward_limits() {
        let mut deep = vec![WireNode::Nat];
        for i in 0..dependent::MAX_DEPTH as u32 {
            deep.push(WireNode::NatEliminate {
                kind: 0,
                motive_sort: 1,
                motive: 0,
                subject: 0,
                zero: 0,
                succ: i,
            });
        }
        assert!(matches!(
            decode_nodes(deep),
            Err(DependentReplayError::Evidence(CheckError::DepthLimit))
        ));

        let mut shared = vec![WireNode::Nat];
        for i in 0..8 {
            shared.push(WireNode::NatEliminate {
                kind: 1,
                motive_sort: 1,
                motive: i,
                subject: i,
                zero: i,
                succ: i,
            });
        }
        // Eight repeated four-child expansions fit the expression limit
        // (87,381 nodes), but two occurrences exceed the replay limit.
        let nodes = decode_nodes(shared).unwrap();
        let root = nodes.last().unwrap().clone();
        assert!(matches!(
            Encoder::default().expr(&e(Node::App(root.clone(), root))),
            Err(DependentReplayError::LimitExceeded { .. })
        ));
    }

    #[test]
    fn malformed_wire_and_limits() {
        let a = fixture();
        let bytes = a.encode().unwrap();
        let json = std::str::from_utf8(&bytes).unwrap();
        for bad in [
            format!(" {json}"),
            format!("{json}\n"),
            format!("{json}{{}}"),
            json.replace("\"artifact_version\":2", "\"artifact_version\":1"),
            json.replace("\"evidence_version\":2", "\"evidence_version\":1"),
            json.replace("\"verifier_version\":2", "\"verifier_version\":1"),
            json.replace(
                "\"artifact_version\":2",
                "\"artifact_version\":2,\"artifact_version\":2",
            ),
            json.replace("\"source_model_digest\":null,", ""),
            json.replace(
                "\"source_model_digest\":null",
                "\"source_model_digest\":[0]",
            ),
            json.replace(
                "\"source_model_digest\":null",
                "\"source_model_digest\":null,\"source_model_digest\":null",
            ),
            json.replace("\"Nat\"", "\"BadTag\""),
            json.replace("\"ordinal\":0", "\"ordinal\":0,\"extra\":1"),
            json.replace("\"example\"", "\"\\u0065xample\""),
            json.replace(&a.obligation_digest, &"b".repeat(64)),
        ] {
            assert_ne!(bad, json);
            assert!(DependentArtifact::decode(bad.as_bytes()).is_err());
        }
        let mut wire: WireArtifact = serde_json::from_slice(&bytes).unwrap();
        wire.nodes.push(WireNode::Nat); // unused
        assert!(DependentArtifact::decode(&bounded_json(&wire).unwrap()).is_err());
        wire.nodes[0] = WireNode::App(0, 0); // self reference
        assert!(DependentArtifact::decode(&bounded_json(&wire).unwrap()).is_err());
        wire.nodes[0] = WireNode::App(1, 1); // forward reference
        assert!(DependentArtifact::decode(&bounded_json(&wire).unwrap()).is_err());
        assert!(decode_nodes(vec![WireNode::Prim(99, vec![])]).is_err());
        let mut dag = vec![WireNode::Nat];
        for i in 0..20 {
            dag.push(WireNode::App(i, i));
        }
        assert!(decode_nodes(dag).is_err()); // unfolded size, not physical count
        let mut deep = vec![WireNode::Nat];
        for i in 0..dependent::MAX_DEPTH as u32 {
            deep.push(WireNode::App(i, 0));
        }
        assert!(decode_nodes(deep).is_err());
        assert!(DependentArtifact::decode(&vec![0; MAX_ARTIFACT_BYTES + 1]).is_err());
        assert!(DependentArtifact::decode(
            format!(
                "{}0{}",
                "[".repeat(MAX_JSON_DEPTH + 1),
                "]".repeat(MAX_JSON_DEPTH + 1)
            )
            .as_bytes()
        )
        .is_err());
        let mut shared = e(Node::Nat);
        for _ in 0..16 {
            shared = e(Node::App(shared.clone(), shared));
        }
        assert!(Encoder::default().expr(&shared).is_err()); // replay occurrence cap
    }
}
