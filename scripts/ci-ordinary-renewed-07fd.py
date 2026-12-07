"""Fixed branch-only hosted ordinary checks, with an independent scalar math lane."""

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

BASE = "07fd34d9991d7960f8adaed7ceb7c062b71ac4f6"
BASE_TREE = "3c494faeb0de12aeb36223e33ec29c8523702235"
LOCK = "9d22ff3ba000fa951e0747307c37762b7a22b1dec7cee1ce8d06edeb52765df3"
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
SOURCES = {
    "ordinary": {
        "head": "4726c064abd61710d52d7616c817bfe9e6e89490",
        "tree": "9f7617940f2c1a11e1fa0864d49681b50d7defba",
        "parents": ["44df74fddcf383a23dcca8a06b20b3b3484a214b"],
    },
    "scalar": {
        "head": "ab1711dcb026492c559baa27b5c3cb70008ebaf2",
        "tree": "c33526779eb30d19be0a7d317ead15a32c742089",
        "parents": ["8334d386f544437eea6732a9a476d1fad76c513d", BASE],
    },
}
ORDINARY = (
    ("mesh-typeck", "--test", "inference",
     "non_uppercase_identifiers_bind_in_nested_let_and_for_patterns"),
    ("mesh-codegen", "--lib", None,
     "codegen::tests::test_timer_send_after_preserves_static_message_types"),
    ("meshc", "--test", "e2e_family6_atom_inspect", "family6_atom_inspect_method_ordinary"),
    ("meshc", "--test", "e2e_bounded_scalar_arithmetic", "small_integer_arithmetic_matches_host_results"),
)
SCALAR = tuple("scalar_circuit::tests::" + name for name in (
    "negative_three_word_translation_matches_wrapping_arithmetic",
    "integer_operators_match_independent_model_evaluation",
    "mixed_select_negation_and_constant_arithmetic",
))
WORKFLOW = ".github/workflows/hosted-ordinary-renewed-07fd.yml"
SCRIPT = "scripts/ci-ordinary-renewed-07fd.py"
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


def verify_source(stage, root, env, lane):
    identity = commit_identity(stage, root, env, "HEAD")
    lock = sha(root / "Cargo.lock")
    status = git(stage + "-status", root, env, "status", "--porcelain", "--untracked-files=all")
    record(stage + "-identity.json", dict(identity, lock_sha256=lock, status=status))
    require(identity == SOURCES[lane] and lock == LOCK and status == "", "source identity differs")
    return identity


def setup(env, carrier, lane):
    identity = commit_identity("carrier", carrier, env, "HEAD")
    base = commit_identity("carrier-base", carrier, env, "HEAD^")
    require(identity["head"] == os.environ["GITHUB_SHA"] and identity["parents"] == [BASE]
            and base["head"] == BASE and base["tree"] == BASE_TREE, "carrier lineage differs")
    require(git("carrier-status", carrier, env, "status", "--porcelain", "--untracked-files=all") == "",
            "carrier checkout dirty")
    require(git("carrier-delta", carrier, env, "diff", "--name-status", BASE, "HEAD").splitlines()
            == [f"A\t{WORKFLOW}", f"A\t{SCRIPT}"], "unexpected carrier delta")
    record("recipe.json", {"carrier": identity, "base": base, "source": SOURCES[lane], "lane": lane,
                           "script_sha256": sha(carrier / SCRIPT),
                           "workflow_sha256": sha(carrier / WORKFLOW),
                           "selectors": ORDINARY if lane == "ordinary" else SCALAR,
                           "profile": PROFILE})
    machine, _ = run("machine", ["uname", "-m"], carrier, env)
    require(machine == "x86_64\n", "wrong host architecture")
    run("os-release", ["cat", "/etc/os-release"], carrier, env)
    require(shutil.disk_usage(scratch).free >= (25 if lane == "ordinary" else 5) * GIB,
            "insufficient initial free disk")
    rustup = shutil.which("rustup", path=env["PATH"])
    require(rustup, "runner rustup missing")
    run("rust-install", [rustup, "toolchain", "install", RUST, "--profile", "minimal",
                         "--no-self-update"], carrier, env, timeout=600)
    rust_bin = Path(env["RUSTUP_HOME"]) / "toolchains" / f"{RUST}-{TRIPLE}" / "bin"
    cargo = rust_bin / "cargo"
    env["RUSTC"] = str(rust_bin / "rustc")
    env["PATH"] = os.pathsep.join((str(rust_bin), env["PATH"]))
    rust_version, _ = run("rust-version", [env["RUSTC"], "-vV"], carrier, env)
    require(f"release: {RUST}\n" in rust_version and f"commit-hash: {RUST_COMMIT}\n" in rust_version
            and f"host: {TRIPLE}\n" in rust_version, "Rust identity differs")
    cargo_version, _ = run("cargo-version", [cargo, "-vV"], carrier, env)
    require(cargo_version.startswith(f"cargo {RUST} (5f94df478 ")
            and f"release: {RUST}\n" in cargo_version
            and f"commit-hash: {CARGO_COMMIT}\n" in cargo_version
            and f"host: {TRIPLE}\n" in cargo_version, "Cargo identity differs")
    record("rust-tool-hashes.json", {str(p): sha(p) for p in (rust_bin / "rustc", cargo)})
    if lane == "scalar":
        return cargo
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
    env["PATH"] = os.pathsep.join((str(llvm_bin), env["PATH"]))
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
        llvm_bin / "llvm-config", llvm_bin / "clang", llvm_bin / "ld.lld",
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


