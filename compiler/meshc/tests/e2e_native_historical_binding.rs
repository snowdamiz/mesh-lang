// Offline native regressions for the exact binding histories in e2e_laws.rs
// and the bitvector equality audit in e2e_proof_model_audit.rs.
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

fn replay(root: &Path, path: &Path) -> Command {
    let mut command = cli(root);
    command.arg("replay").arg(path).arg("--json");
    command
}

fn report(command: &mut Command, success: bool) -> Value {
    let output = command.output().unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{}",
        artifacts::command_output_text(&output)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(&output)))
}

fn rejects(output: &Output, message: &str) {
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(message),
        "expected {message}: {}",
        artifacts::command_output_text(output)
    );
}

fn diagnostic(output: &Output, code: &str) {
    assert!(
        !output.status.success(),
        "{}",
        artifacts::command_output_text(output)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|diagnostic| diagnostic["code"] == code),
        "expected {code}: {}",
        artifacts::command_output_text(output)
    );
}

fn laws(report: &Value) -> &[Value] {
    report["laws"].as_array().unwrap()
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

fn requirements(report: &Value) -> Vec<Value> {
    laws(report).iter().map(requirement).collect()
}

fn named_inventory(inventory: &Value, package: &str, names: &[(&str, usize)], source: &str) {
    let named = laws(inventory)
        .iter()
        .filter(|law| law["access"] == "theorem")
        .collect::<Vec<_>>();
    assert_eq!(named.len(), names.len(), "{inventory}");
    for (law, (name, arity)) in named.into_iter().zip(names) {
        assert_eq!(
            law["target"],
            json!({"package": package, "module": "<logic>", "function": name,
                   "arity": arity, "signature": "Prop"})
        );
        assert_eq!(law["location"]["path"], source);
        assert_eq!(law["declaration"]["path"], source);
    }
}

fn private_identity(
    law: &Value,
    module: &str,
    name: &str,
    arity: usize,
    signature: &str,
    source: &str,
) {
    assert_eq!(
        law["target"],
        json!({"package": "law-fixture", "module": module, "function": name,
               "arity": arity, "signature": signature})
    );
    assert_eq!(law["access"], "private");
    assert_eq!(law["declaration"]["path"], source);
}

fn checked(law: &Value, dual: bool) {
    assert_eq!(law["status"], "verified", "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert_eq!(
        law["assurance"],
        if dual {
            "native_second_checker"
        } else {
            "native_checked"
        },
        "{law}"
    );
}

fn rejected(law: &Value, status: &str) {
    assert_eq!(law["status"], status, "{law}");
    assert_eq!(law["backend"], "native", "{law}");
    assert!(law.get("assurance").is_none(), "{law}");
}

fn mode(command: &mut Command, dual: bool) -> &mut Command {
    if dual {
        command.arg("--verdict");
    }
    command
}

struct Evidence {
    path: PathBuf,
    artifact: Value,
}

impl Evidence {
    fn requirements(&self) -> Vec<Value> {
        if let Some(batch) = self.artifact["requirements"].as_array() {
            let mut ids = Vec::new();
            for item in batch {
                let id = &item["theorem"];
                assert!(id.is_object(), "{item}");
                assert!(!ids.contains(&id), "duplicate theorem identity: {item}");
                ids.push(id);
            }
            batch
                .iter()
                .map(|item| item["requirement"].clone())
                .collect()
        } else {
            vec![self.artifact["requirement"].clone()]
        }
    }

    fn replay(&self, root: &Path, dual: bool, project: bool, success: bool) -> Value {
        let mut command = replay(root, &self.path);
        if project {
            command.arg("--project").arg(root);
        }
        let result = report(mode(&mut command, dual), success);
        assert_eq!(result["format"], "mesh-native-replay-report");
        assert_eq!(
            result["status"],
            if success { "verified" } else { "unverified" }
        );
        assert_eq!(
            result["project_match"],
            if !project {
                "not_checked"
            } else if success {
                "matched"
            } else {
                "not_matched"
            },
            "{result}"
        );
        assert_eq!(result["independent_verdict"], dual && success, "{result}");
        assert_eq!(
            result["assurance"],
            if dual && success {
                "native_second_checker"
            } else {
                "native_replay"
            },
            "{result}"
        );
        for field in ["requirement", "requirements", "obligation_digest"] {
            assert_eq!(result.get(field), self.artifact.get(field), "{result}");
        }
        result
    }

    fn stale(&self, root: &Path) {
        for dual in [false, true] {
            self.replay(root, dual, false, true);
            self.replay(root, dual, true, false);
        }
    }
}

// Both modes must produce the same canonical evidence. Each theorem batch or
// scalar law must cover exactly its listed requirements, without relying on
// filenames, path-dependent IDs, or function spellings alone.
fn positive(root: &Path, inventory: &Value, tag: &str) -> BTreeMap<String, Evidence> {
    let mut evidence = BTreeMap::new();
    let expected = requirements(inventory);
    for dual in [false, true] {
        let emit = root.join(format!(".{tag}-{}", if dual { "dual" } else { "primary" }));
        let verified = report(
            mode(&mut verify(root), dual).arg("--emit-proof").arg(&emit),
            true,
        );
        assert_eq!(requirements(&verified), expected);
        for law in laws(&verified) {
            checked(law, dual);
        }
        let mut covered = Vec::new();
        let mut count = 0;
        for entry in fs::read_dir(&emit).unwrap() {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            let artifact: Value = serde_json::from_slice(&bytes).unwrap();
            let item = Evidence { path, artifact };
            let bound = item.requirements();
            let module = bound[0]["module"].as_str().unwrap().to_owned();
            assert!(bound.iter().all(|r| r["module"] == module), "{bound:?}");
            assert_eq!(
                bound,
                expected
                    .iter()
                    .filter(|r| r["module"] == module)
                    .cloned()
                    .collect::<Vec<_>>()
            );
            covered.extend(bound);
            count += 1;
            if dual {
                let first: &Evidence = &evidence[&module];
                assert_eq!(item.path.file_name(), first.path.file_name());
                assert_eq!(bytes, fs::read(&first.path).unwrap());
            } else {
                assert!(evidence.insert(module, item).is_none());
            }
        }
        assert_eq!(count, evidence.len());
        assert_eq!(covered.len(), expected.len());
        assert!(expected
            .iter()
            .all(|r| covered.iter().filter(|c| *c == r).count() == 1));
    }
    for item in evidence.values() {
        for dual in [false, true] {
            item.replay(root, dual, false, true);
            item.replay(root, dual, true, true);
        }
    }
    evidence
}

#[test]
fn native_typed_proof_imports_specialize_only_the_resolved_public_function() {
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
    let flag = "fn pick(x :: Bool) -> Bool = not x\n";
    write(root, "flag.mpl", flag);
    let logic = r#"logic
from Poly import pick(Int) -> Int as choose
from Poly import pick as copied
theorem identity(T :: Type, x :: T) do copied(T, x) == x end
proof identity do refl end
theorem picks() do choose(7) == 7 end
proof picks do refl end
"#;
    write(root, "poly.law", logic);
    write(
        root,
        "flag.law",
        "from Flag import private pick\nlaw pick(x :: Bool) -> Bool do not x end\n",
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
    let inventory = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&inventory).len(), 3);
    named_inventory(
        &inventory,
        "law-fixture",
        &[("identity", 2), ("picks", 0)],
        "poly.law",
    );
    private_identity(
        &laws(&inventory)[2],
        "Flag",
        "pick",
        1,
        "(Bool) -> Bool",
        "flag.mpl",
    );
    let evidence = positive(root, &inventory, "aliases");

    // A change to the private pick must not be attributed to either alias.
    write(root, "flag.mpl", &flag.replace("not x", "x"));
    for dual in [false, true] {
        let failure = report(mode(&mut verify(root), dual), false);
        assert_eq!(requirements(&failure), requirements(&inventory));
        for law in &laws(&failure)[..2] {
            checked(law, dual);
        }
        let law = &laws(&failure)[2];
        rejected(law, "falsified");
        let x = law["inputs"]["x"].as_bool().unwrap();
        assert_eq!(law["actual"], x);
        assert_eq!(law["expected"], !x);
        evidence["<logic>"].replay(root, dual, true, true);
    }
    evidence["Flag"].stale(root);

    write(root, "flag.mpl", flag);
    write(
        root,
        "poly.law",
        &logic.replace("choose(7) == 7", "choose(7) == 8"),
    );
    for dual in [false, true] {
        let failure = report(mode(&mut verify(root), dual), false);
        assert_eq!(laws(&failure).len(), 3);
        for law in &laws(&failure)[..2] {
            rejected(law, "unverified");
        }
        checked(&laws(&failure)[2], dual);
        evidence["Flag"].replay(root, dual, true, true);
    }
    evidence["<logic>"].stale(root);
}

