use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn manifest(root: &Path, name: &str, extra: &str) {
    write(
        root,
        "mesh.toml",
        &format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n{extra}"),
    );
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn verify(root: &Path, args: &[&str]) -> Output {
    verify_backend(root, "reference", args)
}

fn verify_backend(root: &Path, backend: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_meshc"))
        .arg("verify")
        .arg(root)
        .args(["--backend", backend, "--json"])
        .args(args)
        .env_remove("MESH_VERIFY_TIMEOUT_MS")
        .output()
        .unwrap()
}

fn report(output: Output, success: bool) -> Value {
    assert_eq!(
        output.status.success(),
        success,
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn list(root: &Path) -> Value {
    report(verify(root, &["--list"]), true)
}

fn baseline(root: &Path, value: &Value) {
    fs::write(root.join(".baseline.json"), value.to_string()).unwrap();
}

fn preserve(root: &Path, success: bool) -> Value {
    report(
        verify(
            root,
            &["--preserve", root.join(".baseline.json").to_str().unwrap()],
        ),
        success,
    )
}

fn law<'a>(inventory: &'a Value, name: &str) -> &'a Value {
    inventory["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|law| law["target"]["function"] == name)
        .unwrap()
}

fn all_verified(report: &Value) {
    assert!(
        report["laws"]
            .as_array()
            .unwrap()
            .iter()
            .all(|law| law["status"] == "verified"),
        "{report}"
    );
}

#[test]
fn dependency_theorems_follow_the_inline_module_not_the_carrier_path() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(
        root,
        "root",
        "[dependencies]\na = { path = \"old-a\" }\nb = { path = \"old-b\" }\n",
    );
    manifest(&root.join("old-a"), "shared", "");
    manifest(&root.join("old-b"), "shared", "");
    let first = "# π before the module\npub module Receipts do\n  logic do\n    theorem identity() do 1 == 1 end\n    proof identity do refl end\n  end\nend\n";
    let second = "pub module Certificates do\n  logic do\n    theorem identity() do 2 == 2 end\n    proof identity do refl end\n  end\nend\n";
    write(root, "old-a/carrier.mpl", first);
    write(root, "old-b/bundle.mpl", second);
    let before = list(root);
    baseline(root, &before);
    let old = before["laws"].as_array().unwrap();
    assert_eq!(old.len(), 2);
    assert_ne!(old[0]["target"], old[1]["target"]);
    let receipts = old
        .iter()
        .find(|law| {
            law["location"]["path"]
                .as_str()
                .unwrap()
                .ends_with("carrier.mpl")
        })
        .unwrap();
    assert_eq!(
        receipts["location"]["start"],
        first.find("theorem identity").unwrap()
    );
    assert_eq!(receipts["location"]["line"], 4);
    assert_eq!(receipts["location"]["column"], 5);
    assert_eq!(
        receipts["proof_location"]["start"],
        first.find("proof identity").unwrap()
    );

    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let mut legacy = before.clone();
        for law in legacy["laws"].as_array_mut().unwrap() {
            let carrier = Path::new(law["location"]["path"].as_str().unwrap())
                .file_name()
                .unwrap()
                .to_str()
                .unwrap();
            law["target"]["module"] = format!("<dependency-logic:{carrier}>").into();
        }
        baseline(root, &legacy);
        assert_eq!(preserve(root, true)["preservation"]["preserved"], true);
        baseline(root, &before);
    }

    // Move the dependency itself and rename an unchanged inline module's carrier.
    fs::rename(root.join("old-a"), root.join("z-new-a")).unwrap();
    fs::rename(
        root.join("z-new-a/carrier.mpl"),
        root.join("z-new-a/renamed.mpl"),
    )
    .unwrap();
    manifest(
        root,
        "root",
        "[dependencies]\na = { path = \"z-new-a\" }\nb = { path = \"old-b\" }\n",
    );
    let moved = list(root);
    let new = moved["laws"].as_array().unwrap();
    for (old, new) in old.iter().zip(new) {
        assert_eq!(old["target"], new["target"]);
        assert_eq!(old["requirement_digest"], new["requirement_digest"]);
    }
    let relocated = new
        .iter()
        .find(|law| {
            law["location"]["path"]
                .as_str()
                .unwrap()
                .ends_with("renamed.mpl")
        })
        .unwrap();
    assert_eq!(relocated["target"], receipts["target"]);
    assert_ne!(relocated["location"]["path"], receipts["location"]["path"]);
    assert_eq!(
        relocated["location"]["start"],
        receipts["location"]["start"]
    );

    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let preserved = preserve(root, true);
        assert_eq!(preserved["preservation"]["preserved"], true);
        all_verified(&preserved);

        // Moving to another module is a change of owner, not a file-only move.
        write(
            root,
            "z-new-a/renamed.mpl",
            &first.replace("Receipts", "OtherReceipts"),
        );
        let rejected = preserve(root, false);
        all_verified(&rejected);
        let changes = rejected["preservation"]["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["target"], receipts["target"]);
        assert_eq!(changes[0]["change"], "missing");
    }
}

