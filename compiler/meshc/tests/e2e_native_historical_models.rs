#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mesh_verify_core::{dependent_replay, list_replay, proof_replay};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MANIFEST: &str = "[package]\nname = \"law-fixture\"\nversion = \"0.1.0\"\n";

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mesh.toml", MANIFEST);
    write(dir.path(), "main.mpl", "fn main() do nil end\n");
    write(
        dir.path(),
        "policy.mpl",
        include_str!("fixtures/laws/policy.mpl"),
    );
    dir
}

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
    command
        .env_remove("MESH_VERIFY_TIMEOUT_MS")
        .env("MESH_VERIFY_BUILD_BACKEND", "native")
        .env("MESH_VERIFY_Z3", root.join("missing-z3"))
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
    command
}

fn verify(root: &Path) -> Command {
    let mut command = cli(root);
    command
        .arg("verify")
        .arg(root)
        .args(["--json", "--backend", "native"]);
    command
}

fn report(output: Output, success: bool) -> Value {
    assert_eq!(
        output.status.success(),
        success,
        "{}",
        artifacts::command_output_text(&output)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(&output)))
}

fn diagnostic(output: &Output, code: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|diagnostic| diagnostic["code"] == code),
        "expected {code}: {}",
        artifacts::command_output_text(output)
    );
}

fn inventory(root: &Path) -> Value {
    report(verify(root).arg("--list").output().unwrap(), true)
}

fn requirement(law: &Value) -> Value {
    let target = &law["target"];
    json!({
        "package": target["package"], "module": target["module"],
        "function": target["function"], "arity": target["arity"],
        "signature": target["signature"], "access": law["access"],
        "requirement_digest": law["requirement_digest"],
    })
}

fn checked(report: &Value, inventory: &Value, assurance: &str) {
    let laws = report["laws"].as_array().unwrap();
    let listed = inventory["laws"].as_array().unwrap();
    assert!(!listed.is_empty());
    assert_eq!(laws.len(), listed.len(), "{report}");
    for (law, entry) in laws.iter().zip(listed) {
        assert_eq!(law["status"], "verified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert_eq!(law["assurance"], assurance, "{law}");
        assert_eq!(requirement(law), requirement(entry), "{law}");
    }
}

fn one_artifact(directory: &Path) -> PathBuf {
    let mut entries = fs::read_dir(directory).unwrap();
    let path = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none(), "{directory:?}");
    path
}

fn replay(root: &Path, path: &Path) -> Command {
    let mut command = cli(root);
    command
        .arg("replay")
        .arg(path)
        .args(["--json", "--verdict", "--project"])
        .arg(root);
    command
}

