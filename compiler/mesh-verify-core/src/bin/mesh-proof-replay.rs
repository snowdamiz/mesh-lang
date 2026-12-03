//! Minimal detached replay tool for reviewers; no compiler or LLVM dependency.

use mesh_verify_core::adjacent_replay::{self, AdjacentArtifact};
use mesh_verify_core::dependent_replay::{self, DependentArtifact};
use mesh_verify_core::list_replay::{self, ListArtifact};
use mesh_verify_core::proof_replay::{self, ProofArtifact};
use mesh_verify_core::replay::{Artifact, MAX_ARTIFACT_BYTES};
use mesh_verify_core::scalar_independent;
use std::io::Read;
use std::path::PathBuf;

fn run() -> Result<(), String> {
    let mut artifact = None;
    let mut verdict = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--verdict" && !verdict {
            verdict = true;
        } else if artifact.is_none() && !arg.to_string_lossy().starts_with('-') {
            artifact = Some(PathBuf::from(arg));
        } else {
            return Err("usage: mesh-proof-replay <artifact.mesh-proof.json> [--verdict]".into());
        }
    }
    let path = artifact.ok_or("usage: mesh-proof-replay <artifact.mesh-proof.json> [--verdict]")?;
    if !std::fs::metadata(&path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("artifact must be a regular file".into());
    }
    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_ARTIFACT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    #[derive(serde::Deserialize)]
    struct Header {
        format: String,
    }
    let header: Header = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({
        "format": "mesh-native-replay-report",
        "schema_version": 1,
        "status": "verified",
        "project_match": "not_checked",
        "assurance": if verdict { "native_second_checker" } else { "native_replay" },
        "independent_verdict": verdict,
        "preservation": null,
    });
    match header.format.as_str() {
        mesh_verify_core::replay::FORMAT => {
            let artifact = Artifact::decode(&bytes).map_err(|e| e.to_string())?;
            if verdict {
                scalar_independent::check_mode(
                    &artifact.model,
                    &artifact.certificate,
                    artifact.evidence_mode().map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
            }
            report["requirement"] = serde_json::json!(artifact.requirement);
            report["obligation_digest"] = serde_json::json!(artifact.obligation_digest);
        }
        adjacent_replay::FORMAT => {
            let artifact = AdjacentArtifact::decode(&bytes).map_err(|e| e.to_string())?;
            if verdict {
                artifact.check_independent().map_err(|e| e.to_string())?;
            }
            report["requirement"] = serde_json::json!(artifact.requirement);
            report["model_digest"] = serde_json::json!(artifact.model_digest());
            report["source_digest"] = serde_json::json!(artifact.source_digest_hex());
            report["obligation_digest"] = serde_json::json!(artifact.obligation_digest);
        }
        proof_replay::FORMAT => {
            let artifact = ProofArtifact::decode(&bytes).map_err(|e| e.to_string())?;
            if verdict {
                mesh_verify_core::proof_independent::check_declarations(
                    &artifact.declarations,
                    mesh_verify_core::proof::Limits::default(),
                )
                .map_err(|e| e.to_string())?;
            }
            report["requirements"] = serde_json::json!(artifact.requirements);
            report["obligation_digest"] = serde_json::json!(artifact.obligation_digest);
        }
        list_replay::FORMAT => {
            let artifact = ListArtifact::decode(&bytes).map_err(|e| e.to_string())?;
            if verdict {
                mesh_verify_core::list_independent::check(
                    &artifact.definitions,
                    &artifact.goal,
                    &artifact.evidence,
                )
                .map_err(|e| e.to_string())?;
            }
            report["requirement"] = serde_json::json!(artifact.requirement);
            report["obligation_digest"] = serde_json::json!(artifact.obligation_digest);
        }
        dependent_replay::FORMAT => {
            let artifact = DependentArtifact::decode(&bytes).map_err(|e| e.to_string())?;
            if verdict {
                mesh_verify_core::dependent_independent::check_declarations(&artifact.declarations)
                    .map_err(|e| e.to_string())?;
            }
            report["requirements"] = serde_json::json!(artifact.requirements);
            report["obligation_digest"] = serde_json::json!(artifact.obligation_digest);
        }
        _ => return Err("unsupported native proof artifact format".into()),
    }
    println!("{report}");
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("unverified: {reason}");
            std::process::ExitCode::FAILURE
        }
    }
}