#[test]
fn digests_distinguish_statement_dependencies_from_shadowed_and_proof_only_names() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(root, "bindings", "");
    let input = r#"logic
fn helper() -> Nat do 1 end
fn indirect() -> Nat do helper() end
theorem a_local(helper :: Nat) do helper == helper end
proof a_local do refl end
theorem b_quantified() do forall helper :: Nat do helper == helper end end
proof b_quantified do intro x do refl end end
theorem c_let() do let helper :: Nat = 2; helper == helper end
proof c_let do refl end
theorem d_direct() do indirect() == indirect() end
proof d_direct do refl end
theorem e_proof_only() do 1 == 1 end
proof e_proof_only do exact d_direct() end
theorem f_initializer() do let helper :: Nat = helper(); helper == helper end
proof f_initializer do refl end
theorem g_statement_lemma() do d_direct() == d_direct() end
proof g_statement_lemma do refl end
"#;
    write(root, "original.law", input);
    let before = list(root);
    baseline(root, &before);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let original = preserve(root, true);
        all_verified(&original);
    }

    let changed = input
        .replace("fn helper() -> Nat do 1 end", "fn helper() -> Nat do 2 end")
        .replace("exact d_direct()", "refl");
    fs::remove_file(root.join("original.law")).unwrap();
    write(root, "moved/changed.law", &format!("# moved\n\n{changed}"));
    let after = list(root);
    for name in ["a_local", "b_quantified", "c_let", "e_proof_only"] {
        assert_eq!(
            law(&before, name)["requirement_digest"],
            law(&after, name)["requirement_digest"],
            "{name}"
        );
    }
    for name in ["d_direct", "f_initializer", "g_statement_lemma"] {
        assert_ne!(
            law(&before, name)["requirement_digest"],
            law(&after, name)["requirement_digest"],
            "{name}"
        );
    }
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let rejected = preserve(root, false);
        all_verified(&rejected);
        assert_eq!(rejected["preservation"]["preserved"], false);
        let changed: Vec<_> = rejected["preservation"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| change["target"]["function"].as_str().unwrap())
            .collect();
        assert_eq!(changed, ["d_direct", "f_initializer", "g_statement_lemma"]);
    }
}

