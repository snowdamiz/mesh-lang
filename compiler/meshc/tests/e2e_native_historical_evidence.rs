#[path = "support/test_artifacts.rs"]
mod artifacts;

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

// Exact historical evidence fixtures from e2e_laws.rs and
// e2e_proof_evidence_audit.rs. Run the native build/test gate explicitly,
// even on a developer machine with neither reference verifier installed.
const MANIFEST: &str = "[package]\nname = \"evidence-audit\"\nversion = \"0.1.0\"\n";

fn write(root: &Path, relative: &str, source: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

fn project(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mesh.toml", MANIFEST);
    write_main(dir.path(), source);
    dir
}

fn write_main(root: &Path, source: &str) {
    write(root, "main.mpl", source);
}

fn cli(root: &Path, action: &str, target: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
    command
        .arg(action)
        .arg(target)
        .env_remove("MESH_VERIFY_TIMEOUT_MS")
        .env("MESH_VERIFY_BUILD_BACKEND", "native")
        .env("MESH_VERIFY_Z3", root.join("missing-z3"))
        .env("MESH_VERIFY_LEAN", root.join("missing-lean"));
    command
}

fn on_cli(action: &str, root: &Path) -> Command {
    cli(root, action, root)
}

fn verify(root: &Path) -> Command {
    let mut command = on_cli("verify", root);
    command.args(["--json", "--backend", "native"]);
    command
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(output)
    );
}

fn fails(output: &Output, diagnostic: &str) {
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(diagnostic),
        "expected {diagnostic}: {}",
        artifacts::command_output_text(output)
    );
}

fn report(output: &Output) -> Value {
    success(output);
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", artifacts::command_output_text(output)))
}

fn requirement(law: &Value) -> Value {
    let target = &law["target"];
    json!({
        "package": target["package"],
        "module": target["module"],
        "function": target["function"],
        "arity": target["arity"],
        "signature": target["signature"],
        "access": law["access"],
        "requirement_digest": law["requirement_digest"],
    })
}

// Independently check every named theorem and replay every emitted package
// batch in detached and project-matched mode. Compare requirement envelopes,
// not merely the theorem count or artifact filenames.
fn verify_and_replay(root: &Path, count: usize) {
    let emit = root.join(".historical-proof");
    let verified = report(
        &verify(root)
            .arg("--verdict")
            .arg("--emit-proof")
            .arg(&emit)
            .output()
            .unwrap(),
    );
    let inventory = report(&verify(root).arg("--list").output().unwrap());
    let mut remaining: Vec<_> = inventory["laws"]
        .as_array()
        .unwrap()
        .iter()
        .map(requirement)
        .collect();
    assert_eq!(remaining.len(), count, "{inventory}");
    let laws = verified["laws"].as_array().unwrap();
    assert_eq!(laws.len(), count, "{verified}");
    for law in laws {
        assert_eq!(law["status"], "verified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert_eq!(law["assurance"], "native_second_checker", "{law}");
        assert!(remaining.contains(&requirement(law)), "{law}");
    }
    for entry in fs::read_dir(&emit).unwrap() {
        let path = entry.unwrap().path();
        let artifact: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let requirements = artifact["requirements"].as_array().unwrap();
        assert!(!requirements.is_empty(), "{path:?}");
        for entry in requirements {
            let index = remaining
                .iter()
                .position(|r| *r == entry["requirement"])
                .unwrap_or_else(|| panic!("unexpected requirement: {entry}"));
            remaining.remove(index);
        }
        for (project, expected_match) in [(None, "not_checked"), (Some(root), "matched")] {
            let mut command = cli(root, "replay", &path);
            command.args(["--json", "--verdict"]);
            if let Some(project) = project {
                command.arg("--project").arg(project);
            }
            let replay = report(&command.output().unwrap());
            assert_eq!(replay["status"], "verified", "{replay}");
            assert_eq!(replay["project_match"], expected_match, "{replay}");
            assert_eq!(replay["assurance"], "native_second_checker", "{replay}");
            assert_eq!(replay["independent_verdict"], true, "{replay}");
            assert_eq!(replay["requirements"], artifact["requirements"]);
            assert_eq!(replay["obligation_digest"], artifact["obligation_digest"]);
        }
    }
    assert!(
        remaining.is_empty(),
        "missing artifact requirements: {remaining:?}"
    );
}

fn binary(root: &Path, name: &str) -> std::path::PathBuf {
    root.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    })
}

