#[path = "support/test_artifacts.rs"]
mod artifacts;
#[path = "support/seeded_scalar.rs"]
mod seeded_scalar;

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

struct Case {
    name: &'static str,
    params: &'static str,
    result: &'static str,
    implementation: &'static str,
    expected: &'static str,
    mutant: &'static str,
    samples: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        name: "wrap_add",
        params: "x :: Int",
        result: "Int",
        implementation: "x + 1",
        expected: "x - -1",
        mutant: "if x == 9223372036854775807 do x else x + 1 end",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    Case {
        name: "wrap_neg",
        params: "x :: Int",
        result: "Int",
        implementation: "-x",
        expected: "0 - x",
        mutant: "if x == -9223372036854775808 do 0 else -x end",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    Case {
        name: "wrap_mul",
        params: "x :: Int",
        result: "Int",
        implementation: "x * 2 - 3",
        expected: "x + x + -3",
        mutant: "x * 2",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    // Qualified primitive Default methods lower to the same literal MIR
    // used by bare default(). Both verification models must agree with
    // native execution, including the counterexamples for changed laws.
    Case {
        name: "qualified_int_default",
        params: "x :: Int",
        result: "Int",
        implementation: "x + Int.default()",
        expected: "x",
        mutant: "x + 1",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    Case {
        name: "qualified_bool_default",
        params: "x :: Bool",
        result: "Bool",
        implementation: "x || Bool.default()",
        expected: "x",
        mutant: "true",
        samples: &["false", "true"],
    },
    Case {
        name: "signed_order",
        params: "x :: Int",
        result: "Bool",
        implementation: "x < 0",
        expected: "x <= -1",
        mutant: "false",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    Case {
        name: "bool_order",
        params: "a :: Bool, b :: Bool",
        result: "Bool",
        implementation: "!(a <= b && a >= b) && (a < b || a > b)",
        expected: "a != b",
        mutant: "a == b",
        samples: &["false, false", "false, true", "true, false", "true, true"],
    },
    Case {
        name: "bool_short",
        params: "a :: Bool, b :: Bool",
        result: "Bool",
        implementation: "a && b || !a && !b",
        expected: "if a do b else !b end",
        mutant: "a != b",
        samples: &["false, false", "false, true", "true, false", "true, true"],
    },
    Case {
        name: "shadowed",
        params: "x :: Int, b :: Bool",
        result: "Int",
        implementation:
            "let x = x + 1\nlet y = if b do\n let x = x * 2\n x\nelse\n x - 1\nend\ny + x",
        expected: "if b do (x + 1) * 3 else x + (x + 1) end",
        mutant: "x",
        samples: &["-1, true", "0, false", "9223372036854775807, true"],
    },
    Case {
        name: "guarded",
        params: "x :: Int, b :: Bool",
        result: "Int",
        implementation:
            "case x + 1 do\n x when x > 0 && b -> x * 2\n x when x < 0 -> x - 5\n _ -> x\nend",
        expected: "if x + 1 > 0 && b do (x + 1) * 2 else if x + 1 < 0 do x - 4 else x end",
        mutant: "x",
        samples: &[
            "-2, false",
            "0, false",
            "0, true",
            "9223372036854775807, true",
        ],
    },
    Case {
        name: "signed_case",
        params: "x :: Int",
        result: "Int",
        implementation: "case x do\n -9223372036854775808 -> -9\n -1 -> 4\n _ -> 0\nend",
        expected: "if x == -9223372036854775808 do -9 else if x == -1 do 4 else 0 end",
        mutant: "0",
        samples: &["-9223372036854775808", "-1", "0", "9223372036854775807"],
    },
    Case {
        name: "calls",
        params: "x :: Int, b :: Bool",
        result: "Int",
        implementation: "bump(x |> imported_bump(b), !b)",
        expected: "x",
        mutant: "x + 1",
        samples: &[
            "-9223372036854775808, false",
            "0, true",
            "9223372036854775807, true",
        ],
    },
    Case {
        name: "unit_discard",
        params: "x :: Int",
        result: "Int",
        implementation: "let ignored = nothing(x)\nif x > 0 do\n let x = x - 1\n nil\nend\nx + 1",
        expected: "x + 1",
        mutant: "x",
        samples: &[
            "-9223372036854775808",
            "-1",
            "0",
            "1",
            "9223372036854775807",
        ],
    },
    Case {
        name: "no_args",
        params: "",
        result: "Int",
        implementation: "-9223372036854775808",
        expected: "9223372036854775807 + 1",
        mutant: "0",
        samples: &[""],
    },
];

fn compiler(action: &str, project: &Path, backend: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
    command
        .arg(action)
        .arg(project)
        .env_remove("MESH_VERIFY_TIMEOUT_MS");
    if action == "verify" {
        command.args(["--backend", backend]);
    } else {
        command.env("MESH_VERIFY_BUILD_BACKEND", backend);
    }
    if backend == "native" {
        command
            .env("MESH_VERIFY_Z3", project.join("missing-z3"))
            .env("MESH_VERIFY_LEAN", project.join("missing-lean"));
    } else {
        command
            .env("MESH_VERIFY_Z3", checker_path("MESH_VERIFY_Z3", "z3"))
            .env("MESH_VERIFY_LEAN", checker_path("MESH_VERIFY_LEAN", "lean"));
    }
    command
}

fn write(project: &Path, name: &str, source: &str) {
    fs::write(project.join(name), source).unwrap();
}

fn project() -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    write(
        project.path(),
        "mesh.toml",
        "[package]\nname = \"scalar-audit\"\nversion = \"0.1.0\"\n",
    );
    write(project.path(), "main.mpl", "fn main() do nil end\n");
    project
}

fn run_command(command: &mut Command, budget: Duration) -> Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("start {command:?}: {e}"));
    artifacts::wait_with_timeout(child, budget)
        .unwrap_or_else(|error| panic!("{command:?}: {error}"))
}

fn checked_report(output: Output, success: bool) -> Value {
    assert_eq!(
        output.status.success(),
        success,
        "{}",
        artifacts::command_output_text(&output)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(&output)))
}

