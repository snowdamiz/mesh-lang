//! Versioned positive replay of scalar obligations, without file I/O or search.
//!
//! Detached replay establishes equivalence for the *stated model*. The
//! requirement's inventory digest is an opaque identity from the frontend;
//! neither that digest nor the signature authenticates a checked project.
//! Project-bound replay additionally compares the exact regenerated requirement,
//! model and definition binding trace. The certificate checker is separate from
//! search, but replay uses the same checker as native verification, not an
//! independent verdict.
//!
//! Wire profile v2: UTF-8 compact serde_json serialization of the structs
//! below, in declaration order, with no whitespace outside strings, no
//! trailing newline, and standard serde_json string escaping. The typed
//! model's machine integers use exact signed decimal i64 literals, never
//! floating point. Identifiers are preserved without Unicode normalization.
//! There are no maps or implicit defaults; absent binding metadata and Unit
//! references are explicit JSON nulls. Decoding requires
//! byte-for-byte canonical reserialization, including nested fields. A change
//! to this profile requires an artifact version change.

use crate::scalar::{self, Model, ModelError};
use crate::scalar_certificate::{self, Certificate, CertificateError};
use crate::scalar_circuit::CircuitMode;
use serde::{de, Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::marker::PhantomData;

pub const FORMAT: &str = "mesh-native-replay";
pub const ARTIFACT_VERSION: u32 = 2;
pub const MODEL_VERSION: u32 = scalar::MODEL_VERSION;
pub const SEMANTICS_VERSION: u32 = 1;
/// Covers both the circuit construction and certificate representation.
/// Version 2 adds bounded modular polynomial sharing; earlier preview
/// certificates must be regenerated because gate positions can differ.
pub const EVIDENCE_VERSION: u32 = 2;
/// Version of the scalar evidence checking rules, not the compiler release.
pub const VERIFIER_VERSION: u32 = 2;
pub const EVIDENCE_KIND: &str = "scalar-bdd-equivalence";
/// Version 3 uses the common-terminal-pair conditional disagreement circuit.
/// Version 2 remains an exact legacy circuit and certificate format.
pub const FACTORED_EVIDENCE_VERSION: u32 = 3;
pub const FACTORED_VERIFIER_VERSION: u32 = 3;
pub const FACTORED_EVIDENCE_KIND: &str = "scalar-bdd-factored-equivalence";
pub const HASH_ALGORITHM: &str = "sha256";
pub const MAX_ARTIFACT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_REQUIREMENT_FIELD_BYTES: usize = 256 * 1024;

pub const MAX_BINDING_FRAMES: usize = 20_002;
pub const MAX_BINDING_FIELD_BYTES: usize = MAX_REQUIREMENT_FIELD_BYTES;
pub const MAX_BINDING_PARAMETERS: usize = scalar::MAX_INPUTS;
pub const MAX_BINDING_NAME_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_BINDING_PARAMETER_SLOTS: usize = 1_000_000;

const OBLIGATION_DOMAIN: &[u8] = b"mesh-scalar-obligation-v2\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub package: String,
    pub module: String,
    pub function: String,
    pub arity: usize,
    pub signature: String,
    pub access: String,
    pub requirement_digest: String,
}

/// MIR sorts, including Unit which has no scalar model node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BindingSort {
    Int,
    Bool,
    Unit,
}

impl From<scalar::Sort> for BindingSort {
    fn from(sort: scalar::Sort) -> Self {
        match sort {
            scalar::Sort::Int => Self::Int,
            scalar::Sort::Bool => Self::Bool,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BindingRole {
    Actual,
    Helper,
    Expected,
}

/// One invocation, in extraction preorder. The symbol is the exact resolved
/// MIR binding; the source name records its owner/name without a source path.
/// The interval includes nodes emitted by nested calls, but not arguments
/// evaluated before this invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingFrame {
    pub role: BindingRole,
    pub parent: Option<u32>,
    pub symbol: String,
    pub source_name: String,
    #[serde(deserialize_with = "deserialize_binding_parameters")]
    pub parameters: Vec<BindingSort>,
    pub result: BindingSort,
    #[serde(deserialize_with = "deserialize_binding_arguments")]
    pub arguments: Vec<Option<scalar::NodeId>>,
    pub result_node: Option<scalar::NodeId>,
    pub start: u32,
    pub end: u32,
}

/// Untrusted metadata. Detached checking validates its structure, not the
/// resolution of these names in any particular project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingTrace {
    #[serde(deserialize_with = "deserialize_binding_frames")]
    pub frames: Vec<BindingFrame>,
}

fn deserialize_binding_vec<'de, D, T, const LIMIT: usize>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Bounded<T, const LIMIT: usize>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const LIMIT: usize> de::Visitor<'de> for Bounded<T, LIMIT> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a sequence of at most {LIMIT} elements")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > LIMIT {
                return Err(de::Error::custom("binding sequence limit exceeded"));
            }
            let mut values = Vec::with_capacity(hint);
            while let Some(value) = seq.next_element()? {
                if values.len() == LIMIT {
                    return Err(de::Error::custom("binding sequence limit exceeded"));
                }
                values.push(value);
            }
            Ok(values)
        }
    }
    d.deserialize_seq(Bounded::<T, LIMIT>(PhantomData))
}

fn deserialize_binding_parameters<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<BindingSort>, D::Error> {
    deserialize_binding_vec::<D, BindingSort, MAX_BINDING_PARAMETERS>(d)
}

fn deserialize_binding_arguments<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<Option<scalar::NodeId>>, D::Error> {
    deserialize_binding_vec::<D, Option<scalar::NodeId>, MAX_BINDING_PARAMETERS>(d)
}

fn deserialize_binding_frames<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<BindingFrame>, D::Error> {
    deserialize_binding_vec::<D, BindingFrame, MAX_BINDING_FRAMES>(d)
}

/// An untrusted, self-contained positive evidence object. Its public payload
/// can be inspected or mutated; always use the checked APIs before relying
/// on it. A raw Serde deserialization does not confer validity or canonicality.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    format: String,
    artifact_version: u32,
    model_version: u32,
    semantics_version: u32,
    evidence_version: u32,
    verifier_version: u32,
    evidence_kind: String,
    hash_algorithm: String,
    pub requirement: Requirement,
    pub model: Model,
    pub bindings: Option<BindingTrace>,
    pub obligation_digest: String,
    pub certificate: Certificate,
}

