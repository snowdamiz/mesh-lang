//! Observation only: capture the real checked extraction at the ordinary
//! scalar decision call. This module is absent from production meshc.
use super::*;
use mesh_verify_core::replay::{BindingTrace, Requirement};
use mesh_verify_core::scalar::{Model, Value};
use mesh_verify_core::scalar_divmod_checkpoint as checkpoint;
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::io::Write;

const SOURCE: &[u8] = include_bytes!("../../tests/fixtures/bind-quota-arithmetic/round_up.mpl");
const LAW: &[u8] = include_bytes!("../../tests/fixtures/bind-quota-arithmetic/round_up.law");
const TEST: &[u8] = include_bytes!("../../tests/fixtures/bind-quota-arithmetic/round_up.test.mpl");
// Exact archived bytes, not a candidate-generated baseline. The manifest and
// trusted inventory are from the independently audited Q2 supplemental
// artifact 15632977454, run 46927238938, trusted base ebd49fe.
// Escaped LF literals preserve the archived bytes across checkout platforms.
const MANIFEST: &str = "[package]\nname = \"m17-round-up\"\nversion = \"0.1.0\"\ndescription = \"Exact Bind quota arithmetic law reproduction\"\n\n[verify]\nlaw_roots = [\"laws\"]\n";
const TRUSTED_INVENTORY: &str = concat!(
    r#"{"law_roots":["laws"],"laws":[{"access":"public","declaration":{"column":1,"end":134,"line":1,"path":"ingest_quota.mpl","start":0},"location":{"column":1,"end":207,"line":3,"path":"laws/actual.law","start":34},"requirement_digest":"8caa4e07e57b2a1b38a2d92f62f0b82011d76910a44a2ba9a7102cfd6dd42622","target":{"arity":2,"function":"round_up","module":"IngestQuota","package":"m17-round-up","signature":"(Int, Int) -> Int"}}],"preservation":null,"schema_version":1}"#,
    "\n"
);
const HAND_MODEL_DIGEST: &str = "e898653c604fba0883f3b6323f668396985c7d736958ec903b5b2eeca49361fb";

struct Observation {
    model: Model,
    names: Vec<String>,
    requirement: Requirement,
    bindings: BindingTrace,
    ordinary: Json,
    run_failed: bool,
    emit_empty: bool,
}

thread_local! {
    // Opt-in for one test thread and one automatic scalar-law invocation.
    // No capture in other compiler tests or in the production binary.
    static CAPTURE: RefCell<Option<Vec<Observation>>> = const { RefCell::new(None) };
}

pub(super) fn record(
    requirement: &Requirement,
    model: &Model,
    names: &[String],
    bindings: &BindingTrace,
    ordinary: &Result<verify_native::ScalarCheck, verify_solver::EncodingError>,
) {
    CAPTURE.with(|slot| {
        if let Some(observed) = slot.borrow_mut().as_mut() {
            assert!(observed.is_empty(), "expected exactly one scalar law");
            let ordinary = match ordinary {
                Ok(check) => json!({
                    "verdict": check.verdict,
                    "artifact": check.artifact.is_some(),
                }),
                Err(error) => json!({
                    "code": error.code.id(),
                    "reason": error.reason,
                    "artifact": false,
                }),
            };
            observed.push(Observation {
                model: model.clone(),
                names: names.to_vec(),
                requirement: requirement.clone(),
                bindings: bindings.clone(),
                ordinary,
                run_failed: false,
                emit_empty: false,
            });
        }
    });
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn materialize(root: &Path, module: &str, source: &[u8], law: &[u8]) {
    fs::create_dir_all(root.join("laws")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("mesh.toml"), MANIFEST).unwrap();
    fs::write(root.join(module), source).unwrap();
    fs::write(root.join("laws/actual.law"), law).unwrap();
    fs::write(root.join("tests/actual.test.mpl"), TEST).unwrap();
}

fn capture(root: &Path, baseline: &Path) -> Observation {
    let emit = root.join(".ordinary-proof");
    assert!(!emit.exists());
    CAPTURE.with(|slot| {
        assert!(slot.replace(Some(Vec::new())).is_none());
    });
    let result = run(
        root,
        false,
        true,
        Some(baseline),
        verify_proof::Settings {
            emit: Some(&emit),
            verdict: true,
        },
        Backend::Native,
        &mut Reporter::stderr(mesh_diagnostics::Format::Json),
    );
    let mut observed = CAPTURE.with(|slot| slot.replace(None).unwrap());
    assert_eq!(
        observed.len(),
        1,
        "actual checked extraction was not reached"
    );
    let mut observation = observed.pop().unwrap();
    observation.run_failed = result.is_err();
    observation.emit_empty = !emit.exists() || fs::read_dir(&emit).unwrap().next().is_none();
    observation
}

struct Receipt<'a>(&'a Path);

