#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mesh_verify_core::dependent_replay::DependentArtifact;
use mesh_verify_core::list_replay::ListArtifact;
use mesh_verify_core::proof::{Declaration, Evidence};
use mesh_verify_core::proof_replay::ProofArtifact;
use mesh_verify_core::replay::Artifact;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MANIFEST: &str = "[package]\nname = \"native-law-fixture\"\nversion = \"0.1.0\"\n";
const POLICY: &str = include_str!("fixtures/laws/policy.mpl");
const RETRY_LAW: &str = include_str!("fixtures/laws/retry.law");
const REFLEXIVITY: &str =
    "logic\ntheorem reflexive(n :: Nat) do n == n end\nproof reflexive do refl end\n";
const FLAGS: &str = include_str!("fixtures/proofs/flags.mpl");
const FLAGS_LAW: &str = include_str!("fixtures/proofs/flags.law");
const NAMED_BATCH: &str = r#"logic
theorem alpha() do number == 7 end
proof alpha do exact zeta() end
fn number() -> Nat do 7 end
theorem zeta() do number == 7 end
proof zeta do refl end
"#;
const CHOOSE_IMPL: &str = "pub fn choose(flag :: Bool, value :: Int) -> Int do\n  if flag do\n    value\n  else\n    0\n  end\nend\n";
const CHOOSE_EXPECTATION: &str = r#"from Policy import choose
law choose(enabled :: Bool, n :: Int) -> Int do
  if !enabled do
    0
  else
    n
  end
end
"#;
const CHOOSE_PROOF: &str = r#"proof choose do
  cases enabled do
    false -> refl
    true -> refl
  end
end
"#;

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mesh.toml", MANIFEST);
    write(dir.path(), "main.mpl", "fn main() do nil end\n");
    dir
}

fn retry_project() -> tempfile::TempDir {
    let dir = project();
    write(dir.path(), "policy.mpl", POLICY);
    write(dir.path(), "laws/retry.law", RETRY_LAW);
    dir
}

/// Native-only tests must run even on machines with neither reference tool.
/// Explicit nonexistent paths also prevent an accidental fallback on machines
/// where the parent proof gate has installed the pinned toolchain.
fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_meshc"));
    cmd.env_remove("MESH_VERIFY_TIMEOUT_MS")
        .env_remove("MESH_VERIFY_BUILD_BACKEND")
        .env("MESH_VERIFY_Z3", root.join("missing-z3"))
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
    cmd
}

fn verify_default(root: &Path) -> Command {
    let mut cmd = cli(root);
    cmd.arg("verify").arg(root).arg("--json");
    cmd
}

fn verify(root: &Path) -> Command {
    let mut cmd = verify_default(root);
    cmd.args(["--backend", "native"]);
    cmd
}

fn replay(root: &Path, artifact: &Path) -> Command {
    let mut cmd = cli(root);
    cmd.arg("replay").arg(artifact).arg("--json");
    cmd
}

fn run(cmd: &mut Command) -> Output {
    cmd.output().unwrap()
}

fn report(output: &Output, success: bool) -> Value {
    assert_eq!(
        output.status.success(),
        success,
        "{}",
        artifacts::command_output_text(output)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(output)))
}

fn only_law(report: &Value) -> &Value {
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 1, "{report}");
    &laws[0]
}

fn checked(law: &Value) {
    assert_eq!(law["status"], "verified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert_eq!(law["assurance"], "native_checked", "{law}");
}

fn unverified(law: &Value, reason: &str) {
    assert_eq!(law["status"], "unverified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert!(law.get("assurance").is_none(), "{law}");
    assert!(law["reason"].as_str().unwrap().contains(reason), "{law}");
}

fn diagnostic(output: &Output, code: &str) {
    assert!(
        !output.status.success(),
        "{}",
        artifacts::command_output_text(output)
    );
    let diagnostics: Vec<Value> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {line}")))
        .collect();
    assert!(
        diagnostics.iter().any(|d| d["code"] == code),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn proof_rejected(output: &Output, reason: &str, path: &str) {
    let result = report(output, false);
    let law = only_law(&result);
    unverified(law, reason);
    assert_eq!(law["proof_location"]["path"], path);
    assert_eq!(law["unsupported_at"]["path"], path);
    diagnostic(output, "V0301");
}

#[test]
fn native_retry_and_inventory_without_reference_tools() {
    let dir = retry_project();
    let root = dir.path();
    let listed = report(&run(verify(root).arg("--list")), true);
    let inventory = only_law(&listed);
    assert_eq!(
        inventory["target"],
        json!({
            "package": "native-law-fixture", "module": "Policy", "function": "retry",
            "arity": 2, "signature": "(Int, Int) -> Bool",
        })
    );
    for key in ["status", "backend", "assurance"] {
        assert!(inventory.get(key).is_none(), "{inventory}");
    }

    let verified = report(&run(&mut verify(root)), true);
    let law = only_law(&verified);
    checked(law);
    assert_eq!(law["target"], inventory["target"]);
    assert_eq!(law["requirement_digest"], inventory["requirement_digest"]);

    write(
        root,
        "policy.mpl",
        &POLICY.replace("remaining > 0", "remaining > 0 && remaining <= 8"),
    );
    let output = run(&mut verify(root));
    let falsified = report(&output, false);
    diagnostic(&output, "V0001");
    let law = only_law(&falsified);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["backend"], "native");
    assert!(law.get("assurance").is_none());
    assert_eq!(law["requirement_digest"], inventory["requirement_digest"]);
    let status = law["inputs"]["status"].as_i64().unwrap();
    // The witness uses the law's parameter name, not the implementation's.
    let left = law["inputs"]["left"].as_i64().unwrap();
    assert!(matches!(status, 429 | 503) && left > 8, "{law}");
    assert_eq!(law["expected"], true);
    assert_eq!(law["actual"], false);
}

#[test]
fn native_signed_overflow_is_not_mathematical_integer_arithmetic() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "counter.mpl",
        "pub fn increases(n :: Int) -> Bool do n + 1 > n end\n",
    );
    write(root, "laws/overflow.law", "from Counter import increases\nlaw increases(n :: Int) -> Bool do n < 9223372036854775807 end\n");
    checked(only_law(&report(&run(&mut verify(root)), true)));

    write(
        root,
        "laws/overflow.law",
        "from Counter import increases\nlaw increases(n :: Int) -> Bool do true end\n",
    );
    let output = run(&mut verify(root));
    let result = report(&output, false);
    diagnostic(&output, "V0001");
    let law = only_law(&result);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["inputs"], json!({"n": i64::MAX}));
    assert_eq!(law["actual"], false);
    assert_eq!(law["expected"], true);
}

#[test]
fn native_integer_result_and_signed_witness() {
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
    checked(only_law(&report(&run(&mut verify(root)), true)));

    write(root, "policy.mpl", "pub fn charge(credit :: Int) -> Int do\n  if credit == 10 do\n    -11\n  else\n    credit - 1\n  end\nend\n");
    let output = run(&mut verify(root));
    let result = report(&output, false);
    diagnostic(&output, "V0001");
    let law = only_law(&result);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["inputs"], json!({"credit": 10}));
    assert_eq!(law["expected"], 9);
    assert_eq!(law["actual"], -11);
}

#[test]
fn native_scalar_model_matches_compiled_machine_arithmetic() {
    use mesh_verify_core::scalar::Value as ScalarValue;
    use std::fmt::Write as _;
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    write(root, "policy.mpl", "pub fn calculate(x :: Int, y :: Int, enabled :: Bool) -> Int do\n  let shifted = x + 3\n  if enabled do shifted * 7 - y else -x + y end\nend\n");
    write(root, "laws/calculate.law", "from Policy import calculate\nlaw calculate(a :: Int, b :: Int, flag :: Bool) -> Int do\n  if flag do 7 * (3 + a) - b else b - a end\nend\n");
    let path = emit_scalar(root, &root.join(".proof"));
    let artifact = Artifact::decode(&fs::read(path).unwrap()).unwrap();
    let inputs = [
        (i64::MIN, i64::MAX, true),
        (i64::MAX, i64::MIN, true),
        (i64::MIN, 1, false),
        (i64::MAX, -1, false),
        (0, 0, true),
        (0, 0, false),
        (-429, 503, true),
        (1, -17, false),
        (12345, -987654, true),
    ];
    let mut main = String::from("from Policy import calculate\nfn main() do\n");
    let mut expected_output = String::new();
    let literal = |value: i64| {
        if value == i64::MIN {
            "(0 - 9223372036854775807 - 1)".to_owned()
        } else {
            format!("({value})")
        }
    };
    for (x, y, enabled) in inputs {
        let expected = if enabled {
            x.wrapping_add(3).wrapping_mul(7).wrapping_sub(y)
        } else {
            y.wrapping_sub(x)
        };
        let values = [
            ScalarValue::Int(x),
            ScalarValue::Int(y),
            ScalarValue::Bool(enabled),
        ];
        assert_eq!(
            artifact.model.evaluate(&values).unwrap(),
            (ScalarValue::Int(expected), ScalarValue::Int(expected))
        );
        writeln!(
            main,
            "  println(\"${{calculate({}, {}, {})}}\")",
            literal(x),
            literal(y),
            enabled
        )
        .unwrap();
        writeln!(expected_output, "{expected}").unwrap();
    }
    main.push_str("end\n");
    write(root, "main.mpl", &main);
    let binary = root.join(if cfg!(windows) {
        "scalar.exe"
    } else {
        "scalar"
    });
    let built = run(cli(root)
        .arg("build")
        .arg(root)
        .arg("--output")
        .arg(&binary));
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let executed = Command::new(binary).output().unwrap();
    assert!(
        executed.status.success(),
        "{}",
        artifacts::command_output_text(&executed)
    );
    assert_eq!(executed.stdout, expected_output.as_bytes());
}

#[test]
fn native_zero_timeout_fails_closed_even_with_verdict() {
    let dir = retry_project();
    let root = dir.path();
    let emit = root.join(".proof-artifacts");
    for options in [&[][..], &["--verdict"][..]] {
        let expired = run(verify(root)
            .env("MESH_VERIFY_TIMEOUT_MS", "0")
            .args(options)
            .arg("--emit-proof")
            .arg(&emit));
        unverified(only_law(&report(&expired, false)), "time budget");
        diagnostic(&expired, "V0203");
        assert!(!emit.exists());
    }
}

#[test]
fn native_automatic_verdict_and_independent_replay_without_reference_tools() {
    let dir = retry_project();
    let root = dir.path();
    let result = report(&run(verify(root).arg("--verdict")), true);
    let law = only_law(&result);
    assert_eq!(law["status"], "verified");
    assert_eq!(law["backend"], "native");
    assert_eq!(law["assurance"], "native_second_checker");

    let emit = root.join(".proof-artifacts");
    let result = report(
        &run(verify(root).args(["--verdict", "--emit-proof"]).arg(&emit)),
        true,
    );
    assert_eq!(only_law(&result), law);
    let paths: Vec<_> = fs::read_dir(&emit)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    let path = &paths[0];

    let same_checker = report(&run(&mut replay(root, path)), true);
    replay_status(&same_checker, "not_checked", "verified");
    let detached = report(&run(replay(root, path).arg("--verdict")), true);
    let matched = report(
        &run(replay(root, path)
            .args(["--verdict", "--project"])
            .arg(root)),
        true,
    );
    for (result, project_match) in [(&detached, "not_checked"), (&matched, "matched")] {
        assert_eq!(result["format"], "mesh-native-replay-report");
        assert_eq!(result["status"], "verified");
        assert_eq!(result["project_match"], project_match);
        assert_eq!(result["assurance"], "native_second_checker");
        assert_eq!(result["independent_verdict"], true);
        assert_eq!(result["requirement"], same_checker["requirement"]);
        assert_eq!(
            result["obligation_digest"],
            same_checker["obligation_digest"]
        );
    }

    // Neither successful detached evidence nor the second checker can excuse
    // a stale project obligation or a falsified current law.
    write(
        root,
        "policy.mpl",
        &POLICY.replace("remaining > 0", "remaining > 0 && remaining <= 8"),
    );
    let stale = run(replay(root, path)
        .args(["--verdict", "--project"])
        .arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    let output = run(verify(root).arg("--verdict"));
    let result = report(&output, false);
    let law = only_law(&result);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["backend"], "native");
    assert!(law.get("assurance").is_none());
    diagnostic(&output, "V0001");
}

#[test]
fn native_authored_list_induction_checks_proof_and_implementation() {
    let dir = project();
    let root = dir.path();
    let path = "laws/flags.law";
    write(root, "flags.mpl", FLAGS);
    write(root, path, FLAGS_LAW);
    let result = report(&run(&mut verify(root)), true);
    let law = only_law(&result);
    checked(law);
    assert_eq!(law["proof_location"]["path"], path);

    // Concrete list proofs have their own typed replay format.
    let emit = root.join(".proof-artifacts");
    let artifact_path = emit_checked(root, &emit, 1);
    let bytes = fs::read(&artifact_path).unwrap();
    let artifact = ListArtifact::decode(&bytes).unwrap();
    assert_eq!(artifact.encode().unwrap(), bytes);
    for (project, expected_match) in [(None, "not_checked"), (Some(root), "matched")] {
        let mut command = replay(root, &artifact_path);
        if let Some(project) = project {
            command.arg("--project").arg(project);
        }
        let result = report(&run(&mut command), true);
        replay_status(&result, expected_match, "verified");
        assert_eq!(
            result["requirement"],
            serde_json::to_value(&artifact.requirement).unwrap()
        );
        assert_eq!(result["obligation_digest"], artifact.obligation_digest);
    }
    assert_fresh_native_verdict(root, &artifact_path, 1);
    assert_native_replay_independent(root, &artifact_path);

    // The law remains true, but using the induction hypothesis in the wrong
    // branch must fail rather than silently falling back to an automatic check.
    write(
        root,
        path,
        &FLAGS_LAW.replace(
            "false -> exact ih\n        true -> refl",
            "false -> refl\n        true -> exact ih",
        ),
    );
    proof_rejected(
        &run(&mut verify(root)),
        "native list proof did not check",
        path,
    );
    assert!(
        !run(replay(root, &artifact_path).arg("--project").arg(root))
            .status
            .success()
    );

    write(root, path, FLAGS_LAW);
    write(
        root,
        "flags.mpl",
        &FLAGS.replace("        xs\n", "        []\n"),
    );
    proof_rejected(
        &run(&mut verify(root)),
        "native list proof did not check",
        path,
    );
}