fn build(root: &Path, target: &Path) -> Output {
    on_cli("build", root)
        .arg("--output")
        .arg(target)
        .output()
        .unwrap()
}

fn run_checked(root: &Path, stdout: &str, theorem_count: usize) {
    success(&on_cli("check", root).output().unwrap());
    verify_and_replay(root, theorem_count);
    artifacts::ensure_mesh_rt_staticlib();
    let target = binary(root, "evidence");
    success(&build(root, &target));
    let native = Command::new(target).output().unwrap();
    success(&native);
    assert_eq!(native.stdout, stdout.as_bytes());
}

fn mismatch(root: &Path, source: &str, diagnostic: &str) {
    write_main(root, source);
    fails(&on_cli("check", root).output().unwrap(), diagnostic);
    let target = binary(root, "rejected");
    fails(&build(root, &target), diagnostic);
    assert!(!target.exists());
}

#[test]
fn native_applies_a_checked_theorem_to_static_indices_and_native_proof_arguments() {
    let dir = project("fn main() do nil end\n");
    let root = dir.path();
    let vector = include_str!("fixtures/proofs/evidence_native/vector.mpl").replace(
        "  pub theorem allowed_two()",
        r#"  fn Admitted(size :: Nat) -> Prop do FitsTwo(size) end

  pub theorem admit(size :: Nat, known :: FitsTwo(size)) do Admitted(size) end
  proof admit do exact known end

  pub theorem admit_successor(small :: Nat, known :: FitsTwo(Nat.succ(small))) do
    Admitted(Nat.succ(small))
  end
  proof admit_successor do exact known end

  pub theorem allowed_two()"#,
    );
    write(root, "vector.mpl", &vector);
    let main = r#"import Vector
from Vector import allowed_two, admit

fn admit_index<n :: Nat>(witness :: Proof<FitsTwo<Succ<n>>>) -> Proof<Admitted<Succ<n>>> do
  admit(Succ(n), witness)
end

fn request_evidence() -> Proof<FitsTwo<2>> do
  println("evaluated")
  allowed_two
end

fn request_size() -> Int = 2

fn submit(witness :: Proof<Admitted<2>>) do
  println("admitted")
end

fn main() do
  submit(Vector.admit(1 + 1, request_evidence()))
  submit(admit_index(allowed_two))
  submit(Vector.admit_successor(1, allowed_two))
end
"#;
    for (bad, diagnostic) in [
        (
            main.replace("Vector.admit(1 + 1,", "Vector.admit(1,"),
            "type mismatch: expected `1`, found `2`",
        ),
        (
            main.replace("Vector.admit(1 + 1,", "Vector.admit(request_size(),"),
            "a theorem's Nat argument requires a static Nat expression",
        ),
        (
            main.replace("submit(admit_index(allowed_two))", "let unchecked = admit"),
            "apply this theorem directly",
        ),
    ] {
        write(root, "main.mpl", &bad);
        let target = binary(root, "rejected");
        fails(&build(root, &target), diagnostic);
        assert!(!target.exists());
    }

    write(root, "main.mpl", main);
    run_checked(root, "evaluated\nadmitted\nadmitted\nadmitted\n", 4);

    let test = "tests/admission.test.mpl";
    write(
        root,
        test,
        r#"from Vector import allowed_two, admit

fn receipt(witness :: Proof<Admitted<2>>) -> Int = 42

test("accepts checked evidence") do
  assert_eq(receipt(admit(2, allowed_two)), 42)
end
"#,
    );
    let tested = cli(root, "test", &root.join(test)).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        artifacts::command_output_text(&tested)
    );
    assert!(artifacts::command_output_text(&tested).contains("accepts checked evidence"));

    write(
        root,
        "vector.mpl",
        &vector.replace(
            "proof admit do exact known end",
            "proof admit do exact Eq.refl(0) end",
        ),
    );
    let target = binary(root, "rejected");
    fails(&build(root, &target), "proof did not check");
    assert!(!target.exists());
    let tested = cli(root, "test", &root.join(test)).output().unwrap();
    let output = artifacts::command_output_text(&tested);
    assert!(
        !tested.status.success() && output.contains("proof did not check"),
        "{output}"
    );
}

