//! Compiler-facing adapter for the native verifier and independent replay.
//! Search never grants acceptance: the core checks positive certificates
//! and independently evaluates concrete disagreement witnesses.

use crate::verify_process;
use crate::verify_solver::{EncodingError, Verdict};
use mesh_diagnostics::Code;
use mesh_verify_core::dependent_replay::{self, CheckedDependentBytes, DependentArtifact};
use mesh_verify_core::list_replay::{self, ListArtifact};
use mesh_verify_core::proof::{Declaration as ProofDeclaration, Limits as ProofLimits};
use mesh_verify_core::proof_independent;
use mesh_verify_core::proof_replay::{
    self,
    closed_string::{self, ClosedStringArtifact},
    ProofArtifact,
};
use mesh_verify_core::replay::{Artifact, BindingTrace, Requirement, MAX_ARTIFACT_BYTES};
use mesh_verify_core::scalar::{Model, Value};
use mesh_verify_core::scalar_decision::{self, Decision};
use mesh_verify_core::scalar_independent;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) enum NativeArtifact {
    Scalar(Artifact),
    Proof(ProofArtifact),
    List(ListArtifact),
    Dependent(DependentArtifact),
    ClosedString(ClosedStringArtifact),
}

impl NativeArtifact {
    pub(crate) fn obligation_digest(&self) -> &str {
        match self {
            Self::Scalar(artifact) => &artifact.obligation_digest,
            Self::Proof(artifact) => &artifact.obligation_digest,
            Self::List(artifact) => &artifact.obligation_digest,
            Self::Dependent(artifact) => &artifact.obligation_digest,
            Self::ClosedString(artifact) => artifact.obligation_digest(),
        }
    }

    /// Single native result-law artifact, as opposed to a complete named
    /// theorem batch. Mixed batches are not produced by the compiler.
    pub(crate) fn bound_requirement(&self) -> Option<&Requirement> {
        match self {
            Self::ClosedString(_) => None,
            Self::Scalar(artifact) => Some(&artifact.requirement),
            Self::List(artifact) => Some(&artifact.requirement),
            Self::Dependent(artifact) => match artifact.requirements.as_slice() {
                [request]
                    if matches!(request.requirement.access.as_str(), "public" | "private") =>
                {
                    Some(&request.requirement)
                }
                _ => None,
            },
            Self::Proof(artifact) => match artifact.requirements.as_slice() {
                [request] if request.requirement.access != "theorem" => Some(&request.requirement),
                _ => None,
            },
        }
    }

    pub(crate) fn named_batch(&self) -> bool {
        match self {
            Self::Proof(artifact) => {
                !artifact.requirements.is_empty()
                    && artifact
                        .requirements
                        .iter()
                        .all(|request| request.requirement.access == "theorem")
            }
            Self::Dependent(artifact) => {
                !artifact.requirements.is_empty()
                    && artifact
                        .requirements
                        .iter()
                        .all(|request| request.requirement.access == "theorem")
            }
            Self::ClosedString(_) => true,
            _ => false,
        }
    }
}

fn json_value(value: Value) -> Json {
    match value {
        Value::Int(value) => Json::from(value),
        Value::Bool(value) => Json::from(value),
    }
}

pub(crate) struct ScalarCheck {
    pub(crate) verdict: Verdict,
    pub(crate) artifact: Option<Artifact>,
}

pub(crate) fn check_scalar(
    model: &Model,
    names: &[String],
    bindings: &BindingTrace,
    requirement: Requirement,
    deadline: Instant,
    emit: bool,
    independent: bool,
) -> Result<ScalarCheck, EncodingError> {
    remaining(deadline)?;
    let decision = scalar_decision::decide(model)
        .map_err(|error| EncodingError::new(Code::LawUnverified, error.to_string()))?;
    remaining(deadline)?;
    match decision {
        Decision::Equivalent(certificate) => {
            if independent {
                scalar_independent::check(model, &certificate).map_err(replay_error)?;
                remaining(deadline)?;
            }
            let artifact = if emit {
                Some(
                    Artifact::new_bound(requirement, model.clone(), certificate, bindings.clone())
                        .map_err(replay_error)?,
                )
            } else {
                None
            };
            remaining(deadline)?;
            Ok(ScalarCheck {
                verdict: Verdict::Verified,
                artifact,
            })
        }
        Decision::Different {
            inputs,
            actual,
            expected,
        } => {
            if names.len() != inputs.len() {
                return Err(EncodingError::new(
                    Code::LawUnverified,
                    "native scalar witness does not match parameter names",
                ));
            }
            Ok(ScalarCheck {
                verdict: Verdict::Falsified {
                    inputs: names
                        .iter()
                        .cloned()
                        .zip(inputs.into_iter().map(json_value))
                        .collect(),
                    actual: json_value(actual),
                    expected: json_value(expected),
                },
                artifact: None,
            })
        }
    }
}