#[test]
fn native_structural_list_accumulator_verdict_and_secondary_limit() {
    let dir = project();
    let root = dir.path();
    let implementation = r#"fn reverse_acc(xs :: List<Int>, acc :: List<Int>) -> List<Int> do
  case xs do
    [] -> acc
    head :: tail -> reverse_acc(tail, List.concat([head], acc))
  end
end
pub fn sample() -> List<Int> do reverse_acc([1, 2], []) end
"#;
    write(root, "policy.mpl", implementation);
    write(root, "laws/sample.law", "from Policy import sample\nlaw sample() -> List<Int> do [2, 1] end\nproof sample do refl end\n");
    // Generalized list induction validates the changing accumulator through
    // both checkers, including the exact evidence from standalone replay.
    let artifact = emit_checked(root, &root.join(".accumulator-artifact"), 1);
    assert_fresh_native_verdict(root, &artifact, 1);
    assert_native_replay_independent(root, &artifact);

    // The independent adapter still restricts recursive calls to the direct
    // matched tail, not an alias. Primary success must not be downgraded to
    // positive assurance if the separately requested check cannot finish.
    write(root, "policy.mpl", &implementation.replace(
        "head :: tail -> reverse_acc(tail, List.concat([head], acc))",
        "head :: tail ->\n      let rest = tail\n      reverse_acc(rest, List.concat([head], acc))",
    ));
    let primary = report(&run(&mut verify(root)), true);
    checked(only_law(&primary));
    let emit = root.join(".rejected-verdict");
    for args in [&[][..], &["--emit-proof", emit.to_str().unwrap()][..]] {
        let output = run(verify(root).arg("--verdict").args(args));
        let result = report(&output, false);
        unverified(only_law(&result), "UnsupportedRecursion");
        diagnostic(&output, "V0302");
        assert!(!emit.exists());
    }
    let path = emit_checked(root, &root.join(".primary-artifact"), 1);
    let independent = run(replay(root, &path).arg("--verdict"));
    diagnostic(&independent, "V0302");
}

#[test]
fn native_authored_scalar_bool_cases_check_both_branches_and_evidence() {
    let dir = project();
    let root = dir.path();
    let path = "laws/choose.law";
    let expectation = CHOOSE_EXPECTATION;
    let proof = CHOOSE_PROOF;
    write(root, "policy.mpl", CHOOSE_IMPL);
    write(root, path, &format!("{expectation}{proof}"));
    let result = report(&run(&mut verify(root)), true);
    let law = only_law(&result);
    checked(law);
    assert_eq!(law["proof_location"]["path"], path);

    // These terms agree only after the Bool split: Refl alone is not evidence.
    write(
        root,
        path,
        &format!("{expectation}proof choose do refl end\n"),
    );
    proof_rejected(
        &run(&mut verify(root)),
        "native result proof did not check",
        path,
    );

    for invalid in [
        expectation.replace("    0\n", "    1\n"),
        expectation.replace("    n\n", "    n + 1\n"),
    ] {
        write(root, path, &format!("{invalid}{proof}"));
        proof_rejected(
            &run(&mut verify(root)),
            "native result proof did not check",
            path,
        );
    }
}

#[test]
fn native_authored_scalar_reflexivity_checks_implementation() {
    let dir = project();
    let root = dir.path();
    let path = "laws/shift.law";
    write(
        root,
        "policy.mpl",
        "pub fn shift(value :: Int) -> Int do value - 1 end\n",
    );
    write(
        root,
        path,
        "from Policy import shift\nlaw shift(n :: Int) -> Int do n - 1 end\nproof shift do refl end\n",
    );
    let result = report(&run(&mut verify(root)), true);
    let law = only_law(&result);
    checked(law);
    assert_eq!(law["proof_location"]["path"], path);

    write(
        root,
        "policy.mpl",
        "pub fn shift(value :: Int) -> Int do value - 2 end\n",
    );
    proof_rejected(
        &run(&mut verify(root)),
        "native result proof did not check",
        path,
    );
}

#[test]
fn native_compiled_generic_tree_proofs_use_checked_imports() {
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
        "laws/parametric.law",
        include_str!("fixtures/proofs/native_generics/parametric.law"),
    );
    write(
        root,
        "laws/concrete.law",
        include_str!("fixtures/proofs/native_generics/concrete.law"),
    );
    let output = run(&mut verify(root));
    let result = report(&output, true);
    let laws = result["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 4);
    for law in laws {
        checked(law);
    }
    let proof = include_str!("fixtures/proofs/native_generics/parametric.law");
    write(
        root,
        "laws/parametric.law",
        &proof.replace(
            "rewrite ih_left do rewrite ih_right do refl end end",
            "refl",
        ),
    );
    assert!(!run(&mut verify(root)).status.success());
}

#[test]
fn native_compiled_indexed_vectors_use_checked_indices() {
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/proofs/indexed_native/vector.mpl");
    write(root, "vector.mpl", source);
    write(
        root,
        "main.mpl",
        include_str!("fixtures/proofs/indexed_native/main.mpl"),
    );
    for (name, proof) in [
        (
            "laws/first.law",
            include_str!("fixtures/proofs/indexed_native/first.law"),
        ),
        (
            "laws/parametric.law",
            include_str!("fixtures/proofs/indexed_native/parametric.law"),
        ),
        (
            "laws/copy.law",
            include_str!("fixtures/proofs/indexed_native/copy.law"),
        ),
    ] {
        write(root, name, proof);
    }
    let result = report(&run(&mut verify(root)), true);
    let laws = result["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 3);
    for law in laws {
        checked(law);
    }
    let proof = include_str!("fixtures/proofs/indexed_native/copy.law");
    write(
        root,
        "laws/copy.law",
        &proof.replace("exact congr(Vec.Push(head), ih)", "refl"),
    );
    assert!(!run(&mut verify(root)).status.success());
}

#[test]
fn native_named_open_goals_remain_unverified_in_both_calculi() {
    for source in [
        REFLEXIVITY,
        "logic\ntheorem reflexive(T :: Type, x :: T) do x == x end\nproof reflexive do refl end\n",
    ] {
        let dir = project();
        let root = dir.path();
        let path = "laws/reflexive.law";
        write(root, path, source);
        checked(only_law(&report(&run(&mut verify(root)), true)));

        write(root, path, &source.replace("do refl end", "do goal end"));
        let output = run(&mut verify(root));
        let result = report(&output, false);
        let law = only_law(&result);
        unverified(law, "open Mesh proof goal: ⊢");
        assert_eq!(law["access"], "theorem");
        assert_eq!(law["proof_location"]["path"], path);
        assert_eq!(law["unsupported_at"], law["proof_location"]);
        diagnostic(&output, "V0002");
        assert!(!String::from_utf8_lossy(&output.stderr).contains("V0003"));
    }
}

#[test]
fn native_named_theorem_offline_verdict_and_reference_requirement() {
    let dir = project();
    let root = dir.path();
    write(root, "laws/reflexive.law", REFLEXIVITY);
    let result = report(&run(&mut verify(root)), true);
    let law = only_law(&result);
    checked(law);
    assert_eq!(law["target"]["function"], "reflexive");
    assert_eq!(law["access"], "theorem");

    // The explicit reference verdict still requires Lean and ConLeche.
    let missing = run(verify_default(root).args(["--backend", "reference", "--verdict"]));
    diagnostic(&missing, "V0202");

    // A single named theorem is a batch of one, not an automatic scalar law.
    let emit = root.join(".proof-artifacts");
    let path = emit_checked(root, &emit, 1);
    let artifact = read_proof_artifact(&path);
    assert_fresh_native_verdict(root, &path, 1);
    assert_eq!(artifact.requirements.len(), 1);
    assert_eq!(artifact.requirements[0].requirement.function, "reflexive");
    assert_proof_replay(
        &report(&run(&mut replay(root, &path)), true),
        &artifact,
        "not_checked",
        "verified",
    );

    write(
        root,
        "laws/reflexive.law",
        &REFLEXIVITY.replace("n == n", "n == 0"),
    );
    let output = run(&mut verify(root));
    let rejected = report(&output, false);
    let law = only_law(&rejected);
    assert_eq!(law["status"], "unverified");
    assert_eq!(law["backend"], "native");
    assert!(law.get("assurance").is_none());
    assert_eq!(law["unsupported_at"]["path"], "laws/reflexive.law");
    diagnostic(&output, "V0301");
}

fn emit_scalar(root: &Path, directory: &Path) -> PathBuf {
    emit_checked(root, directory, 1)
}

fn emit_checked(root: &Path, directory: &Path, expected_laws: usize) -> PathBuf {
    let result = report(&run(verify(root).arg("--emit-proof").arg(directory)), true);
    let laws = result["laws"].as_array().unwrap();
    assert_eq!(laws.len(), expected_laws, "{result}");
    for law in laws {
        checked(law);
    }
    let paths: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    paths.into_iter().next().unwrap()
}

fn replay_status(result: &Value, project_match: &str, status: &str) {
    assert_eq!(result["format"], "mesh-native-replay-report");
    assert_eq!(result["status"], status, "{result}");
    assert_eq!(result["project_match"], project_match, "{result}");
    assert_eq!(result["assurance"], "native_replay");
    assert_eq!(result["independent_verdict"], false);
}

fn read_proof_artifact(path: &Path) -> ProofArtifact {
    let bytes = fs::read(path).unwrap();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["format"], "mesh-native-proof-replay");
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("Proof_{:x}.mesh-proof.json", Sha256::digest(&bytes))
    );
    let artifact = ProofArtifact::decode(&bytes).unwrap();
    assert_eq!(artifact.encode().unwrap(), bytes);
    artifact
}

fn assert_proof_replay(
    result: &Value,
    artifact: &ProofArtifact,
    project_match: &str,
    status: &str,
) {
    replay_status(result, project_match, status);
    assert!(result.get("requirement").is_none(), "{result}");
    assert_eq!(
        result["requirements"],
        serde_json::to_value(&artifact.requirements).unwrap()
    );
    assert_eq!(result["obligation_digest"], artifact.obligation_digest);
}

fn assert_proof_inventory(artifact: &ProofArtifact, inventory: &Value) {
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(artifact.requirements.len(), laws.len(), "{inventory}");
    for (request, law) in artifact.requirements.iter().zip(laws) {
        let target = &law["target"];
        assert_eq!(
            serde_json::to_value(&request.requirement).unwrap(),
            json!({
                "package": target["package"], "module": target["module"],
                "function": target["function"], "arity": target["arity"],
                "signature": target["signature"], "access": law["access"],
                "requirement_digest": law["requirement_digest"],
            })
        );
    }
}