#[test]
fn native_inline_modules_export_checked_theorems_at_their_original_location() {
    let dir = project("fn main() do nil end\n");
    let root = dir.path();
    let source = r#"from Receipts import two
pub module Receipts do
  logic do
    pub theorem two() do 2 == 2 end
    proof two do refl end
  end
end
fn take(p :: Proof<NatEq<2, 2>>) -> Int = 2
fn main() do println("${take(two)}") end
"#;
    write(root, "main.mpl", source);
    let law = &report(&verify(root).arg("--list").output().unwrap())["laws"][0];
    assert_eq!(law["location"]["path"], "main.mpl");
    assert_eq!(law["location"]["line"], 4);
    run_checked(root, "2\n", 1);
    write(
        root,
        "main.mpl",
        &source.replace("do refl end", "do goal end"),
    );
    let target = binary(root, "rejected");
    fails(&build(root, &target), "goal");
    assert!(!target.exists());
}

const PROOFS: &str = r#"logic do
  pub theorem same(n :: Nat) do n == n end
  proof same do refl end

  pub theorem both(n :: Nat, first :: n == n, m :: Nat, second :: m == m) do
    n == n
  end
  proof both do exact first end

  pub theorem two() do 2 == 2 end
  proof two do refl end
end

type Vec<n :: Nat> do
  Empty -> Vec<0>
  More<k :: Nat>(Vec<k>) -> Vec<Succ<k>>
end
"#;

#[test]
fn native_theorem_indices_share_nat_arithmetic_and_accept_grouping() {
    let source = format!(
        "{PROOFS}{}",
        r#"
fn next<n :: Nat>(v :: Vec<n>) -> Proof<NatEq<Succ<n>, Succ<n>>> = same((1 + n))
fn zero<n :: Nat>(v :: Vec<n>) -> Proof<NatEq<0, 0>> = same(0 - n)
fn cancel<n :: Nat>(v :: Vec<n>) -> Proof<NatEq<0, 0>> = same(n - n)
fn nested<n :: Nat>(v :: Vec<n>) -> Proof<NatEq<0, 0>> = same((n + 2) * 0)
fn consume(p :: Proof<NatEq<2, 2>>) -> Int = 42
fn consume_zero(p :: Proof<NatEq<0, 0>>) -> Int = 0
fn by_shape<n :: Nat>(v :: Vec<n>) -> Int do
  case v do
    Empty -> consume(same(n + 2))
    More(_) -> 1
  end
end

fn main() do
  let v = More(Empty)
  println("${consume(next(v))}")
  println("${consume(same((1 + 1)))}")
  println("${consume_zero(zero(v))}")
  println("${consume_zero(cancel(v))}")
  println("${consume_zero(nested(v))}")
  println("${by_shape(Empty)}")
  println("${by_shape(v)}")
end
"#
    );
    let project = project(&source);
    run_checked(project.path(), "42\n42\n0\n0\n0\n42\n1\n", 3);
    mismatch(
        project.path(),
        &source.replace("same((1 + 1))", "same((1 + 2))"),
        "type mismatch",
    );
}

