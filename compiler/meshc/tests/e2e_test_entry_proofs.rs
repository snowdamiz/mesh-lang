#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn write(root: &Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn project(root: &Path, entry: Option<&str>) {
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

fn test_command(root: &Path) -> Command {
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
            && !stdout.contains("original entry"),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn failed(output: &Output, expected: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains(expected),
        "{}",
        artifacts::command_output_text(output)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("1 test file passed"));
}

#[test]
fn original_entry_proofs_are_checked_as_written() {
    for (entry, module) in [("main.mpl", "Main"), ("lib/start.mpl", "Lib.Start")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        project(root, (entry != "main.mpl").then_some(entry));
        write(root, entry, &proof(module, 42));
        let test_file = root.join("tests/answer.test.mpl");

        let unavailable = test_command(&test_file)
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
            .output()
            .unwrap();
        failed(&unavailable, "set MESH_VERIFY_LEAN");

        if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
            passed(&test_command(&test_file).output().unwrap());
            write(
                root,
                entry,
                &proof(module, 42).replace("fn main() do println(\"original entry\") end\n", ""),
            );
            passed(&test_command(&test_file).output().unwrap());
            write(root, entry, &proof(module, 43));
            failed(&test_command(root).output().unwrap(), "proof did not check");
        }
    }
}

#[test]
fn displaced_default_entry_proofs_are_checked_with_a_custom_entry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, Some("lib/start.mpl"));
    write(root, "lib/start.mpl", "fn main() do nil end\n");
    write(root, "main.mpl", &proof("Main", 42));

    let unavailable = test_command(root)
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
        .output()
        .unwrap();
    failed(&unavailable, "set MESH_VERIFY_LEAN");

    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        passed(&test_command(root).output().unwrap());
        write(root, "main.mpl", &proof("Main", 43));
        failed(&test_command(root).output().unwrap(), "proof did not check");
    }
}

#[test]
fn tests_do_not_require_an_executable_entry_or_check_proof_free_entry_code() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    let run = || {
        test_command(root)
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
            .output()
            .unwrap()
    };
    passed(&run());
    fs::remove_file(root.join("app.mpl")).unwrap();
    write(
        root,
        "tests/answer.test.mpl",
        "test(\"answer\") do\n  assert(1 == 1)\nend\n",
    );
    passed(&run());
    write(
        root,
        "main.mpl",
        "# logic do\nfn main() do\n  nonexistent_function()\nend\n",
    );
    passed(&run());
}

#[test]
fn original_custom_entry_remains_unavailable_to_test_imports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, Some("lib/start.mpl"));
    write(
        root,
        "lib/start.mpl",
        "pub fn entry_only() -> Int = 42\nfn main() do nil end\n",
    );
    write(
        root,
        "tests/answer.test.mpl",
        "from Lib.Start import entry_only\ntest(\"answer\") do\n  assert(entry_only() == 42)\nend\n",
    );
    failed(&test_command(root).output().unwrap(), "Lib.Start");
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        write(
            root,
            "lib/start.mpl",
            &proof("Lib.Start", 42).replace("entry_answer", "entry_only"),
        );
        failed(&test_command(root).output().unwrap(), "Lib.Start");
    }
}

#[test]
fn malformed_entry_logic_is_not_discarded() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(
        root,
        "main.mpl",
        "fn main() do nil end\nlogic do\n  theorem missing_end() do True end\n",
    );
    failed(
        &test_command(root).output().unwrap(),
        "expected `end` to close logic block",
    );
}

#[cfg(unix)]
#[test]
fn test_native_path_dependencies_still_link_with_entry_proofs() {
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let package = temp.path().join("native-math");
    project(&root, Some("lib/start.mpl"));
    write(
        &root,
        "mesh.toml",
        "[package]\nname = \"native-entry-test\"\nversion = \"0.1.0\"\nentrypoint = \"lib/start.mpl\"\n\n[dependencies]\nnative-math = { path = \"../native-math\" }\n",
    );
    write(
        &package,
        "math.c",
        "#include <stdint.h>\nint64_t mesh_test_add(int64_t a, int64_t b) { return a+b; }\n",
    );
    for (program, args) in [
        ("cc", vec!["-c", "math.c", "-o", "math.o"]),
        ("ar", vec!["rcs", "libmath.a", "math.o"]),
    ] {
        let output = Command::new(program)
            .args(args)
            .current_dir(&package)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            artifacts::command_output_text(&output)
        );
    }
    let digest = Sha256::digest(fs::read(package.join("libmath.a")).unwrap());
    let target = mesh_codegen::link::effective_target_triple(None).unwrap();
    write(
        &package,
        "mesh.toml",
        &format!(
            "[package]\nname = \"native-math\"\nversion = \"0.1.0\"\n\n[native]\nabi = 1\nbindings = [\"bindings/math.mpl\"]\n\n[[native.libraries]]\ntarget = {target:?}\npath = \"libmath.a\"\nsha256 = \"{digest:x}\"\n"
        ),
    );
    write(
        &package,
        "bindings/math.mpl",
        "@native(\"mesh_test_add\")\npub fn add(a :: Int, b :: Int) -> Int\n",
    );
    write(
        &root,
        "tests/answer.test.mpl",
        "from Bindings.Math import add\ntest(\"native answer\") do\n  assert(add(19, 23) == 42)\nend\n",
    );
    let prefix = "from Bindings.Math import add\n";
    write(
        &root,
        "lib/start.mpl",
        &format!("{prefix}fn main() do println(\"${{add(20, 22)}}\") end\n"),
    );
    passed(&test_command(&root).output().unwrap());
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let source = proof("Lib.Start", 42)
            .replace("println(\"original entry\")", "println(\"${add(20, 22)}\")");
        write(&root, "lib/start.mpl", &format!("{prefix}{source}"));
        passed(&test_command(&root).output().unwrap());
    }
}

