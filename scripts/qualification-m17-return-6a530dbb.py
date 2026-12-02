#!/usr/bin/env python3
"""TEMPORARY manual-only qualification; never merge this diagnostic harness."""

import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import struct
import subprocess
import sys
import time

SOURCE = "6a530dbb9161ad08a8b14068e32e781cfa8b8989"
SOURCE_TREE = "133829f468fa0e87352dc4ac289cce202ca76d14"
BASE = "ebd49fece6a0d000604eb2c4c7e4b1b20c587469"
BASE_TREE = "4f4b122a4fd32193d7f2c0acefecb32e0a4e248a"
RESTACK = "7675b76d8b5bf3d68309d27abd0959b681c61b48"
BRANCH = "qualification/m17-return-6a530dbb"
WORKFLOW = ".github/workflows/authoritative-verification.yml"
HARNESS = "scripts/qualification-m17-return-6a530dbb.py"
REPOSITORY = "snowdamiz/mesh-lang"
POLICIES = "compiler/meshc/tests/fixtures/laws"
SORT = "compiler/meshc/tests/fixtures/proofs/sort"
WHITESPACE_DIGEST = "0f3e0fbe8ac98f2ea226e9086777bbaeab03335cafc8bd95bf25e171d897f735"
MAX_LOG = 4 * 1024 * 1024
MAX_ARTIFACT = 64 * 1024 * 1024
MAX_RECEIPTS = 256 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def json_file(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def git(*args):
    return subprocess.check_output(
        ["git", *args], cwd=ROOT, timeout=30
    )


def guard():
    expected = {
        "GITHUB_ACTIONS": "true",
        "RUNNER_ENVIRONMENT": "github-hosted",
        "RUNNER_OS": "Linux",
        "RUNNER_ARCH": "X64",
        "GITHUB_REPOSITORY": REPOSITORY,
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REF_TYPE": "branch",
        "GITHUB_REF": f"refs/heads/{BRANCH}",
        "GITHUB_REF_NAME": BRANCH,
        "GITHUB_WORKFLOW_REF": f"{REPOSITORY}/{WORKFLOW}@refs/heads/{BRANCH}",
    }
    for key, value in expected.items():
        require(os.environ.get(key) == value, f"wrong qualification context: {key}")
    require(ROOT == Path(os.environ["GITHUB_WORKSPACE"]).resolve(), "wrong workflow workspace")
    dispatch = os.environ.get("GITHUB_SHA", "")
    require(re.fullmatch(r"[0-9a-f]{40}", dispatch), "invalid dispatch SHA")
    require(os.environ.get("GITHUB_WORKFLOW_SHA") == dispatch, "workflow SHA mismatch")
    require(git("rev-parse", "HEAD").decode().strip() == dispatch, "checkout mismatch")
    require(git("show", "-s", "--format=%P", "HEAD").decode().strip() == SOURCE,
            "diagnostic must be direct child of reviewed source")
    require(git("show", "-s", "--format=%P", SOURCE).decode().strip() == RESTACK,
            "reviewed source parent mismatch")
    require(git("show", "-s", "--format=%P", RESTACK).decode().strip() == BASE,
            "restack parent mismatch")
    for commit, tree in [(SOURCE, SOURCE_TREE), (BASE, BASE_TREE)]:
        require(git("rev-parse", commit + "^{tree}").decode().strip() == tree,
                f"tree mismatch: {commit}")
    paths = git("diff", "--name-only", SOURCE, dispatch).decode().splitlines()
    require(sorted(paths) == sorted([WORKFLOW, HARNESS]), "unexpected diagnostic delta")
    original = git("show", f"{SOURCE}:{WORKFLOW}")
    current = git("show", f"{dispatch}:{WORKFLOW}")
    require(current.startswith(original + b"\n"), "authoritative workflow prefix changed")
    require((ROOT / WORKFLOW).read_bytes() == current, "workflow worktree changed")
    require((ROOT / HARNESS).read_bytes() == git("show", f"{dispatch}:{HARNESS}"),
            "diagnostic harness worktree changed")
    require(not git("status", "--porcelain"), "dirty diagnostic checkout")
    return {
        "diagnostic_sha": dispatch,
        "diagnostic_tree": git("rev-parse", "HEAD^{tree}").decode().strip(),
        "source_sha": SOURCE,
        "source_tree": SOURCE_TREE,
        "base_sha": BASE,
        "base_tree": BASE_TREE,
        "restack_sha": RESTACK,
        "workflow_ref": expected["GITHUB_WORKFLOW_REF"],
        "workflow_sha": dispatch,
        "event": expected["GITHUB_EVENT_NAME"],
        "ref": expected["GITHUB_REF"],
        "run_id": os.environ["GITHUB_RUN_ID"],
        "run_attempt": os.environ["GITHUB_RUN_ATTEMPT"],
    }


def check_receipts(identity):
    require(RECEIPTS.is_dir() and not RECEIPTS.is_symlink(), "missing receipt directory")
    recorded = json.loads((RECEIPTS / "identity.json").read_bytes())
    require(all(recorded.get(k) == v for k, v in identity.items()), "receipt identity mismatch")
    outcome = os.environ["QUALIFICATION_OUTCOME"]
    require(outcome in {"success", "failure", "cancelled"}, "unexpected qualification outcome")
    status = json.loads((RECEIPTS / "status.json").read_bytes())
    require(status["status"] in {"running", "failed", "passed"}, "invalid qualification status")
    require(outcome != "success" or status["status"] == "passed", "success without completed checks")
    json_file(RECEIPTS / "upload-outcome.json", {
        "runner_step_outcome": outcome, "harness_status": status["status"],
        "complete_pass": outcome == "success" and status["status"] == "passed",
    })
    total = 0
    hashes = {}
    for path in sorted(RECEIPTS.rglob("*")):
        require(not path.is_symlink(), f"symlink in receipts: {path.name}")
        if path.is_dir():
            continue
        require(path.is_file(), f"nonregular receipt: {path.name}")
        size = path.stat().st_size
        limit = MAX_ARTIFACT if path.name.endswith(".mesh-proof.json") else MAX_LOG
        require(size <= limit, f"oversized receipt: {path.name}")
        total += size
        require(total <= MAX_RECEIPTS, "receipt size budget exceeded")
        if path.name != "SHA256SUMS.json":
            hashes[str(path.relative_to(RECEIPTS))] = {"bytes": size, "sha256": sha(path)}
    manifest = RECEIPTS / "SHA256SUMS.json"
    json_file(manifest, hashes)
    require(manifest.stat().st_size <= MAX_LOG and total + manifest.stat().st_size <= MAX_RECEIPTS,
            "receipt hash manifest exceeds budget")
    print(f"Bounded receipt bytes={total + manifest.stat().st_size}, files={len(hashes)}", flush=True)


def run(label, argv, *, cwd=None, env=None, timeout=180, fail=False):
    """Retain raw bounded streams and status. A timeout/overflow is never a negative control."""
    argv = [str(arg) for arg in argv]
    stdout = RECEIPTS / f"{label}.stdout"
    stderr = RECEIPTS / f"{label}.stderr"
    require(not stdout.exists() and not stderr.exists(), f"duplicate label: {label}")
    started = time.monotonic()
    problem = None
    status = None
    with stdout.open("wb") as out, stderr.open("wb") as err:
        process = subprocess.Popen(
            argv, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            start_new_session=True,
        )
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ, out)
                selector.register(process.stderr, selectors.EVENT_READ, err)
                while selector.get_map():
                    remaining = timeout - (time.monotonic() - started)
                    if remaining <= 0:
                        problem = "timeout"
                        break
                    for key, _ in selector.select(min(remaining, 1)):
                        chunk = os.read(key.fileobj.fileno(), 65536)
                        if not chunk:
                            selector.unregister(key.fileobj)
                            continue
                        room = MAX_LOG - key.data.tell()
                        key.data.write(chunk[:room])
                        if len(chunk) > room:
                            problem = "output limit exceeded"
                            break
                    if problem:
                        break
            if not problem:
                try:
                    status = process.wait(timeout=max(0.01, timeout - (time.monotonic() - started)))
                except subprocess.TimeoutExpired:
                    problem = "timeout after streams closed"
        finally:
            if process.poll() is None or problem:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait(timeout=10)
            if status is None:
                status = process.returncode
    passed = problem is None and (status > 0 if fail else status == 0)
    record = {
        "label": label, "argv": argv, "cwd": str(cwd or ROOT),
        "timeout_seconds": timeout, "expected": "nonzero" if fail else 0,
        "exit_status": status, "problem": problem,
        "seconds": round(time.monotonic() - started, 3), "pass": passed,
        "stdout": {"file": stdout.name, "bytes": stdout.stat().st_size, "sha256": sha(stdout)},
        "stderr": {"file": stderr.name, "bytes": stderr.stat().st_size, "sha256": sha(stderr)},
    }
    with (RECEIPTS / "commands.jsonl").open("a") as file:
        file.write(json.dumps(record, sort_keys=True) + "\n")
    print(f"{label}: {status}, {problem or 'completed'}, {'PASS' if passed else 'FAIL'}", flush=True)
    require(passed, f"command failed: {label}; see raw receipt")
    return stdout, stderr


