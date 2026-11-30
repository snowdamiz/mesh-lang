#[path = "support/test_artifacts.rs"]
mod artifacts;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
    assert!(
        !output.status.success(),
        "{}",
        artifacts::command_output_text(output)
    );
    let found = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|diagnostic| diagnostic["code"] == code);
    assert!(
        found,
        "expected {code}: {}",
        artifacts::command_output_text(output)
    );
}

fn only_law(report: &Value) -> &Value {
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 1, "{report}");
    &laws[0]
}

fn checked(law: &Value, assurance: &str) {
    assert_eq!(law["status"], "verified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert_eq!(law["assurance"], assurance, "{law}");
}

fn scalar_law(params: &str, result: &str, body: &str, expected: &str) -> Output {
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
    verify(root).output().unwrap()
}

// Mirror the scalar audit cases in e2e_laws.rs, with no reference tools.
#[test]
fn native_automatic_laws_order_false_before_true_in_all_comparisons() {
    let params = "a :: Bool, b :: Bool";
    for (op, expected) in [
        ("<", "!a && b"),
        (">", "a && !b"),
        ("<=", "!a || b"),
        (">=", "a || !b"),
    ] {
        let body = format!("a {op} b");
        let output = scalar_law(params, "Bool", &body, expected);
        checked(only_law(&report(output, true)), "native_checked");

        let output = scalar_law(params, "Bool", &body, &format!("!({expected})"));
        diagnostic(&output, "V0001");
        let result = report(output, false);
        let law = only_law(&result);
        assert_eq!(law["status"], "falsified", "{op}: {law}");
        assert_eq!(law["backend"], "native");
        assert!(law.get("assurance").is_none());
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
fn native_automatic_laws_accept_exhaustive_boolean_cases_and_preserve_guard_priority() {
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
        let output = scalar_law(params, "Int", body, expected);
        checked(only_law(&report(output, true)), "native_checked");
    }

    let output = scalar_law(
        params,
        "Int",
        "case a do\n true when b -> 9\n false -> 2\n true -> 1\nend",
        as_if,
    );
    diagnostic(&output, "V0001");
    let result = report(output, false);
    let law = only_law(&result);
    assert_eq!(law["status"], "falsified");
    assert_eq!(law["backend"], "native");
    assert_eq!(law["inputs"], json!({"a": true, "b": true}));
    assert_eq!(law["actual"], 9);
    assert_eq!(law["expected"], 1);
}

#[test]
fn native_guards_cannot_make_an_incomplete_boolean_case_exhaustive() {
    let output = scalar_law(
        "a :: Bool, b :: Bool",
        "Int",
        "case a do\n true when b -> 9\n false -> 2\nend",
        "2",
    );
    diagnostic(&output, "E0012");
}

#[test]
fn native_automatic_laws_reject_non_scalar_checked_signatures_even_with_scalar_abi() {
    for (params, result, body) in [
        ("x :: DateTime", "Bool", "true"),
        ("x :: DateTime", "DateTime", "x"),
        ("", "DateTime", "DateTime.utc_now()"),
        ("x :: String", "Int", "0"),
    ] {
        let output = scalar_law(params, result, body, body);
        diagnostic(&output, "V0003");
        let result = report(output, false);
        let law = only_law(&result);
        assert_eq!(law["status"], "unverified", "{law}");
        assert_eq!(law["backend"], "native");
        assert!(law.get("assurance").is_none(), "{law}");
        assert!(
            law["reason"]
                .as_str()
                .unwrap()
                .contains("Mesh Int or Bool parameters and result"),
            "{law}"
        );
    }
}

// Exact overflow proposition fixture from e2e_laws, without external tools.
#[test]
fn native_named_propositions_match_machine_overflow_and_natural_order() {
    let dir = project();
    let root = dir.path();
    let policy = "pub fn after_max() -> Int do 9223372036854775807 + 1 end\n";
    let law = r#"logic
from Counter import after_max

theorem wraps() do after_max() == (0 - 9223372036854775808) end
proof wraps do refl end

theorem signed_order() do after_max() < 0 end
proof signed_order do refl end

theorem natural_order() do (if 0 < 1 do true else false end) == true end
proof natural_order do refl end
"#;
    write(root, "counter.mpl", policy);
    write(root, "laws/overflow.law", law);
    let result = report(verify(root).arg("--verdict").output().unwrap(), true);
    let laws = result["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 3);
    for law in laws {
        checked(law, "native_second_checker");
    }

    write(root, "counter.mpl", &policy.replace("+ 1", "+ 2"));
    let output = verify(root).output().unwrap();
    diagnostic(&output, "V0301");
    let result = report(output, false);
    assert!(
        result["laws"]
            .as_array()
            .unwrap()
            .iter()
            .any(|law| law["status"] == "unverified"
                && law["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("proof did not check"))),
        "{result}"
    );

    write(root, "counter.mpl", policy);
    write(root, "laws/overflow.law", &law.replace("0 < 1", "1 < 0"));
    let output = verify(root).output().unwrap();
    diagnostic(&output, "V0301");
    report(output, false);
}

#[test]
fn native_unimported_natural_arithmetic_and_order_use_dependent_checker() {
    let dir = project();
    let root = dir.path();
    let law = r#"logic
theorem natural() do (if 2 * (3 - 1) >= 3 do 1 + 1 else 0 end) == 2 end
proof natural do refl end
"#;
    write(root, "math.law", law);
    checked(
        only_law(&report(
            verify(root).arg("--verdict").output().unwrap(),
            true,
        )),
        "native_second_checker",
    );
    write(root, "math.law", &law.replace(">= 3", "< 3"));
    let output = verify(root).output().unwrap();
    diagnostic(&output, "V0301");
    report(output, false);
}

// Mirror the checked source-model audit, including the generic specialization.
#[test]
fn native_boolean_order_matches_native_false_before_true_in_specialized_and_generic_models() {
    use std::fmt::Write as _;
    let source = r#"
pub fn lt(a :: Bool, b :: Bool) -> Bool = a < b
pub fn le(a :: Bool, b :: Bool) -> Bool = a <= b
pub fn gt(a :: Bool, b :: Bool) -> Bool = a > b
pub fn ge(a :: Bool, b :: Bool) -> Bool = a >= b

pub fn ordered<T>(item :: T, a :: Bool, b :: Bool) -> (T, Bool) do
  (item, a < b)
end
pub fn specialize() -> (Int, Bool) = ordered(8, false, true)
"#;
    let mut logic = String::from(
        r#"logic
from Policy import lt
from Policy import le
from Policy import gt
from Policy import ge
from Policy import ordered
from Policy import specialize

theorem generic_item(T :: Type, item :: T) do ordered(T, item, false, true) == (item, true) end
proof generic_item do refl end
theorem specialized_item() do specialize() == ((8 : Int), true) end
proof specialized_item do refl end
"#,
    );
    for a in [false, true] {
        for b in [false, true] {
            for (name, expected) in [
                ("lt", !a && b),
                ("le", !a || b),
                ("gt", a && !b),
                ("ge", a || !b),
            ] {
                let theorem = format!("{name}_{a}_{b}");
                writeln!(
                    logic,
                    "theorem {theorem}() do {name}({a}, {b}) == {expected} end\nproof {theorem} do refl end"
                )
                .unwrap();
            }
        }
    }
    let dir = project();
    write(dir.path(), "policy.mpl", source);
    write(dir.path(), "model.law", &logic);
    let report = report(verify(dir.path()).arg("--verdict").output().unwrap(), true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 18);
    for law in laws {
        checked(law, "native_second_checker");
    }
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

fn replay(root: &Path, path: &Path) -> Command {
    let mut command = cli(root);
    command
        .arg("replay")
        .arg(path)
        .args(["--json", "--verdict"]);
    command
}

fn independently_replayed(result: &Value, artifact: &Value, project_match: &str) {
    assert_eq!(result["format"], "mesh-native-replay-report");
    assert_eq!(result["status"], "verified", "{result}");
    assert_eq!(result["project_match"], project_match, "{result}");
    assert_eq!(result["assurance"], "native_second_checker", "{result}");
    assert_eq!(result["independent_verdict"], true, "{result}");
    assert_eq!(result["requirements"], artifact["requirements"]);
    assert_eq!(result["obligation_digest"], artifact["obligation_digest"]);
}

// Both named calculi expose the same requirement envelope. Match it against
// the inventory, not against artifact filenames or theorem spellings alone.
fn emit_groups(
    root: &Path,
    inventory: &Value,
    directory: &str,
) -> BTreeMap<String, (PathBuf, Value)> {
    let emit = root.join(directory);
    let verified = report(
        verify(root)
            .arg("--verdict")
            .arg("--emit-proof")
            .arg(&emit)
            .output()
            .unwrap(),
        true,
    );
    // In these fixtures, each package places all its theorems in one module.
    let laws = inventory["laws"].as_array().unwrap();
    let mut groups = BTreeMap::<String, Vec<Value>>::new();
    for law in laws {
        groups
            .entry(law["target"]["module"].as_str().unwrap().to_owned())
            .or_default()
            .push(requirement(law));
    }
    assert_eq!(verified["laws"].as_array().unwrap().len(), laws.len());
    for law in verified["laws"].as_array().unwrap() {
        checked(law, "native_second_checker");
        assert!(
            laws.iter()
                .any(|entry| requirement(entry) == requirement(law)),
            "{law}"
        );
    }

    let mut result = BTreeMap::new();
    for entry in fs::read_dir(&emit).unwrap() {
        let path = entry.unwrap().path();
        let artifact: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let requirements = artifact["requirements"].as_array().unwrap();
        let module = requirements[0]["requirement"]["module"]
            .as_str()
            .unwrap()
            .to_owned();
        let actual = requirements
            .iter()
            .map(|r| r["requirement"].clone())
            .collect::<Vec<_>>();
        assert_eq!(actual, groups[&module], "{path:?}");
        let detached = report(replay(root, &path).output().unwrap(), true);
        independently_replayed(&detached, &artifact, "not_checked");
        let matched = report(
            replay(root, &path)
                .arg("--project")
                .arg(root)
                .output()
                .unwrap(),
            true,
        );
        independently_replayed(&matched, &artifact, "matched");
        assert!(result.insert(module, (path, artifact)).is_none());
    }
    assert_eq!(
        result.len(),
        groups.len(),
        "expected one artifact per package"
    );
    result
}

#[test]
fn native_dependency_proofs_bind_within_their_own_package() {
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
    let inventory = report(verify(root).arg("--list").output().unwrap(), true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["target"]["package"], laws[1]["target"]["package"]);
    assert!(laws
        .iter()
        .all(|law| law["target"]["function"] == "policy_value"));
    let exported = emit_groups(root, &inventory, ".native-artifacts");

    write(
        root,
        "library/rule.mpl",
        &library
            .replace("from Policy", "from Rule")
            .replace("= 42\nlogic", "= 41\nlogic"),
    );
    let rejected = report(verify(root).output().unwrap(), false);
    let laws = rejected["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    for law in laws {
        if law["target"]["package"] == "policy" {
            assert_eq!(law["status"], "unverified", "{law}");
            assert!(law.get("assurance").is_none(), "{law}");
        } else {
            checked(law, "native_checked");
        }
    }
    for (path, artifact) in exported.values() {
        let owned_by_dependency = artifact["requirements"][0]["requirement"]["package"] == "policy";
        let output = replay(root, path)
            .arg("--project")
            .arg(root)
            .output()
            .unwrap();
        let result = report(output, !owned_by_dependency);
        if owned_by_dependency {
            assert_eq!(result["status"], "unverified", "{result}");
            assert_eq!(result["project_match"], "not_matched", "{result}");
        } else {
            independently_replayed(&result, artifact, "matched");
        }
    }

    write(root, "foreign.law", "logic\nfrom Rule import expected\ntheorem foreign_value() do expected() == 42 end\nproof foreign_value do refl end\n");
    let output = verify(root).arg("--list").output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("must belong to this package"),
        "{}",
        artifacts::command_output_text(&output)
    );
}

// Mirror the inline-module ownership audit, including two dependencies with
// the same manifest name and theorem spelling but distinct canonical owners.
#[test]
fn native_named_artifacts_match_exact_package_batches_and_preserve_whole_inventory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = "[package]\nname = \"root\"\nversion = \"1.0.0\"\n";
    write(
        root,
        "mesh.toml",
        &format!(
            "{manifest}[dependencies]\na = {{ path = \"old-a\" }}\nb = {{ path = \"old-b\" }}\n"
        ),
    );
    for name in ["old-a", "old-b"] {
        write(
            root,
            &format!("{name}/mesh.toml"),
            "[package]\nname = \"shared\"\nversion = \"1.0.0\"\n",
        );
    }
    let first = "# π before the module\npub module Receipts do\n  logic do\n    theorem identity() do 1 == 1 end\n    proof identity do refl end\n  end\nend\n";
    let second = "pub module Certificates do\n  logic do\n    theorem identity() do 2 == 2 end\n    proof identity do refl end\n  end\nend\n";
    write(root, "old-a/carrier.mpl", first);
    write(root, "old-b/bundle.mpl", second);
    let inventory = report(verify(root).arg("--list").output().unwrap(), true);
    let laws = inventory["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2);
    assert_ne!(laws[0]["target"], laws[1]["target"]);
    assert!(laws
        .iter()
        .all(|law| law["target"]["function"] == "identity"));
    let baseline = root.join(".baseline.json");
    let baseline_bytes = serde_json::to_vec(&inventory).unwrap();
    fs::write(&baseline, &baseline_bytes).unwrap();
    let exported = emit_groups(root, &inventory, ".native-artifacts");
    let (receipts, receipt_artifact) = &exported["<dependency-logic:Receipts>"];
    let (certificates, certificate_artifact) = &exported["<dependency-logic:Certificates>"];

    // Moving a dependency and its inline-theorem carrier does not change the
    // requirements or invalidate either independent artifact.
    fs::rename(root.join("old-a"), root.join("z-new-a")).unwrap();
    fs::rename(
        root.join("z-new-a/carrier.mpl"),
        root.join("z-new-a/renamed.mpl"),
    )
    .unwrap();
    write(
        root,
        "mesh.toml",
        &format!(
            "{manifest}[dependencies]\na = {{ path = \"z-new-a\" }}\nb = {{ path = \"old-b\" }}\n"
        ),
    );
    for (path, artifact) in exported.values() {
        let result = report(
            replay(root, path)
                .arg("--project")
                .arg(root)
                .arg("--preserve")
                .arg(&baseline)
                .output()
                .unwrap(),
            true,
        );
        independently_replayed(&result, artifact, "matched");
        assert_eq!(result["preservation"]["preserved"], true);
    }

    // A new theorem in the same package makes its prior singleton batch
    // incomplete, but must not invalidate the other package's replay.
    write(root, "z-new-a/renamed.mpl", &first.replace("    proof identity do refl end\n", "    proof identity do refl end\n    theorem extra() do 3 == 3 end\n    proof extra do refl end\n"));
    let current = report(verify(root).arg("--verdict").output().unwrap(), true);
    assert_eq!(current["laws"].as_array().unwrap().len(), 3);
    let expanded = emit_groups(root, &current, ".expanded-artifacts");
    assert_eq!(
        expanded["<dependency-logic:Receipts>"].1["requirements"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        &expanded["<dependency-logic:Certificates>"].1,
        certificate_artifact
    );
    let stale = replay(root, receipts)
        .arg("--project")
        .arg(root)
        .output()
        .unwrap();
    diagnostic(&stale, "V0302");
    let stale = report(stale, false);
    assert_eq!(stale["project_match"], "not_matched");
    assert_eq!(stale["status"], "unverified");
    let matched = report(
        replay(root, certificates)
            .arg("--project")
            .arg(root)
            .output()
            .unwrap(),
        true,
    );
    independently_replayed(&matched, certificate_artifact, "matched");

    // Moving the theorem into a different module changes its owner. Replay of
    // the unchanged Certificates artifact still matches, but --preserve must
    // inspect the *whole* inventory and reject the missing Receipts target.
    write(
        root,
        "z-new-a/renamed.mpl",
        &first.replace("Receipts", "OtherReceipts"),
    );
    let current = report(
        verify(root)
            .arg("--verdict")
            .arg("--preserve")
            .arg(&baseline)
            .output()
            .unwrap(),
        false,
    );
    for law in current["laws"].as_array().unwrap() {
        checked(law, "native_second_checker");
    }
    let stale = replay(root, certificates)
        .arg("--project")
        .arg(root)
        .arg("--preserve")
        .arg(&baseline)
        .output()
        .unwrap();
    diagnostic(&stale, "V0002");
    let stale = report(stale, false);
    assert_eq!(stale["project_match"], "matched");
    assert_eq!(stale["status"], "unverified");
    assert_eq!(stale["requirements"], certificate_artifact["requirements"]);
    assert_eq!(stale["preservation"], current["preservation"]);
    assert_eq!(stale["preservation"]["preserved"], false);
    let changes = stale["preservation"]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["change"], "missing");
    assert_eq!(
        changes[0]["target"]["module"],
        receipt_artifact["requirements"][0]["requirement"]["module"]
    );
    assert_eq!(fs::read(&baseline).unwrap(), baseline_bytes);
}

// Native variants of the original-entry and staged-proof audit.
fn entry_project(root: &Path, entry: Option<&str>) {
    let manifest = "[package]\nname = \"entry-proof-test\"\nversion = \"0.1.0\"\n";
    let manifest = match entry {
        Some(entry) => format!("{manifest}entrypoint = {entry:?}\n"),
        None => manifest.to_owned(),
    };
    write(root, "mesh.toml", &manifest);
    write(root, "app.mpl", "pub fn answer() -> Int = 42\n");
    write(
        root,
        "tests/answer.test.mpl",
        "from App import answer\ntest(\"answer\") do\n  assert(answer() == 42)\nend\n",
    );
}

fn proof(module: &str, answer: i64) -> String {
    format!(
        r#"from App import answer
pub fn entry_answer() -> Int = answer()
fn main() do println("original entry") end

logic do
  from {module} import entry_answer
  theorem entry_value() do entry_answer() == {answer} end
  proof entry_value do refl end
end
"#
    )
}

fn test_command(root: &Path, target: &Path) -> Command {
    artifacts::ensure_mesh_rt_staticlib();
    let mut command = cli(root);
    command.arg("test").arg(target);
    command
}

fn passed(output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("1 test file passed")
            && !stdout.contains("original entry"),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn proof_failed(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A failed test or failed link is not a rejected proof.
    assert!(
        !output.status.success()
            && (stderr.contains("V0301") || stderr.contains("dependent kernel")),
        "{}",
        artifacts::command_output_text(output)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("1 test file passed"));
}

#[test]
fn native_original_entry_proofs_are_checked_as_written() {
    for (entry, module) in [("main.mpl", "Main"), ("lib/start.mpl", "Lib.Start")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        entry_project(root, (entry != "main.mpl").then_some(entry));
        write(root, entry, &proof(module, 42));
        let test_file = root.join("tests/answer.test.mpl");

        passed(&test_command(root, &test_file).output().unwrap());
        write(
            root,
            entry,
            &proof(module, 42).replace("fn main() do println(\"original entry\") end\n", ""),
        );
        passed(&test_command(root, &test_file).output().unwrap());
        write(root, entry, &proof(module, 43));
        proof_failed(&test_command(root, root).output().unwrap());
    }
}

#[test]
fn native_staged_proofs_can_use_lemmas_checked_against_the_real_entry() {
    for (entry, module) in [("main.mpl", "Main"), ("lib/start.mpl", "Lib.Start")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        entry_project(root, (entry != "main.mpl").then_some(entry));
        write(root, entry, &proof(module, 42));
        write(root, "tests/answer.test.mpl",
            "from Policy import entry_answer\ntest(\"isolated entry\") do\n assert(entry_answer() == -1)\nend\n");
        let policy = format!("logic do\n from {module} import entry_answer() -> Int\n theorem uses_entry() do entry_answer() == 42 end\n proof uses_entry do exact entry_value() end\nend\n");
        write(root, "policy.mpl", &policy);
        let support = r#"pub fn entry_answer() -> Int = -1
logic do
  theorem test_lemma() do entry_answer() == 42 end
  proof test_lemma do exact uses_entry() end
end
"#;
        write(root, "policy.test-support.mpl", support);
        passed(&test_command(root, root).output().unwrap());
        write(root, entry, &format!("pub fn main() -> Int = 42\nlogic do\n from {module} import main as entry_answer\n theorem entry_value() do entry_answer() == 42 end\n proof entry_value do refl end\nend\n"));
        write(
            root,
            "policy.mpl",
            &policy.replace(
                "import entry_answer() -> Int",
                "import main() -> Int as entry_answer",
            ),
        );
        passed(&test_command(root, root).output().unwrap());
        write(
            root,
            "policy.test-support.mpl",
            &support.replace("== 42", "== 43"),
        );
        proof_failed(&test_command(root, root).output().unwrap());
    }
}

#[test]
fn native_a_proof_can_import_the_original_entry_function_from_another_module() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    entry_project(root, None);
    write(root, "main.mpl", "pub fn main() -> Int = 42\n");
    let policy = "logic do\n from Main import main as original\n theorem entry_value() do original() == 42 end\n proof entry_value do refl end\nend\n";
    write(root, "policy.mpl", policy);
    passed(&test_command(root, root).output().unwrap());
    write(root, "main.mpl", "pub fn main() -> Int = 43\n");
    proof_failed(&test_command(root, root).output().unwrap());
}
