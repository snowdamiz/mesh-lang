#[path = "skill_validation.rs"]
mod skill_validation;

use std::collections::{hash_map::DefaultHasher, HashSet};
use std::fmt::Write;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let guide = "../../tools/skill/mesh";
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let package_version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let version = match git_revision(&manifest_dir.join("../..")) {
        Some(revision) => format!("{package_version} (git {revision})"),
        None => package_version,
    };
    println!("cargo:rustc-env=MESHC_LONG_VERSION={version}");
    println!(
        "cargo:rustc-env=MESHC_EDITOR_BUILD={}",
        editor_build_stamp(&manifest_dir)
    );

    let root = manifest_dir.join(guide);
    println!("cargo:rerun-if-changed={guide}");

    for entry in fs::read_dir(&root).expect("read the Mesh skill root") {
        let entry = entry.expect("read skill root entry");
        let name = entry.file_name();
        let file_type = entry.file_type().unwrap();
        match name.to_str() {
            Some("SKILL.md") => assert!(file_type.is_file(), "SKILL.md must be a file"),
            Some("references") => assert!(file_type.is_dir(), "references must be a directory"),
            _ => panic!(
                "unexpected entry in Mesh skill root: {}",
                name.to_string_lossy()
            ),
        }
    }

    let index = fs::read_to_string(root.join("SKILL.md")).expect("read the Mesh skill index");
    let index_body = skill_validation::parse_frontmatter(&index);
    let mut files = vec!["SKILL.md".to_owned()];
    let mut bodies = Vec::new();
    for entry in fs::read_dir(root.join("references")).expect("read the Mesh guide topics") {
        let entry = entry.expect("read guide directory entry");
        assert!(entry.file_type().unwrap().is_file());
        let name = entry.file_name().into_string().expect("UTF-8 topic name");
        let slug = name.strip_suffix(".md").expect("Markdown topic");
        assert!(!slug.is_empty() && slug.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'));
        let path = format!("references/{name}");
        let body = fs::read_to_string(entry.path()).expect("read the Mesh guide topic");
        assert!(body.starts_with("# "), "expected a topic heading in {path}");
        files.push(path.clone());
        bodies.push((path, body));
    }
    let indexed_targets = skill_validation::validate_markdown_links("SKILL.md", index_body, &files);
    for (path, body) in &bodies {
        assert!(
            indexed_targets.contains(path.as_str()),
            "unlisted topic {path}"
        );
        skill_validation::validate_markdown_links(path, body, &files);
    }
    files.sort_unstable();

    let mut source = String::from("const FILES: &[(&str, &str)] = &[\n");
    for file in files {
        println!("cargo:rerun-if-changed={guide}/{file}");
        let path = format!("/{guide}/{file}");
        writeln!(
            source,
            "    ({file:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path:?}))),"
        )
        .unwrap();
    }
    source.push_str("];\n");
    let output = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(output.join("guide_files.rs"), source).expect("write the embedded Mesh guide");
}

// A local rebuild need not change the Git revision or package version. In
// normal builds stamp the build script run; respect the repository's explicit
// SOURCE_DATE_EPOCH reproducibility gate by stamping source content instead.
// The editor also pins the actual executable file for the session lifetime.
fn editor_build_stamp(manifest_dir: &Path) -> String {
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let mut inputs = vec![
        manifest_dir.join("../../Cargo.toml"),
        manifest_dir.join("../../Cargo.lock"),
        manifest_dir.join("../../third_party"),
        manifest_dir.join("../../tools/skill/mesh"),
        manifest_dir.join("skill_validation.rs"),
    ];
    for entry in fs::read_dir(manifest_dir.join("..")).expect("read compiler crates") {
        let path = entry.expect("compiler crate").path();
        if path.join("Cargo.toml").is_file() {
            inputs.extend(["Cargo.toml", "src", "build.rs"].map(|name| path.join(name)));
        }
    }
    inputs.retain(|path| path.exists());
    inputs.sort();
    for path in &inputs {
        watch(path);
    }
    if let Some(epoch) = std::env::var_os("SOURCE_DATE_EPOCH") {
        // This is a reproducible build marker, not an authentication hash.
        // Do not include absolute checkout or remap paths in the marker.
        let mut hash = DefaultHasher::new();
        epoch.hash(&mut hash);
        for path in &inputs {
            hash_build_input(path, &mut hash);
        }
        format!("reproducible-{:016x}", hash.finish())
    } else {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("build clock");
        format!("{}-{}", stamp.as_nanos(), std::process::id())
    }
}