fn assert_fresh_native_verdict(root: &Path, ordinary: &Path, expected_laws: usize) {
    let report_no_emit = report(&run(verify(root).arg("--verdict")), true);
    let laws = report_no_emit["laws"].as_array().unwrap();
    assert_eq!(laws.len(), expected_laws, "{report_no_emit}");
    for law in laws {
        assert_eq!(law["status"], "verified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert_eq!(law["assurance"], "native_second_checker", "{law}");
    }
    let emit = root.join(".fresh-verdict-artifacts");
    let report_with_emit = report(
        &run(verify(root).arg("--verdict").arg("--emit-proof").arg(&emit)),
        true,
    );
    assert_eq!(report_no_emit, report_with_emit);
    let mut paths = fs::read_dir(&emit).unwrap();
    let artifact = paths.next().unwrap().unwrap().path();
    assert!(paths.next().is_none());
    assert_eq!(artifact.file_name(), ordinary.file_name());
    assert_eq!(fs::read(artifact).unwrap(), fs::read(ordinary).unwrap());
}

fn assert_native_replay_independent(root: &Path, path: &Path) {
    for (project, expected_match) in [(None, "not_checked"), (Some(root), "matched")] {
        let mut command = replay(root, path);
        command.arg("--verdict");
        if let Some(project) = project {
            command.arg("--project").arg(project);
        }
        let result = report(&run(&mut command), true);
        assert_eq!(result["status"], "verified");
        assert_eq!(result["project_match"], expected_match);
        assert_eq!(result["assurance"], "native_second_checker");
        assert_eq!(result["independent_verdict"], true);
    }
}

#[test]
fn native_named_batch_artifact_replays_exact_full_theorem_coverage() {
    let dir = project();
    let root = dir.path();
    let source = "laws/batch.law";
    write(root, source, NAMED_BATCH);
    let emit = root.join(".proof-artifacts");
    let path = emit_checked(root, &emit, 2);
    let artifact = read_proof_artifact(&path);
    assert_proof_inventory(&artifact, &report(&run(verify(root).arg("--list")), true));
    assert_eq!(
        artifact
            .requirements
            .iter()
            .map(|r| r.requirement.function.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "zeta"]
    );
    assert_ne!(
        artifact.requirements[0].theorem,
        artifact.requirements[1].theorem
    );
    assert_eq!(artifact.declarations.len(), 3);
    let alpha = artifact.requirements[0].theorem;
    let zeta = artifact.requirements[1].theorem;
    assert!(artifact.declarations.iter().any(|declaration| matches!(
        declaration,
        Declaration::Theorem { id, evidence: Evidence::Theorem(callee), .. }
            if *id == alpha && *callee == zeta
    )));
    assert!(artifact.declarations.iter().any(|declaration| matches!(
        declaration,
        Declaration::Theorem { id, evidence: Evidence::Refl, .. } if *id == zeta
    )));
    assert_eq!(emit_checked(root, &emit, 2), path);
    assert_fresh_native_verdict(root, &path, 2);
    assert_native_replay_independent(root, &path);

    let matched = || run(replay(root, &path).arg("--project").arg(root));
    assert_proof_replay(&report(&matched(), true), &artifact, "matched", "verified");
    assert_proof_replay(
        &report(&run(&mut replay(root, &path)), true),
        &artifact,
        "not_checked",
        "verified",
    );

    // Requiring the same theorems with a different, still true proposition,
    // removing one theorem, or adding one theorem all invalidate this batch.
    for (candidate, count) in [
        (NAMED_BATCH.replace("number == 7", "number == number"), 2),
        (
            NAMED_BATCH.replace(
                "theorem alpha() do number == 7 end\nproof alpha do exact zeta() end\n",
                "",
            ),
            1,
        ),
        (
            format!("{NAMED_BATCH}theorem extra() do 0 == 0 end\nproof extra do refl end\n"),
            3,
        ),
    ] {
        write(root, source, &candidate);
        let current = report(&run(&mut verify(root)), true);
        let laws = current["laws"].as_array().unwrap();
        assert_eq!(laws.len(), count, "{current}");
        for law in laws {
            checked(law);
        }
        let stale = matched();
        assert_proof_replay(
            &report(&stale, false),
            &artifact,
            "not_matched",
            "unverified",
        );
        diagnostic(&stale, "V0302");
        assert!(String::from_utf8_lossy(&stale.stderr)
            .contains("requirements do not match the checked project"));
    }

    // A true proposition with a broken current proof must not be accepted
    // merely because the original artifact supplied valid evidence.
    write(
        root,
        source,
        &NAMED_BATCH.replace(
            "proof zeta do refl end",
            "proof zeta do exact True.intro end",
        ),
    );
    let invalid = matched();
    assert_proof_replay(
        &report(&invalid, false),
        &artifact,
        "not_matched",
        "unverified",
    );
    diagnostic(&invalid, "V0301");
    let invalid_emit = root.join(".invalid-artifacts");
    let rejected = run(verify(root)
        .arg("--verdict")
        .arg("--emit-proof")
        .arg(&invalid_emit));
    let result = report(&rejected, false);
    for law in result["laws"].as_array().unwrap() {
        assert_eq!(law["status"], "unverified", "{law}");
        assert!(law.get("assurance").is_none(), "{law}");
    }
    diagnostic(&rejected, "V0301");
    assert!(!invalid_emit.exists());
    assert_proof_replay(
        &report(&run(&mut replay(root, &path)), true),
        &artifact,
        "not_checked",
        "verified",
    );
    write(root, source, NAMED_BATCH);
    assert_proof_replay(&report(&matched(), true), &artifact, "matched", "verified");

    // Raw serialization deliberately bypasses checked encoding. Detached
    // replay must reject omitted requirements, missing declarations and
    // invalid proof evidence independently of the current source files.
    let altered = root.join(".mutated.mesh-proof.json");
    let mut omitted = artifact.clone();
    omitted.requirements.pop().unwrap();
    let mut missing = artifact.clone();
    let missing_id = missing.requirements[0].theorem;
    missing
        .declarations
        .retain(|d| !matches!(d, Declaration::Theorem { id, .. } if *id == missing_id));
    let mut forged = artifact.clone();
    let Declaration::Theorem { evidence, .. } = forged
        .declarations
        .iter_mut()
        .find(|d| matches!(d, Declaration::Theorem { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    *evidence = Evidence::Truth;
    for (invalid, reason) in [
        (omitted, "theorem has no requirement"),
        (missing, "requirement refers to missing theorem"),
        (forged, "invalid proof replay evidence"),
    ] {
        fs::write(&altered, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let rejected = run(&mut replay(root, &altered));
        diagnostic(&rejected, "V0302");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(reason),
            "{}",
            artifacts::command_output_text(&rejected)
        );
    }
}

const CONTEXT_AUTHORED: &str = include_str!("fixtures/context/context_authored.mpl");
const CONTEXT_ADJUST: &str = include_str!("fixtures/context/context_authored_adjust.law");
const CONTEXT_CHOOSE: &str = include_str!("fixtures/context/context_authored_choose.law");
const CONTEXT_LAW: &str = "laws/context_authored.law";

fn contextual_project(law: &str) -> tempfile::TempDir {
    let dir = project();
    write(dir.path(), "context_authored.mpl", CONTEXT_AUTHORED);
    write(dir.path(), CONTEXT_LAW, law);
    dir
}

fn check_contextual_dependent_artifact(
    root: &Path,
    path: &Path,
    access: &str,
) -> DependentArtifact {
    use mesh_verify_core::dependent::{Declaration as D, Expr, GlobalId, Node};

    let bytes = fs::read(path).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("Proof_{:x}.mesh-proof.json", Sha256::digest(&bytes))
    );
    let artifact = DependentArtifact::decode(&bytes).unwrap();
    assert_eq!(artifact.encode().unwrap(), bytes);
    assert!(artifact.source_model_digest.is_some());
    let [request] = artifact.requirements.as_slice() else {
        panic!("expected one contextual result requirement");
    };
    let inventory = report(&run(verify(root).arg("--list")), true);
    let law = only_law(&inventory);
    let target = &law["target"];
    assert_eq!(
        serde_json::to_value(&request.requirement).unwrap(),
        json!({
            "package": target["package"], "module": target["module"], "function": target["function"],
            "arity": target["arity"], "signature": target["signature"], "access": access,
            "requirement_digest": law["requirement_digest"],
        })
    );

    // These two fixtures have no admitted helper definitions. Confirm that
    // the theorem is over both exact root applications and the full arity,
    // rather than an equality of a single root with itself.
    let [.., D::Definition { id: actual, .. }, D::Definition { id: expected, .. }, D::Theorem {
        id, proposition, ..
    }] = artifact.declarations.as_slice()
    else {
        panic!("expected two executable definitions then an authored theorem");
    };
    assert_ne!(actual, expected);
    assert_eq!(*id, request.theorem);
    let mut eq = proposition;
    let arity = request.requirement.arity;
    for _ in 0..arity {
        let Node::Pi(_, body) = eq.node() else {
            panic!("missing theorem parameter");
        };
        eq = body;
    }
    let Node::Eq(_, left, right) = eq.node() else {
        panic!("expected result equality");
    };
    fn application(mut expression: &Expr, arity: usize) -> GlobalId {
        for index in 0..arity {
            let Node::App(head, arg) = expression.node() else {
                panic!("missing root argument");
            };
            assert!(matches!(arg.node(), Node::Local(i) if *i as usize == index));
            expression = head;
        }
        let Node::Global(id) = expression.node() else {
            panic!("not a root application");
        };
        *id
    }
    assert_eq!(application(left, arity), *actual);
    assert_eq!(application(right, arity), *expected);
    artifact
}

#[test]
fn native_contextual_authored_results_have_checked_bound_evidence() {
    // Both a public transition and a private Bool-case result route through
    // the native dependent checker even with Lean and Z3 explicitly absent.
    artifacts::ensure_mesh_rt_staticlib();
    for (law, access) in [(CONTEXT_ADJUST, "public"), (CONTEXT_CHOOSE, "private")] {
        let dir = contextual_project(law);
        let root = dir.path();
        let test = "tests/context_authored.test.mpl";
        write(
            root,
            test,
            include_str!("fixtures/context/context_authored.test.mpl"),
        );
        let tested = run(cli(root).arg("test").arg(root.join(test)));
        assert!(
            tested.status.success(),
            "{}",
            artifacts::command_output_text(&tested)
        );
        let stdout = String::from_utf8_lossy(&tested.stdout);
        assert!(stdout.contains("compiled authored contextual products and each sum tag"));
        assert!(stdout.contains("compiled private contextual Bool cases"));

        // A missing reference checker cannot silently switch to native.
        let absent = root.join(".missing-reference");
        let missing = run(verify_default(root)
            .args(["--backend", "reference", "--verdict", "--emit-proof"])
            .arg(&absent));
        diagnostic(&missing, "V0202");
        let missing_report = report(&missing, false);
        assert_eq!(only_law(&missing_report)["status"], "unverified");
        assert!(!absent.exists());

        let directory = root.join(".artifacts");
        let path = emit_checked(root, &directory, 1);
        let artifact = check_contextual_dependent_artifact(root, &path, access);
        assert_eq!(emit_checked(root, &directory, 1), path);
        assert_fresh_native_verdict(root, &path, 1);
        assert_native_replay_independent(root, &path);
        for (project, expected_match) in [(None, "not_checked"), (Some(root), "matched")] {
            let mut command = replay(root, &path);
            if let Some(project) = project {
                command.arg("--project").arg(project);
            }
            let result = report(&run(&mut command), true);
            replay_status(&result, expected_match, "verified");
            assert_eq!(
                result["requirements"],
                serde_json::to_value(&artifact.requirements).unwrap()
            );
            assert_eq!(result["obligation_digest"], artifact.obligation_digest);
        }
    }
}

#[test]
fn native_contextual_nullary_sum_payloads_check_and_replay() {
    let dir = project();
    let root = dir.path();
    let implementation = r#"pub type Shade do
  Pale
  Dark
end

pub type Swatch do
  Blank
  Painted(Shade)
end

pub fn intensity(swatch :: Swatch) -> Int do
  case swatch do
    Blank -> 0
    Painted(Pale) -> 1
    Painted(Dark) -> 2
  end
end
"#;
    let law = r#"context from Palette import Swatch
context from Palette import Shade
from Palette import intensity
law intensity(sample :: Swatch) -> Int do
  case sample do
    Blank -> 0
    Painted(Pale) -> 1
    Painted(Dark) -> 2
  end
end
proof intensity do refl end
"#;
    write(root, "palette.mpl", implementation);
    write(root, CONTEXT_LAW, law);
    let test = "tests/palette.test.mpl";
    write(
        root,
        test,
        r#"from Palette import Shade, Swatch, intensity

test("compiled nested enum payload tags") do
  assert_eq(intensity(Blank), 0)
  assert_eq(intensity(Painted(Pale)), 1)
  assert_eq(intensity(Painted(Dark)), 2)
end
"#,
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = run(cli(root).arg("test").arg(root.join(test)));
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(String::from_utf8_lossy(&tested.stdout).contains("compiled nested enum payload tags"));

    let listed = run(verify(root).arg("--list"));
    let inventory = report(&listed, true);
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, &listed.stdout).unwrap();
    let artifact = emit_checked(root, &root.join(".artifacts"), 1);
    check_contextual_dependent_artifact(root, &artifact, "public");
    assert_fresh_native_verdict(root, &artifact, 1);
    assert_native_replay_independent(root, &artifact);
    let matched = run(replay(root, &artifact)
        .arg("--project")
        .arg(root)
        .arg("--preserve")
        .arg(&baseline));
    let result = report(&matched, true);
    replay_status(&result, "matched", "verified");
    assert_eq!(result["preservation"]["preserved"], true);
    assert_eq!(
        only_law(&inventory)["target"]["signature"],
        "(Swatch) -> Int"
    );

    // A different ordinary expected value is not reflexivity.
    write(
        root,
        CONTEXT_LAW,
        &law.replace("Painted(Dark) -> 2", "Painted(Dark) -> 3"),
    );
    let refused = root.join(".different-result");
    let output = run(verify(root).arg("--emit-proof").arg(&refused));
    assert_eq!(only_law(&report(&output, false))["status"], "unverified");
    assert!(!refused.exists());

    // A payload-carrying nested sum remains outside this finite fragment.
    write(
        root,
        "palette.mpl",
        &implementation
            .replace("  Dark\n", "  Dark(Int)\n")
            .replace("Painted(Dark)", "Painted(Dark(_))"),
    );
    write(
        root,
        CONTEXT_LAW,
        &law.replace("Painted(Dark)", "Painted(Dark(_))"),
    );
    let evidence = root.join(".unsupported");
    let output = run(verify(root).arg("--emit-proof").arg(&evidence));
    unverified(only_law(&report(&output, false)), "checked field");
    diagnostic(&output, "V0002");
    assert!(!evidence.exists());
}

#[test]
fn native_contextual_nested_cases_and_export_no_clobber() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "context_nested.mpl",
        include_str!("fixtures/context/context_nested.mpl"),
    );
    let source = "laws/context_nested.law";
    let law = include_str!("fixtures/context/context_nested.law");
    write(root, source, law);
    let test = "tests/context_nested.test.mpl";
    write(
        root,
        test,
        include_str!("fixtures/context/context_nested.test.mpl"),
    );
    artifacts::ensure_mesh_rt_staticlib();
    let tested = run(cli(root).arg("test").arg(root.join(test)));
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(
        String::from_utf8_lossy(&tested.stdout).contains("compiled nested contextual Bool cases")
    );

    let directory = root.join(".nested-artifacts");
    let path = emit_checked(root, &directory, 1);
    check_contextual_dependent_artifact(root, &path, "public");
    assert_eq!(emit_checked(root, &directory, 1), path);
    assert_fresh_native_verdict(root, &path, 1);
    assert_native_replay_independent(root, &path);

    // A repeated split is outside the authored cases subset.
    write(root, source, &law.replacen("cases left", "cases right", 1));
    report(&run(verify(root).arg("--list")), true);
    for verdict in [false, true] {
        let evidence = root.join(format!(".repeated-{verdict}"));
        let mut command = verify(root);
        command.arg("--emit-proof").arg(&evidence);
        if verdict {
            command.arg("--verdict");
        }
        let output = run(&mut command);
        unverified(
            only_law(&report(&output, false)),
            "cases requires an available Bool parameter",
        );
        diagnostic(&output, "V0002");
        assert!(!evidence.exists());
    }

    // A checked export must leave an occupied output path untouched.
    write(root, source, law);
    let occupied = b"existing local file\n".to_vec();
    fs::write(&path, &occupied).unwrap();
    for verdict in [false, true] {
        let mut command = verify(root);
        command.arg("--emit-proof").arg(&directory);
        if verdict {
            command.arg("--verdict");
        }
        let output = run(&mut command);
        unverified(only_law(&report(&output, false)), "proof artifact differs");
        assert_eq!(fs::read(&path).unwrap(), occupied);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    }
}

#[test]
fn native_contextual_authored_wrong_results_and_unsupported_models_refuse() {
    let dir = contextual_project(CONTEXT_ADJUST);
    let root = dir.path();
    for (name, from, to) in [
        ("field", "ready: r.ready", "ready: !r.ready"),
        ("payload", "Count(original)", "Count(original + 1)"),
        ("tag", "}, Waiting, values)", "}, Count(r.amount), values)"),
        ("tuple", "(original, r.ready)", "(original + 1, r.ready)"),
    ] {
        assert!(CONTEXT_ADJUST.contains(from));
        write(root, CONTEXT_LAW, &CONTEXT_ADJUST.replacen(from, to, 1));
        report(&run(verify(root).arg("--list")), true);
        for independent in [false, true] {
            let evidence = root.join(format!(".wrong-{name}-{independent}"));
            let mut command = verify(root);
            command.arg("--emit-proof").arg(&evidence);
            if independent {
                command.arg("--verdict");
            }
            let output = run(&mut command);
            proof_rejected(
                &output,
                "native contextual result proof did not check",
                CONTEXT_LAW,
            );
            assert!(!evidence.exists());
        }
    }

    let bad_refl = CONTEXT_CHOOSE.replace(
        "cases enabled do
    false -> refl
    true -> refl
  end",
        "refl",
    );
    let bad_branch = CONTEXT_CHOOSE.replace("Flag(active)", "Flag(!active)");
    for (i, law) in [bad_refl, bad_branch].iter().enumerate() {
        write(root, CONTEXT_LAW, law);
        report(&run(verify(root).arg("--list")), true);
        let evidence = root.join(format!(".wrong-choose-{i}"));
        let rejected = run(verify(root)
            .args(["--verdict", "--emit-proof"])
            .arg(&evidence));
        proof_rejected(
            &rejected,
            "native contextual result proof did not check",
            CONTEXT_LAW,
        );
        assert!(!evidence.exists());
    }

    let missing = CONTEXT_CHOOSE.split("proof choose").next().unwrap();
    let unsupported = format!(
        "{missing}proof choose do exact enabled end
"
    );
    let non_bool = CONTEXT_CHOOSE.replace("cases enabled", "cases values");
    let list_intermediate = CONTEXT_CHOOSE.replace(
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
        write(root, CONTEXT_LAW, law);
        report(&run(verify(root).arg("--list")), true);
        let evidence = root.join(format!(".unsupported-{i}"));
        let output = run(verify(root)
            .args(["--verdict", "--emit-proof"])
            .arg(&evidence));
        unverified(only_law(&report(&output, false)), reason);
        diagnostic(&output, "V0002");
        assert!(!evidence.exists());
    }

    write(root, CONTEXT_LAW, CONTEXT_CHOOSE);
    let implementation = CONTEXT_AUTHORED.replace("    Count(n)\n", "    Count(payload(n))\n");
    write(
        root,
        "context_authored.mpl",
        &format!("{implementation}\nfn payload(n :: Int) -> Int = n\n"),
    );
    let evidence = root.join(".helper-good");
    let good = emit_checked(root, &evidence, 1);
    assert_native_replay_independent(root, &good);
    write(
        root,
        "context_authored.mpl",
        &format!(
            "{implementation}\nfn payload(n :: Int) -> Int do\n  let discarded = [n]\n  n\nend\n"
        ),
    );
    let evidence = root.join(".helper-list");
    let output = run(verify(root)
        .args(["--verdict", "--emit-proof"])
        .arg(&evidence));
    unverified(
        only_law(&report(&output, false)),
        "term outside the total concrete model subset",
    );
    diagnostic(&output, "V0002");
    assert!(!evidence.exists());
}

#[test]
fn native_contextual_project_replay_rechecks_current_requirement_model_and_proof() {
    let dir = contextual_project(CONTEXT_CHOOSE);
    let root = dir.path();
    let path = emit_checked(root, &root.join(".saved"), 1);
    let matched = || run(replay(root, &path).arg("--project").arg(root));
    replay_status(&report(&matched(), true), "matched", "verified");

    // Equivalent revised requirement, still proved by the current case
    // script. The saved proof must not authorize a different requirement.
    let changed_law = CONTEXT_CHOOSE.replace(
        "if !enabled do
    Flag(active)
  else
    Count(n)",
        "if enabled do
    Count(n)
  else
    Flag(active)",
    );
    write(root, CONTEXT_LAW, &changed_law);
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = matched();
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    write(root, CONTEXT_LAW, CONTEXT_CHOOSE);

    // Equivalent revised implementation and a changed selected family
    // layout each yield a fresh checked model, not the saved one.
    let changed_body = CONTEXT_AUTHORED.replace(
        "if ready do
    Count(n)
  else
    Flag(active)",
        "if !ready do
    Flag(active)
  else
    Count(n)",
    );
    let changed_layout = CONTEXT_AUTHORED.replace(
        "  Waiting
",
        "  Waiting
  Paused
",
    );
    // Adding a constructor also requires the independently compiled adjust
    // function's match to stay exhaustive (choose does not use this branch).
    let changed_layout = changed_layout.replace(
        "    Flag(active) -> (Reading {",
        "    Paused -> (reading, Paused, pair)
    Flag(active) -> (Reading {",
    );
    for implementation in [changed_body, changed_layout] {
        assert_ne!(implementation, CONTEXT_AUTHORED);
        write(root, "context_authored.mpl", &implementation);
        checked(only_law(&report(&run(&mut verify(root)), true)));
        let stale = matched();
        replay_status(&report(&stale, false), "not_matched", "unverified");
        diagnostic(&stale, "V0302");
    }
    write(root, "context_authored.mpl", CONTEXT_AUTHORED);

    // A bad current authored proof of the *same* true requirement is not
    // replaced by the previously checked artifact.
    write(
        root,
        CONTEXT_LAW,
        &CONTEXT_CHOOSE.replace(
            "cases enabled do
    false -> refl
    true -> refl
  end",
            "refl",
        ),
    );
    let rejected = matched();
    replay_status(&report(&rejected, false), "not_matched", "unverified");
    diagnostic(&rejected, "V0301");
    write(
        root,
        CONTEXT_LAW,
        CONTEXT_CHOOSE.split("proof choose").next().unwrap(),
    );
    let missing = matched();
    replay_status(&report(&missing, false), "not_matched", "unverified");
    diagnostic(&missing, "V0002");
    // The old proof is still evidence for its own detached model only.
    replay_status(
        &report(&run(&mut replay(root, &path)), true),
        "not_checked",
        "verified",
    );
    write(root, CONTEXT_LAW, CONTEXT_CHOOSE);
    replay_status(&report(&matched(), true), "matched", "verified");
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
fn native_contextual_premise_has_closed_checked_evidence() {
    use mesh_verify_core::dependent::{Declaration as D, Expr, GlobalId, Node};

    fn application(mut value: &Expr, arity: usize, depth: usize) -> GlobalId {
        for index in 0..arity {
            let Node::App(head, arg) = value.node() else {
                panic!("missing source argument");
            };
            assert!(matches!(arg.node(), Node::Local(n) if *n as usize == index + depth));
            value = head;
        }
        let Node::Global(id) = value.node() else {
            panic!("missing executable root");
        };
        *id
    }

    artifacts::ensure_mesh_rt_staticlib();
    for (source, arity) in [(PREMISE_AGGREGATE, 3), (PREMISE_SCALAR, 2)] {
        let dir = premise_project(source);
        let root = dir.path();
        let test = "tests/context_premise.test.mpl";
        write(
            root,
            test,
            include_str!("fixtures/context/context_premise.test.mpl"),
        );
        let tested = run(cli(root).arg("test").arg(root.join(test)));
        assert!(
            tested.status.success(),
            "{}",
            artifacts::command_output_text(&tested)
        );
        let stdout = String::from_utf8_lossy(&tested.stdout);
        assert!(stdout.contains("compiled conditional aggregate roots"));
        assert!(stdout.contains("compiled conditional scalar roots"));

        let absent = root.join(".missing-reference");
        let missing = run(verify_default(root)
            .args(["--backend", "reference", "--verdict", "--emit-proof"])
            .arg(&absent));
        diagnostic(&missing, "V0202");
        assert!(!absent.exists());

        let directory = root.join(".conditional-artifacts");
        let path = emit_checked(root, &directory, 1);
        let bytes = fs::read(&path).unwrap();
        let artifact = DependentArtifact::decode(&bytes).unwrap();
        assert_eq!(artifact.encode().unwrap(), bytes);
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            format!("Proof_{:x}.mesh-proof.json", Sha256::digest(&bytes))
        );
        assert!(artifact.source_model_digest.is_some());
        let [request] = artifact.requirements.as_slice() else {
            panic!("one conditional requirement");
        };
        let inventory = report(&run(verify(root).arg("--list")), true);
        let current = only_law(&inventory);
        assert_eq!(request.requirement.arity, arity);
        assert_eq!(
            request.requirement.requirement_digest,
            current["requirement_digest"].as_str().unwrap()
        );
        let [.., D::Definition { id: predicate, .. }, D::Definition { id: actual, .. }, D::Definition { id: expected, .. }, D::Theorem {
            id,
            proposition,
            evidence,
        }] = artifact.declarations.as_slice()
        else {
            panic!("expected three executable roots followed by the theorem");
        };
        assert_ne!(predicate, actual);
        assert_ne!(predicate, expected);
        assert_ne!(actual, expected);
        assert_eq!(*id, request.theorem);
        let mut body = proposition;
        let mut term = evidence;
        for _ in 0..arity {
            let Node::Pi(_, rest) = body.node() else {
                panic!("source arity changed");
            };
            let Node::Lam(_, rest_term) = term.node() else {
                panic!("source evidence isn't closed");
            };
            body = rest;
            term = rest_term;
        }
        let Node::Pi(domain, conclusion) = body.node() else {
            panic!("missing premise binder");
        };
        let Node::Eq(carrier, left, right) = domain.node() else {
            panic!("not an equality premise");
        };
        assert!(matches!(carrier.node(), Node::Bool));
        assert!(matches!(right.node(), Node::BoolLit(true)));
        assert_eq!(application(left, arity, 0), *predicate);
        let Node::Eq(_, left, right) = conclusion.node() else {
            panic!("not result equality");
        };
        assert_eq!(application(left, arity, 1), *actual);
        assert_eq!(application(right, arity, 1), *expected);
        // Both branches prove the entire implication. The false leaf
        // uses the actual local premise, not a generated global axiom.
        let Node::BoolEliminate { on_false, .. } = term.node() else {
            panic!("missing authored split");
        };
        let Node::Lam(_, leaf) = on_false.node() else {
            panic!("missing premise evidence binder");
        };
        let Node::Transport(_, from, to, _, hinge, _) = leaf.node() else {
            panic!("missing constructive contradiction");
        };
        assert!(matches!(from.node(), Node::BoolLit(false)));
        assert!(matches!(to.node(), Node::BoolLit(true)));
        assert!(matches!(hinge.node(), Node::Local(0)));

        assert_eq!(emit_checked(root, &directory, 1), path);
        assert_fresh_native_verdict(root, &path, 1);
        assert_native_replay_independent(root, &path);
        replay_status(
            &report(&run(&mut replay(root, &path)), true),
            "not_checked",
            "verified",
        );
        replay_status(
            &report(&run(replay(root, &path).arg("--project").arg(root)), true),
            "matched",
            "verified",
        );
    }
}

#[test]
fn native_contextual_premise_rejects_wrong_result_and_unusable_hypothesis() {
    let dir = premise_project(PREMISE_AGGREGATE);
    let root = dir.path();
    for (name, law, implementation) in [
        (
            "wrong-result",
            PREMISE_AGGREGATE.replace("Count(reading.amount)", "Count(reading.amount + 1)"),
            PREMISE_IMPL.to_owned(),
        ),
        (
            "symbolic-hypothesis",
            PREMISE_AGGREGATE.replace("true -> refl", "true -> premise_false"),
            PREMISE_IMPL.to_owned(),
        ),
        (
            "true-hypothesis",
            PREMISE_AGGREGATE.to_owned(),
            PREMISE_IMPL.replacen("  else\n    false\n  end", "  else\n    true\n  end", 1),
        ),
    ] {
        write(root, PREMISE_LAW, &law);
        write(root, "context_premise.mpl", &implementation);
        report(&run(verify(root).arg("--list")), true);
        for independent in [false, true] {
            let evidence = root.join(format!(".{name}-{independent}"));
            let mut cmd = verify(root);
            cmd.arg("--emit-proof").arg(&evidence);
            if independent {
                cmd.arg("--verdict");
            }
            proof_rejected(
                &run(&mut cmd),
                "native contextual result proof did not check",
                PREMISE_LAW,
            );
            assert!(!evidence.exists());
        }
    }

    write(root, "context_premise.mpl", PREMISE_IMPL);
    let no_premise =
        PREMISE_AGGREGATE.replace("premise select from ContextPremise import eligible\n", "");
    let missing_proof = PREMISE_AGGREGATE.split("proof select").next().unwrap();
    for (i, (law, reason)) in [
        (
            no_premise.as_str(),
            "premise_false requires a checked premise",
        ),
        (missing_proof, "an authored proof is required"),
    ]
    .into_iter()
    .enumerate()
    {
        write(root, PREMISE_LAW, law);
        let evidence = root.join(format!(".refused-{i}"));
        let output = run(verify(root)
            .args(["--verdict", "--emit-proof"])
            .arg(&evidence));
        unverified(only_law(&report(&output, false)), reason);
        diagnostic(&output, "V0002");
        assert!(!evidence.exists());
    }

    // The ordinary legacy first-order route also refuses the new leaf.
    write(
        root,
        PREMISE_LAW,
        &PREMISE_SCALAR.replace(
            "premise select_scalar from ContextPremise import eligible_scalar\n",
            "",
        ),
    );
    let evidence = root.join(".legacy-refused");
    proof_rejected(
        &run(verify(root).arg("--emit-proof").arg(&evidence)),
        "premise_false requires a checked contextual premise",
        PREMISE_LAW,
    );
    assert!(!evidence.exists());
    // The structural list proof route cannot gain a hypothesis from the
    // new contextual proof syntax either.
    let dir = project();
    let root = dir.path();
    write(root, "flags.mpl", FLAGS);
    let source = "laws/flags.law";
    write(
        root,
        source,
        &FLAGS_LAW.replace("false -> exact ih", "false -> premise_false"),
    );
    let evidence = root.join(".list-refused");
    proof_rejected(
        &run(verify(root).arg("--emit-proof").arg(&evidence)),
        "premise_false requires a checked contextual premise",
        source,
    );
    assert!(!evidence.exists());
}

#[test]
fn native_contextual_premise_replay_binds_predicate_layout_and_current_proof() {
    let dir = premise_project(PREMISE_AGGREGATE);
    let root = dir.path();
    let path = emit_checked(root, &root.join(".saved"), 1);
    let original = report(&run(verify(root).arg("--list")), true);
    let baseline = root.join(".requirements.json");
    fs::write(&baseline, serde_json::to_vec(&original).unwrap()).unwrap();
    let matched = || run(replay(root, &path).arg("--project").arg(root));

    // Still-checkable revised conditional requirements must not reuse evidence
    // for the old body, selected name or checked aggregate layout.
    let renamed = PREMISE_IMPL.replace("pub fn eligible(", "pub fn allowed(");
    let changed_predicate = PREMISE_IMPL.replace("amount >= 0", "amount >= 1");
    let changed_layout = PREMISE_IMPL.replace("  Waiting\n", "  Waiting\n  Paused\n");
    let renamed_law = PREMISE_AGGREGATE.replace("import eligible", "import allowed");
    for (implementation, law) in [
        (changed_predicate.as_str(), PREMISE_AGGREGATE),
        (renamed.as_str(), renamed_law.as_str()),
        (changed_layout.as_str(), PREMISE_AGGREGATE),
    ] {
        write(root, "context_premise.mpl", implementation);
        write(root, PREMISE_LAW, law);
        checked(only_law(&report(&run(&mut verify(root)), true)));
        let listed = report(&run(verify(root).arg("--list")), true);
        assert_eq!(only_law(&listed)["target"], only_law(&original)["target"]);
        assert_ne!(
            only_law(&listed)["requirement_digest"],
            only_law(&original)["requirement_digest"]
        );
        let preserved = report(&run(verify(root).arg("--preserve").arg(&baseline)), false);
        assert_eq!(preserved["preservation"]["preserved"], false);
        let stale = matched();
        replay_status(&report(&stale, false), "not_matched", "unverified");
        diagnostic(&stale, "V0302");
    }
    write(root, "context_premise.mpl", PREMISE_IMPL);
    let changed_actual = PREMISE_IMPL.replace("(reading, Waiting)", "(reading, Count(0))");
    write(root, "context_premise.mpl", &changed_actual);
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = matched();
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    write(root, "context_premise.mpl", PREMISE_IMPL);
    for (law, code) in [
        (
            PREMISE_AGGREGATE.replace("true -> refl", "true -> premise_false"),
            "V0301",
        ),
        (
            PREMISE_AGGREGATE
                .split("proof select")
                .next()
                .unwrap()
                .to_owned(),
            "V0002",
        ),
        (
            PREMISE_AGGREGATE.replace("premise select from ContextPremise import eligible\n", ""),
            "V0002",
        ),
    ] {
        write(root, PREMISE_LAW, &law);
        let stale = matched();
        replay_status(&report(&stale, false), "not_matched", "unverified");
        diagnostic(&stale, code);
    }
    replay_status(
        &report(&run(&mut replay(root, &path)), true),
        "not_checked",
        "verified",
    );
    write(root, PREMISE_LAW, PREMISE_AGGREGATE);
    replay_status(&report(&matched(), true), "matched", "verified");

    // An equivalent unconditional authored scalar requirement and its
    // conditional counterpart have the same source key and arity but
    // distinct requirements. Each direction must refuse saved evidence.
    let unconditional = PREMISE_SCALAR
        .replace(
            "premise select_scalar from ContextPremise import eligible_scalar\n",
            "",
        )
        .replace(
            "  value\nend",
            "  if enabled do\n    value\n  else\n    0\n  end\nend",
        )
        .replace("false -> premise_false", "false -> refl");
    write(root, PREMISE_LAW, &unconditional);
    let plain = emit_checked(root, &root.join(".plain"), 1);
    let conditional = PREMISE_SCALAR.replace(
        "  value\nend",
        "  if enabled do\n    value\n  else\n    0\n  end\nend",
    );
    write(root, PREMISE_LAW, &conditional);
    let conditional_path = emit_checked(root, &root.join(".conditional"), 1);
    let stale = run(replay(root, &plain).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0002");
    write(root, PREMISE_LAW, &unconditional);
    let stale = run(replay(root, &conditional_path).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
}

#[test]
fn native_contextual_replay_cannot_reuse_a_proof_after_a_checked_layout_becomes_unsupported() {
    let dir = project();
    let root = dir.path();
    let implementation = "pub struct Envelope do\n  body :: Int\nend\npub fn keep(value :: Envelope) -> Envelope = value\n";
    let requirement = "context from EnvelopePolicy import Envelope\nfrom EnvelopePolicy import keep\nlaw keep(value :: Envelope) -> Envelope do value end\n";
    let proof = "proof keep do refl end\n";
    write(root, "envelope_policy.mpl", implementation);
    write(root, CONTEXT_LAW, &format!("{requirement}{proof}"));
    let inventory_output = run(verify(root).arg("--list"));
    let inventory = report(&inventory_output, true);
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, inventory_output.stdout).unwrap();
    let artifact = emit_checked(root, &root.join(".old-evidence"), 1);
    assert_fresh_native_verdict(root, &artifact, 1);
    assert_native_replay_independent(root, &artifact);
    let replay_project = || {
        run(replay(root, &artifact)
            .arg("--project")
            .arg(root)
            .arg("--preserve")
            .arg(&baseline))
    };
    let before = report(&replay_project(), true);
    replay_status(&before, "matched", "verified");
    assert_eq!(before["preservation"]["preserved"], true);

    // Same checked target and law expression, but a concrete source field
    // has a different type. The old proof cannot verify the new requirement.
    write(
        root,
        "envelope_policy.mpl",
        &implementation.replace("body :: Int", "body :: String"),
    );
    let changed = report(&run(verify(root).arg("--list")), true);
    assert_eq!(only_law(&changed)["target"], only_law(&inventory)["target"]);
    assert_ne!(
        only_law(&changed)["requirement_digest"],
        only_law(&inventory)["requirement_digest"]
    );
    let refused = replay_project();
    let result = report(&refused, false);
    replay_status(&result, "not_matched", "unverified");
    assert_eq!(result["preservation"]["preserved"], false);
    diagnostic(&refused, "V0002");

    // Dropping the proof can only classify the newly bound model as
    // unsupported, and also cannot make project-bound replay succeed.
    write(root, CONTEXT_LAW, requirement);
    let evidence = root.join(".new-evidence");
    let refused = run(verify(root)
        .args(["--verdict", "--preserve"])
        .arg(&baseline)
        .arg("--emit-proof")
        .arg(&evidence));
    let result = report(&refused, false);
    unverified(
        only_law(&result),
        "checked field `EnvelopePolicy.Envelope.body` of type `String`",
    );
    assert_eq!(result["preservation"]["preserved"], false);
    diagnostic(&refused, "V0003");
    assert!(!evidence.exists());
    let refused = replay_project();
    replay_status(&report(&refused, false), "not_matched", "unverified");
    diagnostic(&refused, "V0002");
    replay_status(
        &report(&run(&mut replay(root, &artifact)), true),
        "not_checked",
        "verified",
    );
}

#[test]
fn native_contextual_dependency_owner_cannot_replay_local_nominal_proof() {
    let dir = project();
    let root = dir.path();
    let declaration = "pub struct Marker do\n  value :: Int\nend\n";
    let function = "pub fn keep(value :: Int) -> Int = value\n";
    let requirement = "context from Policy import Marker\nfrom Policy import keep\nlaw keep(value :: Int) -> Int do value end\n";
    let proof = "proof keep do refl end\n";
    write(root, "policy.mpl", &format!("{declaration}{function}"));
    write(root, CONTEXT_LAW, &format!("{requirement}{proof}"));
    let old = report(&run(verify(root).arg("--list")), true);
    let artifact = emit_checked(root, &root.join(".local-evidence"), 1);
    let matched = run(replay(root, &artifact).arg("--project").arg(root));
    replay_status(&report(&matched, true), "matched", "verified");

    // An unrelated dependency by itself does not change a local context.
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}\n[dependencies]\ndata = {{ path = \"data_dep\" }}\n"),
    );
    write(
        root,
        "data_dep/mesh.toml",
        "[package]\nname = \"data\"\nversion = \"1.0.0\"\n",
    );
    write(
        root,
        "data_dep/data.mpl",
        "pub struct Other do\n  value :: Int\nend\n",
    );
    let unchanged = report(&run(verify(root).arg("--list")), true);
    assert_eq!(
        only_law(&old)["requirement_digest"],
        only_law(&unchanged)["requirement_digest"]
    );

    // Moving the same concrete scalar-layout type into a dependency
    // creates a new binding, never an admitted contextual proof model.
    write(root, "data_dep/data.mpl", declaration);
    write(
        root,
        "policy.mpl",
        &format!("from Data import Marker\n{function}"),
    );
    let external = requirement.replace("context from Policy", "context from Data");
    write(root, CONTEXT_LAW, &format!("{external}{proof}"));
    let changed = report(&run(verify(root).arg("--list")), true);
    assert_eq!(only_law(&old)["target"], only_law(&changed)["target"]);
    assert_ne!(
        only_law(&old)["requirement_digest"],
        only_law(&changed)["requirement_digest"]
    );
    let evidence = root.join(".dependency-evidence");
    let refused = run(verify(root)
        .arg("--verdict")
        .arg("--emit-proof")
        .arg(&evidence));
    diagnostic(&refused, "V0002");
    assert!(!evidence.exists());
    let stale = run(replay(root, &artifact).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0002");

    write(root, CONTEXT_LAW, &external);
    let refused = run(verify(root)
        .arg("--verdict")
        .arg("--emit-proof")
        .arg(&evidence));
    diagnostic(&refused, "V0003");
    assert!(!evidence.exists());
    let stale = run(replay(root, &artifact).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0002");
}

#[test]
fn native_contextual_result_and_legacy_result_replay_are_distinct_routes() {
    let dir = project();
    let root = dir.path();
    // A scalar signature can explicitly select a public family. This
    // ordinary source change retains the target key but changes context.
    write(
        root,
        "policy.mpl",
        "pub struct Marker do
  value :: Int
end
pub fn bump(n :: Int) -> Int = n + 1
",
    );
    let legacy = "from Policy import bump
law bump(n :: Int) -> Int do n + 1 end
proof bump do refl end
";
    let contextual = format!(
        "context from Policy import Marker
{legacy}"
    );
    let law = "laws/bump.law";
    write(root, law, legacy);
    let scalar = emit_checked(root, &root.join(".legacy"), 1);
    read_proof_artifact(&scalar);
    write(root, law, &contextual);
    let dependent = emit_checked(root, &root.join(".contextual"), 1);
    check_contextual_dependent_artifact(root, &dependent, "public");
    let mismatch = run(replay(root, &scalar).arg("--project").arg(root));
    replay_status(&report(&mismatch, false), "not_matched", "unverified");
    diagnostic(&mismatch, "V0002");
    write(root, law, legacy);
    let mismatch = run(replay(root, &dependent).arg("--project").arg(root));
    replay_status(&report(&mismatch, false), "not_matched", "unverified");
    diagnostic(&mismatch, "V0302");
    assert!(String::from_utf8_lossy(&mismatch.stderr)
        .contains("dependent result evidence requires a current contextual authored result law"));
}

#[test]
fn native_dependent_mathematical_proofs_and_replay() {
    let dir = project();
    let root = dir.path();
    let source = include_str!("fixtures/proofs/propositions.law");
    write(root, "laws/propositions.law", source);
    write(root, "laws/reuse.law", "logic\ntheorem copying_twice(T :: Type, chain :: Chain<T>) do\n  copy(T, copy(T, chain)) == chain\nend\nproof copying_twice do\n  exact Eq.trans(copy_is_identity(T, copy(T, chain)), copy_is_identity(T, chain))\nend\n");
    let emit = root.join(".dependent-proof");
    let path = emit_checked(root, &emit, 4);
    let bytes = fs::read(&path).unwrap();
    let artifact = DependentArtifact::decode(&bytes).unwrap();
    assert_eq!(artifact.encode().unwrap(), bytes);
    assert_eq!(artifact.requirements.len(), 4);
    let detached = report(&run(&mut replay(root, &path)), true);
    replay_status(&detached, "not_checked", "verified");
    let matched = report(&run(replay(root, &path).arg("--project").arg(root)), true);
    replay_status(&matched, "matched", "verified");
    assert_eq!(matched["obligation_digest"], artifact.obligation_digest);
    assert_fresh_native_verdict(root, &path, 4);
    assert_native_replay_independent(root, &path);

    write(
        root,
        "laws/propositions.law",
        &source.replace("Chain.Link(head, copy(T, tail))", "Chain.End()"),
    );
    assert!(!run(&mut verify(root)).status.success());
    assert!(!run(replay(root, &path).arg("--project").arg(root))
        .status
        .success());
}

#[test]
fn native_authored_indexed_pairs_and_impossible_propositions_replay() {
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
    let path = emit_checked(root, &root.join(".indexed-artifact"), 2);
    assert_fresh_native_verdict(root, &path, 2);
    assert_native_replay_independent(root, &path);
    write(
        root,
        "laws/indexed.law",
        &source.replace("(1, vector)", "(2, vector)"),
    );
    let rejected = run(&mut verify(root));
    let report = report(&rejected, false);
    assert!(report["laws"]
        .as_array()
        .unwrap()
        .iter()
        .all(|law| law["status"] == "unverified"));
    assert!(!run(replay(root, &path).arg("--project").arg(root))
        .status
        .success());
}

#[test]
fn native_sort_proof_preservation_artifact_and_execution() {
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
    let inventory = run(verify(root).arg("--list"));
    report(&inventory, true);
    fs::write(&baseline, inventory.stdout).unwrap();
    let emit = root.join(".sort-proof");
    let verified = report(
        &run(verify(root)
            .arg("--preserve")
            .arg(&baseline)
            .arg("--emit-proof")
            .arg(&emit)),
        true,
    );
    assert_eq!(verified["preservation"]["preserved"], true);
    assert_eq!(verified["laws"].as_array().unwrap().len(), 10);
    for law in verified["laws"].as_array().unwrap() {
        checked(law);
    }
    let path = fs::read_dir(&emit).unwrap().next().unwrap().unwrap().path();
    let artifact = DependentArtifact::decode(&fs::read(&path).unwrap()).unwrap();
    assert!(artifact.source_model_digest.is_some());
    let matched = report(&run(replay(root, &path).arg("--project").arg(root)), true);
    replay_status(&matched, "matched", "verified");
    assert_fresh_native_verdict(root, &path, 10);
    assert_native_replay_independent(root, &path);
    let output = root.join(if cfg!(windows) {
        "sort-native.exe"
    } else {
        "sort-native"
    });
    let built = run(cli(root)
        .arg("build")
        .arg(root)
        .arg("--output")
        .arg(&output)
        .env("MESH_VERIFY_BUILD_BACKEND", "native"));
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let execution = Command::new(&output).output().unwrap();
    assert!(
        execution.status.success(),
        "{}",
        artifacts::command_output_text(&execution)
    );
    assert_eq!(
        execution.stdout,
        include_bytes!("fixtures/proofs/sort/native.expected")
    );
    write(
        root,
        "sort.mpl",
        &sort.replace("value <= head", "value >= head"),
    );
    let rejected = report(&run(verify(root).arg("--preserve").arg(&baseline)), false);
    assert_eq!(rejected["preservation"]["preserved"], true);
    assert!(!run(replay(root, &path).arg("--project").arg(root))
        .status
        .success());
}

#[test]
fn native_indexed_embedded_evidence_checks_before_execution() {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let vector = include_str!("fixtures/proofs/evidence_native/vector.mpl");
    let main = include_str!("fixtures/proofs/evidence_native/main.mpl");
    write(root, "vector.mpl", vector);
    write(root, "main.mpl", main);
    let artifact = emit_checked(root, &root.join(".vector-proof"), 2);
    assert_fresh_native_verdict(root, &artifact, 2);
    assert_native_replay_independent(root, &artifact);
    let binary = root.join(if cfg!(windows) {
        "evidence.exe"
    } else {
        "evidence"
    });
    let build = || {
        run(cli(root)
            .arg("build")
            .arg(root)
            .arg("--output")
            .arg(&binary)
            .env("MESH_VERIFY_BUILD_BACKEND", "native"))
    };
    let built = build();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let executed = Command::new(&binary).output().unwrap();
    assert!(executed.status.success());
    assert_eq!(executed.stdout, b"42\n");
    write(
        root,
        "main.mpl",
        &main.replace("deliver(double,", "deliver(single,"),
    );
    assert!(!build().status.success(), "mismatched index was accepted");
    write(root, "main.mpl", main);
    write(
        root,
        "vector.mpl",
        &vector.replace("exact fits_when_equal(2, Eq.refl(2))", "goal"),
    );
    assert!(!build().status.success(), "open evidence was accepted");
}

#[test]
fn default_native_embedded_proof_gate_builds_checked_evidence_and_rejects_open_proof() {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let source = "logic do\n  pub theorem reflexive(n :: Nat) do n == n end\n  proof reflexive do refl end\nend\n";
    write(root, "receipt.mpl", source);
    write(root, "main.mpl", "from Receipt import reflexive\nfn for_two() -> Proof<NatEq<2, 2>> do reflexive(2) end\nfn consume(evidence :: Proof<NatEq<2, 2>>) -> Int = 2\nfn main() do println(\"${consume(for_two())}\") end\n");
    let binary = root.join(if cfg!(windows) {
        "checked.exe"
    } else {
        "checked"
    });
    let mut build = cli(root);
    build.arg("build").arg(root).arg("--output").arg(&binary);
    let built = run(&mut build);
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let executed = Command::new(&binary).output().unwrap();
    assert!(executed.status.success());
    assert_eq!(executed.stdout, b"2\n");

    write(root, "tests/evidence.test.mpl", "from Receipt import reflexive\n\nfn checked_value(evidence :: Proof<NatEq<2, 2>>) -> Int = 2\n\ntest(\"checked evidence\") do\n  assert_eq(checked_value(reflexive(2)), 2)\nend\n");
    let mut test = cli(root);
    test.arg("test").arg(root.join("tests/evidence.test.mpl"));
    let checked_test = run(&mut test);
    assert!(
        checked_test.status.success(),
        "{}",
        artifacts::command_output_text(&checked_test)
    );

    // Choosing the reference checker explicitly must still require Lean,
    // even though the same evidence checked natively.
    let reference_path = root.join(if cfg!(windows) {
        "reference.exe"
    } else {
        "reference"
    });
    for (backend, code) in [("reference", "V0202"), ("invalid", "X0001")] {
        let rejected_build = run(cli(root)
            .arg("build")
            .arg(root)
            .arg("--output")
            .arg(&reference_path)
            .arg("--json")
            .env("MESH_VERIFY_BUILD_BACKEND", backend));
        diagnostic(&rejected_build, code);
        assert!(!reference_path.exists());

        let rejected_test = run(cli(root)
            .arg("test")
            .arg(root.join("tests/evidence.test.mpl"))
            .arg("--json")
            .env("MESH_VERIFY_BUILD_BACKEND", backend));
        diagnostic(&rejected_test, code);
        if backend == "invalid" {
            for output in [&rejected_build, &rejected_test] {
                assert!(String::from_utf8_lossy(&output.stderr)
                    .contains("MESH_VERIFY_BUILD_BACKEND must be `reference` or `native`"));
            }
        }
    }

    // An open proof is syntactically valid but cannot authorize a native build.
    write(
        root,
        "receipt.mpl",
        &source.replace("do refl end", "do goal end"),
    );
    let rejected_path = root.join(if cfg!(windows) {
        "rejected.exe"
    } else {
        "rejected"
    });
    let mut build = cli(root);
    build
        .arg("build")
        .arg(root)
        .arg("--output")
        .arg(&rejected_path)
        .arg("--json");
    let rejected = run(&mut build);
    diagnostic(&rejected, "V0002");
    assert!(!rejected_path.exists());
    let mut test = cli(root);
    test.arg("test")
        .arg(root.join("tests/evidence.test.mpl"))
        .arg("--json");
    diagnostic(&run(&mut test), "V0002");
}

#[test]
fn default_native_test_checks_original_entry_proofs() {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let entry = r#"from App import answer
pub fn entry_answer() -> Int = answer()
fn main() do println("original entry") end

logic do
  from Main import entry_answer
  theorem entry_value() do entry_answer() == 42 end
  proof entry_value do refl end
end
"#;
    write(root, "app.mpl", "pub fn answer() -> Int = 42\n");
    write(root, "main.mpl", entry);
    write(
        root,
        "tests/answer.test.mpl",
        "from App import answer\ntest(\"answer\") do\n  assert(answer() == 42)\nend\n",
    );
    let test = || run(cli(root).arg("test").arg(root).arg("--json"));
    let passed = test();
    assert!(
        passed.status.success(),
        "{}",
        artifacts::command_output_text(&passed)
    );
    let stdout = String::from_utf8_lossy(&passed.stdout);
    assert!(stdout.contains("1 test file passed"), "{stdout}");
    assert!(!stdout.contains("original entry"));

    write(root, "main.mpl", &entry.replace("== 42", "== 43"));
    let rejected = test();
    diagnostic(&rejected, "V0301");
    assert!(!String::from_utf8_lossy(&rejected.stdout).contains("1 test file passed"));
}

#[test]
fn native_authored_result_artifact_replays_only_checked_current_proof() {
    let dir = project();
    let root = dir.path();
    let source = "laws/choose.law";
    let law = format!("{CHOOSE_EXPECTATION}{CHOOSE_PROOF}");
    write(root, "policy.mpl", CHOOSE_IMPL);
    write(root, source, &law);
    let missing = run(verify_default(root).args(["--backend", "reference", "--verdict"]));
    diagnostic(&missing, "V0202");

    let emit = root.join(".proof-artifacts");
    let path = emit_checked(root, &emit, 1);
    let artifact = read_proof_artifact(&path);
    assert_proof_inventory(&artifact, &report(&run(verify(root).arg("--list")), true));
    assert_eq!(artifact.requirements[0].requirement.access, "public");
    assert_eq!(artifact.requirements[0].requirement.function, "choose");
    assert_eq!(artifact.declarations.len(), 1);
    assert!(artifact.source_model_digest.is_some());
    assert_eq!(emit_checked(root, &emit, 1), path);
    assert_fresh_native_verdict(root, &path, 1);
    assert_native_replay_independent(root, &path);

    let matched = || run(replay(root, &path).arg("--project").arg(root));
    assert_proof_replay(&report(&matched(), true), &artifact, "matched", "verified");
    assert_proof_replay(
        &report(&run(&mut replay(root, &path)), true),
        &artifact,
        "not_checked",
        "verified",
    );

    // Swapping branches and negating the condition preserves the result
    // and the current authored proof, but changes the exported proposition.
    write(root, "policy.mpl", "pub fn choose(flag :: Bool, value :: Int) -> Int do\n  if !flag do\n    0\n  else\n    value\n  end\nend\n");
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = matched();
    assert_proof_replay(
        &report(&stale, false),
        &artifact,
        "not_matched",
        "unverified",
    );
    diagnostic(&stale, "V0302");
    assert!(String::from_utf8_lossy(&stale.stderr)
        .contains("source model digest does not match the checked project"));
    write(root, "policy.mpl", CHOOSE_IMPL);

    // A different, equivalent expectation must not match the saved law.
    write(root, source, &format!("from Policy import choose\nlaw choose(enabled :: Bool, n :: Int) -> Int do\n  if enabled do\n    n\n  else\n    0\n  end\nend\n{CHOOSE_PROOF}"));
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = matched();
    assert_proof_replay(
        &report(&stale, false),
        &artifact,
        "not_matched",
        "unverified",
    );
    diagnostic(&stale, "V0302");
    assert!(String::from_utf8_lossy(&stale.stderr)
        .contains("source model digest does not match the checked project"));

    // The exact obligation is still true, but the replacement proof is bad.
    write(
        root,
        source,
        &format!("{CHOOSE_EXPECTATION}proof choose do refl end\n"),
    );
    let invalid = matched();
    assert_proof_replay(
        &report(&invalid, false),
        &artifact,
        "not_matched",
        "unverified",
    );
    diagnostic(&invalid, "V0301");
    let invalid_emit = root.join(".invalid-artifacts");
    proof_rejected(
        &run(verify(root).arg("--emit-proof").arg(&invalid_emit)),
        "native result proof did not check",
        source,
    );
    assert!(!invalid_emit.exists());

    // An authored proof artifact cannot authorize a now-automatic law.
    write(root, source, CHOOSE_EXPECTATION);
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let automatic = matched();
    assert_proof_replay(
        &report(&automatic, false),
        &artifact,
        "not_matched",
        "unverified",
    );
    diagnostic(&automatic, "V0302");
    assert!(String::from_utf8_lossy(&automatic.stderr)
        .contains("authored proof artifact cannot replace an automatic scalar law"));
    assert_proof_replay(
        &report(&run(&mut replay(root, &path)), true),
        &artifact,
        "not_checked",
        "verified",
    );
    write(root, source, &law);
    assert_proof_replay(&report(&matched(), true), &artifact, "matched", "verified");
}

#[test]
fn native_named_replay_preservation_covers_unrelated_result_law() {
    let dir = project();
    let root = dir.path();
    write(root, "laws/batch.law", NAMED_BATCH);
    let path = emit_checked(root, &root.join(".proof-artifacts"), 2);
    let artifact = read_proof_artifact(&path);
    write(
        root,
        "another.mpl",
        "pub fn allowed() -> Bool do true end\n",
    );
    write(
        root,
        "laws/allowed.law",
        "from Another import allowed\nlaw allowed() -> Bool do true end\n",
    );
    let inventory = run(verify(root).arg("--list"));
    assert_eq!(
        report(&inventory, true)["laws"].as_array().unwrap().len(),
        3
    );
    let snapshot = root.join(".baseline.json");
    fs::write(&snapshot, &inventory.stdout).unwrap();
    let preserved = || {
        run(replay(root, &path)
            .arg("--project")
            .arg(root)
            .arg("--preserve")
            .arg(&snapshot))
    };
    let result = report(&preserved(), true);
    assert_proof_replay(&result, &artifact, "matched", "verified");
    assert_eq!(result["preservation"]["preserved"], true);

    fs::rename(root.join("laws/batch.law"), root.join("laws/moved.law")).unwrap();
    let moved = report(&preserved(), true);
    assert_proof_replay(&moved, &artifact, "matched", "verified");
    assert_eq!(moved["preservation"]["preserved"], true);

    write(
        root,
        "another.mpl",
        "pub fn allowed() -> Bool do false end\n",
    );
    write(
        root,
        "laws/allowed.law",
        "from Another import allowed\nlaw allowed() -> Bool do false end\n",
    );
    let current = report(&run(verify(root).arg("--preserve").arg(&snapshot)), false);
    for law in current["laws"].as_array().unwrap() {
        checked(law);
    }
    let stale = preserved();
    let result = report(&stale, false);
    assert_proof_replay(&result, &artifact, "matched", "unverified");
    assert_eq!(result["preservation"], current["preservation"]);
    assert_eq!(result["preservation"]["preserved"], false);
    assert_eq!(
        result["preservation"]["changes"][0]["target"]["function"],
        "allowed"
    );
    diagnostic(&stale, "V0002");
    assert_eq!(fs::read(&snapshot).unwrap(), inventory.stdout);
}

fn assert_default_native_and_reference_requires_tools(root: &Path, code: &str) {
    let inventory = report(&run(verify_default(root).arg("--list")), true);
    let listed = only_law(&inventory);
    for key in ["status", "backend", "assurance"] {
        assert!(listed.get(key).is_none(), "{listed}");
    }
    // Inventory is backend-independent and never needs either external tool.
    assert_eq!(inventory, report(&run(verify(root).arg("--list")), true));
    assert_eq!(
        inventory,
        report(
            &run(verify_default(root).args(["--backend", "reference", "--list"])),
            true,
        )
    );

    let verified = report(&run(&mut verify_default(root)), true);
    let law = only_law(&verified);
    checked(law);
    assert_eq!(law["target"], listed["target"]);
    assert_eq!(law["requirement_digest"], listed["requirement_digest"]);

    let reference = run(verify_default(root).args(["--backend", "reference"]));
    let result = report(&reference, false);
    let law = only_law(&result);
    assert_eq!(law["status"], "unverified");
    assert!(law.get("backend").is_none(), "{law}");
    assert!(law.get("assurance").is_none(), "{law}");
    diagnostic(&reference, code);
}

#[test]
fn verify_default_native_without_reference_tools() {
    let dir = retry_project();
    let root = dir.path();
    assert_default_native_and_reference_requires_tools(root, "V0201");

    // A default invocation must fail closed on a false automatic law.
    write(
        root,
        "policy.mpl",
        &POLICY.replace("remaining > 0", "remaining > 0 && remaining <= 8"),
    );
    let output = run(&mut verify_default(root));
    let result = report(&output, false);
    let law = only_law(&result);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["backend"], "native");
    assert!(law.get("assurance").is_none());
    diagnostic(&output, "V0001");

    let dir = project();
    let root = dir.path();
    write(root, "laws/reflexive.law", REFLEXIVITY);
    assert_default_native_and_reference_requires_tools(root, "V0202");

    let dir = project();
    let root = dir.path();
    write(root, "policy.mpl", CHOOSE_IMPL);
    write(
        root,
        "laws/choose.law",
        &format!("{CHOOSE_EXPECTATION}{CHOOSE_PROOF}"),
    );
    assert_default_native_and_reference_requires_tools(root, "V0202");

    let dir = project();
    let root = dir.path();
    write(root, "flags.mpl", FLAGS);
    write(root, "laws/flags.law", FLAGS_LAW);
    assert_default_native_and_reference_requires_tools(root, "V0202");
}

const WHITESPACE_SOURCE: &str = include_str!("fixtures/laws/returns/miner_tokens.mpl");
const WHITESPACE_LAW: &str = include_str!("fixtures/laws/returns/whitespace.law");
const WHITESPACE_DIGEST: &str = "0f3e0fbe8ac98f2ea226e9086777bbaeab03335cafc8bd95bf25e171d897f735";
const CONTINUATION_SOURCE: &str = include_str!("fixtures/laws/returns/continuation.mpl");
const CONTINUATION_LAW: &str = include_str!("fixtures/laws/returns/continuation.law");

fn run_compiled_scalar_fixture(root: &Path, name: &str) {
    artifacts::ensure_mesh_rt_staticlib();
    let tested = run(cli(root).arg("test").arg(root.join("tests").join(name)));
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(
        artifacts::command_output_text(&tested).contains("compiled"),
        "{}",
        artifacts::command_output_text(&tested)
    );
}

#[test]
fn native_actual_bind_whitespace_return_law_and_independent_replay() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        "[package]\nname = \"bind-miner\"\nversion = \"0.1.0\"\n[verify]\nlaw_roots = [\"laws\"]\n",
    );
    write(root, "miner_tokens.mpl", WHITESPACE_SOURCE);
    write(root, "laws/whitespace.law", WHITESPACE_LAW);
    let listed = run(verify(root).arg("--list"));
    assert_eq!(
        only_law(&report(&listed, true))["requirement_digest"],
        WHITESPACE_DIGEST
    );
    let baseline = root.join(".inventory.json");
    fs::write(&baseline, &listed.stdout).unwrap();

    let path = emit_scalar(root, &root.join(".proofs"));
    let artifact = Artifact::decode(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(artifact.requirement.requirement_digest, WHITESPACE_DIGEST);
    assert_native_replay_independent(root, &path);
    let preserved = report(&run(verify(root).arg("--preserve").arg(&baseline)), true);
    assert_eq!(preserved["preservation"]["preserved"], true);

    write(
        root,
        "tests/whitespace.test.mpl",
        include_str!("fixtures/laws/returns/whitespace.test.mpl"),
    );
    run_compiled_scalar_fixture(root, "whitespace.test.mpl");

    // These are model mutations, not requirement changes.
    for changed in [
        WHITESPACE_SOURCE.replace("return 1", "return 2"),
        WHITESPACE_SOURCE.replace("second == 133", "second == 134"),
    ] {
        write(root, "miner_tokens.mpl", &changed);
        let stale = run(replay(root, &path)
            .args(["--verdict", "--project"])
            .arg(root));
        assert_eq!(report(&stale, false)["project_match"], "not_matched");
        diagnostic(&stale, "V0302");
    }
}

#[test]
fn native_continuations_replay_helpers_and_falsify_return_and_fallthrough() {
    let dir = project();
    let root = dir.path();
    write(root, "continuation.mpl", CONTINUATION_SOURCE);
    write(root, "laws/continuation.law", CONTINUATION_LAW);

    let path = emit_scalar(root, &root.join(".proofs"));
    let before = Artifact::decode(&fs::read(&path).unwrap()).unwrap();
    assert_native_replay_independent(root, &path);
    write(
        root,
        "tests/continuation.test.mpl",
        include_str!("fixtures/laws/returns/continuation.test.mpl"),
    );
    run_compiled_scalar_fixture(root, "continuation.test.mpl");

    // Identical scalar DAG, distinct resolved helper (including local returns).
    write(
        root,
        "continuation.mpl",
        &CONTINUATION_SOURCE.replace(
            "return helper(saved, true)",
            "return alternate(saved, true)",
        ),
    );
    let changed = emit_scalar(root, &root.join(".changed"));
    let after = Artifact::decode(&fs::read(&changed).unwrap()).unwrap();
    assert_eq!(before.requirement, after.requirement);
    assert_eq!(before.model, after.model);
    assert_ne!(before.bindings, after.bindings);
    let stale = run(replay(root, &path).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");

    // A stale lexical binding changes the fallthrough value even though
    // the parameter names and requirement remain unchanged.
    write(
        root,
        "continuation.mpl",
        &CONTINUATION_SOURCE.replace("let saved = x + 1", "let saved = x + 3"),
    );
    let stale = run(replay(root, &path).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    write(root, "continuation.mpl", CONTINUATION_SOURCE);

    for (requirement, early) in [
        (CONTINUATION_LAW.replace("    20", "    21"), true),
        (CONTINUATION_LAW.replace("x + 100", "x + 101"), false),
    ] {
        write(root, "laws/continuation.law", &requirement);
        let output = run(verify(root).arg("--emit-proof").arg(root.join(".false")));
        let result = report(&output, false);
        let law = only_law(&result);
        assert_eq!(law["status"], "falsified", "{law}");
        diagnostic(&output, "V0001");
        assert!(!root.join(".false").exists());
        let x = law["inputs"]["x"].as_i64().unwrap();
        let a = law["inputs"]["a"].as_bool().unwrap();
        let b = law["inputs"]["b"].as_bool().unwrap();
        if early {
            assert_eq!((x, a, b), (0, true, false));
            assert_eq!(law["actual"], 20);
            assert_eq!(law["expected"], 21);
        } else {
            assert!(!b && x != 0 && (x <= 0 || a), "{law}");
            assert_eq!(law["actual"], x.wrapping_add(100));
            assert_eq!(law["expected"], x.wrapping_add(101));
        }
    }
}

#[test]
fn scalar_return_normalization_refuses_discarded_effects_and_partial_arithmetic() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "laws/choose.law",
        "from Policy import choose\nlaw choose(x :: Int) -> Int do if x == 0 do 1 else 2 end end\n",
    );
    for (discarded, reason) in [
        ("println(\"discarded\")", "mesh_"),
        ("let ignored = 10 / x", "division"),
        ("let ignored = 10 % x", "remainder"),
    ] {
        write(root, "policy.mpl", &format!("pub fn choose(x :: Int) -> Int do\n  if x == 0 do\n    {discarded}\n    return 1\n  end\n  2\nend\n"));
        for backend in ["native", "reference"] {
            let emit = root.join(".refused");
            let output = run(cli(root)
                .arg("verify")
                .arg(root)
                .args(["--backend", backend, "--json", "--verdict", "--emit-proof"])
                .arg(&emit));
            let result = report(&output, false);
            let law = only_law(&result);
            assert_eq!(law["status"], "unverified", "{law}");
            assert!(law["reason"].as_str().unwrap().contains(reason), "{law}");
            assert!(law.get("assurance").is_none(), "{law}");
            diagnostic(&output, "V0003");
            assert!(!emit.exists());
        }
    }
}

#[test]
fn return_free_scalar_artifact_model_and_preservation_survive_new_return_law() {
    let dir = retry_project();
    let root = dir.path();
    // Exact return-free node order from the 749fab8e encoder, not merely
    // the same evaluation on selected samples.
    let path = emit_scalar(root, &root.join(".legacy"));
    let bytes = fs::read(&path).unwrap();
    let artifact = Artifact::decode(&bytes).unwrap();
    assert_eq!(
        artifact.model.digest().unwrap(),
        "0bc53d0817821aade2347f7a8df353ebc5d7a56f6521c465307406d86922f5fe"
    );
    let baseline = root.join(".baseline-inventory");
    let listed = run(verify(root).arg("--list"));
    assert_eq!(report(&listed, true)["laws"].as_array().unwrap().len(), 1);
    fs::write(&baseline, &listed.stdout).unwrap();

    write(
        root,
        "early.mpl",
        "pub fn early(a :: Bool) -> Int do if a do return 1 end\n 2 end\n",
    );
    write(
        root,
        "laws/early.law",
        "from Early import early\nlaw early(a :: Bool) -> Int do if a do 1 else 2 end end\n",
    );
    let emit = root.join(".with-return");
    let result = report(
        &run(verify(root)
            .arg("--preserve")
            .arg(&baseline)
            .arg("--emit-proof")
            .arg(&emit)),
        true,
    );
    assert_eq!(result["laws"].as_array().unwrap().len(), 2);
    assert_eq!(result["preservation"]["preserved"], true);
    assert_eq!(
        fs::read(emit.join(path.file_name().unwrap())).unwrap(),
        bytes
    );
    assert_native_replay_independent(root, &path);
    let preserved = report(
        &run(replay(root, &path)
            .arg("--project")
            .arg(root)
            .arg("--preserve")
            .arg(&baseline)),
        true,
    );
    replay_status(&preserved, "matched", "verified");
    assert_eq!(preserved["preservation"]["preserved"], true);
}

#[test]
fn native_scalar_v2_historical_arithmetic_and_v3_issuance() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        "[package]\nname = \"native-profile-history\"\nversion = \"0.1.0\"\n",
    );
    write(root, "policy.mpl", "pub fn scaled(a :: Bool, b :: Bool) -> Bool do\n  ((if a do 1 else 2 end) + (if b do 4 else 8 end)) * -3 < -15\nend\n");
    write(
        root,
        "laws/scaled.law",
        "from Policy import scaled\nlaw scaled(a :: Bool, b :: Bool) -> Bool do\n  !a || !b\nend\n",
    );
    let bytes =
        include_bytes!("../../mesh-verify-core/tests/fixtures/scalar-v2-negative-three.json");
    let old_path = root.join("historical.mesh-proof.json");
    fs::write(&old_path, bytes).unwrap();
    let old = Artifact::decode(bytes).unwrap();
    assert_native_replay_independent(root, &old_path);

    let new_path = emit_scalar(root, &root.join(".new-proof"));
    assert_ne!(fs::read(&new_path).unwrap(), bytes);
    let new_bytes = fs::read(&new_path).unwrap();
    let header: Value = serde_json::from_slice(&new_bytes).unwrap();
    assert_eq!(header["evidence_version"], 3);
    assert_eq!(header["verifier_version"], 3);
    let new = Artifact::decode(&new_bytes).unwrap();
    assert_eq!(new.obligation_digest, old.obligation_digest);
    assert_eq!(new.encode().unwrap(), new_bytes);
    assert_native_replay_independent(root, &new_path);
    assert_fresh_native_verdict(root, &new_path, 1);
    assert_eq!(fs::read(old_path).unwrap(), bytes);
}

#[test]
fn native_negative_three_symbolic_zero_law_issues_and_replays() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        "pub fn is_zero(x :: Int) -> Bool do\n  -3 * x == 0\nend\n",
    );
    write(
        root,
        "laws/is_zero.law",
        "from Policy import is_zero\nlaw is_zero(x :: Int) -> Bool do\n  x == 0\nend\n",
    );
    let path = emit_scalar(root, &root.join(".proof"));
    let bytes = fs::read(&path).unwrap();
    let artifact = Artifact::decode(&bytes).unwrap();
    assert!(artifact.certificate.nodes.len() > 64);
    assert!(artifact.certificate.gate_roots.len() > 64);
    assert_eq!(artifact.encode().unwrap(), bytes);
    assert_native_replay_independent(root, &path);
    assert_fresh_native_verdict(root, &path, 1);
}