#[derive(Debug)]
pub enum ReplayError {
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    Json(serde_json::Error),
    NonCanonical,
    UnsupportedHeader(&'static str),
    InvalidRequirement(&'static str),
    InvalidBinding(&'static str),
    Model(ModelError),
    ObligationDigestMismatch,
    ProjectRequirementMismatch,
    ProjectModelMismatch,
    ProjectBindingMismatch,
    Certificate(CertificateError),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded { resource, limit } => {
                write!(f, "replay {resource} limit exceeded ({limit})")
            }
            Self::Json(error) => write!(f, "invalid replay JSON: {error}"),
            Self::NonCanonical => write!(f, "replay JSON is not canonical"),
            Self::UnsupportedHeader(field) => write!(f, "unsupported replay {field}"),
            Self::InvalidRequirement(field) => write!(f, "invalid replay requirement {field}"),
            Self::InvalidBinding(reason) => write!(f, "invalid replay binding trace: {reason}"),
            Self::Model(error) => write!(f, "invalid replay scalar model: {error}"),
            Self::ObligationDigestMismatch => write!(f, "replay obligation digest mismatch"),
            Self::ProjectRequirementMismatch => {
                write!(f, "replay requirement does not match the checked project")
            }
            Self::ProjectModelMismatch => {
                write!(f, "replay model does not match the checked project")
            }
            Self::ProjectBindingMismatch => {
                write!(
                    f,
                    "replay definition bindings do not match the checked project"
                )
            }
            Self::Certificate(error) => write!(f, "invalid replay scalar certificate: {error}"),
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Model(error) => Some(error),
            Self::Certificate(error) => Some(error),
            _ => None,
        }
    }
}

fn limit(resource: &'static str, length: usize, limit: usize) -> Result<(), ReplayError> {
    if length > limit {
        return Err(ReplayError::LimitExceeded { resource, limit });
    }
    Ok(())
}

impl Requirement {
    fn validate(&self, model: &Model) -> Result<(), ReplayError> {
        for (field, value) in [
            ("package", &self.package),
            ("module", &self.module),
            ("function", &self.function),
            ("signature", &self.signature),
            ("access", &self.access),
            ("requirement_digest", &self.requirement_digest),
        ] {
            limit(field, value.len(), MAX_REQUIREMENT_FIELD_BYTES)?;
            if value.is_empty() {
                return Err(ReplayError::InvalidRequirement(field));
            }
        }
        if self.arity != model.inputs.len() || self.arity > scalar::MAX_INPUTS {
            return Err(ReplayError::InvalidRequirement("arity"));
        }
        // This format is for scalar result laws, not named theorems.
        if !matches!(self.access.as_str(), "public" | "private") {
            return Err(ReplayError::InvalidRequirement("access"));
        }
        if self.requirement_digest.len() != 64
            || !self
                .requirement_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ReplayError::InvalidRequirement("requirement_digest"));
        }
        Ok(())
    }
}

// MIR symbols and source owner names are not paths. In particular, source
// names can end in /<arity> for an overload.
fn valid_binding_name(name: &str) -> bool {
    if name.is_empty() || name.chars().any(|c| c.is_control() || c == '\\') {
        return false;
    }
    match name.split_once('/') {
        None => true,
        Some((base, arity)) => {
            !base.is_empty()
                && !base.ends_with(':')
                && !arity.is_empty()
                && arity.bytes().all(|c| c.is_ascii_digit())
        }
    }
}

// Validate frames in preorder, consuming each emitted node once. Open
// ancestors remain on the stack even if their range equals a child's range
// or is empty; ranges alone cannot establish parenthood.
struct OpenFrame<'a> {
    index: u32,
    frame: &'a BindingFrame,
    cursor: u32,
    arguments: HashSet<scalar::NodeId>,
}

impl OpenFrame<'_> {
    fn allows(&self, id: scalar::NodeId) -> bool {
        id >= self.frame.start || self.arguments.contains(&id)
    }

    fn consume(&mut self, end: u32, model: &Model) -> Result<(), ReplayError> {
        if end < self.cursor || end > self.frame.end {
            return Err(ReplayError::InvalidBinding(
                "overlapping or nonnested ranges",
            ));
        }
        for node in &model.nodes[self.cursor as usize..end as usize] {
            let valid = match *node {
                scalar::Node::Input { .. } => false,
                scalar::Node::Int(_) | scalar::Node::Bool(_) => true,
                scalar::Node::Unary { arg, .. } => self.allows(arg),
                scalar::Node::Binary { lhs, rhs, .. } | scalar::Node::Division { lhs, rhs, .. } => {
                    self.allows(lhs) && self.allows(rhs)
                }
                scalar::Node::Select { condition, yes, no } => {
                    self.allows(condition) && self.allows(yes) && self.allows(no)
                }
            };
            if !valid {
                return Err(ReplayError::InvalidBinding(
                    "body refers outside call arguments",
                ));
            }
        }
        self.cursor = end;
        Ok(())
    }
}

impl BindingTrace {
    /// Validate a trace against the scalar model without assuming its names
    /// were honestly extracted. Only project regeneration supplies that fact.
    pub fn validate(&self, model: &Model) -> Result<(), ReplayError> {
        let checked = model.validate().map_err(ReplayError::Model)?;
        limit("binding frames", self.frames.len(), MAX_BINDING_FRAMES)?;
        if self.frames.len() < 2 {
            return Err(ReplayError::InvalidBinding(
                "missing actual or expected root",
            ));
        }
        let actual = &self.frames[0];
        let expected = self.frames.last().unwrap();
        let input_count = model.inputs.len() as u32;
        let node_count = model.nodes.len() as u32;
        if actual.start != input_count
            || actual.end != expected.start
            || expected.end != node_count
            || model.nodes.len() < model.inputs.len()
        {
            return Err(ReplayError::InvalidBinding(
                "roots do not partition model nodes",
            ));
        }
        for (index, node) in model.nodes[..model.inputs.len()].iter().enumerate() {
            if *node
                != (scalar::Node::Input {
                    index: index as u32,
                })
            {
                return Err(ReplayError::InvalidBinding(
                    "input nodes are not in parameter order",
                ));
            }
        }
        let mut stack: Vec<OpenFrame<'_>> = Vec::new();
        let mut name_bytes = 0usize;
        let mut parameter_slots = 0usize;
        for (index, frame) in self.frames.iter().enumerate() {
            let role = if index == 0 {
                BindingRole::Actual
            } else if index == self.frames.len() - 1 {
                BindingRole::Expected
            } else {
                BindingRole::Helper
            };
            if frame.role != role
                || (role == BindingRole::Helper) != frame.parent.is_some()
                || frame.parent.is_some_and(|parent| parent as usize >= index)
            {
                return Err(ReplayError::InvalidBinding("invalid role or parent"));
            }
            if frame.start > frame.end || frame.end > node_count {
                return Err(ReplayError::InvalidBinding("invalid node range"));
            }
            for name in [&frame.symbol, &frame.source_name] {
                limit("binding name bytes", name.len(), MAX_BINDING_FIELD_BYTES)?;
                name_bytes += name.len();
                limit(
                    "binding total name bytes",
                    name_bytes,
                    MAX_BINDING_NAME_BYTES,
                )?;
                if !valid_binding_name(name) {
                    return Err(ReplayError::InvalidBinding("invalid symbol or source name"));
                }
            }
            limit(
                "binding parameters",
                frame.parameters.len(),
                MAX_BINDING_PARAMETERS,
            )?;
            limit(
                "binding arguments",
                frame.arguments.len(),
                MAX_BINDING_PARAMETERS,
            )?;
            if frame.parameters.len() != frame.arguments.len() {
                return Err(ReplayError::InvalidBinding("argument count mismatch"));
            }
            parameter_slots += frame.parameters.len();
            limit(
                "binding parameter slots",
                parameter_slots,
                MAX_BINDING_PARAMETER_SLOTS,
            )?;
            let typed = |sort: BindingSort, node: Option<scalar::NodeId>| match node {
                None => sort == BindingSort::Unit,
                Some(id) => checked.sort(id).map(BindingSort::from) == Some(sort),
            };
            for (&sort, &argument) in frame.parameters.iter().zip(&frame.arguments) {
                if !typed(sort, argument) || argument.is_some_and(|id| id >= frame.start) {
                    return Err(ReplayError::InvalidBinding("invalid argument node or sort"));
                }
            }
            let arguments: HashSet<_> = frame.arguments.iter().copied().flatten().collect();
            if !typed(frame.result, frame.result_node)
                || frame.result_node.is_some_and(|id| {
                    id >= frame.end || (id < frame.start && !arguments.contains(&id))
                })
            {
                return Err(ReplayError::InvalidBinding("invalid result node or sort"));
            }

            while stack.last().map(|open| open.index) != frame.parent {
                let mut finished = stack.pop().ok_or(ReplayError::InvalidBinding(
                    "parent is not an open ancestor",
                ))?;
                finished.consume(finished.frame.end, model)?;
                if let Some(parent) = stack.last_mut() {
                    parent.cursor = finished.frame.end;
                }
            }
            if let Some(parent) = stack.last_mut() {
                parent.consume(frame.start, model)?;
                if frame.end > parent.frame.end || arguments.iter().any(|&id| !parent.allows(id)) {
                    return Err(ReplayError::InvalidBinding(
                        "helper escapes parent range or arguments",
                    ));
                }
            } else {
                let root = if role == BindingRole::Actual {
                    model.actual
                } else {
                    model.expected
                };
                if frame.parameters.len() != model.inputs.len()
                    || !frame.parameters.iter().copied().eq(model
                        .inputs
                        .iter()
                        .copied()
                        .map(BindingSort::from))
                    || !frame
                        .arguments
                        .iter()
                        .copied()
                        .eq((0..input_count).map(Some))
                    || frame.result_node != Some(root)
                    || frame.result != BindingSort::from(checked.result_sort())
                {
                    return Err(ReplayError::InvalidBinding(
                        "root does not bind model inputs and result",
                    ));
                }
            }
            stack.push(OpenFrame {
                index: index as u32,
                frame,
                cursor: frame.start,
                arguments,
            });
        }
        // The final frame is a standalone expected root.
        let mut expected = stack.pop().unwrap();
        expected.consume(expected.frame.end, model)?;
        Ok(())
    }
}

