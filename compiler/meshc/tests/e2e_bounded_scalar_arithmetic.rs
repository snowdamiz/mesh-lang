//! Ordinary finite conformance for documented Int arithmetic.

use std::fmt::Write;
use std::process::Command;

#[path = "support/test_artifacts.rs"]
mod artifacts;

#[test]
fn small_integer_arithmetic_matches_host_results() {
    let mut source = String::from(
        r##"fn report(a :: Int, b :: Int) do
  let sum = a + b
  let difference = a - b
  let product = a * b
  let quotient = a / b
  let remainder = a % b
  let negated = -a
  println("#{a},#{b}: #{sum},#{difference},#{product},#{quotient},#{remainder},#{negated}")
end

fn main() do
"##,
    );
    let mut expected = String::new();
    for a in [-7_i64, -3, 0, 3, 7] {
        for b in [1_i64, 2, 3, 4] {
            writeln!(source, "  report({a}, {b})").unwrap();
            writeln!(
                expected,
                "{a},{b}: {},{},{},{},{},{}",
                a + b,
                a - b,
                a * b,
                a / b,
                a % b,
                -a,
            )
            .unwrap();
        }
    }
    source.push_str("end\n");

    let meshc = artifacts::meshc_bin();
    for opt_level in ["0", "1", "2"] {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("main.mpl"), &source).unwrap();

        let build = Command::new(&meshc)
            .arg("build")
            .arg(&project)
            .args(["--opt-level", opt_level])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "meshc build failed at O{opt_level}:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr),
        );

        let run = Command::new(project.join("project")).output().unwrap();
        assert!(
            run.status.success(),
            "program failed at O{opt_level}:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr),
        );
        assert_eq!(
            String::from_utf8(run.stdout).unwrap(),
            expected,
            "Int arithmetic differs from host results at O{opt_level}",
        );
    }
}