#[test]
fn native_evidence_indices_are_checked_with_later_constructor_and_function_arguments() {
    let source = format!(
        "{PROOFS}{}",
        r#"
type Ticket<n :: Nat> do
  Issue<k :: Nat>(Proof<NatEq<NatAdd<k, 2>, NatAdd<k, 2>>>, Vec<k>, Int) -> Ticket<k>
end
type Certificate<n :: Nat> do
  Certify<k :: Nat>(Proof<NatEq<NatAdd<k, 2>, NatAdd<k, 2>>>) -> Certificate<k>
end
fn certified_one(value :: Certificate<1>) -> Int = 1

fn read(ticket :: Ticket<1>) -> Int do
  case ticket do
    Issue(witness, _, value) -> value
  end
end
fn unseal(ticket :: Ticket<1>) -> Proof<NatEq<3, 3>> do
  case ticket do
    Issue(witness, _, _) -> witness
  end
end
fn accept(witness :: Proof<NatEq<3, 3>>) -> Int = 3
fn multiplied<n :: Nat>(witness :: Proof<NatEq<NatMul<n, 3>, NatMul<n, 3>>>, v :: Vec<n>) -> Int = 6
fn saturated<n :: Nat>(witness :: Proof<NatEq<NatSub<n, 2>, NatSub<n, 2>>>, v :: Vec<n>) -> Int = 0
fn assembled<n :: Nat, m :: Nat>(witness :: Proof<NatEq<NatAdd<n, m>, NatAdd<n, m>>>, left :: Vec<n>, right :: Vec<m>) -> Int = 3

fn main() do
  let single = More(Empty)
  let double = More(single)
  let certified = Certify(same(3))
  println("${certified_one(certified)}")
  let ticket :: Ticket<1> = Issue(same(3), single, 42)
  println("${read(ticket)}")
  println("${accept(unseal(ticket))}")
  println("${multiplied(same(6), double)}")
  println("${saturated(same(0), single)}")
  println("${assembled(same(3), single, double)}")
end
"#
    );
    let project = project(&source);
    run_checked(project.path(), "1\n42\n3\n6\n0\n3\n", 3);
    for wrong in [
        source.replace("Certify(same(3))", "Certify(same(4))"),
        source.replace("Issue(same(3), single", "Issue(same(4), single"),
        source.replace("multiplied(same(6), double)", "multiplied(same(5), double)"),
        source.replace("saturated(same(0), single)", "saturated(same(1), single)"),
        source.replace(
            "saturated(same(0), single)",
            "saturated(same(0), More(double))",
        ),
        source.replace(
            "assembled(same(3), single, double)",
            "assembled(same(4), single, double)",
        ),
    ] {
        mismatch(project.path(), &wrong, "type mismatch");
    }
}

#[test]
fn native_proof_fields_and_theorem_arguments_preserve_native_evaluation_order() {
    let source = format!(
        "{PROOFS}{}",
        r#"
struct Box<T> do
  witness :: T
  number :: Int
end
fn evidence(label :: String) -> Proof<NatEq<2, 2>> do
  println(label)
  two
end
fn make(label :: String) -> Box<Proof<NatEq<2, 2>>> do
  Box { witness: evidence(label), number: 42 }
end
fn identity<T>(x :: T) -> T = x
fn consume(witness :: Proof<NatEq<2, 2>>) -> Int = 42
fn early() -> Int do
  both(2, return 9, 2, evidence("unreachable"))
  0
end

fn main() do
  println("${consume(both(2, make("first").witness, 2, identity(evidence("second"))))}")
  let b = make("third")
  println("${consume(b.witness)}")
  println("${b.number}")
  println("${early()}")
end
"#
    );
    let project = project(&source);
    run_checked(project.path(), "first\nsecond\n42\nthird\n42\n42\n9\n", 3);
}

