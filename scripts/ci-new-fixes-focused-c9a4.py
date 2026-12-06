"""Fixed hosted focused gate for the two reviewed c9a4 refreshed sources."""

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
LOCK = "45cf09c29cf6714ee6065402f4d62f50aad42290c112fa1e55a4e1e5cb782fda"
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
COL_TESTS = (
    "mir::lower::tests::ordinary_range_receiver_uses_source_impl_identity",
    "mir::lower::tests::ordinary_int_receiver_preserves_source_and_representation_dispatch",
)
ACTOR_TESTS = (
    "finite_receive_preserves_queued_messages_and_actual_deadlines",
    "unelapsed_finite_receives_end_normally_at_idle_shutdown",
    "finite_receive_waits_for_a_productive_sleeping_sender",
)
SOURCES = {
    "collection": {
        "head": "fbf636ece7ed0f4eca5dd6d73cbef5db6c7b1fe5",
        "tree": "64846b0698ebb60357c72cd043bb791ae6c4ed3a",
        "parents": ["dfdaca791f7cccc92ed90d00c4d8648ed0a7126d", BASE],
        "files": {
            "compiler/mesh-codegen/src/mir/lower.rs":
                "fdbe8dfcd8e7926a9e842c328282bf6f2ef82bbbff71229afb09dae0820dab1f",
        },
    },
    "actor": {
        "head": "a7acfe52e75cca01d20af2fc13e563664169479b",
        "tree": "b9b6a6bcefa41c4693869382a482b23edff1f311",
        "parents": ["b963cb03228f417d97549b627097e27eab1827e4", BASE],
        "files": {
            "compiler/mesh-rt/src/actor/mod.rs":
                "90b0b311242f8703d0e544186a5e07ce584a3bed8050b8e4ba37d5e40c5a5b3d",
            "compiler/meshc/tests/e2e_language_fixes.rs":
                "16f6440f7c369fb2d4458949bc1f33c4ccb6a0bc7e88437763b0447fba42ce57",
            "compiler/meshc/tests/support/test_artifacts.rs":
                "d3925e96dd0e31f75cfc4f1a98851ea5a310a23262683fc23bfdbbd2ab040d2d",
        },
    },
}
WORKFLOW = ".github/workflows/hosted-new-fixes-focused-c9a4.yml"
SCRIPT = "scripts/ci-new-fixes-focused-c9a4.py"
ARCHIVES = ("libmesh_rt.a", "libmesh_test_rt.a")
GIB = 1024**3