def command_json(label, argv, **kwargs):
    stdout, stderr = run(label, argv, **kwargs)
    return json.loads(stdout.read_bytes()), stderr


def archive(label, commit):
    path = WORK / label
    path.mkdir()
    tar_path = WORK / f"{label}.tar"
    run(f"{label}-archive", ["git", "archive", "--format=tar", f"--output={tar_path}", commit])
    require(tar_path.stat().st_size <= 128 * 1024 * 1024, "source archive budget exceeded")
    evidence = {"commit": commit, "tree": git("rev-parse", commit + "^{tree}").decode().strip(),
                "archive_sha256": sha(tar_path), "archive_bytes": tar_path.stat().st_size}
    run(f"{label}-extract", ["tar", "-xf", tar_path, "-C", path])
    tar_path.unlink()
    evidence["cargo_lock_sha256"] = sha(path / "Cargo.lock")
    json_file(RECEIPTS / f"{label}-source.json", evidence)
    return path


def toolchain():
    require(os.environ.get("RUSTUP_TOOLCHAIN") == "1.99.0", "unexpected Rust toolchain")
    for key in ["MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND",
                "MESH_VERIFY_TIMEOUT_MS", "CARGO_TARGET_DIR"]:
        require(key not in os.environ, f"unexpected preconfigured {key}")
    for name in ["z3", "lean", "leanexport", "con-leche"]:
        require(shutil.which(name) is None, f"unexpected external checker on PATH: {name}")
    run("rust-install", ["rustup", "toolchain", "install", "1.99.0", "--profile", "minimal"], timeout=300)
    rust, _ = run("rust-version", ["rustc", "-vV"])
    require("release: 1.99.0\n" in rust.read_text(), "Rust release mismatch")
    require("host: x86_64-unknown-linux-gnu\n" in rust.read_text(), "Rust host mismatch")
    run("cargo-version", ["cargo", "--version"])
    cargo = shutil.which("cargo")
    require(cargo is not None, "missing cargo")

    # Same pinned distribution/checksums as the Bind toolchain and existing
    # authoritative reference audit. No mutable compiler/cache artifact is trusted.
    llvm = WORK / "llvm"
    llvm.mkdir()
    archive_name = "LLVM-21.1.8-Linux-X64.tar.xz"
    llvm_tar = WORK / archive_name
    run("llvm-download", ["curl", "-fsSL", "--retry", "3", "--retry-all-errors",
                         "--max-time", "600", "--max-filesize", "4000000000",
                         f"https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/{archive_name}",
                         "-o", llvm_tar], timeout=650)
    llvm_hash = sha(llvm_tar)
    require(llvm_hash == "b3b7f2801d15d50736acea3c73982994d025b01c2f035b91ae3b49d1b575732b",
            "LLVM checksum mismatch")
    distribution = archive_name.removesuffix(".tar.xz")
    run("llvm-extract", ["tar", "-I", "xz -T0", "-xf", llvm_tar, "--strip-components=1",
                         "-C", llvm, "--wildcards",
                         f"{distribution}/bin/llvm-config", f"{distribution}/bin/clang",
                         f"{distribution}/bin/clang-21", f"{distribution}/bin/ld.lld",
                         f"{distribution}/bin/lld", f"{distribution}/include",
                         f"{distribution}/lib/libLLVM*", f"{distribution}/lib/libPolly*"],
        timeout=600)
    llvm_tar.unlink()
    version, _ = run("llvm-version", [llvm / "bin/llvm-config", "--version"])
    require(version.read_text().strip() == "21.1.8", "LLVM version mismatch")
    run("clang-version", [llvm / "bin/clang", "--version"])
    run("lld-version", [llvm / "bin/ld.lld", "--version"])

    z3_name = "z3-4.15.7-x64-glibc-2.39.zip"
    z3_zip = WORK / z3_name
    run("z3-download", ["curl", "-fsSL", "--retry", "2", "--max-time", "240",
                        f"https://github.com/Z3Prover/z3/releases/download/z3-4.15.7/{z3_name}",
                        "-o", z3_zip], timeout=300)
    z3_hash = sha(z3_zip)
    require(z3_hash == "4436ab6381f0b9c68075a267ab13a5f3ad25f7c25f7626dec959c76805c9f2cb",
            "Z3 checksum mismatch")
    run("z3-extract", ["unzip", "-q", z3_zip, "-d", WORK])
    z3_zip.unlink()
    z3 = WORK / z3_name.removesuffix(".zip") / "bin/z3"
    version, _ = run("z3-version", [z3, "--version"])
    require("Z3 version 4.15.7 " in version.read_text(), "Z3 version mismatch")

    lean_name = "lean-4.36.0-linux.tar.zst"
    lean_tar = WORK / lean_name
    run("lean-download", ["curl", "-fsSL", "--retry", "2", "--max-time", "300",
                          f"https://github.com/leanprover/lean4/releases/download/v4.36.0/{lean_name}",
                          "-o", lean_tar], timeout=360)
    lean_hash = sha(lean_tar)
    require(lean_hash == "2b7ab1ed8b92d2e6abfaf41344823b510064dbc9c0260cac73eb496ab2dea6eb",
            "Lean checksum mismatch")
    run("lean-extract", ["tar", "--zstd", "-xf", lean_tar, "-C", WORK], timeout=300)
    lean_tar.unlink()
    lean = WORK / lean_name.removesuffix(".tar.zst") / "bin/lean"
    version, _ = run("lean-version", [lean, "--version"])
    require("4.36.0" in version.read_text(), "Lean version mismatch")
    for name in ("leanexport", "con-leche"):
        require(os.access(lean.parent / name, os.X_OK), f"missing reference checker {name}")
    json_file(RECEIPTS / "toolchain.json", {
        "rust": "1.99.0", "llvm_archive_sha256": llvm_hash,
        "z3_archive_sha256": z3_hash, "lean_archive_sha256": lean_hash,
    })

    # Keep reference tools off PATH. Explicit environment only for reference
    # commands; native commands must remain checker-free.
    native = dict(os.environ, LLVM_SYS_211_PREFIX=str(llvm),
                  PATH=f"{llvm / 'bin'}:{os.environ['PATH']}")
    for checker in ["z3", "lean", "leanexport", "con-leche"]:
        require(shutil.which(checker, path=native["PATH"]) is None,
                f"unexpected native checker {checker}")
    reference = dict(native, MESH_VERIFY_Z3=str(z3), MESH_VERIFY_LEAN=str(lean))
    return cargo, native, reference