// The historical fixtures may select concrete list, first-order result, or
// dependent named evidence. Exercise the typed canonical codec selected by
// the CLI, rather than accepting an arbitrary JSON file as proof evidence.
fn qualify(root: &Path, names: &[&str]) -> PathBuf {
    let listed = inventory(root);
    let laws = listed["laws"].as_array().unwrap();
    assert_eq!(
        laws.iter()
            .map(|law| law["target"]["function"].as_str().unwrap())
            .collect::<Vec<_>>(),
        names
    );
    let primary = report(verify(root).output().unwrap(), true);
    checked(&primary, &listed, "native_checked");
    let verdict = report(verify(root).arg("--verdict").output().unwrap(), true);
    checked(&verdict, &listed, "native_second_checker");

    let ordinary_dir = root.join(".primary-proof");
    let emit = report(
        verify(root)
            .arg("--emit-proof")
            .arg(&ordinary_dir)
            .output()
            .unwrap(),
        true,
    );
    assert_eq!(emit, primary);
    let path = one_artifact(&ordinary_dir);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("Proof_{:x}.mesh-proof.json", Sha256::digest(&bytes))
    );
    let artifact: Value = serde_json::from_slice(&bytes).unwrap();
    let encoded = match artifact["format"].as_str().unwrap() {
        list_replay::FORMAT => list_replay::ListArtifact::decode(&bytes)
            .unwrap()
            .encode()
            .unwrap(),
        proof_replay::FORMAT => proof_replay::ProofArtifact::decode(&bytes)
            .unwrap()
            .encode()
            .unwrap(),
        dependent_replay::FORMAT => dependent_replay::DependentArtifact::decode(&bytes)
            .unwrap()
            .encode()
            .unwrap(),
        format => panic!("unexpected authored proof format: {format}"),
    };
    assert_eq!(encoded, bytes);
    assert!(!artifact["source_model_digest"].is_null(), "{artifact}");
    let expected = laws.iter().map(requirement).collect::<Vec<_>>();
    if let Some(requirements) = artifact["requirements"].as_array() {
        assert_eq!(
            requirements
                .iter()
                .map(|entry| entry["requirement"].clone())
                .collect::<Vec<_>>(),
            expected
        );
    } else {
        assert_eq!(expected.as_slice(), &[artifact["requirement"].clone()]);
    }

    let verdict_dir = root.join(".verdict-proof");
    let emitted_verdict = report(
        verify(root)
            .args(["--verdict", "--emit-proof"])
            .arg(&verdict_dir)
            .output()
            .unwrap(),
        true,
    );
    assert_eq!(emitted_verdict, verdict);
    let second = one_artifact(&verdict_dir);
    assert_eq!(second.file_name(), path.file_name());
    assert_eq!(fs::read(second).unwrap(), bytes);

    let matched = report(replay(root, &path).output().unwrap(), true);
    assert_eq!(matched["format"], "mesh-native-replay-report");
    assert_eq!(matched["status"], "verified", "{matched}");
    assert_eq!(matched["project_match"], "matched", "{matched}");
    assert_eq!(matched["assurance"], "native_second_checker", "{matched}");
    assert_eq!(matched["independent_verdict"], true, "{matched}");
    assert_eq!(matched["obligation_digest"], artifact["obligation_digest"]);
    for key in ["requirement", "requirements"] {
        assert_eq!(matched.get(key), artifact.get(key), "{matched}");
    }
    path
}