fn hash_build_input(path: &Path, hash: &mut DefaultHasher) {
    path.file_name().hash(hash);
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .expect("read build input directory")
            .map(|entry| entry.expect("build input directory entry").path())
            .collect();
        entries.sort();
        entries.len().hash(hash);
        for entry in entries {
            hash_build_input(&entry, hash);
        }
    } else {
        fs::read(path).expect("read build input").hash(hash);
    }
}

fn git_revision(workspace: &Path) -> Option<String> {
    let git_marker = workspace.join(".git");
    // A source archive may be unpacked inside a different Git repository.
    if git_marker.is_file() {
        watch(&git_marker);
    } else if !git_marker.is_dir() {
        return None;
    }

    let layout = git_output(
        workspace,
        &[
            "rev-parse",
            "--show-prefix",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    )?;
    let mut paths = layout.lines();
    if paths.next()? != "" {
        return None;
    }
    let git_dir = Path::new(paths.next()?);
    let common_dir = Path::new(paths.next()?);
    // Older Git echoes unrecognized rev-parse flags and can return relative paths.
    if paths.next().is_some() || !git_dir.is_absolute() || !common_dir.is_absolute() {
        return None;
    }
    let head = git_dir.join("HEAD");
    if !head.is_file() {
        return None;
    }
    watch(&head);
    if git_dir != common_dir {
        watch(&git_dir.join("commondir"));
    }

    let shared_tables = common_dir.join("reftable/tables.list");
    if shared_tables.is_file() {
        watch(&shared_tables);
        if git_dir != common_dir {
            watch(&git_dir.join("reftable/tables.list"));
        }
    } else {
        watch_symbolic_refs(workspace, common_dir)?;
    }

    git_output(workspace, &["rev-parse", "--verify", "HEAD^{commit}"]).filter(|revision| {
        matches!(revision.len(), 40 | 64) && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn watch_symbolic_refs(workspace: &Path, common_dir: &Path) -> Option<()> {
    let packed_refs = common_dir.join("packed-refs");
    let shared_refs = common_dir.join("refs");
    let mut seen = HashSet::new();
    let mut reference = "HEAD".to_owned();
    loop {
        let (status, target) = git_result(
            workspace,
            &["symbolic-ref", "--quiet", "--no-recurse", &reference],
        )?;
        match status.code() {
            Some(0) => {}
            Some(1) => return Some(()),
            _ => return None,
        }
        if !target.starts_with("refs/") || !seen.insert(target.clone()) {
            return None;
        }
        // Git resolves shared and worktree-private refs against different directories.
        let path = git_output(
            workspace,
            &["rev-parse", "--path-format=absolute", "--git-path", &target],
        )?;
        if path.contains('\n') || !Path::new(&path).is_absolute() {
            return None;
        }
        let path = Path::new(&path);
        if !path.exists() && path.starts_with(&shared_refs) && packed_refs.is_file() {
            watch(&packed_refs);
            // A packed branch can gain a loose ref without changing packed-refs.
            // Pack-refs can prune the immediate parent of a slash-named branch.
            let loose = path
                .ancestors()
                .skip(1)
                .take_while(|parent| *parent != shared_refs)
                .find(|parent| parent.is_dir());
            watch(loose.unwrap_or(path));
        } else {
            watch(path);
        }
        reference = target;
    }
}

fn watch(path: &Path) {
    println!("cargo:rerun-if-changed={}", path.display());
}

fn git_output(workspace: &Path, args: &[&str]) -> Option<String> {
    let (status, stdout) = git_result(workspace, args)?;
    status.success().then_some(stdout)
}

fn git_result(workspace: &Path, args: &[&str]) -> Option<(ExitStatus, String)> {
    let output = Command::new("git")
        .current_dir(workspace)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .args(args)
        .output()
        .ok()?;
    let stdout = String::from_utf8(output.stdout).ok()?;
    Some((
        output.status,
        stdout.trim_end_matches(['\r', '\n']).to_owned(),
    ))
}