#[test]
fn native_scalar_artifact_is_canonical_and_replays_only_the_exact_project_obligation() {
    let dir = retry_project();
    let root = dir.path();
    let emit = root.join(".proof-artifacts");
    let path = emit_scalar(root, &emit);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("Proof_{:x}.mesh-proof.json", Sha256::digest(&bytes))
    );
    let artifact = Artifact::decode(&bytes).unwrap();
    assert!(artifact.bindings.is_some());
    assert_eq!(artifact.encode().unwrap(), bytes);
    assert_eq!(emit_scalar(root, &emit), path);
    assert_eq!(fs::read(&path).unwrap(), bytes);

    let listed = report(&run(verify(root).arg("--list")), true);
    let law = only_law(&listed);
    let target = &law["target"];
    let requirement = json!({
        "package": target["package"], "module": target["module"],
        "function": target["function"], "arity": target["arity"],
        "signature": target["signature"], "access": law["access"],
        "requirement_digest": law["requirement_digest"],
    });
    assert_eq!(
        serde_json::to_value(&artifact.requirement).unwrap(),
        requirement
    );

    let detached = report(&run(&mut replay(root, &path)), true);
    replay_status(&detached, "not_checked", "verified");
    assert_eq!(detached["requirement"], requirement);
    assert_eq!(detached["obligation_digest"], artifact.obligation_digest);
    let matched = report(&run(replay(root, &path).arg("--project").arg(root)), true);
    replay_status(&matched, "matched", "verified");
    assert_eq!(matched["requirement"], detached["requirement"]);
    assert_eq!(matched["obligation_digest"], detached["obligation_digest"]);

    // Even an equivalent implementation change alters the modeled obligation.
    write(
        root,
        "policy.mpl",
        &POLICY.replace("remaining > 0", "remaining >= 1"),
    );
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = run(replay(root, &path).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("model does not match the checked project")
    );
    write(root, "policy.mpl", POLICY);

    // Changing only the requirement is stale too, even if it remains true.
    write(
        root,
        "laws/retry.law",
        &RETRY_LAW.replace("left > 0", "left >= 1"),
    );
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let stale = run(replay(root, &path).arg("--project").arg(root));
    replay_status(&report(&stale, false), "not_matched", "unverified");
    diagnostic(&stale, "V0302");
    assert!(String::from_utf8_lossy(&stale.stderr)
        .contains("requirement does not match the checked project"));

    // Detached replay still checks the stated model, not the current files.
    replay_status(
        &report(&run(&mut replay(root, &path)), true),
        "not_checked",
        "verified",
    );
    write(root, "laws/retry.law", RETRY_LAW);

    // Both noncanonical bytes and a canonical-shaped but forged certificate
    // must be rejected. Keep the original path for the export no-clobber test.
    let altered = root.join(".mutated.mesh-proof.json");
    let mut noncanonical = bytes.clone();
    noncanonical.push(b'\n');
    fs::write(&altered, &noncanonical).unwrap();
    diagnostic(&run(&mut replay(root, &altered)), "V0302");

    let mut forged = artifact;
    *forged.certificate.gate_roots.last_mut().unwrap() = 1;
    fs::write(&altered, serde_json::to_vec(&forged).unwrap()).unwrap();
    diagnostic(&run(&mut replay(root, &altered)), "V0302");

    fs::write(&path, &noncanonical).unwrap();
    let output = run(verify(root).arg("--emit-proof").arg(&emit));
    unverified(only_law(&report(&output, false)), "proof artifact differs");
    assert_eq!(fs::read(&path).unwrap(), noncanonical);
}

