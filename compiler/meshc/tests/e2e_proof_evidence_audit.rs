#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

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

fn project(source: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("mesh.toml"),
        "[package]\nname = \"evidence-audit\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    write_main(project.path(), source);
    project
}

fn write_main(root: &Path, source: &str) {
    fs::write(root.join("main.mpl"), source).unwrap();
}

fn cli(root: &Path, action: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meshc"));
    command
        .arg(action)
        .arg(root)
        .env("MESH_VERIFY_BUILD_BACKEND", "reference");
    command.env_remove("MESH_VERIFY_TIMEOUT_MS");
    command
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        artifacts::command_output_text(&output)
    );
}

fn mismatch(root: &Path, source: &str, diagnostic: &str) {
    write_main(root, source);
    let output = cli(root, "check").output().unwrap();
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(diagnostic),
        "{}",
        artifacts::command_output_text(&output)
    );
}

fn run_checked(root: &Path, stdout: &str) {
    success(cli(root, "check").output().unwrap());
    if std::env::var_os("MESH_VERIFY_LEAN").is_none() {
        return;
    }
    artifacts::ensure_mesh_rt_staticlib();
    let binary = root.join(if cfg!(windows) { "mesh.exe" } else { "mesh" });
    success(
        cli(root, "build")
            .arg("--output")
            .arg(&binary)
            .output()
            .unwrap(),
    );
    let native = Command::new(binary).output().unwrap();
    assert!(
        native.status.success() && native.stdout == stdout.as_bytes(),
        "{}",
        artifacts::command_output_text(&native)
    );
}

#[test]
fn theorem_indices_share_nat_arithmetic_and_accept_grouping() {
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
    run_checked(project.path(), "42\n42\n0\n0\n0\n42\n1\n");
    mismatch(
        project.path(),
        &source.replace("same((1 + 1))", "same((1 + 2))"),
        "type mismatch",
    );
}

#[test]
fn evidence_indices_are_checked_with_later_constructor_and_function_arguments() {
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
    run_checked(project.path(), "1\n42\n3\n6\n0\n3\n");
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
fn proof_fields_and_theorem_arguments_preserve_native_evaluation_order() {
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
    run_checked(project.path(), "first\nsecond\n42\nthird\n42\n42\n9\n");
}

#[test]
fn local_and_imported_predicates_keep_distinct_qualified_types() {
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
    run_checked(project.path(), "2\n1\n2\n");
    mismatch(
        project.path(),
        &source.replace("local(two)", "local(one)"),
        "type mismatch",
    );
}

#[test]
fn arithmetic_leaves_use_evidence_from_tuples_callbacks_fields_and_results() {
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
    run_checked(project.path(), "12\n13\n14\n15\n16\n16\n16\n16\n17\n18\n");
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
fn opaque_arithmetic_cannot_assign_a_rigid_index_or_escape_unchecked() {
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
    success(cli(project.path(), "check").output().unwrap());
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
fn closed_theorem_can_reexport_the_imported_predicate_identity() {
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
    run_checked(project.path(), "1\n");
    mismatch(
        project.path(),
        &source.replace("Proof<Other.Fits<1>>", "Proof<Other.Fits<2>>"),
        "type mismatch",
    );
}
