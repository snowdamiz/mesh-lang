//! A nominal payload imported through another type has the same representation
//! in its declaring module, its importer, and a staged package test.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[path = "support/test_artifacts.rs"]
mod artifacts;

const SHADES: &str = r#"pub type Shade do
  Pale
  Deep(Int)
end deriving(Eq, Display, Debug)
"#;

const SWATCHES: &str = r#"from Shades import Shade

pub type Swatch do
  Painted(Shade)
  Blank
end deriving(Eq, Debug)

pub fn sample_swatch(kind :: Int) -> Swatch do
  case kind do
    0 -> Blank
    1 -> Painted(Pale)
    _ -> Painted(Deep(7))
  end
end
"#;

// Do not name Shade or its constructors here. The type of shade is inferred
// from Swatch's payload. Passing it through Option and a List, comparing it,
// and displaying it require the enum representation, not an opaque struct.
const CONSUMER: &str = r#"from Swatches import Swatch, sample_swatch

fn summarize(swatch :: Swatch) -> String do
  case swatch do
    Painted(shade) -> do
      let shades = [shade]
      let copy = List.head(shades)
      case Some(copy) do
        Some(value) -> "${inspect(value)}:${value == shade}"
        None -> "missing"
      end
    end
    Blank -> "blank"
  end
end

fn same_shade(left :: Swatch, right :: Swatch) -> Bool do
  case left do
    Painted(a) -> do
      case right do
        Painted(b) -> a == b
        Blank -> false
      end
    end
    Blank -> false
  end
end
"#;

const MAIN: &str = r#"fn main() do
  println(summarize(sample_swatch(0)))
  println(summarize(sample_swatch(1)))
  println(summarize(sample_swatch(2)))
  println("${same_shade(sample_swatch(2), sample_swatch(2))}")
  println("${same_shade(sample_swatch(1), sample_swatch(2))}")
end
"#;

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn definitions(root: &Path) {
    write(root, "shades.mpl", SHADES);
    write(root, "swatches.mpl", SWATCHES);
}

fn meshc(command: &str, root: &Path) -> Output {
    Command::new(artifacts::meshc_bin())
        .arg(command)
        .arg(root)
        .output()
        .expect("run meshc")
}

fn passed(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn check_program(root: &Path) {
    passed(&meshc("build", root));
    let run = Command::new(root.join("consumer")).output().unwrap();
    passed(&run);
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "blank\nPale:true\nDeep(7):true\ntrue\nfalse\n"
    );
}

#[test]
fn transitive_enum_payload_in_module_build() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    definitions(&root);
    write(&root, "main.mpl", &format!("{CONSUMER}\n{MAIN}"));
    check_program(&root);
}

#[test]
fn private_ordinary_sum_payload_is_usable_without_importing_its_names() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    write(
        &root,
        "bridge.mpl",
        r#"type Inner do
  Tag(Int)
  Empty
end deriving(Eq, Debug)

pub type Outer do
  Hold(Inner)
end deriving(Eq, Debug)

pub fn make_outer() -> Outer = Hold(Tag(7))
"#,
    );
    write(
        &root,
        "main.mpl",
        r##"from Bridge import Outer, make_outer

fn main() do
  case make_outer() do
    Hold(x) -> println("#{inspect(x)}:#{x == x}")
  end
end
"##,
    );
    passed(&meshc("build", &root));
    let run = Command::new(root.join("consumer")).output().unwrap();
    passed(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), "Tag(7):true\n");

    write(
        &root,
        "main.mpl",
        "from Bridge import Inner\nfn main() do nil end\n",
    );
    let output = meshc("check", &root);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stderr.contains("[E0035]")
            && stderr.contains("`Inner`")
            && stderr.contains("main.mpl"),
        "{}",
        artifacts::command_output_text(&output)
    );
}

#[test]
fn direct_import_of_enum_payload_is_a_control() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    definitions(&root);
    write(
        &root,
        "main.mpl",
        &format!("from Shades import Shade\n{CONSUMER}\n{MAIN}"),
    );
    check_program(&root);
}

