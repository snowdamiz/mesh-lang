"""One-build hosted focused gate for the reviewed ordinary LSP source."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

BASE = "c9a4dcb2ab0eb443ca42a06e6aa8ada8e27715ff"
BASE_TREE = "4208dc53bd6c4371e1e682601eb166ffe324f3ad"
BASE_PARENTS = ["153009f3816b39856fcd44ba25f0a1efb3693b41",
                "16ad9ef81a84e00f6dfd9d607e211bd2b1609088"]
RUST = "1.99.0"
RUST_COMMIT = "b940084d7eb6a299eb4bfeb8e34901bc051e7ac4"
CARGO_COMMIT = "5f94df4789f005f9a352888e8355ffc645b7ed0e"
LLVM = "21.1.8"
LLVM_COMMIT = "2078da43e25a4623cab2d0d60decddf709aaea28"
LLVM_SHA = "b3b7f2801d15d50736acea3c73982994d025b01c2f035b91ae3b49d1b575732b"
TRIPLE = "x86_64-unknown-linux-gnu"
PROFILE = {
    "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
    "CARGO_PROFILE_TEST_DEBUG": "line-tables-only",
    "CARGO_INCREMENTAL": "0",
    "CARGO_BUILD_JOBS": "2",
}
WORKFLOW = ".github/workflows/hosted-lsp-focused-c9a4.yml"
SCRIPT = "scripts/ci-lsp-focused-c9a4.py"
GIB = 1024**3
# Each entry is (Cargo target, label, complete libtest name), not a broad filter.
BUNDLE = "project::snapshot::bundle::tests::"
TESTS = (
    ("pkg", "registration-policy-1", BUNDLE + "worker_original_registration_is_terminal_and_metered_without_admitting_parser"),
    ("pkg", "registration-policy-2", BUNDLE + "worker_original_registration_preserves_ordinary_ambiguous_module_diagnostic"),
    ("pkg", "frontend-policy-1", BUNDLE + "worker_original_frontend_finishes_valid_frozen_source_with_no_diagnostics"),
    ("pkg", "frontend-policy-2", BUNDLE + "worker_original_frontend_preserves_ordinary_type_diagnostic_and_source"),
    ("meshc-unit", "manifest-metadata-1", "verify::frozen_law_source_tests::frozen_law_sources_match_cli_binding_inventory_and_need_no_disk_reread"),
    ("meshc-unit", "manifest-metadata-2", "verify_proof::model::tests::project_model_owner_uses_dependency_root_not_path_spelling"),
    ("meshc-unit", "editor-worker-1", "editor_worker::tests::original_registration_roundtrip_retains_parent_ledger_and_revalidates"),
    ("meshc-unit", "editor-worker-2", "editor_worker::tests::ordinary_overlay_edit_supersedes_registration"),
    ("meshc-unit", "editor-worker-3", "editor_worker::tests::ordinary_cancellation_discards_completed_registration"),
    ("meshc-unit", "editor-worker-4", "editor_worker::tests::original_frontend_roundtrip_restores_ordered_diagnostics_and_sources"),
    ("meshc-unit", "lowering-sink-1", "source_lowering::tests::ordinary_lowering_with_owned_diagnostics_preserves_modules"),
    ("meshc-unit", "lowering-sink-2", "source_lowering::tests::inferred_usage_preserves_first_use_types_and_private_shadowing"),
    ("meshc-unit", "lowering-sink-3", "source_lowering::tests::sc5_fixture_source_preparation_without_emission"),
    ("meshc-unit", "editor-diagnostics-1", "editor_diagnostics::tests::validate_checks_dependency_root_completeness_and_reports_routed_partial_coverage"),
    ("meshc-unit", "editor-diagnostics-2", "editor_diagnostics::tests::validate_projects_revalidated_read_set_without_admitting_deeper_phases"),
    ("lsp", "scheduler-cancellation", "deep::tests::actual_worker_cancels_running_coalesces_latest_rotates_and_joins"),
    ("lsp", "mapping-ledger", "deep::tests::validate_snapshot_charges_same_ledger_for_multi_diagnostic_mapping"),
    ("lsp", "mapping-phase", "deep::tests::validate_snapshot_admits_phase_scoped_root_closed_related_and_manifest_anchor_and_fails_closed_dep_primary"),
    ("stdio", "registration-stdio", "lsp_frontend_worker_completes_and_supersedes_ordinary_edits"),
    # Adds actual path-dependency routing and normal shutdown, not covered
    # by the registration test's root-only law edits and exit-only path.
    ("stdio", "routed-dependency-stdio", "lsp_path_dependency_overlay_lock_watch_and_did_save_preserve_truthful_partial_status"),
)

# Expected Cargo executable identities: (target name, kind, test profile, path).
ARTIFACTS = {
    "pkg": ("mesh_pkg", "lib", True, "compiler/mesh-pkg/src/lib.rs"),
    "lsp": ("mesh_lsp", "lib", True, "compiler/mesh-lsp/src/lib.rs"),
    "meshc-unit": ("meshc", "bin", True, "compiler/meshc/src/main.rs"),
    "stdio": ("e2e_lsp", "test", True, "compiler/meshc/tests/e2e_lsp.rs"),
    "cli": ("meshc", "bin", False, "compiler/meshc/src/main.rs"),
}

# Only the fixed, non-secret environment constructed below is passed to tools.
CONFIG = set(PROFILE) | set("""
    PATH HOME RUSTC RUSTUP_HOME CARGO_HOME CARGO_TARGET_DIR CARGO_NET_OFFLINE
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER LLVM_SYS_211_PREFIX
    TMPDIR XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME
    LANG LC_ALL CI TERM CARGO_TERM_COLOR