#[test]
fn native_authored_replay_binds_resolved_helpers_even_when_proposition_is_equal() {
    let dir = project();
    let root = dir.path();
    let source = "fn first(x :: Int) -> Int = x + 1\nfn second(x :: Int) -> Int = x + 1\npub fn value(x :: Int) -> Int = first(x)\n";
    write(root, "policy.mpl", source);
    write(root, "laws/value.law", "from Policy import value\nlaw value(x :: Int) -> Int do x + 1 end\nproof value do refl end\n");
    let before = emit_checked(root, &root.join(".before"), 1);
    let old = read_proof_artifact(&before);
    write(
        root,
        "policy.mpl",
        &source.replace("= first(x)", "= second(x)"),
    );
    let after = emit_checked(root, &root.join(".after"), 1);
    let new = read_proof_artifact(&after);
    assert_eq!(old.requirements, new.requirements);
    assert_eq!(old.declarations, new.declarations);
    assert_ne!(old.source_model_digest, new.source_model_digest);
    assert_ne!(old.obligation_digest, new.obligation_digest);
    let rejected = run(replay(root, &before).arg("--project").arg(root));
    replay_status(&report(&rejected, false), "not_matched", "unverified");
    diagnostic(&rejected, "V0302");
    assert_native_replay_independent(root, &after);
}

