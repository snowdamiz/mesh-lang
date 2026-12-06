"""Hosted-only, fixed-input supplemental ordinary qualification for eight A2 families."""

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

from collections import Counter
from dataclasses import asdict
import shlex

from manifest import BASE, BASE_TREE, BASE_PARENTS, BOOT, COMMON_FIXTURES, FAMILIES, LANE_CONTROLS, MESH_VERSION

FAMILY_NUMBER = int(os.environ["AUDIT_FAMILY"])
FAMILY = FAMILIES[FAMILY_NUMBER]
PARENT = BASE
CANDIDATE = FAMILY.head
TREES = {PARENT: BASE_TREE, CANDIDATE: FAMILY.tree}
BRANCH = "refs/heads/audit/hosted-a2-matrix-carrier-bff5"
ARTIFACTS = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")
BUILD_GRAPHS = {
    "combined": ("meshc", "mesh-rt", "mesh-test-rt"),
    "standalone": ("mesh-rt", "mesh-test-rt"),
}
RUNTIME_OVERRIDES = {
    "MESH_RT_LIB_PATH": "libmesh_rt.a",
    "MESH_TEST_RT_LIB_PATH": "libmesh_test_rt.a",
}

ROOT = Path(os.environ["GITHUB_WORKSPACE"])
TEMP = Path(os.environ["RUNNER_TEMP"])
CARRIER = ROOT / "carrier"
ROOTS = {"parent": ROOT / "parent", "candidate": ROOT / "candidate"}
SCRATCH = TEMP / "a2matrix-scratch"
EVIDENCE = TEMP / "a2matrix-evidence"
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