def named_cargo(label, cargo, root, env, package, kind, target, selector):
    argv = [cargo, "test", "--locked", "--offline", "-p", package, kind]
    if target:
        argv.append(target)
    stdout, _ = run(label, [*argv, selector, "--", "--exact", "--test-threads=1"],
                    root, env, timeout=2400)
    assert_one(label, stdout, selector)


def atom_e2e(root, env, cargo):
    target = Path(env["CARGO_TARGET_DIR"])
    cli = target / "debug/meshc"
    integration = ORDINARY[2:]
    targets = [case[2] for case in integration]
    test_args = [arg for test_target in targets for arg in ("--test", test_target)]
    output, _ = run("atom-test-build", [
        cargo, "test", "--locked", "--offline", "-p", "meshc", *test_args,
        "--no-run", "--message-format=json-render-diagnostics"], root, env, timeout=3600)
    artifacts = [json.loads(line) for line in output.splitlines() if line.strip()]
    harnesses = {}
    for test_target in targets:
        matches = [Path(a["executable"]) for a in artifacts if a.get("reason") == "compiler-artifact"
                   and a["target"]["name"] == test_target and a["target"]["kind"] == ["test"]
                   and a["profile"]["test"] and a.get("executable")
                   and Path(a["target"]["src_path"]) == root / f"compiler/meshc/tests/{test_target}.rs"]
        require(len(matches) == 1 and matches[0].parent == target / "debug/deps",
                "unexpected integration executable identity")
        harnesses[test_target] = matches[0]
    cli_paths = {Path(a["executable"]) for a in artifacts if a.get("reason") == "compiler-artifact"
                 and a["target"]["name"] == "meshc" and a["target"]["kind"] == ["bin"]
                 and not a["profile"]["test"] and a.get("executable")}
    require(cli_paths == {cli}, "unexpected CLI executable identity")
    binaries = (cli, *harnesses.values())
    binary_hashes = {str(p): sha(p) for p in binaries}
    record("atom-test-artifacts.json", binary_hashes)

    # Only the two standalone dev runtime archives become runtime pins.
    runtime_argv = [cargo, "build", "--locked", "--offline", "-p", "mesh-rt", "-p", "mesh-test-rt"]
    run("atom-standalone-runtime", runtime_argv, root, env, timeout=1800)
    require({str(p): sha(p) for p in binaries} == binary_hashes, "test artifacts changed")
    pins = scratch / "runtime-pins"
    pins.mkdir()
    archives = {name: sha(target / "debug" / name) for name in ARCHIVES}
    for name in ARCHIVES:
        shutil.copy2(target / "debug" / name, pins / name)
        (pins / name).chmod(0o444)
    env["MESH_RT_LIB_PATH"] = str(pins / ARCHIVES[0])
    env["MESH_TEST_RT_LIB_PATH"] = str(pins / ARCHIVES[1])
    record("atom-runtime-pins.json", {"sha256": archives, "origin": str(target / "debug"),
                                     "pins": str(pins), "profile": PROFILE})
    version, err = run("atom-source-version", ["sh", "scripts/verify-meshc-source-version.sh", cli],
                       root, env)
    require(version == f"meshc 0.1.13 (git {SOURCES['ordinary']['head']})\n" and not err,
            "wrong CLI source version")

    # The unchanged test helper invokes one nested runtime-only Cargo build.
    # Admit exactly that command and add the same lock/offline flags.
    shim = scratch / "shim"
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
    for index, (_, _, test_target, selector) in enumerate(integration, 3):
        nested = receipt / f"integration-{index}-nested-runtime"
        test_env = env | {"PATH": str(shim) + os.pathsep + env["PATH"],
                          "FOCUSED_CARGO": str(cargo), "FOCUSED_NESTED_LOG": str(nested)}
        label = f"ordinary-test-{index}"
        stdout, _ = run(label, [harnesses[test_target], selector, "--exact", "--test-threads=1",
                                "--show-output"], root, test_env, timeout=900)
        assert_one(label, stdout, selector)
        require((nested / "exit.txt").read_text() == "0\n", "nested runtime build did not succeed")
    after = {str(p): sha(p) for p in binaries}
    runtime_after = {name: sha(target / "debug" / name) for name in ARCHIVES}
    pinned_after = {name: sha(pins / name) for name in ARCHIVES}
    record("atom-artifacts-after.json", {"binaries": after, "runtime": runtime_after, "pins": pinned_after})
    require(after == binary_hashes and runtime_after == pinned_after == archives, "artifact pins changed")