/// Structural identity of the exact obligation, not of its evidence.
/// SHA-256 over the domain (including NUL), little-endian u32 model and
/// semantics versions, then the requirement fields in declaration order:
/// each string is framed by its u32 UTF-8 byte length, and arity is a u32.
/// Finally append length-framed canonical model bytes and length-framed
/// canonical JSON of the optional binding trace (null if detached).
/// All lengths/arity fit in u32 by the requirement and scalar model limits.
/// Evidence/verifier versions are separate from obligation identity.
pub(crate) fn obligation_digest(
    requirement: &Requirement,
    model: &Model,
    bindings: Option<&BindingTrace>,
) -> Result<String, ReplayError> {
    requirement.validate(model)?;
    let model_bytes = model.canonical_bytes().map_err(ReplayError::Model)?;
    if let Some(trace) = bindings {
        trace.validate(model)?;
    }
    let binding_bytes = serde_json::to_vec(&bindings).map_err(ReplayError::Json)?;
    let mut hash = Sha256::new();
    hash.update(OBLIGATION_DOMAIN);
    hash.update(MODEL_VERSION.to_le_bytes());
    hash.update(SEMANTICS_VERSION.to_le_bytes());
    let framed = |hash: &mut Sha256, bytes: &[u8]| {
        hash.update((bytes.len() as u32).to_le_bytes());
        hash.update(bytes);
    };
    framed(&mut hash, requirement.package.as_bytes());
    framed(&mut hash, requirement.module.as_bytes());
    framed(&mut hash, requirement.function.as_bytes());
    hash.update((requirement.arity as u32).to_le_bytes());
    framed(&mut hash, requirement.signature.as_bytes());
    framed(&mut hash, requirement.access.as_bytes());
    framed(&mut hash, requirement.requirement_digest.as_bytes());
    framed(&mut hash, &model_bytes);
    framed(&mut hash, &binding_bytes);
    Ok(format!("{:x}", hash.finalize()))
}

impl Artifact {
    /// Construct a detached model artifact only after checking its evidence.
    pub fn new(
        requirement: Requirement,
        model: Model,
        certificate: Certificate,
    ) -> Result<Self, ReplayError> {
        Self::new_with_mode(requirement, model, certificate, CircuitMode::Legacy)
    }

    /// Detached evidence checks the stated model, not a project's source.
    pub fn new_with_mode(
        requirement: Requirement,
        model: Model,
        certificate: Certificate,
        mode: CircuitMode,
    ) -> Result<Self, ReplayError> {
        Self::new_with_bindings(requirement, model, certificate, None, mode)
    }

    /// Construct an artifact with a validated definition binding trace.
    pub fn new_bound(
        requirement: Requirement,
        model: Model,
        certificate: Certificate,
        bindings: BindingTrace,
    ) -> Result<Self, ReplayError> {
        Self::new_bound_with_mode(
            requirement,
            model,
            certificate,
            bindings,
            CircuitMode::Legacy,
        )
    }

    pub fn new_bound_with_mode(
        requirement: Requirement,
        model: Model,
        certificate: Certificate,
        bindings: BindingTrace,
        mode: CircuitMode,
    ) -> Result<Self, ReplayError> {
        Self::new_with_bindings(requirement, model, certificate, Some(bindings), mode)
    }

    fn new_with_bindings(
        requirement: Requirement,
        model: Model,
        certificate: Certificate,
        bindings: Option<BindingTrace>,
        mode: CircuitMode,
    ) -> Result<Self, ReplayError> {
        let obligation_digest = obligation_digest(&requirement, &model, bindings.as_ref())?;
        scalar_certificate::check_mode(&model, &certificate, mode)
            .map_err(ReplayError::Certificate)?;
        let (evidence_version, verifier_version, evidence_kind) = match mode {
            CircuitMode::Legacy => (EVIDENCE_VERSION, VERIFIER_VERSION, EVIDENCE_KIND),
            CircuitMode::Factored => (
                FACTORED_EVIDENCE_VERSION,
                FACTORED_VERIFIER_VERSION,
                FACTORED_EVIDENCE_KIND,
            ),
        };
        Ok(Self {
            format: FORMAT.into(),
            artifact_version: ARTIFACT_VERSION,
            model_version: MODEL_VERSION,
            semantics_version: SEMANTICS_VERSION,
            evidence_version,
            verifier_version,
            evidence_kind: evidence_kind.into(),
            hash_algorithm: HASH_ALGORITHM.into(),
            requirement,
            model,
            bindings,
            obligation_digest,
            certificate,
        })
    }

    /// Decode bounded canonical bytes and check identity and positive evidence.
    /// The binding, scalar model and certificate deserializers also limit vector sizes
    /// during parsing; serde_json retains its default recursion limit.
    pub fn decode(bytes: &[u8]) -> Result<Self, ReplayError> {
        limit("artifact bytes", bytes.len(), MAX_ARTIFACT_BYTES)?;
        let artifact: Self = serde_json::from_slice(bytes).map_err(ReplayError::Json)?;
        artifact.check_identity()?;
        if artifact.canonical_json()? != bytes {
            return Err(ReplayError::NonCanonical);
        }
        artifact.check_evidence()?;
        Ok(artifact)
    }

    /// Encode only an artifact that still passes all checks. The payload
    /// bounds and the fixed flat structs bound serialization allocations.
    pub fn encode(&self) -> Result<Vec<u8>, ReplayError> {
        self.check()?;
        self.canonical_json()
    }