#[test]
fn native_scalar_replay_binds_resolved_helpers_even_when_inlined_dag_is_equal() {
    let dir = project();
    let root = dir.path();
    let source = "fn first(x :: Int) -> Int = x + 1\nfn second(x :: Int) -> Int = x + 1\npub fn value(x :: Int) -> Int = first(x)\n";
    write(root, "policy.mpl", source);
    write(
        root,
        "laws/value.law",
        "from Policy import value\nlaw value(x :: Int) -> Int do x + 1 end\n",
    );
    let before = emit_scalar(root, &root.join(".before"));
    let old = Artifact::decode(&fs::read(&before).unwrap()).unwrap();
    write(
        root,
        "policy.mpl",
        &source.replace("= first(x)", "= second(x)"),
    );
    let after = emit_scalar(root, &root.join(".after"));
    let new = Artifact::decode(&fs::read(&after).unwrap()).unwrap();
    assert_eq!(old.requirement, new.requirement);
    assert_eq!(old.model, new.model);
    assert_ne!(old.bindings, new.bindings);
    assert_ne!(old.obligation_digest, new.obligation_digest);
    let rejected = run(replay(root, &before).arg("--project").arg(root));
    replay_status(&report(&rejected, false), "not_matched", "unverified");
    diagnostic(&rejected, "V0302");
    let matched = report(&run(replay(root, &after).arg("--project").arg(root)), true);
    replay_status(&matched, "matched", "verified");
}