#[test]
fn list_rejects_logic_import_declaration_collisions_in_both_file_orders() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(root, "collision", "");
    write(root, "numbers.mpl", "pub fn value() -> Int = 1\n");
    let import = "logic\nfrom Numbers import value as shared\ntheorem uses_value() do shared() == 1 end\nproof uses_value do refl end\n";
    let declaration = "logic\ntheorem shared() do 1 == 1 end\nproof shared do refl end\n";
    for (first, second) in [(import, declaration), (declaration, import)] {
        write(root, "a.law", first);
        write(root, "b.law", second);
        let output = verify(root, &["--list"]);
        assert!(
            !output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(diagnostic["code"], "V0101");
        assert!(diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("conflicts with"));
        assert!(diagnostic["file"].as_str().unwrap().ends_with("b.law"));
    }
    // Repeated imports of the same checked declaration remain valid.
    write(root, "a.law", import);
    write(root, "b.law", "logic\nfrom Numbers import value as shared\ntheorem repeated() do shared() == 1 end\nproof repeated do refl end\n");
    assert_eq!(list(root)["laws"].as_array().unwrap().len(), 2);
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        all_verified(&report(verify(root, &[]), true));
    }
}

#[test]
fn inline_result_law_uses_original_byte_spans_and_survives_carrier_moves() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(root, "inline", "");
    let implementation = "# π before module\npub module Decisions do\n  pub fn accepted(x :: Int) -> Bool do\n    x >= 0\n  end\nend\n";
    let requirement = "from Decisions import accepted\n# δ before law\nlaw accepted(x :: Int) -> Bool do x >= 0 end\n";
    write(root, "holder.mpl", implementation);
    write(root, "rule.law", requirement);
    let before = list(root);
    baseline(root, &before);
    let entry = law(&before, "accepted");
    assert_eq!(entry["target"]["module"], "Decisions");
    assert_eq!(entry["declaration"]["path"], "holder.mpl");
    assert_eq!(
        entry["declaration"]["start"],
        implementation.find("pub fn").unwrap()
    );
    assert_eq!(
        entry["location"]["start"],
        requirement.find("law accepted").unwrap()
    );

    fs::rename(root.join("holder.mpl"), root.join("renamed.mpl")).unwrap();
    let moved = list(root);
    let moved = law(&moved, "accepted");
    assert_eq!(moved["target"], entry["target"]);
    assert_eq!(moved["requirement_digest"], entry["requirement_digest"]);
    assert_eq!(moved["declaration"]["path"], "renamed.mpl");

    let inventory = root.join(".baseline.json");
    let preserve_args = ["--preserve", inventory.to_str().unwrap()];
    let native_args = ["--preserve", inventory.to_str().unwrap(), "--verdict"];
    let native = report(verify_backend(root, "native", &native_args), true);
    all_verified(&native);
    assert_eq!(native["preservation"]["preserved"], true);
    assert_eq!(
        law(&native, "accepted")["assurance"],
        "native_second_checker"
    );

    let reference_enabled = std::env::var_os("MESH_VERIFY_Z3").is_some();
    if reference_enabled {
        let preserved = preserve(root, true);
        all_verified(&preserved);
        assert_eq!(preserved["preservation"]["preserved"], true);
    }

    // Literal signed remainder is now admitted. The exact old mutant is
    // false: for example x=1 gives false versus true; x=-2 gives true
    // versus false. Both backends must report a real machine counterexample.
    let falsified = implementation.replace("x >= 0", "x % 2 == 0");
    write(root, "renamed.mpl", &falsified);
    for (backend, args) in [
        ("native", native_args.as_slice()),
        ("reference", preserve_args.as_slice()),
    ] {
        if backend == "reference" && !reference_enabled {
            continue;
        }
        let output = verify_backend(root, backend, args);
        let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(diagnostic["code"], "V0001", "{backend}: {diagnostic}");
        let rejected = report(output, false);
        assert_eq!(rejected["preservation"]["preserved"], true);
        let witness = law(&rejected, "accepted");
        assert_eq!(witness["status"], "falsified", "{backend}: {witness}");
        assert_eq!(witness["target"], entry["target"]);
        assert_eq!(witness["requirement_digest"], entry["requirement_digest"]);
        assert_eq!(witness["location"], entry["location"]);
        assert_eq!(witness["declaration"]["path"], "renamed.mpl");
        assert_eq!(
            witness["declaration"]["start"],
            entry["declaration"]["start"]
        );
        assert!(witness.get("unsupported_at").is_none());
        assert_eq!(witness["inputs"].as_object().unwrap().len(), 1);
        let x = witness["inputs"]["x"].as_i64().unwrap();
        assert_eq!(witness["actual"], x % 2 == 0);
        assert_eq!(witness["expected"], x >= 0);
        assert_ne!(witness["actual"], witness["expected"]);
    }

    // Retain the byte-span refusal control with an actually unsupported
    // unguarded variable divisor, at the same inline expression location.
    let unsupported = implementation.replace("x >= 0", "x % x == 0");
    write(root, "renamed.mpl", &unsupported);
    let output = verify(root, &preserve_args);
    let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostic["code"], "V0003");
    let rejected = report(output, false);
    assert_eq!(rejected["preservation"]["preserved"], true);
    let law = law(&rejected, "accepted");
    assert_eq!(law["status"], "unverified");
    assert_eq!(law["target"], entry["target"]);
    assert_eq!(law["requirement_digest"], entry["requirement_digest"]);
    assert_eq!(law["location"], entry["location"]);
    assert_eq!(law["declaration"]["path"], "renamed.mpl");
    assert_eq!(law["declaration"]["start"], entry["declaration"]["start"]);
    assert!(law["reason"]
        .as_str()
        .unwrap()
        .contains("unsupported unguarded variable integer division or remainder"));
    let location = &law["unsupported_at"];
    let start = unsupported.find("x % x").unwrap();
    assert_eq!(location["path"], "renamed.mpl");
    assert_eq!(location["start"], start);
    assert_eq!(location["end"], start + "x % x".len());
    assert_eq!(location["line"], 4);
    assert_eq!(location["column"], 5);
}

