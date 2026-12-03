#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{json, Value};

const MANIFEST: &str = "[package]\nname = \"law-fixture\"\nversion = \"0.1.0\"\n";
const POLICY: &str = include_str!("fixtures/laws/policy.mpl");
const RETRY_LAW: &str = include_str!("fixtures/laws/retry.law");
const BUDGET_TEST: &str = include_str!("fixtures/laws/budget.test.mpl");

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mesh.toml", MANIFEST);
    write(dir.path(), "main.mpl", "fn main() do nil end\n");
    write(dir.path(), "policy.mpl", POLICY);
    dir
}

fn configure(root: &Path, roots: &[&str]) {
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}\n[verify]\nlaw_roots = {roots:?}\n"),
    );
}

fn on_cli(action: &str, root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
    command.arg(action).arg(root);
    if action == "verify" {
        command.args(["--backend", "reference"]);
    } else {
        command.env("MESH_VERIFY_BUILD_BACKEND", "reference");
    }
    command.env_remove("MESH_VERIFY_TIMEOUT_MS");
    command
}

fn list(root: &Path) -> Output {
    on_cli("verify", root)
        .args(["--list", "--json"])
        .env("MESH_VERIFY_Z3", root.join("unavailable-solver"))
        .output()
        .unwrap()
}

fn read_json(out: &Output, success: bool) -> Value {
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        artifacts::command_output_text(out)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(out)))
}

fn fails(out: &Output, expected: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && stderr.contains(expected),
        "{}",
        artifacts::command_output_text(out)
    );
}

fn pinned_solver_available() -> bool {
    if std::env::var_os("MESH_VERIFY_Z3").is_some() {
        // An explicit solver selection must work for the proof tests.
        return true;
    }
    let found = Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|result| {
            result.status.success()
                && String::from_utf8_lossy(&result.stdout).contains("Z3 version 4.15.7 ")
        });
    if !found {
        eprintln!("Proof fixture requires Z3 4.15.7 on PATH or MESH_VERIFY_Z3");
    }
    found
}

#[test]
fn list_binds_the_same_requirement_under_default_custom_and_overlapping_roots() {
    let dir = project();
    let root = dir.path();
    write(root, "policy.law", RETRY_LAW);
    write(root, "compat.law.mpl", "fn law() -> Bool do true end\n");
    write(root, ".hidden/bad.law", "invalid");
    write(root, "target/bad.law", "invalid");
    write(root, "nested/mesh.toml", MANIFEST);
    write(root, "nested/bad.law", "invalid");
    let first = read_json(&list(root), true);
    assert_eq!(first["law_roots"], json!(["."]));
    let initial = &first["laws"][0];
    assert_eq!(first["laws"].as_array().unwrap().len(), 1);
    assert_eq!(
        initial["target"],
        json!({
            "package": "law-fixture", "module": "Policy", "function": "retry",
            "arity": 2, "signature": "(Int, Int) -> Bool",
        })
    );
    assert_eq!(initial["access"], "public");
    assert_eq!(initial["location"]["path"], "policy.law");
    assert_eq!(initial["declaration"]["path"], "policy.mpl");
    assert!(initial.get("status").is_none());

    for (relative, roots) in [
        ("laws/http/eligibility.law", vec!["laws/http", "laws"]),
        ("specs/contracts/budget.law", vec!["specs/contracts"]),
        ("tests/transport.law", vec![".", "tests"]),
    ] {
        fs::remove_file(root.join("policy.law")).unwrap();
        write(
            root,
            relative,
            &format!("# moved requirement\n\n{}", RETRY_LAW.replace(" > ", ">")),
        );
        configure(root, &roots);
        let moved = read_json(&list(root), true);
        assert_eq!(moved["laws"].as_array().unwrap().len(), 1);
        let moved = &moved["laws"][0];
        assert_eq!(moved["target"], initial["target"]);
        assert_eq!(moved["requirement_digest"], initial["requirement_digest"]);
        assert_eq!(moved["location"]["path"], relative);
        fs::rename(root.join(relative), root.join("policy.law")).unwrap();
    }
}

#[test]
fn library_laws_need_no_executable_entrypoint() {
    let dir = project();
    let root = dir.path();
    fs::remove_file(root.join("main.mpl")).unwrap();
    write(root, "policy.mpl", POLICY);
    write(root, "laws/retry.law", RETRY_LAW);

    let inventory = read_json(&list(root), true);
    assert_eq!(inventory["laws"][0]["target"]["module"], "Policy");
    if pinned_solver_available() {
        assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    }
    fails(
        &on_cli("build", root).output().unwrap(),
        "Entrypoint 'main.mpl' was not found",
    );
}

#[test]
fn rejects_invalid_inventory_and_signatures() {
    let dir = project();
    let root = dir.path();
    fails(&list(root), "No laws found");
    let cases = [
        ("", "expected at least one law declaration"),
        ("from Policy import retry\n", "expected at least one law declaration"),
        ("law retry(status :: Int, left :: Int) -> Bool do true end\n", "Missing target import"),
        ("from No.Policy import retry\nlaw retry(status :: Int, left :: Int) -> Bool do true end\n", "candidates: Policy"),
        ("from Policy import absent\nlaw absent(v :: Int) -> Bool do true end\n", "No checked function"),
        ("from Policy import retry\nlaw retry(v :: Int) -> Bool do true end\n", "Policy.retry/2"),
        ("from Policy import retry\nlaw retry(v :: Bool, left :: Int) -> Bool do true end\n", "does not match the concrete target"),
        ("from Policy import retry\nlaw retry(v :: Int, left :: Int) -> Bool do helper(v) end\n", "Invalid law body"),
        ("from Policy import retry\nlaw retry(v, left :: Int) -> Bool do true end\n", "needs a type annotation"),
        ("from Policy import retry\nlaw retry(v :: Int, v :: Int) -> Bool do true end\n", "Duplicate law parameter"),
        ("from Policy import retry\nlaw retry(v :: Int, left :: Int) -> Bool do true end junk\n", "expected a newline"),
        ("from Policy import retry\nlaw retry(v :: Int, left :: Int) -> Bool do true end\nfn stray() do nil end\n", "expected a target import or a `law`"),
    ];
    for (source, failure) in cases {
        write(root, "invalid.law", source);
        fails(&list(root), failure);
    }
    write(root, "invalid.law", RETRY_LAW);
    write(root, "copy.law", RETRY_LAW);
    let duplicate = list(root);
    assert_eq!(diagnostics(&duplicate)[0]["code"], "V0101");
    for diagnostic in ["Duplicate law", "copy.law:3", "invalid.law:3"] {
        fails(&duplicate, diagnostic);
    }
}

// Ordinary compiled Mesh declarations with the nominal/tuple signature used
// by a quota state transition. Keep the example's policy deliberately small:
// the test is about declaration binding and type checking, not quota math.
const CONTEXT_POLICY: &str = r#"pub struct ProjectLimits do
  bytes_per_second :: Int
  burst_bytes :: Int
  daily_bytes :: Int
end

pub struct ProjectState do
  credit :: Int
  monotonic_ns :: Int
  utc_day :: Int
  used_bytes :: Int
end

pub struct QuotaTime do
  unix_ms :: Int
  monotonic_ns :: Int
end

pub type QuotaDecision do
  Admitted
  RateLimited(retry_after_seconds :: Int)
  DailyQuotaExceeded(retry_after_seconds :: Int)
end deriving(Eq, Debug)

struct Hidden do
  value :: Int
end

pub struct ExtraText do
  value :: String
end

pub fn helper() -> Int do 1 end
fn hidden() -> Int do 1 end

pub fn assess(limits :: ProjectLimits, state :: ProjectState, now :: QuotaTime, bytes :: Int) -> (ProjectState, QuotaDecision) do
  if bytes > limits.burst_bytes do
    (state, RateLimited(1))
  else
    (ProjectState {
      credit: state.credit,
      monotonic_ns: now.monotonic_ns,
      utc_day: now.unix_ms / 86400000,
      used_bytes: state.used_bytes + bytes
    }, Admitted)
  end
end
"#;

const CONTEXT_IMPORTS: &str = r#"context from IngestQuota import ProjectLimits
context from IngestQuota import ProjectState
context from IngestQuota import QuotaTime
context from IngestQuota import QuotaDecision
from IngestQuota import assess
"#;
const CONTEXT_BODY: &str = r#"
law assess(limits :: ProjectLimits, state :: ProjectState, now :: QuotaTime, bytes :: Int) -> (ProjectState, QuotaDecision) do
  if bytes <= limits.burst_bytes do
    let (day, stamp) = (now.unix_ms / 86400000, now.monotonic_ns)
    return (ProjectState {
      credit: state.credit,
      monotonic_ns: stamp,
      utc_day: day,
      used_bytes: state.used_bytes + bytes
    }, Admitted)
  end
  (state, RateLimited(1))
end
"#;

fn context_fixture(root: &Path) -> String {
    write(root, "ingest_quota.mpl", CONTEXT_POLICY);
    let law = format!("{CONTEXT_IMPORTS}{CONTEXT_BODY}");
    write(root, "laws/transition.law", &law);
    law
}

#[test]
fn contextual_laws_bind_checked_nominals_and_typecheck_without_claiming_proof() {
    let dir = project();
    let root = dir.path();
    let source = context_fixture(root);
    let inventory = read_json(&list(root), true);
    let bound = &inventory["laws"][0];
    assert_eq!(
        bound["target"],
        json!({
            "package": "law-fixture", "module": "IngestQuota", "function": "assess",
            "arity": 4, "signature": "(ProjectLimits, ProjectState, QuotaTime, Int) -> (ProjectState, QuotaDecision)",
        })
    );
    assert_eq!(bound["access"], "public");
    assert_eq!(bound["declaration"]["path"], "ingest_quota.mpl");
    assert_eq!(
        bound["location"]["start"],
        source.find("law assess").unwrap()
    );
    assert!(bound.get("status").is_none());

    // Type checking is not proof lowering. Both backends must refuse even
    // when an authored proof is present, without emitting verified evidence.
    for proof in ["", "proof assess do refl end\n"] {
        write(root, "laws/transition.law", &format!("{source}{proof}"));
        for backend in ["native", "reference"] {
            let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--emit-proof"])
                .arg(root.join("proofs"))
                .output()
                .unwrap();
            let report = read_json(&output, false);
            let law = &report["laws"][0];
            assert_eq!(law["status"], "unverified");
            // This prior fixture contains division (and an expected early
            // return). Neither is added to the model by contextual admission.
            assert!(
                law["reason"]
                    .as_str()
                    .unwrap()
                    .contains("contextual nominal proof-model admission refused"),
                "{law}"
            );
            assert!(
                law["unsupported_at"]["path"] == "laws/transition.law"
                    || law["unsupported_at"]["path"] == "ingest_quota.mpl"
            );
            assert_eq!(diagnostics(&output)[0]["code"], "V0002");
            assert!(law.get("assurance").is_none());
            let evidence = root.join("proofs");
            assert!(!evidence.exists() || fs::read_dir(evidence).unwrap().next().is_none());
        }
    }

    // Separately execute the real Mesh function, with all four nominal types
    // imported in ordinary Mesh source, not hand-built typed MIR fixtures.
    artifacts::ensure_mesh_rt_staticlib();
    let test = "tests/transition.test.mpl";
    write(
        root,
        test,
        r#"from IngestQuota import ProjectLimits, ProjectState, QuotaTime, QuotaDecision, assess

test("compiled nominal state transition") do
  let limits = ProjectLimits { bytes_per_second: 5, burst_bytes: 10, daily_bytes: 100 }
  let state = ProjectState { credit: 10, monotonic_ns: 1, utc_day: 0, used_bytes: 2 }
  let now = QuotaTime { unix_ms: 86400000, monotonic_ns: 3 }
  let (next, decision) = assess(limits, state, now, 4)
  assert_eq(next.used_bytes, 6)
  assert_eq(next.monotonic_ns, 3)
  assert_eq(next.utc_day, 1)
  assert_eq(decision, Admitted)
  let (unchanged, denial) = assess(limits, state, now, 11)
  assert_eq(unchanged.used_bytes, 2)
  assert_eq(denial, RateLimited(1))
end
"#,
    );
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(String::from_utf8_lossy(&tested.stdout).contains("compiled nominal state transition"));
}

#[test]
fn contextual_mir_admission_never_accepts_proof_or_emits_evidence() {
    let dir = project();
    let root = dir.path();
    let implementation = include_str!("fixtures/context/context_admission.mpl");
    let requirement = include_str!("fixtures/context/context_admission.law");
    write(root, "context_admission.mpl", implementation);
    write(root, "laws/context_admission.law", requirement);
    let inventory = read_json(&list(root), true);
    assert_eq!(inventory["laws"][0]["target"]["module"], "ContextAdmission");
    assert_eq!(
        inventory["laws"][0]["target"]["signature"],
        "(Reading, Choice, (Int, Bool)) -> (Reading, Choice, (Int, Bool))"
    );

    // The admission-succeeded diagnostic is positive extraction evidence
    // only. Missing proof and a script explicitly outside the authored
    // refl/Bool cases subset must still report V0002 in both verdict modes.
    // Keep the original independently ordered expectation and all compiled
    // branch/layout checks; it is not a reflexivity example.
    for proof in ["", "proof adjust do exact reading end\n"] {
        write(
            root,
            "laws/context_admission.law",
            &format!("{requirement}{proof}"),
        );
        for backend in ["native", "reference"] {
            let evidence = root.join("proofs");
            let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--verdict", "--emit-proof"])
                .arg(&evidence)
                .output()
                .unwrap();
            let report = read_json(&output, false);
            let law = &report["laws"][0];
            assert_eq!(law["status"], "unverified");
            assert_eq!(
                law["requirement_digest"],
                inventory["laws"][0]["requirement_digest"]
            );
            assert!(
                law["reason"]
                    .as_str()
                    .unwrap()
                    .contains("contextual nominal proof-model admission succeeded"),
                "{law}"
            );
            assert_eq!(diagnostics(&output)[0]["code"], "V0002");
            assert_eq!(law["unsupported_at"]["path"], "laws/context_admission.law");
            assert!(law.get("assurance").is_none());
            assert!(!evidence.exists() || fs::read_dir(evidence).unwrap().next().is_none());
        }
    }

    // Execute the ordinary compiled function on every constructor branch.
    // This is deliberately not a generated MIR fixture or a proof.
    artifacts::ensure_mesh_rt_staticlib();
    let test = "tests/context_admission.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_admission.test.mpl"),
    );
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(String::from_utf8_lossy(&tested.stdout)
        .contains("compiled contextual products and each sum tag"));
}

#[test]
fn contextual_authored_reference_proofs_and_compiled_results() {
    // The authoritative reference lane provides the pinned Lean and
    // ConLeche. Do not silently substitute native evidence.
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    write(
        root,
        "context_authored.mpl",
        include_str!("fixtures/context/context_authored.mpl"),
    );
    let test = "tests/context_authored.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_authored.test.mpl"),
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    let stdout = String::from_utf8_lossy(&tested.stdout);
    assert!(stdout.contains("compiled authored contextual products and each sum tag"));
    assert!(stdout.contains("compiled private contextual Bool cases"));

    let source = "laws/context_authored.law";
    let adjust = include_str!("fixtures/context/context_authored_adjust.law");
    let choose = include_str!("fixtures/context/context_authored_choose.law");
    let verify = |evidence: &Path, verdict: bool| {
        let mut command = on_cli("verify", root);
        command
            .args(["--json", "--emit-proof"])
            .arg(evidence)
            .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
        if verdict {
            command.arg("--verdict");
        }
        command.output().unwrap()
    };
    for (name, law, access) in [("adjust", adjust, "public"), ("choose", choose, "private")] {
        write(root, source, law);
        let inventory = read_json(&list(root), true);
        let ordinary = root.join(format!(".{name}-reference"));
        let verdict = root.join(format!(".{name}-reference-verdict"));
        for (directory, independent) in [(&ordinary, false), (&verdict, true)] {
            let result = read_json(&verify(directory, independent), true);
            let law = &result["laws"][0];
            assert_eq!(law["status"], "verified");
            assert_eq!(law["access"], access);
            assert_eq!(
                law["requirement_digest"],
                inventory["laws"][0]["requirement_digest"]
            );
            let extensions: std::collections::BTreeSet<_> = fs::read_dir(directory)
                .unwrap()
                .map(|entry| {
                    entry
                        .unwrap()
                        .path()
                        .extension()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned()
                })
                .collect();
            assert_eq!(
                extensions,
                if independent {
                    ["lean".to_owned(), "ndjson".to_owned()].into()
                } else {
                    ["lean".to_owned()].into()
                }
            );
        }
    }

    // Ordinary well-typed changes, not malformed MIR or proof artifacts.
    // Each differs in exactly one aspect of the returned aggregate.
    for (name, from, to) in [
        ("field", "ready: r.ready", "ready: !r.ready"),
        ("payload", "Count(original)", "Count(original + 1)"),
        ("tag", "}, Waiting, values)", "}, Count(r.amount), values)"),
        ("tuple", "(original, r.ready)", "(original + 1, r.ready)"),
    ] {
        assert!(adjust.contains(from));
        write(root, source, &adjust.replacen(from, to, 1));
        assert_eq!(read_json(&list(root), true)["laws"][0]["access"], "public");
        for independent in [false, true] {
            let evidence = root.join(format!(".wrong-{name}-{independent}"));
            let output = verify(&evidence, independent);
            let result = read_json(&output, false);
            let law = &result["laws"][0];
            assert_eq!(law["status"], "unverified");
            assert_eq!(diagnostics(&output)[0]["code"], "V0301");
            assert!(law.get("assurance").is_none());
            assert!(!evidence.exists());
        }
    }

    // False proof of the original conditional and a wrong Bool branch
    // both reach the kernel (not the unsupported-model guard).
    let bad_refl = choose.replace(
        "cases enabled do
    false -> refl
    true -> refl
  end",
        "refl",
    );
    let bad_branch = choose.replace("Flag(active)", "Flag(!active)");
    for (i, law) in [bad_refl, bad_branch].iter().enumerate() {
        write(root, source, law);
        read_json(&list(root), true);
        let evidence = root.join(format!(".wrong-choose-{i}"));
        let output = verify(&evidence, true);
        assert_eq!(read_json(&output, false)["laws"][0]["status"], "unverified");
        assert_eq!(diagnostics(&output)[0]["code"], "V0301");
        assert!(!evidence.exists());
    }

    let missing = choose.split("proof choose").next().unwrap();
    let unsupported = format!(
        "{missing}proof choose do exact enabled end
"
    );
    let non_bool = choose.replace("cases enabled", "cases values");
    let list_intermediate = choose.replace(
        "    Flag(active)",
        "    let discarded = [1, 2]\n    Flag(active)",
    );
    for (i, (law, reason)) in [
        (missing, "an authored proof is required"),
        (unsupported.as_str(), "only authored refl and Bool cases"),
        (
            non_bool.as_str(),
            "cases requires an available Bool parameter",
        ),
        (
            list_intermediate.as_str(),
            "term outside the total concrete model subset",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        write(root, source, law);
        read_json(&list(root), true);
        let evidence = root.join(format!(".unsupported-choose-{i}"));
        let output = verify(&evidence, true);
        let result = read_json(&output, false);
        assert_eq!(result["laws"][0]["status"], "unverified");
        assert_eq!(diagnostics(&output)[0]["code"], "V0002");
        assert!(result["laws"][0]["reason"]
            .as_str()
            .unwrap()
            .contains(reason));
        assert!(result["laws"][0].get("assurance").is_none());
        assert!(!evidence.exists());
    }

    // The complete admitted model includes implementation helpers, even
    // when their results normalize to a parameter. A List intermediate
    // in such a helper is outside this proof slice.
    write(root, source, choose);
    let implementation = include_str!("fixtures/context/context_authored.mpl")
        .replace("    Count(n)\n", "    Count(payload(n))\n");
    write(
        root,
        "context_authored.mpl",
        &format!("{implementation}\nfn payload(n :: Int) -> Int = n\n"),
    );
    let evidence = root.join(".helper-good");
    read_json(&verify(&evidence, true), true);
    write(
        root,
        "context_authored.mpl",
        &format!(
            "{implementation}\nfn payload(n :: Int) -> Int do\n  let discarded = [n]\n  n\nend\n"
        ),
    );
    let evidence = root.join(".helper-list");
    let output = verify(&evidence, true);
    let result = read_json(&output, false);
    assert_eq!(diagnostics(&output)[0]["code"], "V0002");
    assert!(result["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("term outside the total concrete model subset"));
    assert!(!evidence.exists());
}

#[test]
fn contextual_nested_reference_cases_and_export_no_clobber() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    write(
        root,
        "context_nested.mpl",
        include_str!("fixtures/context/context_nested.mpl"),
    );
    let test = "tests/context_nested.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_nested.test.mpl"),
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(
        String::from_utf8_lossy(&tested.stdout).contains("compiled nested contextual Bool cases")
    );

    let source = "laws/context_nested.law";
    let law = include_str!("fixtures/context/context_nested.law");
    write(root, source, law);
    let inventory = read_json(&list(root), true);
    let verify = |directory: &Path, verdict: bool| {
        let mut command = on_cli("verify", root);
        command
            .args(["--json", "--emit-proof"])
            .arg(directory)
            .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
        if verdict {
            command.arg("--verdict");
        }
        command.output().unwrap()
    };
    let directory = root.join(".nested-reference");
    let independent = root.join(".nested-reference-verdict");
    for (evidence, verdict) in [(&directory, false), (&independent, true)] {
        let result = read_json(&verify(evidence, verdict), true);
        assert_eq!(result["laws"][0]["status"], "verified");
        assert_eq!(
            result["laws"][0]["requirement_digest"],
            inventory["laws"][0]["requirement_digest"]
        );
        let extensions: std::collections::BTreeSet<_> = fs::read_dir(evidence)
            .unwrap()
            .map(|entry| {
                entry
                    .unwrap()
                    .path()
                    .extension()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            extensions,
            if verdict {
                ["lean".to_owned(), "ndjson".to_owned()].into()
            } else {
                ["lean".to_owned()].into()
            }
        );
    }

    // A repeated split is outside the authored cases subset.
    write(root, source, &law.replacen("cases left", "cases right", 1));
    read_json(&list(root), true);
    for verdict in [false, true] {
        let evidence = root.join(format!(".repeated-{verdict}"));
        let output = verify(&evidence, verdict);
        let result = read_json(&output, false);
        assert_eq!(result["laws"][0]["status"], "unverified");
        assert_eq!(diagnostics(&output)[0]["code"], "V0002");
        assert!(result["laws"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("cases requires an available Bool parameter"));
        assert!(result["laws"][0].get("assurance").is_none());
        assert!(!evidence.exists());
    }

    // Export is idempotent, but must not replace an occupied output path.
    write(root, source, law);
    let path = fs::read_dir(&directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let bytes = fs::read(&path).unwrap();
    read_json(&verify(&directory, false), true);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let occupied = b"existing local file\n".to_vec();
    fs::write(&path, &occupied).unwrap();
    let result = read_json(&verify(&directory, false), false);
    assert_eq!(result["laws"][0]["status"], "unverified");
    assert!(result["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof artifact differs"));
    assert!(result["laws"][0].get("assurance").is_none());
    assert_eq!(fs::read(&path).unwrap(), occupied);
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
}

const PREMISE_IMPL: &str = include_str!("fixtures/context/context_premise.mpl");
const PREMISE_AGGREGATE: &str = include_str!("fixtures/context/context_premise_select.law");
const PREMISE_SCALAR: &str = include_str!("fixtures/context/context_premise_scalar.law");
const PREMISE_LAW: &str = "laws/context_premise.law";

fn premise_project(law: &str) -> tempfile::TempDir {
    let dir = project();
    write(dir.path(), "context_premise.mpl", PREMISE_IMPL);
    write(dir.path(), PREMISE_LAW, law);
    dir
}

#[test]
fn contextual_premise_reference_proofs_and_compiled_results() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = premise_project(PREMISE_AGGREGATE);
    let root = dir.path();
    let test = "tests/context_premise.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_premise.test.mpl"),
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    let stdout = String::from_utf8_lossy(&tested.stdout);
    assert!(stdout.contains("compiled conditional aggregate roots"));
    assert!(stdout.contains("compiled conditional scalar roots"));

    let verify = |evidence: &Path, verdict: bool| {
        let mut command = on_cli("verify", root);
        command
            .args(["--json", "--emit-proof"])
            .arg(evidence)
            .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
        if verdict {
            command.arg("--verdict");
        }
        command.output().unwrap()
    };
    for (name, law) in [("aggregate", PREMISE_AGGREGATE), ("scalar", PREMISE_SCALAR)] {
        write(root, PREMISE_LAW, law);
        let inventory = read_json(&list(root), true);
        for independent in [false, true] {
            let directory = root.join(format!(".{name}-{independent}"));
            let result = read_json(&verify(&directory, independent), true);
            assert_eq!(result["laws"][0]["status"], "verified");
            assert_eq!(
                result["laws"][0]["requirement_digest"],
                inventory["laws"][0]["requirement_digest"]
            );
            let extensions: std::collections::BTreeSet<_> = fs::read_dir(&directory)
                .unwrap()
                .map(|e| {
                    e.unwrap()
                        .path()
                        .extension()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned()
                })
                .collect();
            assert_eq!(
                extensions,
                if independent {
                    ["lean".to_owned(), "ndjson".to_owned()].into()
                } else {
                    ["lean".to_owned()].into()
                }
            );
            let lean = fs::read_dir(&directory)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "lean"))
                .unwrap();
            let source = fs::read_to_string(lean).unwrap();
            assert!(source.contains(" = true → mesh_actual"));
            assert!(source.contains("have impossible : false = true := h"));
        }
    }
    for (i, (law, implementation)) in [
        (
            PREMISE_AGGREGATE.replace("Count(reading.amount)", "Count(reading.amount + 1)"),
            PREMISE_IMPL.to_owned(),
        ),
        (
            PREMISE_AGGREGATE.replace("true -> refl", "true -> premise_false"),
            PREMISE_IMPL.to_owned(),
        ),
        (
            PREMISE_AGGREGATE.to_owned(),
            PREMISE_IMPL.replacen("  else\n    false\n  end", "  else\n    true\n  end", 1),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        write(root, PREMISE_LAW, &law);
        write(root, "context_premise.mpl", &implementation);
        read_json(&list(root), true);
        for independent in [false, true] {
            let directory = root.join(format!(".bad-{i}-{independent}"));
            let output = verify(&directory, independent);
            let result = read_json(&output, false);
            assert_eq!(result["laws"][0]["status"], "unverified");
            assert!(result["laws"][0].get("assurance").is_none());
            assert_eq!(diagnostics(&output)[0]["code"], "V0301");
            assert!(!directory.exists());
        }
    }
    write(root, "context_premise.mpl", PREMISE_IMPL);
    for (i, law) in [
        PREMISE_AGGREGATE
            .split("proof select")
            .next()
            .unwrap()
            .to_owned(),
        PREMISE_AGGREGATE.replace("premise select from ContextPremise import eligible\n", ""),
    ]
    .into_iter()
    .enumerate()
    {
        write(root, PREMISE_LAW, &law);
        let directory = root.join(format!(".missing-{i}"));
        let output = verify(&directory, true);
        assert_eq!(read_json(&output, false)["laws"][0]["status"], "unverified");
        assert_eq!(diagnostics(&output)[0]["code"], "V0002");
        assert!(!directory.exists());
    }
}