#[test]
fn native_verify_and_project_replay_preserve_full_inventory() {
    let dir = retry_project();
    let root = dir.path();
    write(
        root,
        "another.mpl",
        "pub fn allowed() -> Bool do true end\n",
    );
    write(
        root,
        "laws/allowed.law",
        "from Another import allowed\nlaw allowed() -> Bool do true end\n",
    );
    let snapshot = root.join(".baseline.json");
    let inventory = run(verify(root).arg("--list"));
    assert_eq!(
        report(&inventory, true)["laws"].as_array().unwrap().len(),
        2
    );
    fs::write(&snapshot, &inventory.stdout).unwrap();

    let emit = root.join(".proof-artifacts");
    let output = run(verify(root)
        .arg("--preserve")
        .arg(&snapshot)
        .arg("--emit-proof")
        .arg(&emit));
    let result = report(&output, true);
    assert_eq!(result["preservation"]["preserved"], true);
    for law in result["laws"].as_array().unwrap() {
        checked(law);
    }
    let path = fs::read_dir(&emit)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            Artifact::decode(&fs::read(p).unwrap())
                .unwrap()
                .requirement
                .function
                == "retry"
        })
        .unwrap();
    let replay_preserve = || {
        run(replay(root, &path)
            .arg("--project")
            .arg(root)
            .arg("--preserve")
            .arg(&snapshot))
    };
    let matched = report(&replay_preserve(), true);
    replay_status(&matched, "matched", "verified");
    assert_eq!(matched["preservation"]["preserved"], true);

    // A law move preserves identity and its exact obligation.
    fs::rename(root.join("laws/retry.law"), root.join("laws/moved.law")).unwrap();
    let moved = report(&replay_preserve(), true);
    replay_status(&moved, "matched", "verified");
    assert_eq!(moved["preservation"]["preserved"], true);

    // Keep the replayed law unchanged while weakening a different requirement.
    // Both new laws are verifiable, but preservation must still fail.
    write(
        root,
        "another.mpl",
        "pub fn allowed() -> Bool do false end\n",
    );
    write(
        root,
        "laws/allowed.law",
        "from Another import allowed\nlaw allowed() -> Bool do false end\n",
    );
    let changed = report(&run(verify(root).arg("--preserve").arg(&snapshot)), false);
    for law in changed["laws"].as_array().unwrap() {
        checked(law);
    }
    assert_eq!(changed["preservation"]["preserved"], false);
    assert_eq!(changed["preservation"]["changes"][0]["change"], "changed");
    assert_eq!(
        changed["preservation"]["changes"][0]["target"]["function"],
        "allowed"
    );
    let rejected = report(&replay_preserve(), false);
    replay_status(&rejected, "matched", "unverified");
    assert_eq!(rejected["preservation"], changed["preservation"]);
    assert_eq!(fs::read(&snapshot).unwrap(), inventory.stdout);

    // A baseline cannot be checked by detached replay.
    assert!(!run(replay(root, &path).arg("--preserve").arg(&snapshot))
        .status
        .success());
}