fn eliminated_binder(split: &str) {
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
    let source = source.replace("cases z", &format!("{split} z"));
    write(root, "shadow.law", &source);
    let inventory = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&inventory).len(), 2);
    named_inventory(
        &inventory,
        "law-fixture",
        &[("a", 1), ("z", 0)],
        "shadow.law",
    );
    let evidence = positive(root, &inventory, split);

    // The revealed global theorem is no longer sufficient for the new goal.
    write(
        root,
        "shadow.law",
        &source.replace(
            "theorem a(z :: Bool) do 2 == 2",
            "theorem a(z :: Bool) do 2 == 3",
        ),
    );
    for dual in [false, true] {
        let failure = report(mode(&mut verify(root), dual), false);
        assert_eq!(laws(&failure).len(), 2);
        for law in laws(&failure) {
            rejected(law, "unverified");
        }
    }
    evidence["<logic>"].stale(root);
}

#[test]
fn native_cases_reveal_the_shadowed_global_theorem() {
    eliminated_binder("cases");
}

#[test]
fn native_induction_reveals_the_shadowed_global_theorem() {
    eliminated_binder("induction");
}

#[test]
fn native_preserves_the_owner_of_an_unqualified_logic_constructor() {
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
    let initial = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&initial).len(), 1);
    named_inventory(&initial, "law-fixture", &[("a_leaf", 0)], "laws/tree.law");
    let evidence = positive(root, &initial, "tree");
    let baseline = root.join(".baseline.json");
    fs::write(&baseline, serde_json::to_vec(&initial).unwrap()).unwrap();

    // Moving the source is immaterial to the constructor's owner.
    fs::rename(root.join("laws/tree.law"), root.join("laws/moved.law")).unwrap();
    let moved = report(verify(root).arg("--list"), true);
    assert_eq!(requirements(&moved), requirements(&initial));
    for dual in [false, true] {
        let preserved = report(
            mode(&mut verify(root), dual)
                .arg("--preserve")
                .arg(&baseline),
            true,
        );
        assert_eq!(preserved["preservation"]["preserved"], true);
        evidence["<logic>"].replay(root, dual, true, true);
    }

    // The historical mutation adds another constructor to the later-declared
    // owner, so the reflexive proposition still checks but its digest changes.
    write(
        root,
        "laws/moved.law",
        &law.replace("Leaf(value :: Nat)\n", "Leaf(value :: Nat)\n  Bud()\n"),
    );
    let changed = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&changed)[0]["target"], laws(&initial)[0]["target"]);
    assert_ne!(
        laws(&changed)[0]["requirement_digest"],
        laws(&initial)[0]["requirement_digest"]
    );
    positive(root, &changed, "changed-tree");
    for dual in [false, true] {
        let preserved = report(
            mode(&mut verify(root), dual)
                .arg("--preserve")
                .arg(&baseline),
            false,
        );
        checked(&laws(&preserved)[0], dual);
        assert_eq!(preserved["preservation"]["preserved"], false);
        assert_eq!(
            preserved["preservation"]["changes"][0]["target"],
            laws(&initial)[0]["target"]
        );
    }
    evidence["<logic>"].stale(root);
}