#[test]
fn contextual_premise_binding_and_totality_refusals() {
    let dir = premise_project(PREMISE_AGGREGATE);
    let root = dir.path();
    read_json(&list(root), true);
    let refused = |output: &Output, code: &str, message: &str, line: u64| {
        assert!(
            !output.status.success(),
            "{}",
            artifacts::command_output_text(output)
        );
        let [diagnostic] = &diagnostics(output)[..] else {
            panic!("{}", artifacts::command_output_text(output));
        };
        assert_eq!(diagnostic["code"], code, "{diagnostic}");
        assert_eq!(diagnostic["severity"], "error", "{diagnostic}");
        assert_eq!(diagnostic["message"], message, "{diagnostic}");
        assert!(
            Path::new(diagnostic["file"].as_str().unwrap()).ends_with(PREMISE_LAW),
            "{diagnostic}"
        );
        assert_eq!(diagnostic["line"], line, "{diagnostic}");
        assert_eq!(diagnostic["col"], 1, "{diagnostic}");
    };
    let selection = "premise select from ContextPremise import eligible";
    for (law, message, line) in [
        (
            PREMISE_AGGREGATE.replace(
                selection,
                "premise other from ContextPremise import eligible",
            ),
            "Premise must select a unique law in this file: `other`",
            4,
        ),
        (
            PREMISE_AGGREGATE.replace(selection, &format!("{selection}\n{selection}")),
            "Duplicate premise for `select`",
            5,
        ),
        (
            PREMISE_AGGREGATE.replace(selection, "premise select from Policy import eligible"),
            "Invalid premise `Policy.eligible`: expected the target's own importable package module",
            4,
        ),
        (
            PREMISE_AGGREGATE.replace(
                selection,
                "premise select from ContextPremise import missing",
            ),
            "Invalid premise `ContextPremise.missing`: missing ordinary declaration",
            4,
        ),
        (
            PREMISE_AGGREGATE.replace(
                selection,
                "premise select from ContextPremise import eligible_scalar",
            ),
            "Invalid premise `ContextPremise.eligible_scalar`: expected the exact target parameter vector and public Bool result",
            4,
        ),
        (
            PREMISE_AGGREGATE.replace(
                selection,
                "premise select from ContextPremise import select",
            ),
            "Invalid premise `ContextPremise.select`: expected a distinct, public, concrete ordinary function",
            4,
        ),
        (
            PREMISE_AGGREGATE.replace("from ContextPremise import select\n", ""),
            "Missing target import for `select`",
            5,
        ),
    ] {
        write(root, PREMISE_LAW, &law);
        refused(&list(root), "V0101", message, line);
    }
    write(root, PREMISE_LAW, PREMISE_AGGREGATE);
    write(
        root,
        "context_premise.mpl",
        &PREMISE_IMPL.replace("pub fn eligible(", "fn eligible("),
    );
    refused(
        &list(root),
        "V0101",
        "Invalid premise `ContextPremise.eligible`: expected a distinct, public, concrete ordinary function",
        4,
    );
    write(root, "context_premise.mpl", PREMISE_IMPL);

    // Same arity is not enough: checked positional types and Bool result
    // must agree, and selection of an overloaded predicate is refused.
    let candidates = format!(
        "{PREMISE_IMPL}\n
pub fn wrong_order(reading :: Reading, enabled :: Bool, approved :: Bool) -> Bool = enabled
pub fn wrong_result(enabled :: Bool, reading :: Reading, approved :: Bool) -> Int = reading.amount
pub fn overloaded(enabled :: Bool, reading :: Reading, approved :: Bool) -> Bool = enabled
pub fn overloaded(enabled :: Bool) -> Bool = enabled
"
    );
    write(root, "context_premise.mpl", &candidates);
    for (predicate, reason) in [
        (
            "wrong_order",
            "expected the exact target parameter vector and public Bool result",
        ),
        (
            "wrong_result",
            "expected the exact target parameter vector and public Bool result",
        ),
        (
            "overloaded",
            "expected a distinct, public, concrete ordinary function",
        ),
    ] {
        write(
            root,
            PREMISE_LAW,
            &PREMISE_AGGREGATE.replace("import eligible", &format!("import {predicate}")),
        );
        refused(
            &list(root),
            "V0101",
            &format!("Invalid premise `ContextPremise.{predicate}`: {reason}"),
            4,
        );
    }
    let ambiguous = format!("{PREMISE_AGGREGATE}\nlaw select() -> Int do 0 end\n");
    write(root, PREMISE_LAW, &ambiguous);
    refused(
        &list(root),
        "V0101",
        "Premise must select a unique law in this file: `select`",
        4,
    );
    write(root, PREMISE_LAW, PREMISE_AGGREGATE);
    write(root, "context_premise.mpl", PREMISE_IMPL);

    // A well-typed but nonlocal call (even a discarded initializer) cannot
    // contribute to a declaration-only predicate identity.
    write(
        root,
        "other.mpl",
        "pub fn nonnegative(n :: Int) -> Bool = n >= 0\n",
    );
    let imported = format!("from Other import nonnegative\n{PREMISE_IMPL}");
    for (i, implementation) in [
        imported.replace("amount >= 0", "nonnegative(amount)"),
        imported.replace(
            "let amount = reading.amount",
            "let discarded = nonnegative(reading.amount)\n      let amount = reading.amount",
        ),
        PREMISE_IMPL.replace("amount >= 0", "amount / 1 >= 0"),
    ]
    .into_iter()
    .enumerate()
    {
        write(root, "context_premise.mpl", &implementation);
        let message = "Checked premise source refused: predicate must be a total call-free expression over its own parameters and lexical locals";
        refused(&list(root), "V0002", message, 4);
        let evidence = root.join(format!(".nonlocal-{i}"));
        let output = on_cli("verify", root)
            .args(["--json", "--verdict", "--emit-proof"])
            .arg(&evidence)
            .output()
            .unwrap();
        refused(&output, "V0002", message, 4);
        assert!(!evidence.exists());
    }
}

#[test]
fn contextual_premise_preservation_keeps_unconditional_identity() {
    let dir = premise_project(PREMISE_AGGREGATE);
    let root = dir.path();
    // The original pair-root digest path is unchanged when a compiled
    // predicate exists but is not selected, including when its body changes.
    let plain =
        PREMISE_AGGREGATE.replace("premise select from ContextPremise import eligible\n", "");
    write(root, PREMISE_LAW, &plain);
    let old = read_json(&list(root), true);
    write(
        root,
        "context_premise.mpl",
        &PREMISE_IMPL.replace("amount >= 0", "amount >= 1"),
    );
    let changed = read_json(&list(root), true);
    assert_eq!(
        old["laws"][0]["requirement_digest"],
        changed["laws"][0]["requirement_digest"]
    );
    write(root, "context_premise.mpl", PREMISE_IMPL);
    write(root, PREMISE_LAW, PREMISE_AGGREGATE);
    let conditional = read_json(&list(root), true);
    assert_eq!(old["laws"][0]["target"], conditional["laws"][0]["target"]);
    assert_ne!(
        old["laws"][0]["requirement_digest"],
        conditional["laws"][0]["requirement_digest"]
    );
    write(
        root,
        "context_premise.mpl",
        &PREMISE_IMPL.replace("amount >= 0", "amount  >=  0"),
    );
    let trivia = read_json(&list(root), true);
    assert_eq!(
        conditional["laws"][0]["requirement_digest"],
        trivia["laws"][0]["requirement_digest"]
    );
    write(root, "context_premise.mpl", PREMISE_IMPL);
    let baseline = root.join(".unconditional-baseline.json");
    fs::write(&baseline, serde_json::to_vec(&old).unwrap()).unwrap();
    let preserve = |baseline: &Path| {
        Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(root)
            .args(["--backend", "native", "--json", "--preserve"])
            .arg(baseline)
            .output()
            .unwrap()
    };
    let output = preserve(&baseline);
    assert_eq!(
        read_json(&output, false)["preservation"]["preserved"],
        false
    );
    let baseline = root.join(".conditional-baseline.json");
    fs::write(&baseline, serde_json::to_vec(&conditional).unwrap()).unwrap();
    write(root, PREMISE_LAW, &plain);
    let output = preserve(&baseline);
    assert_eq!(
        read_json(&output, false)["preservation"]["preserved"],
        false
    );
}

#[test]
fn contextual_laws_refuse_wrong_imports_and_wrong_typed_expected_bodies() {
    let dir = project();
    let root = dir.path();
    let source = context_fixture(root);
    write(
        root,
        "other.mpl",
        "pub struct OtherLimits do\n  burst_bytes :: Int\nend\n",
    );
    for (import, message) in [
        (
            "context from Unknown import ProjectState",
            "unknown checked module",
        ),
        (
            "context from Other import OtherLimits",
            "exact checked layout in its declaring and target modules",
        ),
        (
            "context from IngestQuota import Missing",
            "expected a public struct or sum type",
        ),
        (
            "context from IngestQuota import Hidden",
            "must name public types",
        ),
        (
            "context from IngestQuota import helper",
            "expected a public struct or sum type",
        ),
        (
            "context from IngestQuota import ProjectLimits",
            "duplicate context import",
        ),
    ] {
        write(root, "laws/transition.law", &format!("{import}\n{source}"));
        fails(&list(root), message);
    }

    // An explicit context import must not bring the whole module into scope.
    for bad in [
        source.replace("context from IngestQuota import QuotaTime\n", ""),
        source.replace("credit: state.credit", "credit: true"),
        source.replace("credit: state.credit", "credit: hidden()"),
        source.replace("credit: state.credit", "credit: helper()"),
        source.replace("RateLimited(1)", "RateLimited(false)"),
    ] {
        write(root, "laws/transition.law", &bad);
        fails(&list(root), "Invalid law body");
    }

    let wrong_field = source.replace("credit: state.credit", "credit: true");
    write(root, "laws/transition.law", &wrong_field);
    let output = list(root);
    let line = wrong_field
        .lines()
        .position(|line| line.contains("credit: true"))
        .unwrap()
        + 1;
    let diagnostic = &diagnostics(&output)[0];
    assert!(
        spans(diagnostic)
            .iter()
            .any(|(found, _, _)| *found == line as u64),
        "{diagnostic}"
    );

    let wrong_signature = format!("{CONTEXT_IMPORTS}law assess(limits :: ProjectLimits, state :: ProjectState, now :: QuotaTime, bytes :: Bool) -> (ProjectState, QuotaDecision) do (state, Admitted) end\n");
    write(root, "laws/transition.law", &wrong_signature);
    let output = list(root);
    fails(&output, "does not match the concrete target");
    assert_eq!(diagnostics(&output)[0]["code"], "V0102");

    let private_target = source.replace("import assess", "import private assess");
    write(root, "laws/transition.law", &private_target);
    fails(&list(root), "is public; remove `private`");

    write(root, "laws/transition.law", &source);
    write(
        root,
        "other.mpl",
        "pub struct ProjectState do\n  used_bytes :: Int\nend\n",
    );
    let duplicate = list(root);
    fails(&duplicate, "E0102");
    let [diagnostic] = &diagnostics(&duplicate)[..] else {
        panic!("{}", artifacts::command_output_text(&duplicate));
    };
    assert_eq!(diagnostic["code"], "E0102");
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(
        diagnostic["message"],
        "`ProjectState` is defined in more than one module"
    );
    let locations = diagnostic["spans"].as_array().unwrap();
    assert_eq!(locations.len(), 2);
    for (file, line, label) in [
        ("ingest_quota.mpl", 7, "struct in `IngestQuota`"),
        ("other.mpl", 1, "struct in `Other`"),
    ] {
        assert!(
            locations.iter().any(|span| {
                span["file"].as_str().unwrap().ends_with(file)
                    && span["line"] == line
                    && span["col"] == 12
                    && span["label"] == label
            }),
            "{diagnostic}"
        );
    }

    // Identical non-indexed definitions can share a checked layout, but
    // context imports still require a unique nominal declaration owner.
    write(
        root,
        "other.mpl",
        r#"pub struct ProjectState do
  credit :: Int
  monotonic_ns :: Int
  utc_day :: Int
  used_bytes :: Int
end
"#,
    );
    let ambiguity = list(root);
    fails(&ambiguity, "ambiguous nominal declaration name");
    let [diagnostic] = &diagnostics(&ambiguity)[..] else {
        panic!("{}", artifacts::command_output_text(&ambiguity));
    };
    assert_eq!(diagnostic["code"], "V0101");
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(
        diagnostic["message"],
        "Invalid context import `IngestQuota.ProjectState`: ambiguous nominal declaration name in the checked project"
    );
    assert!(diagnostic["file"]
        .as_str()
        .unwrap()
        .ends_with("laws/transition.law"));
    assert_eq!(diagnostic["line"], 2);
    assert_eq!(diagnostic["col"], 1);
}

const CONTEXT_TEXT: &str = include_str!("fixtures/context/context_text.mpl");
const CONTEXT_TEXT_LAW: &str = include_str!("fixtures/context/context_text.law");
const CONTEXT_ARCHIVE_LAW: &str = include_str!("fixtures/context/context_archive.law");
const CONTEXT_RESULT_LAW: &str = include_str!("fixtures/context/context_result.law");

#[test]
fn contextual_data_types_bind_before_the_explicit_model_boundary() {
    let dir = project();
    let root = dir.path();
    write(root, "context_text.mpl", CONTEXT_TEXT);
    let path = "laws/context_text.law";
    for (law, function, signature, reason) in [
        (
            CONTEXT_TEXT_LAW,
            "email_content",
            "(String) -> Result<EmailContent, String>",
            "checked signature type `String`",
        ),
        (
            CONTEXT_ARCHIVE_LAW,
            "archive",
            "(Archive) -> Archive",
            "checked field `ContextText.Archive.bytes` of type `Bytes`",
        ),
        (
            CONTEXT_RESULT_LAW,
            "status",
            "(Bool) -> Result<Marker, Bool>",
            "checked signature type `Result<Marker, Bool>`",
        ),
    ] {
        write(root, path, law);
        let listed = list(root);
        let inventory = read_json(&listed, true);
        let bound = &inventory["laws"][0];
        assert_eq!(
            bound["target"],
            json!({
                "package": "law-fixture", "module": "ContextText", "function": function,
                "arity": 1, "signature": signature,
            })
        );
        assert_eq!(bound["access"], "public");
        assert_eq!(bound["declaration"]["path"], "context_text.mpl");
        assert!(bound.get("status").is_none());
        let baseline = root.join(".baseline.json");
        fs::write(&baseline, listed.stdout).unwrap();
        for backend in ["native", "reference"] {
            for independent in [false, true] {
                let evidence = root.join(".unsupported-proof");
                let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
                command
                    .arg("verify")
                    .arg(root)
                    .args(["--backend", backend, "--json", "--preserve"])
                    .arg(&baseline)
                    .arg("--emit-proof")
                    .arg(&evidence)
                    .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
                    .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
                if independent {
                    command.arg("--verdict");
                }
                let output = command.output().unwrap();
                let report = read_json(&output, false);
                let refusal = &report["laws"][0];
                for key in ["target", "access", "declaration", "requirement_digest"] {
                    assert_eq!(refusal[key], bound[key]);
                }
                assert_eq!(refusal["status"], "unverified");
                assert!(
                    refusal["reason"].as_str().unwrap().contains(reason),
                    "{refusal}"
                );
                assert_eq!(refusal["unsupported_at"]["path"], path);
                assert!(refusal.get("assurance").is_none());
                assert_eq!(report["preservation"]["preserved"], true);
                assert_eq!(diagnostics(&output)[0]["code"], "V0003");
                assert!(!evidence.exists());

                // An authored proof remains unverified, not pending.
                write(
                    root,
                    path,
                    &format!("{law}\nproof {function} do refl end\n"),
                );
                let with_proof = command.output().unwrap();
                let report = read_json(&with_proof, false);
                assert_eq!(
                    report["laws"][0]["requirement_digest"],
                    bound["requirement_digest"]
                );
                assert_eq!(report["laws"][0]["status"], "unverified");
                assert_eq!(diagnostics(&with_proof)[0]["code"], "V0002");
                assert!(!evidence.exists());
                write(root, path, law);
            }
        }
    }

    // Nested selected data names are checked independent of import order.
    write(root, path, CONTEXT_ARCHIVE_LAW);
    let original = read_json(&list(root), true);
    let reordered = CONTEXT_ARCHIVE_LAW.replace(
        "context from ContextText import Archive\ncontext from ContextText import EmailContent",
        "context from ContextText import EmailContent\ncontext from ContextText import Archive",
    );
    write(root, path, &reordered);
    assert_eq!(
        read_json(&list(root), true)["laws"][0]["requirement_digest"],
        original["laws"][0]["requirement_digest"]
    );

    // The compiled implementation remains an ordinary executable contract.
    let test = "tests/context_text.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_text.test.mpl"),
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    let stdout = String::from_utf8_lossy(&tested.stdout);
    assert!(
        stdout.contains("compiled contextual String and Result"),
        "{stdout}"
    );
    assert!(
        stdout.contains("compiled contextual collection and Result fields"),
        "{stdout}"
    );
}