#[test]
fn native_arithmetic_leaves_use_evidence_from_tuples_callbacks_fields_and_results() {
    let source = format!(
        "{PROOFS}{}",
        r#"
fn proof_first<n :: Nat, m :: Nat>(arg :: (Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>, Vec<n>, Vec<m>)) -> Int = 12
fn proof_last<n :: Nat, m :: Nat>(arg :: (Vec<n>, Vec<m>, Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>)) -> Int = 13
fn callback<n :: Nat, m :: Nat>(f :: Fun(Vec<n>, Vec<m>) -> Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>, left :: Vec<n>, right :: Vec<m>) -> Int = 14
struct Receipt<T> do
  fields :: T
end
fn read<n :: Nat, m :: Nat>(value :: Receipt<(Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>, Vec<n>, Vec<m>)>) -> Int = 15
type Ticket<n :: Nat> do
  Issue<k :: Nat>(Proof<NatEq<NatSub<k,2>,NatSub<k,2>>>) -> Ticket<k>
end
fn make() -> Ticket<1> = Issue(same(0))
fn accept(value :: Ticket<1>) -> Int = 16
fn chain<n :: Nat, m :: Nat, k :: Nat>(first :: Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>, second :: Proof<NatEq<NatAdd<m,k>,NatAdd<m,k>>>, known :: Vec<k>) -> Int = 17
type Seal<n :: Nat, m :: Nat, k :: Nat> do
  AtZero<b :: Nat, c :: Nat> -> Seal<0,b,c>
  Stamp<a :: Nat, b :: Nat, c :: Nat>(Proof<NatEq<NatAdd<a,b>,NatAdd<a,b>>>, Proof<NatEq<NatAdd<b,c>,NatAdd<b,c>>>, Vec<c>) -> Seal<a,b,c>
end

fn main() do
  let left = More(Empty)
  let right = More(left)
  println("${proof_first((same(3), left, right))}")
  println("${proof_last((left, right, same(3)))}")
  println("${callback(fn(x,y) -> same(3) end, left, right)}")
  let receipt = Receipt { fields: (same(3), left, right) }
  println("${read(receipt)}")
  let annotated :: Ticket<1> = Issue(same(0))
  println("${accept(annotated)}")
  println("${accept(make())}")
  println("${accept(Issue(same(0)))}")
  let inferred = Issue(same(0))
  println("${accept(inferred)}")
  println("${chain(same(5), same(3), left)}")
  let seal = Stamp(same(5), same(3), left)
  case seal do
    Stamp(_, _, _) -> println("18")
  end
end
"#,
    );
    let project = project(&source);
    run_checked(
        project.path(),
        "12\n13\n14\n15\n16\n16\n16\n16\n17\n18\n",
        3,
    );
    for wrong in [
        source.replace("proof_first((same(3)", "proof_first((same(4)"),
        source.replace(
            "proof_last((left, right, same(3)",
            "proof_last((left, right, same(4)",
        ),
        source.replace("fn(x,y) -> same(3)", "fn(x,y) -> same(4)"),
        source.replace("fields: (same(3)", "fields: (same(4)"),
        source.replace("fn make() -> Ticket<1>", "fn make() -> Ticket<3>"),
        source.replace(
            "let annotated :: Ticket<1> = Issue(same(0))",
            "let annotated :: Ticket<1> = Issue(same(1))",
        ),
        source.replace("accept(Issue(same(0)))", "accept(Issue(same(1)))"),
        source.replace("chain(same(5)", "chain(same(1)"),
        source.replace(
            "let annotated :: Ticket<1> = Issue(same(0))",
            "let ignored = Issue(same(0))\n  let annotated :: Ticket<1> = Issue(same(0))",
        ),
    ] {
        mismatch(project.path(), &wrong, "type mismatch");
    }
}

#[test]
fn native_opaque_arithmetic_cannot_assign_a_rigid_index_or_escape_unchecked() {
    let valid = format!(
        "{PROOFS}{}",
        r#"
fn ambiguous<n :: Nat, m :: Nat>(p :: Proof<NatEq<NatAdd<n,m>,NatAdd<n,m>>>) -> Int = 1
fn fixed<n :: Nat>(p :: Proof<NatEq<NatSub<n,2>,NatSub<n,2>>>, v :: Vec<n>) -> Int = 2
fn main() do
  println("${fixed(same(0), More(Empty))}")
end
"#
    );
    let project = project(&valid);
    run_checked(project.path(), "2\n", 3);
    for wrong in [
        format!("{valid}\nfn unresolved() -> Int = ambiguous(same(3))\n"),
        format!("{valid}\nfn rigid<n :: Nat>(v :: Vec<n>) -> Int = fixed(same(0), v)\n"),
        format!("{valid}\nfn rigid_inverse<n :: Nat>(v :: Vec<n>) -> Int = fixed(same(1), v)\n"),
        format!("{valid}\nfn rigid_return<n :: Nat>(v :: Vec<n>) -> Proof<NatEq<NatSub<n,2>,NatSub<n,2>>> = same(0)\n"),
        format!("{valid}\nfn escape<n :: Nat>(v :: Vec<n>) -> Int do\n  case v do\n    Empty -> fixed(same(0), v)\n    More(_) -> fixed(same(0), v)\n  end\nend\n"),
    ] {
        mismatch(project.path(), &wrong, "type mismatch");
    }
}