    /// Replay the stated model, without needing the compiler or search.
    pub fn check(&self) -> Result<(), ReplayError> {
        self.check_identity()?;
        self.check_evidence()
    }

    /// Semantic-only comparison of the regenerated requirement and model.
    /// This does not establish definition identity; use check_project_bound
    /// for replay against a checked project.
    pub fn check_project(
        &self,
        requirement: &Requirement,
        model: &Model,
    ) -> Result<(), ReplayError> {
        if &self.requirement != requirement {
            return Err(ReplayError::ProjectRequirementMismatch);
        }
        if &self.model != model {
            return Err(ReplayError::ProjectModelMismatch);
        }
        self.check()
    }

    /// Require exact structural identity of the regenerated requirement,
    /// model and validated, nonempty binding trace before checking evidence.
    pub fn check_project_bound(
        &self,
        requirement: &Requirement,
        model: &Model,
        bindings: &BindingTrace,
    ) -> Result<(), ReplayError> {
        if &self.requirement != requirement {
            return Err(ReplayError::ProjectRequirementMismatch);
        }
        if &self.model != model {
            return Err(ReplayError::ProjectModelMismatch);
        }
        if self.bindings.as_ref() != Some(bindings) {
            return Err(ReplayError::ProjectBindingMismatch);
        }
        // The equal artifact trace is validated as part of check_identity.
        self.check()
    }