fn law<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|law| law["target"]["function"] == name)
        .unwrap_or_else(|| panic!("missing {name} in {report}"))
}

fn declaration(keyword: &str, name: &str, case: &Case, body: &str) -> String {
    format!(
        "{keyword} {name}({}) -> {} do\n{body}\nend\n",
        case.params, case.result
    )
}

fn write_laws(project: &Path, mutant: bool) {
    for case in CASES {
        let body = if mutant { case.mutant } else { case.expected };
        write(
            project,
            &format!("{}.law", case.name),
            &format!(
                "from Policy import {}\n{}",
                case.name,
                declaration("law", case.name, case, body)
            ),
        );
    }
}

fn checker_path(variable: &str, executable: &str) -> PathBuf {
    let path = std::env::var_os(variable).map(PathBuf::from).or_else(|| {
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join(executable))
                .find(|path| path.is_file())
        })
    });
    path.unwrap_or_else(|| {
        panic!("reference scalar audit requires {variable} or {executable} on PATH")
    })
}

fn require_pinned_reference_tools() {
    for (variable, executable, expected) in [
        ("MESH_VERIFY_Z3", "z3", "4.15.7"),
        ("MESH_VERIFY_LEAN", "lean", "4.36.0"),
    ] {
        let path = checker_path(variable, executable);
        let result = run_command(
            Command::new(&path).arg("--version"),
            Duration::from_secs(10),
        );
        let version = String::from_utf8(result.stdout).unwrap();
        assert!(result.status.success(), "{variable} at {path:?}: {version}");
        assert_eq!(
            version
                .split_whitespace()
                .nth(2)
                .map(|s| s.trim_end_matches(',')),
            Some(expected),
            "{variable} at {path:?}: {version}"
        );
        println!("{variable} at {path:?}: {}", version.trim());
    }
}