def qualify(lane, workspace, env, cargo):
    root = workspace / "source"
    before = verify_source("initial", root, env, lane)
    env["CARGO_TARGET_DIR"] = str(scratch / "target")
    if lane == "ordinary":
        linker = root / "scripts/ci-x86_64-linux-gnu-clang"
        env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(linker)
        record("linker.json", {"path": str(linker), "sha256": sha(linker)})
    run("locked-fetch", [cargo, "fetch", "--locked", "--target", TRIPLE], root, env, timeout=900)
    env["CARGO_NET_OFFLINE"] = "true"
    if lane == "ordinary":
        for index, test in enumerate(ORDINARY[:2], 1):
            named_cargo(f"ordinary-test-{index}", cargo, root, env, *test)
        atom_e2e(root, env, cargo)
        selectors = [test[-1] for test in ORDINARY]
    else:
        for index, selector in enumerate(SCALAR, 1):
            named_cargo(f"scalar-test-{index}", cargo, root, env, "mesh-verify-core", "--lib", None, selector)
        selectors = list(SCALAR)
    require(verify_source("final", root, env, lane) == before, "source changed")
    return {"source": before, "passed_named_tests": selectors, "named_tests": len(selectors)}


if __name__ == "__main__":
    lane = os.environ.get("FOCUSED_LANE")
    require(len(sys.argv) == 1 and lane in SOURCES
            and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-ordinary-renewed-07fd"
            and os.environ.get("GITHUB_JOB") == "focused"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64",
            "fixed hosted branch job only")
    workspace = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
    receipt = Path(os.environ["RUNNER_TEMP"]) / "ordinary-renewed-receipt"
    scratch = Path(os.environ["RUNNER_TEMP"]) / "ordinary-renewed-owned"
    receipt.mkdir()
    scratch.mkdir()
    try:
        common = dict(PROFILE, PATH=os.environ["PATH"], LANG="C.UTF-8", LC_ALL="C.UTF-8",
                      CI="true", TERM="dumb", CARGO_TERM_COLOR="never")
        for key, name in (("HOME", "home"), ("CARGO_HOME", "cargo"), ("RUSTUP_HOME", "rustup"),
                          ("TMPDIR", "tmp"), ("XDG_CACHE_HOME", "cache"),
                          ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data")):
            path = scratch / name
            path.mkdir()
            common[key] = str(path)
        cargo = setup(common, workspace / "carrier", lane)
        result = qualify(lane, workspace, common, cargo)
    except BaseException as exc:
        record("HOLD.json", {"error": f"{type(exc).__name__}: {exc}", "lane": lane})
        raise
    finally:
        try:
            shutil.rmtree(scratch)
            require(not scratch.exists(), "owned scratch cleanup failed")
        finally:
            record("cleanup.json", {"path": str(scratch), "absent": not scratch.exists(),
                                    "free_bytes_after": shutil.disk_usage(scratch.parent).free,
                                    "checkouts": "ephemeral GitHub-hosted workspace"})
    record("PASS.json", dict(result, base=BASE, lane=lane, final_main_ci_required_separately=True))
