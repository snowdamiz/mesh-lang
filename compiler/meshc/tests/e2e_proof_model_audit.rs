use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn project(source: &str, logic: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("mesh.toml"),
        "[package]\nname = \"model-audit\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(dir.path().join("policy.mpl"), source).unwrap();
    fs::write(dir.path().join("model.law"), logic).unwrap();
    dir
}

fn verify(root: &Path, success: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_meshc"))
        .arg("verify")
        .arg(root)
        .args(["--backend", "reference", "--json", "--verdict"])
        .env_remove("MESH_VERIFY_TIMEOUT_MS")
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        success,
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn bitvector_equality_checks_without_extra_axioms() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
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
    let dir = project(source, logic);
    let report = verify(dir.path(), true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 6);
    assert!(laws.iter().all(|law| law["status"] == "verified"));

    fs::write(
        dir.path().join("policy.mpl"),
        source.replace("status == 503", "status == 501"),
    )
    .unwrap();
    let report = verify(dir.path(), false);
    assert!(report["laws"].as_array().unwrap().iter().all(|law| {
        law["status"] == "unverified"
            && law["reason"]
                .as_str()
                .unwrap()
                .contains("proof did not check")
    }));
}

#[test]
fn boolean_order_matches_native_false_before_true_in_specialized_and_generic_models() {
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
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
    let dir = project(source, &logic);
    let report = verify(dir.path(), true);
    let laws = report["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 18);
    assert!(laws.iter().all(|law| law["status"] == "verified"));
}