fn family9_build_and_run(root: &Path, expected: &[u8]) {
    artifacts::ensure_mesh_rt_staticlib();
    for opt in ["0", "2"] {
        let binary = root.join(if cfg!(windows) {
            format!("family9-o{opt}.exe")
        } else {
            format!("family9-o{opt}")
        });
        let built = run(cli(root)
            .arg("build")
            .arg(root)
            .args(["--opt-level", opt, "--output"])
            .arg(&binary)
            .env("MESH_VERIFY_BUILD_BACKEND", "native"));
        assert!(
            built.status.success(),
            "O{opt}: {}",
            artifacts::command_output_text(&built)
        );
        let executed = Command::new(&binary).output().unwrap();
        assert!(
            executed.status.success(),
            "O{opt}: {}",
            artifacts::command_output_text(&executed)
        );
        assert_eq!(executed.stdout, expected, "O{opt}");
    }
}

#[test]
fn family9_list_induction_and_dependent_fixtures_execute_at_o0_and_o2() {
    let flags = project();
    write(flags.path(), "flags.mpl", FLAGS);
    write(flags.path(), "laws/flags.law", FLAGS_LAW);
    write(
        flags.path(),
        "main.mpl",
        r#"from Flags import drop_false_prefix
fn main() do
  println("${List.length(drop_false_prefix([]))}")
  println("${List.length(drop_false_prefix([false,false,true,false]))}")
  println("${List.length(drop_false_prefix([false,false]))}")
end
"#,
    );
    let emit = flags.path().join(".issued");
    let verified = report(
        &run(verify(flags.path())
            .arg("--verdict")
            .arg("--emit-proof")
            .arg(&emit)),
        true,
    );
    let law = only_law(&verified);
    assert_eq!(law["target"]["function"], "drop_false_prefix");
    assert_eq!(law["status"], "verified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert_eq!(law["assurance"], "native_second_checker", "{law}");
    let paths: Vec<_> = fs::read_dir(emit)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert_native_replay_independent(flags.path(), &paths[0]);
    family9_build_and_run(flags.path(), b"0\n2\n0\n");

    for (files, count, expected) in [
        (
            &[
                (
                    "trees.mpl",
                    include_str!("fixtures/proofs/native_generics/trees.mpl"),
                ),
                (
                    "main.mpl",
                    include_str!("fixtures/proofs/native_generics/main.mpl"),
                ),
                (
                    "laws/parametric.law",
                    include_str!("fixtures/proofs/native_generics/parametric.law"),
                ),
                (
                    "laws/concrete.law",
                    include_str!("fixtures/proofs/native_generics/concrete.law"),
                ),
            ][..],
            4,
            &b"2 3 4\n"[..],
        ),
        (
            &[
                (
                    "vector.mpl",
                    include_str!("fixtures/proofs/indexed_native/vector.mpl"),
                ),
                (
                    "main.mpl",
                    include_str!("fixtures/proofs/indexed_native/main.mpl"),
                ),
                (
                    "laws/first.law",
                    include_str!("fixtures/proofs/indexed_native/first.law"),
                ),
                (
                    "laws/parametric.law",
                    include_str!("fixtures/proofs/indexed_native/parametric.law"),
                ),
                (
                    "laws/copy.law",
                    include_str!("fixtures/proofs/indexed_native/copy.law"),
                ),
            ][..],
            3,
            &b"7 42 true 0\n"[..],
        ),
        (
            &[
                ("sort.mpl", include_str!("fixtures/proofs/sort/sort.mpl")),
                ("main.mpl", include_str!("fixtures/proofs/sort/main.mpl")),
                (
                    "laws/requirements.law",
                    include_str!("fixtures/proofs/sort/requirements.law"),
                ),
                (
                    "laws/proofs.law",
                    include_str!("fixtures/proofs/sort/proofs.law"),
                ),
            ][..],
            10,
            &include_bytes!("fixtures/proofs/sort/native.expected")[..],
        ),
    ] {
        let dir = project();
        for (path, source) in files {
            write(dir.path(), path, source);
        }
        let verified = report(&run(verify(dir.path()).arg("--verdict")), true);
        let laws = verified["laws"].as_array().unwrap();
        assert_eq!(laws.len(), count, "{verified}");
        for law in laws {
            assert_eq!(law["status"], "verified", "{law}");
            assert_eq!(law["backend"], "native", "{law}");
            assert_eq!(law["assurance"], "native_second_checker", "{law}");
        }
        family9_build_and_run(dir.path(), expected);
    }
}

#[test]
fn family9_overlapping_law_roots_list_each_requirement_once() {
    let dir = project();
    let root = dir.path();
    write(root, "laws/math/theorem.law", REFLEXIVITY);
    let listed = report(&run(verify(root).arg("--list")), true);
    let baseline = only_law(&listed);
    assert_eq!(baseline["target"]["function"], "reflexive");

    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}[verify]\nlaw_roots = [\"laws\", \"laws/math\"]\n"),
    );
    let overlap = report(&run(verify(root).arg("--list")), true);
    assert_eq!(overlap["law_roots"], json!(["laws", "laws/math"]));
    assert_eq!(only_law(&overlap), baseline);
    let result = report(&run(&mut verify(root)), true);
    let law = only_law(&result);
    checked(law);
    assert_eq!(law["target"], baseline["target"]);
    assert_eq!(law["requirement_digest"], baseline["requirement_digest"]);
}

#[test]
fn family9_empty_inventory_and_unmodeled_division_are_reported() {
    let dir = project();
    let root = dir.path();
    for list in [true, false] {
        let mut command = verify(root);
        if list {
            command.arg("--list");
        }
        let output = run(&mut command);
        assert_eq!(output.status.code(), Some(1));
        diagnostic(&output, "V0002");
    }

    write(root, "policy.mpl", "pub fn half(n :: Int) -> Int = n / 2\n");
    write(
        root,
        "laws/half.law",
        "from Policy import half\nlaw half(n :: Int) -> Int do n / 2 end\n",
    );
    write(
        root,
        "main.mpl",
        "from Policy import half\nfn main() do println(\"${half(8)}\") end\n",
    );
    let output = run(&mut verify(root));
    let result = report(&output, false);
    let law = only_law(&result);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(law["status"], "unverified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert!(law.get("assurance").is_none(), "{law}");
    assert!(law["unsupported_at"].is_object(), "{law}");
    diagnostic(&output, "V0003");
    family9_build_and_run(root, b"4\n");
}

#[test]
fn family9_non_outer_list_match_is_an_ordinary_unsupported_verdict() {
    let dir = project();
    let root = dir.path();
    write(
        root,
        "policy.mpl",
        r#"fn reverse_acc(xs :: List<Int>, acc :: List<Int>) -> List<Int> do
  if true do
    case xs do
      [] -> acc
      head :: tail -> reverse_acc(tail, List.concat([head], acc))
    end
  else
    acc
  end
end
pub fn sample() -> List<Int> do
  reverse_acc([1, 2], [])
end
"#,
    );
    write(
        root,
        "laws/sample.law",
        "from Policy import sample\nlaw sample() -> List<Int> do [2, 1] end\nproof sample do refl end\n",
    );
    checked(only_law(&report(&run(&mut verify(root)), true)));
    let output = run(verify(root).arg("--verdict"));
    assert_eq!(output.status.code(), Some(1));
    unverified(only_law(&report(&output, false)), "UnsupportedRecursion");
    diagnostic(&output, "V0302");
}

#[test]
fn family9_preservation_accepts_equivalent_proof_and_valid_addition() {
    let dir = project();
    let root = dir.path();
    let theorem = r#"logic
fn target_num() -> Nat do
  7
end
theorem target_self_eq() do
  target_num == target_num
end
"#;
    write(
        root,
        "laws/spec.law",
        &format!("{theorem}proof target_self_eq do refl end\n"),
    );
    let baseline = root.join(".baseline.json");
    let listed = run(verify(root).arg("--list"));
    let inventory = report(&listed, true);
    assert_eq!(only_law(&inventory)["target"]["function"], "target_self_eq");
    fs::write(&baseline, &listed.stdout).unwrap();

    write(
        root,
        "laws/spec.law",
        &format!("{theorem}proof target_self_eq do unfold target_num do refl end end\n"),
    );
    let preserve = || run(verify(root).arg("--preserve").arg(&baseline));
    let refactored = report(&preserve(), true);
    assert_eq!(refactored["preservation"]["preserved"], true);
    let law = only_law(&refactored);
    checked(law);
    assert_eq!(
        law["requirement_digest"],
        only_law(&inventory)["requirement_digest"]
    );

    write(root, "laws/reflexive.law", REFLEXIVITY);
    let added = report(&preserve(), true);
    assert_eq!(added["preservation"]["preserved"], true);
    let laws = added["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2, "{added}");
    for law in laws {
        checked(law);
    }
    assert_eq!(fs::read(baseline).unwrap(), listed.stdout);
}
