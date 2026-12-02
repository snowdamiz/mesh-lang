"""Disposable hosted extraction observation; never a production proof or gate.

Invoked only by the exact guarded manual workflow after checkout of reviewed Q.
Receipts are external to source/build directories, including on failures.
"""
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import subprocess
import tempfile
import time

B = "ebd49fece6a0d000604eb2c4c7e4b1b20c587469"
Q = "df76556a8c29d33d33ff99646a5b1e8712233be5"
BRANCH = "refs/heads/qualification/m17-round-up-observation-df76556a"
REPO = "snowdamiz/mesh-lang"
WORKFLOW = f"{REPO}/.github/workflows/build-cache-experiment.yml@{BRANCH}"
ROOT = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
TEMP = Path(os.environ["RUNNER_TEMP"]).resolve()
R = TEMP / "m17-round-up-observation-receipt"
LOG = R / "commands"
LOG.mkdir()
LOG_LIMIT = 8 * 1024 * 1024  # per raw stream; overflow fails, no silent truncation
LOG_TOTAL = 96 * 1024 * 1024
ARTIFACT_LIMIT = 64 * 1024 * 1024  # existing scalar artifact ceiling
total_logs = 0
counter = 0
# Leave time for the final hash/upload even if a command exhausts the run.
deadline = time.monotonic() + 80 * 60


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def now():
    return dt.datetime.now(dt.timezone.utc).isoformat()


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def write_json(path, data):
    with path.open("x") as f:
        json.dump(data, f, indent=2, sort_keys=True)
        f.write("\n")


def run(name, args, *, cwd=ROOT, env=None, seconds=300, expected=0):
    """Raw bounded stdout/stderr, one status record; process-group deadline."""
    global counter, total_logs
    counter += 1
    requested_seconds = seconds
    seconds = max(0, min(seconds, deadline - time.monotonic()))
    prefix = LOG / f"{counter:03d}-{name}"
    stdout = prefix.with_suffix(".stdout")
    stderr = prefix.with_suffix(".stderr")
    argv = [str(a) for a in args]
    command_env = os.environ.copy() if env is None else env
    record = {
        "argv": argv, "cwd": str(cwd), "start": now(),
        "expected_exit": expected, "requested_timeout_seconds": requested_seconds,
        "effective_timeout_seconds": seconds,
        "selected_environment": {
            k: command_env.get(k) for k in (
                "RUSTUP_TOOLCHAIN", "CARGO_TARGET_DIR", "LLVM_SYS_211_PREFIX",
                "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
                "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_INCREMENTAL",
                "MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND",
                "MESH_VERIFY_TIMEOUT_MS", "MESH_ROUND_UP_OBSERVATION_RECEIPT_DIR",
            )
        },
    }
    proc = None
    problem = None
    started = time.monotonic()
    try:
        with stdout.open("xb") as out, stderr.open("xb") as err:
            require(seconds > 0, "total supplement deadline exhausted")
            proc = subprocess.Popen(
                argv, cwd=cwd, env=command_env, stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True,
            )
            with selectors.DefaultSelector() as sel:
                sel.register(proc.stdout, selectors.EVENT_READ, out)
                sel.register(proc.stderr, selectors.EVENT_READ, err)
                while sel.get_map():
                    remain = seconds - (time.monotonic() - started)
                    if remain <= 0:
                        problem = "outer command deadline exceeded"
                        break
                    for key, _ in sel.select(min(remain, 1)):
                        data = os.read(key.fd, 65536)
                        if not data:
                            sel.unregister(key.fileobj)
                            continue
                        allowed = min(LOG_LIMIT - key.data.tell(), LOG_TOTAL - total_logs)
                        key.data.write(data[:max(0, allowed)])
                        total_logs += min(len(data), max(0, allowed))
                        if len(data) > allowed:
                            problem = "raw log bound exceeded"
                            break
                    if problem:
                        break
            if problem is None:
                try:
                    proc.wait(timeout=max(0.1, seconds - (time.monotonic() - started)))
                except subprocess.TimeoutExpired:
                    problem = "outer command deadline exceeded"
    except BaseException as exc:
        problem = f"command runner error: {type(exc).__name__}: {exc}"
    finally:
        if proc is not None:
            if problem:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            proc.wait(timeout=10)
            proc.stdout.close()
            proc.stderr.close()
        record.update({
            "end": now(), "elapsed_seconds": time.monotonic() - started,
            "exit": None if proc is None else proc.returncode, "problem": problem,
            "stdout_sha256": sha(stdout), "stderr_sha256": sha(stderr),
        })
        write_json(prefix.with_suffix(".status.json"), record)
    print(f"{prefix.name}: exit={record['exit']} expected={expected} problem={problem}", flush=True)
    require(problem is None and record["exit"] == expected, f"{name}: see raw command receipt")
    return stdout, stderr