#[test]
fn staged_proofs_can_use_lemmas_checked_against_the_real_entry() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    for (entry, module) in [("main.mpl", "Main"), ("lib/start.mpl", "Lib.Start")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        project(root, (entry != "main.mpl").then_some(entry));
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
        passed(&test_command(root).output().unwrap());
        write(root, entry, &format!("pub fn main() -> Int = 42\nlogic do\n from {module} import main as entry_answer\n theorem entry_value() do entry_answer() == 42 end\n proof entry_value do refl end\nend\n"));
        write(
            root,
            "policy.mpl",
            &policy.replace(
                "import entry_answer() -> Int",
                "import main() -> Int as entry_answer",
            ),
        );
        passed(&test_command(root).output().unwrap());
        write(
            root,
            "policy.test-support.mpl",
            &support.replace("== 42", "== 43"),
        );
        failed(&test_command(root).output().unwrap(), "proof did not check");
    }
}

#[test]
fn a_proof_can_import_the_original_entry_function_from_another_module() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(root, "main.mpl", "pub fn main() -> Int = 42\n");
    let policy = "logic do\n from Main import main as original\n theorem entry_value() do original() == 42 end\n proof entry_value do refl end\nend\n";
    write(root, "policy.mpl", policy);
    passed(&test_command(root).output().unwrap());
    write(root, "main.mpl", "pub fn main() -> Int = 43\n");
    failed(&test_command(root).output().unwrap(), "proof did not check");
}

#[test]
fn original_and_staged_native_models_share_the_same_checked_nominal_type() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(
        root,
        "flag.mpl",
        "pub type Flag do\n On\n Off\nend\npub fn enabled() -> Flag = On\n",
    );
    write(
        root,
        "main.mpl",
        r#"from Flag import Flag, enabled
pub fn entry_flag() -> Flag = enabled()
fn main() = 0
logic do
  from Main import entry_flag
  from Flag import enabled
  theorem entry_enabled() do entry_flag() == enabled() end
  proof entry_enabled do refl end
end
"#,
    );
    write(
        root,
        "rule.mpl",
        r#"logic do
  theorem still_enabled() do entry_flag() == enabled() end
  proof still_enabled do exact entry_enabled() end
end
"#,
    );
    passed(&test_command(root).output().unwrap());
}

#[test]
fn entry_and_test_support_can_model_independent_types_with_the_same_name() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(
        root,
        "main.mpl",
        r#"pub type Flag do
  On
  Off
end
pub fn application_flag() -> Flag = On
fn main() = 0
logic do
  from Main import Flag as ApplicationFlag
  from Main import application_flag
  theorem is_on() do application_flag() == ApplicationFlag.On end
  proof is_on do refl end
end
"#,
    );
    write(root, "policy.mpl", "pub fn alive() -> Int = 1\n");
    write(
        root,
        "policy.test-support.mpl",
        r#"pub type Flag do
  Red
  Green
end
pub fn test_flag() -> Flag = Red
logic do
  from Policy import Flag as TestFlag
  from Policy import test_flag
  theorem separate_flags() do test_flag() == TestFlag.Red && application_flag() == ApplicationFlag.On end
  proof separate_flags do split do refl, exact is_on() end end
end
"#,
    );
    passed(&test_command(root).output().unwrap());
}

#[test]
fn test_only_proof_import_uses_the_test_harness_helper() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(root, "main.mpl", "fn main() do unknown_function() end\n");
    write(
        root,
        "tests/answer.test.mpl",
        r#"pub fn test_helper() -> Int = 42

logic do
  from Main import test_helper
  theorem test_value() do test_helper() == 42 end
  proof test_value do refl end
end

test("test helper") do
  assert(test_helper() == 42)
end
"#,
    );
    passed(&test_command(root).output().unwrap());
}