def build_env(source, env):
    return dict(env, CARGO_TARGET_DIR=str(source / "target"),
                CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=str(source / "scripts/ci-x86_64-linux-gnu-clang"))


def compiler(label, source, cargo, env, timeout):
    run(f"{label}-compiler-build", [cargo, "build", "--locked", "-p", "meshc", "--bin", "meshc"],
        cwd=source, env=build_env(source, env), timeout=timeout)
    meshc = source / "target/debug/meshc"
    version, _ = run(f"{label}-meshc-version", [meshc, "--version"], cwd=source, env=env)
    evidence = json.loads((RECEIPTS / f"{label}-source.json").read_bytes())
    require(sha(source / "Cargo.lock") == evidence["cargo_lock_sha256"], "Cargo.lock changed")
    evidence.update({"meshc_sha256": sha(meshc), "meshc_bytes": meshc.stat().st_size,
                     "meshc_version": version.read_text().strip()})
    json_file(RECEIPTS / f"{label}-compiler.json", evidence)
    return meshc


def parent_helper(source):
    # Extract the exact already-existing parent test literals, not a
    # candidate-derived or rewritten implementation/law.
    file = source / "compiler/meshc/tests/e2e_native_verification.rs"
    text = file.read_text()
    section = text.split("fn native_scalar_replay_binds_resolved_helpers_even_when_inlined_dag_is_equal() {", 1)[1].split("\n#[test]", 1)[0]
    literal = r'("(?:\\.|[^"\\])*")'
    manifest = json.loads(re.search(r"const MANIFEST: &str = " + literal + ";", text).group(1))
    policy = json.loads(re.search(r"let source = " + literal + ";", section).group(1))
    law = json.loads(re.search(r'"laws/value\.law",\s*' + literal + ",", section).group(1))
    main = json.loads(re.search(r'write\(dir\.path\(\), "main\.mpl", ' + literal + r'\);', text).group(1))
    project = WORK / "legacy-helper"
    (project / "laws").mkdir(parents=True)
    for relative, content in [("mesh.toml", manifest), ("main.mpl", main),
                              ("policy.mpl", policy), ("laws/value.law", law)]:
        (project / relative).write_text(content)
    json_file(RECEIPTS / "legacy-helper-source.json", {
        "parent_test_file_sha256": sha(file),
        "parent_test": "native_scalar_replay_binds_resolved_helpers_even_when_inlined_dag_is_equal",
        "files": {str(p.relative_to(project)): sha(p) for p in project.rglob("*") if p.is_file()},
    })
    return project