fn rejects_proof(root: &Path, path: &str, expected_laws: usize) {
    for options in [&[][..], &["--verdict"][..]] {
        let output = verify(root).args(options).output().unwrap();
        diagnostic(&output, "V0301");
        let rejected = report(output, false);
        let laws = rejected["laws"].as_array().unwrap();
        assert_eq!(laws.len(), expected_laws, "{rejected}");
        // A named batch can fail as a whole even when a separate theorem
        // remains true. The historical first law must specifically fail.
        let law = &laws[0];
        assert_eq!(law["status"], "unverified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert!(law.get("assurance").is_none(), "{law}");
        assert_eq!(law["unsupported_at"]["path"], path, "{law}");
        assert!(
            law["reason"]
                .as_str()
                .unwrap()
                .contains("proof did not check"),
            "{law}"
        );
    }
}

fn rejects_stale_replay(root: &Path, artifact: &Path) {
    let output = replay(root, artifact).output().unwrap();
    // Project-bound replay may reject the current authored proof before
    // reaching the explicit model-mismatch check. Require the structured
    // unmatched result in either case, rather than a particular failure code.
    let result = report(output, false);
    assert_eq!(result["format"], "mesh-native-replay-report");
    assert_eq!(result["status"], "unverified", "{result}");
    assert_eq!(result["project_match"], "not_matched", "{result}");
    assert_eq!(result["independent_verdict"], false, "{result}");
}

fn compile_and_execute(root: &Path, expected: &[u8]) {
    artifacts::ensure_mesh_rt_staticlib();
    let binary = root.join(if cfg!(windows) {
        "runner.exe"
    } else {
        "runner"
    });
    let built = cli(root)
        .arg("build")
        .arg(root)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let output = Command::new(binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
    assert_eq!(output.stdout, expected);
}

#[test]
fn native_proves_recursive_integer_list_append_using_congruence() {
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
    let artifact = qualify(root, &["append_left"]);
    compile_and_execute(root, b"-42\n0\n1\n");

    write(
        root,
        "sequence.mpl",
        &policy.replace(
            "List.concat([head], append_left(tail, ys))",
            "append_left(tail, ys)",
        ),
    );
    rejects_proof(root, "laws/append.law", 1);
    rejects_stale_replay(root, &artifact);
}

#[test]
fn native_explicit_result_proofs_keep_the_checked_type_of_empty_lists() {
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
    write(
        root,
        "main.mpl",
        r##"from Policy import empty
fn main() do println("#{List.length(empty())}") end
"##,
    );
    let artifact = qualify(root, &["empty"]);
    compile_and_execute(root, b"0\n");
    write(root, "policy.mpl", &policy.replace("= []", "= [1]"));
    rejects_proof(root, "check.law", 1);
    rejects_stale_replay(root, &artifact);
}

#[test]
fn native_checks_tuple_propositions_against_the_native_layout() {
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
    let artifact = qualify(root, &["selects_fields"]);
    compile_and_execute(root, b"true 2 3\n");

    write(
        root,
        "packets.mpl",
        &source.replace("Tuple.size(packet)", "2"),
    );
    rejects_proof(root, "laws/packets.law", 1);
    rejects_stale_replay(root, &artifact);
}

#[test]
fn native_verifies_the_requested_generic_specialization_with_a_shared_pointer_abi() {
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
    let before = inventory(root);
    assert_eq!(before["laws"].as_array().unwrap().len(), 1);
    checked(
        &report(verify(root).output().unwrap(), true),
        &before,
        "native_checked",
    );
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
    assert_eq!(inventory(root)["laws"], before["laws"]);
    let artifact = qualify(root, &["copies_ints"]);
    compile_and_execute(root, b"2 2\n");
    checked(
        &report(verify(root).output().unwrap(), true),
        &before,
        "native_checked",
    );

    write(
        root,
        "laws/copy.law",
        &spec.replace("-> List<Int>\n", "-> List<Bool>\n"),
    );
    let mismatched = verify(root).arg("--list").output().unwrap();
    diagnostic(&mismatched, "V0102");
    assert!(
        String::from_utf8_lossy(&mismatched.stderr)
            .contains("not an instance of its checked declaration"),
        "{}",
        artifacts::command_output_text(&mismatched)
    );
    // The now-invalid typed import cannot be rebound to old evidence.
    assert!(!replay(root, &artifact).output().unwrap().status.success());
}

#[test]
fn native_proves_properties_of_compiled_recursive_sums_and_records() {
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
    let before = inventory(root);
    let artifact = qualify(root, &["copies_links", "reads_meter"]);
    compile_and_execute(root, b"-19 5\n");

    write(
        root,
        "packets.mpl",
        &source.replace("Link(head, copy_chain(tail))", "copy_chain(tail)"),
    );
    rejects_proof(root, "laws/packets.law", 2);
    rejects_stale_replay(root, &artifact);
    let changed = source
        .replace("  Empty\n", "  Empty\n  Sentinel\n")
        .replace(
            "    Empty -> Empty\n",
            "    Empty -> Empty\n    Sentinel -> Sentinel\n",
        );
    write(root, "packets.mpl", &changed);
    let changed = inventory(root);
    assert_ne!(
        before["laws"][0]["requirement_digest"],
        changed["laws"][0]["requirement_digest"]
    );
    assert_eq!(
        before["laws"][1]["requirement_digest"],
        changed["laws"][1]["requirement_digest"]
    );
    // Adding a constructor changes the imported nominal identity even though
    // the unaffected record theorem keeps its requirement digest.
    rejects_stale_replay(root, &artifact);
}