    fn check_identity(&self) -> Result<(), ReplayError> {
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
            ("hash_algorithm", self.hash_algorithm == HASH_ALGORITHM),
        ] {
            if !valid {
                return Err(ReplayError::UnsupportedHeader(field));
            }
        }
        self.evidence_mode()?;
        if self.obligation_digest
            != obligation_digest(&self.requirement, &self.model, self.bindings.as_ref())?
        {
            return Err(ReplayError::ObligationDigestMismatch);
        }
        Ok(())
    }

    /// An exact supported header tuple selects the circuit to reconstruct.
    /// An artifact cannot request a different circuit by mixing versions.
    pub fn evidence_mode(&self) -> Result<CircuitMode, ReplayError> {
        let (mode, verifier, kind) = match self.evidence_version {
            EVIDENCE_VERSION => (CircuitMode::Legacy, VERIFIER_VERSION, EVIDENCE_KIND),
            FACTORED_EVIDENCE_VERSION => (
                CircuitMode::Factored,
                FACTORED_VERIFIER_VERSION,
                FACTORED_EVIDENCE_KIND,
            ),
            _ => return Err(ReplayError::UnsupportedHeader("evidence_version")),
        };
        if self.verifier_version != verifier {
            return Err(ReplayError::UnsupportedHeader("verifier_version"));
        }
        if self.evidence_kind != kind {
            return Err(ReplayError::UnsupportedHeader("evidence_kind"));
        }
        Ok(mode)
    }

    fn check_evidence(&self) -> Result<(), ReplayError> {
        scalar_certificate::check_mode(&self.model, &self.certificate, self.evidence_mode()?)
            .map_err(ReplayError::Certificate)
    }

    fn canonical_json(&self) -> Result<Vec<u8>, ReplayError> {
        let bytes = serde_json::to_vec(self).map_err(ReplayError::Json)?;
        limit("artifact bytes", bytes.len(), MAX_ARTIFACT_BYTES)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar::{BinaryOp, Node, Sort};
    use crate::scalar_certificate::{BddNode, FALSE, TRUE};

    fn fixture() -> Artifact {
        // f(x: Bool) = x, with disagreement folded to one false gate.
        // Use hand-written evidence rather than running the search engine.
        Artifact::new(
            Requirement {
                package: "example".into(),
                module: "Main".into(),
                function: "same".into(),
                arity: 1,
                signature: "fn(Bool) -> Bool".into(),
                access: "public".into(),
                requirement_digest: "a".repeat(64),
            },
            Model {
                inputs: vec![Sort::Bool],
                nodes: vec![Node::Input { index: 0 }],
                actual: 0,
                expected: 0,
            },
            Certificate {
                nodes: vec![],
                gate_roots: vec![FALSE],
            },
        )
        .unwrap()
    }

    const GOLDEN: &str = concat!(
        r#"{"format":"mesh-native-replay","artifact_version":2,"model_version":1,"semantics_version":1,"evidence_version":2,"verifier_version":2,"evidence_kind":"scalar-bdd-equivalence","hash_algorithm":"sha256","#,
        r#""requirement":{"package":"example","module":"Main","function":"same","arity":1,"signature":"fn(Bool) -> Bool","access":"public","requirement_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"#,
        r#""model":{"inputs":["Bool"],"nodes":[{"Input":{"index":0}}],"actual":0,"expected":0},"#,
        r#""bindings":null,"obligation_digest":"e751cc0e702de2fcab5dcfc82c19bf332f4c46603ca2fe772691f229e0203ccd","certificate":{"nodes":[],"gate_roots":[0]}}"#,
    );

    #[test]
    fn guarded_division_replay_requires_definedness_and_current_model() {
        use crate::scalar::{DivisionOp, Value};
        use crate::scalar_decision::{decide, Decision, DecisionError};
        let model = Model {
            inputs: vec![Sort::Int],
            nodes: vec![
                Node::Input { index: 0 },
                Node::Int(0),
                Node::Int(1),
                Node::Binary {
                    op: BinaryOp::Eq,
                    lhs: 0,
                    rhs: 1,
                },
                Node::Division {
                    op: DivisionOp::Quotient,
                    lhs: 0,
                    rhs: 0,
                },
                Node::Select {
                    condition: 3,
                    yes: 1,
                    no: 4,
                },
                Node::Select {
                    condition: 3,
                    yes: 1,
                    no: 2,
                },
            ],
            actual: 5,
            expected: 6,
        };
        let Decision::Equivalent(cert) = decide(&model).unwrap() else {
            panic!("guarded self-division should verify");
        };
        crate::scalar_independent::check(&model, &cert).unwrap();
        let mut requirement = fixture().requirement;
        requirement.signature = "fn(Int) -> Int".into();
        let artifact = Artifact::new(requirement.clone(), model.clone(), cert.clone()).unwrap();
        let decoded = Artifact::decode(&artifact.encode().unwrap()).unwrap();
        decoded.check_project(&requirement, &model).unwrap();

        let mut unguarded = model.clone();
        unguarded.actual = 4;
        unguarded.expected = 4;
        // Equal partial results (even literally the same node) do not prove
        // a law. A zero divisor is not a result or a falsified value pair.
        assert!(matches!(
            decide(&unguarded),
            Err(DecisionError::Evaluation(
                ModelError::UndefinedDivision { .. }
            ))
        ));
        assert!(unguarded.evaluate(&[Value::Int(0)]).is_err());
        assert!(scalar_certificate::check(&unguarded, &cert).is_err());
        assert!(crate::scalar_independent::check(&unguarded, &cert).is_err());
        assert!(Artifact::new(requirement.clone(), unguarded.clone(), cert.clone()).is_err());
        assert!(decoded.check_project(&requirement, &unguarded).is_err());

        let mut malformed = model.clone();
        malformed.nodes.push(Node::Division {
            op: DivisionOp::Remainder,
            lhs: 0,
            rhs: 7,
        });
        assert!(malformed.validate().is_err());
        assert!(decide(&malformed).is_err());
        assert!(Artifact::new(requirement, malformed, cert).is_err());
    }

    #[test]
    fn golden_scalar_replay() {
        let artifact = fixture();
        assert_eq!(
            artifact.obligation_digest,
            "e751cc0e702de2fcab5dcfc82c19bf332f4c46603ca2fe772691f229e0203ccd"
        );
        assert_eq!(artifact.encode().unwrap(), GOLDEN.as_bytes());
        let decoded = Artifact::decode(GOLDEN.as_bytes()).unwrap();
        assert_eq!(decoded, artifact);
        decoded
            .check_project(&artifact.requirement, &artifact.model)
            .unwrap();
    }

    fn binding_fixture() -> BindingTrace {
        let frame = |role, parent, symbol: &str, source_name: &str| BindingFrame {
            role,
            parent,
            symbol: symbol.into(),
            source_name: source_name.into(),
            parameters: vec![BindingSort::Bool],
            result: BindingSort::Bool,
            arguments: vec![Some(0)],
            result_node: Some(0),
            start: 1,
            end: 1,
        };
        let mut unit = frame(BindingRole::Helper, Some(1), "Main_unit", "Main.unit/1");
        unit.parameters = vec![BindingSort::Unit];
        unit.arguments = vec![None];
        unit.result = BindingSort::Unit;
        unit.result_node = None;
        BindingTrace {
            frames: vec![
                frame(BindingRole::Actual, None, "Main_same", "Main.same"),
                frame(BindingRole::Helper, Some(0), "Main_first", "Main.first"),
                unit,
                frame(BindingRole::Helper, Some(0), "Main_second", "Main.second"),
                frame(BindingRole::Expected, None, "expected_same", "same"),
            ],
        }
    }

    fn bound_fixture(trace: BindingTrace) -> Artifact {
        let fixture = fixture();
        Artifact::new_bound(
            fixture.requirement,
            fixture.model,
            fixture.certificate,
            trace,
        )
        .unwrap()
    }

    #[test]
    fn versioned_factored_bound_replay_preserves_identity_and_rejects_forged_modes() {
        use crate::scalar::UnaryOp;
        use crate::scalar_decision::{decide, decide_result, Decision};
        // Distinct source-node ranges for actual and expected; both leaves
        // are shared input words, but their condition trees differ.
        let model = Model {
            inputs: vec![Sort::Bool, Sort::Bool, Sort::Int, Sort::Int],
            nodes: vec![
                Node::Input { index: 0 },
                Node::Input { index: 1 },
                Node::Input { index: 2 },
                Node::Input { index: 3 },
                Node::Select {
                    condition: 1,
                    yes: 3,
                    no: 2,
                },
                Node::Select {
                    condition: 0,
                    yes: 2,
                    no: 4,
                },
                Node::Unary {
                    op: UnaryOp::Not,
                    arg: 0,
                },
                Node::Binary {
                    op: BinaryOp::And,
                    lhs: 6,
                    rhs: 1,
                },
                Node::Select {
                    condition: 7,
                    yes: 3,
                    no: 2,
                },
            ],
            actual: 5,
            expected: 8,
        };
        let frame = |role, start, end, result_node, symbol: &str| BindingFrame {
            role,
            parent: None,
            symbol: symbol.into(),
            source_name: symbol.into(),
            parameters: vec![
                BindingSort::Bool,
                BindingSort::Bool,
                BindingSort::Int,
                BindingSort::Int,
            ],
            result: BindingSort::Int,
            arguments: (0..4).map(Some).collect(),
            result_node: Some(result_node),
            start,
            end,
        };
        let trace = BindingTrace {
            frames: vec![
                frame(BindingRole::Actual, 4, 6, 5, "Main_choice"),
                frame(BindingRole::Expected, 6, 9, 8, "expected_choice"),
            ],
        };
        let requirement = Requirement {
            arity: 4,
            signature: "(Bool, Bool, Int, Int) -> Int".into(),
            ..fixture().requirement
        };
        let Decision::Equivalent(legacy) = decide(&model).unwrap() else {
            panic!("legacy equivalence")
        };
        let (mode, Decision::Equivalent(factored)) = decide_result(&model).unwrap() else {
            panic!("factored equivalence")
        };
        assert_eq!(mode, CircuitMode::Factored);
        assert_ne!(legacy, factored);
        let old =
            Artifact::new_bound(requirement.clone(), model.clone(), legacy, trace.clone()).unwrap();
        let new = Artifact::new_bound_with_mode(
            requirement.clone(),
            model.clone(),
            factored,
            trace.clone(),
            mode,
        )
        .unwrap();
        assert_eq!(new.obligation_digest, old.obligation_digest);
        for artifact in [&old, &new] {
            let decoded = Artifact::decode(&artifact.encode().unwrap()).unwrap();
            decoded
                .check_project_bound(&requirement, &model, &trace)
                .unwrap();
            crate::scalar_independent::check_mode(
                &decoded.model,
                &decoded.certificate,
                decoded.evidence_mode().unwrap(),
            )
            .unwrap();
        }
        assert_eq!(old.evidence_mode().unwrap(), CircuitMode::Legacy);
        assert_eq!(new.evidence_mode().unwrap(), CircuitMode::Factored);
        let mut forged = new.clone();
        forged.evidence_version = EVIDENCE_VERSION;
        assert!(matches!(
            forged.check(),
            Err(ReplayError::UnsupportedHeader(_))
        ));
        forged.verifier_version = VERIFIER_VERSION;
        forged.evidence_kind = EVIDENCE_KIND.into();
        assert!(forged.check().is_err());
        assert!(crate::scalar_independent::check_mode(
            &forged.model,
            &forged.certificate,
            CircuitMode::Legacy
        )
        .is_err());
        let mut forged = new.clone();
        *forged.certificate.gate_roots.last_mut().unwrap() = TRUE;
        assert!(forged.check().is_err());
        assert!(
            crate::scalar_independent::check_mode(&forged.model, &forged.certificate, mode)
                .is_err()
        );

        let mut changed = model.clone();
        changed.nodes[8] = Node::Select {
            condition: 7,
            yes: 2,
            no: 3,
        };
        assert!(new
            .check_project_bound(&requirement, &changed, &trace)
            .is_err());
        let mut changed_requirement = requirement.clone();
        changed_requirement.requirement_digest = "b".repeat(64);
        assert!(new
            .check_project_bound(&changed_requirement, &model, &trace)
            .is_err());
        let mut changed_trace = trace.clone();
        changed_trace.frames[0].source_name = "Main_other".into();
        assert!(new
            .check_project_bound(&requirement, &model, &changed_trace)
            .is_err());
        let mut malformed = model.clone();
        malformed.nodes.push(Node::Select {
            condition: 0,
            yes: 2,
            no: 900,
        });
        assert!(scalar_certificate::check_mode(&malformed, &new.certificate, mode).is_err());
        assert!(crate::scalar_independent::check_mode(&malformed, &new.certificate, mode).is_err());
    }

    #[test]
    fn golden_bound_scalar_replay() {
        let mut trace = binding_fixture();
        drop(trace.frames.drain(1..4));
        let artifact = bound_fixture(trace);
        let digest = "29e8306a2f22ee812e4b01f3a04e3207148098179d5d9e972ef8fd63eea81f03";
        let trace_json = r#"{"frames":[{"role":"Actual","parent":null,"symbol":"Main_same","source_name":"Main.same","parameters":["Bool"],"result":"Bool","arguments":[0],"result_node":0,"start":1,"end":1},{"role":"Expected","parent":null,"symbol":"expected_same","source_name":"same","parameters":["Bool"],"result":"Bool","arguments":[0],"result_node":0,"start":1,"end":1}]}"#;
        assert_eq!(artifact.obligation_digest, digest);
        let golden = GOLDEN
            .replace("\"bindings\":null", &format!("\"bindings\":{trace_json}"))
            .replace(&fixture().obligation_digest, digest);
        assert_eq!(artifact.encode().unwrap(), golden.as_bytes());
        assert_eq!(Artifact::decode(golden.as_bytes()).unwrap(), artifact);
    }

    #[test]
    fn bound_scalar_replay_and_stale_call_identity() {
        let trace = binding_fixture();
        let artifact = bound_fixture(trace.clone());
        let bytes = artifact.encode().unwrap();
        assert_eq!(bytes, bound_fixture(trace.clone()).encode().unwrap());
        assert_eq!(Artifact::decode(&bytes).unwrap(), artifact);
        artifact
            .check_project_bound(&artifact.requirement, &artifact.model, &trace)
            .unwrap();

        let detached = fixture();
        assert!(detached.bindings.is_none());
        assert_ne!(detached.obligation_digest, artifact.obligation_digest);
        assert!(matches!(
            detached.check_project_bound(&artifact.requirement, &artifact.model, &trace),
            Err(ReplayError::ProjectBindingMismatch)
        ));

        let mut symbol = trace.clone();
        symbol.frames[1].symbol = "Main_other".into();
        let mut owner = trace.clone();
        owner.frames[1].source_name = "Other.first".into();
        let mut nesting = trace.clone();
        nesting.frames[2].parent = Some(0);
        let mut order = trace.clone();
        order.frames[1].symbol = trace.frames[3].symbol.clone();
        order.frames[1].source_name = trace.frames[3].source_name.clone();
        order.frames[3].symbol = trace.frames[1].symbol.clone();
        order.frames[3].source_name = trace.frames[1].source_name.clone();

        for changed in [symbol, owner, nesting, order] {
            let refreshed = bound_fixture(changed.clone());
            assert_eq!(artifact.model, refreshed.model);
            assert_ne!(artifact.obligation_digest, refreshed.obligation_digest);
            assert_ne!(bytes, refreshed.encode().unwrap());
            assert!(matches!(
                artifact.check_project_bound(&artifact.requirement, &artifact.model, &changed),
                Err(ReplayError::ProjectBindingMismatch)
            ));
            let mut forged = artifact.clone();
            forged.bindings = Some(changed);
            assert!(matches!(
                forged.check(),
                Err(ReplayError::ObligationDigestMismatch)
            ));
        }

        // Metadata cannot establish equivalence, even after rehashing.
        let mut forged = artifact.clone();
        forged.certificate.gate_roots[0] = TRUE;
        assert!(matches!(
            forged.check_project_bound(&artifact.requirement, &artifact.model, &trace),
            Err(ReplayError::Certificate(_))
        ));
    }

    #[test]
    fn reject_malformed_binding_frames() {
        let trace = binding_fixture();
        let model = fixture().model;
        type Mutate = fn(&mut BindingTrace);
        let mutations: &[Mutate] = &[
            |t| t.frames.clear(),
            |t| t.frames[0].parent = Some(0),
            |t| t.frames[1].role = BindingRole::Actual,
            |t| t.frames[1].parent = None,
            |t| t.frames[1].parent = Some(1),
            |t| t.frames[1].parent = Some(4),
            |t| t.frames[3].parent = Some(3),
            |t| t.frames[4].role = BindingRole::Helper,
            |t| t.frames[2].start = 0,
            |t| t.frames[2].end = 2,
            |t| t.frames[2].start = 2,
            |t| t.frames[1].arguments.clear(),
            |t| t.frames[1].arguments[0] = Some(1),
            |t| t.frames[1].arguments[0] = None,
            |t| t.frames[1].parameters[0] = BindingSort::Int,
            |t| t.frames[2].arguments[0] = Some(0),
            |t| t.frames[2].result_node = Some(0),
            |t| t.frames[1].result_node = Some(1),
            |t| t.frames[1].result = BindingSort::Unit,
            |t| t.frames[1].result = BindingSort::Int,
            |t| {
                t.frames[1].arguments.clear();
                t.frames[1].parameters.clear();
            },
            |t| t.frames[1].symbol.clear(),
            |t| t.frames[1].symbol = "/tmp/source".into(),
            |t| t.frames[1].source_name = "C:/123".into(),
            |t| t.frames[1].source_name = r"C:\temp\file".into(),
            |t| t.frames[0].parameters.clear(),
            |t| t.frames[4].start = 0,
        ];
        for mutate in mutations {
            let mut malformed = trace.clone();
            mutate(&mut malformed);
            assert!(
                malformed.validate(&model).is_err(),
                "accepted {malformed:?}"
            );
            let fixture = fixture();
            assert!(Artifact::new_bound(
                fixture.requirement,
                fixture.model,
                fixture.certificate,
                malformed.clone()
            )
            .is_err());
            let mut artifact = bound_fixture(trace.clone());
            artifact.bindings = Some(malformed.clone());
            assert!(artifact
                .check_project_bound(&artifact.requirement, &artifact.model, &malformed)
                .is_err());
            assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());
        }
        // An earlier frame is not necessarily still an open ancestor.
        let mut reopened = trace.clone();
        let mut next = reopened.frames[2].clone();
        next.parent = Some(1);
        reopened.frames.insert(4, next);
        assert!(reopened.validate(&model).is_err());
    }

    #[test]
    fn binding_ranges_and_closed_roots() {
        let mut model = fixture().model;
        model
            .nodes
            .extend([Node::Bool(true), Node::Bool(false), Node::Bool(true)]);
        model.actual = 1;
        model.expected = 3;
        let mut trace = binding_fixture();
        trace.frames[0].end = 3;
        trace.frames[0].result_node = Some(1);
        trace.frames[1].end = 2;
        trace.frames[1].result_node = Some(1);
        trace.frames[2].start = 2;
        trace.frames[2].end = 2;
        trace.frames[3].start = 2;
        trace.frames[3].end = 3;
        trace.frames[4].start = 3;
        trace.frames[4].end = 4;
        trace.frames[4].result_node = Some(3);
        trace.validate(&model).unwrap();

        let mut overlap = trace.clone();
        overlap.frames[3].start = 1;
        assert!(overlap.validate(&model).is_err());
        let mut escape = trace.clone();
        escape.frames[1].end = 4;
        assert!(escape.validate(&model).is_err());
        let mut gap = trace.clone();
        gap.frames[4].start = 2;
        assert!(gap.validate(&model).is_err());

        let mut wrong_root = trace.clone();
        wrong_root.frames[0].result_node = Some(2);
        assert!(wrong_root.validate(&model).is_err());
        let mut cross_root = model.clone();
        cross_root.nodes[3] = Node::Unary {
            op: scalar::UnaryOp::Not,
            arg: 2,
        };
        assert!(cross_root.validate().is_ok());
        assert!(trace.validate(&cross_root).is_err());
        let mut duplicate_input = model.clone();
        duplicate_input.nodes[3] = Node::Input { index: 0 };
        assert!(duplicate_input.validate().is_ok());
        assert!(trace.validate(&duplicate_input).is_err());

        let mut unclosed = trace.clone();
        unclosed.frames[1].parameters.clear();
        unclosed.frames[1].arguments.clear();
        let mut helper_model = model.clone();
        helper_model.nodes[1] = Node::Unary {
            op: scalar::UnaryOp::Not,
            arg: 0,
        };
        assert!(helper_model.validate().is_ok());
        assert!(unclosed.validate(&helper_model).is_err());
    }

    #[test]
    fn binding_wire_limits_and_required_fields() {
        let mut trace = binding_fixture();
        trace.frames[1].symbol = "x".repeat(MAX_BINDING_FIELD_BYTES + 1);
        assert!(matches!(
            trace.validate(&fixture().model),
            Err(ReplayError::LimitExceeded { .. })
        ));
        let mut trace = binding_fixture();
        trace.frames[1]
            .parameters
            .resize(MAX_BINDING_PARAMETERS + 1, BindingSort::Unit);
        assert!(trace.validate(&fixture().model).is_err());
        assert!(
            serde_json::from_slice::<BindingTrace>(&serde_json::to_vec(&trace).unwrap()).is_err()
        );
        let mut trace = binding_fixture();
        trace
            .frames
            .resize(MAX_BINDING_FRAMES + 1, trace.frames[1].clone());
        assert!(trace.validate(&fixture().model).is_err());
        assert!(
            serde_json::from_slice::<BindingTrace>(&serde_json::to_vec(&trace).unwrap()).is_err()
        );

        let bound = String::from_utf8(bound_fixture(binding_fixture()).encode().unwrap()).unwrap();
        for changed in [
            bound.replacen("\"parent\":null,", "", 1),
            bound.replacen("\"source_name\":", "\"extra\":0,\"source_name\":", 1),
            bound.replacen("\"result_node\":null,", "", 1),
            GOLDEN.replace("\"bindings\":null,", ""),
            GOLDEN
                .replace("\"artifact_version\":2", "\"artifact_version\":1")
                .replace("\"bindings\":null,", ""),
        ] {
            assert!(Artifact::decode(changed.as_bytes()).is_err());
        }
    }

    #[test]
    fn nontrivial_certificate_round_trip() {
        let mut requirement = fixture().requirement;
        requirement.arity = 3;
        requirement.signature = "fn(Bool, Bool, Bool) -> Bool".into();
        let and = |lhs, rhs| Node::Binary {
            op: BinaryOp::And,
            lhs,
            rhs,
        };
        // Associativity, with distinct circuit gates for the two sides.
        let model = Model {
            inputs: vec![Sort::Bool; 3],
            nodes: vec![
                Node::Input { index: 0 },
                Node::Input { index: 1 },
                Node::Input { index: 2 },
                and(1, 2),
                and(0, 3),
                and(0, 1),
                and(5, 2),
            ],
            actual: 4,
            expected: 6,
        };
        let node = |var, high| BddNode {
            var,
            low: FALSE,
            high,
        };
        let certificate = Certificate {
            nodes: vec![
                node(0, TRUE), // x
                node(1, TRUE), // y
                node(2, TRUE), // z
                node(1, 4),    // y && z
                node(0, 5),    // x && (y && z)
                node(0, 3),    // x && y
            ],
            gate_roots: vec![2, 3, 4, 5, 6, 7, 6, FALSE],
        };
        let artifact = Artifact::new(requirement, model, certificate).unwrap();
        let bytes = artifact.encode().unwrap();
        let mut decoded = Artifact::decode(&bytes).unwrap();
        assert_eq!(decoded, artifact);
        // A valid BDD reference and a false disagreement root are not enough:
        // every intermediate gate relation must also hold.
        decoded.certificate.gate_roots[4] = 7;
        assert!(matches!(decoded.check(), Err(ReplayError::Certificate(_))));
    }

    #[test]
    fn machine_integer_literals_are_lossless() {
        let mut requirement = fixture().requirement;
        requirement.arity = 0;
        requirement.signature = "fn() -> Int".into();
        let model = Model {
            inputs: vec![],
            nodes: vec![Node::Int(i64::MIN), Node::Int(i64::MAX)],
            actual: 0,
            expected: 0,
        };
        let artifact = Artifact::new(
            requirement,
            model,
            Certificate {
                nodes: vec![],
                gate_roots: vec![FALSE],
            },
        )
        .unwrap();
        let bytes = artifact.encode().unwrap();
        let json = std::str::from_utf8(&bytes).unwrap();
        assert!(json.contains(r#"{"Int":-9223372036854775808}"#));
        assert!(json.contains(r#"{"Int":9223372036854775807}"#));
        assert_eq!(Artifact::decode(&bytes).unwrap(), artifact);
    }

    #[test]
    fn all_requirement_fields_are_bound() {
        let artifact = fixture();
        let original = &artifact.requirement;
        for changed in [
            Requirement {
                package: "other".into(),
                ..original.clone()
            },
            Requirement {
                module: "Other".into(),
                ..original.clone()
            },
            Requirement {
                function: "other".into(),
                ..original.clone()
            },
            Requirement {
                signature: "other".into(),
                ..original.clone()
            },
            Requirement {
                access: "private".into(),
                ..original.clone()
            },
            Requirement {
                requirement_digest: "b".repeat(64),
                ..original.clone()
            },
        ] {
            assert_ne!(
                obligation_digest(&changed, &artifact.model, None).unwrap(),
                artifact.obligation_digest
            );
            assert!(matches!(
                artifact.check_project(&changed, &artifact.model),
                Err(ReplayError::ProjectRequirementMismatch)
            ));
            let mut changed_artifact = artifact.clone();
            changed_artifact.requirement = changed;
            assert!(matches!(
                changed_artifact.check(),
                Err(ReplayError::ObligationDigestMismatch)
            ));
        }

        let mut requirement = original.clone();
        requirement.arity = 2;
        assert!(matches!(
            artifact.check_project(&requirement, &artifact.model),
            Err(ReplayError::ProjectRequirementMismatch)
        ));
        assert!(obligation_digest(&requirement, &artifact.model, None).is_err());
        // Changing arity together with the model still identifies a different
        // obligation, even if the outputs are unchanged.
        let mut model = artifact.model.clone();
        model.inputs.push(Sort::Bool);
        assert_ne!(
            obligation_digest(&requirement, &model, None).unwrap(),
            artifact.obligation_digest
        );
    }

    #[test]
    fn stale_even_when_changed_model_is_equivalent() {
        let artifact = fixture();
        let mut changed = artifact.model.clone();
        changed.nodes.push(Node::Input { index: 0 });
        changed.expected = 1;
        assert!(matches!(
            artifact.check_project(&artifact.requirement, &changed),
            Err(ReplayError::ProjectModelMismatch)
        ));
        let replacement = Artifact::new(
            artifact.requirement.clone(),
            changed,
            artifact.certificate.clone(),
        )
        .unwrap();
        assert_ne!(replacement.obligation_digest, artifact.obligation_digest);
        assert!(matches!(
            replacement.check_project(&artifact.requirement, &artifact.model),
            Err(ReplayError::ProjectModelMismatch)
        ));
    }

    #[test]
    fn forged_evidence_or_digest_is_rejected() {
        let mut artifact = fixture();
        artifact.certificate.gate_roots[0] = TRUE;
        assert!(matches!(artifact.check(), Err(ReplayError::Certificate(_))));
        assert!(artifact.encode().is_err());
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());
        assert!(Artifact::new(
            artifact.requirement.clone(),
            artifact.model.clone(),
            artifact.certificate,
        )
        .is_err());

        // Even a correctly recomputed digest cannot establish a false law.
        let mut artifact = fixture();
        artifact.model.nodes.push(Node::Bool(true));
        artifact.model.expected = 1;
        artifact.obligation_digest =
            obligation_digest(&artifact.requirement, &artifact.model, None).unwrap();
        assert!(matches!(artifact.check(), Err(ReplayError::Certificate(_))));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());

        let mut artifact = fixture();
        artifact.obligation_digest = "0".repeat(64);
        assert!(matches!(
            artifact.check(),
            Err(ReplayError::ObligationDigestMismatch)
        ));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());
    }

    #[test]
    fn reject_noncanonical_unknown_duplicate_missing_and_invalid_json() {
        let changes = [
            format!(" {GOLDEN}"),
            format!("{GOLDEN}\n"),
            format!("{GOLDEN}{{}}"),
            GOLDEN.replace("\"example\"", "\"\\u0065xample\""),
            GOLDEN.replace(
                "\"package\":\"example\",\"module\":\"Main\"",
                "\"module\":\"Main\",\"package\":\"example\"",
            ),
            GOLDEN.replace("\"arity\":1", "\"arity\":1.0"),
            GOLDEN.replace("\"actual\":0", "\"actual\":-0"),
            GOLDEN.replace(
                "\"artifact_version\":2",
                "\"artifact_version\":2,\"artifact_version\":2",
            ),
            GOLDEN.replace(
                "\"artifact_version\":2",
                "\"extra\":0,\"artifact_version\":2",
            ),
            GOLDEN.replace("\"artifact_version\":2,", ""),
            GOLDEN.replace(
                "\"package\":\"example\"",
                "\"package\":\"example\",\"package\":\"example\"",
            ),
            GOLDEN.replace("\"access\":\"public\"", "\"access\":\"public\",\"other\":0"),
            GOLDEN.replace("\"inputs\":[\"Bool\"]", "\"inputs\":[\"Bool\"],\"other\":0"),
            GOLDEN.replace("\"index\":0", "\"index\":0,\"index\":0"),
            GOLDEN.replace("\"index\":0", "\"index\":0,\"extra\":0"),
            GOLDEN.replace(
                "\"gate_roots\":[0]",
                "\"gate_roots\":[0],\"gate_roots\":[0]",
            ),
            GOLDEN.replace("\"gate_roots\":[0]", "\"gate_roots\":[0],\"extra\":0"),
            GOLDEN.replace(
                "\"nodes\":[],\"gate_roots\"",
                "\"nodes\":[{\"var\":0,\"low\":0,\"high\":1,\"extra\":0}],\"gate_roots\"",
            ),
            GOLDEN.replace(
                "\"nodes\":[],\"gate_roots\"",
                "\"nodes\":[{\"var\":0,\"low\":0,\"high\":1,\"high\":1}],\"gate_roots\"",
            ),
        ];
        for bytes in changes {
            assert_ne!(bytes, GOLDEN);
            assert!(
                Artifact::decode(bytes.as_bytes()).is_err(),
                "accepted: {bytes}"
            );
        }
        assert!(Artifact::decode(&[0xff]).is_err());
        assert!(Artifact::decode(&GOLDEN.as_bytes()[..GOLDEN.len() - 1]).is_err());
    }

    #[test]
    fn reject_unsupported_headers_and_invalid_requirements() {
        for (field, version) in [
            ("artifact_version", ARTIFACT_VERSION),
            ("model_version", MODEL_VERSION),
            ("semantics_version", SEMANTICS_VERSION),
            ("evidence_version", EVIDENCE_VERSION),
            ("verifier_version", VERIFIER_VERSION),
        ] {
            let changed = GOLDEN.replace(
                &format!("\"{field}\":{version}"),
                &format!("\"{field}\":999"),
            );
            assert!(matches!(
                Artifact::decode(changed.as_bytes()),
                Err(ReplayError::UnsupportedHeader(_))
            ));
        }
        let old_artifact = GOLDEN
            .replace("\"artifact_version\":2", "\"artifact_version\":1")
            .replace("\"bindings\":null,", "");
        assert!(matches!(
            Artifact::decode(old_artifact.as_bytes()),
            Err(ReplayError::UnsupportedHeader("artifact_version"))
        ));
        let old_preview = GOLDEN.replace("\"evidence_version\":2", "\"evidence_version\":1");
        assert!(matches!(
            Artifact::decode(old_preview.as_bytes()),
            Err(ReplayError::UnsupportedHeader("evidence_version"))
        ));
        for changed in [
            GOLDEN.replace(FORMAT, "other-format"),
            GOLDEN.replace(EVIDENCE_KIND, "unknown"),
            GOLDEN.replace(HASH_ALGORITHM, "sha512"),
        ] {
            assert!(matches!(
                Artifact::decode(changed.as_bytes()),
                Err(ReplayError::UnsupportedHeader(_))
            ));
        }
        for changed in [
            GOLDEN.replace("public", "theorem"),
            GOLDEN.replace(&"a".repeat(64), &"A".repeat(64)),
            GOLDEN.replace(&"a".repeat(64), &"z".repeat(64)),
            GOLDEN.replace(&"a".repeat(64), "a"),
            GOLDEN.replace("\"arity\":1", "\"arity\":0"),
            GOLDEN.replace("\"package\":\"example\"", "\"package\":\"\""),
        ] {
            assert!(matches!(
                Artifact::decode(changed.as_bytes()),
                Err(ReplayError::InvalidRequirement(_))
            ));
        }
    }

    #[test]
    fn resource_limits_apply_to_wire_and_in_memory_values() {
        let oversized = vec![0u8; MAX_ARTIFACT_BYTES + 1];
        assert!(matches!(
            Artifact::decode(&oversized),
            Err(ReplayError::LimitExceeded {
                resource: "artifact bytes",
                ..
            })
        ));
        drop(oversized);

        let mut artifact = fixture();
        artifact.requirement.signature = "x".repeat(MAX_REQUIREMENT_FIELD_BYTES + 1);
        assert!(matches!(
            artifact.check(),
            Err(ReplayError::LimitExceeded { .. })
        ));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());

        let mut artifact = fixture();
        artifact
            .model
            .nodes
            .resize(scalar::MAX_NODES + 1, Node::Bool(false));
        assert!(matches!(artifact.check(), Err(ReplayError::Model(_))));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());

        let mut artifact = fixture();
        artifact.certificate.nodes.resize(
            scalar_certificate::MAX_BDD_NODES + 1,
            BddNode {
                var: 0,
                low: FALSE,
                high: TRUE,
            },
        );
        assert!(matches!(artifact.check(), Err(ReplayError::Certificate(_))));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());

        let mut artifact = fixture();
        artifact
            .certificate
            .gate_roots
            .resize(scalar_certificate::MAX_GATE_ROOTS + 1, FALSE);
        assert!(matches!(artifact.check(), Err(ReplayError::Certificate(_))));
        assert!(Artifact::decode(&serde_json::to_vec(&artifact).unwrap()).is_err());
    }
}