def out(name, args, **kw):
    return run(name, args, **kw)[0].read_text().strip()


def report(name, args, **kw):
    stdout, stderr = run(name, args, **kw)
    return json.loads(stdout.read_bytes()), stderr


def only_law(data):
    require(len(data["laws"]) == 1, "expected one exact law")
    return data["laws"][0]


def preserved(data):
    require(data["preservation"] == {"preserved": True, "changes": []}, "trusted preservation failed")


def diagnostic(stderr, code, text=None):
    messages = [json.loads(line) for line in stderr.read_text().splitlines()]
    require(any(d.get("code") == code and (text is None or text in json.dumps(d)) for d in messages),
            f"missing expected {code} diagnostic")


def passed_tests(log, names):
    # With one test thread, a nocapture test may print between its name and
    # terminal 'ok'. Never infer a named test from the aggregate exit alone.
    text = log.read_text()
    blocks = re.split(r"(?m)^test ", text)[1:]
    for name in names:
        hits = [block for block in blocks if re.match(r"(?:[\w]+::)*" + re.escape(name) + r" \.\.\. ", block)]
        require(len(hits) == 1 and re.search(r"(?m)(?:^| )ok$", hits[0]) is not None,
                f"missing successful named test {name}")


def record_test_binaries(name, stderr, target):
    binaries = {}
    for line in stderr.read_text().splitlines():
        match = re.search(r"Running .* \(([^()]+)\)$", line)
        if match:
            binary = (ROOT / match[1]).resolve()
            require(binary.is_relative_to(target) and binary.is_file(), f"unbound test binary {binary}")
            binaries[str(binary)] = sha(binary)
    require(binaries, "no attributable executed test binary")
    write_json(R / f"{name}-test-binaries.json", binaries)


def artifact(path):
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= ARTIFACT_LIMIT,
            f"missing or oversized artifact {path.name}")
    return json.loads(path.read_bytes())


def replay_report(data, digest, independent, project=False):
    require(data["status"] == "verified" and data["project_match"] == ("matched" if project else "not_checked")
            and data["independent_verdict"] is independent
            and data["assurance"] == ("native_second_checker" if independent else "native_replay")
            and data["requirement"]["requirement_digest"] == digest, "incorrect replay status/binding")
    if project:
        preserved(data)


def download(url, name, expected_sha, max_size):
    archive = TEMP / name
    run("download-" + name.split(".")[0], [
        "curl", "--proto", "=https", "--fail", "--silent", "--show-error", "--location",
        "--retry", "2", "--retry-all-errors", "--max-time", "540", "--max-filesize", str(max_size),
        "--output", archive, url,
    ], seconds=600)
    require(sha(archive) == expected_sha, f"pinned archive checksum mismatch: {name}")
    with (R / "download-sha256.txt").open("a") as f:
        f.write(f"{expected_sha}  {name}\n")
    return archive