# Only the fixed, non-secret environment constructed below is passed to tools.
CONFIG = set(PROFILE) | set("""
    PATH HOME RUSTC RUSTUP_HOME CARGO_HOME CARGO_TARGET_DIR CARGO_NET_OFFLINE
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER LLVM_SYS_211_PREFIX
    TMPDIR XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME
    MESH_RT_LIB_PATH MESH_TEST_RT_LIB_PATH FOCUSED_CARGO FOCUSED_NESTED_LOG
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


def verify_source(lane, stage, root, env):
    label = lane + "-" + stage
    expected = SOURCES[lane]
    ident = commit_identity(label, root, env, "HEAD")
    base = commit_identity(label + "-base", root, env, "HEAD^2")
    files = {name: sha(root / name) for name in expected["files"]}
    status = git(label + "-status", root, env, "status", "--porcelain", "--untracked-files=all")
    result = dict(ident, base=base, files=files, status=status,
                  lock_sha256=sha(root / "Cargo.lock"))
    record(label + "-identity.json", result)
    require(result == dict(expected, base=dict(head=BASE, tree=BASE_TREE, parents=BASE_PARENTS),
                           status="", lock_sha256=LOCK), "reviewed source identity differs")
    return result


def setup(env, carrier):
    identity = commit_identity("carrier", carrier, env, "HEAD")
    base = commit_identity("carrier-base", carrier, env, "HEAD^")
    require(identity["head"] == os.environ["GITHUB_SHA"] and identity["parents"] == [BASE]
            and base == dict(head=BASE, tree=BASE_TREE, parents=BASE_PARENTS), "carrier lineage differs")
    require(git("carrier-status", carrier, env, "status", "--porcelain", "--untracked-files=all") == "",
            "carrier checkout dirty")
    require(git("carrier-delta", carrier, env, "diff", "--name-status", BASE, "HEAD").splitlines()
            == [f"A\t{WORKFLOW}", f"A\t{SCRIPT}"], "unexpected carrier delta")
    record("recipe.json", {"carrier": identity, "base": base, "sources": SOURCES,
                           "script_sha256": sha(carrier / SCRIPT),
                           "workflow_sha256": sha(carrier / WORKFLOW),
                           "collection_selectors": COL_TESTS, "actor_selectors": ACTOR_TESTS,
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


def collection(root, env, cargo):
    for index, selector in enumerate(COL_TESTS, 1):
        label = f"collection-test-{index}"
        stdout, _ = run(label, [cargo, "test", "--locked", "--offline", "-p", "mesh-codegen",
                                "--lib", selector, "--", "--exact", "--test-threads=1"],
                        root, env, timeout=2400)
        assert_one(label, stdout, selector)
    return {"passed_named_tests": list(COL_TESTS), "compiled_mesh_program_runs": 0}


def actor(root, env, cargo):
    target = Path(env["CARGO_TARGET_DIR"])
    cli = target / "debug/meshc"
    output, _ = run("actor-test-build", [
        cargo, "test", "--locked", "--offline", "-p", "meshc", "--test", "e2e_language_fixes",
        "--no-run", "--message-format=json-render-diagnostics"], root, env, timeout=3600)
    artifacts = [json.loads(line) for line in output.splitlines() if line.strip()]
    harnesses = [Path(a["executable"]) for a in artifacts if a.get("reason") == "compiler-artifact"
                 and a["target"]["name"] == "e2e_language_fixes" and a["target"]["kind"] == ["test"]
                 and a["profile"]["test"] and a.get("executable")
                 and Path(a["target"]["src_path"]) == root / "compiler/meshc/tests/e2e_language_fixes.rs"]
    cli_paths = [Path(a["executable"]) for a in artifacts if a.get("reason") == "compiler-artifact"
                 and a["target"]["name"] == "meshc" and a["target"]["kind"] == ["bin"]
                 and not a["profile"]["test"] and a.get("executable")]
    require(len(harnesses) == 1 and cli_paths == [cli]
            and harnesses[0].parent == target / "debug/deps", "unexpected integration executable identity")
    harness = harnesses[0]
    hashes = {str(p): sha(p) for p in (cli, harness)}
    record("actor-test-artifacts.json", {"head": SOURCES["actor"]["head"], "profile": "test",
                                        "sha256": hashes})
    # The integration target builds the CLI and its dependencies, but the archives
    # it links into compiled programs must come from the standalone dev graph.
    run("actor-standalone-build", [cargo, "build", "--locked", "--offline", "-p", "mesh-rt",
                                   "-p", "mesh-test-rt"], root, env, timeout=1800)
    require({str(p): sha(p) for p in (cli, harness)} == hashes, "standalone build changed test artifacts")
    pins = scratch / "actor-runtime-pins"
    pins.mkdir()
    archives = {name: sha(target / "debug" / name) for name in ARCHIVES}
    for name in ARCHIVES:
        shutil.copy2(target / "debug" / name, pins / name)
        (pins / name).chmod(0o444)
    env["MESH_RT_LIB_PATH"] = str(pins / ARCHIVES[0])
    env["MESH_TEST_RT_LIB_PATH"] = str(pins / ARCHIVES[1])
    record("actor-runtime-pins.json", {"head": SOURCES["actor"]["head"], "profile": "dev (standalone)",
                                      "cargo_profile": PROFILE, "sha256": archives,
                                      "paths": {name: str(pins / name) for name in ARCHIVES},
                                      "origin": str(target / "debug")})
    version, err = run("actor-source-version", ["sh", "scripts/verify-meshc-source-version.sh", cli],
                       root, env)
    require(version == f"meshc 0.1.13 (git {SOURCES['actor']['head']})\n" and not err, "wrong CLI source version")

    # The unmodified exact test helper performs a nested runtime build. It calls
    # cargo on PATH without flags; admit only that fixed argv and enforce flags.
    shim = scratch / "actor-shim"
    shim.mkdir()
    (shim / "cargo").write_text(r"""#!/bin/sh
set -eu
[ "$#" -eq 5 ] && [ "$*" = 'build -p mesh-rt -p mesh-test-rt' ] || exit 65
mkdir "$FOCUSED_NESTED_LOG"
printf '%s\n' "$FOCUSED_CARGO" build --locked --offline -p mesh-rt -p mesh-test-rt > "$FOCUSED_NESTED_LOG/argv.txt"
code=0
"$FOCUSED_CARGO" build --locked --offline -p mesh-rt -p mesh-test-rt > "$FOCUSED_NESTED_LOG/stdout.txt" 2> "$FOCUSED_NESTED_LOG/stderr.txt" || code=$?
printf '%s\n' "$code" > "$FOCUSED_NESTED_LOG/exit.txt"
cat "$FOCUSED_NESTED_LOG/stdout.txt"
cat "$FOCUSED_NESTED_LOG/stderr.txt" >&2
exit "$code"
""")
    (shim / "cargo").chmod(0o555)
    record("actor-nested-policy.json", {"sha256": sha(shim / "cargo"),
                                       "argv": [str(cargo), "build", "--locked", "--offline",
                                                "-p", "mesh-rt", "-p", "mesh-test-rt"]})
    test_env = env | {"PATH": str(shim) + os.pathsep + env["PATH"], "FOCUSED_CARGO": str(cargo)}
    for index, selector in enumerate(ACTOR_TESTS, 1):
        label = f"actor-test-{index}"
        nested = receipt / (label + "-nested")
        test_env["FOCUSED_NESTED_LOG"] = str(nested)
        stdout, _ = run(label, [harness, selector, "--exact", "--test-threads=1", "--show-output"],
                        root, test_env, timeout=900)
        assert_one(label, stdout, selector)
        require((nested / "exit.txt").read_text() == "0\n", "nested standalone build not successful")
        after = {str(p): sha(p) for p in (cli, harness)}
        runtime_after = {name: sha(target / "debug" / name) for name in ARCHIVES}
        pinned_after = {name: sha(pins / name) for name in ARCHIVES}
        record(label + "-artifacts-after.json", {"sha256": after, "runtime": runtime_after,
                                                  "pins": pinned_after})
        require(after == hashes and runtime_after == pinned_after == archives, "artifact pins changed")
    final, err = run("actor-final-source-version", ["sh", "scripts/verify-meshc-source-version.sh", cli],
                     root, env)
    require(final == version and not err, "CLI source version changed")
    return {"passed_named_tests": list(ACTOR_TESTS), "compiled_mesh_program_runs": 6,
            "optimization_levels_per_test": [0, 2],
            "compiled_output_oracle": "unmodified assert_actor_program_output: success, exact stdout, empty stderr",
            "note": "raw harness and nested Cargo logs retained; successful child output is captured by the helper"}


def qualify(lane, workspace, common, cargo):
    root = workspace / lane
    target = scratch / (lane + "-target")
    env = common | {"CARGO_TARGET_DIR": str(target),
                    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER":
                        str(root / "scripts/ci-x86_64-linux-gnu-clang")}
    before = verify_source(lane, "initial", root, env)
    record(lane + "-linker.json", {"path": env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"],
                                   "sha256": sha(Path(env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"]))})
    try:
        run(lane + "-locked-fetch", [cargo, "fetch", "--locked", "--target", TRIPLE],
            root, env, timeout=900)
        env["CARGO_NET_OFFLINE"] = "true"
        result = (collection if lane == "collection" else actor)(root, env, cargo)
        require(verify_source(lane, "final", root, env) == before, "source changed")
    finally:
        if target.exists():
            shutil.rmtree(target)
        require(not target.exists(), "target cleanup failed")
    record(lane + "-PASS.json", dict(result, source=before))
    return result


if __name__ == "__main__":
    require(len(sys.argv) == 1 and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-new-fixes-focused-c9a4"
            and os.environ.get("GITHUB_JOB") == "focused"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64",
            "fixed hosted branch job only")
    workspace = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
    receipt = Path(os.environ["RUNNER_TEMP"]) / "new-fixes-focused-receipt"
    scratch = Path(os.environ["RUNNER_TEMP"]) / "new-fixes-focused-owned"
    receipt.mkdir()
    scratch.mkdir()
    results = {}
    try:
        common = dict(PROFILE, PATH=os.environ["PATH"], LANG="C.UTF-8", LC_ALL="C.UTF-8",
                      CI="true", TERM="dumb", CARGO_TERM_COLOR="never")
        for key, name in (("HOME", "home"), ("CARGO_HOME", "cargo"), ("RUSTUP_HOME", "rustup"),
                          ("TMPDIR", "tmp"), ("XDG_CACHE_HOME", "cache"),
                          ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data")):
            path = scratch / name
            path.mkdir()
            common[key] = str(path)
        cargo = setup(common, workspace / "carrier")
        for lane in ("collection", "actor"):
            try:
                results[lane] = qualify(lane, workspace, common, cargo)
            except Exception as exc:
                record(lane + "-HOLD.json", {"error": f"{type(exc).__name__}: {exc}"})
        require(set(results) == set(SOURCES), "one or more focused lanes held")
    except BaseException as exc:
        record("HOLD.json", {"error": f"{type(exc).__name__}: {exc}", "completed_lanes": list(results)})
        raise
    finally:
        try:
            shutil.rmtree(scratch)
            require(not scratch.exists(), "owned scratch cleanup failed")
        finally:
            record("cleanup.json", {"path": str(scratch), "absent": not scratch.exists(),
                                    "free_bytes_after": shutil.disk_usage(scratch.parent).free,
                                    "checkouts": "ephemeral GitHub-hosted workspace"})
    record("PASS.json", {"base": BASE, "lanes": results, "named_tests": 5,
                         "compiled_mesh_program_runs": 6, "final_main_ci_required_separately": True})