def verify(label, meshc, project, env, *options, fail=False, timeout=120):
    return command_json(label, [meshc, "verify", project, "--json", *options],
                        env=env, timeout=timeout, fail=fail)


def inventory(label, meshc, project, env):
    data, _ = verify(label, meshc, project, env, "--backend", "reference", "--list")
    require(isinstance(data["laws"], list) and data["laws"], f"empty inventory: {label}")
    return RECEIPTS / f"{label}.stdout", data


def positive(data, *, count=None, independent=False, preserved=False):
    laws = data["laws"]
    require(bool(laws), "empty verified inventory")
    if count is not None:
        require(len(laws) == count, "unexpected law count")
    require(all(law["status"] == "verified" for law in laws), "nonverified law")
    if independent:
        require(all(law.get("assurance") == "native_second_checker" and law.get("backend") == "native"
                    for law in laws), "not independently native verified")
    if preserved:
        require(data["preservation"] == {"preserved": True, "changes": []}, "preservation failed")


def artifact_files(directory, expected_count):
    files = sorted(directory.iterdir())
    require(len(files) == expected_count, "unexpected artifact count")
    for path in files:
        require(path.is_file() and not path.is_symlink() and path.name.endswith(".mesh-proof.json")
                and path.stat().st_size <= MAX_ARTIFACT, "invalid proof file")
        require(path.name == f"Proof_{sha(path)}.mesh-proof.json", "artifact hash/name mismatch")
    return files