#[test]
fn transitive_enum_payload_does_not_import_its_source_names() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    definitions(&root);
    for (expected, source) in [
        (
            "unknown type `Shade`",
            "fn forbidden_type(shade :: Shade) -> Shade do shade end\n",
        ),
        (
            "undefined variable `Deep`",
            "fn forbidden_constructor() do Deep(7) end\n",
        ),
    ] {
        write(&root, "main.mpl", &format!("{CONSUMER}\n{source}\n{MAIN}"));
        let output = meshc("check", &root);
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            artifacts::command_output_text(&output)
        );
    }
}

#[test]
fn hidden_nominal_name_does_not_shadow_module_qualified_constructor() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    definitions(&root);
    // Shade is a module here, not the transitive type Shade from Shades.
    // Both types export Deep, but their payload layouts differ.
    write(
        &root,
        "shade.mpl",
        r#"pub type Tone do
  Deep(String)
  Muted
end

pub fn sample_tone() -> Tone do
  Deep("module")
end
"#,
    );
    write(
        &root,
        "main.mpl",
        &format!(
            r#"import Shade
{CONSUMER}
fn main() do
  println(summarize(sample_swatch(2)))
  case Shade.sample_tone() do
    Shade.Deep(text) -> println(text)
    Shade.Muted -> println("muted")
  end
end
"#
        ),
    );
    passed(&meshc("build", &root));
    let run = Command::new(root.join("consumer")).output().unwrap();
    passed(&run);
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "Deep(7):true\nmodule\n"
    );
}

// The consumer cannot name HiddenSlot or its constructors, but its inferred
// tuple contains a HiddenSlot<SecretBytes>. Churn more than the runtime's
// per-actor live-secret limit on each exit path to observe actual cleanup,
// rather than merely successful compilation or the absence of a crash.
#[test]
fn transitive_generic_sum_resource_cleanup_on_normal_and_early_return() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("consumer");
    write(
        &root,
        "slots.mpl",
        r#"pub type HiddenSlot<T> do
  Vacant
  Stored(Int, T)
end
"#,
    );
    write(
        &root,
        "bridge.mpl",
        r#"from Slots import HiddenSlot

pub fn pack(secret :: SecretBytes) -> (HiddenSlot<SecretBytes>, Int) do
  (Stored(7, secret), 9)
end
"#,
    );
    write(
        &root,
        "main.mpl",
        r#"from Bridge import pack

fn discard(early :: Bool) -> Int ! CryptoError do
  let secret = Secret.random(1)?
  let pending = pack(secret)
  if early do return Ok(1) else nil end
  Ok(2)
end

fn churn(early :: Bool, expected :: Int) -> Bool do
  for i in 0..4200 do
    case discard(early) do
      Ok(value) -> if value != expected do return false else nil end
      Err(_) -> return false
    end
  end
  true
end

fn main() do
  println("normal:${churn(false, 2)}")
  println("early:${churn(true, 1)}")
end
"#,
    );
    passed(&meshc("build", &root));
    let run = Command::new(root.join("consumer")).output().unwrap();
    passed(&run);
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "normal:true\nearly:true\n"
    );
}

#[test]
fn transitive_enum_payload_in_path_dependency_test() {
    let temp = tempfile::tempdir().unwrap();
    let dependency = temp.path().join("palette");
    let root = temp.path().join("consumer");
    write(
        &dependency,
        "mesh.toml",
        "[package]\nname = \"palette\"\nversion = \"1.0.0\"\n",
    );
    definitions(&dependency);
    write(
        &root,
        "mesh.toml",
        "[package]\nname = \"consumer\"\nversion = \"1.0.0\"\n\n[dependencies]\npalette = { path = \"../palette\" }\n",
    );
    write(&root, "main.mpl", "fn main() do nil end\n");
    write(
        &root,
        "tests/swatches.test.mpl",
        &format!(
            r#"{CONSUMER}
test("blank and painted swatches") do
  assert(summarize(sample_swatch(0)) == "blank")
  assert(summarize(sample_swatch(1)) == "Pale:true")
  assert(summarize(sample_swatch(2)) == "Deep(7):true")
  assert(same_shade(sample_swatch(2), sample_swatch(2)))
  assert(same_shade(sample_swatch(1), sample_swatch(2)) == false)
end
"#
        ),
    );
    let output = meshc("test", &root);
    passed(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("blank and painted swatches") && stdout.contains("1 test file passed"),
        "{}",
        artifacts::command_output_text(&output)
    );
}
