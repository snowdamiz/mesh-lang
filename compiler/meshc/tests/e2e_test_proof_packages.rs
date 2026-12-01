#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn manifest(name: &str) -> String {
    format!("[package]\nname = {name:?}\nversion = \"1.0.0\"\n")
}

fn proof(module: &str, function: &str, actual: i64, claim: i64) -> String {
    format!(
        "pub fn {function}() -> Int = {actual}\n\nlogic do\n  from {module} import {function}\n  theorem value_proof() do {function}() == {claim} end\n  proof value_proof do refl end\nend\n"
    )
}

const CROSS_PACKAGE_PROOF: &str = "logic do\n  from Answer import dependency_value\n  theorem value_proof() do dependency_value() == 42 end\n  proof value_proof do refl end\nend\n";

fn project(root: &Path, dependency: &str) {
    write(
        root,
        "mesh.toml",
        &format!("{}\n[dependencies]\n{dependency}\n", manifest("consumer")),
    );
    write(root, "main.mpl", "fn main() do nil end\n");
    write(root, "local.mpl", &proof("Local", "local_value", 7, 7));
    write(
        root,
        "tests/value.test.mpl",
        "from Answer import dependency_value\ntest(\"dependency value\") do\n  assert(dependency_value() == 42)\nend\n",
    );
}

fn run(root: &Path) -> Command {
    let mut command = Command::new(artifacts::meshc_bin());
    command
        .arg("test")
        .arg(root)
        .env("MESH_VERIFY_BUILD_BACKEND", "reference")
        .env_remove("MESH_VERIFY_TIMEOUT_MS");
    command
}

fn passed(output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("1 test file passed")
            && stdout.contains("dependency value"),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn failed(output: &Output, expected: &str) {
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(expected),
        "{}",
        artifacts::command_output_text(output)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("1 test file passed"));
}

#[test]
fn nested_dependencies_and_unrelated_nested_packages_keep_their_ownership() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, "answer = { path = \"vendor/answer\" }");
    let dependency = root.join("vendor/answer");
    write(&dependency, "mesh.toml", &manifest("answer"));
    write(
        &dependency,
        "answer.mpl",
        &proof("Answer", "dependency_value", 42, 42),
    );
    write(
        &dependency,
        "tests/ignored.test.mpl",
        "test(\"nested package test\") do\n  assert(true)\nend\n",
    );
    let unrelated = root.join("vendor/unrelated");
    write(&unrelated, "mesh.toml", &manifest("unrelated"));
    write(&unrelated, "broken.mpl", "not valid Mesh source!\n");
    write(
        &unrelated,
        "tests/ignored.test.mpl",
        "test(\"also not a consumer test\") do\n  assert(false)\nend\n",
    );

    failed(
        &run(root)
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
            .output()
            .unwrap(),
        "set MESH_VERIFY_LEAN",
    );
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        passed(&run(root).output().unwrap());
        let nested = run(&dependency).output().unwrap();
        assert!(
            nested.status.success()
                && String::from_utf8_lossy(&nested.stdout).contains("nested package test"),
            "{}",
            artifacts::command_output_text(&nested)
        );
        write(
            &dependency,
            "answer.mpl",
            &proof("Answer", "dependency_value", 42, 43),
        );
        failed(&run(root).output().unwrap(), "proof did not check");
        write(
            &dependency,
            "answer.mpl",
            &proof("Answer", "dependency_value", 42, 42),
        );
    }
    write(root, "local.mpl", CROSS_PACKAGE_PROOF);
    failed(&run(root).output().unwrap(), "must belong to this package");
}

#[test]
fn installed_registry_dependencies_keep_their_ownership_and_lock() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(
        root,
        "\"acme/answer\" = \"1.0.0\"\nshared = { path = \"vendor/shared\" }",
    );
    let shared = root.join("vendor/shared");
    write(&shared, "mesh.toml", &manifest("shared"));
    write(&shared, "common.mpl", "pub fn shared() -> Int = 3\n");
    let dependency = root.join(".mesh/packages/acme/answer@1.0.0");
    write(
        &dependency,
        "mesh.toml",
        &format!(
            "{}\n[dependencies]\nshared = {{ path = \"../../../../vendor/shared\" }}\n",
            manifest("acme/answer")
        ),
    );
    write(
        &dependency,
        "answer.mpl",
        &proof("Answer", "dependency_value", 42, 42),
    );
    let lock = r#"version = 1
[[packages]]
name = "acme/answer"
version = "1.0.0"
source = "fixture"
revision = "1.0.0"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#;
    write(root, "mesh.lock", lock);

    failed(
        &run(root)
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
            .output()
            .unwrap(),
        "set MESH_VERIFY_LEAN",
    );
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        passed(&run(root).output().unwrap());
        write(
            &dependency,
            "answer.mpl",
            &proof("Answer", "dependency_value", 42, 43),
        );
        failed(&run(root).output().unwrap(), "proof did not check");
        write(
            &dependency,
            "answer.mpl",
            &proof("Answer", "dependency_value", 42, 42),
        );
    }
    write(root, "local.mpl", CROSS_PACKAGE_PROOF);
    failed(&run(root).output().unwrap(), "must belong to this package");
    write(root, "local.mpl", &proof("Local", "local_value", 7, 7));
    write(root, "mesh.lock", &lock.replace("1.0.0", "2.0.0"));
    failed(&run(root).output().unwrap(), "not checksum-pinned");
}

#[cfg(unix)]
#[test]
fn unused_git_installations_do_not_interfere_with_a_proof_free_test() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "mesh.toml", &manifest("isolated"));
    write(root, "main.mpl", "fn main() = 0\n");
    write(
        root,
        "run.test.mpl",
        "test(\"dependency value\") do\n  assert(true)\nend\n",
    );
    fs::create_dir_all(root.join(".mesh/deps")).unwrap();
    std::os::unix::fs::symlink("unavailable", root.join(".mesh/deps/unused")).unwrap();
    passed(&run(root).output().unwrap());
}

#[test]
fn installed_git_dependency_uses_the_original_checkout_and_pinned_revision() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(
        root,
        "answer = { git = \"https://example.invalid/answer.git\" }",
    );
    let dependency = root.join(".mesh/deps/answer");
    write(&dependency, "mesh.toml", &manifest("answer"));
    write(
        &dependency,
        "answer.mpl",
        &proof("Answer", "dependency_value", 42, 42),
    );
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&dependency)
            .args([
                "-c",
                "user.name=Mesh test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            artifacts::command_output_text(&output)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "-q"]);
    git(&["add", "mesh.toml", "answer.mpl"]);
    git(&["commit", "-qm", "fixture"]);
    let head = git(&["rev-parse", "HEAD"]);
    let locked = format!("version = 1\n[[packages]]\nname = \"answer\"\nversion = \"1.0.0\"\nsource = \"fixture\"\nrevision = \"{}\"\n", head.trim());
    write(root, "mesh.lock", &locked);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        passed(&run(root).output().unwrap());
    }
    write(
        root,
        "mesh.lock",
        &locked.replace(head.trim(), &"0".repeat(40)),
    );
    failed(&run(root).output().unwrap(), "revision mismatch");
}
