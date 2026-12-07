#![cfg(unix)]

#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::process::Command;

#[test]
fn family6_atom_inspect_method_ordinary() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("atom-inspect-ordinary");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("main.mpl"),
        r##"fn main() do
  println(:ready.inspect())
  let expected = "\"ready\""
  let bare_matches = inspect(:ready) == expected
  println("#{bare_matches}")
  println(inspect([:ready]))
  println(inspect(Some(:ready)))
end
"##,
    )
    .unwrap();

    let build = Command::new(artifacts::meshc_bin())
        .arg("build")
        .arg(&project)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "meshc build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(project.join("atom-inspect-ordinary"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "program failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "\"ready\"\ntrue\n[ready]\nSome(ready)\n"
    );
}