#[test]
fn native_local_and_imported_predicates_keep_distinct_qualified_types() {
    let source = r#"from Other import one
logic do
  fn Fits(n :: Nat) -> Prop do n == 2 end
  pub theorem two() do Fits(2) end
  proof two do refl end
end

fn local(p :: Proof<Fits<2>>) -> Int = 2
fn imported(p :: Proof<Other.Fits<1>>) -> Int = 1
fn own(p :: Proof<Main.Fits<2>>) -> Int = 2

fn main() do
  println("${local(two)}")
  println("${imported(one)}")
  println("${own(two)}")
end
"#;
    let project = project(source);
    fs::write(
        project.path().join("mesh.toml"),
        "[package]\nname = \"evidence-audit\"\nversion = \"0.1.0\"\n[dependencies]\nother = { path = \"library\" }\n",
    )
    .unwrap();
    fs::create_dir(project.path().join("library")).unwrap();
    fs::write(
        project.path().join("library/mesh.toml"),
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        project.path().join("library/other.mpl"),
        r#"logic do
  fn Fits(n :: Nat) -> Prop do n == 1 end
  pub theorem one() do Fits(1) end
  proof one do refl end
end
"#,
    )
    .unwrap();
    run_checked(project.path(), "2\n1\n2\n", 2);
    mismatch(
        project.path(),
        &source.replace("local(two)", "local(one)"),
        "type mismatch",
    );
}

#[test]
fn native_closed_theorem_can_reexport_the_imported_predicate_identity() {
    let source = r#"from Other import one
logic do
  pub theorem again() do Fits(1) end
  proof again do exact one end
end
fn accept(p :: Proof<Other.Fits<1>>) -> Int = 1
fn main() do
  println("${accept(again)}")
end
"#;
    let project = project(source);
    fs::write(
        project.path().join("other.mpl"),
        r#"logic do
  fn Fits(n :: Nat) -> Prop do n == 1 end
  pub theorem one() do Fits(1) end
  proof one do refl end
end
"#,
    )
    .unwrap();
    run_checked(project.path(), "1\n", 2);
    mismatch(
        project.path(),
        &source.replace("Proof<Other.Fits<1>>", "Proof<Other.Fits<2>>"),
        "type mismatch",
    );
}

#[test]
fn family9_proof_erasure_preserves_evaluation_order_at_o0_and_o2() {
    let source = r#"logic do
  pub theorem two() do 2 == 2 end
  proof two do refl end
  pub theorem both(n :: Nat, first :: n == n, m :: Nat, second :: m == m) do n == n end
  proof both do exact first end
end
struct Box<T> do
  witness :: T
  number :: Int
end
fn evidence(label :: String) -> Proof<NatEq<2, 2>> do
  println(label)
  two
end
fn make(label :: String) -> Box<Proof<NatEq<2, 2>>> do
  Box { witness: evidence(label), number: 42 }
end
fn consume(witness :: Proof<NatEq<2, 2>>) -> Int = 42
fn through(f :: Fun() -> Proof<NatEq<2, 2>>) -> Int = consume(f())
fn pair(x :: (Proof<NatEq<2, 2>>, Int)) -> Int do
  let (_, number) = x
  number
end
fn main() do
  println("${consume(both(2, make("first").witness, 2, evidence("second")))}")
  let b = make("third")
  println("${consume(b.witness)}")
  println("${b.number}")
  println("${pair((evidence("fourth"), 5))}")
  println("${through(fn() -> evidence("fifth") end)}")
end
"#;
    let dir = project(source);
    let root = dir.path();
    let verdict = report(&verify(root).arg("--verdict").output().unwrap());
    let laws = verdict["laws"].as_array().unwrap();
    assert_eq!(laws.len(), 2, "{verdict}");
    for law in laws {
        assert_eq!(law["status"], "verified", "{law}");
        assert_eq!(law["backend"], "native", "{law}");
        assert_eq!(law["assurance"], "native_second_checker", "{law}");
    }

    artifacts::ensure_mesh_rt_staticlib();
    for opt in ["0", "2"] {
        let target = binary(root, &format!("evidence-o{opt}"));
        let mut command = on_cli("build", root);
        command.args(["--opt-level", opt, "--output"]).arg(&target);
        if opt == "0" {
            command.arg("--emit-llvm");
        }
        success(&command.output().unwrap());
        let native = Command::new(&target).output().unwrap();
        success(&native);
        assert_eq!(
            native.stdout, b"first\nsecond\n42\nthird\n42\n42\nfourth\n5\nfifth\n42\n",
            "O{opt}"
        );
        if opt == "0" {
            let ir = fs::read_to_string(target.with_extension("ll")).unwrap();
            assert!(ir
                .lines()
                .any(|line| line.starts_with("define {} @Main__evidence(ptr")));
            assert!(ir
                .lines()
                .any(|line| line.starts_with("define i64 @Main__consume({}")));
        }
    }
}