// Native entry checks must work with Lean deliberately unavailable. In
// particular, the staged harness can have a different executable definition
// with the same source spelling as an original-entry logic import.
fn native_test_command(root: &Path) -> Command {
    let mut command = test_command(root);
    command
        .env("MESH_VERIFY_BUILD_BACKEND", "native")
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
    command
}

#[test]
fn native_staged_entry_lemmas_and_function_imports_keep_original_meaning() {
    for (entry, module) in [("main.mpl", "Main"), ("lib/start.mpl", "Lib.Start")] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        project(root, (entry != "main.mpl").then_some(entry));
        write(root, entry, &proof(module, 42));
        write(root, "tests/answer.test.mpl",
            "from Policy import entry_answer\ntest(\"isolated entry\") do\n assert(entry_answer() == 7)\nend\n");
        write(
            root,
            "policy.mpl",
            &format!(
                r#"logic do
  from {module} import entry_answer() -> Int
  theorem uses_entry() do entry_answer() == 42 end
  proof uses_entry do exact entry_value() end
end
"#
            ),
        );
        let support = r#"pub fn entry_answer() -> Int = 7
logic do
  from Policy import entry_answer as staged_answer
  theorem both_values() do entry_answer() == 42 && staged_answer() == 7 end
  proof both_values do split do exact uses_entry(), refl end end
end
"#;
        write(root, "policy.test-support.mpl", support);
        // Original theorem, staged alias, and theorem evidence all checked.
        passed(&native_test_command(root).output().unwrap());
        write(
            root,
            "policy.test-support.mpl",
            &support.replace("staged_answer() == 7", "staged_answer() == 42"),
        );
        let wrong_staged = native_test_command(root).output().unwrap();
        failed(&wrong_staged, "both_values");
        failed(&wrong_staged, "V0301");
        write(root, "policy.test-support.mpl", support);
        write(root, entry, &proof(module, 43));
        let wrong_entry = native_test_command(root).output().unwrap();
        failed(&wrong_entry, "entry_value");
        failed(&wrong_entry, "V0301");
    }
}

#[test]
fn native_original_entry_import_from_surviving_module_without_inline_entry_proof() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(root, "main.mpl", "pub fn main() -> Int = 42\n");
    write(
        root,
        "policy.mpl",
        r#"logic do
  from Main import main as original
  theorem entry_value() do original() == 42 end
  proof entry_value do refl end
end
"#,
    );
    passed(&native_test_command(root).output().unwrap());
    write(root, "main.mpl", "pub fn main() -> Int = 43\n");
    let wrong_entry = native_test_command(root).output().unwrap();
    failed(&wrong_entry, "entry_value");
    failed(&wrong_entry, "V0301");
}

#[test]
fn native_composed_nominal_models_share_only_checked_owners() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root, None);
    write(
        root,
        "flag.mpl",
        "pub type SharedFlag do\n On\n Off\nend\npub fn enabled() -> SharedFlag = On\n",
    );
    write(
        root,
        "main.mpl",
        r#"from Flag import SharedFlag, enabled
pub type PrivateFlag do
  Up
  Down
end
pub fn entry_flag() -> SharedFlag = enabled()
pub fn entry_private() -> PrivateFlag = Up
fn main() = 0
logic do
  from Main import entry_flag
  from Main import entry_private
  from Main import PrivateFlag as ApplicationFlag
  from Flag import enabled
  theorem entry_enabled() do entry_flag() == enabled() end
  proof entry_enabled do refl end
  theorem entry_up() do entry_private() == ApplicationFlag.Up end
  proof entry_up do refl end
end
"#,
    );
    write(root, "policy.mpl", "pub fn alive() -> Int = 1\n");
    let support = r#"pub type PrivateFlag do
  Up
  Down
end
pub fn test_flag() -> PrivateFlag = Up
logic do
  from Policy import PrivateFlag as TestFlag
  from Policy import test_flag
  theorem shared_and_private() do entry_flag() == enabled() && test_flag() == TestFlag.Up end
  proof shared_and_private do split do exact entry_enabled(), refl end end
end
"#;
    write(root, "policy.test-support.mpl", support);
    passed(&native_test_command(root).output().unwrap());
    // Identical private family names and constructor signatures do not
    // establish identity across an entry displacement.
    write(
        root,
        "policy.test-support.mpl",
        &support.replace(
            "test_flag() == TestFlag.Up",
            "test_flag() == ApplicationFlag.Up",
        ),
    );
    failed(
        &native_test_command(root).output().unwrap(),
        "shared_and_private",
    );
}