impl Receipt<'_> {
    fn bytes(&self, name: &str, bytes: &[u8]) {
        let path = self.0.join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        eprintln!(
            "round_up observation {name} bytes={} sha256={}",
            bytes.len(),
            sha(bytes)
        );
    }

    fn json<T: serde::Serialize>(&self, name: &str, value: &T) {
        self.bytes(name, &serde_json::to_vec(value).unwrap());
    }

    fn extraction(&self, prefix: &str, observed: &Observation) {
        self.json(&format!("{prefix}-model.json"), &observed.model);
        self.bytes(
            &format!("{prefix}-model.canonical.bin"),
            &observed.model.canonical_bytes().unwrap(),
        );
        self.json(&format!("{prefix}-requirement.json"), &observed.requirement);
        self.json(&format!("{prefix}-bindings.json"), &observed.bindings);
        self.json(
            &format!("{prefix}-extraction.json"),
            &json!({
                "model_digest": observed.model.digest().unwrap(),
                "nodes": observed.model.nodes.len(),
                "actual": observed.model.actual,
                "expected": observed.model.expected,
                "names": observed.names,
                "ordinary": observed.ordinary,
                "ordinary_run_failed": observed.run_failed,
                "ordinary_emit_empty": observed.emit_empty,
            }),
        );
        observed.bindings.validate(&observed.model).unwrap();
        assert!(
            observed.run_failed,
            "ordinary source verification must fail"
        );
        assert!(
            observed.emit_empty,
            "ordinary source verification emitted a proof"
        );
    }

    fn checked<T, E: std::fmt::Display>(&self, name: &str, result: Result<T, E>) -> T {
        match result {
            Ok(value) => {
                self.json(name, &json!({"status":"checked"}));
                value
            }
            Err(error) => {
                self.json(
                    name,
                    &json!({"status":"refused","reason":error.to_string()}),
                );
                panic!("{name}: {error}");
            }
        }
    }
}