def emit(label, meshc, project, env, baseline, count):
    directory = RECEIPTS / label
    data, _ = verify(label, meshc, project, env, "--backend", "native", "--verdict",
                     "--preserve", baseline, "--emit-proof", directory, timeout=180)
    positive(data, count=count, independent=True, preserved=True)
    return artifact_files(directory, count)


def replay(label, meshc, artifact, env, *, project=None, baseline=None):
    args = [meshc, "replay", artifact, "--json", "--verdict"]
    if project is not None:
        args += ["--project", project]
    if baseline is not None:
        args += ["--preserve", baseline]
    data, _ = command_json(label, args, env=env, timeout=120)
    require(data["format"] == "mesh-native-replay-report" and data["status"] == "verified",
            "replay did not verify")
    require(data["independent_verdict"] is True and data["assurance"] == "native_second_checker",
            "replay lacks independent verdict")
    require(data["project_match"] == ("matched" if project is not None else "not_checked"),
            "project-binding replay mismatch")
    payload = json.loads(artifact.read_bytes())
    require(data["requirement"] == payload["requirement"]
            and data["obligation_digest"] == payload["obligation_digest"],
            "replay identity mismatch")
    if baseline is not None:
        require(data["preservation"] == {"preserved": True, "changes": []}, "replay preservation failed")


def model_digest(model):
    """Identity bytes only; the actual proof verification is done by meshc."""
    u32 = lambda n: struct.pack("<I", n)
    data = bytearray(b"mesh-scalar-model-v1\0")
    data += u32(len(model["inputs"]))
    data += bytes({"Int": 0, "Bool": 1}[sort] for sort in model["inputs"])
    data += u32(len(model["nodes"]))
    binary = ["Eq", "NotEq", "And", "Or", "Add", "Sub", "Mul", "Lt", "Gt", "LtEq", "GtEq"]
    for node in model["nodes"]:
        require(len(node) == 1, "legacy model node shape mismatch")
        (tag, body), = node.items()
        if tag == "Input":
            data += b"\0" + u32(body["index"])
        elif tag == "Int":
            data += b"\1" + struct.pack("<q", body)
        elif tag == "Bool":
            data += bytes([2, int(body)])
        elif tag == "Unary":
            data += bytes([3, ["Neg", "Not"].index(body["op"])]) + u32(body["arg"])
        elif tag == "Binary":
            data += bytes([4, binary.index(body["op"])]) + u32(body["lhs"]) + u32(body["rhs"])
        elif tag == "Select":
            data += b"\5" + u32(body["condition"]) + u32(body["yes"]) + u32(body["no"])
        else:
            raise RuntimeError(f"unexpected legacy model tag {tag}")
    data += u32(model["actual"]) + u32(model["expected"])
    return hashlib.sha256(data).hexdigest()


def compare_legacy(label, old, new, expected_function, helpers=False):
    before = json.loads(old.read_bytes())
    after = json.loads(new.read_bytes())
    require(before["format"] == after["format"] == "mesh-native-replay", "not scalar evidence")
    require(before["requirement"]["function"] == expected_function, "unexpected legacy target")
    fields = ["requirement", "model", "bindings", "obligation_digest", "certificate"]
    checks = {field: before[field] == after[field] for field in fields}
    frames = before["bindings"]["frames"]
    if helpers:
        require(any(frame["role"] == "Helper" and frame["source_name"] == "Policy.first"
                    for frame in frames), "helper-rich legacy artifact lacks resolved helper")
    old_digest, new_digest = model_digest(before["model"]), model_digest(after["model"])
    if label == "retry":
        require(old_digest == "0bc53d0817821aade2347f7a8df353ebc5d7a56f6521c465307406d86922f5fe",
                "actual parent retry model digest differs from prior static reconstruction")
    comparison = {"parent": str(old.relative_to(RECEIPTS)), "candidate": str(new.relative_to(RECEIPTS)),
                  "parent_sha256": sha(old), "candidate_sha256": sha(new),
                  "parent_model_digest": old_digest, "candidate_model_digest": new_digest,
                  "parent_obligation_digest": before["obligation_digest"],
                  "candidate_obligation_digest": after["obligation_digest"],
                  "fields_equal": checks, "bytes_equal": old.read_bytes() == new.read_bytes()}
    json_file(RECEIPTS / f"legacy-{label}-comparison.json", comparison)
    require(all(checks.values()) and comparison["bytes_equal"] and old_digest == new_digest,
            f"actual parent/candidate legacy evidence differs: {label}")


def rejected(data, stderr, reason, code, *, count=1, status="unverified"):
    require(len(data["laws"]) == count, "negative law count mismatch")
    require(all(law["status"] == status and law.get("assurance") is None
                for law in data["laws"]), "negative law unexpectedly admitted")
    if reason:
        require(all(reason in law.get("reason", "") for law in data["laws"]), "wrong refusal reason")
    diagnostics = [json.loads(line) for line in stderr.read_text().splitlines() if line.strip()]
    require(any(d.get("code") == code for d in diagnostics), f"missing diagnostic {code}")


