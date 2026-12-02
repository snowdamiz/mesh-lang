"""Disposable hosted supplement; never an authoritative workflow or production gate.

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
Q = "8e4f4f055904efd563dc79f6f57f992895781655"
BRANCH = "refs/heads/qualification/m17-arithmetic-supplement-8e4f4f05"
REPO = "snowdamiz/mesh-lang"
WORKFLOW = f"{REPO}/.github/workflows/build-cache-experiment.yml@{BRANCH}"
ROOT = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
TEMP = Path(os.environ["RUNNER_TEMP"]).resolve()
R = TEMP / "m17-supplement-receipt"
LOG = R / "commands"
LOG.mkdir()
LOG_LIMIT = 8 * 1024 * 1024  # per raw stream; overflow fails, no silent truncation
LOG_TOTAL = 96 * 1024 * 1024
ARTIFACT_LIMIT = 64 * 1024 * 1024  # existing scalar artifact ceiling
total_logs = 0
counter = 0
# Leave time for the final hash/upload even if a command exhausts the run.
deadline = time.monotonic() + 155 * 60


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
                "MESH_VERIFY_TIMEOUT_MS",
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


def compiled_behavior(name, mesh, project, env, test_name):
    stdout, _ = run(name, [mesh, "test", project, "--no-color"], env=env, seconds=600)
    text = stdout.read_text()
    require(test_name in text and re.search(r"(?m)^1 passed in ", text)
            and re.search(r"(?m)^1 test file passed in ", text),
            "compiled boundary test not demonstrably executed")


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
    # Repeat critical context checks after the detached exact-Q checkout.
    require(os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch"
            and os.environ["GITHUB_REPOSITORY"] == REPO
            and os.environ["GITHUB_REF_TYPE"] == "branch"
            and os.environ["GITHUB_REF"] == BRANCH
            and os.environ["GITHUB_WORKFLOW_REF"] == WORKFLOW
            and os.environ["GITHUB_SHA"] == os.environ["GITHUB_WORKFLOW_SHA"]
            and os.environ["GITHUB_WORKFLOW"] == "M17 arithmetic temporary supplement",
            "wrong execution context")
    require(out("reviewed-head", ["git", "rev-parse", "HEAD"]) == Q, "wrong reviewed source")
    require(not out("initial-clean", ["git", "status", "--porcelain"]), "dirty reviewed checkout")
    require(out("base-tree", ["git", "rev-parse", B + "^{tree}"]) == "4f4b122a4fd32193d7f2c0acefecb32e0a4e248a", "wrong trusted base")
    require(out("reviewed-tree", ["git", "rev-parse", "HEAD^{tree}"]) == "18830e49870cd4a68ecbfd710b95dadffc593335", "wrong reviewed tree")
    run("base-files", ["git", "ls-tree", "-r", B])
    run("source-files", ["git", "ls-tree", "-r", Q])
    run("ancestor", ["git", "merge-base", "--is-ancestor", B, Q])
    run("full-diff", ["git", "diff", "--check", B, Q])
    run("whitespace-contract", ["bash", "scripts/tests/ci-whitespace-base.test.sh"])
    for script in ("verify-no-sidecar-files", "verify-whitespace"):
        run(script, ["bash", f"scripts/{script}.sh", "--diff-range", f"{B}..{Q}"])
    policies = {
        "laws": "compiler/meshc/tests/fixtures/laws",
        "sort": "compiler/meshc/tests/fixtures/proofs/sort",
    }
    for name, path in policies.items():
        run("unchanged-policy-" + name, ["git", "diff", "--exit-code", B, Q, "--", path])
    run("host", ["uname", "-a"])
    run("host-disk", ["df", "-h", ROOT, TEMP])
    run("host-os", ["cat", "/etc/os-release"])
    run("host-cpu", ["lscpu"])
    require(os.environ["RUNNER_OS"] == "Linux" and os.environ["RUNNER_ARCH"] == "X64", "wrong hosted runner")
    # User-provided verification environment may not alter resource budgets.
    for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND", "MESH_VERIFY_TIMEOUT_MS"):
        require(key not in os.environ, f"unexpected {key}")
    for tool in ("z3", "lean", "leanexport", "con-leche"):
        require(shutil.which(tool) is None, f"external checker on native PATH: {tool}")

    # Public tool archives; no caches are saved and no cloud service is touched.
    llvm_name = "LLVM-21.1.8-Linux-X64.tar.xz"
    llvm = TEMP / "m17-llvm"
    llvm.mkdir()
    archive = download(
        "https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/" + llvm_name,
        llvm_name, "b3b7f2801d15d50736acea3c73982994d025b01c2f035b91ae3b49d1b575732b", 4 * 1024**3,
    )
    run("extract-llvm", ["tar", "-xJf", archive, "--strip-components=1", "-C", llvm], seconds=600)
    archive.unlink()
    z3_name = "z3-4.15.7-x64-glibc-2.39.zip"
    archive = download(
        "https://github.com/Z3Prover/z3/releases/download/z3-4.15.7/" + z3_name,
        z3_name, "4436ab6381f0b9c68075a267ab13a5f3ad25f7c25f7626dec959c76805c9f2cb", 512 * 1024**2,
    )
    run("extract-z3", ["unzip", "-q", archive, "-d", TEMP])
    archive.unlink()
    z3 = TEMP / z3_name.removesuffix(".zip") / "bin/z3"
    lean_name = "lean-4.36.0-linux.tar.zst"
    archive = download(
        "https://github.com/leanprover/lean4/releases/download/v4.36.0/" + lean_name,
        lean_name, "2b7ab1ed8b92d2e6abfaf41344823b510064dbc9c0260cac73eb496ab2dea6eb", 2 * 1024**3,
    )
    run("extract-lean", ["tar", "--zstd", "-xf", archive, "-C", TEMP], seconds=600)
    archive.unlink()
    lean = TEMP / lean_name.removesuffix(".tar.zst") / "bin/lean"
    run("install-rust", ["rustup", "toolchain", "install", "1.100.0", "--profile", "minimal",
                         "--target", "x86_64-unknown-linux-gnu"], seconds=600)
    env = os.environ.copy()
    env["LLVM_SYS_211_PREFIX"] = str(llvm)
    env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(ROOT / "scripts/ci-x86_64-linux-gnu-clang")
    rustc = Path(out("rustc-path", ["rustup", "which", "rustc"]))
    cargo = Path(out("cargo-path", ["rustup", "which", "cargo"]))
    tools = [rustc, cargo, llvm / "bin/llvm-config", llvm / "bin/clang", llvm / "bin/ld.lld",
             z3, lean, lean.parent / "leanexport", lean.parent / "con-leche"]
    write_json(R / "tool-binary-sha256.json", {str(tool): sha(tool) for tool in tools})
    for tool in tools[:-2]:
        run("version-" + tool.name, [tool, "--version"], env=env)
    require(out("llvm-version-pin", [llvm / "bin/llvm-config", "--version"]) == "21.1.8", "wrong LLVM version")
    require(out("rustc-version-pin", [rustc, "--version"]).startswith("rustc 1.100.0 "), "wrong Rust pin")
    require("4.15.7" in out("z3-version-pin", [z3, "--version"]), "wrong Z3 version")
    require("4.36.0" in out("lean-version-pin", [lean, "--version"]), "wrong Lean version")

    work = Path(tempfile.mkdtemp(prefix="m17-arithmetic-work-", dir=TEMP))
    fixtures = ROOT / "compiler/meshc/tests/fixtures/bind-quota-arithmetic"
    require(out("fixture-tree", ["git", "rev-parse", f"{Q}:compiler/meshc/tests/fixtures/bind-quota-arithmetic"])
            == "475afd1f38e2c8cefdd0d7ce1c1f4d1e4ef1c4f8", "wrong original fixtures")
    inputs = R / "original-projects"
    inputs.mkdir()
    projects = {}
    laws = {"reserve_budget": "actual.law", "utc_day": "utc_day.law", "round_up": "actual.law"}
    require(sha(R / "round_up-original-mesh.toml") == "9bf617ebfcf949c5981cb0cc40e3ce42a4bbb100248d7aa9b308d24f9eef2c70",
            "historical round_up manifest changed")
    for name, lawname in laws.items():
        p = inputs / name
        (p / "laws").mkdir(parents=True)
        (p / "tests").mkdir()
        shutil.copyfile(fixtures / f"{name}.mpl", p / "ingest_quota.mpl")
        shutil.copyfile(fixtures / f"{name}.law", p / "laws" / lawname)
        test_name = "utc_day.test.mpl" if name == "utc_day" else "actual.test.mpl"
        shutil.copyfile(fixtures / f"{name}.test.mpl", p / "tests" / test_name)
        if name == "reserve_budget":
            shutil.copyfile(fixtures / "reserve_budget.toml", p / "mesh.toml")
        elif name == "round_up":
            shutil.copyfile(R / "round_up-original-mesh.toml", p / "mesh.toml")
        else:
            (p / "mesh.toml").write_text('[package]\nname = "native-law-fixture"\nversion = "0.1.0"\n')
        if name == "utc_day":
            (p / "main.mpl").write_text("fn main() do nil end\n")
        projects[name] = work / name
        shutil.copytree(p, projects[name])

    # Exact B archive and isolated target. No candidate-derived inventory.
    trusted = work / "trusted"
    trusted.mkdir()
    base_src = trusted / "source"
    base_src.mkdir()
    base_target = trusted / "target"
    base_archive = trusted / "source.tar"
    run("trusted-archive", ["git", "archive", "--format=tar", "-o", base_archive, B])
    write_json(R / "source-sha256.json", {
        "trusted_archive": sha(base_archive), "candidate_Cargo.lock": sha(ROOT / "Cargo.lock"),
    })
    run("trusted-unpack", ["tar", "-xf", base_archive, "-C", base_src])
    base_archive.unlink()
    trusted_env = env | {
        "CARGO_TARGET_DIR": str(base_target),
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER": str(base_src / "scripts/ci-x86_64-linux-gnu-clang"),
    }
    run("trusted-build", [cargo, "build", "--locked", "-p", "meshc", "--bin", "meshc"],
        cwd=base_src, env=trusted_env, seconds=3000)
    base_mesh = base_target / "debug/meshc"
    write_json(R / "trusted-build-sha256.json", {
        "Cargo.lock": sha(base_src / "Cargo.lock"), "meshc": sha(base_mesh),
        "source_commit": B,
    })
    run("trusted-compiler-version", [base_mesh, "--version"], cwd=base_src, env=trusted_env)
    base_reference = trusted_env | {"MESH_VERIFY_Z3": str(z3), "MESH_VERIFY_LEAN": str(lean)}
    invdir = R / "trusted-inventories"
    invdir.mkdir()
    inventories = {}
    expected_digests = {
        "reserve_budget": "f248e4a2456d3a06854eeb1dba3efdeaab22138d60946e6a0cb558f50a63a0f4",
        "round_up": "8caa4e07e57b2a1b38a2d92f62f0b82011d76910a44a2ba9a7102cfd6dd42622",
    }
    for name, path in {**{k: base_src / v for k, v in policies.items()}, **projects}.items():
        stdout, _ = run("trusted-inventory-" + name,
                        [base_mesh, "verify", path, "--backend", "reference", "--list", "--json"],
                        env=base_reference)
        inventories[name] = invdir / f"{name}.json"
        shutil.copyfile(stdout, inventories[name])
        if name in projects:
            digest = only_law(json.loads(stdout.read_bytes()))["requirement_digest"]
            require(re.fullmatch(r"[a-f0-9]{64}", digest) is not None, "invalid trusted requirement digest")
            if name in expected_digests:
                require(digest == expected_digests[name], f"historical requirement changed: {name}")
            expected_digests[name] = digest
    # Stronger than the PR-only changed-tree check: execute trusted reference
    # preservation even though both policy trees were proven exactly unchanged.
    for name, path in policies.items():
        cmd = [base_mesh, "verify", ROOT / path, "--backend", "reference", "--preserve", inventories[name]]
        if name == "sort":
            cmd.append("--verdict")
        run("trusted-reference-preserve-" + name, cmd, env=base_reference, seconds=600)
    write_json(R / "trusted-quota-requirements.json", expected_digests)
    shutil.rmtree(trusted)  # disposable trusted build only; receipts are outside it
    run("disk-after-trusted", ["df", "-h", ROOT, TEMP])

    # One reusable candidate target, generated from the exact detached Q.
    target = work / "candidate-target"
    native = env | {"CARGO_TARGET_DIR": str(target)}
    ref = native | {"MESH_VERIFY_Z3": str(z3), "MESH_VERIFY_LEAN": str(lean)}
    for name, cmd in (
        ("candidate-compiler-build", [cargo, "build", "--locked", "-p", "meshc", "--bin", "meshc"]),
        ("candidate-runtime-build", [cargo, "build", "--locked", "-p", "mesh-rt", "-p", "mesh-test-rt"]),
        ("candidate-replay-build", [cargo, "build", "--locked", "-p", "mesh-verify-core", "--bin", "mesh-proof-replay"]),
    ):
        run(name, cmd, env=native, seconds=3000 if name == "candidate-compiler-build" else 900)
    mesh, replay = target / "debug/meshc", target / "debug/mesh-proof-replay"
    runtime = [target / "debug/libmesh_rt.a", target / "debug/libmesh_test_rt.a"]
    run("candidate-source-version", ["sh", "scripts/verify-meshc-source-version.sh", mesh], env=native)
    write_json(R / "candidate-initial-binaries.json", {str(p): sha(p) for p in [mesh, replay, *runtime]})
    for name, path in policies.items():
        cmd = [mesh, "verify", ROOT / path, "--preserve", inventories[name], "--json"]
        if name == "sort":
            cmd.append("--verdict")
        data, _ = report("candidate-default-preserve-" + name, cmd, env=native, seconds=600)
        preserved(data)
        require(data["laws"] and all(law["status"] == "verified" for law in data["laws"]), "policy proof not verified")

    factor = R / "factoring"
    divmod = R / "divmod"
    factor.mkdir()
    divmod.mkdir()
    core_out, core_err = run("core-full", [cargo, "test", "--locked", "-p", "mesh-verify-core", "--",
                                          "--nocapture", "--test-threads=1"],
                             env=native | {"MESH_FACTORING_RECEIPT_DIR": str(factor),
                                           "MESH_DIVMOD_CHECKPOINT_RECEIPT_DIR": str(divmod)}, seconds=1800)
    record_test_binaries("core", core_err, target)
    passed_tests(core_out, [
        "exact_bind_reserve_budget_model_and_detached_replay",
        "exact_bind_reserve_budget_false_boundary_has_concrete_witness",
        "versioned_factored_bound_replay_preserves_identity_and_rejects_forged_modes",
        "exact_bind_round_up_model_checkpoint_and_independent_replay",
        "structural_identity_checks_duplicate_guards_and_active_polarity",
        "malformed_and_unmodeled_arithmetic_is_not_admitted",
        "exact_positivity_nonwrap_and_both_root_definedness_are_required",
        "forged_omitted_definedness_premises_or_inactive_branch_fails_both_replays",
        "false_result_stale_model_and_forged_plan_or_certificate_refuse",
        "single_aggregate_construction_budget_and_limits_fail_closed",
    ])
    reference_out, reference_err = run("all-ignored-core-reference",
        [cargo, "test", "--locked", "-p", "mesh-verify-core", "--test", "scalar_reference", "--",
         "--ignored", "--nocapture", "--test-threads=1"], env=ref, seconds=900)
    record_test_binaries("reference", reference_err, target)
    require("3 passed; 0 failed; 0 ignored" in reference_out.read_text(), "ignored core reference count changed")
    passed_tests(reference_out, [
        "pinned_z3_exact_reserve_budget_and_false_boundary",
        "pinned_z3_undefined_equal_roots_are_not_equivalent",
        "pinned_z3_fixed_scalar_reference",
    ])
    for name, args, testenv, names in (
        ("native-quota-e2e", ["--test", "e2e_native_verification", "bind_"], native, [
            "bind_quota_templates_are_outside_trusted_policy_discovery",
            "native_bind_reserve_budget_exact_factored_law_and_project_replay",
            "native_bind_utc_day_exact_law_and_definedness_replay",
            "native_bind_round_up_exact_law_admits_arithmetic_but_does_not_waive_budget",
        ]),
        ("reference-quota-e2e", ["--test", "e2e_laws", "reference_bind_"], ref, [
            "reference_bind_reserve_budget_exact_and_false_boundary",
            "reference_bind_utc_day_and_guarded_undefinedness",
        ]),
    ):
        options = ["--nocapture", "--test-threads=1"]
        a, b = run(name, [cargo, "test", "--locked", "-p", "meshc", *args, "--", *options],
                   env=testenv, seconds=1500)
        passed_tests(a, names)
        record_test_binaries(name, b, target)

    cli_binaries = {str(p): sha(p) for p in [mesh, replay, *runtime]}
    write_json(R / "candidate-cli-binaries.json", cli_binaries)
    run("candidate-cli-source-version", ["sh", "scripts/verify-meshc-source-version.sh", mesh], env=native)

    # Check emitted model-level receipts, not merely a successful cargo exit.
    detached = factor / "reserve_budget-model-v3.mesh-proof.json"
    d = artifact(detached)
    digest = expected_digests["reserve_budget"]
    require(d["format"] == "mesh-native-replay" and d["evidence_version"] == d["verifier_version"] == 3
            and d["bindings"] is None and d["requirement"]["requirement_digest"] == digest, "wrong detached v3 evidence")
    require(f"sha256={sha(detached)}" in core_out.read_text(), "detached hash not attributed to test")
    checkpoint = divmod / "round_up-model-checkpoint-v1.json"
    original_model = divmod / "round_up-original-model.json"
    c = artifact(checkpoint)
    artifact(original_model)
    require(c["format"] == "mesh-scalar-adjacent-divmod-checkpoint" and c["version"] == 1,
            "wrong adjacent checkpoint")
    core_text = core_out.read_text() + core_err.read_text()
    require(f"original_model_sha256={sha(original_model)} checkpoint_sha256={sha(checkpoint)}" in core_text
            and f"digest={c['original_model_digest']}" in core_text, "checkpoint not attributed to executed model check")
    for independent in (False, True):
        mode = "independent" if independent else "primary"
        verdict = ["--verdict"] if independent else []
        for tool, cmd in (
            ("standalone", [replay, detached, *verdict]),
            ("meshc-detached", [mesh, "replay", detached, "--json", *verdict]),
        ):
            data, _ = report(f"{tool}-{mode}", cmd, env=native)
            replay_report(data, digest, independent)
        # Detached scalar equivalence has no source-binding authority.
        _, err = run(f"reject-detached-project-{mode}",
                     [mesh, "replay", detached, "--json", *verdict, "--project", projects["reserve_budget"],
                      "--preserve", inventories["reserve_budget"]], env=native, expected=1)
        diagnostic(err, "V0302")
        # Adjacent checkpoint is not a production artifact at all.
        _, err = run(f"reject-checkpoint-standalone-{mode}", [replay, checkpoint, *verdict], env=native, expected=1)
        require("unsupported native proof artifact format" in err.read_text(), "wrong standalone checkpoint refusal")
        for project_args, suffix in (([], "detached"), (["--project", projects["round_up"],
                                                       "--preserve", inventories["round_up"]], "project")):
            _, err = run(f"reject-checkpoint-meshc-{mode}-{suffix}",
                         [mesh, "replay", checkpoint, "--json", *verdict, *project_args], env=native, expected=1)
            diagnostic(err, "V0302", "unsupported native proof artifact format")

    # Genuine compiler extraction and fresh artifacts, separate from hand-built models.
    proofs = R / "project-artifacts"
    proofs.mkdir()
    for name, project in projects.items():
        digest = expected_digests[name]
        base_inventory = inventories[name]
        data, _ = report("candidate-inventory-" + name, [mesh, "verify", project, "--list", "--json"], env=native)
        require(only_law(data)["requirement_digest"] == digest, "source requirement changed")
        emit = proofs / name
        emit.mkdir()
        cmd = [mesh, "verify", project, "--json", "--verdict", "--preserve", base_inventory, "--emit-proof", emit]
        if name == "round_up":
            data, err = report("round-up-active-unqualified", cmd, env=native, expected=1)
            law = only_law(data)
            preserved(data)
            require(law["requirement_digest"] == digest and law["status"] == "unverified"
                    and "scalar decision BDD nodes limit exceeded (500000)" in law["reason"] and "assurance" not in law,
                    "round_up must remain unqualified")
            diagnostic(err, "V0002")
            require(not list(emit.iterdir()), "unexpected round_up production proof")
            # Behavior only, in a separate project; active original law is preserved.
            behavior = work / "round-up-behavior"
            shutil.copytree(inputs / name, behavior, ignore=shutil.ignore_patterns("laws"))
            (behavior / "laws").mkdir()  # preserve manifest root, behavior-only copy
            compiled_behavior("round-up-compiled-behavior", mesh, behavior, native,
                              "actual production arithmetic at boundary")
            continue
        data, _ = report("native-verdict-" + name, cmd, env=native, seconds=600)
        law = only_law(data)
        preserved(data)
        require(law["requirement_digest"] == digest and law["status"] == "verified"
                and law["backend"] == "native" and law["assurance"] == "native_second_checker",
                "native independent proof failed")
        paths = list(emit.glob("*.mesh-proof.json"))
        require(len(paths) == 1 and len(list(emit.iterdir())) == 1, "expected one project-bound artifact")
        path = paths[0]
        p = artifact(path)
        require(p["format"] == "mesh-native-replay" and p["bindings"] is not None
                and p["requirement"]["requirement_digest"] == digest, "missing checked project binding")
        if name == "reserve_budget":
            require(p["evidence_version"] == p["verifier_version"] == 3
                    and p["evidence_kind"] == "scalar-bdd-factored-equivalence", "wrong reserve evidence mode")
        for independent in (False, True):
            mode = "independent" if independent else "primary"
            verdict = ["--verdict"] if independent else []
            data, _ = report(f"{name}-project-replay-{mode}", [mesh, "replay", path, "--json", *verdict,
                             "--project", project, "--preserve", base_inventory], env=native, seconds=600)
            replay_report(data, digest, independent, project=True)
            data, _ = report(f"{name}-standalone-replay-{mode}", [replay, path, *verdict], env=native)
            replay_report(data, digest, independent)
        compiled_behavior("compiled-behavior-" + name, mesh, project, native,
                          "actual production arithmetic at boundary" if name == "reserve_budget"
                          else "quota UTC day uses signed truncation toward zero")
        data, _ = report("explicit-reference-" + name, [mesh, "verify", project, "--backend", "reference",
                         "--json", "--preserve", base_inventory], env=ref, seconds=600)
        preserved(data)
        require(only_law(data)["status"] == "verified" and only_law(data)["requirement_digest"] == digest,
                "reference differential failed")
        # Exact original law in a separate mutated implementation project.
        bad = work / (name + "-negative")
        shutil.copytree(inputs / name, bad)
        source = bad / "ingest_quota.mpl"
        before, after = (("used > limit - bytes", "used >= limit - bytes") if name == "reserve_budget"
                         else ("86_400_000", "0"))
        text = source.read_text()
        require(text.count(before) == 1, "negative control drift")
        source.write_text(text.replace(before, after))
        shutil.copytree(bad, R / (name + "-negative-input"))
        _, err = run("stale-project-replay-" + name, [mesh, "replay", path, "--json", "--verdict",
                     "--project", bad, "--preserve", base_inventory], env=native, expected=1)
        diagnostic(err, "V0302")
        data, err = report("native-negative-" + name, [mesh, "verify", bad, "--json", "--verdict",
                           "--preserve", base_inventory], env=native, expected=1)
        preserved(data)
        law = only_law(data)
        require(law["requirement_digest"] == digest, "negative control changed requirement")
        if name == "reserve_budget":
            diagnostic(err, "V0001")
            i = law["inputs"]
            require(law["status"] == "falsified" and min(i["limit"], i["used"], i["bytes"]) >= 0
                    and i["limit"] == i["used"] + i["bytes"]
                    and law["actual"] == -1 and law["expected"] == i["limit"], "wrong boundary witness")
        else:
            diagnostic(err, "V0002")
            require(law["status"] == "unverified" and "division or remainder by zero" in law["reason"],
                    "undefined root incorrectly admitted")

    run("final-source-version", ["sh", "scripts/verify-meshc-source-version.sh", mesh], env=native)
    final_binaries = {str(p): sha(p) for p in [mesh, replay, *runtime]}
    write_json(R / "candidate-final-binaries.json", final_binaries)
    require(final_binaries == cli_binaries, "CLI or runtime identity changed during explicit receipts")
    require(not out("final-source-status", ["git", "status", "--porcelain"]), "reviewed source changed")
    require(out("final-source-head", ["git", "rev-parse", "HEAD"]) == Q, "reviewed head changed")
    write_json(R / "supplement-result.json", {
        "status": "supplement_passed", "source": Q, "trusted_base": B,
        "diagnostic": os.environ["GITHUB_SHA"], "round_up": "active_unqualified",
        "checkpoint": "detached_model_only", "authoritative_workflow_required_separately": True,
    })


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        write_json(R / "supplement-failure.json", {"status": "failed", "reason": str(error), "at": now(), "commands_started": counter})
        raise