def run(label, argv, cwd, *, timeout=900, side=None, extra=None, stdin=b""):
    require(re.fullmatch(r"[A-Za-z0-9_-]+", label), "unsafe command evidence label")
    require(label not in COMMANDS, f"duplicate evidence label: {label}")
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
            argv, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, start_new_session=True,
        ) as process:
            try:
                out, err = process.communicate(input=stdin, timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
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
        "stdin_sha256": sha_bytes(stdin),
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
    raw = git(side, f"{side}-locked-source-tree", "ls-tree", "-r", "-z", "HEAD")
    excluded = {path.encode() for path in FAMILY.delta}
    return {row.split(b"\t", 1)[1]: row.split(b"\t", 1)[0]
            for row in raw.split(b"\0") if row and row.split(b"\t", 1)[1] not in excluded}


def artifacts(directory):
    return {name: sha_file(directory / name) for name in ARTIFACTS}


def build(side, graph, lock_hash, prefix=""):
    packages = BUILD_GRAPHS[graph]
    run(f"{prefix}{side}-{graph}-build", ["cargo", "build", "--locked", "--offline",
         *(arg for package in packages for arg in ("-p", package))], ROOTS[side],
        timeout=1800, side=side)
    result = artifacts(TARGETS[side] / "debug")
    actual_lock = sha_file(ROOTS[side] / "Cargo.lock")
    note(f"{prefix}{side}-{graph}-profile.json", {
        "packages": packages, "artifact_sha256": result, "cargo_lock_sha256": actual_lock,
    })
    require(actual_lock == lock_hash, f"{side}: {graph} build changed Cargo.lock")
    return result


def source_version(side, phase, directory):
    out, err, _ = run(f"{phase}-{side}-source-version", ["sh", "scripts/verify-meshc-source-version.sh",
         directory / "meshc"], ROOTS[side], side=side, timeout=60)
    commit = PARENT if side == "parent" else CANDIDATE
    require(out == f"meshc {MESH_VERSION} (git {commit})\n".encode() and not err,
            f"{side}: actual embedded package version/revision mismatch")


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
    COMBINED_PROFILES[side] = combined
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


# Each invocation uses one exact test name, never a broad suite or prefix.
HARNESSES = {}
COMBINED_PROFILES = {}
DIRECT = []
LANES = []
SAMPLES = []
SC5_NAME = "e2e_performance"


def target_args(selector):
    if selector.target == "lib":
        return ["--lib"]
    if selector.target.startswith("bin:"):
        return ["--bin", selector.target.removeprefix("bin:")]
    return ["--test", selector.target]


def key(selector):
    return (selector.package, selector.target)


def prepare_harnesses(selectors):
    for selector in selectors:
        k = key(selector)
        if k in HARNESSES:
            continue
        pkg, target = k
        label = f"prepare-{pkg}-{target.replace(':', '-')}"
        out, _, _ = run(label, ["cargo", "test", "--locked", "--offline", "-p", pkg,
                               *target_args(selector), "--no-run", "--message-format=json"],
                        ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"),
                        timeout=1800)
        target_name = (pkg.replace("-", "_") if target == "lib" else
                       target.removeprefix("bin:"))
        matches = [Path(msg["executable"]).resolve()
                   for msg in map(json.loads, out.splitlines())
                   if msg.get("reason") == "compiler-artifact" and msg.get("executable")
                   and msg["target"]["name"] == target_name
                   and msg["profile"]["test"]]
        require(len(matches) == 1 and matches[0].is_file()
                and matches[0].parent == TARGETS["candidate"] / "debug/deps",
                f"{k}: no unique named test harness")
        HARNESSES[k] = (matches[0], sha_file(matches[0]))
    record_harnesses("prepared")


def record_harnesses(phase):
    result = {}
    for (pkg, target), (path, expected) in HARNESSES.items():
        actual = sha_file(path)
        require(actual == expected, f"test harness changed: {pkg}/{target}")
        result[f"{pkg}/{target}"] = {"path": str(path), "sha256": actual}
    note(f"{phase}-harnesses.json", result)


def exact(group, selector, timeout=900):
    label = f"{group}-{selector.package}-{selector.target}-{selector.name}".replace(":", "-")
    binary, expected = HARNESSES[key(selector)]
    require(sha_file(binary) == expected, f"{label}: harness identity changed")
    out, _, _ = run(label, [binary, selector.name, "--exact", "--test-threads", "1"],
                    ROOTS["candidate"] / "compiler" / selector.package, side="candidate",
                    extra=runtime_env("candidate"), timeout=timeout)
    verify_count(label, out, (selector.name,))


def warm_added():
    start = time.monotonic()
    prefix = "warm-"
    try:
        for selector in FAMILY.added:
            remaining = 60 - (time.monotonic() - start)
            require(remaining > 0, "warm budget exhausted")
            exact("warm", selector, timeout=remaining)
    finally:
        elapsed = time.monotonic() - start
        passed = sum(count for label, count in COUNTS.items() if label.startswith(prefix))
        note("warm-budget.json", {"elapsed_s": elapsed, "budget_s": 60,
                                  "actual_passes": passed, "required": len(FAMILY.added),
                                  "passed": passed == len(FAMILY.added) and elapsed <= 60})
    require(elapsed <= 60, "warm added-test aggregate exceeded 60 seconds")


def local_path(root, name):
    require(re.fullmatch(r"[a-zA-Z0-9_.-]+(?:/[a-zA-Z0-9_.-]+)*", name)
            and not any(p in (".", "..") for p in name.split("/")), "invalid fixed fixture path")
    return root / name


def fixture_dir(fixture):
    folder = "common" if fixture in COMMON_FIXTURES else f"f{FAMILY_NUMBER}"
    return CARRIER / ".github/audit/a2matrix/fixtures" / folder / fixture.name


def verified_fixtures():
    for fixture in (*FAMILY.fixtures, *COMMON_FIXTURES):
        directory = fixture_dir(fixture)
        require(sha_file(directory / "expected.txt") == fixture.expected_sha,
                f"{fixture.name}: prior oracle bytes changed")
        for name, expected, source_path in fixture.files:
            src = local_path(directory / "project", name)
            require(sha_file(src) == expected, f"{fixture.name}/{name}: input hash differs")
            if source_path:
                for side in ROOTS:
                    require(sha_file(local_path(ROOTS[side], source_path)) == expected,
                            f"{side}/{source_path}: unchanged committed fixture differs")
    note("fixed-manifest.json", {"family": FAMILY_NUMBER, "base": BASE,
                                 "base_tree": BASE_TREE, "mesh_version": MESH_VERSION,
                                 "review": asdict(FAMILY),
                                 "boot": [asdict(s) for s in BOOT],
                                 "common_fixtures": [asdict(f) for f in COMMON_FIXTURES]})


def output_matches(fixture, out, expected):
    # Two finite actor cases have intentionally nondeterministic IDs/order.
    # Check their independent semantic oracle, never compare to one observed run.
    if fixture.kind == "exact":
        return out == expected
    if fixture.kind == "typed":
        match = re.fullmatch(rb"<0\.(\d+)> <0\.(\d+)> true true\nfirst=42\nsecond=10\n", out)
        return bool(match and int(match[1]) > 0 and int(match[2]) > 0
                    and int(match[1]) != int(match[2]))
    if fixture.kind == "fifo":
        if not re.fullmatch(rb"\d+ \d+ \d+ \d+\n", out):
            return False
        a = list(map(int, out.split()))
        return sorted(a) == [1, 2, 10, 20] and a.index(1) < a.index(2) and a.index(10) < a.index(20)
    if fixture.kind == "unordered-lines":
        return out.endswith(b"\n") and Counter(out.splitlines()) == Counter(expected.splitlines())
    raise RuntimeError(f"unknown oracle kind {fixture.kind}")


def reflexive_requirement(listing, label):
    laws = listing["laws"]
    expected_target = {
        "package": "native-law-fixture", "module": "<logic>", "function": "reflexive",
        "arity": 1, "signature": "Prop",
    }
    require(len(laws) == 1 and laws[0]["target"] == expected_target
            and laws[0]["access"] == "theorem"
            and re.fullmatch(r"[0-9a-f]{64}", laws[0]["requirement_digest"]),
            f"{label}: expected the exact reflexive theorem requirement")
    return laws[0]


def native_verdict(label, side, project, fixture, pins, *, discovered=None):
    env = runtime_env(side) | {"MESH_VERIFY_BUILD_BACKEND": "native"}
    # Ordinary checked-in math only: no edited proof, failure fixture, or external checker.
    out, _, elapsed = run(label + "-verdict", [PINS[side] / "meshc", "verify", project,
                            "--backend", "native", "--json", "--verdict"],
                          project, side=side, extra=env, timeout=90)
    laws = json.loads(out)["laws"]
    require(len(laws) == fixture.native_laws and all(
        (law["status"], law["backend"], law["assurance"]) ==
        ("verified", "native", "native_second_checker") for law in laws),
        f"{label}: unexpected genuine mathematical verdict")
    if discovered is not None:
        require(len(laws) == 1 and laws[0]["target"] == discovered["target"]
                and laws[0]["access"] == discovered["access"]
                and laws[0]["requirement_digest"] == discovered["requirement_digest"],
                f"{label}: verdict does not match the discovered reflexive requirement")
    note(label + "-native-law-count.json", {"count": len(laws), "seconds": elapsed,
                                            "compiler_sha256": pins[side]["meshc"]})
    return elapsed


def direct(label, fixture, side, opt, pins, *, workers=None):
    root = SCRATCH / "projects" / label
    root.mkdir(parents=True)
    project = root / "project"
    shutil.copytree(fixture_dir(fixture) / "project", project)
    expected = (fixture_dir(fixture) / "expected.txt").read_bytes()
    for name, value in fixture.inputs:
        path = local_path(root, name)
        if value == "DIR":
            path.mkdir()
        else:
            require(value.startswith("hex:"), "unsupported fixed input encoding")
            path.write_bytes(bytes.fromhex(value[4:]))
    extra = runtime_env(side)
    if FAMILY_NUMBER == 9:
        extra |= {"MESH_VERIFY_BUILD_BACKEND": "native"}
    if workers is not None:
        require(FAMILY_NUMBER == 8 and workers == 1, "unapproved worker setting")
        extra |= {"MESH_SCHEDULER_MIN_WORKERS": "1", "MESH_SCHEDULER_MAX_WORKERS": "1"}
    try:
        verdict_s = None
        if fixture.native_laws:
            extra |= {"MESH_VERIFY_BUILD_BACKEND": "native"}
            discovered = None
            if fixture.name == "minimal":
                listed, _, _ = run(label + "-list", [PINS[side] / "meshc", "verify", project,
                                        "--backend", "native", "--json", "--list"],
                                    root, side=side, extra=extra, timeout=60)
                discovered = reflexive_requirement(json.loads(listed), label)
            elif fixture.name == "overlap":
                manifest_path = project / "mesh.toml"
                both = manifest_path.read_bytes()
                manifest_path.write_bytes(both.split(b"[verify]", 1)[0])
                a, _, _ = run(label + "-list-before", [PINS[side] / "meshc", "verify", project,
                                   "--backend", "native", "--json", "--list"],
                               root, side=side, extra=extra, timeout=60)
                manifest_path.write_bytes(both)
                b, _, _ = run(label + "-list-after", [PINS[side] / "meshc", "verify", project,
                                   "--backend", "native", "--json", "--list"],
                               root, side=side, extra=extra, timeout=60)
                av, bv = json.loads(a), json.loads(b)
                discovered = reflexive_requirement(av, label)
                require(av["laws"] == bv["laws"]
                        and bv["law_roots"] == ["laws", "laws/math"], f"{label}: inventory mismatch")
            verdict_s = native_verdict(label, side, project, fixture, pins, discovered=discovered)
            if fixture.name in ("minimal", "overlap"):
                row = {"label": label, "side": side, "fixture": fixture.name,
                       "kind": "legitimate-native-verdict-only", "verified_laws": fixture.native_laws,
                       "verdict_s": verdict_s, "artifact_sha256": pins[side]}
                DIRECT.append(row)
                note("direct-results.json", DIRECT)
                return row
        binary = root / "program"
        args = [PINS[side] / "meshc", "build", project, "--no-color", "--opt-level", str(opt),
                "-o", binary]
        if FAMILY_NUMBER == 9 and fixture.name == "evaluation" and opt == 0:
            args += ["--emit-llvm"]
        _, _, build_s = run(label + "-build", args, root, side=side, extra=extra, timeout=90)
        require(binary.is_file(), f"{label}: compiler did not produce program")
        binary_sha = sha_file(binary)
        if FAMILY_NUMBER == 9 and fixture.name == "evaluation" and opt == 0:
            llvm = (root / "program.ll").read_text()
            definitions = [line for line in llvm.splitlines()
                           if line.startswith(("define {} @Main__evidence(ptr", "define i64 @Main__consume({}"))]
            require(len(definitions) == 2, f"{label}: legitimate erasure signature mismatch")
            note(label + "-erasure-signatures.json", definitions)
        out, err, run_s = run(label + "-run", [binary], root, side=side, extra=extra,
                              stdin=bytes.fromhex(fixture.stdin_hex or ""), timeout=30)
        post = {name: local_path(root, name).read_bytes().hex() for name, _ in fixture.post}
        absent = {name: not local_path(root, name).exists() for name in fixture.absent}
        require(not err and output_matches(fixture, out, expected)
                and post == dict(fixture.post) and all(absent.values()),
                f"{label}: independent successful output/filesystem oracle mismatch")
        row = {"label": label, "side": side, "fixture": fixture.name, "opt_level": opt,
               "kind": "native-compile-and-run", "build_s": build_s, "run_s": run_s,
               "total_s": build_s + run_s, "verdict_s": verdict_s, "binary_sha256": binary_sha,
               "stdout_sha256": sha_bytes(out), "artifact_sha256": pins[side],
               "runtime_graph": "standalone", "runtime_environment": extra,
               "oracle": fixture.kind, "filesystem_post": post, "filesystem_absent": absent}
        DIRECT.append(row)
        note("direct-results.json", DIRECT)
        return row
    finally:
        # Raw output and exact input identities are already retained; never
        # retain generated native binaries, IR, or proof artifacts.
        shutil.rmtree(root)


def positive_fixture(label, fixture, pins):
    for side in ROOTS:
        # Discovery-only mathematical lanes have no native program oracle.
        opts = (0,) if fixture.name in ("minimal", "overlap") and fixture.native_laws else (0, 2)
        for opt in opts:
            direct(f"{label}-{fixture.name}-{side}-o{opt}", fixture, side, opt, pins)
            if FAMILY_NUMBER == 8 and fixture.name == "fifo_multi_v2":
                direct(f"{label}-{fixture.name}-{side}-o{opt}-one-worker",
                       fixture, side, opt, pins, workers=1)


def matched_o0(fixtures, pins):
    for round_no in range(FAMILY.pairs + 1):
        order = ("parent", "candidate") if round_no % 2 == 0 else ("candidate", "parent")
        for side in order:
            for name in FAMILY.perf:
                sample = direct(f"matched-{round_no}-{side}-{name}", fixtures[name], side, 0, pins)
                SAMPLES.append(sample | {"round": round_no, "warmup": round_no == 0})
                note("matched-o0-samples.json", SAMPLES)
    summary = {}
    for name in FAMILY.perf:
        for side in ROOTS:
            selected = [s for s in SAMPLES if s["side"] == side and s["fixture"] == name and not s["warmup"]]
            require(len(selected) == FAMILY.pairs, f"{side}/{name}: incomplete successful matched samples")
            values = [s["total_s"] for s in selected]
            summary[f"{side}/{name}"] = {"success_count": len(values), "samples_s": values,
                                          "median_s": statistics.median(values),
                                          "range_s": [min(values), max(values)]}
    note("matched-o0-summary.json", summary)


def guide_checks():
    for side in ROOTS:
        guide_root = ROOTS[side] / "tools/skill/mesh"
        names = ["SKILL.md", *(f"references/{p.name}" for p in (guide_root / "references").glob("*.md"))]
        h = hashlib.sha256()
        for name in sorted(names):
            body = (guide_root / name).read_bytes()
            h.update(len(name.encode()).to_bytes(8, "little"))
            h.update(name.encode())
            h.update(len(body).to_bytes(8, "little"))
            h.update(body)
        digest = h.hexdigest()
        for topic in FAMILY.guides:
            out, err, _ = run(f"guide-{side}-{topic}", [PINS[side] / "meshc", "guide", topic],
                              ROOTS[side], side=side, extra=runtime_env(side), timeout=60)
            expected = (guide_root / "references" / f"{topic}.md").read_bytes()
            require(out == f"Mesh {MESH_VERSION} guide (SHA-256 {digest})\n\n".encode() + expected
                    and not err, f"{side}: embedded guide {topic} differs")
    explain_codes = {3: ("E0073",), 4: ("E0085",), 5: ("E0035", "E0074")}
    for code in explain_codes.get(FAMILY_NUMBER, ()):
        catalog = json.loads((ROOTS["candidate"] / "website/docs/public/diagnostics.json").read_bytes())
        [entry] = [e for e in catalog["codes"] if e["code"] == code]
        guide = (ROOTS["candidate"] / "tools/skill/mesh/references/diagnostics.md").read_bytes()
        [section] = re.findall(rb"(?ms)^## " + code.encode() + rb"\n.*?(?=^## |\Z)", guide)
        require(section.endswith(f"Docs: {entry['docs_url']}\n\n".encode()),
                f"{code}: committed human catalog section has unexpected ending")
        # The catalog page inserts one separator newline between complete explains.
        expected_human = section[:-1]
        out, err, _ = run(f"explain-{code}-json",
                          [PINS["candidate"] / "meshc", "explain", code, "--json"],
                          ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"), timeout=60)
        require(not err and json.loads(out) == entry, f"{code}: catalog JSON mismatch")
        out, err, _ = run(f"explain-{code}-human",
                          [PINS["candidate"] / "meshc", "explain", code],
                          ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"), timeout=60)
        require(not err and out == expected_human,
                f"{code}: human explain differs from catalog")
    if FAMILY_NUMBER == 10:
        out, _, _ = run("repl-help-only", [PINS["candidate"] / "meshc", "repl"],
                        SCRATCH, side="candidate", extra=runtime_env("candidate"),
                        stdin=b":help\n:quit\n", timeout=30)
        require(b"Type-check and load definitions without executing the file" in out,
                "exact REPL help-only wording missing")
        for sub in ("migrate", "lsp"):
            out, _, _ = run(f"help-{sub}", [PINS["candidate"] / "meshc", sub, "--help"],
                            SCRATCH, side="candidate", extra=runtime_env("candidate"), timeout=30)
            require(f"Usage: meshc {sub}".encode() in out, f"{sub}: help mismatch")


def verify_parentage(side, expected):
    raw = git(side, f"{side}-commit", "cat-file", "-p", "HEAD")
    actual = re.findall(rb"(?m)^parent ([0-9a-f]{40})$", raw.split(b"\n\n", 1)[0])
    require(actual == [p.encode() for p in expected], f"{side}: reviewed exact parentage differs")


def install_locked_wrapper():
    cargo = shutil.which("cargo")
    require(cargo is not None, "no Rust cargo before wrapper")
    wrapper = SCRATCH / "bin"
    wrapper.mkdir()
    # The committed helper calls plain cargo build without --locked/--offline.
    # Enforce both for its standard nested build, as well as all outer tests.
    script = wrapper / "cargo"
    script.write_text("#!/bin/sh\nset -eu\n"
                      'case "${1-}" in build|test) command=$1; shift;\n'
                      'locked=false; offline=false;\n'
                      'for arg in "$@"; do case "$arg" in --locked) locked=true;; '
                      '--offline) offline=true;; esac; done\n'
                      '$locked || set -- --locked "$@"\n'
                      '$offline || set -- --offline "$@"\n'
                      f'exec {shlex.quote(cargo)} "$command" "$@";; esac\n'
                      f'exec {shlex.quote(cargo)} "$@"\n')
    script.chmod(0o555)
    ENV["PATH"] = str(wrapper) + os.pathsep + ENV["PATH"]
    note("locked-cargo-wrapper.json", {"path": str(script), "sha256": sha_file(script),
                                       "real_cargo": cargo, "source": script.read_text()})


def ensure_live_profile(lock_hash, expected, phase):
    combined = build("candidate", "combined", lock_hash, prefix=phase + "-")
    source_version("candidate", phase + "-combined", TARGETS["candidate"] / "debug")
    standalone = build("candidate", "standalone", lock_hash, prefix=phase + "-")
    require(combined == COMBINED_PROFILES["candidate"] and standalone == expected
            and combined["meshc"] == standalone["meshc"],
            f"{phase}: runtime profile or compiler identity changed")
    source_version("candidate", phase + "-standalone", TARGETS["candidate"] / "debug")


def lane_suite(lock_hash, pins):
    fixtures = {f.name: f for f in FAMILY.fixtures}
    selectors = tuple(dict.fromkeys((*BOOT, *FAMILY.added, *FAMILY.controls)))
    controls_executed = set()
    added_executed = False
    sc5 = next(s for s in FAMILY.controls if s.name == SC5_NAME)
    if FAMILY_NUMBER in (3, 4):
        # The current reviews call out catalog generation under the alternate
        # diagnostic feature graph, not a broad diagnostic test suite.
        out, _, _ = run("catalog-no-default-features",
                        ["cargo", "test", "--locked", "--offline", "-p", "mesh-diagnostics",
                         "--no-default-features", "--test", "artifacts", "generated_artifacts_match_catalog",
                         "--", "--exact", "--test-threads", "1"],
                        ROOTS["candidate"], side="candidate", extra=runtime_env("candidate"))
        verify_count("catalog-no-default-features", out, ("generated_artifacts_match_catalog",))
    prepare_harnesses(selectors)
    # Test compilation may select another Cargo feature graph. Re-establish the
    # matched standalone profile before any of the exact harnesses execute.
    ensure_live_profile(lock_hash, pins["candidate"], "after-harnesses")
    if FAMILY.lanes == 1:
        # F2-F5 current source reviews require affected refresh, not historical 10x.
        for s in BOOT:
            exact("boot-01", s)
        for fixture in FAMILY.fixtures:
            positive_fixture("positive", fixture, pins)
        LANES.append({"lane": 1, "kind": "affected-current-head", "direct_fixtures": list(fixtures)})
    else:
        # The current F7-F10 receipts require ten distinct ordinary lanes / 30
        # Boot executions. F9 has two additional exact legitimate test-only lanes.
        specs = [(fixture.name, fixture, None) for fixture in FAMILY.fixtures
                 if not (FAMILY_NUMBER == 9 and fixture.name == "sc5")]
        if FAMILY_NUMBER == 9:
            for name in ("family9_non_outer_list_match_is_an_ordinary_unsupported_verdict",
                         "family9_preservation_accepts_equivalent_proof_and_valid_addition"):
                specs.append((name, None, next(s for s in FAMILY.added if s.name == name)))
        require(len(specs) == FAMILY.lanes, "incomplete required ordinary lane schedule")
        for n, (name, fixture, selector) in enumerate(specs, 1):
            lane = f"lane-{n:02d}"
            ensure_live_profile(lock_hash, pins["candidate"], lane)
            for s in BOOT:
                exact(lane + "-boot", s)
            if fixture is not None:
                positive_fixture(lane, fixture, pins)
            else:
                exact(lane + "-ordinary-math", selector)
            lane_controls = LANE_CONTROLS.get(FAMILY_NUMBER, {}).get(n, ())
            require(all(s in FAMILY.controls and s not in controls_executed for s in lane_controls),
                    "unexpected or repeated lane control")
            for s in lane_controls:
                exact("control", s)
                controls_executed.add(s)
            if FAMILY_NUMBER == 10:
                exact(lane + "-sc5", sc5)
                if n == 10:
                    for s in FAMILY.added:
                        exact("added", s)
                    added_executed = True
            verify_pins("candidate", pins["candidate"], lane)
            require(artifacts(TARGETS["candidate"] / "debug") == pins["candidate"],
                    f"{lane}: live test-linked runtime profile changed")
            record_harnesses(lane)
            LANES.append({"lane": n, "kind": name, "fixture": fixture.name if fixture else None,
                          "exact_selector": selector.name if selector else None,
                          "controls": [asdict(s) for s in lane_controls],
                          "added_tests": len(FAMILY.added) if added_executed else 0})
            note("lanes.json", LANES)
    if FAMILY_NUMBER == 9:
        positive_fixture("sc5-comparator", fixtures["sc5"], pins)
    for fixture in COMMON_FIXTURES:
        positive_fixture("merged-positive", fixture, pins)
    if not added_executed:
        for selector in FAMILY.added:
            exact("added", selector)
    for selector in FAMILY.controls:
        if (FAMILY_NUMBER == 10 and selector == sc5) or selector in controls_executed:
            continue
        exact("control", selector)
    warm_added()
    return fixtures


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
            os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64" and
            os.environ.get("GITHUB_REPOSITORY") == "snowdamiz/mesh-lang" and
            os.environ.get("GITHUB_EVENT_NAME") == "push" and
            os.environ.get("GITHUB_REF") == BRANCH and
            os.environ.get("AUDIT_CANDIDATE") == CANDIDATE,
            "carrier restricted to its fixed GitHub-hosted push and exact matrix row")
    SCRATCH.mkdir()
    for name in ("cargo", "tmp", "home", "cache"):
        (SCRATCH / name).mkdir()
    # Rustup toolchain is installed outside the private HOME. Keep that one
    # toolchain location explicit while isolating all test/user configuration.
    rustup_home = ENV.get("RUSTUP_HOME", str(Path(ENV["HOME"]) / ".rustup"))
    ENV.update(CARGO_HOME=str(SCRATCH / "cargo"), TMPDIR=str(SCRATCH / "tmp"),
               HOME=str(SCRATCH / "home"), XDG_CACHE_HOME=str(SCRATCH / "cache"),
               RUSTUP_HOME=rustup_home, RUSTUP_TOOLCHAIN="1.99.0-x86_64-unknown-linux-gnu")
    for checker in ("z3", "lean", "leanexport", "con-leche", "lake", "elan"):
        require(shutil.which(checker, path=ENV["PATH"]) is None, f"external checker on PATH: {checker}")
    for variable in ENV:
        require(not (variable.startswith("MESH_VERIFY_") or variable in RUNTIME_OVERRIDES or
                     variable.startswith("MESH_SCHEDULER_") or variable == "MESH_BLESS" or
                     "RUSTFLAGS" in variable or variable.startswith("RUSTC_") or
                     "CARGO_LLVM_COV" in variable), f"unexpected initial override: {variable}")
    note("environment.json", {
        "family": FAMILY_NUMBER, "pr": FAMILY.pr,
        "runner_environment": os.environ["RUNNER_ENVIRONMENT"], "image": os.environ.get("ImageOS"),
        "image_version": os.environ.get("ImageVersion"), "runner_arch": os.environ.get("RUNNER_ARCH"),
        "run_id": os.environ["GITHUB_RUN_ID"], "run_attempt": os.environ["GITHUB_RUN_ATTEMPT"],
        "carrier_sha": os.environ["GITHUB_SHA"], "carrier_ref": BRANCH, "parent": PARENT,
        "candidate": CANDIDATE, "checker_free": True,
        "build_environment": {k: ENV[k] for k in (
            "CARGO_HOME", "TMPDIR", "HOME", "LLVM_SYS_211_PREFIX", "CARGO_BUILD_JOBS",
            "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_INCREMENTAL")},
    })
    carrier, _, _ = run("carrier-head", ["git", "rev-parse", "HEAD"], CARRIER, timeout=60)
    require(carrier.strip().decode() == os.environ["GITHUB_SHA"], "carrier SHA mismatch")
    for side, commit in (("parent", PARENT), ("candidate", CANDIDATE)):
        verify_checkout(side, commit, "initial")
    verify_parentage("parent", BASE_PARENTS)
    verify_parentage("candidate", (FAMILY.prior, BASE))
    git("candidate", "reviewed-diff-check", "diff", "--check", PARENT, CANDIDATE)
    actual_delta = git("candidate", "reviewed-delta", "diff", "--name-only", PARENT, CANDIDATE)
    require(tuple(actual_delta.decode().splitlines()) == FAMILY.delta, "reviewed delta paths mismatch")
    pm, cm = manifest("parent"), manifest("candidate")
    require(pm == cm, "source identity outside reviewed delta differs")
    lock_hash = sha_file(ROOTS["parent"] / "Cargo.lock")
    require(lock_hash == sha_file(ROOTS["candidate"] / "Cargo.lock"), "workspace lock differs")
    note("locked-source-identity.json", {"identical_entries": len(pm), "cargo_lock_sha256": lock_hash,
        "manifest_sha256": sha_bytes(b"\n".join(k+b"\t"+v for k,v in sorted(pm.items()))),
        "reviewed_delta": FAMILY.delta})
    verified_fixtures()
    run("host", ["uname", "-a"], CARRIER, timeout=30)
    run("disk-before", ["df", "-h", str(TEMP)], CARRIER, timeout=30)
    out, _, _ = run("rust-version", ["rustc", "-vV"], CARRIER, timeout=30)
    require(b"release: 1.99.0\n" in out and b"host: x86_64-unknown-linux-gnu\n" in out,
            "expected pinned Rust 1.99.0 Linux x86_64 toolchain")
    out, _, _ = run("cargo-version", ["cargo", "--version"], CARRIER, timeout=30)
    require(out.startswith(b"cargo 1.99.0 "), "unexpected Cargo tool version")
    run("host-cc", ["cc", "--version"], CARRIER, timeout=30)
    checksum, _, _ = run("llvm-archive-identity",
                          ["cat", TEMP / "a2matrix-llvm-sha256.txt"], CARRIER, timeout=30)
    require(checksum.split()[0] ==
            b"b3b7f2801d15d50736acea3c73982994d025b01c2f035b91ae3b49d1b575732b",
            "LLVM archive checksum evidence differs")
    for tool in ("llvm-config", "clang", "ld.lld"):
        out, _, _ = run(tool.replace(".", "-") + "-version", [Path(ENV["LLVM_SYS_211_PREFIX"]) / "bin" / tool, "--version"],
                        CARRIER, timeout=30)
        require(b"21.1.8" in out, f"{tool}: wrong LLVM version")
    install_locked_wrapper()
    run("fetch-locked", ["cargo", "fetch", "--locked"], ROOTS["parent"], side="parent",
        extra={"CARGO_NET_OFFLINE": "false"}, timeout=900)
    run("candidate-fetch-offline", ["cargo", "fetch", "--locked", "--offline"],
        ROOTS["candidate"], side="candidate", timeout=120)
    pins = {"parent": build_and_pin("parent", lock_hash)}
    shutil.rmtree(TARGETS["parent"])
    pins["candidate"] = build_and_pin("candidate", lock_hash)
    fixtures = lane_suite(lock_hash, pins)
    guide_checks()
    run("format", ["cargo", "fmt", "--all", "--", "--check"],
        ROOTS["candidate"], side="candidate", timeout=120)
    run("cpu-count", ["nproc"], CARRIER, timeout=30)
    run("load-before-o0", ["uptime"], CARRIER, timeout=30)
    matched_o0(fixtures, pins)
    run("load-after-o0", ["uptime"], CARRIER, timeout=30)
    run("disk-after", ["df", "-h", str(TEMP)], CARRIER, timeout=30)
    for side, commit in (("parent", PARENT), ("candidate", CANDIDATE)):
        source_version(side, "final-pinned", PINS[side])
        verify_checkout(side, commit, "final")
        verify_pins(side, pins[side], "final")
        actual_lock = sha_file(ROOTS[side] / "Cargo.lock")
        note(f"{side}-final-lock.json", {"cargo_lock_sha256": actual_lock})
        require(actual_lock == lock_hash, f"{side}: Cargo.lock changed")
    source_version("candidate", "final-live", TARGETS["candidate"] / "debug")
    after = artifacts(TARGETS["candidate"] / "debug")
    note("candidate-final-standalone-profile.json", {"packages": BUILD_GRAPHS["standalone"],
                                                       "artifact_sha256": after})
    require(after == pins["candidate"], "candidate: live standalone artifacts changed")
    record_harnesses("final")
    boot_count = sum(v for k, v in COUNTS.items() if k.startswith("boot-") or "-boot-" in k)
    warm_count = sum(v for k, v in COUNTS.items() if k.startswith("warm-"))
    added_count = sum(v for k, v in COUNTS.items() if k.startswith("added-"))
    control_count = sum(v for k, v in COUNTS.items() if k.startswith("control-"))
    sc5_count = sum(v for k, v in COUNTS.items() if k.endswith("-" + SC5_NAME))
    require(boot_count == 3 * FAMILY.lanes and warm_count == added_count == len(FAMILY.added)
            and len(LANES) == FAMILY.lanes
            and control_count == len(FAMILY.controls) - (1 if FAMILY_NUMBER == 10 else 0)
            and sc5_count == (10 if FAMILY_NUMBER == 10 else 1)
            and len(SAMPLES) == 2 * (FAMILY.pairs + 1) * len(FAMILY.perf),
            "incomplete actual selected ordinary qualification counts")
    expected_math_extra = 2 if FAMILY_NUMBER == 9 else 0
    positive_expected = sum(2 if f.native_laws and f.name in ("minimal", "overlap") else 4
                            for f in FAMILY.fixtures) + 4 * len(COMMON_FIXTURES)
    if FAMILY_NUMBER == 8:
        positive_expected += 4  # same finite FIFO with one worker, exact oracle
    require(len(DIRECT) == positive_expected + len(SAMPLES), "direct observation count mismatch")
    require(sum(COUNTS.values()) == 3 * FAMILY.lanes + 2 * len(FAMILY.added)
            + len(FAMILY.controls) + (9 if FAMILY_NUMBER == 10 else 0) + expected_math_extra
            + (1 if FAMILY_NUMBER in (3, 4) else 0),
            "total exact named test count mismatch")
    note("lanes.json", LANES)
    note("summary.json", {
        "status": "BOUNDED_GATES_PASS", "parent": PARENT, "candidate": CANDIDATE,
        "family": FAMILY_NUMBER, "pr": FAMILY.pr, "boot": boot_count, "added": added_count,
        "controls": control_count, "sc5": sc5_count, "warm_repeat": warm_count,
        "catalog_no_default_features": COUNTS.get("catalog-no-default-features", 0),
        "total_test_executions": sum(COUNTS.values()), "direct_observations": len(DIRECT),
        "positive_observations": positive_expected,
        "matched_measured_o0": sum(not x["warmup"] for x in SAMPLES),
        "scope": "supplementary ordinary gates only; excluded and full qualification remain HOLD",
    })


if __name__ == "__main__":
    EVIDENCE.mkdir()
    try:
        main()
    except Exception as failure:
        note("summary.json", {"status": "HOLD", "reason": str(failure), "family": FAMILY_NUMBER,
                              "pr": FAMILY.pr, "parent": PARENT, "candidate": CANDIDATE,
                              "completed_test_counts": COUNTS, "completed_lanes": LANES,
                              "direct_completed": len(DIRECT)})
        raise
    finally:
        note("commands.json", COMMANDS)
