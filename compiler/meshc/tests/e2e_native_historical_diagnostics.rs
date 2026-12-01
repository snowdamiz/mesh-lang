// Native-only regression for the open-goal diagnostic in e2e_laws.rs.
#[path = "support/test_artifacts.rs"]
mod artifacts;

use serde_json::Value;
use std::fs;
use std::process::Command;

fn open_goal(path: &str, source: &str, expected_shape: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("mesh.toml"),
        "[package]\nname = \"native-goal-fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(root.join("main.mpl"), "fn main() do nil end\n").unwrap();
    fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    fs::write(root.join(path), source).unwrap();

    for options in [&[][..], &["--verdict"][..]] {
        let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
            .env_remove("MESH_VERIFY_TIMEOUT_MS")
            .env("MESH_VERIFY_BUILD_BACKEND", "native")
            .env("MESH_VERIFY_Z3", root.join("missing-z3"))
            .env("MESH_VERIFY_LEAN", root.join("missing-lean"))
            .arg("verify")
            .arg(root)
            .args(["--json", "--backend", "native"])
            .args(options)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{}",
            artifacts::command_output_text(&output)
        );
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(&output)));
        let laws = report["laws"].as_array().unwrap();
        assert_eq!(laws.len(), 1, "{report}");
        let law = &laws[0];
        assert_eq!(law["status"], "unverified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert!(law.get("assurance").is_none(), "{law}");
        assert_eq!(law["proof_location"]["path"], path, "{law}");
        assert_eq!(law["unsupported_at"], law["proof_location"], "{law}");
        let reason = law["reason"].as_str().unwrap();
        assert!(
            reason.contains(&format!(
                "open Mesh proof goal: ⊢ {expected_shape} (core syntax)"
            )),
            "{reason}"
        );
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        let diagnostic = diagnostics
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|diagnostic| diagnostic["code"] == "V0003")
            .unwrap_or_else(|| panic!("expected V0003: {diagnostics}"));
        assert!(
            diagnostic["file"].as_str().unwrap().ends_with(path),
            "{diagnostic}"
        );
    }
}

#[test]
fn native_first_order_open_goal_reports_the_historical_target() {
    open_goal(
        "laws/open.law",
        "logic\ntheorem pending(value :: Nat) do value == value end\nproof pending do goal end\n",
        "Equal(Var(0), Var(0))",
    );
}

#[test]
fn native_dependent_open_goal_reports_the_actual_remaining_subgoal() {
    open_goal(
        "laws/dependent-open.law",
        "logic\ntheorem pending(T :: Type, value :: T) do (value == value) && (value == value) end\nproof pending do split do refl, goal end end\n",
        "Eq(Local(1), Local(0), Local(0))",
    );
}