#[test]
fn contextual_actual_email_content_binds_and_refuses_without_evidence() {
    let directory = project();
    let root = directory.path();
    write(
        root,
        "email_template.mpl",
        include_str!("fixtures/context/actual_email/email_template.mpl"),
    );
    let path = "laws/email_content.law";
    write(
        root,
        path,
        include_str!("fixtures/context/actual_email/email_content.law"),
    );
    let output = list(root);
    let inventory = read_json(&output, true);
    let bound = &inventory["laws"][0];
    assert_eq!(
        bound["target"],
        json!({
            "package": "law-fixture", "module": "EmailTemplate", "function": "email_content",
            "arity": 1, "signature": "(String) -> Result<EmailContent, String>",
        })
    );
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, output.stdout).unwrap();
    for backend in ["native", "reference"] {
        for independent in [false, true] {
            let evidence = root.join(".proofs");
            let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
            command
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--preserve"])
                .arg(&baseline)
                .arg("--emit-proof")
                .arg(&evidence)
                .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
                .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
            if independent {
                command.arg("--verdict");
            }
            let output = command.output().unwrap();
            let report = read_json(&output, false);
            let refusal = &report["laws"][0];
            assert_eq!(refusal["status"], "unverified");
            for key in ["target", "access", "declaration", "requirement_digest"] {
                assert_eq!(refusal[key], bound[key]);
            }
            assert!(
                refusal["reason"]
                    .as_str()
                    .unwrap()
                    .contains("checked signature type `String`"),
                "{refusal}"
            );
            assert_eq!(diagnostics(&output)[0]["code"], "V0003");
            assert_eq!(report["preservation"]["preserved"], true);
            assert!(refusal.get("assurance").is_none());
            assert!(!evidence.exists());
        }
    }
}

const OBJECT_PATH_LAW: &str = include_str!("fixtures/context/actual_objectstore/object_path.law");
const CACHE_LAWS: &str = include_str!("fixtures/context/actual_retry_cache/cache.law");

fn assert_semantic_model_boundary(root: &Path, path: &str, law: &str, target: &str) {
    assert_semantic_model_boundary_with_reason(
        root,
        path,
        law,
        target,
        "contextual proof model does not support checked",
    )
}

fn assert_semantic_model_boundary_with_reason(
    root: &Path,
    path: &str,
    law: &str,
    target: &str,
    reason: &str,
) {
    write(root, path, law);
    let listed = list(root);
    let inventory = read_json(&listed, true);
    let bound = &inventory["laws"][0];
    assert_eq!(bound["target"]["function"], target);
    let baseline = root.join(".semantic-baseline.json");
    fs::write(&baseline, listed.stdout).unwrap();
    for backend in ["native", "reference"] {
        for independent in [false, true] {
            let evidence = root.join(".semantic-proof");
            let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
            command
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--preserve"])
                .arg(&baseline)
                .arg("--emit-proof")
                .arg(&evidence)
                .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
                .env("MESH_VERIFY_Z3", root.join("unavailable-solver"));
            if independent {
                command.arg("--verdict");
            }
            let output = command.output().unwrap();
            let report = read_json(&output, false);
            let refused = &report["laws"][0];
            assert_eq!(refused["status"], "unverified");
            for key in ["target", "access", "declaration", "requirement_digest"] {
                assert_eq!(refused[key], bound[key]);
            }
            assert!(
                refused["reason"].as_str().unwrap().contains(reason),
                "{refused}"
            );
            assert_eq!(report["preservation"]["preserved"], true);
            assert_eq!(diagnostics(&output)[0]["code"], "V0003");
            assert!(refused.get("assurance").is_none());
            assert!(!evidence.exists());

            // A proof written against an unsupported domain is not pending
            // and must never acquire evidence or be reclassified as V0003.
            write(root, path, &format!("{law}\nproof {target} do refl end\n"));
            let rejected = command.output().unwrap();
            let report = read_json(&rejected, false);
            assert_eq!(
                report["laws"][0]["requirement_digest"],
                bound["requirement_digest"]
            );
            assert_eq!(diagnostics(&rejected)[0]["code"], "V0002");
            assert!(!evidence.exists());
            write(root, path, law);
        }
    }
}

#[test]
fn contextual_actual_objectstore_requires_exact_cross_module_selections() {
    let directory = project();
    let root = directory.path();
    for (file, source) in [
        (
            "listing.mpl",
            include_str!("fixtures/context/actual_objectstore/listing.mpl"),
        ),
        (
            "object_store.mpl",
            include_str!("fixtures/context/actual_objectstore/object_store.mpl"),
        ),
        (
            "sig_v4.mpl",
            include_str!("fixtures/context/actual_objectstore/sig_v4.mpl"),
        ),
        (
            "stream_fence.mpl",
            include_str!("fixtures/context/actual_objectstore/stream_fence.mpl"),
        ),
    ] {
        write(root, file, source);
    }
    let path = "laws/objectstore.law";
    // The original actual law is missing one explicit selection; it must
    // remain V0101. Only adding that context line is necessary to try it.
    write(root, path, OBJECT_PATH_LAW);
    let output = list(root);
    fails(
        &output,
        "field `scope` has unbound or inadmissible type SigningScope",
    );
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");
    let scope = format!("context from SigV4 import SigningScope\n{OBJECT_PATH_LAW}");
    assert_semantic_model_boundary(root, path, &scope, "object_path");

    for (law, target) in [
        (
            include_str!("fixtures/context/actual_objectstore/requests.law"),
            "valid_metadata",
        ),
        (
            include_str!("fixtures/context/actual_objectstore/request_conditions.law"),
            "conditional_header",
        ),
        (
            include_str!("fixtures/context/actual_objectstore/slot_signed_metadata.law"),
            "signed_metadata",
        ),
    ] {
        assert_semantic_model_boundary(root, path, law, target);
    }

    // Moving the imported name to the target module is not selecting its
    // owner, despite the same checked short name being visible there.
    let wrong = scope.replace(
        "context from SigV4 import SigningScope",
        "context from ObjectStore import SigningScope",
    );
    write(root, path, &wrong);
    let output = list(root);
    fails(&output, "declared in the selected module");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");

    write(root, path, &scope);
    let identity = read_json(&list(root), true);
    let reordered = format!(
        "context from ObjectStore import ObjectStore\ncontext from SigV4 import SigningScope\n{}",
        OBJECT_PATH_LAW.split_once('\n').unwrap().1
    );
    write(root, path, &reordered);
    assert_eq!(
        read_json(&list(root), true)["laws"][0]["requirement_digest"],
        identity["laws"][0]["requirement_digest"]
    );

    // A second declaration of a nominal name is never treated as a
    // selected owner simply because its layout happens to be identical.
    write(
        root,
        "other_scope.mpl",
        "pub struct SigningScope do\n  host :: String\n  region :: String\n  access_key :: String\nend\n",
    );
    let ambiguous = list(root);
    assert!(!ambiguous.status.success());
    assert!(diagnostics(&ambiguous)
        .iter()
        .all(|diagnostic| diagnostic["code"] != "V0003"));
}

#[test]
fn contextual_actual_retry_cache_checks_queue_without_exposing_helpers() {
    let directory = project();
    let root = directory.path();
    write(
        root,
        "sdk_retry_cache.mpl",
        include_str!("fixtures/context/actual_retry_cache/sdk_retry_cache.mpl"),
    );
    let path = "laws/cache.law";

    let lookup = CACHE_LAWS
        .split_once("# Specify the post-state")
        .unwrap()
        .0
        .replace("from SdkRetryCache import record_write_result\n", "")
        .replace("from SdkRetryCache import remember_confirmation\n", "");
    // Exact implementation and unchanged recently_confirmed law body.
    assert_semantic_model_boundary(root, path, &lookup, "recently_confirmed");

    // Removing a nominal element selection from Queue<Confirmation> is
    // still a binding error, not an opaque pointer-shaped limitation.
    write(
        root,
        path,
        &lookup.replace("context from SdkRetryCache import Confirmation\n", ""),
    );
    let missing = list(root);
    fails(&missing, "field `order` has unbound or inadmissible type");
    assert_eq!(diagnostics(&missing)[0]["code"], "V0101");

    // The production multi-law file also names helpers that the isolated
    // expected body cannot see. The Queue change cannot conceal these.
    write(root, path, CACHE_LAWS);
    let malformed = list(root);
    fails(&malformed, "Invalid law body");
    assert!(diagnostics(&malformed)
        .iter()
        .all(|diagnostic| diagnostic["code"] != "V0003"));

    let remember = format!(
        "context from SdkRetryCache import Confirmation\ncontext from SdkRetryCache import SdkRetryCache\nfrom SdkRetryCache import remember_confirmation\nlaw remember_confirmation{}",
        CACHE_LAWS
            .split_once("law remember_confirmation")
            .unwrap()
            .1
    );
    write(root, path, &remember);
    let malformed = list(root);
    fails(&malformed, "Invalid law body");
    assert!(diagnostics(&malformed)
        .iter()
        .all(|diagnostic| diagnostic["code"] != "V0003"));
}

#[test]
fn contextual_actual_parser_requires_both_dependency_selection_and_private_helper() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for (path, source) in [
        (
            "parser/mesh.toml",
            include_str!("fixtures/context/actual_parser/parser/mesh.toml"),
        ),
        (
            "parser/main.mpl",
            include_str!("fixtures/context/actual_parser/parser/main.mpl"),
        ),
        (
            "parser/parser.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser.mpl"),
        ),
        (
            "parser/parser_runtime/address.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/address.mpl"),
        ),
        (
            "parser/parser_runtime/cursor.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/cursor.mpl"),
        ),
        (
            "parser/parser_runtime/result_json.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/result_json.mpl"),
        ),
        (
            "parser/parser_runtime/scan.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/scan.mpl"),
        ),
        (
            "parser/parser_runtime/timestamp.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/timestamp.mpl"),
        ),
        (
            "parser/parser_runtime/transform.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/transform.mpl"),
        ),
        (
            "parser/parser_runtime/value.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/value.mpl"),
        ),
        (
            "record/mesh.toml",
            include_str!("fixtures/context/actual_parser/record/mesh.toml"),
        ),
        (
            "record/record.mpl",
            include_str!("fixtures/context/actual_parser/record/record.mpl"),
        ),
        (
            "record/record_json.mpl",
            include_str!("fixtures/context/actual_parser/record/record_json.mpl"),
        ),
    ] {
        write(root, path, source);
    }
    let parser = root.join("parser");
    let path = "laws/parser.law";
    let unix = include_str!("fixtures/context/actual_parser/pending/unix_integer.law");
    write(&parser, path, unix);
    // The real FieldValue's Float field is admitted, but JsonValue must
    // also be explicitly selected. The original law remains unchanged.
    let unresolved = list(&parser);
    fails(
        &unresolved,
        "field `JsonField.0` has unbound or inadmissible type",
    );
    assert_eq!(diagnostics(&unresolved)[0]["code"], "V0101");

    // Add only the missing explicit context selection to the exact law.
    // This exercises the real helper and recursively closed dependency
    // layout together, not an altered or surrogate expected body.
    let selected = format!("context from RecordJson import JsonValue\n{unix}");
    assert_semantic_model_boundary(&parser, path, &selected, "unix_integer");

    for (bad, reason, code) in [
        (
            selected.replace(
                "from ParserRuntime.Transform import private int_value\n",
                "",
            ),
            "undefined variable `int_value`",
            "E0004",
        ),
        (
            selected.replace("import private int_value", "import private bool_value"),
            "undefined variable `int_value`",
            "E0004",
        ),
        (
            selected.replace(
                "from ParserRuntime.Transform import private int_value",
                "from RecordJson import private is_number",
            ),
            "target's own importable same-package module",
            "V0101",
        ),
        (
            selected.replace("context from RecordJson import JsonValue\n", ""),
            "field `JsonField.0` has unbound or inadmissible type",
            "V0101",
        ),
    ] {
        write(&parser, path, &bad);
        let unresolved = list(&parser);
        fails(&unresolved, reason);
        let errors = diagnostics(&unresolved);
        assert_eq!(errors[0]["code"], code);
        assert!(errors.iter().all(|d| d["code"] != "V0003"));
    }

    // Keep the dependency owner's independent semantic-only probe as a
    // separate context-only regression; it is not the unix_integer law.
    write(&parser, "dependency_probe.mpl",
        "from ParserRuntime.Transform import FieldValue\nfrom RecordJson import JsonValue\npub fn keep(value :: FieldValue) -> FieldValue = value\n");
    let probe = "context from ParserRuntime.Transform import FieldValue\ncontext from RecordJson import JsonValue\nfrom DependencyProbe import keep\nlaw keep(value :: FieldValue) -> FieldValue do value end\n";
    assert_semantic_model_boundary(&parser, path, probe, "keep");

    // The same full parser package also exercises the exact helper-only law.
    assert_semantic_model_boundary_with_reason(
        &parser,
        path,
        include_str!("fixtures/context/actual_parser/pending/seconds_milliseconds.law"),
        "seconds_milliseconds",
        "Private helper law proof model does not support checked signature type",
    );
}

#[test]
fn contextual_actual_matcher_direct_path_scan_input_laws() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for (path, source) in [
        (
            "matcher/hole_classes.mpl",
            include_str!("fixtures/context/actual_matcher_dependency/matcher/hole_classes.mpl"),
        ),
        (
            "matcher/match_time.mpl",
            include_str!("fixtures/context/actual_matcher_dependency/matcher/match_time.mpl"),
        ),
        (
            "matcher/match_tokens.mpl",
            include_str!("fixtures/context/actual_matcher_dependency/matcher/match_tokens.mpl"),
        ),
        (
            "matcher/matcher.mpl",
            include_str!("fixtures/context/actual_matcher_dependency/matcher/matcher.mpl"),
        ),
        (
            "matcher/mesh.toml",
            include_str!("fixtures/context/actual_matcher_dependency/matcher/mesh.toml"),
        ),
        (
            "parser/main.mpl",
            include_str!("fixtures/context/actual_parser/parser/main.mpl"),
        ),
        (
            "parser/mesh.toml",
            include_str!("fixtures/context/actual_matcher_dependency/parser/mesh.toml"),
        ),
        (
            "parser/parser.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser.mpl"),
        ),
        (
            "parser/parser_runtime/address.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/address.mpl"),
        ),
        (
            "parser/parser_runtime/cursor.mpl",
            include_str!(
                "fixtures/context/actual_matcher_dependency/parser/parser_runtime/cursor.mpl"
            ),
        ),
        (
            "parser/parser_runtime/result_json.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/result_json.mpl"),
        ),
        (
            "parser/parser_runtime/scan.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/scan.mpl"),
        ),
        (
            "parser/parser_runtime/timestamp.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/timestamp.mpl"),
        ),
        (
            "parser/parser_runtime/transform.mpl",
            include_str!(
                "fixtures/context/actual_matcher_dependency/parser/parser_runtime/transform.mpl"
            ),
        ),
        (
            "parser/parser_runtime/value.mpl",
            include_str!(
                "fixtures/context/actual_matcher_dependency/parser/parser_runtime/value.mpl"
            ),
        ),
        (
            "record/mesh.toml",
            include_str!("fixtures/context/actual_parser/record/mesh.toml"),
        ),
        (
            "record/record.mpl",
            include_str!("fixtures/context/actual_parser/record/record.mpl"),
        ),
        (
            "record/record_json.mpl",
            include_str!("fixtures/context/actual_parser/record/record_json.mpl"),
        ),
    ] {
        write(root, path, source);
    }
    let matcher = root.join("matcher");
    let path = "laws/provisional/scan.law";
    for (target, law) in [
        (
            "collect_block",
            include_str!(
                "fixtures/context/actual_matcher_dependency/law_fixtures/collect_block.law"
            ),
        ),
        (
            "collect_tokens",
            include_str!(
                "fixtures/context/actual_matcher_dependency/law_fixtures/collect_tokens.law"
            ),
        ),
        (
            "next_token",
            include_str!("fixtures/context/actual_matcher_dependency/law_fixtures/next_token.law"),
        ),
        (
            "scan_end",
            include_str!("fixtures/context/actual_matcher_dependency/law_fixtures/scan_end.law"),
        ),
        (
            "separator_width",
            include_str!(
                "fixtures/context/actual_matcher_dependency/law_fixtures/separator_width.law"
            ),
        ),
        (
            "skip_separators",
            include_str!(
                "fixtures/context/actual_matcher_dependency/law_fixtures/skip_separators.law"
            ),
        ),
        (
            "tokenize",
            include_str!("fixtures/context/actual_matcher_dependency/law_fixtures/tokenize.law"),
        ),
    ] {
        assert_semantic_model_boundary(&matcher, path, law, target);
    }
}

#[test]
fn contextual_actual_registry_public_dependency_closure_does_not_import_private_parser_layouts_or_helpers(
) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for (path, source) in [
        (
            "parser/main.mpl",
            include_str!("fixtures/context/actual_parser/parser/main.mpl"),
        ),
        (
            "parser/mesh.toml",
            include_str!("fixtures/context/actual_parser/parser/mesh.toml"),
        ),
        (
            "parser/parser.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser.mpl"),
        ),
        (
            "parser/parser_runtime/address.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/address.mpl"),
        ),
        (
            "parser/parser_runtime/cursor.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/cursor.mpl"),
        ),
        (
            "parser/parser_runtime/result_json.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/result_json.mpl"),
        ),
        (
            "parser/parser_runtime/scan.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/scan.mpl"),
        ),
        (
            "parser/parser_runtime/timestamp.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/timestamp.mpl"),
        ),
        (
            "parser/parser_runtime/transform.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/transform.mpl"),
        ),
        (
            "parser/parser_runtime/value.mpl",
            include_str!("fixtures/context/actual_parser/parser/parser_runtime/value.mpl"),
        ),
        (
            "parser_sql/mesh.toml",
            include_str!("fixtures/context/actual_registry_dependency/parser_sql/mesh.toml"),
        ),
        (
            "parser_sql/parser_sql/json_sql.mpl",
            include_str!(
                "fixtures/context/actual_registry_dependency/parser_sql/parser_sql/json_sql.mpl"
            ),
        ),
        (
            "parser_sql/parser_sql/text_sql.mpl",
            include_str!(
                "fixtures/context/actual_registry_dependency/parser_sql/parser_sql/text_sql.mpl"
            ),
        ),
        (
            "parser_sql/parser_sql/time_sql.mpl",
            include_str!(
                "fixtures/context/actual_registry_dependency/parser_sql/parser_sql/time_sql.mpl"
            ),
        ),
        (
            "parser_sql/parser_sql/values_sql.mpl",
            include_str!(
                "fixtures/context/actual_registry_dependency/parser_sql/parser_sql/values_sql.mpl"
            ),
        ),
        (
            "parser_sql/parser_sql.mpl",
            include_str!("fixtures/context/actual_registry_dependency/parser_sql/parser_sql.mpl"),
        ),
        (
            "record/mesh.toml",
            include_str!("fixtures/context/actual_parser/record/mesh.toml"),
        ),
        (
            "record/record.mpl",
            include_str!("fixtures/context/actual_parser/record/record.mpl"),
        ),
        (
            "record/record_json.mpl",
            include_str!("fixtures/context/actual_parser/record/record_json.mpl"),
        ),
        (
            "registry/mesh.toml",
            include_str!("fixtures/context/actual_registry_dependency/registry/mesh.toml"),
        ),
        (
            "registry/parser_check.mpl",
            include_str!("fixtures/context/actual_registry_dependency/registry/parser_check.mpl"),
        ),
        (
            "registry/parser_draft.mpl",
            include_str!("fixtures/context/actual_registry_dependency/registry/parser_draft.mpl"),
        ),
        (
            "registry/parser_result.mpl",
            include_str!("fixtures/context/actual_registry_dependency/registry/parser_result.mpl"),
        ),
        (
            "registry/publish.mpl",
            include_str!("fixtures/context/actual_registry_dependency/registry/publish.mpl"),
        ),
    ] {
        write(root, path, source);
    }
    let registry = root.join("registry");
    let path = "laws/registry.law";
    let draft = include_str!("fixtures/context/actual_registry_dependency/law_fixtures/draft.law");
    let gate = include_str!("fixtures/context/actual_registry_dependency/law_fixtures/gate.law");
    write(&registry, path, gate);
    let output = list(&registry);
    fails(&output, "single law without premises");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");

    // The exact gate file is multi-target with a private helper selection.
    // Removing only that header retains the independent closure control,
    // before any expected-body binding; no law body or source is edited.
    let gate_without_helper = gate.replace("from ParserCheck import private check_mesh\n", "");
    for law in [draft, gate_without_helper.as_str()] {
        write(&registry, path, law);
        let output = list(&registry);
        fails(&output, "field `mesh` has unbound or inadmissible type");
        assert_eq!(diagnostics(&output)[0]["code"], "V0101");
    }
    // Selecting the public ParserSpec and all direct public children of
    // ParserDraft still cannot admit its private external layout.
    let selected = format!("context from Parser import ParserSpec\ncontext from ParserDraft import DraftTest\ncontext from RecordJson import JsonValue\n{draft}");
    write(&registry, path, &selected);
    let output = list(&registry);
    fails(&output, "unbound or inadmissible type List<Field>");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");
    write(
        &registry,
        path,
        &format!("context from Parser import Field\n{selected}"),
    );
    let output = list(&registry);
    fails(&output, "must name public types");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");

    let typed_results =
        include_str!("fixtures/context/actual_registry_dependency/law_fixtures/typed_results.law");
    write(&registry, path, typed_results);
    let output = list(&registry);
    fails(&output, "single law without premises");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");

    // Preserve R2's exact unresolved-helper diagnostic control independently
    // of the new, intentional multi-target selection guard.
    let typed_without_helpers = typed_results
        .replace("from ParserResult import private decimal_parts\n", "")
        .replace("from ParserResult import private has_bits\n", "");
    for (law, target, helper) in [
        (
            include_str!("fixtures/context/actual_registry_dependency/law_fixtures/projection.law"),
            "ParserCheck.compare_projection",
            "string_property",
        ),
        (
            typed_without_helpers.as_str(),
            "ParserResult.same_number",
            "decimal_parts",
        ),
    ] {
        write(&registry, path, law);
        let output = list(&registry);
        let reason = format!("Invalid law body for `{target}`: undefined variable `{helper}`");
        fails(&output, &reason);
        let errors = diagnostics(&output);
        assert_eq!(errors[0]["code"], "E0004");
        assert!(errors[0]["message"].as_str().unwrap().contains(&reason));
        assert!(errors
            .iter()
            .all(|diagnostic| diagnostic["code"] != "V0003"));
    }

    // The public SQL/Json types themselves are closed and come from two
    // directly declared roots (record is also discovered transitively).
    write(&registry, "dependency_probe.mpl",
        "from ParserSql import CompiledParser, SqlField\nfrom RecordJson import JsonValue\npub fn keep(plan :: CompiledParser, value :: JsonValue) -> JsonValue = value\n");
    let probe = "context from ParserSql import CompiledParser\ncontext from ParserSql import SqlField\ncontext from RecordJson import JsonValue\nfrom DependencyProbe import keep\nlaw keep(plan :: CompiledParser, value :: JsonValue) -> JsonValue do value end\n";
    assert_semantic_model_boundary(&registry, path, probe, "keep");
}