fn private_entries(custom: bool) {
    let dir = project();
    let root = dir.path();
    let main = if custom {
        write(
            root,
            "mesh.toml",
            &format!("{MANIFEST}entrypoint = \"lib/start.mpl\"\n"),
        );
        "fn retry() -> Bool do true end\n"
    } else {
        "fn retry() -> Bool do true end\nfn main() do nil end\n"
    };
    write(root, "main.mpl", main);
    write(
        root,
        "lib/start.mpl",
        "fn retry() -> Bool do false end\nfn main() do nil end\n",
    );
    let root_law = "from Main import private retry\nlaw retry() -> Bool do true end\n";
    write(root, "laws/root.law", root_law);
    write(
        root,
        "laws/entry.law",
        "from Lib.Start import private retry\nlaw retry() -> Bool do false end\n",
    );
    let inventory = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&inventory).len(), 2);
    private_identity(
        &laws(&inventory)[0],
        "Lib.Start",
        "retry",
        0,
        "() -> Bool",
        "lib/start.mpl",
    );
    private_identity(
        &laws(&inventory)[1],
        "Main",
        "retry",
        0,
        "() -> Bool",
        "main.mpl",
    );
    assert_ne!(
        laws(&inventory)[0]["requirement_digest"],
        laws(&inventory)[1]["requirement_digest"]
    );
    let evidence = positive(root, &inventory, "private");

    write(
        root,
        "main.mpl",
        &main.replace("do true end", "do false end"),
    );
    for dual in [false, true] {
        let failure = report(mode(&mut verify(root), dual), false);
        assert_eq!(requirements(&failure), requirements(&inventory));
        checked(&laws(&failure)[0], dual);
        let law = &laws(&failure)[1];
        rejected(law, "falsified");
        assert_eq!(law["actual"], false);
        assert_eq!(law["expected"], true);
        evidence["Lib.Start"].replay(root, dual, true, true);
    }
    evidence["Main"].stale(root);
    write(root, "main.mpl", main);

    write(
        root,
        "laws/root.law",
        &root_law.replace("import private", "import"),
    );
    rejects(&verify(root).arg("--list").output().unwrap(), "is private");
    fs::remove_file(root.join("laws/root.law")).unwrap();

    // The private annotation is restricted to law files. Ordinary imports
    // remain rejected; check exercises the same frontend without linking.
    write(root, "lib/helper.mpl", "fn retry() -> Bool do true end\n");
    for (import, code) in [
        ("from Main import retry", "E0031"),
        ("from Lib.Helper import retry", "E0035"),
        ("from Main import private retry", "P0001"),
    ] {
        write(
            root,
            "lib/start.mpl",
            &format!("{import}\nfn main() do nil end\n"),
        );
        diagnostic(
            &cli(root)
                .arg("check")
                .arg(root)
                .arg("--json")
                .output()
                .unwrap(),
            code,
        );
    }
    fs::remove_file(root.join("lib/helper.mpl")).unwrap();
    write(root, "lib/start.mpl", "fn main() do nil end\n");
    let entry = if custom {
        "entrypoint = \"lib/start.mpl\"\n"
    } else {
        ""
    };
    write(
        root,
        "mesh.toml",
        &format!("{MANIFEST}{entry}[dependencies]\nother = {{ path = \"deps/other\" }}\n"),
    );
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
    rejects(
        &verify(root).arg("--list").output().unwrap(),
        "must belong to the selected package",
    );
}