def return_identity(data):
    laws = {law["target"]["function"]: law for law in data["laws"]}
    require(set(laws) == {"choose", "whitespace_width"}, "unexpected return inventory")
    whitespace = laws["whitespace_width"]
    require(whitespace["target"] == {
        "package": "bind-miner", "module": "MinerTokens", "function": "whitespace_width",
        "arity": 3, "signature": "(Int, Int, Int) -> Int",
    } and whitespace["access"] == "public" and whitespace["requirement_digest"] == WHITESPACE_DIGEST,
        "authentic return requirement identity mismatch")


def raw_negative_controls(meshc, source, native, reference):
    returns = source / POLICIES / "returns"
    # Temporary copies only. The reviewed source and authentic fixture stay
    # byte-exact; a false-law report must contain a replayable scalar witness.
    actual = (returns / "continuation.mpl").read_text()
    expected = (returns / "continuation.law").read_text()
    for name, old, new in [("false-return", "    20", "    21"),
                           ("false-fallthrough", "x + 100", "x + 101")]:
        project = WORK / name
        project.mkdir()
        shutil.copyfile(returns / "mesh.toml", project / "mesh.toml")
        (project / "continuation.mpl").write_text(actual)
        require(expected.count(old) == 1, f"mutation not unique: {name}")
        (project / "continuation.law").write_text(expected.replace(old, new))
        for backend, env in [("native", native), ("reference", reference)]:
            label = f"{name}-{backend}"
            directory = WORK / f"{label}-proofs"
            data, stderr = verify(label, meshc, project, env, "--backend", backend,
                                  "--verdict", "--emit-proof", directory, fail=True)
            rejected(data, stderr, None, "V0001", status="falsified")
            require(not directory.exists(), "false law emitted proof")
            law = data["laws"][0]
            x, a, b = (law["inputs"][key] for key in ["x", "a", "b"])
            if name == "false-return":
                require((x, a, b, law["actual"], law["expected"]) == (0, True, False, 20, 21),
                        "wrong early-return witness")
            else:
                wrap = lambda n: (n + 2**63) % 2**64 - 2**63
                require(not b and x != 0 and (x <= 0 or a)
                        and law["actual"] == wrap(x + 100) and law["expected"] == wrap(x + 101),
                        "wrong fallthrough witness")

    # Same literal controls as scalar_return_normalization_refuses_discarded_effects_and_partial_arithmetic.
    for name, discarded, reason in [
        ("effect", 'println("discarded")', "mesh_"),
        ("division", "let ignored = 10 / x", "division"),
        ("remainder", "let ignored = 10 % x", "remainder"),
    ]:
        project = WORK / f"refusal-{name}"
        project.mkdir()
        shutil.copyfile(returns / "mesh.toml", project / "mesh.toml")
        (project / "policy.mpl").write_text(
            f"pub fn choose(x :: Int) -> Int do\n  if x == 0 do\n    {discarded}\n    return 1\n  end\n  2\nend\n")
        (project / "choose.law").write_text(
            "from Policy import choose\nlaw choose(x :: Int) -> Int do if x == 0 do 1 else 2 end end\n")
        for backend, env in [("native", native), ("reference", reference)]:
            label = f"refusal-{name}-{backend}"
            directory = WORK / f"{label}-proofs"
            data, stderr = verify(label, meshc, project, env, "--backend", backend,
                                  "--verdict", "--emit-proof", directory, fail=True)
            rejected(data, stderr, reason, "V0003")
            require(not directory.exists(), "unsupported law emitted proof")


def focused_tests(source, cargo, native, reference):
    # Existing E2E helper rebuilds runtime with an unadorned cargo build.
    # Enforce --locked for that nested invocation too; do not edit test source.
    wrapper = WORK / "locked-tools"
    wrapper.mkdir()
    script = wrapper / "cargo"
    script.write_text(
        '#!/bin/sh\nset -eu\n'
        'case "$1" in build|test)\n'
        '  for arg in "$@"; do if [ "$arg" = --locked ]; then exec "$M17_REAL_CARGO" "$@"; fi; done\n'
        '  exec "$M17_REAL_CARGO" "$@" --locked ;;\n'
        '*) exec "$M17_REAL_CARGO" "$@" ;;\nesac\n')
    script.chmod(0o755)

    def test(label, target, name, env, timeout=600):
        settings = build_env(source, env)
        settings["M17_REAL_CARGO"] = cargo
        settings["PATH"] = f"{wrapper}:{settings['PATH']}"
        if target == "unit":
            args = ["--bin", "meshc", f"verify_solver::tests::{name}"]
        else:
            args = ["--test", target, name]
        stdout, _ = run(label, [cargo, "test", "--locked", "-p", "meshc", *args,
                                "--", "--exact", "--test-threads=1", "--nocapture"],
                        cwd=source, env=settings, timeout=timeout)
        output = stdout.read_text()
        require(re.search(r"(?m)^test (?:verify_solver::tests::)?" + re.escape(name) + r" \.\.\. ok$", output),
                f"named test did not run/pass: {name}")
        require("test result: ok. 1 passed; 0 failed;" in output, "wrong focused test count")

    for name in [
        "explicit_return_paths_preserve_lexical_bindings_and_guard_priority",
        "explicit_returns_in_raw_mir_refuse_invalid_types_value_positions_and_discarded_nodes",
        "all_return_branches_produce_the_function_result",
        "scalar_binding_distinguishes_helpers_erased_by_the_same_model",
    ]:
        test("unit-" + name, "unit", name, native, 1200)
    test("inventory-isolation", "e2e_law_inventory_audit",
         "return_fixtures_are_isolated_from_the_trusted_policy_inventory", reference, 1200)
    for name in [
        "native_actual_bind_whitespace_return_law_and_independent_replay",
        "native_continuations_replay_helpers_and_falsify_return_and_fallthrough",
        "scalar_return_normalization_refuses_discarded_effects_and_partial_arithmetic",
        "return_free_scalar_artifact_model_and_preservation_survive_new_return_law",
    ]:
        test("e2e-" + name, "e2e_native_verification", name, native, 1200)
    test("reference-return-e2e", "e2e_laws",
         "reference_checks_actual_bind_whitespace_and_nested_continuations", reference, 1200)