#[test]
fn contextual_dependency_digest_is_portable_and_binds_package_edge_and_layout() {
    let source = "pub type Value do\n  Empty\n  Children(List<(String, Value)>)\nend\n";
    let target_source = "from Data import Value\npub fn keep(value :: Value) -> Value = value\n";
    let app_manifest = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n";
    let law = "context from Data import Value\nfrom Target import keep\nlaw keep(value :: Value) -> Value do value end\n";
    let setup = |root: &Path, dep_path: &str, version: &str| {
        let app = root.join("app");
        let dep = root.join(dep_path);
        write(
            &app,
            "mesh.toml",
            &format!("{app_manifest}\n[dependencies]\ndata = {{ path = \"../{dep_path}\" }}\n"),
        );
        write(
            &dep,
            "mesh.toml",
            &format!("[package]\nname = \"data\"\nversion = \"{version}\"\n"),
        );
        write(&dep, "data.mpl", source);
        write(&app, "target.mpl", target_source);
        write(&app, "laws/keep.law", law);
        app
    };
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let app = setup(first.path(), "dep", "1.0.0");
    let relocated = setup(second.path(), "dep", "1.0.0");
    let entry = |root: &Path| read_json(&list(root), true)["laws"][0].clone();
    let original = entry(&app);
    let relocated_entry = entry(&relocated);
    assert_eq!(original["target"], relocated_entry["target"]);
    assert_eq!(
        original["requirement_digest"],
        relocated_entry["requirement_digest"]
    );

    let changed = setup(second.path(), "dep", "1.0.1");
    let changed_entry = entry(&changed);
    assert_eq!(original["target"], changed_entry["target"]);
    assert_ne!(
        original["requirement_digest"],
        changed_entry["requirement_digest"]
    );
    let retargeted = setup(second.path(), "other_dep", "1.0.0");
    let external = entry(&retargeted);
    assert_eq!(original["target"], external["target"]);
    assert_ne!(
        original["requirement_digest"],
        external["requirement_digest"]
    );

    // Isolate declaring-package ownership. The target package manifest
    // identity, target module/signature/declaration, actual body, expected
    // body and nominal source all stay unchanged; only the manifest edge
    // is removed and the byte-identical Data declaration becomes local.
    write(&retargeted, "mesh.toml", app_manifest);
    write(&retargeted, "data.mpl", source);
    assert_eq!(
        fs::read_to_string(retargeted.join("target.mpl")).unwrap(),
        target_source
    );
    assert_eq!(
        fs::read_to_string(retargeted.join("laws/keep.law")).unwrap(),
        law
    );
    assert_eq!(
        fs::read(retargeted.join("data.mpl")).unwrap(),
        fs::read(second.path().join("other_dep/data.mpl")).unwrap()
    );
    let local = entry(&retargeted);
    assert_eq!(external["target"], local["target"]);
    assert_eq!(external["declaration"], local["declaration"]);
    assert_ne!(external["requirement_digest"], local["requirement_digest"]);

    // An actual checked type of the same short name and same ABI layout
    // cannot be imported from a module that merely uses the declaration.
    write(
        &app,
        "laws/keep.law",
        &law.replace("context from Data", "context from Target"),
    );
    let output = list(&app);
    fails(&output, "declared in the selected module");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");

    // Manifest-name mismatch is not source ownership, even with the same
    // exact checked ordinary type and source module.
    write(
        &first.path().join("dep"),
        "mesh.toml",
        "[package]\nname = \"renamed\"\nversion = \"1.0.0\"\n",
    );
    write(&app, "laws/keep.law", law);
    let output = list(&app);
    fails(&output, "unique direct-declared-path dependency owner");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");
}

#[test]
fn contextual_dependency_scope_rejects_unselected_private_and_unauthorized_owners() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let app = root.join("app");
    let dep = root.join("data");
    let data_manifest = "[package]\nname = \"data\"\nversion = \"1.0.0\"\n";
    let app_manifest = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n";
    let declare = |dependencies: &str| {
        write(
            &app,
            "mesh.toml",
            &format!("{app_manifest}\n[dependencies]\n{dependencies}"),
        )
    };
    write(&dep, "mesh.toml", data_manifest);
    write(&dep, "data.mpl",
        "pub type PublicValue do\n  More(List<ChildValue>)\nend\ntype ChildValue do\n  Child(Int)\nend\n");
    write(
        &app,
        "target.mpl",
        "from Data import PublicValue\npub fn keep(value :: PublicValue) -> PublicValue = value\n",
    );
    let law = "context from Data import PublicValue\nfrom Target import keep\nlaw keep(value :: PublicValue) -> PublicValue do value end\n";
    let path = "laws/keep.law";
    declare("data = { path = \"../data\" }\n");
    write(&app, path, law);
    let missing = list(&app);
    fails(&missing, "unbound or inadmissible type List<ChildValue>");
    assert_eq!(diagnostics(&missing)[0]["code"], "V0101");
    write(
        &app,
        path,
        &format!("context from Data import ChildValue\n{law}"),
    );
    let private = list(&app);
    fails(&private, "must name public types");
    assert_eq!(diagnostics(&private)[0]["code"], "V0101");

    // Public recursive type and exact ordinary import, but only a
    // transitive manifest edge: presence in the checked graph is not enough.
    let public = "pub type PublicValue do\n  More(List<PublicValue>)\nend\n";
    write(&dep, "data.mpl", public);
    write(&root.join("bridge"), "mesh.toml", "[package]\nname = \"bridge\"\nversion = \"1.0.0\"\n[dependencies]\ndata = { path = \"../data\" }\n");
    write(
        &root.join("bridge"),
        "bridge.mpl",
        "pub fn marker() -> Int = 1\n",
    );
    declare("bridge = { path = \"../bridge\" }\n");
    write(&app, path, law);
    let transitive = list(&app);
    fails(&transitive, "unique direct-declared-path dependency owner");
    assert_eq!(diagnostics(&transitive)[0]["code"], "V0101");

    // Duplicate direct edges to the same root do not establish one owner.
    declare("alias = { path = \"../data\" }\ndata = { path = \"../data\" }\n");
    let ambiguous = list(&app);
    fails(&ambiguous, "unique direct-declared-path dependency owner");
    assert_eq!(diagnostics(&ambiguous)[0]["code"], "V0101");

    // An installed but undeclared source module is also not authority.
    declare("");
    let installed = app.join(".mesh/packages/data@1.0.0");
    write(&installed, "mesh.toml", data_manifest);
    write(&installed, "data.mpl", public);
    let unauthorized = list(&app);
    fails(
        &unauthorized,
        "unique direct-declared-path dependency owner",
    );
    assert_eq!(diagnostics(&unauthorized)[0]["code"], "V0101");

    // Declaring a path to the exact installed package root is not enough:
    // both discovery origins must remain visible to contextual authority.
    declare("data = { path = \".mesh/packages/data@1.0.0\" }\n");
    let mixed = list(&app);
    fails(&mixed, "unique direct-declared-path dependency owner");
    assert_eq!(diagnostics(&mixed)[0]["code"], "V0101");

    // Even distinct package and module names cannot make ordinary short
    // nominal identity ambiguous. Never pick one based on the law's
    // apparent module spelling if another declaration has the same name.
    fs::remove_dir_all(&installed).unwrap();
    write(
        &root.join("other"),
        "mesh.toml",
        "[package]\nname = \"other\"\nversion = \"1.0.0\"\n",
    );
    write(&root.join("other"), "other.mpl", public);
    declare("data = { path = \"../data\" }\nother = { path = \"../other\" }\n");
    let ambiguous = list(&app);
    assert!(!ambiguous.status.success());
    assert!(diagnostics(&ambiguous)
        .iter()
        .all(|diagnostic| diagnostic["code"] != "V0003"));
}

#[test]
fn contextual_data_model_refusal_cannot_hide_binding_or_type_errors() {
    let dir = project();
    let root = dir.path();
    write(root, "context_text.mpl", CONTEXT_TEXT);
    let path = "laws/context_text.law";
    let cases = [
        (
            CONTEXT_TEXT_LAW.replace("body: \"body\"", "body: 7"),
            "Invalid law body",
        ),
        (
            CONTEXT_TEXT_LAW.replace("body: \"body\"", "body: missing()"),
            "Invalid law body",
        ),
        (
            CONTEXT_TEXT_LAW
                .replace("Result<EmailContent, String>", "Result<EmailContent, Bool>")
                .replace("Err(\"empty subject\")", "Err(false)"),
            "does not match the concrete target",
        ),
        (
            CONTEXT_TEXT_LAW.replace("import EmailContent", "import Missing"),
            "expected a public struct or sum type",
        ),
        (
            format!("context from ContextText import EmailContent\n{CONTEXT_TEXT_LAW}"),
            "duplicate context import",
        ),
        (
            CONTEXT_ARCHIVE_LAW.replace("context from ContextText import EmailContent\n", ""),
            "field `latest` has unbound or inadmissible type",
        ),
    ];
    for (law, reason) in cases {
        write(root, path, &law);
        for backend in ["native", "reference"] {
            let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--verdict"])
                .output()
                .unwrap();
            fails(&output, reason);
            assert!(diagnostics(&output).iter().all(|d| d["code"] != "V0003"));
            assert!(output.stdout.is_empty());
        }
    }
    write(root, path, CONTEXT_TEXT_LAW);
    write(
        root,
        "context_text.mpl",
        &CONTEXT_TEXT.replace("body: \"body\"", "body: true"),
    );
    let malformed = list(root);
    assert!(!malformed.status.success());
    assert!(malformed.stdout.is_empty());
    assert!(diagnostics(&malformed).iter().all(|d| d["code"] != "V0003"));
    write(root, "context_text.mpl", CONTEXT_TEXT);

    write(
        root,
        "other.mpl",
        "pub struct EmailContent do\n  subject :: String\n  body :: String\nend\n",
    );
    let ambiguous = list(root);
    fails(&ambiguous, "ambiguous nominal declaration name");
    assert_eq!(diagnostics(&ambiguous)[0]["code"], "V0101");
}

#[test]
fn contextual_digest_binds_checked_layout_without_changing_legacy_scalar_requirements() {
    let dir = project();
    let root = dir.path();
    write(root, "laws/retry.law", RETRY_LAW);
    let initial = list(root);
    let scalar = read_json(&initial, true)["laws"][0].clone();
    let baseline = root.join(".scalar-baseline.json");
    fs::write(&baseline, initial.stdout).unwrap();

    let source = context_fixture(root);
    let mixed = read_json(&list(root), true);
    let nominal = &mixed["laws"][0];
    assert_eq!(mixed["laws"][1], scalar);
    let reversed = CONTEXT_IMPORTS.lines().rev().collect::<Vec<_>>().join("\n");
    write(
        root,
        "laws/transition.law",
        &format!("{reversed}\n{CONTEXT_BODY}"),
    );
    let reordered = read_json(&list(root), true);
    assert_eq!(
        reordered["laws"][0]["requirement_digest"],
        nominal["requirement_digest"]
    );
    assert_eq!(reordered["laws"][1], scalar);

    // A new constructor changes the checked declaration, but neither the
    // target signature nor the expected expression mentions that variant.
    write(root, "laws/transition.law", &source);
    write(
        root,
        "ingest_quota.mpl",
        &CONTEXT_POLICY.replace("  Admitted\n", "  Admitted\n  Paused\n"),
    );
    let changed = read_json(&list(root), true);
    assert_eq!(changed["laws"][0]["target"], nominal["target"]);
    assert_ne!(
        changed["laws"][0]["requirement_digest"],
        nominal["requirement_digest"]
    );
    assert_eq!(changed["laws"][1], scalar);

    let report = read_json(
        &Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(root)
            .args(["--backend", "native", "--json", "--preserve"])
            .arg(&baseline)
            .output()
            .unwrap(),
        false,
    );
    assert_eq!(report["preservation"]["preserved"], true);
    assert_eq!(report["laws"][0]["status"], "unverified");
    assert_eq!(report["laws"][1]["status"], "verified");
    assert_eq!(
        report["laws"][1]["requirement_digest"],
        scalar["requirement_digest"]
    );

    // Even if a scalar body's syntax and signature are unchanged, an
    // explicit context is part of the requirement and cannot be erased
    // to reach the legacy scalar proof path.
    write(
        root,
        "policy.mpl",
        &format!("{POLICY}\npub struct Marker do\n  value :: Int\nend\n"),
    );
    write(
        root,
        "laws/retry.law",
        &format!("context from Policy import Marker\n{RETRY_LAW}"),
    );
    let contextual_scalar = read_json(&list(root), true);
    assert_eq!(contextual_scalar["laws"][1]["target"], scalar["target"]);
    assert_ne!(
        contextual_scalar["laws"][1]["requirement_digest"],
        scalar["requirement_digest"]
    );
    let report = read_json(
        &Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(root)
            .args(["--backend", "native", "--json", "--preserve"])
            .arg(&baseline)
            .output()
            .unwrap(),
        false,
    );
    assert_eq!(report["preservation"]["preserved"], false);
    assert_eq!(report["laws"][1]["status"], "unverified");
}

#[test]
fn a_named_proof_must_identify_one_overload_in_its_file() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        "pub fn pick(x :: Int) -> Int = x\npub fn pick(x :: Int, y :: Int) -> Int = y\n",
    );
    let import = "from Policy import pick";
    let unary = "law pick(x :: Int) -> Int do x end";
    let binary = "law pick(x :: Int, y :: Int) -> Int do y end";
    let proof = "proof pick do refl end";
    for (first, second) in [(unary, binary), (binary, unary)] {
        write(
            root,
            "both.law",
            &format!("{import}\n{first}\n{second}\n{proof}\n"),
        );
        fails(&list(root), "Ambiguous proof for `pick`");
    }
    write(root, "both.law", &format!("{import}\n{unary}\n{binary}\n"));
    assert_eq!(
        read_json(&list(root), true)["laws"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    write(root, "both.law", &format!("{import}\n{unary}\n"));
    write(
        root,
        "binary.law",
        &format!("{import}\n{binary}\n{proof}\n"),
    );
    let report = read_json(&list(root), true);
    assert_eq!(report["laws"][1]["target"]["arity"], 2);
    assert_eq!(report["laws"][1]["proof_location"]["path"], "binary.law");
}

#[test]
fn rejects_malformed_roots_and_does_not_follow_symlinks() {
    let dir = project();
    let root = dir.path();
    write(root, "law/retry.law", RETRY_LAW);
    write(root, "nested/mesh.toml", MANIFEST);
    for (roots, reason) in [
        (vec![], "at least one directory"),
        (vec![""], "package-relative path"),
        (vec!["law/../law"], "inside the package"),
        (vec!["/law"], "inside the package"),
        (vec!["C:\\law"], "package-relative path"),
        (vec![".mesh"], "hidden paths"),
        (vec!["target"], "build output"),
        (vec!["nested"], "nested packages"),
        (vec!["missing"], "could not be opened"),
        (vec!["law/retry.law"], "expected a directory"),
    ] {
        configure(root, &roots);
        fails(&list(root), reason);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("law"), root.join("alias")).unwrap();
        configure(root, &["alias"]);
        fails(&list(root), "symbolic link");
    }
}

#[test]
fn dotted_imports_build_in_either_order_and_list_both_checked_targets() {
    let dir = project();
    let root = dir.path();
    write(root, "a/policy.mpl", "pub fn first() -> Int do 111 end\n");
    write(root, "b/policy.mpl", "pub fn second() -> Int do 222 end\n");
    write(
        root,
        "laws/both.law",
        concat!(
            "from B.Policy import second\nfrom A.Policy import first\n",
            "law first() -> Int do 111 end\n",
            "law second() -> Int do 222 end\n",
        ),
    );

    let inventory = read_json(&list(root), true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_eq!(laws[0]["target"]["module"], "A.Policy");
    assert_eq!(laws[1]["target"]["module"], "B.Policy");

    artifacts::ensure_mesh_rt_staticlib();
    for imports in [
        "from A.Policy import first\nfrom B.Policy import second",
        "from B.Policy import second\nfrom A.Policy import first",
        "from B.Policy import second\nimport A.Policy",
    ] {
        let first_call = if imports.contains("import A.Policy") {
            "Policy.first()"
        } else {
            "first()"
        };
        write(
            root,
            "main.mpl",
            &format!("{imports}\nfn main() do println(\"#{{{first_call}}}:#{{second()}}\") end\n"),
        );
        let binary = compile(root);
        let out = Command::new(binary).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            artifacts::command_output_text(&out)
        );
        assert_eq!(out.stdout, b"111:222\n");
    }

    write(
        root,
        "main.mpl",
        "from A.Policy import first\nfrom Missing.Policy import second\nfn main() do first() end\n",
    );
    fails(
        &on_cli("build", root).arg("--json").output().unwrap(),
        "E0031",
    );

    write(root, "main.mpl", "fn main() do nil end\n");
    write(
        root,
        "a/duplicate.mpl",
        "pub fn second() -> Int do 333 end\n",
    );
    fails(
        &list(root),
        "public function `second` is defined in more than one module",
    );
}

/// A program that does not lower leaves every law unverified, and its own
/// diagnostic, at its place, says why once.
#[test]
fn a_lowering_failure_is_reported_once_as_itself() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "main.mpl",
        "actor worker() do\n  receive do\n    _ -> ()\n  end\nend\n\nsupervisor Sup do\n  strategy: one_for_one\n  max_restarts: 3\n  max_seconds: 5\n\n  child w do\n    start: fn -> spawn grouped(worker) end\n    restart: permanent\n    shutdown: 5000\n  end\nend\n\nfn main() do\n  let sup = spawn(Sup)\nend\n",
    );
    write(root, "policy.law", RETRY_LAW);
    let out = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_Z3", root.join("unavailable-solver"))
        .output()
        .unwrap();
    let report = read_json(&out, false);
    let laws = report["laws"].as_array().unwrap();
    assert!(!laws.is_empty(), "{report}");
    for law in laws {
        assert_eq!(law["status"], "unverified", "{law}");
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let diagnostics: Vec<Value> = stderr
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect();
    let codes: Vec<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["E0106"], "{stderr}");
    assert!(
        diagnostics[0]["file"]
            .as_str()
            .unwrap()
            .ends_with("main.mpl"),
        "{stderr}"
    );
    assert_eq!(diagnostics[0]["line"], 13, "{stderr}");
}

#[test]
fn rejects_ambiguous_module_names() {
    let dir = project();
    let root = dir.path();
    write(root, "other_rule.mpl", "fn first() -> Bool do true end\n");
    write(root, "other__rule.mpl", "fn second() -> Bool do true end\n");
    write(
        root,
        "law.law",
        "from OtherRule import private first\nlaw first() -> Bool do true end\n",
    );
    let failure = list(root);
    for diagnostic in [
        "Ambiguous module `OtherRule`",
        "other_rule.mpl",
        "other__rule.mpl",
    ] {
        fails(&failure, diagnostic);
    }
}

#[test]
fn private_laws_bind_the_checked_module_with_a_custom_entrypoint() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}entrypoint = \"lib/start.mpl\"\n"),
    );
    write(root, "main.mpl", "fn retry() -> Bool do true end\n");
    write(
        root,
        "lib/start.mpl",
        "fn retry() -> Bool do false end\nfn main() do nil end\n",
    );
    write(
        root,
        "laws/root.law",
        "from Main import private retry\nlaw retry() -> Bool do true end\n",
    );
    write(
        root,
        "laws/entry.law",
        "from Lib.Start import private retry\nlaw retry() -> Bool do false end\n",
    );
    let inventory = read_json(&list(root), true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    for (law, module, source) in [
        (&laws[0], "Lib.Start", "lib/start.mpl"),
        (&laws[1], "Main", "main.mpl"),
    ] {
        assert_eq!(law["access"], "private");
        assert_eq!(law["target"]["module"], module);
        assert_eq!(law["declaration"]["path"], source);
    }
    if pinned_solver_available() {
        let proof = verify(root, true);
        assert!(proof["laws"]
            .as_array()
            .unwrap()
            .iter()
            .all(|law| law["status"] == "verified"));
    }

    write(
        root,
        "laws/root.law",
        "from Main import retry\nlaw retry() -> Bool do true end\n",
    );
    fails(&list(root), "is private");
    fs::remove_file(root.join("laws/root.law")).unwrap();
    for (import, diagnostic) in [
        ("from Main import retry", "E0035"),
        ("from Main import private retry", "P0001"),
    ] {
        write(
            root,
            "lib/start.mpl",
            &format!("{import}\nfn main() do nil end\n"),
        );
        fails(
            &on_cli("build", root).arg("--json").output().unwrap(),
            diagnostic,
        );
    }

    write(root, "lib/start.mpl", "fn main() do nil end\n");
    write(root, "mesh.toml", &format!("{MANIFEST}entrypoint = \"lib/start.mpl\"\n[dependencies]\nother = {{ path = \"deps/other\" }}\n"));
    write(
        root,
        "deps/other/mesh.toml",
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
    );
    write(
        root,
        "deps/other/rules.mpl",
        "fn retry() -> Bool do true end\n",
    );
    write(
        root,
        "laws/entry.law",
        "from Rules import private retry\nlaw retry() -> Bool do true end\n",
    );
    fails(&list(root), "must belong to the selected package");
}