#[test]
fn native_private_laws_bind_same_spelled_functions_with_default_entrypoint() {
    private_entries(false);
}

#[test]
fn native_private_laws_bind_same_spelled_functions_with_custom_entrypoint() {
    private_entries(true);
}

#[test]
fn native_bitvector_equality_checks_without_extra_axioms() {
    let source = r#"
pub fn accepted(status :: Int) -> Bool = status == 429 || status == 503
pub fn different(status :: Int, other :: Int) -> Bool = status != other
pub fn wrapped() -> Bool = 9223372036854775807 + 1 == -9223372036854775807 - 1
"#;
    let logic = r#"logic
from Policy import accepted
from Policy import different
from Policy import wrapped

theorem accepts_429() do accepted(429) == true end
proof accepts_429 do refl end
theorem accepts_503() do accepted(503) == true end
proof accepts_503 do refl end
theorem excludes_500() do accepted(500) == false end
proof excludes_500 do refl end
theorem equal_is_not_different() do different(18446744073709551615, (0 - 1)) == false end
proof equal_is_not_different do refl end
theorem different_bits() do different(18446744073709551615, 0) == true end
proof different_bits do refl end
theorem wraps() do wrapped() == true end
proof wraps do refl end
"#;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "mesh.toml",
        "[package]\nname = \"model-audit\"\nversion = \"0.1.0\"\n",
    );
    write(root, "policy.mpl", source);
    write(root, "model.law", logic);
    let inventory = report(verify(root).arg("--list"), true);
    assert_eq!(laws(&inventory).len(), 6);
    named_inventory(
        &inventory,
        "model-audit",
        &[
            ("accepts_429", 0),
            ("accepts_503", 0),
            ("different_bits", 0),
            ("equal_is_not_different", 0),
            ("excludes_500", 0),
            ("wraps", 0),
        ],
        "model.law",
    );
    let evidence = positive(root, &inventory, "bitvectors");

    write(
        root,
        "policy.mpl",
        &source.replace("status == 503", "status == 501"),
    );
    for dual in [false, true] {
        let failure = report(mode(&mut verify(root), dual), false);
        assert_eq!(requirements(&failure), requirements(&inventory));
        for law in laws(&failure) {
            rejected(law, "unverified");
            assert!(
                law["reason"]
                    .as_str()
                    .unwrap()
                    .contains("proof did not check"),
                "{law}"
            );
        }
    }
    evidence["<logic>"].stale(root);
}