pub(crate) fn deadline() -> Result<Instant, EncodingError> {
    deadline_for(verify_process::DEFAULT_TIMEOUT_MS)
}

pub(crate) fn deadline_for(default_ms: u32) -> Result<Instant, EncodingError> {
    let limit = verify_process::timeout_ms(default_ms)
        .map_err(|reason| EncodingError::new(Code::InvalidArguments, reason))?;
    Ok(Instant::now() + Duration::from_millis(u64::from(limit)))
}

pub(crate) fn remaining(deadline: Instant) -> Result<(), EncodingError> {
    if Instant::now() >= deadline {
        Err(EncodingError::new(
            Code::SolverTimeout,
            "native verification exhausted the configured time budget",
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn replay_error(error: impl std::fmt::Display) -> EncodingError {
    EncodingError::new(Code::ProofReplayMismatch, error.to_string())
}

pub(crate) fn check_independent(artifact: &NativeArtifact) -> Result<(), EncodingError> {
    match artifact {
        NativeArtifact::Scalar(artifact) => {
            scalar_independent::check(&artifact.model, &artifact.certificate).map_err(replay_error)
        }
        NativeArtifact::Proof(artifact) => check_independent_proof(&artifact.declarations),
        NativeArtifact::List(artifact) => {
            check_independent_list(&artifact.definitions, &artifact.goal, &artifact.evidence)
        }
        NativeArtifact::Dependent(artifact) => check_independent_dependent(&artifact.declarations),
        NativeArtifact::ClosedString(artifact) => artifact.check().map_err(replay_error),
    }
}

pub(crate) fn check_independent_dependent(
    declarations: &[mesh_verify_core::dependent::Declaration],
) -> Result<(), EncodingError> {
    if declarations.is_empty() {
        return Err(replay_error(
            "independent dependent proof check requires a nonempty checked environment",
        ));
    }
    mesh_verify_core::dependent_independent::check_declarations(declarations).map_err(replay_error)
}

pub(crate) fn check_independent_proof(
    declarations: &[ProofDeclaration],
) -> Result<(), EncodingError> {
    if declarations.is_empty() {
        return Err(replay_error(
            "independent proof check requires a nonempty checked environment",
        ));
    }
    proof_independent::check_declarations(declarations, ProofLimits::default())
        .map_err(replay_error)
}

pub(crate) fn check_independent_list(
    definitions: &[mesh_verify_core::list_proof::Definition],
    goal: &mesh_verify_core::list_proof::Goal,
    evidence: &mesh_verify_core::list_proof::Evidence,
) -> Result<(), EncodingError> {
    mesh_verify_core::list_independent::check(definitions, goal, evidence).map_err(replay_error)
}

/// The artifact is already canonical and checked. Match the reference export's
/// no-clobber behavior, and never replace a differing pre-existing file.
pub(crate) fn emit_artifact(
    directory: &Path,
    artifact: &Artifact,
) -> Result<PathBuf, EncodingError> {
    let bytes = artifact.encode().map_err(replay_error)?;
    save_artifact(directory, &bytes).map_err(|error| {
        EncodingError::new(
            Code::PathNotFound,
            format!(
                "could not export checked native proof to {}: {error}",
                directory.display()
            ),
        )
    })
}

fn require_closed_string_cli_binding(artifact: &ClosedStringArtifact) -> Result<(), EncodingError> {
    // The detached boundary establishes only proof truth. Even so, exclude
    // the historical unbound/local-ID fragment and any non-singleton carrier.
    let requirement = artifact.requirement();
    if !artifact.is_source_bound()
        || requirement.theorem.module == [0; 32]
        || requirement.theorem.ordinal != 0
        || requirement.requirement.module != crate::verify::ROOT_LOGIC_MODULE
    {
        return Err(replay_error(
            "closed String CLI artifact requires a bound standalone theorem identity",
        ));
    }
    Ok(())
}

pub(crate) fn emit_closed_string_artifact(
    directory: &Path,
    artifact: &ClosedStringArtifact,
) -> Result<PathBuf, EncodingError> {
    require_closed_string_cli_binding(artifact)?;
    let bytes = artifact.encode().map_err(replay_error)?;
    save_artifact(directory, &bytes).map_err(|error| {
        EncodingError::new(
            Code::PathNotFound,
            format!(
                "could not export checked native proof to {}: {error}",
                directory.display()
            ),
        )
    })
}

pub(crate) fn emit_proof_artifact(
    directory: &Path,
    artifact: &ProofArtifact,
) -> Result<PathBuf, EncodingError> {
    let bytes = artifact.encode().map_err(replay_error)?;
    save_artifact(directory, &bytes).map_err(|error| {
        EncodingError::new(
            Code::PathNotFound,
            format!(
                "could not export checked native proof to {}: {error}",
                directory.display()
            ),
        )
    })
}

pub(crate) fn emit_list_artifact(
    directory: &Path,
    artifact: &ListArtifact,
) -> Result<PathBuf, EncodingError> {
    let bytes = artifact.encode().map_err(replay_error)?;
    save_artifact(directory, &bytes).map_err(|error| {
        EncodingError::new(
            Code::PathNotFound,
            format!(
                "could not export checked native proof to {}: {error}",
                directory.display()
            ),
        )
    })
}

pub(crate) fn emit_dependent_artifact(
    directory: &Path,
    artifact: &CheckedDependentBytes,
) -> Result<PathBuf, EncodingError> {
    save_artifact(directory, artifact.as_bytes()).map_err(|error| {
        EncodingError::new(
            Code::PathNotFound,
            format!(
                "could not export checked native proof to {}: {error}",
                directory.display()
            ),
        )
    })
}

fn save_artifact(directory: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(directory)?;
    let hash = Sha256::digest(bytes);
    let path = directory.join(format!("Proof_{hash:x}.mesh-proof.json"));
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(bytes)?;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(path),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = std::fs::symlink_metadata(&path)?;
            if metadata.is_file()
                && metadata.len() == bytes.len() as u64
                && std::fs::read(&path)? == bytes
            {
                Ok(path)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("proof artifact differs at {}", path.display()),
                ))
            }
        }
        Err(error) => Err(error.error),
    }
}