def qualify():
    base = archive("parent", BASE)
    source = archive("source", SOURCE)
    returns = source / POLICIES / "returns"
    require(sha(returns / "miner_tokens.mpl") ==
            "da096947bdb6d534a03bf2f2f0d92d19b5a8d60062df6a48b1fc4156e41d1333", "fixture source changed")
    require(sha(returns / "whitespace.law") ==
            "20df743089912e37ed6ea9a5a1c8a9be81a858016b421335b1352d2df1f6e2a7", "fixture law changed")
    helper = parent_helper(base)
    cargo, native, reference = toolchain()
    parent = compiler("parent", base, cargo, native, 2400)

    # Trusted parent inventories from actual parent sources. Also inventory
    # the isolated reviewed return project with that compiler: its law
    # requirement identity must survive even though returns are unsupported.
    retry_inventory, retry_data = inventory("parent-policy-inventory", parent, base / POLICIES, reference)
    require(len(retry_data["laws"]) == 1 and retry_data["laws"][0]["target"]["function"] == "retry",
            "unexpected actual parent policy inventory")
    sort_inventory, sort_data = inventory("parent-sort-inventory", parent, base / SORT, reference)
    helper_inventory, helper_data = inventory("parent-helper-inventory", parent, helper, reference)
    return_inventory, parent_return = inventory("parent-return-inventory", parent, returns, reference)
    return_identity(parent_return)

    # Same changed-policy trusted-base reference check as the PR-only job.
    report, _ = verify("parent-reference-candidate-policy-preserve", parent, source / POLICIES,
                       reference, "--backend", "reference", "--preserve", retry_inventory)
    positive(report, count=1, preserved=True)
    for backend, env in [("native", native), ("reference", reference)]:
        directory = WORK / f"parent-return-{backend}-proofs"
        report, stderr = verify(f"parent-return-{backend}-refusal", parent, returns, env,
                                "--backend", backend, "--verdict", "--emit-proof", directory, fail=True)
        rejected(report, stderr, "unsupported explicit return", "V0003", count=2)
        require(not directory.exists(), "parent unexpectedly emitted return evidence")

    parent_artifacts = {}
    for name, project, baseline in [
        ("retry", base / POLICIES, retry_inventory),
        ("helper", helper, helper_inventory),
    ]:
        artifact, = emit(f"parent-legacy-{name}", parent, project, native, baseline, 1)
        replay(f"parent-{name}-detached", parent, artifact, native)
        replay(f"parent-{name}-project", parent, artifact, native, project=project, baseline=baseline)
        parent_artifacts[name] = artifact

    # Preserve all parent-produced bytes and receipts, but don't keep both
    # large compiler build trees on the same runner (the authoritative PR
    # job likewise discards its trusted target before candidate compilation).
    shutil.rmtree(base / "target")
    require(sha(base / "Cargo.lock") ==
            json.loads((RECEIPTS / "parent-source.json").read_bytes())["cargo_lock_sha256"],
            "parent source lock changed")

    candidate = compiler("source", source, cargo, native, 2700)
    run("source-runtime-build", [cargo, "build", "--locked", "-p", "mesh-rt", "-p", "mesh-test-rt"],
        cwd=source, env=build_env(source, native), timeout=1200)
    json_file(RECEIPTS / "source-runtime.json", {
        name: sha(source / "target/debug" / name)
        for name in ["libmesh_rt.a", "libmesh_test_rt.a"]
    })

    # Retain the authoritative default/checker-free preservation of both
    # policy roots; explicit pinned reference verification is additional.
    for name, policy, baseline, old in [
        ("policy", POLICIES, retry_inventory, retry_data),
        ("sort", SORT, sort_inventory, sort_data),
    ]:
        _, current = inventory(f"source-{name}-inventory", candidate, source / policy, reference)
        require(current == old, f"trusted policy inventory changed: {name}")
        verdict = ["--verdict"] if name == "sort" else []
        report, _ = verify(f"source-default-{name}-preserve", candidate, source / policy, native,
                           "--preserve", baseline, *verdict, timeout=300)
        positive(report, count=len(old["laws"]), independent=(name == "sort"), preserved=True)
        report, _ = verify(f"source-reference-{name}-preserve", candidate, source / policy, reference,
                           "--backend", "reference", "--preserve", baseline, *verdict, timeout=300)
        positive(report, count=len(old["laws"]), preserved=True)

    # Real parent artifacts, not regenerated in a candidate-only session.
    for name, project, baseline, function, old_inventory in [
        ("retry", source / POLICIES, retry_inventory, "retry", retry_data),
        ("helper", helper, helper_inventory, "value", helper_data),
    ]:
        if name == "helper":
            _, current = inventory("source-helper-inventory", candidate, project, reference)
            require(current == old_inventory, "helper requirement changed")
        artifact, = emit(f"source-legacy-{name}", candidate, project, native, baseline, 1)
        original = parent_artifacts[name]
        compare_legacy(name, original, artifact, function, helpers=(name == "helper"))
        replay(f"source-parent-{name}-detached", candidate, original, native)
        replay(f"source-parent-{name}-project", candidate, original, native,
               project=project, baseline=baseline)
        replay(f"source-reexport-{name}-project", candidate, artifact, native,
               project=project, baseline=baseline)

    _, current_return = inventory("source-return-inventory", candidate, returns, reference)
    return_identity(current_return)
    require(current_return == parent_return, "return requirement inventory changed from parent")
    report, _ = verify("source-reference-returns", candidate, returns, reference,
                       "--backend", "reference", "--verdict", "--preserve", return_inventory)
    positive(report, count=2, preserved=True)
    artifacts = emit("source-return-proofs", candidate, returns, native, return_inventory, 2)
    seen = set()
    for artifact in artifacts:
        payload = json.loads(artifact.read_bytes())
        name = payload["requirement"]["function"]
        require(name in {"choose", "whitespace_width"} and name not in seen,
                "unexpected/duplicate return proof")
        seen.add(name)
        if name == "whitespace_width":
            require(payload["requirement"]["requirement_digest"] == WHITESPACE_DIGEST,
                    "whitespace artifact requirement mismatch")
        replay(f"source-return-{name}-detached", candidate, artifact, native)
        replay(f"source-return-{name}-project", candidate, artifact, native,
               project=returns, baseline=return_inventory)

    # Directly compile and execute both real isolated fixture test files.
    out, err = run("compiled-return-fixtures", [candidate, "test", returns], cwd=source,
                   env=native, timeout=300)
    compiled = out.read_text() + err.read_text()
    for fixture in ["compiled Bind whitespace width distinguishes early return and ordered guarded arms",
                    "compiled continuations preserve return paths, guard order and lexical binding"]:
        require(fixture in compiled, f"compiled fixture did not execute: {fixture}")
    raw_negative_controls(candidate, source, native, reference)
    focused_tests(source, cargo, native, reference)

    require(sha(source / "Cargo.lock") ==
            json.loads((RECEIPTS / "source-source.json").read_bytes())["cargo_lock_sha256"],
            "candidate Cargo.lock changed")
    helper_hashes = json.loads((RECEIPTS / "legacy-helper-source.json").read_bytes())["files"]
    require(all(sha(helper / path) == digest for path, digest in helper_hashes.items()),
            "legacy helper source changed")
    require(sha(returns / "miner_tokens.mpl") ==
            "da096947bdb6d534a03bf2f2f0d92d19b5a8d60062df6a48b1fc4156e41d1333"
            and sha(returns / "whitespace.law") ==
            "20df743089912e37ed6ea9a5a1c8a9be81a858016b421335b1352d2df1f6e2a7",
            "authentic return fixture changed")


if __name__ == "__main__":
    ROOT = Path(__file__).resolve().parents[1]
    identity = guard()
    temp = Path(os.environ["RUNNER_TEMP"])
    RECEIPTS = temp / "m17-return-6a530dbb-receipts"
    WORK = temp / "m17-return-6a530dbb-work"
    if sys.argv[1:] == ["--check-receipts"]:
        check_receipts(identity)
    else:
        require(not sys.argv[1:], "unsupported qualification arguments")
        RECEIPTS.mkdir()
        WORK.mkdir()
        json_file(RECEIPTS / "identity.json", identity)
        status = {"status": "running", "scope": "Mesh supplemental only; no full Bind package qualification"}
        json_file(RECEIPTS / "status.json", status)
        try:
            qualify()
            status["status"] = "passed"
        except Exception as error:
            status["status"] = "failed"
            status["error"] = str(error)
            raise
        finally:
            json_file(RECEIPTS / "status.json", status)