""".split())


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def record(name, data):
    (receipt / name).write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")


def run(label, argv, cwd, env, timeout=180):
    require(re.fullmatch(r"[a-z0-9-]+", label), "invalid receipt label")
    directory = receipt / label
    directory.mkdir()
    argv = [str(arg) for arg in argv]
    record(f"{label}/command.json", {
        "argv": argv, "cwd": str(cwd), "timeout_seconds": timeout,
        "environment": {k: env[k] for k in sorted(CONFIG) if k in env},
    })
    print(label, flush=True)
    start = time.monotonic()
    code = None
    outcome = "not-started"
    free_before = shutil.disk_usage(scratch).free
    try:
        require(free_before >= 2 * GIB, "disk floor")
        with (directory / "stdout.txt").open("wb") as out, (directory / "stderr.txt").open("wb") as err:
            with subprocess.Popen(argv, cwd=cwd, env=env, stdout=out, stderr=err,
                                  stdin=subprocess.DEVNULL, start_new_session=True) as process:
                try:
                    process.wait(timeout=timeout)
                    outcome = "exited"
                except subprocess.TimeoutExpired:
                    outcome = "timeout"
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                finally:
                    code = process.returncode
    finally:
        free_after = shutil.disk_usage(scratch).free
        record(f"{label}/result.json", {
            "exit": code, "outcome": outcome, "wall_seconds": time.monotonic() - start,
            "free_bytes_before": free_before, "free_bytes_after": free_after,
            "sha256": {p.name: sha(p) for p in directory.glob("*.txt")},
        })
    require(outcome == "exited" and code == 0 and free_after >= 2 * GIB,
            f"{label}: {outcome}, exit {code}, or disk floor; see raw receipt")
    return ((directory / "stdout.txt").read_text(), (directory / "stderr.txt").read_text())


def git(label, root, env, *args):
    return run(label, ["git", *args], root, env)[0].strip()


def commit_identity(label, root, env, ref):
    head = git(label + "-head", root, env, "rev-parse", ref)
    tree = git(label + "-tree", root, env, "rev-parse", ref + "^{tree}")
    raw = git(label + "-commit", root, env, "cat-file", "-p", ref)
    parents = re.findall(r"^parent ([a-f0-9]{40})$", raw.split("\n\n", 1)[0], re.M)
    return {"head": head, "tree": tree, "parents": parents}


def setup(env, carrier, source, tests):
    identity = commit_identity("carrier", carrier, env, "HEAD")
    base = commit_identity("carrier-base", carrier, env, "HEAD^")
    require(identity["head"] == os.environ["GITHUB_SHA"] and identity["parents"] == [BASE]
            and base == dict(head=BASE, tree=BASE_TREE, parents=BASE_PARENTS), "carrier lineage differs")
    require(git("carrier-status", carrier, env, "status", "--porcelain", "--untracked-files=all") == "",
            "carrier checkout dirty")
    require(git("carrier-delta", carrier, env, "diff", "--name-status", BASE, "HEAD").splitlines()
            == [f"A\t{WORKFLOW}", f"A\t{SCRIPT}"], "unexpected carrier delta")
    record("recipe.json", {"carrier": identity, "base": base, "source": source,
                           "script_sha256": sha(carrier / SCRIPT),
                           "workflow_sha256": sha(carrier / WORKFLOW),
                           "exact_tests": tests, "named_test_count": len(tests),
                           "profile": PROFILE, "run": os.environ["GITHUB_RUN_ID"],
                           "attempt": os.environ["GITHUB_RUN_ATTEMPT"],
                           "job": os.environ["GITHUB_JOB"], "runner": os.environ["RUNNER_ENVIRONMENT"]})
    machine, _ = run("machine", ["uname", "-m"], carrier, env)
    require(machine == "x86_64\n", "wrong host architecture")
    run("os-release", ["cat", "/etc/os-release"], carrier, env)
    require(shutil.disk_usage(scratch).free >= 25 * GIB, "less than 25 GiB free")

    rustup = shutil.which("rustup", path=env["PATH"])
    require(rustup, "runner rustup missing")
    run("rust-install", [rustup, "toolchain", "install", RUST, "--profile", "minimal",
                         "--no-self-update"], carrier, env, timeout=600)
    rust_bin = Path(env["RUSTUP_HOME"]) / "toolchains" / f"{RUST}-{TRIPLE}" / "bin"
    cargo = rust_bin / "cargo"
    env["RUSTC"] = str(rust_bin / "rustc")
    archive = scratch / f"LLVM-{LLVM}-Linux-X64.tar.xz"
    llvm_dir = scratch / "llvm"
    llvm_dir.mkdir()
    run("llvm-fetch", ["curl", "-fsSL", "--retry", "3", "--retry-all-errors",
                       f"https://github.com/llvm/llvm-project/releases/download/llvmorg-{LLVM}/{archive.name}",
                       "-o", archive], carrier, env, timeout=900)
    actual = sha(archive)
    record("llvm-archive.json", {"expected_sha256": LLVM_SHA, "actual_sha256": actual})
    require(actual == LLVM_SHA, "LLVM archive checksum differs")
    run("llvm-unpack", ["tar", "xf", archive, "--strip-components=1", "-C", llvm_dir],
        carrier, env, timeout=600)
    archive.unlink()
    llvm_bin = llvm_dir / "bin"
    env["LLVM_SYS_211_PREFIX"] = str(llvm_dir)
    env["PATH"] = os.pathsep.join((str(rust_bin), str(llvm_bin), env["PATH"]))
    rust_version, _ = run("rust-version", [env["RUSTC"], "-vV"], carrier, env)
    require(f"release: {RUST}\n" in rust_version and f"commit-hash: {RUST_COMMIT}\n" in rust_version
            and f"host: {TRIPLE}\n" in rust_version, "Rust identity differs")
    cargo_version, _ = run("cargo-version", [cargo, "-vV"], carrier, env)
    require(cargo_version.startswith(f"cargo {RUST} (5f94df478 ")
            and f"release: {RUST}\n" in cargo_version
            and f"commit-hash: {CARGO_COMMIT}\n" in cargo_version
            and f"host: {TRIPLE}\n" in cargo_version, "Cargo identity differs")
    llvm_version, _ = run("llvm-version", [llvm_bin / "llvm-config", "--version"], carrier, env)
    clang_version, _ = run("clang-version", [llvm_bin / "clang", "--version"], carrier, env)
    lld_version, _ = run("lld-version", [llvm_bin / "ld.lld", "--version"], carrier, env)
    require(llvm_version == LLVM + "\n" and LLVM_COMMIT in clang_version
            and LLVM_COMMIT in lld_version, "LLVM identity differs")
    cc = shutil.which("cc", path=env["PATH"])
    require(cc, "native cc missing")
    run("cc-version", [cc, "--version"], carrier, env)
    selected_ld, _ = run("cc-linker", [cc, "-print-prog-name=ld"], carrier, env)
    ld = shutil.which(selected_ld.strip(), path=env["PATH"])
    require(ld, "native cc linker missing")
    run("native-ld-version", [ld, "--version"], carrier, env)
    record("tool-hashes.json", {str(p): sha(p) for p in (
        rust_bin / "rustc", cargo, llvm_bin / "llvm-config", llvm_bin / "clang", llvm_bin / "ld.lld",
        Path(cc), Path(ld))})
    return cargo


def assert_one(label, output, selector):
    require(re.findall(r"^running (\d+) tests?$", output, re.M) == ["1"], f"{label}: not one test")
    require(re.findall(r"^test (.+) \.\.\. ok$", output, re.M) == [selector],
            f"{label}: wrong or missing successful named test")
    require(len(re.findall(r"^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; "
                           r"\d+ filtered out; finished in .+$", output, re.M)) == 1,
            f"{label}: incorrect harness totals")
    record(label + "-count.json", {"selector": selector, "passed": 1, "failed": 0, "ignored": 0})


def verify_source(stage, root, env, pin):
    ident = commit_identity("source-" + stage, root, env, "HEAD")
    status = git("source-" + stage + "-status", root, env, "status",
                 "--porcelain", "--untracked-files=all")
    result = dict(ident, status=status, lock_sha256=sha(root / "Cargo.lock"),
                  linker_sha256=sha(root / "scripts/ci-x86_64-linux-gnu-clang"))
    record("source-" + stage + "-identity.json", result)
    # The full commit and tree pin every file, including Cargo.lock. Record
    # actual parents and lock digest as evidence, not further repin inputs.
    require(ident["head"] == pin["head"] and ident["tree"] == pin["tree"]
            and status == "", "reviewed source identity differs")
    return result


def prepare(root, env, cargo):
    target = Path(env["CARGO_TARGET_DIR"])
    # One Cargo invocation, one target graph, no integration test other than
    # e2e_lsp, and no test execution during preparation.
    output, _ = run("focused-build", [
        cargo, "test", "--locked", "--offline",
        "-p", "mesh-pkg", "-p", "mesh-lsp", "-p", "meshc",
        "--lib", "--bin", "meshc", "--test", "e2e_lsp",
        "--no-run", "--message-format=json-render-diagnostics",
    ], root, env, timeout=4200)
    messages = [json.loads(line) for line in output.splitlines() if line.strip()]
    executables = {}
    for key, (name, kind, test, source) in ARTIFACTS.items():
        matches = [Path(a["executable"]) for a in messages
                   if a.get("reason") == "compiler-artifact" and a.get("executable")
                   and a["target"]["name"] == name and a["target"]["kind"] == [kind]
                   and a["profile"]["test"] == test
                   and Path(a["target"]["src_path"]) == root / source]
        require(len(matches) == 1, f"{key}: expected exactly one Cargo executable")
        path = matches[0]
        require(path.is_file() and (path == target / "debug/meshc" if key == "cli"
                                   else path.parent == target / "debug/deps"),
                f"{key}: unexpected executable location")
        executables[key] = path
    require(len(set(executables.values())) == len(ARTIFACTS), "duplicate executable")
    return executables


def executable_hashes(executables):
    return {key: {"path": str(path), "sha256": sha(path)}
            for key, path in executables.items()}


def export_stdio(root, label, existing):
    # The unmodified stdio helper writes ordinary JSON-RPC traces and server
    # stderr to this ignored folder. Retain only new trace/stderr pairs, not
    # arbitrary project trees, binaries or other checkout artifacts.
    folder = root / ".tmp" / "lsp"
    if not folder.exists():
        return 0
    new = sorted(set(folder.iterdir()) - existing)
    count = 0
    entries = []
    for directory in new:
        require(directory.is_dir() and not directory.is_symlink(), "unexpected stdio artifact directory")
        traces = sorted(directory.glob("*.trace.log"))
        for trace in traces:
            stderr = trace.with_name(trace.name.removesuffix(".trace.log") + ".stderr.log")
            require(trace.is_file() and not trace.is_symlink() and stderr.is_file()
                    and not stderr.is_symlink(), "missing ordinary stdio evidence pair")
            count += 1
            dest = receipt / label / f"session-{count}"
            dest.mkdir(parents=True, exist_ok=False)
            shutil.copyfile(trace, dest / "trace.txt")
            shutil.copyfile(stderr, dest / "stderr.txt")
            require(trace.stat().st_size > 0, "empty stdio trace")
            entries.append({"directory": directory.name, "session": trace.name,
                            "receipt": str(dest.relative_to(receipt))})
    record(label + "-stdio.json", entries)
    return count


def qualify(root, env, cargo, source, tests, completed):
    before = verify_source("initial", root, env, source)
    require(not (root / ".tmp").exists(), "unexpected pre-existing source scratch")
    run("source-locked-fetch", [cargo, "fetch", "--locked", "--target", TRIPLE],
        root, env, timeout=900)
    env["CARGO_NET_OFFLINE"] = "true"
    executables = prepare(root, env, cargo)
    pins = executable_hashes(executables)
    record("test-artifacts.json", {"source": before, "profile": PROFILE, "executables": pins})
    version, err = run("cli-source-version", ["sh", "scripts/verify-meshc-source-version.sh",
                                              executables["cli"]], root, env)
    require(version.endswith(f" (git {source['head']})\n") and not err, "wrong CLI source version")
    # The LSP helper uses CARGO_BIN_EXE_meshc directly. These selected tests
    # do not compile/link Mesh programs or invoke the nested runtime builder.
    # Drop the installed toolchain directories from subprocess PATH.
    test_env = env | {"PATH": "/usr/bin:/bin"}
    for key, label, selector in tests:
        stdio = root / ".tmp" / "lsp"
        existing = set(stdio.iterdir()) if key == "stdio" and stdio.exists() else set()
        try:
            stdout, _ = run(label, [executables[key], selector, "--exact",
                                    "--test-threads=1", "--show-output"], root, test_env, timeout=300)
        finally:
            sessions = export_stdio(root, label, existing) if key == "stdio" else 0
        assert_one(label, stdout, selector)
        require(key != "stdio" or sessions > 0, f"{label}: missing stdio trace")
        used = {name: path for name, path in executables.items()
                if name == key or (key == "stdio" and name == "cli")}
        after = executable_hashes(used)
        require(after == {name: pins[name] for name in used}, f"{label}: used artifacts changed")
        record(label + "-artifacts-after.json", after)
        completed.append({"label": label, "selector": selector, "target": key,
                          "passed": 1, "stdio_sessions": sessions})
        record("completed-tests.json", completed)
    final_pins = executable_hashes(executables)
    record("final-test-artifacts.json", final_pins)
    require(final_pins == pins, "built artifacts changed")
    final, err = run("cli-final-source-version", ["sh", "scripts/verify-meshc-source-version.sh",
                                                    executables["cli"]], root, env)
    require(final == version and not err, "CLI source version changed")
    require(verify_source("final", root, env, source) == before, "source changed")
    return before


if __name__ == "__main__":
    require(len(sys.argv) == 1 and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-lsp-focused-c9a4"
            and os.environ.get("GITHUB_JOB") == "focused"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64",
            "fixed hosted branch job only")
    workspace = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
    receipt = Path(os.environ["RUNNER_TEMP"]) / "lsp-focused-receipt"
    scratch = Path(os.environ["RUNNER_TEMP"]) / "lsp-focused-owned"
    receipt.mkdir()
    scratch.mkdir()
    completed = []
    try:
        source = {"head": os.environ["LSP_SOURCE_REF"], "tree": os.environ["LSP_SOURCE_TREE"]}
        require(all(re.fullmatch("[a-f0-9]{40}", v) for v in source.values()),
                "source pin must contain full commit and tree")
        frontend = os.environ.get("LSP_FRONTEND_E2E", "")
        tests = TESTS
        if frontend:
            require(re.fullmatch(r"lsp_[a-z0-9_]+", frontend)
                    and frontend not in {selector for _, _, selector in tests},
                    "expected one new exact ordinary frontend LSP selector")
            tests += (("stdio", "frontend-stdio", frontend),)
        common = dict(PROFILE, PATH=os.environ["PATH"], LANG="C.UTF-8", LC_ALL="C.UTF-8",
                      CI="true", TERM="dumb", CARGO_TERM_COLOR="never")
        for key, name in (("HOME", "home"), ("CARGO_HOME", "cargo"), ("RUSTUP_HOME", "rustup"),
                          ("TMPDIR", "tmp"), ("XDG_CACHE_HOME", "cache"),
                          ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data")):
            path = scratch / name
            path.mkdir()
            common[key] = str(path)
        cargo = setup(common, workspace / "carrier", source, tests)
        root = workspace / "source"
        env = common | {"CARGO_TARGET_DIR": str(scratch / "target"),
                        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER":
                            str(root / "scripts/ci-x86_64-linux-gnu-clang")}
        ident = qualify(root, env, cargo, source, tests, completed)
        require(len(completed) == len(tests), "incorrect focused total")
    except BaseException as exc:
        record("HOLD.json", {"error": f"{type(exc).__name__}: {exc}", "completed": completed})
        raise
    finally:
        try:
            shutil.rmtree(scratch)
            require(not scratch.exists(), "owned scratch cleanup failed")
        finally:
            record("cleanup.json", {"path": str(scratch), "absent": not scratch.exists(),
                                    "free_bytes_after": shutil.disk_usage(scratch.parent).free,
                                    "checkouts": "ephemeral GitHub-hosted workspace"})
    record("PASS.json", {"base": BASE, "source": ident, "named_tests": len(completed),
                         "completed": completed, "final_main_ci_required_separately": True})