def main():
    require(os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch"
            and os.environ["GITHUB_RUN_ATTEMPT"] == "1"
            and os.environ["GITHUB_REPOSITORY"] == REPO
            and os.environ["GITHUB_REF_TYPE"] == "branch"
            and os.environ["GITHUB_REF"] == BRANCH
            and os.environ["GITHUB_WORKFLOW_REF"] == WORKFLOW
            and os.environ["GITHUB_SHA"] == os.environ["GITHUB_WORKFLOW_SHA"]
            and os.environ["GITHUB_WORKFLOW"] == "M17 round_up extraction observation",
            "wrong execution context")
    require(out("source-head", ["git", "rev-parse", "HEAD"]) == Q, "wrong observation source")
    require(out("source-tree", ["git", "rev-parse", "HEAD^{tree}"]) == "5c4449c7b398bf668b1732a652d1cefce5d032c6", "wrong source tree")
    require(out("trusted-tree", ["git", "rev-parse", B + "^{tree}"]) == "4f4b122a4fd32193d7f2c0acefecb32e0a4e248a", "wrong trusted tree")
    require(out("checked-parent", ["git", "rev-parse", "HEAD^"]) == "8e4f4f055904efd563dc79f6f57f992895781655", "wrong Q2 parent")
    require(not out("initial-clean", ["git", "status", "--porcelain"]), "dirty source")
    run("full-diff", ["git", "diff", "--check", B, Q])
    run("unchanged-core-policy-fixtures", ["git", "diff", "--exit-code", "HEAD^", "HEAD", "--",
        "compiler/mesh-verify-core", "compiler/meshc/tests/fixtures", ".github/workflows/authoritative-verification.yml",
        "compiler/meshc/src/verify_solver.rs", "compiler/meshc/src/verify_native.rs", "Cargo.lock"])
    run("host-disk", ["df", "-h", ROOT, TEMP])
    require(os.environ["RUNNER_OS"] == "Linux" and os.environ["RUNNER_ARCH"] == "X64", "wrong hosted runner")
    for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND", "MESH_VERIFY_TIMEOUT_MS", "MESH_ROUND_UP_OBSERVATION_RECEIPT_DIR"):
        require(key not in os.environ, f"unexpected {key}")
    for tool in ("z3", "lean", "leanexport", "con-leche"):
        require(shutil.which(tool) is None, f"external checker on native PATH: {tool}")

    # Historical *authenticated trusted* inventories and golden artifact identities.
    # Do not manufacture a baseline with the observation compiler.
    input_file = R / "prior-authenticated-inputs.json"
    require(sha(input_file) == "b622cfb306c25b191ee5d3634e029c626c6ab888c164f2afd40f7565757f1e73", "historical input bytes changed")
    data = json.loads(input_file.read_bytes())
    require(data["archive_sha256"] == "98606b1412185213fe7d39721fa89b32879d60ed1f94797704144b58d501ce50"
            and data["trusted_base"] == B and data["source"] == "8e4f4f055904efd563dc79f6f57f992895781655",
            "wrong historical input provenance")
    work = Path(tempfile.mkdtemp(prefix="m17-round-up-observation-work-", dir=TEMP))
    fixtures = ROOT / "compiler/meshc/tests/fixtures/bind-quota-arithmetic"
    trusted = R / "trusted-inventories"
    trusted.mkdir()
    projects = {}
    inventories = {}
    requirements = {}
    for name, item in data["projects"].items():
        path = work / name
        path.mkdir()
        for rel, entry in item["files"].items():
            relative = Path(rel)
            require(not relative.is_absolute() and ".." not in relative.parts, "bad fixture path")
            target = path / relative
            target.parent.mkdir(exist_ok=True, parents=True)
            if "fixture" in entry:
                fixture = Path(entry["fixture"])
                require(fixture.name == entry["fixture"], "bad source fixture path")
                raw = (fixtures / fixture).read_bytes()
            else:
                raw = entry["literal"].encode()
            require(hashlib.sha256(raw).hexdigest() == entry["sha256"], f"source fixture changed: {name}/{rel}")
            target.write_bytes(raw)
        inventory = trusted / f"{name}.json"
        inventory.write_bytes(item["trusted_inventory"].encode())
        require(sha(inventory) == item["inventory_sha256"], "historical inventory bytes changed")
        projects[name] = path
        inventories[name] = inventory
        requirements[name] = only_law(json.loads(inventory.read_bytes()))
    require(set(projects) == {"round_up", "reserve_budget", "utc_day"}, "wrong historical inventory set")
    require(requirements["round_up"]["requirement_digest"] == "8caa4e07e57b2a1b38a2d92f62f0b82011d76910a44a2ba9a7102cfd6dd42622", "wrong round_up requirement")

    # One candidate compiler target, same pinned build profile as Q2.
    # No Z3 or Lean needed for this native-only observation.
    llvm = TEMP / "m17-observation-llvm"
    llvm.mkdir()
    llvm_name = "LLVM-21.1.8-Linux-X64.tar.xz"
    archive = download("https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/" + llvm_name,
        llvm_name, "b3b7f2801d15d50736acea3c73982994d025b01c2f035b91ae3b49d1b575732b", 4 * 1024**3)
    run("extract-llvm", ["tar", "-xJf", archive, "--strip-components=1", "-C", llvm], seconds=600)
    archive.unlink()
    run("install-pinned-rust", ["rustup", "toolchain", "install", "1.100.0", "--profile", "minimal",
                                "--target", "x86_64-unknown-linux-gnu"], seconds=600)
    target = work / "candidate-target"
    native = os.environ | {
        "CARGO_TARGET_DIR": str(target),
        "LLVM_SYS_211_PREFIX": str(llvm),
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER": str(ROOT / "scripts/ci-x86_64-linux-gnu-clang"),
    }
    rustc = Path(out("rustc-path", ["rustup", "which", "rustc"]))
    cargo = Path(out("cargo-path", ["rustup", "which", "cargo"]))
    require(out("rustc-version", [rustc, "--version"]).startswith("rustc 1.100.0 "), "wrong Rust pin")
    require(out("llvm-version", [llvm / "bin/llvm-config", "--version"]) == "21.1.8", "wrong LLVM pin")
    run("cargo-version", [cargo, "--version"])
    run("clang-version", [llvm / "bin/clang", "--version"])
    run("lld-version", [llvm / "bin/ld.lld", "--version"])
    write_json(R / "tool-sha256.json", {str(p): sha(p) for p in (
        rustc, cargo, llvm / "bin/llvm-config", llvm / "bin/clang", llvm / "bin/ld.lld", ROOT / "Cargo.lock")})

    observations = R / "observation"
    observations.mkdir()
    test = "actual_round_up_checked_extraction_detached_checkpoint"
    stdout, stderr = run("actual-checked-extraction",
        [cargo, "test", "--locked", "-p", "meshc", "--bin", "meshc",
         "verify::round_up_observation::" + test, "--", "--exact", "--nocapture", "--test-threads=1"],
        env=native | {"MESH_ROUND_UP_OBSERVATION_RECEIPT_DIR": str(observations)}, seconds=3600)
    passed_tests(stdout, [test])
    require("1 passed; 0 failed; 0 ignored" in stdout.read_text(), "expected exactly one observation test")
    record_test_binaries("observation", stderr, target)

    # The actual test invokes the real verify path three times. Require its raw
    # reports, not merely assertions from the test's own receipt.
    reports = []
    for line in stdout.read_text().splitlines():
        if '{"law_roots":' in line:
            reports.append(json.loads(line[line.index('{"law_roots":'):]))
    require(len(reports) == 3, "missing actual checked project reports")
    original, mutant, renamed = reports
    preserved(original)
    preserved(mutant)
    require(renamed["preservation"]["preserved"] is False and renamed["preservation"]["changes"],
            "different source binding did not fail old trusted preservation")
    require(only_law(original)["status"] == "unverified"
            and only_law(original)["reason"] == "scalar decision BDD nodes limit exceeded (500000)"
            and only_law(original)["requirement_digest"] == requirements["round_up"]["requirement_digest"],
            "ordinary source law changed")
    require(only_law(mutant)["status"] in ("falsified", "unverified")
            and only_law(mutant)["requirement_digest"] == only_law(original)["requirement_digest"],
            "wrong-decrement source law unexpectedly admitted")
    require(only_law(renamed)["status"] == "unverified" and only_law(renamed)["target"]["module"] == "RenamedQuota",
            "renamed source not captured")
    write_json(R / "actual-project-reports.json", reports)
    require((observations / "trusted-round-up-inventory.json").read_bytes() == inventories["round_up"].read_bytes(),
            "compiler test used different historical inventory")
    require((observations / "round-up-manifest.toml").read_bytes() == (projects["round_up"] / "mesh.toml").read_bytes(),
            "compiler test used different manifest")
    captured = json.loads((observations / "original-extraction.json").read_bytes())
    model = artifact(observations / "original-model.json")
    req = json.loads((observations / "original-requirement.json").read_bytes())
    require(req == dict(requirements["round_up"]["target"], access="public",
                       requirement_digest=requirements["round_up"]["requirement_digest"]), "extracted requirement mismatch")
    digest = captured["model_digest"]
    require(sha(observations / "original-model.canonical.bin") == digest, "canonical model digest mismatch")
    require(captured["nodes"] == len(model["nodes"]) and [captured["actual"], captured["expected"]] == [model["actual"], model["expected"]],
            "reported original model shape mismatch")
    require(captured["ordinary"]["code"] == "V0002" and captured["ordinary_emit_empty"] is True,
            "ordinary model decision/emit guard failed")
    trace = json.loads((observations / "original-bindings.json").read_bytes())
    require(trace["frames"] and trace["frames"][0]["role"] == "Actual"
            and any(f["role"] == "Expected" for f in trace["frames"]), "missing checked binding trace")
    checkpoint = observations / "extracted-model-checkpoint-v1.json"
    e = artifact(checkpoint)
    require(e["format"] == "mesh-scalar-adjacent-divmod-checkpoint" and e["version"] == 1
            and e["original_model_digest"] == digest, "checkpoint not of exact extracted model")
    require(e["plan"] == json.loads((observations / "checkpoint-plan.json").read_bytes()), "checkpoint plan mismatch")
    require(len(e["certificate"]["nodes"]) <= 500000 and len(e["certificate"]["gate_roots"]) <= 250000,
            "checkpoint certificate exceeds original caps")
    for file in ("checkpoint-generation", "checkpoint-primary", "checkpoint-independent", "checkpoint-encoding",
                 "checkpoint-decoding", "checkpoint-decoded-independent", "different-binding-model-only"):
        require(json.loads((observations / f"{file}.json").read_bytes()) == {"status":"checked"}, f"missing model check: {file}")
    wrong = json.loads((observations / "wrong-decrement-extraction.json").read_bytes())
    require(wrong["model_digest"] != digest, "wrong-decrement did not change extracted model")
    refusals = json.loads((observations / "wrong-decrement-refusals.json").read_bytes())
    require(set(refusals) == {"generation", "primary", "independent", "decode"} and all(refusals.values()),
            "missing stale/changed model refusals")
    require((observations / "different-binding-model.json").read_bytes() == (observations / "original-model.json").read_bytes()
            and (observations / "different-binding-bindings.json").read_bytes() != (observations / "original-bindings.json").read_bytes()
            and (observations / "different-binding-requirement.json").read_bytes() != (observations / "original-requirement.json").read_bytes(),
            "same-model/different-project identity negative control failed")
    require(all(json.loads((observations / "malformed-controls.json").read_bytes()).values()), "missing malformed controls")
    require(json.loads((observations / "observation-result.json").read_bytes()) ==
            {"status":"extraction_observation_passed", "model_digest":digest, "project_proof":False,
             "ordinary":"V0002", "checkpoint":"detached_model_only"}, "missing final test observation marker")

    # Real production binaries from the same source and target, not test stubs.
    run("build-meshc", [cargo, "build", "--locked", "-p", "meshc", "--bin", "meshc"], env=native, seconds=3000)
    run("build-standalone-replay", [cargo, "build", "--locked", "-p", "mesh-verify-core", "--bin", "mesh-proof-replay"], env=native, seconds=900)
    mesh = target / "debug/meshc"
    replay = target / "debug/mesh-proof-replay"
    run("meshc-source-version", ["sh", "scripts/verify-meshc-source-version.sh", mesh], env=native)
    binary_hashes = {str(p): sha(p) for p in (mesh, replay)}
    write_json(R / "candidate-bin-sha256.json", binary_hashes)
    emit = R / "round-up-ordinary-proof"
    emit.mkdir()
    ordinary, err = report("ordinary-round-up-source-unqualified",
        [mesh, "verify", projects["round_up"], "--json", "--verdict", "--preserve",
         inventories["round_up"], "--emit-proof", emit], env=native, expected=1, seconds=600)
    preserved(ordinary)
    law = only_law(ordinary)
    require(law["status"] == "unverified" and law["requirement_digest"] == req["requirement_digest"]
            and law["reason"] == "scalar decision BDD nodes limit exceeded (500000)"
            and not list(emit.iterdir()), "production source proof boundary changed")
    diagnostic(err, "V0002")
    for independent in (False, True):
        mode = "independent" if independent else "primary"
        verdict = ["--verdict"] if independent else []
        _, err = run(f"reject-checkpoint-standalone-{mode}", [replay, checkpoint, *verdict], env=native, expected=1)
        require("unsupported native proof artifact format" in err.read_text(), "wrong standalone refusal")
        for args, suffix in (([], "detached"), (["--project", projects["round_up"], "--preserve", inventories["round_up"]], "project")):
            _, err = run(f"reject-checkpoint-meshc-{mode}-{suffix}", [mesh, "replay", checkpoint, "--json", *verdict, *args],
                         env=native, expected=1)
            diagnostic(err, "V0302", "unsupported native proof artifact format")

    # Authenticated historical v2/v3 project artifacts are regenerated; their
    # exact file bytes must match prior hashes, then both readers replay them.
    proofs = R / "historical-proof-regeneration"
    proofs.mkdir()
    for name in ("reserve_budget", "utc_day"):
        expected = data["projects"][name]["historical_proof"]
        directory = proofs / name
        directory.mkdir()
        verified, _ = report("regenerate-" + name,
            [mesh, "verify", projects[name], "--json", "--verdict", "--preserve", inventories[name], "--emit-proof", directory],
            env=native, seconds=600)
        preserved(verified)
        law = only_law(verified)
        require(law["status"] == "verified" and law["assurance"] == "native_second_checker"
                and law["requirement_digest"] == expected["requirement_digest"], "old requirement/assurance changed")
        paths = list(directory.iterdir())
        require(len(paths) == 1 and paths[0].name == "Proof_" + expected["sha256"] + ".mesh-proof.json",
                "old proof filename/digest changed")
        path = paths[0]
        saved = artifact(path)
        require(sha(path) == expected["sha256"] and path.stat().st_size == expected["bytes"]
                and saved["obligation_digest"] == expected["obligation_digest"] and saved["bindings"] is not None
                and all(saved[k] == expected[k] for k in ("evidence_version", "verifier_version", "evidence_kind")),
                "old v2/v3 artifact bytes or semantics changed")
        for independent in (False, True):
            mode = "independent" if independent else "primary"
            verdict = ["--verdict"] if independent else []
            result, _ = report(f"{name}-project-{mode}",
                [mesh, "replay", path, "--json", "--project", projects[name], "--preserve", inventories[name], *verdict], env=native, seconds=600)
            replay_report(result, expected["requirement_digest"], independent, project=True)
            result, _ = report(f"{name}-standalone-{mode}", [replay, path, *verdict], env=native)
            replay_report(result, expected["requirement_digest"], independent)

    require({str(p): sha(p) for p in (mesh, replay)} == binary_hashes, "candidate binary changed")
    require(not out("final-clean", ["git", "status", "--porcelain"]), "source changed")
    require(out("final-head", ["git", "rev-parse", "HEAD"]) == Q, "source changed")
    write_json(R / "observation-hosted-result.json", {
        "status": "observation_only_passed", "source": Q, "diagnostic": os.environ["GITHUB_SHA"],
        "model_digest": digest, "round_up": "ordinary_unqualified_V0002",
        "checkpoint": "detached_model_only", "old_v2_v3_exact_bytes": True,
        "project_proof": False, "production_admission": False,
    })


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        write_json(R / "observation-failure.json", {"status":"failed","reason":str(error),"at":now(),"commands_started":counter})
        raise