#[test]
fn actual_round_up_checked_extraction_detached_checkpoint() {
    for (bytes, expected) in [
        (
            SOURCE,
            "d653af6ba1de738f7bb4214a88371aa9f365e4f6268a78f4c6e20800598552f1",
        ),
        (
            LAW,
            "382fab92444062c329da7bfb5bd8ce0320be5931f6c9e64858c041eaca0d3e98",
        ),
        (
            TEST,
            "27a97326fb4009556aeebc88a5c5070bef7f9fe4d45f10fb1898b3cf4f6eeade",
        ),
        (
            MANIFEST.as_bytes(),
            "9bf617ebfcf949c5981cb0cc40e3ce42a4bbb100248d7aa9b308d24f9eef2c70",
        ),
        (
            TRUSTED_INVENTORY.as_bytes(),
            "7136b8f4c8404350f5e3878e73355b9ffb83cb185ebce9783207606c0b71d26d",
        ),
    ] {
        assert_eq!(sha(bytes), expected);
    }

    let scratch = tempfile::tempdir().unwrap();
    let output = std::env::var_os("MESH_ROUND_UP_OBSERVATION_RECEIPT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| scratch.path().join("receipt"));
    if !output.exists() {
        fs::create_dir(&output).unwrap();
    }
    assert!(fs::symlink_metadata(&output).unwrap().is_dir());
    assert!(fs::read_dir(&output).unwrap().next().is_none());
    let receipt = Receipt(&output);
    let baseline = scratch.path().join("trusted.json");
    fs::write(&baseline, TRUSTED_INVENTORY).unwrap();
    receipt.bytes(
        "trusted-round-up-inventory.json",
        TRUSTED_INVENTORY.as_bytes(),
    );
    receipt.bytes("round-up-manifest.toml", MANIFEST.as_bytes());

    let exact = scratch.path().join("original");
    materialize(&exact, "ingest_quota.mpl", SOURCE, LAW);
    let original = capture(&exact, &baseline);
    receipt.extraction("original", &original);
    assert_eq!(original.ordinary["code"], "V0002");
    assert_eq!(
        original.ordinary["reason"],
        "scalar decision BDD nodes limit exceeded (500000)"
    );
    assert_eq!(original.ordinary["artifact"], false);
    assert_eq!(
        serde_json::to_value(&original.requirement).unwrap(),
        json!({
            "package": "m17-round-up", "module": "IngestQuota", "function": "round_up",
            "arity": 2, "signature": "(Int, Int) -> Int", "access": "public",
            "requirement_digest": "8caa4e07e57b2a1b38a2d92f62f0b82011d76910a44a2ba9a7102cfd6dd42622",
        })
    );
    assert_eq!(original.names, ["value", "unit"]);
    let digest = original.model.digest().unwrap();
    receipt.json(
        "structure-comparison.json",
        &json!({
            "actual_extracted_nodes": original.model.nodes.len(),
            "actual_roots": [original.model.actual, original.model.expected],
            "actual_model_digest": digest,
            "historical_hand_built_nodes": 17,
            "historical_hand_built_digest": HAND_MODEL_DIGEST,
            "source_level_prediction_nodes": 29,
            "count_matches_prediction": original.model.nodes.len() == 29,
        }),
    );
    // A hand-built graph is never supplied to the checker in this test.
    assert_ne!(digest, HAND_MODEL_DIGEST);
    let model = &original.model;
    let evidence = receipt.checked("checkpoint-generation.json", checkpoint::prove(model));
    assert_eq!(evidence.original_model_digest(), digest);
    receipt.json("checkpoint-plan.json", evidence.plan());
    receipt.checked(
        "checkpoint-primary.json",
        checkpoint::check(model, &evidence),
    );
    receipt.checked(
        "checkpoint-independent.json",
        checkpoint::check_independent(model, &evidence),
    );
    let bytes = receipt.checked(
        "checkpoint-encoding.json",
        checkpoint::encode(model, &evidence),
    );
    receipt.bytes("extracted-model-checkpoint-v1.json", &bytes);
    let decoded = receipt.checked(
        "checkpoint-decoding.json",
        checkpoint::decode(model, &bytes),
    );
    assert_eq!(decoded, evidence);
    receipt.checked(
        "checkpoint-decoded-independent.json",
        checkpoint::check_independent(model, &decoded),
    );
    receipt.json(
        "checkpoint-counts.json",
        &json!({
            "bdd_nodes": evidence.certificate().nodes.len(),
            "gate_roots": evidence.certificate().gate_roots.len(),
            "evidence_bytes": bytes.len(),
            "original_model_digest": evidence.original_model_digest(),
        }),
    );
    // Both production CLI readers must still reject the old checkpoint
    // format. This call is the real meshc reader; the standalone and CLI
    // invocation checks are also part of the hosted diagnostic.
    let path = output.join("extracted-model-checkpoint-v1.json");
    let error = verify_native::load_artifact(&path).err().unwrap();
    assert_eq!(error.code, Code::ProofReplayMismatch);
    assert_eq!(error.reason, "unsupported native proof artifact format");
    receipt.json(
        "production-reader-refusal.json",
        &json!({"code":error.code.id(),"reason":error.reason}),
    );

    // Real changed implementation, not an edited proof graph.
    let wrong = scratch.path().join("wrong-decrement");
    let changed = std::str::from_utf8(SOURCE)
        .unwrap()
        .replace("value - 1", "value - 2");
    assert_ne!(changed.as_bytes(), SOURCE);
    materialize(&wrong, "ingest_quota.mpl", changed.as_bytes(), LAW);
    let mutant = capture(&wrong, &baseline);
    receipt.extraction("wrong-decrement", &mutant);
    assert_eq!(mutant.requirement, original.requirement);
    assert_ne!(mutant.model, original.model);
    assert_eq!(
        mutant
            .model
            .evaluate(&[Value::Int(1), Value::Int(1)])
            .unwrap(),
        (Value::Int(0), Value::Int(1))
    );
    let refusal = checkpoint::prove(&mutant.model).unwrap_err();
    assert!(matches!(
        &refusal,
        checkpoint::Error::Ineligible("predecessor must be exact numerator minus literal one")
    ));
    let primary = checkpoint::check(&mutant.model, &evidence).unwrap_err();
    let independent = checkpoint::check_independent(&mutant.model, &evidence).unwrap_err();
    let stale_decode = checkpoint::decode(&mutant.model, &bytes).unwrap_err();
    receipt.json(
        "wrong-decrement-refusals.json",
        &json!({
            "generation": refusal.to_string(),
            "primary": primary.to_string(),
            "independent": independent.to_string(),
            "decode": stale_decode.to_string(),
        }),
    );

    // Same expression in a different module is NOT the old project identity.
    // The model-only checker may accept the same mathematics, but it has no
    // authority over the changed requirement or actual binding trace.
    let renamed = scratch.path().join("renamed");
    let renamed_law = std::str::from_utf8(LAW)
        .unwrap()
        .replace("IngestQuota", "RenamedQuota");
    materialize(
        &renamed,
        "renamed_quota.mpl",
        SOURCE,
        renamed_law.as_bytes(),
    );
    let moved = capture(&renamed, &baseline);
    receipt.extraction("different-binding", &moved);
    assert_eq!(moved.model, original.model);
    assert_ne!(moved.requirement, original.requirement);
    assert_ne!(moved.bindings, original.bindings);
    assert_eq!(moved.requirement.module, "RenamedQuota");
    assert_eq!(moved.ordinary["code"], "V0002");
    receipt.checked(
        "different-binding-model-only.json",
        checkpoint::check(&moved.model, &evidence),
    );

    let mut malformed = original.model.clone();
    malformed.actual = u32::MAX;
    assert!(checkpoint::check(&malformed, &evidence).is_err());
    assert!(checkpoint::check_independent(&malformed, &evidence).is_err());
    assert!(checkpoint::decode(&malformed, &bytes).is_err());
    let mut bad_binding = original.bindings.clone();
    bad_binding.frames[0].result_node = Some(u32::MAX);
    assert!(bad_binding.validate(model).is_err());
    receipt.json(
        "malformed-controls.json",
        &json!({
            "invalid_model_primary_rejected": true, "invalid_model_independent_rejected": true,
            "invalid_model_decode_rejected": true, "invalid_binding_rejected": true,
        }),
    );
    receipt.json(
        "observation-result.json",
        &json!({
            "status": "extraction_observation_passed",
            "model_digest": digest,
            "project_proof": false,
            "ordinary": "V0002",
            "checkpoint": "detached_model_only",
        }),
    );
}