pub(crate) fn load_artifact(path: &Path) -> Result<NativeArtifact, EncodingError> {
    let read = |error: io::Error| {
        EncodingError::new(
            Code::PathNotFound,
            format!("could not read native proof {}: {error}", path.display()),
        )
    };
    if !std::fs::metadata(path).map_err(read)?.is_file() {
        return Err(replay_error("native proof is not a regular file"));
    }
    let file = std::fs::File::open(path).map_err(read)?;
    if !file.metadata().map_err(read)?.is_file() {
        return Err(replay_error("native proof is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_ARTIFACT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read)?;
    #[derive(serde::Deserialize)]
    struct Header {
        format: String,
    }
    let header: Header = serde_json::from_slice(&bytes).map_err(replay_error)?;
    match header.format.as_str() {
        mesh_verify_core::replay::FORMAT => Artifact::decode(&bytes)
            .map(NativeArtifact::Scalar)
            .map_err(replay_error),
        proof_replay::FORMAT => ProofArtifact::decode(&bytes)
            .map(NativeArtifact::Proof)
            .map_err(replay_error),
        list_replay::FORMAT => ListArtifact::decode(&bytes)
            .map(NativeArtifact::List)
            .map_err(replay_error),
        dependent_replay::FORMAT => DependentArtifact::decode(&bytes)
            .map(NativeArtifact::Dependent)
            .map_err(replay_error),
        closed_string::FORMAT => {
            let artifact = ClosedStringArtifact::decode(&bytes).map_err(replay_error)?;
            require_closed_string_cli_binding(&artifact)?;
            Ok(NativeArtifact::ClosedString(artifact))
        }
        _ => Err(replay_error("unsupported native proof artifact format")),
    }
}