fn compile(root: &Path) -> std::path::PathBuf {
    let binary = root.join(if cfg!(windows) {
        "runner.exe"
    } else {
        "runner"
    });
    let built = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .env("MESH_VERIFY_Z3", root.join("unavailable-solver"))
        .env("MESH_VERIFY_LEAN", root.join("unavailable-kernel"))
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    binary
}

fn budget_passes(root: &Path) {
    let tested = on_cli("test", &root.join("tests/budget.test.mpl"))
        .env("MESH_VERIFY_Z3", root.join("unavailable-solver"))
        .output()
        .unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(String::from_utf8_lossy(&tested.stdout)
        .contains("retry eligibility across HTTP statuses and remaining budgets"));
}

fn verify(root: &Path, success: bool) -> Value {
    read_json(
        &on_cli("verify", root).arg("--json").output().unwrap(),
        success,
    )
}

#[test]
fn proves_retry_and_replays_the_capped_counterexample_on_the_native_program() {
    if !pinned_solver_available() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    write(root, "laws/retry.law", RETRY_LAW);
    write(root, "tests/budget.test.mpl", BUDGET_TEST);

    let baseline = verify(root, true);
    assert_eq!(baseline["laws"][0]["status"], "verified");
    budget_passes(root);

    write(
        root,
        "policy.mpl",
        &POLICY.replace("remaining > 0", "remaining > 0 && remaining <= 8"),
    );
    budget_passes(root);
    let output = on_cli("verify", root).arg("--json").output().unwrap();
    let proof = read_json(&output, false);
    let diagnostics = diagnostics(&output);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["code"], "V0001");
    assert!(diagnostics[0]["file"]
        .as_str()
        .unwrap()
        .ends_with("laws/retry.law"));
    assert!(diagnostics[0]["notes"][0]
        .as_str()
        .unwrap()
        .contains("Counterexample:"));
    let verdict = &proof["laws"][0];
    assert_eq!(verdict["status"], "falsified");
    let status = verdict["inputs"]["status"].as_i64().unwrap();
    let left = verdict["inputs"]["left"].as_i64().unwrap();
    assert!(matches!(status, 429 | 503) && left > 8, "{verdict}");
    assert_eq!(verdict["expected"], true);
    assert_eq!(verdict["actual"], false);

    let expected = RETRY_LAW
        .split_once("\n\n")
        .unwrap()
        .1
        .replacen("law retry", "fn expected", 1);
    write(root, "main.mpl", &format!(
        "from Policy import retry\n{expected}\nfn main() do\n  println(\"#{{expected({status}, {left})}} #{{retry({status}, {left})}}\")\nend\n",
    ));
    let out = Command::new(compile(root)).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        artifacts::command_output_text(&out)
    );
    assert_eq!(out.stdout, b"true false\n");

    write(root, "policy.mpl", POLICY);
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    budget_passes(root);
}

#[test]
fn proves_an_integer_result_and_replays_its_signed_counterexample() {
    if !pinned_solver_available() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        "pub fn charge(credit :: Int) -> Int do credit - 1 end\n",
    );
    write(
        root,
        "laws/charge.law",
        "from Policy import charge\nlaw charge(credit :: Int) -> Int do credit + -1 end\n",
    );
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");

    write(
        root,
        "policy.mpl",
        "pub fn charge(credit :: Int) -> Int do\n  if credit == 10 do\n    -11\n  else\n    credit - 1\n  end\nend\n",
    );
    let report = verify(root, false);
    let verdict = &report["laws"][0];
    assert_eq!(verdict["status"], "falsified");
    assert_eq!(verdict["inputs"], json!({"credit": 10}));
    assert_eq!(verdict["expected"], 9);
    assert_eq!(verdict["actual"], -11);

    write(
        root,
        "main.mpl",
        "from Policy import charge\nfn main() do println(\"#{charge(10)}\") end\n",
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"-11\n");
}

