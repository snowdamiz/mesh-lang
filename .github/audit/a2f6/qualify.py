"""Hosted-only, fixed-input supplemental qualification for #121."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import statistics
import subprocess
import time

PARENT = "bff5fc60ada7400c46da8dc996a519f8d8e90e94"
CANDIDATE = "5298ef65e338c2c56869d1792763bf391f057880"
TREES = {
    PARENT: "b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1",
    CANDIDATE: "572dcdbf568a5cecda302128020365342d92ebb3",
}
BRANCH = "refs/heads/audit/hosted-a2f6-qualification-carrier-bff5"
ARTIFACTS = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")
BUILD_GRAPHS = {
    "combined": ("meshc", "mesh-rt", "mesh-test-rt"),
    "standalone": ("mesh-rt", "mesh-test-rt"),
}
RUNTIME_OVERRIDES = {
    "MESH_RT_LIB_PATH": "libmesh_rt.a",
    "MESH_TEST_RT_LIB_PATH": "libmesh_test_rt.a",
}
TEST_DELTAS = {
    b"compiler/meshc/tests/e2e.rs",
    b"compiler/meshc/tests/e2e_language_fixes.rs",
}

ADDED = (
    "family6_option_result_combinators_try_early_return_and_json_panic",
    "family6_try_and_return_type_rejections",
    "family6_list_access_flatten_and_iterator_demand",
    "family6_float_thresholds_and_checked_arithmetic_boundaries",
    "family6_unicode_strings_atom_inspection_and_tuple_bounds",
)
CROSS_MODULE = "e2e_family6_cross_module_generic_tuple_and_computed_index"
BOOT = (
    ("mesh-verify-core", "scalar_reference", "fixed_scalar_examples"),
    ("meshc", "e2e_native_verification", "native_scalar_model_matches_compiled_machine_arithmetic"),
    ("meshc", "e2e_scalar_audit", "native_scalar_laws_and_every_reported_witness_agree_with_compiled_results"),
)
CONTROLS = (
    ("mesh-typeck", "edge_cases", "duplicate_clause_and_closure_parameters_are_rejected"),
    ("meshc", "e2e_language_fixes", "duplicate_parameters_are_rejected_across_clauses_and_closures"),
    ("meshc", "e2e_codegen_edges", "short_circuit_return_break_and_continue_only_when_taken"),
    ("meshc", "e2e_codegen_edges", "short_circuit_skips_diverging_rhs"),
    ("meshc", "e2e_language_fixes", "invalid_top_level_let_and_for_patterns_report_e0054"),
    ("meshc", "e2e_language_fixes", "invalid_map_entry_binders_report_e0054"),
    ("meshc", "e2e_language_fixes", "valid_map_entry_binders_bind_values_at_both_optimization_levels"),
    ("meshc", "e2e_language_fixes", "lowercase_qualified_binding_patterns_report_p0002"),
    ("meshc", "e2e_language_fixes", "uppercase_qualified_binding_patterns_preserve_existing_grammar"),
    ("meshc", "e2e_language_fixes", "valid_top_level_let_and_for_patterns_still_bind_values"),
    ("meshc", "e2e_language_fixes", "identifier_headed_parameter_patterns_execute"),
    ("meshc", "e2e", "e2e_atoms"),
    ("meshc", "e2e", "e2e_try_result_ok_path"),
    ("meshc", "e2e", "e2e_utf8_byte_length"),
    ("meshc", "e2e", "e2e_bytes_compare_by_content"),
    ("meshc", "e2e", "e2e_optimization_levels"),
    ("meshc", "e2e_performance", "e2e_performance"),
)
FIXTURES = {
    "numbers": (
        "75eaa9c4748f127fc254e42e08329b4921707e417e418b71e54ac9ad8c212b1f",
        "8c7f5988564961328598612ceb5ad15b09506ddd30a3b3c8e2e5b9a20d3a6d42",
    ),
    "collections": (
        "05cd7fff5ccd81f2760e34c85c300f118e52ad31710af5fa75cd4320c04e9e0c",
        "744febe1a48675b9b67e6e4c61f8815be1a1f705745945ee381e3778b3e85114",
    ),
}

ROOT = Path(os.environ["GITHUB_WORKSPACE"])
TEMP = Path(os.environ["RUNNER_TEMP"])
CARRIER = ROOT / "carrier"
ROOTS = {"parent": ROOT / "parent", "candidate": ROOT / "candidate"}
SCRATCH = TEMP / "a2f6-scratch"
EVIDENCE = TEMP / "a2f6-evidence"
TARGETS = {side: SCRATCH / (side + "-target") for side in ROOTS}
PINS = {side: SCRATCH / (side + "-pins") / "debug" for side in ROOTS}
ENV = os.environ.copy()
COMMANDS = []
COUNTS = {}


def require(condition, explanation):
    if not condition:
        raise RuntimeError(explanation)


def note(name, data):
    require(re.fullmatch(r"[A-Za-z0-9_.-]+", name) and name not in (".", ".."),
            "unsafe evidence filename")
    (EVIDENCE / name).write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")


def sha_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha_file(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def side_env(side):
    return {
        "CARGO_TARGET_DIR": str(TARGETS[side]),
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER":
            str(ROOTS[side] / "scripts/ci-x86_64-linux-gnu-clang"),
        "CARGO_NET_OFFLINE": "true",
    }


def runtime_env(side):
    return {variable: str(PINS[side] / archive)
            for variable, archive in RUNTIME_OVERRIDES.items()}


def run(label, argv, cwd, *, timeout=900, side=None, extra=None):
    require(re.fullmatch(r"[A-Za-z0-9_-]+", label), "unsafe command evidence label")
    argv = [str(arg) for arg in argv]
    overrides = side_env(side) if side else {}
    overrides.update(extra or {})
    env = ENV | overrides
    print(f"::group::{label}", flush=True)
    started_utc = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    start = time.monotonic()
    timed_out = False
    try:
        with subprocess.Popen(
            argv, cwd=cwd, env=env, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, start_new_session=True,
        ) as process:
            try:
                out, err = process.communicate(timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                os.killpg(process.pid, signal.SIGKILL)
                out, err = process.communicate()
            status = process.returncode
    except OSError as error:
        out, err, status = b"", str(error).encode(), None
    elapsed = time.monotonic() - start
    (EVIDENCE / f"{label}.stdout.txt").write_bytes(out)
    (EVIDENCE / f"{label}.stderr.txt").write_bytes(err)
    record = {
        "argv": argv, "cwd": str(cwd), "side": side, "environment_overrides": overrides,
        "started_utc": started_utc, "elapsed_s": elapsed, "timeout_s": timeout,
        "timed_out": timed_out, "exit_code": status,
        "stdout_sha256": sha_bytes(out), "stderr_sha256": sha_bytes(err),
    }
    note(f"{label}.json", record)
    COMMANDS.append(label)
    print(f"exit={status}, timed_out={timed_out}, elapsed={elapsed:.3f}s", flush=True)
    if status != 0 or timed_out:
        print(err.decode(errors="replace")[-8000:], flush=True)
    print("::endgroup::", flush=True)
    require(status == 0 and not timed_out, f"{label} failed; see command evidence")
    return out, err, elapsed


def git(side, label, *args):
    return run(label, ["git", *args], ROOTS[side], timeout=60, side=side)[0]


def verify_checkout(side, commit, phase):
    require(git(side, f"{phase}-{side}-head", "rev-parse", "HEAD").strip().decode() == commit,
            f"{side}: wrong commit")
    require(git(side, f"{phase}-{side}-tree", "rev-parse", "HEAD^{tree}").strip().decode() == TREES[commit],
            f"{side}: wrong tree")
    require(not git(side, f"{phase}-{side}-status", "status", "--porcelain"),
            f"{side}: checkout not clean")


def manifest(side):
    # Compare the entire tracked compiler tree (except the two reviewed test
    # deltas), lock/manifest, Cargo config and vendored source identities.
    raw = git(side, f"{side}-locked-source-tree", "ls-tree", "-r", "-z", "HEAD", "--",
              "compiler", "Cargo.toml", "Cargo.lock", ".cargo", "third_party")
    return {row.split(b"\t", 1)[1]: row.split(b"\t", 1)[0]
            for row in raw.split(b"\0") if row and row.split(b"\t", 1)[1] not in TEST_DELTAS}


def artifacts(directory):
    return {name: sha_file(directory / name) for name in ARTIFACTS}


def build(side, graph, lock_hash):
    packages = BUILD_GRAPHS[graph]
    run(f"{side}-{graph}-build", ["cargo", "build", "--locked", "--offline",
         *(arg for package in packages for arg in ("-p", package))], ROOTS[side],
        timeout=1800, side=side)
    result = artifacts(TARGETS[side] / "debug")
    actual_lock = sha_file(ROOTS[side] / "Cargo.lock")
    note(f"{side}-{graph}-profile.json", {
        "packages": packages, "artifact_sha256": result, "cargo_lock_sha256": actual_lock,
    })
    require(actual_lock == lock_hash, f"{side}: {graph} build changed Cargo.lock")
    return result


def source_version(side, phase, directory):
    run(f"{phase}-{side}-source-version", ["sh", "scripts/verify-meshc-source-version.sh",
         directory / "meshc"], ROOTS[side], side=side, timeout=60)


def pin_mode(name):
    return 0o555 if name == "meshc" else 0o444


def verify_pins(side, expected, phase):
    directory = PINS[side]
    actual = artifacts(directory)
    modes = {name: (directory / name).stat().st_mode & 0o777 for name in ARTIFACTS}
    note(f"{side}-{phase}-pins.json", {
        "artifact_sha256": actual, "modes": modes, "directory": str(directory),
        "runtime_environment": runtime_env(side),
    })
    require(actual == expected and modes == {name: pin_mode(name) for name in ARTIFACTS},
            f"{side}: {phase} pinned artifacts changed")


def build_and_pin(side, lock_hash):
    combined = build(side, "combined", lock_hash)
    source_version(side, "combined", TARGETS[side] / "debug")
    # The e2e helper builds these two runtime packages without meshc.
    # Match that graph on both sides and keep its archives warm for the tests.
    standalone = build(side, "standalone", lock_hash)
    require(standalone["meshc"] == combined["meshc"], f"{side}: standalone build changed meshc")
    PINS[side].mkdir(parents=True)
    for name in ARTIFACTS:
        pinned = PINS[side] / name
        shutil.copy2(TARGETS[side] / "debug" / name, pinned)
        pinned.chmod(pin_mode(name))
    verify_pins(side, standalone, "initial")
    source_version(side, "pinned", PINS[side])
    return standalone


def verify_count(label, out, names):
    count = len(names)
    running = re.findall(rb"(?m)^running (\d+) tests?\s*$", out)
    passed = re.findall(rb"(?m)^test (.+) \.\.\. ok\s*$", out)
    results = re.findall(
        rb"(?m)^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured;",
        out,
    )
    require(running == [str(count).encode()] and
            results == [(str(count).encode(), b"0", b"0", b"0")] and
            sorted(passed) == sorted(name.encode() for name in names),
            f"{label}: expected {count} actual passes and no failures or ignores")
    COUNTS[label] = count
    note("test-counts.json", COUNTS)
    print(f"{label}: {count} passed; zero failed or ignored", flush=True)


def exact(group, package, target, name):
    label = f"{group}-{name}"
    out, _, _ = run(label, ["cargo", "test", "--locked", "--offline", "-p", package,
                           "--test", target, name, "--", "--exact", "--test-threads", "1"],
                    ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"))
    verify_count(label, out, (name,))


def prepare_warm_binary(target):
    out, _, _ = run(f"warm-setup-{target}",
                    ["cargo", "test", "--locked", "--offline", "-p", "meshc",
                     "--test", target, "--no-run", "--message-format=json"],
                    ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"))
    messages = [json.loads(line) for line in out.splitlines()]
    matches = [Path(msg["executable"]).resolve() for msg in messages
               if msg.get("reason") == "compiler-artifact" and msg.get("executable")
               and msg["target"]["name"] == target and msg["target"]["kind"] == ["test"]]
    require(len(matches) == 1 and matches[0].is_file() and
            matches[0].parent == TARGETS["candidate"] / "debug/deps",
            f"{target}: no unique exact warmed test executable")
    return matches[0]


def warm_added():
    binaries = {target: prepare_warm_binary(target) for target in ("e2e_language_fixes", "e2e")}
    out, _, _ = run("warm-list-family6",
                    [binaries["e2e_language_fixes"], "family6_", "--list"],
                    ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"),
                    timeout=30)
    listed = re.findall(rb"(?m)^(.+): test$", out)
    require(set(listed) == {name.encode() for name in ADDED} and len(listed) == len(ADDED),
            "warm family6 filter is not exactly the five approved tests")
    note("warm-binaries.json", {key: {"path": str(path), "sha256": sha_file(path)}
                                for key, path in binaries.items()})
    start = time.monotonic()
    try:
        for target, name, names, flags in (
            ("e2e_language_fixes", "family6_", ADDED, []),
            ("e2e", CROSS_MODULE, (CROSS_MODULE,), ["--exact"]),
        ):
            label = f"warm-{target}"
            remaining = 60 - (time.monotonic() - start)
            require(remaining > 0, "warm budget exhausted")
            out, _, _ = run(label, [binaries[target], name, *flags, "--test-threads", "1"],
                            ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"),
                            timeout=remaining)
            verify_count(label, out, names)
        require(time.monotonic() - start <= 60, "warm added-test aggregate exceeded 60 seconds")
    finally:
        elapsed = time.monotonic() - start
        passes = sum(COUNTS.get(f"warm-{target}", 0) for target in binaries)
        note("warm-budget.json", {"elapsed_s": elapsed, "budget_s": 60, "passes": passes,
                                  "passed": passes == 6 and elapsed <= 60})
    require(elapsed <= 60, "warm added-test aggregate exceeded 60 seconds")


def verified_fixtures():
    directory = CARRIER / ".github/audit/a2f6/fixtures"
    source = (ROOTS["candidate"] / "compiler/meshc/tests/e2e_language_fixes.rs").read_bytes()
    fixtures = {}
    for name, (source_hash, oracle_hash) in FIXTURES.items():
        program = (directory / name / "main.mpl").read_bytes()
        expected = (directory / name / "expected.txt").read_bytes()
        require(sha_bytes(program) == source_hash and program in source,
                f"{name}: previous reviewed source not byte-identical to candidate literal")
        require(sha_bytes(expected) == oracle_hash, f"{name}: prior independent oracle changed")
        fixtures[name] = (program, expected)
    note("fixture-sha256.json", {key: {"source": sha_bytes(src), "expected_stdout": sha_bytes(exp)}
                                 for key, (src, exp) in fixtures.items()})
    return fixtures


def matched_o0(fixtures, pinned_hashes):
    samples = []
    for round_no, sides in enumerate(
        (("parent", "candidate"), ("candidate", "parent"), ("parent", "candidate")), start=1
    ):
        for side in sides:
            for name, (program, expected) in fixtures.items():
                label = f"o0-{round_no}-{side}-{name}"
                project = SCRATCH / "projects" / label
                project.mkdir(parents=True)
                (project / "main.mpl").write_bytes(program)
                binary = project / "program"
                _, _, build_time = run(
                    label + "-build", [PINS[side] / "meshc", "build", project,
                                       "--no-color", "--opt-level", "0", "-o", binary],
                    ROOTS[side], side=side, extra=runtime_env(side), timeout=60,
                )
                out, err, run_time = run(label + "-run", [binary], ROOTS[side], side=side,
                                         extra=runtime_env(side), timeout=60)
                require(out == expected and not err,
                        f"{label}: actual output differs from prior oracle or stderr is nonempty")
                samples.append({"round": round_no, "side": side, "workload": name,
                                "opt_level": 0, "build_s": build_time, "run_s": run_time,
                                "total_s": build_time + run_time, "stdout_sha256": sha_bytes(out),
                                "runtime_graph": "standalone", "runtime_environment": runtime_env(side),
                                "artifact_sha256": pinned_hashes[side]})
                note("matched-o0-samples.json", samples)
    summary = {}
    for name in fixtures:
        for side in ROOTS:
            values = [s["total_s"] for s in samples if s["side"] == side and s["workload"] == name]
            require(len(values) == 3, f"{side}/{name}: incomplete successful matched samples")
            summary[f"{side}/{name}"] = {"success_count": 3, "samples_s": values,
                                         "median_s": statistics.median(values),
                                         "range_s": [min(values), max(values)]}
    note("matched-o0-summary.json", summary)


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
            os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64" and
            os.environ.get("GITHUB_EVENT_NAME") == "push" and
            os.environ.get("GITHUB_REF") == BRANCH,
            "this carrier is restricted to its named GitHub-hosted push")
    SCRATCH.mkdir()
    (SCRATCH / "cargo").mkdir()
    (SCRATCH / "tmp").mkdir()
    ENV.update(CARGO_HOME=str(SCRATCH / "cargo"), TMPDIR=str(SCRATCH / "tmp"))
    for checker in ("z3", "lean", "leanexport", "con-leche", "lake", "elan"):
        require(shutil.which(checker) is None, f"external checker on PATH: {checker}")
    for variable in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND"):
        require(variable not in ENV, f"external checker/backend setting: {variable}")
    for variable in RUNTIME_OVERRIDES:
        require(variable not in ENV, f"unexpected initial runtime override: {variable}")
    # The nested runtime build in test_artifacts.rs drops these settings.
    # Reject them up front so its build profile agrees with the explicit warm-up.
    for variable in ENV:
        require(not ("RUSTFLAGS" in variable or variable.startswith("RUSTC_") or
                     "CARGO_LLVM_COV" in variable),
                f"unexpected runtime build flag setting: {variable}")
    note("environment.json", {
        "runner_environment": os.environ["RUNNER_ENVIRONMENT"], "image": os.environ.get("ImageOS"),
        "image_version": os.environ.get("ImageVersion"), "runner_arch": os.environ.get("RUNNER_ARCH"),
        "run_id": os.environ["GITHUB_RUN_ID"], "run_attempt": os.environ["GITHUB_RUN_ATTEMPT"],
        "carrier_sha": os.environ["GITHUB_SHA"], "carrier_ref": BRANCH, "parent": PARENT,
        "candidate": CANDIDATE, "checker_free": True,
        "runtime_overrides_initially_unset": sorted(RUNTIME_OVERRIDES),
        "build_environment": {k: ENV[k] for k in (
            "CARGO_HOME", "TMPDIR", "LLVM_SYS_211_PREFIX", "CARGO_BUILD_JOBS",
            "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_INCREMENTAL")},
    })
    carrier, _, _ = run("carrier-head", ["git", "rev-parse", "HEAD"], CARRIER, timeout=60)
    require(carrier.strip().decode() == os.environ["GITHUB_SHA"], "carrier SHA mismatch")
    for side, commit in (("parent", PARENT), ("candidate", CANDIDATE)):
        verify_checkout(side, commit, "initial")
    raw = git("candidate", "candidate-commit", "cat-file", "-p", "HEAD")
    parents = re.findall(rb"(?m)^parent ([0-9a-f]{40})$", raw.split(b"\n\n", 1)[0])
    require(parents == [b"dcbb91f3d9306c448ef51396faab3a6bdd3c7544", PARENT.encode()],
            "candidate does not have the reviewed exact parentage")
    git("candidate", "reviewed-diff-check", "diff", "--check", PARENT, CANDIDATE)
    parent_manifest, candidate_manifest = manifest("parent"), manifest("candidate")
    require(parent_manifest == candidate_manifest, "compiler/runtime/locked source identity differs")
    lock_hash = sha_file(ROOTS["parent"] / "Cargo.lock")
    require(lock_hash == sha_file(ROOTS["candidate"] / "Cargo.lock"), "Cargo.lock mismatch")
    note("locked-source-identity.json", {
        "identical_entries": len(parent_manifest), "cargo_lock_sha256": lock_hash,
        "manifest_sha256": sha_bytes(b"\n".join(k + b"\t" + v for k, v in sorted(parent_manifest.items()))),
        "excluded_reviewed_test_paths": sorted(p.decode() for p in TEST_DELTAS),
    })
    fixtures = verified_fixtures()
    run("host", ["uname", "-a"], CARRIER, timeout=30)
    run("disk-before", ["df", "-h", str(TEMP)], CARRIER, timeout=30)
    out, _, _ = run("rust-version", ["rustc", "-vV"], CARRIER, timeout=30)
    require(b"release: 1.99.0\n" in out and b"host: x86_64-unknown-linux-gnu\n" in out,
            "expected pinned Rust 1.99.0 Linux x86_64 toolchain")
    run("cargo-version", ["cargo", "--version"], CARRIER, timeout=30)
    run("host-cc", ["cc", "--version"], CARRIER, timeout=30)
    for tool in ("llvm-config", "clang", "ld.lld"):
        out, _, _ = run(tool.replace(".", "-") + "-version", [Path(ENV["LLVM_SYS_211_PREFIX"]) / "bin" / tool, "--version"],
                        CARRIER, timeout=30)
        require(b"21.1.8" in out, f"{tool}: wrong LLVM version")
    run("fetch-locked", ["cargo", "fetch", "--locked"], ROOTS["parent"],
        side="parent", extra={"CARGO_NET_OFFLINE": "false"}, timeout=900)
    run("candidate-fetch-offline", ["cargo", "fetch", "--locked", "--offline"],
        ROOTS["candidate"], side="candidate", timeout=120)

    parent_hashes = build_and_pin("parent", lock_hash)
    # Recover space for the candidate cold build; the parent pins are independent copies.
    shutil.rmtree(TARGETS["parent"])
    candidate_hashes = build_and_pin("candidate", lock_hash)
    for package, target, name in BOOT:
        exact("boot", package, target, name)
    for name in ADDED:
        exact("added", "meshc", "e2e_language_fixes", name)
    exact("added", "meshc", "e2e", CROSS_MODULE)
    for package, target, name in CONTROLS:
        exact("control", package, target, name)
    for topic in ("types", "strings", "collections"):
        out, err, _ = run(f"guide-{topic}", [PINS["candidate"] / "meshc", "guide", topic],
                          ROOTS["candidate"], side="candidate", timeout=60)
        banner, separator, body = out.partition(b"\n\n")
        expected = (ROOTS["candidate"] / f"tools/skill/mesh/references/{topic}.md").read_bytes()
        require(separator and b"guide (SHA-256 " in banner and body == expected and not err,
                f"embedded guide differs from exact reviewed topic: {topic}")
    run("format", ["cargo", "fmt", "--all", "--", "--check"], ROOTS["candidate"],
        side="candidate", timeout=120)
    warm_added()
    run("cpu-count", ["nproc"], CARRIER, timeout=30)
    run("load-before-o0", ["uptime"], CARRIER, timeout=30)
    matched_o0(fixtures, {"parent": parent_hashes, "candidate": candidate_hashes})
    run("load-after-o0", ["uptime"], CARRIER, timeout=30)
    run("disk-after", ["df", "-h", str(TEMP)], CARRIER, timeout=30)

    for side, commit, before in (("parent", PARENT, parent_hashes),
                                 ("candidate", CANDIDATE, candidate_hashes)):
        source_version(side, "final-pinned", PINS[side])
        verify_checkout(side, commit, "final")
        verify_pins(side, before, "final")
        actual_lock = sha_file(ROOTS[side] / "Cargo.lock")
        note(f"{side}-final-lock.json", {"cargo_lock_sha256": actual_lock})
        require(actual_lock == lock_hash, f"{side}: Cargo.lock changed")
    source_version("candidate", "final-live", TARGETS["candidate"] / "debug")
    after = artifacts(TARGETS["candidate"] / "debug")
    note("candidate-final-standalone-profile.json", {
        "packages": BUILD_GRAPHS["standalone"], "artifact_sha256": after,
    })
    require(after == candidate_hashes, "candidate: live standalone artifacts changed")
    require(sum(COUNTS.values()) == 32, "incomplete selected ordinary test counts")
    note("summary.json", {
        "status": "PASS", "parent": PARENT, "candidate": CANDIDATE,
        "boot": 3, "added": 6, "controls_including_sc5": 17,
        "warm_repeat": 6, "total_test_executions": 32, "matched_successful_o0": 12,
        "scope": "supplementary ordinary qualification only; not integration or release",
    })


if __name__ == "__main__":
    EVIDENCE.mkdir()
    try:
        main()
    except Exception as failure:
        note("summary.json", {"status": "HOLD", "reason": str(failure),
                              "parent": PARENT, "candidate": CANDIDATE,
                              "completed_test_counts": COUNTS})
        raise
    finally:
        note("commands.json", COMMANDS)