fn check_backend(verdict: &Value, backend: &str) {
    if backend == "native" {
        assert_eq!(verdict["backend"], "native", "{verdict}");
        if verdict["status"] == "verified" {
            assert_eq!(verdict["assurance"], "native_checked", "{verdict}");
        } else {
            assert!(verdict.get("assurance").is_none(), "{verdict}");
        }
    } else {
        assert!(verdict.get("backend").is_none(), "{verdict}");
        assert!(verdict.get("assurance").is_none(), "{verdict}");
    }
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 and Lean 4.36.0"]
fn automatic_scalar_laws_and_every_reported_witness_agree_with_native_results() {
    require_pinned_reference_tools();
    run_scalar_audit("reference");
}

#[test]
fn native_scalar_laws_and_every_reported_witness_agree_with_compiled_results() {
    run_scalar_audit("native");
}

fn run_scalar_audit(backend: &str) {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    write(
        root,
        "utility.mpl",
        "pub fn imported_bump(x :: Int, b :: Bool) -> Int do if b do x + 1 else x - 1 end end\n",
    );
    let mut policy = String::from(
        "from Utility import imported_bump\n\
         fn bump(x :: Int, b :: Bool) -> Int do if b do x + 1 else x - 1 end end\n\
         fn nothing(x :: Int) do let unused = x + 1\n nil end\n",
    );
    for case in CASES {
        policy.push_str(&declaration("pub fn", case.name, case, case.implementation));
    }
    write(root, "policy.mpl", &policy);
    let verify = || {
        let mut command = compiler("verify", root, backend);
        command.arg("--json");
        command
    };
    write_laws(root, false);
    let baseline = checked_report(run_command(&mut verify(), Duration::from_secs(90)), true);
    println!("{backend} hand true: {baseline}");
    for case in CASES {
        check_backend(law(&baseline, case.name), backend);
        assert_eq!(
            law(&baseline, case.name)["status"],
            "verified",
            "{}",
            case.name
        );
    }

    write_laws(root, true);
    let mutated = checked_report(run_command(&mut verify(), Duration::from_secs(90)), false);
    println!("{backend} hand false: {mutated}");
    let mut runner = format!(
        "from Policy import {}\n",
        CASES
            .iter()
            .map(|case| case.name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    for case in CASES {
        runner.push_str(&declaration(
            "fn",
            &format!("expected_{}", case.name),
            case,
            case.expected,
        ));
        runner.push_str(&declaration(
            "fn",
            &format!("mutant_{}", case.name),
            case,
            case.mutant,
        ));
    }
    runner.push_str("fn main() do\n");
    let mut labels = Vec::new();
    for case in CASES {
        let verdict = law(&mutated, case.name);
        check_backend(verdict, backend);
        assert_eq!(verdict["status"], "falsified", "{verdict}");
        assert_ne!(verdict["actual"], verdict["expected"], "{verdict}");
        for args in case.samples {
            let name = case.name;
            runner.push_str(&format!(
                "  println(\"#{{{name}({args})}} #{{expected_{name}({args})}}\")\n"
            ));
            labels.push((name, None));
        }
        let names: Vec<_> = case
            .params
            .split(',')
            .filter_map(|param| param.split_once("::").map(|(name, _)| name.trim()))
            .collect();
        let inputs = verdict["inputs"].as_object().unwrap();
        assert_eq!(inputs.len(), names.len(), "{verdict}");
        let args = names
            .iter()
            .map(|name| {
                let input = &inputs[*name];
                assert!(input.is_i64() || input.is_boolean(), "{verdict}");
                input.to_string()
            })
            .collect::<Vec<_>>()
            .join(", ");
        let name = case.name;
        runner.push_str(&format!(
            "  println(\"#{{{name}({args})}} #{{mutant_{name}({args})}}\")\n"
        ));
        labels.push((name, Some(verdict)));
    }
    runner.push_str("end\n");
    write(root, "main.mpl", &runner);

    let binary = root.join(if cfg!(windows) {
        "runner.exe"
    } else {
        "runner"
    });
    let built = run_command(
        compiler("build", root, backend)
            .arg("--output")
            .arg(&binary),
        Duration::from_secs(60),
    );
    assert!(
        built.status.success(),
        "{}",
        artifacts::command_output_text(&built)
    );
    let native = run_command(&mut Command::new(binary), Duration::from_secs(10));
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    let stdout = String::from_utf8(native.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.len(), labels.len(), "{stdout}");
    for ((name, witness), line) in labels.into_iter().zip(lines) {
        let (actual, expected) = line.split_once(' ').unwrap();
        let actual: Value = serde_json::from_str(actual).unwrap();
        let expected: Value = serde_json::from_str(expected).unwrap();
        if let Some(verdict) = witness {
            assert_eq!(actual, verdict["actual"], "{name}: {verdict}");
            assert_eq!(expected, verdict["expected"], "{name}: {verdict}");
        } else {
            assert_eq!(actual, expected, "{name} baseline");
        }
    }
}

#[test]
fn math_pi_and_similarly_named_locals_have_distinct_native_and_law_values() {
    run_math_pi("native");
}

#[test]
#[ignore = "explicit reference lane requires Z3 4.15.7 and Lean 4.36.0"]
fn reference_math_pi_and_similarly_named_locals_have_distinct_native_and_law_values() {
    require_pinned_reference_tools();
    run_math_pi("reference");
}

fn run_math_pi(backend: &str) {
    artifacts::ensure_mesh_rt_staticlib();
    let dir = project();
    let root = dir.path();
    let body = "let stored = mesh_math_pi\n stored";
    write(
        root,
        "policy.mpl",
        &format!("pub fn identity(mesh_math_pi :: Int) -> Int do\n {body} end\n"),
    );
    write(root, "identity.law", &format!("from Policy import identity\nlaw identity(mesh_math_pi :: Int) -> Int do\n {body} end\n"));
    write(
        root,
        "main.mpl",
        r##"from Policy import identity
from Math import pi
fn main() do
  let mesh_math_pi = identity(42)
  println("#{mesh_math_pi} #{Math.pi == 3.141592653589793} #{pi == 3.141592653589793}")
end
"##,
    );
    let bin = root.join(if cfg!(windows) {
        "runner.exe"
    } else {
        "runner"
    });
    let build = run_command(
        compiler("build", root, backend).arg("--output").arg(&bin),
        Duration::from_secs(60),
    );
    assert!(
        build.status.success(),
        "{}",
        artifacts::command_output_text(&build)
    );
    let native = run_command(&mut Command::new(bin), Duration::from_secs(10));
    assert!(
        native.status.success(),
        "{}",
        artifacts::command_output_text(&native)
    );
    assert_eq!(
        String::from_utf8(native.stdout).unwrap().trim(),
        "42 true true"
    );
    let report = checked_report(
        run_command(
            compiler("verify", root, backend).arg("--json"),
            Duration::from_secs(10),
        ),
        true,
    );
    println!("{backend} math pi: {report}");
    check_backend(law(&report, "identity"), backend);
    assert_eq!(law(&report, "identity")["status"], "verified");
}