#[test]
fn unsupported_logic_import_reports_its_own_source_location() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(root, "unsupported", "");
    write(
        root,
        "records.mpl",
        "pub struct Item do\n  text :: String\nend\n",
    );
    let source = "logic\n# π before the import\nfrom Records import Item\ntheorem identity(value :: Item) do value == value end\nproof identity do refl end\n";
    write(root, "props.law", source);
    let listed = list(root);
    baseline(root, &listed);
    let rejected = preserve(root, false);
    assert_eq!(rejected["preservation"]["preserved"], true);
    let theorem = law(&rejected, "identity");
    assert_eq!(theorem["status"], "unverified");
    assert!(theorem["reason"].as_str().unwrap().contains("String"));
    let location = &theorem["unsupported_at"];
    let start = source.find("from Records import Item").unwrap();
    assert_eq!(location["path"], "props.law");
    assert_eq!(location["start"], start);
    assert_eq!(location["end"], start + "from Records import Item".len());
    assert_eq!(location["line"], 3);
    assert_eq!(location["column"], 1);
}

#[test]
fn changing_a_global_list_name_preserves_a_builtin_constructor_requirement() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    manifest(root, "builtins", "");
    let input = r#"logic
fn List() -> Nat do 0 end
theorem same() do List.Perm.swap(1, 2, nil) == List.Perm.swap(1, 2, nil) end
proof same do refl end
"#;
    write(root, "policy.law", input);
    baseline(root, &list(root));
    write(root, "policy.law", &input.replace("do 0 end", "do 1 end"));
    if std::env::var_os("MESH_VERIFY_LEAN").is_some() {
        let report = preserve(root, true);
        all_verified(&report);
        assert_eq!(report["preservation"]["preserved"], true);
    } else {
        let original: Value =
            serde_json::from_slice(&fs::read(root.join(".baseline.json")).unwrap()).unwrap();
        assert_eq!(
            law(&original, "same")["requirement_digest"],
            law(&list(root), "same")["requirement_digest"]
        );
    }
}