#[test]
fn checks_a_mesh_induction_proof_against_the_compiled_recursive_list_function() {
    let policy = include_str!("fixtures/proofs/flags.mpl");
    let law = include_str!("fixtures/proofs/flags.law");
    let dir = project();
    let root = dir.path();
    write(root, "flags.mpl", policy);
    write(root, "laws/flags.law", law);

    let inventory = read_json(&list(root), true);
    assert_eq!(
        inventory["laws"][0]["proof_location"]["path"],
        "laws/flags.law"
    );
    let absent = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_LEAN", root.join("unavailable-kernel"))
        .output()
        .unwrap();
    let unavailable = read_json(&absent, false);
    assert_eq!(diagnostics(&absent)[0]["code"], "V0202");
    assert_eq!(unavailable["laws"][0]["status"], "unverified");
    assert!(unavailable["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("could not start Lean"));

    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    let artifacts_dir = root.join(".proof-artifacts");
    let emit = || {
        on_cli("verify", root)
            .args(["--json", "--emit-proof"])
            .arg(&artifacts_dir)
            .output()
            .unwrap()
    };
    assert_eq!(read_json(&emit(), true)["laws"][0]["status"], "verified");
    assert_eq!(read_json(&emit(), true)["laws"][0]["status"], "verified");
    let emitted = fs::read_dir(&artifacts_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(emitted.len(), 1);
    let replay = Command::new(std::env::var_os("MESH_VERIFY_LEAN").unwrap())
        .current_dir(&artifacts_dir)
        .arg("--trust=0")
        .arg(emitted[0].file_name().unwrap())
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{}",
        artifacts::command_output_text(&replay)
    );
    assert!(String::from_utf8_lossy(&replay.stdout).contains("does not depend on any axioms"));
    fs::write(&emitted[0], "different file").unwrap();
    assert_eq!(read_json(&emit(), false)["laws"][0]["status"], "unverified");
    assert_eq!(fs::read(&emitted[0]).unwrap(), b"different file");

    write(
        root,
        "main.mpl",
        "from Flags import drop_false_prefix\nfn main() do\n  println(\"#{List.length(drop_false_prefix([]))}\")\n  println(\"#{List.length(drop_false_prefix([false, false]))}\")\n  println(\"#{List.length(drop_false_prefix([false, true, false]))}\")\nend\n",
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"0\n0\n2\n");

    for candidate in [
        policy.replace("        xs\n", "        []\n"),
        policy.replace("drop_false_prefix(tail)", "drop_false_prefix(xs)"),
        policy.replace("  case xs", "  let _ = DateTime.utc_now()\n  case xs"),
    ] {
        write(root, "flags.mpl", &candidate);
        assert_eq!(verify(root, false)["laws"][0]["status"], "unverified");
    }
    write(root, "flags.mpl", policy);
    write(
        root,
        "shadow.mpl",
        "pub fn mesh_list_length() -> Int do 0 end\n",
    );
    let shadowed = verify(root, false);
    assert!(shadowed["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("shadowed runtime symbol `mesh_list_length`"));
    fs::remove_file(root.join("shadow.mpl")).unwrap();

    write(
        root,
        "laws/flags.law",
        &law.replace("exact ih", "exact tail"),
    );
    let rejected = verify(root, false);
    assert_eq!(rejected["laws"][0]["status"], "unverified");
    assert_eq!(
        rejected["laws"][0]["unsupported_at"]["path"],
        "laws/flags.law"
    );

    write(root, "laws/flags.law", law);
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, inventory.to_string()).unwrap();
    let report = on_cli("verify", root)
        .args(["--json", "--preserve"])
        .arg(&baseline)
        .output()
        .unwrap();
    let preserved = read_json(&report, true);
    assert_eq!(preserved["preservation"]["preserved"], true);
    assert_eq!(preserved["laws"][0]["status"], "verified");

    write(root, "main.mpl", "fn main() do nil end\n");
    write(root, "flags.mpl", &policy.replacen("pub ", "", 1));
    write(
        root,
        "laws/flags.law",
        &law.replace(
            "import drop_false_prefix",
            "import private drop_false_prefix",
        ),
    );
    write(
        root,
        "collision.mpl",
        "pub fn Flags__drop_false_prefix(xs :: List<Bool>) -> List<Bool> do [] end\n",
    );
    let collided = verify(root, false);
    assert!(collided["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("ambiguous kernel model implementation symbol"));
}

#[test]
fn proves_recursive_integer_list_append_using_congruence() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let policy = r#"pub fn append_left(xs :: List<Int>, ys :: List<Int>) -> List<Int> do
  case xs do
    [] -> ys
    head :: tail -> List.concat([head], append_left(tail, ys))
  end
end
"#;
    write(root, "sequence.mpl", policy);
    write(
        root,
        "laws/append.law",
        r#"from Sequence import append_left

law append_left(xs :: List<Int>, ys :: List<Int>) -> List<Int> do
  List.concat(xs, ys)
end

proof append_left do
  induction xs do
    [] -> refl
    head :: tail, ih -> congr List.cons(head), ih
  end
end
"#,
    );
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    write(
        root,
        "main.mpl",
        r##"from Sequence import append_left

fn main() do
  for value in append_left([-42, 0], [1]) do
    println("#{value}")
  end
end
"##,
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"-42\n0\n1\n");

    write(
        root,
        "sequence.mpl",
        &policy.replace(
            "List.concat([head], append_left(tail, ys))",
            "append_left(tail, ys)",
        ),
    );
    let rejected = verify(root, false);
    assert_eq!(rejected["laws"][0]["status"], "unverified");
    assert_eq!(
        rejected["laws"][0]["unsupported_at"]["path"],
        "laws/append.law"
    );
}

#[test]
fn checks_generic_induction_quantified_propositions_and_reuses_a_lemma_across_files() {
    let dir = project();
    let root = dir.path();
    let declarations = include_str!("fixtures/proofs/propositions.law");
    write(root, "laws/z-propositions.law", declarations);
    write(root, "laws/a-use.law", "logic\n\ntheorem copying_twice(T :: Type, chain :: Chain<T>) do\n  copy(T, copy(T, chain)) == chain\nend\n\nproof copying_twice do\n  exact Eq.trans(copy_is_identity(T, copy(T, chain)), copy_is_identity(T, chain))\nend\n");

    let inventory = read_json(&list(root), true);
    assert_eq!(inventory["laws"].as_array().unwrap().len(), 4);
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, inventory.to_string()).unwrap();
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let evidence = root.join(".proof-evidence");
    let preserved = |success| {
        read_json(
            &on_cli("verify", root)
                .args(["--json", "--verdict", "--emit-proof"])
                .arg(&evidence)
                .arg("--preserve")
                .arg(&baseline)
                .output()
                .unwrap(),
            success,
        )
    };
    let report = preserved(true);
    assert_eq!(report["preservation"]["preserved"], true);
    assert!(report["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "verified"));
    let extensions = fs::read_dir(&evidence)
        .unwrap()
        .map(|file| {
            file.unwrap()
                .path()
                .extension()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(extensions, ["lean".to_owned(), "ndjson".to_owned()].into());

    fs::rename(
        root.join("laws/z-propositions.law"),
        root.join("laws/0-foundations.law"),
    )
    .unwrap();
    assert_eq!(preserved(true)["preservation"]["preserved"], true);
    write(
        root,
        "laws/0-foundations.law",
        &declarations.replace("Chain.Link(head, copy(T, tail))", "Chain.End()"),
    );
    let rejected = preserved(false);
    assert_eq!(rejected["preservation"]["preserved"], false);
    assert!(rejected["laws"]
        .as_array()
        .unwrap()
        .iter()
        .any(|law| law["status"] == "unverified"));
}

#[test]
fn preserves_the_owner_of_an_unqualified_logic_constructor() {
    let dir = project();
    let root = dir.path();
    let law = r#"logic
theorem a_leaf() do Leaf(1) == Leaf(1) end
proof a_leaf do refl end
inductive ZTree do
  Leaf(value :: Nat)
end
"#;
    write(root, "laws/tree.law", law);
    let initial = read_json(&list(root), true);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    }

    write(
        root,
        "laws/tree.law",
        &law.replace("Leaf(value :: Nat)\n", "Leaf(value :: Nat)\n  Bud()\n"),
    );
    let changed = read_json(&list(root), true);
    assert_ne!(
        initial["laws"][0]["requirement_digest"],
        changed["laws"][0]["requirement_digest"]
    );
}

#[test]
fn checks_named_propositions_about_the_native_implementation_and_integer_overflow() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let policy = "pub fn after_max() -> Int do 9223372036854775807 + 1 end\n";
    write(root, "counter.mpl", policy);
    write(
        root,
        "laws/overflow.law",
        r#"logic
from Counter import after_max

theorem wraps() do after_max() == (0 - 9223372036854775808) end
proof wraps do refl end

theorem signed_order() do after_max() < 0 end
proof signed_order do refl end

theorem natural_order() do (if 0 < 1 do true else false end) == true end
proof natural_order do refl end
"#,
    );
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    write(
        root,
        "main.mpl",
        "from Counter import after_max\nfn main() do println(\"#{after_max()}\") end\n",
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"-9223372036854775808\n");

    write(root, "counter.mpl", &policy.replace("+ 1", "+ 2"));
    let report = verify(root, false);
    assert_eq!(report["laws"][0]["status"], "unverified");
    assert!(report["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn checks_tuple_propositions_against_the_native_layout() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let source = r#"
pub fn select(packet :: (List<List<Int>>, Bool, List<Int>)) -> (Bool, List<Int>, Int) do
  (Tuple.second(packet), Tuple.nth(packet, 2), Tuple.size(packet))
end
"#;
    write(root, "packets.mpl", source);
    write(
        root,
        "laws/packets.law",
        r#"logic
from Packets import select

theorem selects_fields(packet :: Prod<List<List<Int>>, Prod<Bool, List<Int>>>) do
  select(packet) == Prod.mk(Prod.fst(Prod.snd(packet)), Prod.mk(Prod.snd(Prod.snd(packet)), 3))
end
proof selects_fields do refl end
"#,
    );
    let verified = verify(root, true);
    assert_eq!(verified["laws"][0]["status"], "verified");
    write(
        root,
        "main.mpl",
        r##"from Packets import select
fn main() do
  let result = select(([[-9223372036854775807 - 1], []], true, [3, 5]))
  println("#{Tuple.first(result)} #{List.length(Tuple.second(result))} #{Tuple.nth(result, 2)}")
end
"##,
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"true 2 3\n");

    write(
        root,
        "packets.mpl",
        &source.replace("Tuple.size(packet)", "2"),
    );
    let rejected = verify(root, false);
    assert_eq!(rejected["laws"][0]["status"], "unverified");
    assert!(rejected["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn proves_properties_of_compiled_recursive_sums_and_records() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/proofs/packets.mpl");
    write(root, "packets.mpl", source);
    write(
        root,
        "laws/packets.law",
        r#"logic
from Packets import Chain
from Packets import Meter
from Packets import copy_chain
from Packets import meter_value

theorem copies_links(chain :: Chain) do
  copy_chain(chain) == chain
end
proof copies_links do
  induction chain do
    Chain.Empty() -> refl
    Chain.Link(head, tail, ih) ->
      exact congr(fn rest :: Chain -> Chain.Link(head, rest) end, ih)
  end
end

theorem reads_meter(value :: Int, active :: Bool) do
  meter_value(Meter.mk(value, active)) == value
end
proof reads_meter do refl end
"#,
    );
    let inventory = read_json(&list(root), true);
    let checked = read_json(
        &on_cli("verify", root)
            .args(["--json", "--verdict"])
            .output()
            .unwrap(),
        true,
    );
    assert!(checked["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "verified"));

    write(
        root,
        "main.mpl",
        r##"from Packets import Chain, Meter, copy_chain, meter_value
fn main() do
  let meter = Meter { value: -19, active: true }
  let value = case copy_chain(Link(2, Link(3, Empty))) do
    Link(first, Link(second, Empty)) -> first + second
    _ -> 0
  end
  println("#{meter_value(meter)} #{value}")
end
"##,
    );
    let output = Command::new(compile(root)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"-19 5\n");

    write(
        root,
        "packets.mpl",
        &source.replace("Link(head, copy_chain(tail))", "copy_chain(tail)"),
    );
    let rejected = verify(root, false);
    assert_eq!(rejected["laws"][0]["status"], "unverified");
    assert!(rejected["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
    let changed = source
        .replace("  Empty\n", "  Empty\n  Sentinel\n")
        .replace(
            "    Empty -> Empty\n",
            "    Empty -> Empty\n    Sentinel -> Sentinel\n",
        );
    write(root, "packets.mpl", &changed);
    let changed = read_json(&list(root), true);
    assert_ne!(
        inventory["laws"][0]["requirement_digest"],
        changed["laws"][0]["requirement_digest"]
    );
    assert_eq!(
        inventory["laws"][1]["requirement_digest"],
        changed["laws"][1]["requirement_digest"]
    );
}

#[test]
fn verifies_the_requested_generic_specialization_with_a_shared_pointer_abi() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "collections.mpl",
        r#"
pub fn copy<T>(items :: List<T>) -> List<T> do
  case items do
    [] -> []
    head :: tail -> [head] ++ copy(tail)
  end
end
"#,
    );
    let spec = r#"logic
from Collections import copy(List<Int>) -> List<Int>

theorem copies_ints(items :: List<Int>) do copy(items) == items end
proof copies_ints do
  induction items do
    List.nil() -> refl
    List.cons(head, tail, ih) -> exact congr(List.cons(head), ih)
  end
end
"#;
    write(root, "laws/copy.law", spec);
    let before = read_json(&list(root), true);
    assert_eq!(before["laws"].as_array().unwrap().len(), 1);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        assert_eq!(verify(root, true)["laws"][0]["status"], "verified");

        artifacts::ensure_mesh_rt_staticlib();
        write(
            root,
            "main.mpl",
            r##"from Collections import copy
fn main() do
  let ints = copy([1, 4])
  let flags = copy([false, true])
  println("#{List.length(ints)} #{List.length(flags)}")
end
"##,
        );
        let output = Command::new(compile(root)).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            artifacts::command_output_text(&output)
        );
        assert_eq!(output.stdout, b"2 2\n");
        assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    }

    write(
        root,
        "laws/copy.law",
        &spec.replace("-> List<Int>\n", "-> List<Bool>\n"),
    );
    let mismatched = list(root);
    fails(&mismatched, "not an instance of its checked declaration");
    assert_eq!(diagnostics(&mismatched)[0]["code"], "V0102");
}

#[test]
fn replays_indexed_data_dependent_pairs_and_impossible_propositions() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    let source = r#"logic
inductive Vector(T :: Type) -> Nat -> Type do
  Empty() -> Vector(T, 0)
  Push(n :: Nat, head :: T, tail :: Vector<T, n>) -> Vector(T, Nat.succ(n))
end

fn packed(T :: Type, element :: T) -> Sigma(fn n :: Nat -> Vector(T, n) end) do
  let vector :: Vector<T, 1> = Vector.Push(0, element, Vector.Empty())
  (1, vector)
end

theorem packs_one(T :: Type, element :: T) do
  Sigma.fst(packed(T, element)) == 1
end
proof packs_one do refl end

inductive Even -> Nat -> Prop do
  Zero() -> Even(0)
  Step(n :: Nat, h :: Even<n>) -> Even(Nat.succ(Nat.succ(n)))
end

theorem one_is_odd(impossible :: Even<1>) do False end
proof one_is_odd do cases impossible do end end
"#;
    write(root, "laws/indexed.law", source);
    let replay = |success| {
        read_json(
            &on_cli("verify", root)
                .args(["--json", "--verdict"])
                .output()
                .unwrap(),
            success,
        )
    };
    assert!(replay(true)["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "verified"));

    write(
        root,
        "laws/indexed.law",
        &source.replace("(1, vector)", "(2, vector)"),
    );
    let rejected = replay(false);
    assert!(rejected["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn reports_an_open_proof_goal_without_accepting_it() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    write(
        root,
        "laws/open.law",
        "logic\ntheorem pending(value :: Nat) do value == value end\nproof pending do goal end\n",
    );
    let result = verify(root, false);
    let law = &result["laws"][0];
    assert_eq!(law["status"], "unverified");
    let reason = law["reason"].as_str().unwrap();
    assert!(reason.contains("open Mesh proof goal"), "{reason}");
    assert!(reason.contains("⊢"), "{reason}");
}

#[test]
fn ordinary_builds_check_proofs_declared_in_mesh_source() {
    let dir = project();
    let root = dir.path();
    let source = r#"pub fn expected() -> Int = 42

logic do
  from Policy import expected

  theorem policy_value() do expected() == 42 end
  proof policy_value do refl end
end
"#;
    write(root, "policy.mpl", source);
    write(
        root,
        "main.mpl",
        "from Policy import expected\nfn main() do println(\"${expected()}\") end\n",
    );
    let inventory = read_json(&list(root), true);
    let law = &inventory["laws"][0];
    assert_eq!(law["target"]["function"], "policy_value");
    assert_eq!(law["location"]["path"], "policy.mpl");
    assert_eq!(law["location"]["line"], 6);

    let unavailable = on_cli("build", root)
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
        .output()
        .unwrap();
    fails(&unavailable, "set MESH_VERIFY_LEAN");

    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        artifacts::ensure_mesh_rt_staticlib();
        let binary = root.join(if cfg!(windows) {
            "proof_runner.exe"
        } else {
            "proof_runner"
        });
        let built = on_cli("build", root)
            .arg("--output")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            artifacts::command_output_text(&built)
        );
        let native = Command::new(binary).output().unwrap();
        assert!(native.status.success());
        assert_eq!(native.stdout, b"42\n");

        write(
            root,
            "policy.mpl",
            &source.replace("-> Int = 42", "-> Int = 41"),
        );
        let rejected = on_cli("build", root).output().unwrap();
        fails(&rejected, "proof did not check");
    }
}

#[test]
fn project_rejects_identically_spelled_indexed_families_from_distinct_modules() {
    let dir = project();
    let root = dir.path();
    let indexed = "type Ticket<n :: Nat> do\n  Initial -> Ticket<0>\nend\n";
    write(root, "first.mpl", indexed);
    write(root, "second.mpl", indexed);
    let rejected = on_cli("build", root).output().unwrap();
    fails(&rejected, "`Ticket` is defined in more than one module");
}

#[test]
fn compiled_indexed_vectors_check_lengths_before_native_execution() {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/proofs/indexed_native/main.mpl");
    let vector = include_str!("fixtures/proofs/indexed_native/vector.mpl");
    write(root, "vector.mpl", vector);
    write(root, "main.mpl", source);
    let native = Command::new(compile(root)).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"7 42 true 0\n");

    write(
        root,
        "main.mpl",
        &source.replace("double :: Vec<Int, 2>", "double :: Vec<Int, 3>"),
    );
    let rejected = on_cli("build", root).output().unwrap();
    fails(&rejected, "Vec<Int, 3>");

    write(root, "main.mpl", source);
    write(
        root,
        "vector.mpl",
        &vector.replace("Push(head, copy(tail))", "copy(tail)"),
    );
    let rejected = on_cli("build", root).output().unwrap();
    fails(&rejected, "type mismatch");
}

#[test]
fn proves_a_compiled_function_at_a_checked_vector_index() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    let vector = include_str!("fixtures/proofs/indexed_native/vector.mpl");
    write(root, "vector.mpl", vector);
    write(
        root,
        "laws/first.law",
        include_str!("fixtures/proofs/indexed_native/first.law"),
    );
    let replay = |success| {
        read_json(
            &on_cli("verify", root)
                .args(["--verdict", "--json"])
                .output()
                .unwrap(),
            success,
        )
    };
    assert_eq!(replay(true)["laws"][0]["status"], "verified");

    write(
        root,
        "vector.mpl",
        &vector.replace("= first(values)", "= 41"),
    );
    let report = replay(false);
    assert!(report["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));

    write(root, "vector.mpl", vector);
    write(
        root,
        "laws/first.law",
        r#"logic
from Vector import Vec<Int, 0> as EmptyVector
from Vector import Vec<Int, 1> as SingleVector

theorem cannot_misapply(value :: Int) do
  let child :: SingleVector = SingleVector.Push(value, EmptyVector.Empty)
  SingleVector.Push(value, child) == SingleVector.Push(value, child)
end

proof cannot_misapply do refl end
"#,
    );
    let report = replay(false);
    assert!(report["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn proves_compiled_vector_head_and_copy_for_all_element_types_and_lengths() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    write(
        root,
        "vector.mpl",
        include_str!("fixtures/proofs/indexed_native/vector.mpl"),
    );
    write(
        root,
        "main.mpl",
        include_str!("fixtures/proofs/indexed_native/main.mpl"),
    );
    write(
        root,
        "laws/parametric.law",
        include_str!("fixtures/proofs/indexed_native/parametric.law"),
    );
    write(
        root,
        "laws/copy.law",
        include_str!("fixtures/proofs/indexed_native/copy.law"),
    );
    let replay = on_cli("verify", root)
        .args(["--verdict", "--json"])
        .output()
        .unwrap();
    let report = read_json(&replay, true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert!(laws.iter().all(|law| law["status"] == "verified"));
}

#[test]
fn imported_theorem_evidence_is_checked_before_native_execution() {
    let dir = project();
    let root = dir.path();
    let vector = include_str!("fixtures/proofs/evidence_native/vector.mpl");
    let main = include_str!("fixtures/proofs/evidence_native/main.mpl");
    write(root, "vector.mpl", vector);

    write(
        root,
        "main.mpl",
        &main.replace("deliver(double,", "deliver(single,"),
    );
    let wrong_index = on_cli("build", root)
        .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
        .output()
        .unwrap();
    fails(&wrong_index, "type mismatch: expected `1`, found `2`");

    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    write(root, "main.mpl", main);
    artifacts::ensure_mesh_rt_staticlib();
    let binary = root.join(if cfg!(windows) {
        "evidence.exe"
    } else {
        "evidence"
    });
    let built = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let native = Command::new(binary).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"42\n");

    let replay = on_cli("verify", root)
        .args(["--verdict", "--json"])
        .output()
        .unwrap();
    assert!(read_json(&replay, true)["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "verified"));

    let effectful = main.replace("fn main()", "fn evidence() -> Proof<FitsTwo<2>> do\n  println(\"evaluated\")\n  allowed_two\nend\n\nfn main()")
        .replace("deliver(double, allowed_two)", "deliver(double, evidence())");
    write(root, "main.mpl", &effectful);
    let binary = root.join(if cfg!(windows) {
        "effect.exe"
    } else {
        "effect"
    });
    let built = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let native = Command::new(binary).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"evaluated\n42\n");

    write(
        root,
        "vector.mpl",
        &vector.replace("Eq.refl(2)", "Eq.refl(1)"),
    );
    let invalid_proof = on_cli("build", root).output().unwrap();
    fails(&invalid_proof, "proof did not check");
}

#[test]
fn applies_a_checked_theorem_to_static_indices_and_native_proof_arguments() {
    let dir = project();
    let root = dir.path();
    let vector = include_str!("fixtures/proofs/evidence_native/vector.mpl").replace(
        "  pub theorem allowed_two()",
        r#"  fn Admitted(size :: Nat) -> Prop do FitsTwo(size) end

  pub theorem admit(size :: Nat, known :: FitsTwo(size)) do Admitted(size) end
  proof admit do exact known end

  pub theorem admit_successor(small :: Nat, known :: FitsTwo(Nat.succ(small))) do
    Admitted(Nat.succ(small))
  end
  proof admit_successor do exact known end

  pub theorem allowed_two()"#,
    );
    write(root, "vector.mpl", &vector);
    let main = r#"import Vector
from Vector import allowed_two, admit

fn admit_index<n :: Nat>(witness :: Proof<FitsTwo<Succ<n>>>) -> Proof<Admitted<Succ<n>>> do
  admit(Succ(n), witness)
end

fn request_evidence() -> Proof<FitsTwo<2>> do
  println("evaluated")
  allowed_two
end

fn request_size() -> Int = 2

fn submit(witness :: Proof<Admitted<2>>) do
  println("admitted")
end

fn main() do
  submit(Vector.admit(1 + 1, request_evidence()))
  submit(admit_index(allowed_two))
  submit(Vector.admit_successor(1, allowed_two))
end
"#;
    for (bad, diagnostic) in [
        (
            main.replace("Vector.admit(1 + 1,", "Vector.admit(1,"),
            "type mismatch: expected `1`, found `2`",
        ),
        (
            main.replace("Vector.admit(1 + 1,", "Vector.admit(request_size(),"),
            "a theorem's Nat argument requires a static Nat expression",
        ),
        (
            main.replace("submit(admit_index(allowed_two))", "let unchecked = admit"),
            "apply this theorem directly",
        ),
    ] {
        write(root, "main.mpl", &bad);
        let output = on_cli("build", root)
            .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
            .output()
            .unwrap();
        fails(&output, diagnostic);
    }

    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    write(root, "main.mpl", main);
    artifacts::ensure_mesh_rt_staticlib();
    let binary = root.join(if cfg!(windows) {
        "admission.exe"
    } else {
        "admission"
    });
    let built = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let native = Command::new(binary).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"evaluated\nadmitted\nadmitted\nadmitted\n");

    let test = "tests/admission.test.mpl";
    write(
        root,
        test,
        r#"from Vector import allowed_two, admit

fn receipt(witness :: Proof<Admitted<2>>) -> Int = 42

test("accepts checked evidence") do
  assert_eq(receipt(admit(2, allowed_two)), 42)
end
"#,
    );
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(artifacts::command_output_text(&tested).contains("accepts checked evidence"));

    write(
        root,
        "vector.mpl",
        &vector.replace(
            "proof admit do exact known end",
            "proof admit do exact Eq.refl(0) end",
        ),
    );
    let rejected = on_cli("build", root).output().unwrap();
    fails(&rejected, "proof did not check");
    let tested = on_cli("test", &root.join(test)).output().unwrap();
    let output = artifacts::command_output_text(&tested);
    assert!(
        !tested.status.success() && output.contains("proof did not check"),
        "{output}"
    );
}

#[test]
fn applies_a_direct_equality_theorem_from_ordinary_mesh() {
    let dir = project();
    let root = dir.path();
    let receipt = r#"logic do
  pub theorem add_zero(n :: Nat) do n + 0 == n end
  proof add_zero do
    induction n do
      Nat.zero -> refl
      Nat.succ(previous, ih) -> refl
    end
  end

  pub theorem reflect(n :: Nat, evidence :: n == 2) do 2 == n end
  proof reflect do exact Eq.symm(evidence) end
end
"#;
    let main = r#"from Receipt import add_zero, reflect

fn for_two() -> Proof<NatEq<2, 2>> do
  reflect(1 + 1, add_zero(2))
end

fn consume(evidence :: Proof<NatEq<2, 2>>) -> Int = 2
fn main() do
  println("${consume(for_two())}")
end
"#;
    write(root, "receipt.mpl", receipt);
    write(
        root,
        "main.mpl",
        &main.replace("add_zero(2)", "add_zero(3)"),
    );
    let wrong = on_cli("build", root)
        .env("MESH_VERIFY_LEAN", root.join("unavailable-lean"))
        .output()
        .unwrap();
    fails(&wrong, "type mismatch: expected `2`, found `3`");

    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    write(root, "main.mpl", main);
    artifacts::ensure_mesh_rt_staticlib();
    let output = root.join(if cfg!(windows) { "proof.exe" } else { "proof" });
    let built = on_cli("build", root)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let native = Command::new(output).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"2\n");

    let replay = on_cli("verify", root)
        .args(["--verdict", "--json"])
        .output()
        .unwrap();
    let report = read_json(&replay, true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert!(laws.iter().all(|law| law["status"] == "verified"));

    write(
        root,
        "receipt.mpl",
        &receipt.replace(
            "Nat.succ(previous, ih) -> refl",
            "Nat.succ(previous, ih) -> exact Eq.refl(0)",
        ),
    );
    let wrong = on_cli("build", root).output().unwrap();
    fails(&wrong, "proof did not check");
}

#[test]
fn verifies_native_generic_trees_at_distinct_types_and_parametrically() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/proofs/native_generics/trees.mpl");
    write(root, "trees.mpl", source);
    write(
        root,
        "main.mpl",
        include_str!("fixtures/proofs/native_generics/main.mpl"),
    );
    write(
        root,
        "laws/concrete.law",
        include_str!("fixtures/proofs/native_generics/concrete.law"),
    );
    let concrete = verify(root, true);
    assert_eq!(concrete["laws"].as_array().unwrap().len(), 3);

    write(
        root,
        "laws/parametric.law",
        include_str!("fixtures/proofs/native_generics/parametric.law"),
    );
    let replay = |success| {
        read_json(
            &on_cli("verify", root)
                .args(["--json", "--verdict"])
                .output()
                .unwrap(),
            success,
        )
    };
    let checked = replay(true);
    let laws = checked["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 4);
    assert!(laws.iter().all(|law| law["status"] == "verified"));

    let native = Command::new(compile(root)).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(native.stdout, b"2 3 4\n");

    write(
        root,
        "trees.mpl",
        &source.replace(
            "Branch(mirror(right), mirror(left))",
            "Branch(mirror(right), mirror(right))",
        ),
    );
    let rejected = replay(false);
    assert!(rejected["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "unverified"));
    assert!(rejected["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn proves_that_compiled_sort_returns_an_ordered_permutation() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let sort = include_str!("fixtures/proofs/sort/sort.mpl");
    write(root, "sort.mpl", sort);
    write(
        root,
        "main.mpl",
        include_str!("fixtures/proofs/sort/main.mpl"),
    );
    write(
        root,
        "laws/requirements.law",
        include_str!("fixtures/proofs/sort/requirements.law"),
    );
    write(
        root,
        "laws/proofs.law",
        include_str!("fixtures/proofs/sort/proofs.law"),
    );
    let baseline = root.join(".baseline.json");
    let inventory = list(root);
    read_json(&inventory, true);
    fs::write(&baseline, inventory.stdout).unwrap();
    let check = |success| {
        let output = on_cli("verify", root)
            .args(["--verdict", "--json", "--preserve"])
            .arg(&baseline)
            .output()
            .unwrap();
        let report = read_json(&output, success);
        if success {
            assert!(output.stderr.is_empty(), "{output:?}");
        } else {
            let failures = diagnostics(&output);
            assert!(!failures.is_empty());
            assert!(failures.iter().all(|failure| failure["code"] == "V0301"));
        }
        report
    };
    let report = check(true);
    assert_eq!(report["preservation"]["preserved"], true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 10);
    assert!(laws.iter().all(|law| law["status"] == "verified"));
    assert!(laws
        .iter()
        .any(|law| law["target"]["function"] == "sort_ordered_permutation"));
    let native = Command::new(compile(root)).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(
        native.stdout,
        include_bytes!("fixtures/proofs/sort/native.expected")
    );

    write(
        root,
        "sort.mpl",
        &sort.replace("value <= head", "value >= head"),
    );
    let rejected = check(false);
    assert_eq!(rejected["preservation"]["preserved"], true);
    assert!(rejected["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("proof did not check"));
}

#[test]
fn reference_bind_reserve_budget_exact_and_false_boundary() {
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/bind-quota-arithmetic/reserve_budget.mpl");
    write(
        root,
        "mesh.toml",
        include_str!("fixtures/bind-quota-arithmetic/reserve_budget.toml"),
    );
    write(root, "ingest_quota.mpl", source);
    write(
        root,
        "laws/actual.law",
        include_str!("fixtures/bind-quota-arithmetic/reserve_budget.law"),
    );
    let valid = verify(root, true);
    assert_eq!(valid["laws"][0]["status"], "verified");
    assert_eq!(
        valid["laws"][0]["requirement_digest"],
        "f248e4a2456d3a06854eeb1dba3efdeaab22138d60946e6a0cb558f50a63a0f4"
    );
    write(
        root,
        "ingest_quota.mpl",
        &source.replace("used > limit - bytes", "used >= limit - bytes"),
    );
    let invalid = verify(root, false);
    assert_eq!(invalid["laws"][0]["status"], "falsified");
    assert_eq!(
        invalid["laws"][0]["requirement_digest"],
        valid["laws"][0]["requirement_digest"]
    );
}

#[test]
fn reference_bind_utc_day_and_guarded_undefinedness() {
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/bind-quota-arithmetic/utc_day.mpl");
    write(root, "ingest_quota.mpl", source);
    write(
        root,
        "laws/utc_day.law",
        include_str!("fixtures/bind-quota-arithmetic/utc_day.law"),
    );
    let valid = verify(root, true);
    assert_eq!(valid["laws"][0]["status"], "verified");
    write(root, "ingest_quota.mpl", &source.replace("86_400_000", "0"));
    let invalid = verify(root, false);
    assert_eq!(invalid["laws"][0]["status"], "unverified");
    assert!(invalid["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("undefined"));
    assert_eq!(
        valid["laws"][0]["requirement_digest"],
        invalid["laws"][0]["requirement_digest"]
    );
}

#[test]
fn unverified_cases_report_unsupported_operations_and_solver_failures() {
    let dir = project();
    let root = dir.path();
    write(root, "laws/retry.law", RETRY_LAW);
    for (policy, reason, expression) in [
        ("fn hidden() do DateTime.utc_now() end\npub fn retry(status :: Int, left :: Int) -> Bool do\n  let _ = hidden()\n  left > 0\nend\n", "mesh_datetime_utc_now", "DateTime.utc_now()"),
        ("pub fn retry(status :: Int, left :: Int) -> Bool do retry(status, left) end\n", "recurs", "retry(status, left)"),
        ("pub fn retry(status :: Int, left :: Int) -> Bool do status / left > 0 end\n", "division", "status / left"),
    ] {
        write(root, "policy.mpl", policy);
        let verdict = &verify(root, false)["laws"][0];
        assert_eq!(verdict["status"], "unverified");
        assert!(verdict["reason"].as_str().unwrap().contains(reason), "{verdict}");
        assert_eq!(verdict["declaration"]["path"], "policy.mpl");
        let location = &verdict["unsupported_at"];
        let start = policy.find(expression).unwrap();
        assert_eq!(location["path"], "policy.mpl");
        assert_eq!(location["start"], start);
        assert_eq!(location["end"], start + expression.len());
    }
    write(root, "policy.mpl", POLICY);
    let missing = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_Z3", root.join("unavailable-solver"))
        .output()
        .unwrap();
    assert_eq!(diagnostics(&missing)[0]["code"], "V0201");
    let missing = read_json(&missing, false);
    assert_eq!(missing["laws"][0]["status"], "unverified");
    assert!(missing["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("Z3"));

    let exhausted = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_TIMEOUT_MS", "0")
        .output()
        .unwrap();
    assert_eq!(diagnostics(&exhausted)[0]["code"], "V0203");
    let exhausted = read_json(&exhausted, false);
    assert_eq!(exhausted["laws"][0]["status"], "unverified");
    assert!(exhausted["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("budget"));

    write(root, "laws/retry.law", "from Policy import retry\nlaw retry(status :: Int, left :: Int) -> Bool do retry(status, left) end\n");
    assert_eq!(verify(root, false)["laws"][0]["status"], "unverified");
}

#[test]
fn unverified_ranges_use_the_helper_and_law_source_files() {
    let dir = project();
    let root = dir.path();
    let clock = "# π keeps offsets measured in bytes\npub fn now_check() -> Bool do\n  let _ = DateTime.utc_now()\n  true\nend\n";
    write(root, "timing/clock.mpl", clock);
    write(
        root,
        "policy.mpl",
        "from Timing.Clock import now_check\npub fn retry(status :: Int, left :: Int) -> Bool do now_check() end\n",
    );
    write(root, "laws/retry.law", RETRY_LAW);

    let result = verify(root, false);
    let location = &result["laws"][0]["unsupported_at"];
    assert_eq!(location["path"], "timing/clock.mpl");
    let expression = "DateTime.utc_now()";
    let start = clock.find(expression).unwrap();
    assert_eq!(location["start"], start);
    assert_eq!(location["end"], start + expression.len());
    assert_eq!(location["line"], 3);
    assert_eq!(location["column"], 11);

    write(
        root,
        "laws/retry.law",
        "logic\nfrom Policy import retry\n\ntheorem accepted() do retry(429, 1) == true end\nproof accepted do refl end\n",
    );
    let result = verify(root, false);
    let location = &result["laws"][0]["unsupported_at"];
    assert_eq!(location["path"], "timing/clock.mpl");
    assert_eq!(location["start"], start);
    assert_eq!(location["end"], start + expression.len());

    write(root, "policy.mpl", POLICY);
    let literal_law = "from Policy import retry\n\n# δ is measured in bytes\nlaw retry(status :: Int, left :: Int) -> Bool do\n  left % 2 > 0\nend\n";
    write(root, "laws/retry.law", literal_law);
    let original = read_json(&list(root), true);
    let requirement = &original["laws"][0];
    // The old literal-remainder requirement is now supported, but is false
    // (e.g. retry(429, 2) is true while 2 % 2 > 0 is false).
    let check_witness = |output: Output| {
        let result = read_json(&output, false);
        assert_eq!(diagnostics(&output)[0]["code"], "V0001");
        let witness = &result["laws"][0];
        assert_eq!(witness["status"], "falsified");
        assert_eq!(witness["target"], requirement["target"]);
        assert_eq!(
            witness["requirement_digest"],
            requirement["requirement_digest"]
        );
        assert_eq!(witness["location"], requirement["location"]);
        let status = witness["inputs"]["status"].as_i64().unwrap();
        let left = witness["inputs"]["left"].as_i64().unwrap();
        assert_eq!(witness["actual"], matches!(status, 429 | 503) && left > 0);
        assert_eq!(witness["expected"], left % 2 > 0);
        assert_ne!(witness["actual"], witness["expected"]);
    };
    check_witness(
        Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(root)
            .args(["--backend", "native", "--json", "--verdict"])
            .env_remove("MESH_VERIFY_TIMEOUT_MS")
            .output()
            .unwrap(),
    );
    if pinned_solver_available() {
        check_witness(on_cli("verify", root).arg("--json").output().unwrap());
    }

    // Keep the source-range diagnostic assertion on a genuinely unsupported
    // unguarded variable denominator in the law, not in its implementation.
    let law = literal_law.replace("left % 2", "left % status");
    write(root, "laws/retry.law", &law);

    let output = on_cli("verify", root).arg("--json").output().unwrap();
    let result = read_json(&output, false);
    let diagnostics = diagnostics(&output);
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostic["code"], "V0003");
    assert!(diagnostic["file"]
        .as_str()
        .unwrap()
        .ends_with("laws/retry.law"));
    assert_eq!(result["laws"][0]["status"], "unverified");
    assert!(result["laws"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("unsupported unguarded variable integer division or remainder"));
    let location = &result["laws"][0]["unsupported_at"];
    assert_eq!(location["path"], "laws/retry.law");
    let start = law.find("left % status").unwrap();
    assert_eq!(diagnostic["spans"][0]["start"], start);
    assert_eq!(diagnostic["spans"][0]["end"], start + "left % status".len());
    assert_eq!(location["start"], start);
    assert_eq!(location["end"], start + "left % status".len());
    assert_eq!(location["line"], 5);
    assert_eq!(location["column"], 3);
    let output = on_cli("verify", root).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("unverified at laws/retry.law:5:3"));
}

#[test]
fn preserve_accepts_moves_and_detects_mutation_deletion_redirection_and_hidden_laws() {
    let dir = project();
    let root = dir.path();
    let snapshot = root.join(".baseline.json");
    write(root, "law/first.law", RETRY_LAW);
    write(root, "rule.mpl", "fn local() -> Bool do true end\n");
    write(root, "alternative.mpl", "fn local() -> Bool do true end\n");
    let second = "from Rule import private local\nlaw local() -> Bool do true end\n";
    write(root, "law/second.law", second);
    let baseline = list(root);
    read_json(&baseline, true);
    fs::write(&snapshot, baseline.stdout).unwrap();

    let preserve = || {
        on_cli("verify", root)
            .args(["--json", "--preserve"])
            .arg(&snapshot)
            .output()
            .unwrap()
    };

    fs::create_dir_all(root.join("moved")).unwrap();
    fs::rename(root.join("law/second.law"), root.join("moved/renamed.law")).unwrap();
    configure(root, &["law", "moved"]);
    let solver_available = pinned_solver_available();
    let proof = read_json(&preserve(), solver_available);
    assert_eq!(proof["preservation"]["preserved"], true);
    if solver_available {
        assert!(proof["laws"]
            .as_array()
            .unwrap()
            .iter()
            .all(|law| law["status"] == "verified"));
    }

    write(
        root,
        "moved/renamed.law",
        &second.replace("do true", "do false"),
    );
    let changed = read_json(&preserve(), false);
    let change = &changed["preservation"]["changes"][0];
    assert_eq!(change["change"], "changed");
    assert_eq!(change["old_location"]["path"], "law/second.law");
    assert_eq!(change["new_location"]["path"], "moved/renamed.law");

    write(
        root,
        "moved/renamed.law",
        &second.replace("from Rule", "from Alternative"),
    );
    let redirected = read_json(&preserve(), false);
    assert_eq!(
        redirected["preservation"]["changes"][0]["change"],
        "missing"
    );
    assert_eq!(
        redirected["preservation"]["changes"][0]["target"]["module"],
        "Rule"
    );

    write(root, "moved/renamed.law", second);
    configure(root, &["law"]);
    assert_eq!(
        read_json(&preserve(), false)["preservation"]["changes"][0]["change"],
        "missing"
    );
    configure(root, &["law", "moved"]);
    fs::remove_file(root.join("moved/renamed.law")).unwrap();
    assert_eq!(
        read_json(&preserve(), false)["preservation"]["changes"][0]["change"],
        "missing"
    );
    fs::remove_file(root.join("law/first.law")).unwrap();
    assert_eq!(
        read_json(&preserve(), false)["preservation"]["changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn authorized_429_requirement_change_fails_old_policy_then_verifies_the_update() {
    if !pinned_solver_available() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let old_policy = POLICY.replace("(status == 429 || status == 503)", "status == 503");
    write(root, "policy.mpl", &old_policy);
    write(
        root,
        "retry.law",
        &RETRY_LAW.replace("    429 -> left > 0\n", ""),
    );
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");

    write(root, "retry.law", RETRY_LAW);
    let failed = verify(root, false);
    assert_eq!(failed["laws"][0]["status"], "falsified");
    assert_eq!(failed["laws"][0]["inputs"]["status"], 429);

    write(root, "policy.mpl", POLICY);
    write(root, "tests/budget.test.mpl", BUDGET_TEST);
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    budget_passes(root);
}

/// The diagnostics `meshc` wrote to stderr, one JSON object per line.
fn diagnostics(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(out)))
        })
        .collect()
}

/// `(line, col, label)` of each span of `diagnostic`.
fn spans(diagnostic: &Value) -> Vec<(u64, u64, String)> {
    diagnostic["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|span| {
            (
                span["line"].as_u64().unwrap(),
                span["col"].as_u64().unwrap(),
                span["label"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn law_and_logic_files_report_syntax_errors_with_their_codes_and_places() {
    let dir = project();
    let root = dir.path();
    for (source, code, at) in [
        (
            "from Policy import retry\nlaw retry(status :: Int, left :: Int) -> Bool do\n  true\n",
            "P0201",
            vec![
                (3, 7, "expected `end` here".to_owned()),
                (2, 47, "block opened here".to_owned()),
            ],
        ),
        (
            "logic\ntheorem two() do 2 = 2 end\n",
            "P0301",
            vec![
                (2, 20, "expected `end` here".to_owned()),
                (2, 15, "block opened here".to_owned()),
            ],
        ),
    ] {
        write(root, "laws/retry.law", source);
        let out = list(root);
        assert!(!out.status.success());
        let [diagnostic] = &diagnostics(&out)[..] else {
            panic!("{}", artifacts::command_output_text(&out));
        };
        assert_eq!(diagnostic["code"], code, "{diagnostic}");
        assert!(
            diagnostic["file"]
                .as_str()
                .unwrap()
                .ends_with("laws/retry.law"),
            "{diagnostic}"
        );
        assert_eq!(spans(diagnostic), at, "{diagnostic}");
    }
}

#[test]
fn proof_and_logic_block_errors_have_their_own_codes_in_meshc_check() {
    let dir = project();
    let root = dir.path();
    let meshc = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_meshc"))
            .args(args)
            .env("MESH_VERIFY_BUILD_BACKEND", "reference")
            .current_dir(root)
            .output()
            .unwrap()
    };
    let catalog = meshc(&["--json", "explain"]);
    let catalog: Value = serde_json::from_slice(&catalog.stdout).unwrap();
    for code in [
        "P0301", "E0095", "E0096", "E0097", "E0098", "E0099", "E0100",
    ] {
        let entry = catalog["codes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["code"] == code)
            .unwrap();
        write(
            root,
            "example.mpl",
            entry["example"]["bad"].as_str().unwrap(),
        );
        let bad = meshc(&["check", "example.mpl", "--json"]);
        let found: Vec<_> = diagnostics(&bad)
            .iter()
            .map(|d| d["code"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(found, [code], "{}", artifacts::command_output_text(&bad));
        assert_eq!(bad.status.code(), Some(1));
        write(
            root,
            "example.mpl",
            entry["example"]["fixed"].as_str().unwrap(),
        );
        let fixed = meshc(&["check", "example.mpl", "--json"]);
        assert!(
            fixed.status.success() && fixed.stderr.is_empty(),
            "{code}: {}",
            artifacts::command_output_text(&fixed)
        );
    }

    write(
        root,
        "tests/order.test.mpl",
        "describe(\"order\") do\n  test(\"first\") do\n    assert(true)\n  end\n  setup do\n  end\nend\n",
    );
    let out = meshc(&["check", "tests/order.test.mpl", "--tests", "--json"]);
    let [diagnostic] = &diagnostics(&out)[..] else {
        panic!("{}", artifacts::command_output_text(&out));
    };
    assert_eq!(diagnostic["code"], "P0401", "{diagnostic}");
    assert!(
        diagnostic["file"]
            .as_str()
            .unwrap()
            .ends_with("tests/order.test.mpl"),
        "{diagnostic}"
    );
    assert_eq!(
        spans(diagnostic),
        [
            (5, 3, "`setup` after a test".to_owned()),
            (2, 3, "the describe's first test".to_owned()),
        ],
        "{diagnostic}"
    );
}

fn scalar_law(
    params: &str,
    result: &str,
    body: &str,
    expected: &str,
    solver: Option<&Path>,
) -> Output {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        &format!("pub fn decision({params}) -> {result} do\n{body}\nend\n"),
    );
    write(
        root,
        "policy.law",
        &format!(
            "from Policy import decision\nlaw decision({params}) -> {result} do\n{expected}\nend\n"
        ),
    );
    let mut command = on_cli("verify", root);
    if let Some(solver) = solver {
        command.env("MESH_VERIFY_Z3", solver);
    }
    command.arg("--json").output().unwrap()
}

#[test]
fn automatic_laws_reject_non_scalar_checked_signatures_even_with_scalar_abi() {
    let absent = tempfile::tempdir().unwrap();
    let absent = absent.path().join("missing-z3");
    for (params, result, body) in [
        ("x :: DateTime", "Bool", "true"),
        ("x :: DateTime", "DateTime", "x"),
        ("", "DateTime", "DateTime.utc_now()"),
        ("x :: String", "Int", "0"),
    ] {
        let output = scalar_law(params, result, body, body, Some(&absent));
        let law = read_json(&output, false)["laws"][0].clone();
        assert_eq!(law["status"], "unverified");
        assert!(
            law["reason"]
                .as_str()
                .unwrap()
                .contains("Mesh Int or Bool parameters and result"),
            "{law}"
        );
        let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(diagnostic["code"], "V0003");
    }
}

#[test]
fn automatic_laws_order_false_before_true_in_all_comparisons() {
    if !pinned_solver_available() {
        return;
    }
    let params = "a :: Bool, b :: Bool";
    for (op, expected) in [
        ("<", "!a && b"),
        (">", "a && !b"),
        ("<=", "!a || b"),
        (">=", "a || !b"),
    ] {
        let body = format!("a {op} b");
        let output = scalar_law(params, "Bool", &body, expected, None);
        assert_eq!(
            read_json(&output, true)["laws"][0]["status"],
            "verified",
            "{op}"
        );

        let output = scalar_law(params, "Bool", &body, &format!("!({expected})"), None);
        let law = read_json(&output, false)["laws"][0].clone();
        assert_eq!(law["status"], "falsified", "{op}: {law}");
        let a = law["inputs"]["a"].as_bool().unwrap();
        let b = law["inputs"]["b"].as_bool().unwrap();
        let actual = match op {
            "<" => !a && b,
            ">" => a && !b,
            "<=" => !a || b,
            ">=" => a || !b,
            _ => unreachable!(),
        };
        assert_eq!(law["actual"], actual);
        assert_eq!(law["expected"], !actual);
    }
}

#[test]
fn automatic_laws_accept_exhaustive_boolean_cases_and_preserve_guard_priority() {
    if !pinned_solver_available() {
        return;
    }
    let params = "a :: Bool, b :: Bool";
    let as_if = "if a do 1 else 2 end";
    for (body, expected) in [
        ("case a do\n true -> 1\n false -> 2\nend", as_if),
        (as_if, "case a do\n false -> 2\n true -> 1\nend"),
        (
            "case a do\n true when b -> 9\n false -> 2\n true -> 1\nend",
            "if a do\n if b do 9 else 1 end\nelse 2\nend",
        ),
        (
            "case a do\n x when x && b -> 9\n false -> 2\n true -> 1\nend",
            "if a do\n if b do 9 else 1 end\nelse 2\nend",
        ),
        (
            "case a do\n true when b -> 9\n x -> if x do 1 else 2 end\nend",
            "if a do\n if b do 9 else 1 end\nelse 2\nend",
        ),
    ] {
        let output = scalar_law(params, "Int", body, expected, None);
        assert_eq!(
            read_json(&output, true)["laws"][0]["status"],
            "verified",
            "{body}"
        );
    }

    let output = scalar_law(
        params,
        "Int",
        "case a do\n true when b -> 9\n false -> 2\n true -> 1\nend",
        as_if,
        None,
    );
    let law = read_json(&output, false)["laws"][0].clone();
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["inputs"]["a"], true);
    assert_eq!(law["inputs"]["b"], true);
    assert_eq!(law["actual"], 9);
    assert_eq!(law["expected"], 1);
}

#[test]
fn guards_cannot_make_an_incomplete_boolean_case_exhaustive() {
    let output = scalar_law(
        "a :: Bool, b :: Bool",
        "Int",
        "case a do\n true when b -> 9\n false -> 2\nend",
        "2",
        None,
    );
    assert!(!output.status.success());
    let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostic["code"], "E0012");
}

#[test]
fn inline_modules_export_checked_theorems_at_their_original_location() {
    let dir = project();
    let root = dir.path();
    let source = r#"from Receipts import two
pub module Receipts do
  logic do
    pub theorem two() do 2 == 2 end
    proof two do refl end
  end
end
fn take(p :: Proof<NatEq<2, 2>>) -> Int = 2
fn main() do println("${take(two)}") end
"#;
    write(root, "main.mpl", source);
    let law = &read_json(&list(root), true)["laws"][0];
    assert_eq!(law["location"]["path"], "main.mpl");
    assert_eq!(law["location"]["line"], 4);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        artifacts::ensure_mesh_rt_staticlib();
        let binary = root.join("example");
        let build = || {
            on_cli("build", root)
                .arg("--output")
                .arg(&binary)
                .output()
                .unwrap()
        };
        let built = build();
        assert!(
            built.status.success(),
            "{}",
            artifacts::command_output_text(&built)
        );
        assert_eq!(
            Command::new(binary.as_path()).output().unwrap().stdout,
            b"2\n"
        );
        write(
            root,
            "main.mpl",
            &source.replace("do refl end", "do goal end"),
        );
        fails(&build(), "goal");
    }
}

#[test]
fn ordinary_generic_arguments_reduce_nat_arithmetic_after_index_inference() {
    let dir = project();
    let root = dir.path();
    let source = r#"type Vec<n :: Nat> do
  Empty -> Vec<0>
  More<k :: Nat>(Vec<k>) -> Vec<Succ<k>>
end
logic do
  pub theorem same(n :: Nat) do n == n end
  proof same do refl end
end
fn consume<n :: Nat>(xs :: Vec<n>, p :: Proof<NatEq<NatAdd<n, 2>, NatAdd<n, 2>>>) -> Int = 42
fn main() do println("${consume(More(Empty), same(3))}") end
"#;
    write(root, "main.mpl", source);
    let checked = on_cli("check", root).output().unwrap();
    assert!(
        checked.status.success(),
        "{}",
        artifacts::command_output_text(&checked)
    );
    write(root, "main.mpl", &source.replace("same(3)", "same(4)"));
    fails(&on_cli("check", root).output().unwrap(), "type mismatch");
}

#[test]
fn eliminated_binders_reveal_the_global_lemma_in_each_branch() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    let source = r#"logic
theorem z() do 2 == 2 end
proof z do refl end
theorem a(z :: Bool) do 2 == 2 end
proof a do
  cases z do
    false -> exact z()
    true -> exact z()
  end
end
"#;
    for split in ["cases", "induction"] {
        write(
            root,
            "shadow.law",
            &source.replace("cases z", &format!("{split} z")),
        );
        assert!(verify(root, true)["laws"]
            .as_array()
            .unwrap()
            .iter()
            .all(|law| law["status"] == "verified"));
    }
}

#[test]
fn explicit_result_proofs_keep_the_checked_type_of_empty_lists() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let dir = project();
    let root = dir.path();
    let policy = r#"pub fn empty() -> List<Int> do
  let items :: List<Int> = []
  items
end
"#;
    write(root, "policy.mpl", policy);
    write(
        root,
        "check.law",
        r#"from Policy import empty
law empty() -> List<Int> do
  let items :: List<Int> = []
  items
end
proof empty do refl end
"#,
    );
    assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    write(root, "policy.mpl", &policy.replace("= []", "= [1]"));
    assert_eq!(verify(root, false)["laws"][0]["status"], "unverified");
}

#[test]
fn typed_proof_imports_specialize_only_the_resolved_public_function() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() || !pinned_solver_available() {
        return;
    }
    let dir = project();
    let root = dir.path();
    write(
        root,
        "poly.mpl",
        r#"pub fn pick<T>(x :: T) -> T = x
pub fn alias_result() -> Int do
  let g = pick
  let invoke_cb = fn(g :: Fun(Bool) -> Int) do g(true) end
  invoke_cb(fn b -> if b do g(42) else 0 end end)
end
"#,
    );
    write(
        root,
        "flag.mpl",
        r#"fn pick(x :: Bool) -> Bool = not x
"#,
    );
    write(
        root,
        "poly.law",
        r#"logic
from Poly import pick(Int) -> Int as choose
from Poly import pick as copied
theorem identity(T :: Type, x :: T) do copied(T, x) == x end
proof identity do refl end
theorem picks() do choose(7) == 7 end
proof picks do refl end
"#,
    );
    write(
        root,
        "flag.law",
        r#"from Flag import private pick
law pick(x :: Bool) -> Bool do not x end
"#,
    );
    write(
        root,
        "callback.mpl",
        "from Poly import pick\nfn apply(pick :: Fun(Bool) -> Int) -> Int = pick(true)\n",
    );
    write(
        root,
        "main.mpl",
        "from Poly import alias_result\nfn main() do println(\"${alias_result()}\") end\n",
    );
    let binary = root.join("case");
    let build = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        artifacts::command_output_text(&build)
    );
    let native = Command::new(binary).output().unwrap();
    assert!(native.status.success());
    assert_eq!(native.stdout, b"42\n");
    let report = verify(root, true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 3);
    assert!(laws.iter().all(|law| law["status"] == "verified"));
}

#[test]
fn dependency_proofs_bind_within_their_own_package() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}\n[dependencies]\npolicy = {{ path = \"library\" }}\n"),
    );
    write(
        root,
        "library/mesh.toml",
        "[package]\nname = \"policy\"\nversion = \"0.1.0\"\n",
    );
    let library = r#"pub fn expected() -> Int = 42
logic do
  from Policy import expected
  theorem policy_value() do expected() == 42 end
  proof policy_value do refl end
end
"#;
    write(
        root,
        "library/rule.mpl",
        &library.replace("from Policy", "from Rule"),
    );
    write(
        root,
        "policy.mpl",
        "logic do\n theorem policy_value() do 1 == 1 end\n proof policy_value do refl end\nend",
    );
    let inventory = read_json(&list(root), true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["target"]["package"], laws[1]["target"]["package"]);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        assert!(verify(root, true)["laws"]
            .as_array()
            .unwrap()
            .iter()
            .all(|law| law["status"] == "verified"));
        let build = on_cli("build", root).output().unwrap();
        assert!(
            build.status.success(),
            "{}",
            artifacts::command_output_text(&build)
        );
        write(
            root,
            "library/rule.mpl",
            &library
                .replace("from Policy", "from Rule")
                .replace("= 42\nlogic", "= 41\nlogic"),
        );
        fails(
            &on_cli("build", root).output().unwrap(),
            "proof did not check",
        );
        let report = verify(root, false);
        for law in report["laws"].as_array().unwrap() {
            if law["target"]["package"] == "policy" {
                assert_eq!(law["status"], "unverified");
            } else {
                assert_eq!(law["status"], "verified");
            }
        }
    }
    write(root, "foreign.law", "logic\nfrom Rule import expected\ntheorem foreign_value() do expected() == 42 end\nproof foreign_value do refl end\n");
    fails(&list(root), "must belong to this package");
}

#[test]
fn same_named_dependencies_have_distinct_preservable_theorems() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}\n[dependencies]\na = {{ path = \"a\" }}\nb = {{ path = \"b\" }}\n"),
    );
    for name in ["a", "b"] {
        write(
            root,
            &format!("{name}/mesh.toml"),
            "[package]\nname = \"shared\"\nversion = \"1.0.0\"\n",
        );
        write(
            root,
            &format!("{name}/{name}.mpl"),
            "logic do\n theorem identity() do 1 == 1 end\n proof identity do refl end\nend\n",
        );
    }
    let listed = list(root);
    let inventory = read_json(&listed, true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["target"], laws[1]["target"]);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let baseline = root.join("baseline.json");
        fs::write(&baseline, &listed.stdout).unwrap();
        let verified = on_cli("verify", root)
            .args(["--json", "--preserve"])
            .arg(&baseline)
            .output()
            .unwrap();
        assert_eq!(
            read_json(&verified, true)["preservation"]["preserved"],
            true
        );
    }
}

#[test]
fn imported_generic_overloads_keep_their_checked_specializations() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "poly.mpl",
        "pub fn pick<T>(x :: T) -> T = x\npub fn pick<T>(x :: T, y :: T) -> T = y\n",
    );
    write(
        root,
        "main.mpl",
        r#"from Poly import pick
fn pick() -> Int = 0
pub fn number() -> Int = pick(42)
fn main() do
  println("${number()} ${pick("hello")}")
end
"#,
    );
    let binary = root.join("example");
    let build = on_cli("build", root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        artifacts::command_output_text(&build)
    );
    let output = Command::new(binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, b"42 hello\n");
    if pinned_solver_available() {
        write(
            root,
            "number.law",
            "from Main import number\nlaw number() -> Int do 42 end\n",
        );
        assert_eq!(verify(root, true)["laws"][0]["status"], "verified");
    }
}

#[test]
fn private_helper_binds_the_unchanged_parser_law_without_proving_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("parser");
    let record = dir.path().join("record");
    write(&root, "mesh.toml", "[package]\nname = \"bind-parser\"\nversion = \"0.1.0\"\n[dependencies]\nbind-record = { path = \"../record\" }\n[verify]\nlaw_roots = [\"laws\"]\n");
    write(
        &record,
        "mesh.toml",
        "[package]\nname = \"bind-record\"\nversion = \"0.1.0\"\n",
    );
    write(&root, "main.mpl", "fn main() do nil end\n");
    write(
        &root,
        "parser_runtime/value.mpl",
        include_str!("fixtures/private_helpers/value.mpl"),
    );
    write(
        &root,
        "parser_runtime/cursor.mpl",
        include_str!("fixtures/private_helpers/cursor.mpl"),
    );
    write(
        &record,
        "record.mpl",
        include_str!("fixtures/private_helpers/record.mpl"),
    );
    write(
        &record,
        "record_json.mpl",
        include_str!("fixtures/private_helpers/record_json.mpl"),
    );
    let law = include_str!("fixtures/private_helpers/seconds_milliseconds.law");
    write(&root, "laws/seconds_milliseconds.law", law);
    let inventory = read_json(&list(&root), true);
    assert_eq!(
        inventory["laws"][0]["target"]["module"],
        "ParserRuntime.Value"
    );
    assert_eq!(
        inventory["laws"][0]["target"]["function"],
        "seconds_milliseconds"
    );
    assert_eq!(inventory["laws"][0]["access"], "public");
    for backend in ["native", "reference"] {
        let out = Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(&root)
            .args(["--backend", backend, "--json", "--verdict", "--emit-proof"])
            .arg(root.join("evidence"))
            .output()
            .unwrap();
        fails(&out, "V0003");
        assert!(!root.join("evidence").exists());
    }
    write(
        &root,
        "laws/seconds_milliseconds.law",
        &format!("{law}\nproof seconds_milliseconds do refl end\n"),
    );
    let incomplete = on_cli("verify", &root).arg("--json").output().unwrap();
    fails(&incomplete, "V0002");
    assert!(!String::from_utf8_lossy(&incomplete.stderr).contains("V0003"));
    for (bad, message) in [
        (
            law.replace(
                "from ParserRuntime.Value import private decimal_integer\n",
                "",
            ),
            "E0004",
        ),
        (
            law.replace(
                "import private decimal_integer",
                "import private no_such_function",
            ),
            "missing ordinary private helper",
        ),
        (
            law.replace(
                "import private decimal_integer",
                "import private seconds_milliseconds",
            ),
            "Ambiguous target import",
        ),
        (
            law.replace("import private decimal_integer", "import decimal_integer"),
            "E0004",
        ),
        (
            law.replace(
                "from ParserRuntime.Value import private decimal_integer",
                "from ParserRuntime.Cursor import private decimal_integer",
            ),
            "same-package module",
        ),
        (
            law.replace(
                "from ParserRuntime.Value import private decimal_integer",
                "from RecordJson import private is_number",
            ),
            "same-package module",
        ),
        (
            law.replace(
                "decimal_integer(normalized, 3, true)",
                "decimal_integer(normalized, false, true)",
            ),
            "type mismatch",
        ),
        (
            law.replace("decimal_integer(normalized, 3, true)", "Ok(0)"),
            "directly used checked function",
        ),
    ] {
        write(&root, "laws/seconds_milliseconds.law", &bad);
        fails(&list(&root), message);
    }

    // A helper selection is never an ordinary import or an ordinary export.
    for (import, code) in [
        ("from ParserRuntime.Value import decimal_integer", "E0035"),
        (
            "from ParserRuntime.Value import private decimal_integer",
            "P0001",
        ),
    ] {
        write(
            &root,
            "main.mpl",
            &format!("{import}\nfn main() do nil end\n"),
        );
        fails(
            &on_cli("build", &root).arg("--json").output().unwrap(),
            code,
        );
    }
}

#[test]
fn private_helper_inventory_binds_exact_source_and_refuses_ambiguity() {
    let dir = project();
    let root = dir.path();
    let implementation = "fn local(text :: String) -> String = text\npub fn target(text :: String) -> String = local(text)\n";
    let law = "from Rule import private local\nfrom Rule import target\nlaw target(text :: String) -> String do local(text) end\n";
    write(root, "rule.mpl", implementation);
    write(root, "law.law", law);
    let first = read_json(&list(root), true);
    write(
        root,
        "rule.mpl",
        &implementation.replace("= text", "= text <> \"x\""),
    );
    let second = read_json(&list(root), true);
    assert_ne!(
        first["laws"][0]["requirement_digest"],
        second["laws"][0]["requirement_digest"]
    );
    write(
        root,
        "rule.mpl",
        &format!("{implementation}fn local() -> String = \"other\"\n"),
    );
    fails(
        &list(root),
        "one concrete ordinary private helper declaration",
    );
    write(root, "rule.mpl", implementation);
    write(
        root,
        "law.law",
        &format!("from Rule import private local\n{law}"),
    );
    fails(&list(root), "duplicate or reserved private helper");
    write(
        root,
        "law.law",
        &law.replace(
            "local(text) end",
            "let local = fn t -> t end\nlocal(text) end",
        ),
    );
    fails(&list(root), "directly used checked function");
    write(
        root,
        "rule.mpl",
        &implementation.replace("fn local", "pub fn local"),
    );
    write(root, "law.law", law);
    fails(
        &list(root),
        "one concrete ordinary private helper declaration",
    );
}

#[test]
fn private_helper_support_does_not_classify_incomplete_proof_as_unsupported() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "rule.mpl",
        "fn local(n :: Int) -> Int = n\npub fn target(n :: Int) -> Int = local(n)\n",
    );
    write(root, "law.law", "from Rule import private local\nfrom Rule import target\nlaw target(n :: Int) -> Int do local(n) end\n");
    read_json(&list(root), true);
    let out = on_cli("verify", root).arg("--json").output().unwrap();
    fails(&out, "V0002");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("V0003"));
}

#[test]
fn mixed_context_private_helpers_require_every_selection_before_model_refusal() {
    let dir = project();
    let root = dir.path();
    let source = r#"
pub type FieldValue do
  IntValue(Int)
  FloatValue(Float)
end

fn int_value(value :: FieldValue) -> Int!String do
  case value do
    IntValue(n) -> Ok(n)
    _ -> Err("type_mismatch")
  end
end
fn fallback(value :: FieldValue) -> Int!String do
  Err("invalid_time")
end
fn unix_integer(value :: FieldValue) -> Int!String do
  case int_value(value) do
    Ok(n) -> Ok(n)
    Err(_) -> fallback(value)
  end
end
pub fn eligible(value :: FieldValue) -> Bool = true
pub fn other(n :: Int) -> Int = n
"#;
    let law = r#"context from MixedRule import FieldValue
from MixedRule import private int_value
from MixedRule import private fallback
from MixedRule import private unix_integer
law unix_integer(value :: FieldValue) -> Int!String do
  case int_value(value) do
    Ok(n) -> Ok(n)
    Err(_) -> fallback(value)
  end
end
"#;
    write(root, "mixed_rule.mpl", source);
    write(
        root,
        "other_owner.mpl",
        "fn int_value(n :: Int) -> Int = n\n",
    );
    let path = "laws/mixed.law";
    write(root, path, law);
    let inventory = read_json(&list(root), true);
    assert_eq!(inventory["laws"][0]["target"]["module"], "MixedRule");
    assert_eq!(inventory["laws"][0]["access"], "private");
    let identity = inventory["laws"][0]["requirement_digest"].clone();
    let reordered = law.replace(
        "from MixedRule import private int_value\nfrom MixedRule import private fallback",
        "from MixedRule import private fallback\nfrom MixedRule import private int_value",
    );
    write(root, path, &reordered);
    assert_eq!(
        read_json(&list(root), true)["laws"][0]["requirement_digest"],
        identity
    );
    write(root, path, law);
    write(
        root,
        "mixed_rule.mpl",
        &source.replace("invalid_time", "invalid_tima"),
    );
    assert_ne!(
        read_json(&list(root), true)["laws"][0]["requirement_digest"],
        identity
    );
    write(
        root,
        "mixed_rule.mpl",
        &source.replace("FloatValue(Float)", "FloatValue(Int)"),
    );
    assert_ne!(
        read_json(&list(root), true)["laws"][0]["requirement_digest"],
        identity
    );
    write(root, "mixed_rule.mpl", source);
    for backend in ["native", "reference"] {
        let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
            .arg("verify")
            .arg(root)
            .args(["--backend", backend, "--json", "--verdict", "--emit-proof"])
            .arg(root.join("mixed-evidence"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(diagnostics(&output)[0]["code"], "V0003");
        assert!(!root.join("mixed-evidence").exists());
    }
    write(
        root,
        path,
        &format!("{law}\nproof unix_integer do refl end\n"),
    );
    let authored = on_cli("verify", root).arg("--json").output().unwrap();
    assert!(!authored.status.success());
    assert_eq!(diagnostics(&authored)[0]["code"], "V0002");

    for (bad, reason) in [
        (
            law.replace("context from MixedRule import FieldValue\n", ""),
            "checked builtin value signature",
        ),
        (
            law.replace("import FieldValue", "import MissingType"),
            "expected a public struct or sum type",
        ),
        (
            law.replace("from MixedRule import private int_value\n", ""),
            "undefined variable `int_value`",
        ),
        (
            law.replace("import private int_value", "import private absent"),
            "missing ordinary private helper declaration",
        ),
        (
            law.replace(
                "from MixedRule import private int_value",
                "from OtherOwner import private int_value",
            ),
            "target's own importable same-package module",
        ),
        (
            law.replace("int_value(value)", "int_value(1)"),
            "type mismatch",
        ),
        (
            law.replace("fallback(value)", r#"Err("invalid_time")"#),
            "directly used checked function",
        ),
        (
            law.replace(
                "law unix_integer",
                "premise unix_integer from MixedRule import eligible\nlaw unix_integer",
            ),
            "single law without premises",
        ),
        (
            format!("from MixedRule import other\n{law}\nlaw other(n :: Int) -> Int do n end\n"),
            "single law without premises",
        ),
    ] {
        write(root, path, &bad);
        let output = list(root);
        fails(&output, reason);
        assert!(diagnostics(&output)
            .iter()
            .all(|diagnostic| diagnostic["code"] != "V0003"));
    }
}

#[test]
fn mixed_private_helper_with_modeled_signature_is_unverified_not_unsupported() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mixed_rule.mpl",
        r#"
pub type Flag do
  Enabled(Bool)
end
fn local(value :: Flag) -> Bool do
  case value do
    Enabled(b) -> b
  end
end
pub fn target(value :: Flag) -> Bool = local(value)
"#,
    );
    write(root, "law.law", "context from MixedRule import Flag\nfrom MixedRule import private local\nfrom MixedRule import target\nlaw target(value :: Flag) -> Bool do local(value) end\n");
    read_json(&list(root), true);
    let output = on_cli("verify", root).arg("--json").output().unwrap();
    assert!(!output.status.success());
    assert_eq!(diagnostics(&output)[0]["code"], "V0002");
    fails(
        &output,
        "proof of the selected helper law is not implemented",
    );
}

#[test]
fn mixed_helper_signatures_cover_cross_module_nominals_and_concrete_queues() {
    let dir = project();
    let root = dir.path();
    let path = "laws/mixed.law";
    write(
        root,
        "shapes.mpl",
        include_str!("fixtures/context/mixed_helper_shapes.mpl"),
    );
    write(
        root,
        "mixed_rule.mpl",
        include_str!("fixtures/context/mixed_cross_module_helper.mpl"),
    );
    let cross = include_str!("fixtures/context/mixed_cross_module_helper.law");
    assert_semantic_model_boundary_with_reason(
        root,
        path,
        cross,
        "target",
        "checked cross-module nominal `Shapes.Reading`",
    );
    for (bad, reason) in [
        (
            cross.replace(
                "context from Shapes import Reading",
                "context from MixedRule import Reading",
            ),
            "expected a public struct or sum type declared in the selected module",
        ),
        (
            cross.replace("context from Shapes import Reading\n", ""),
            "checked builtin value signature",
        ),
    ] {
        write(root, path, &bad);
        let output = list(root);
        fails(&output, reason);
        assert_eq!(diagnostics(&output)[0]["code"], "V0101");
    }

    // The selected context and scalar target are fully model-compatible;
    // a concrete Queue appears only in the private helpers' signatures.
    write(
        root,
        "mixed_rule.mpl",
        include_str!("fixtures/context/mixed_queue_helper.mpl"),
    );
    let queue = include_str!("fixtures/context/mixed_queue_helper.law");
    assert_semantic_model_boundary_with_reason(
        root,
        path,
        queue,
        "target",
        "Private helper law proof model does not support checked signature type `Queue<Int>`",
    );
    write(
        root,
        path,
        &queue.replace("context from MixedRule import Marker\n", ""),
    );
    let output = list(root);
    fails(&output, "checked builtin value signature");
    assert_eq!(diagnostics(&output)[0]["code"], "V0101");
}

fn adjacent_reference_cli_report(root: &Path) -> Value {
    let output = on_cli("verify", root).arg("--json").output().unwrap();
    let report = read_json(&output, true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 1);
    let law = &laws[0];
    assert_eq!(law["status"], "verified");
    assert_eq!(law["backend"], "reference");
    assert_eq!(law["assurance"], "reference_solver");
    let request = &law["reference_request"];
    assert_eq!(request["format"], "mesh-reference-adjacent-request");
    assert_eq!(request["request_version"], 1);
    assert_eq!(request["solver_version"], "4.15.7");
    assert_eq!(request["independent_verdict"], false);
    assert_eq!(
        request["requirement"]["requirement_digest"],
        law["requirement_digest"]
    );
    for field in [
        "model_digest",
        "source_digest",
        "original_obligation_digest",
        "request_digest",
    ] {
        let digest = request[field].as_str().unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
    }
    law.clone()
}

fn adjacent_reference_refusal(output: &Output, code: &str, reason: &str) {
    let report = read_json(output, false);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 1);
    let law = &laws[0];
    assert_eq!(law["status"], "unverified");
    assert!(law.get("assurance").is_none());
    assert!(law.get("reference_request").is_none());
    assert!(law["reason"].as_str().unwrap().contains(reason), "{law}");
    assert!(diagnostics(output).iter().any(|item| item["code"] == code));
}

#[test]
fn generic_adjacent_reference_ordinary_cli_and_stronger_evidence_refusals() {
    // The authoritative reference-compiler job sets MESH_VERIFY_Z3.
    // An explicitly configured but unavailable/wrong solver is a failure,
    // not a skip. Native-only jobs need not install the reference tool.
    if !pinned_solver_available() {
        return;
    }
    const SOURCE: &str = "pub fn cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else\n    1 + (width - 1) / step\n  end\nend\n";
    const LAW: &str = "from Meter import cover\nlaw cover(width :: Int, step :: Int) -> Int do\n  if width <= 0 || step <= 0 do\n    0\n  else if width % step == 0 do\n    width / step\n  else\n    width / step + 1\n  end\nend\n";
    let make = |source: &str, law: &str| {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "mesh.toml", MANIFEST);
        write(dir.path(), "meter.mpl", source);
        write(dir.path(), "laws/cover.law", law);
        dir
    };
    let original = make(SOURCE, LAW);
    let root = original.path();
    let law = adjacent_reference_cli_report(root);
    let fresh = make(SOURCE, LAW);
    assert_eq!(
        law["reference_request"],
        adjacent_reference_cli_report(fresh.path())["reference_request"]
    );
    for (source, requirement) in [
        (
            SOURCE.to_owned(),
            LAW.replace("Meter import", "Meter\timport"),
        ),
        (
            SOURCE.replace("1 + (width - 1) / step", "1 + (width - 1)/ step "),
            LAW.to_owned(),
        ),
    ] {
        let changed = make(&source, &requirement);
        let report = adjacent_reference_cli_report(changed.path());
        let old = &law["reference_request"];
        let new = &report["reference_request"];
        assert_eq!(old["requirement"], new["requirement"]);
        assert_eq!(old["model_digest"], new["model_digest"]);
        assert_eq!(
            old["original_obligation_digest"],
            new["original_obligation_digest"]
        );
        assert_ne!(old["source_digest"], new["source_digest"]);
        assert_ne!(old["request_digest"], new["request_digest"]);
    }

    // The new ordinary solver status cannot satisfy a stronger evidence
    // request. No file is written, including a versioned reproof request.
    let emit = root.join(".reference-proof");
    for (verdict, export) in [(true, false), (false, true), (true, true)] {
        let mut cmd = on_cli("verify", root);
        cmd.arg("--json");
        if verdict {
            cmd.arg("--verdict");
        }
        if export {
            cmd.arg("--emit-proof").arg(&emit);
        }
        adjacent_reference_refusal(
            &cmd.output().unwrap(),
            "V0002",
            "reference adjacent independent proof evidence is unavailable",
        );
        assert!(!emit.exists());
    }

    let output = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_TIMEOUT_MS", "0")
        .output()
        .unwrap();
    adjacent_reference_refusal(&output, "V0203", "solver time budget exhausted");
    let output = on_cli("verify", root)
        .arg("--json")
        .env("MESH_VERIFY_Z3", root.join("missing-z3"))
        .output()
        .unwrap();
    adjacent_reference_refusal(&output, "V0201", "could not start Z3");

    // Nonmatching genuine checked source cannot receive the new proof.
    // Retain the original QF_BV decision/refusal, including its budget.
    for (source, expected) in [
        (
            SOURCE.replace("1 + (width - 1)", "2 + (width - 1)"),
            LAW.to_owned(),
        ),
        (
            SOURCE.replace("step <= 0", "step < 0"),
            LAW.replace("step <= 0", "step < 0"),
        ),
    ] {
        let mutant = make(&source, &expected);
        assert_eq!(
            read_json(&list(mutant.path()), true)["laws"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let output = on_cli("verify", mutant.path())
            .arg("--json")
            .output()
            .unwrap();
        let report = read_json(&output, false);
        let law = &report["laws"][0];
        assert!(matches!(
            law["status"].as_str(),
            Some("unverified" | "falsified")
        ));
        assert!(law.get("reference_request").is_none());
        assert!(law.get("assurance").is_none());
        assert!(diagnostics(&output)
            .iter()
            .any(|item| matches!(item["code"].as_str(), Some("V0001" | "V0002" | "V0203"))));
    }
    let eager = make(
        &SOURCE.replace("  if width <= 0", "  let ignored = 1 / 0\n  if width <= 0"),
        LAW,
    );
    let output = on_cli("verify", eager.path())
        .arg("--json")
        .output()
        .unwrap();
    adjacent_reference_refusal(
        &output,
        "V0003",
        "unsupported integer division or remainder with eager bindings",
    );

    let inline = tempfile::tempdir().unwrap();
    write(inline.path(), "mesh.toml", MANIFEST);
    write(
        inline.path(),
        "carrier.mpl",
        &format!("pub module Meter do\n{SOURCE}end\n"),
    );
    write(inline.path(), "laws/cover.law", LAW);
    let output = on_cli("verify", inline.path())
        .arg("--json")
        .env("MESH_VERIFY_Z3", inline.path().join("missing-z3"))
        .output()
        .unwrap();
    adjacent_reference_refusal(
        &output,
        "V0002",
        "adjacent replay does not support synthesized inline module owners",
    );
}

#[test]
fn authentic_archived_round_up_ordinary_reference_cli_exact_selected_source() {
    if !pinned_solver_available() {
        return;
    }
    const SOURCE: &str = include_str!("fixtures/bind-assess-observation/project/ingest_quota.mpl");
    const LAW_FILE: &str =
        include_str!("fixtures/bind-assess-observation/project/laws-pending/division.law");
    const INVENTORY: &str =
        include_str!("fixtures/bind-assess-observation/historical/pending-inventory.json");
    const REQUIREMENT: &str = "ba590c8c70b21a9898c68b3491c3c421027bc6274feabf0d9c15b8270c890fb0";
    let inventory: Value = serde_json::from_str(INVENTORY).unwrap();
    let original_entry = inventory["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["target"]["function"] == "round_up")
        .unwrap();
    assert_eq!(original_entry["requirement_digest"], REQUIREMENT);
    let start = original_entry["location"]["start"].as_u64().unwrap() as usize;
    let end = original_entry["location"]["end"].as_u64().unwrap() as usize;
    let import = "from IngestQuota import round_up";
    let import_start = LAW_FILE.find(import).unwrap();
    let import_end = import_start + import.len();
    // Same exact selected archive law bytes and coordinates as the
    // actual-qualified native control. No authored law is edited.
    let mut isolated = LAW_FILE.as_bytes().to_vec();
    for (index, byte) in isolated.iter_mut().enumerate() {
        if !(import_start..import_end).contains(&index)
            && !(start..end).contains(&index)
            && !matches!(*byte, b'\n' | b'\r')
        {
            *byte = b' ';
        }
    }
    let isolated = String::from_utf8(isolated).unwrap();
    assert_eq!(
        &isolated[import_start..import_end],
        &LAW_FILE[import_start..import_end]
    );
    assert_eq!(&isolated[start..end], &LAW_FILE[start..end]);
    let parsed = mesh_parser::law::parse(&isolated).unwrap();
    assert_eq!(parsed.imports.len(), 1);
    assert_eq!(parsed.laws.len(), 1);
    assert_eq!(parsed.imports[0].span.start as usize, import_start);
    assert_eq!(parsed.imports[0].span.end as usize, import_end);
    assert_eq!(parsed.laws[0].span.start as usize, start);
    assert_eq!(parsed.laws[0].span.end as usize, end);
    let make = || {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "mesh.toml", "[package]\nname = \"bind-ingestquota\"\nversion = \"0.1.0\"\n[verify]\nlaw_roots = [\"laws-pending\"]\n");
        write(dir.path(), "ingest_quota.mpl", SOURCE);
        write(dir.path(), "laws-pending/division.law", &isolated);
        dir
    };
    let original = make();
    let listed = read_json(&list(original.path()), true);
    assert_eq!(
        listed["laws"].as_array().unwrap().as_slice(),
        std::slice::from_ref(original_entry)
    );
    let law = adjacent_reference_cli_report(original.path());
    let request = &law["reference_request"];
    assert_eq!(request["requirement"]["requirement_digest"], REQUIREMENT);
    assert_eq!(request["requirement"]["package"], "bind-ingestquota");
    assert_eq!(request["requirement"]["module"], "IngestQuota");
    assert_eq!(request["requirement"]["function"], "round_up");
    assert_eq!(
        request["source_digest"],
        "33da94da3fc51c95723e0e5d4133faf44c8241ab1658a0a0e7767c8a6869df53"
    );
    let fresh = make();
    assert_eq!(
        *request,
        adjacent_reference_cli_report(fresh.path())["reference_request"]
    );
    println!("authentic ordinary reference request identity: {request}");
    let emit = original.path().join(".reference-proof");
    let output = on_cli("verify", original.path())
        .args(["--json", "--verdict", "--emit-proof"])
        .arg(&emit)
        .output()
        .unwrap();
    adjacent_reference_refusal(
        &output,
        "V0002",
        "reference adjacent independent proof evidence is unavailable",
    );
    assert!(!emit.exists());
}
