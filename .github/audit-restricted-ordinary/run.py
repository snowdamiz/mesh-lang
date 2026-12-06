"""Fixed ordinary correctness carrier; never run outside GitHub-hosted Linux."""

import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import time

MANIFESTS = Path(__file__).resolve().parent
FIXTURES = MANIFESTS / "fixtures"
BASE = (
    "bff5fc60ada7400c46da8dc996a519f8d8e90e94",
    "b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1",
    "0204b87bcc5a20060b70b1928ac3857804bbf40e",
    "078ccd494bf8c1ca96d88ee0ef41c2b2992055d9",
)
PATTERNS = (
    "0f7c5337ccde206f66270ab4ed75a3ce48eb7660",
    "a22d259fa52e8f1af02554ecb43d48d5d9f5e38f",
    "911131df261e38f17a478107438716d101e5e72d",
    BASE[0],
)
ACTORS = (
    "4da024e5838a0d7de7b657ea22afddf6613142c4",
    "961e6ee3abf490e826c1a1be50a84899f40de8ef",
    "4b7a1d5e36b9c00c560d8a2c7be803ff8f21a1d1",
    BASE[0],
)
BUILD = "cargo build --locked --offline -p meshc -p mesh-rt -p mesh-test-rt"
RUNTIME_BUILD = "cargo build --locked --offline -p mesh-rt -p mesh-test-rt"
FILES = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")
COUNTS = {
    "boot.tsv": (3, 3),
    "patterns.tsv": (34, 4),
    "pattern-programs.tsv": (22, 3),
    "pattern-diagnostics.tsv": (4, 3),
    "actors.tsv": (18, 4),
    "actor-programs.tsv": (6, 3),
    "actor-holds.tsv": (7, 3),
}
ACTOR_OUTPUT = {
    "actors_basic": b"actor received\nmain done\n",
    "actors_messaging": b"main sent all\nworker done\nworker done\nworker done\n",
    "actors_typed_pid": b"typed pid ok\ntyped pid sent\n",
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def capture(command, cwd):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


def identity(root, expected):
    head = capture(["git", "rev-parse", "HEAD"], root)
    raw = capture(["git", "cat-file", "-p", "HEAD"], root).split("\n\n", 1)[0]
    tree = next(line[5:] for line in raw.splitlines() if line.startswith("tree "))
    parents = [line[7:] for line in raw.splitlines() if line.startswith("parent ")]
    require((head, tree, *parents) == expected, "unexpected checked-out source identity")
    require(not capture(["git", "status", "--porcelain"], root), "dirty source checkout")
    return {"head": head, "tree": tree, "parents": parents, "lock_sha256": digest(root / "Cargo.lock")}


def read_manifest(name):
    count, width = COUNTS[name]
    rows = [tuple(line.split("\t")) for line in (MANIFESTS / name).read_text().splitlines()]
    require(len(rows) == len(set(rows)) == count and all(len(row) == width for row in rows),
            f"manifest count/width/uniqueness: {name}")
    return rows


class Runner:
    def __init__(self, evidence, env, actors):
        self.evidence = evidence
        self.env = env
        self.actors = actors
        (evidence / "gates").mkdir()
        (evidence / "results.tsv").write_text("gate\texit\tseconds\tverdict\n")

    def run(self, gate, command, cwd, env=None, timeout=1800, verify=None, expected_exit=0):
        args = shlex.split(command) if isinstance(command, str) else [str(a) for a in command]
        test = args[:2] == ["cargo", "test"]
        if args[0] == "cargo":
            args[0] = self.env["AUDIT_CARGO"]
        output = self.evidence / "gates" / gate
        output.mkdir()
        (output / "command.txt").write_text(f"cwd={cwd}\n{shlex.join(args)}\n")
        start = time.monotonic()
        verdict, status = "FAIL", "NOT_STARTED"
        try:
            with (output / "stdout").open("wb") as stdout, (output / "stderr").open("wb") as stderr:
                process = subprocess.Popen(args, cwd=cwd, env=env or self.env,
                                           stdout=stdout, stderr=stderr, start_new_session=True)
                try:
                    status = process.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    try:
                        os.killpg(process.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    process.wait()
                    status = "TIMEOUT"
            require(status == expected_exit, f"{gate}: unexpected exit {status}")
            if test:
                index = args.index("--")
                name = args[index - 1]
                require(args[index + 1:] == ["--exact", "--test-threads=1"], "non-exact test invocation")
                stdout = (output / "stdout").read_text()
                require(stdout.splitlines().count("running 1 test") == 1 and
                        stdout.splitlines().count(f"test {name} ... ok") == 1 and
                        len(re.findall(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", stdout, re.M)) == 1,
                        f"{gate}: expected actual one-test pass")
            if verify:
                verify(output)
            verdict = "PASS"
        finally:
            elapsed = time.monotonic() - start
            with (self.evidence / "results.tsv").open("a") as stream:
                stream.write(f"{gate}\t{status}\t{elapsed:.3f}\t{verdict}\n")
            # Only successful ordinary actor evidence is retained. Unexpected
            # outcomes stop the job without exporting detailed failure output.
            if self.actors and verdict != "PASS":
                for name in ("stdout", "stderr"):
                    (output / name).unlink(missing_ok=True)
                (output / "disposition.txt").write_text("HOLD — unexpected outcome; details not collected.\n")
            print(f"{gate}: {verdict} (exit {status}, {elapsed:.3f}s)", flush=True)

    def exact(self, prefix, row, root, env):
        crate, target, name = row
        selector = ["--lib"] if target == "lib" else ["--test", target]
        self.run(f"{prefix}-{name}", ["cargo", "test", "--locked", "--offline", "-p", crate,
                                      *selector, name, "--", "--exact", "--test-threads=1"], root, env)


def prepare(runner, root, label, expected, scratch):
    before = identity(root, expected)
    (runner.evidence / f"{label}-source-before.json").write_text(json.dumps(before, indent=2) + "\n")
    env = runner.env.copy()
    env["CARGO_TARGET_DIR"] = str(scratch / f"{label}-target")
    env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(root / "scripts/ci-x86_64-linux-gnu-clang")
    env.pop("CARGO_NET_OFFLINE", None)
    runner.run(f"{label}-fetch", "cargo fetch --locked --target x86_64-unknown-linux-gnu", root, env)
    require(identity(root, expected) == before, "source changed during dependency fetch")
    env["CARGO_NET_OFFLINE"] = "true"
    return env, before


def hashes(root, env):
    return {name: digest(Path(env["CARGO_TARGET_DIR"]) / "debug" / name) for name in FILES} | {
        "Cargo.lock": digest(root / "Cargo.lock"),
    }


def check_pins(pins, profile):
    require(all(digest(pins / name) == profile[name] for name in FILES), "immutable pins changed")


def build_profiles(runner, root, env, scratch, side, label, previous=None):
    runner.run(f"{label}-combined-build", BUILD, root, env)
    combined = hashes(root, env)
    runner.run(f"{label}-standalone-build", RUNTIME_BUILD, root, env)
    standalone = hashes(root, env)
    require(combined["meshc"] == standalone["meshc"] and combined["Cargo.lock"] == standalone["Cargo.lock"],
            "runtime-only build changed compiler or lockfile")
    profiles = {"combined": combined, "standalone": standalone}
    (runner.evidence / f"{label}-profiles.json").write_text(json.dumps(profiles, indent=2) + "\n")
    pins = scratch / f"{side}-pins"
    if previous is None:
        pins.mkdir()
        for name in FILES:
            shutil.copy2(Path(env["CARGO_TARGET_DIR"]) / "debug" / name, pins / name)
            (pins / name).chmod(0o555 if name == "meshc" else 0o444)
        pins.chmod(0o555)
    else:
        require(profiles == previous, "like-profile build hashes changed")
    check_pins(pins, standalone)
    env["MESH_RT_LIB_PATH"] = str(pins / "libmesh_rt.a")
    env["MESH_TEST_RT_LIB_PATH"] = str(pins / "libmesh_test_rt.a")
    (runner.evidence / f"{label}-runtime-paths.json").write_text(json.dumps({
        name: env[name] for name in ("MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH")
    }, indent=2) + "\n")
    runner.run(f"{label}-pinned-source-version",
               ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], root, env)
    return pins, profiles


def after_gates(runner, root, env, pins, profiles, label, expected, before):
    check_pins(pins, profiles["standalone"])
    final = hashes(root, env)
    (runner.evidence / f"{label}-after-artifacts.json").write_text(json.dumps(final, indent=2) + "\n")
    require(final == profiles["standalone"], "post-test compiler or standalone runtime changed")
    runner.run(f"{label}-final-source-version",
               ["sh", "scripts/verify-meshc-source-version.sh", Path(env["CARGO_TARGET_DIR"]) / "debug/meshc"],
               root, env)
    require(identity(root, expected) == before, "source changed during gates")


def final_source(runner, root, expected, before, label):
    after = identity(root, expected)
    (runner.evidence / f"{label}-source-after.json").write_text(json.dumps(after, indent=2) + "\n")
    require(after == before, "source/lockfile changed")


def project(runner, scratch, label, source, expected=None):
    path = scratch / label
    path.mkdir()
    fixture = path / "main.mpl"
    fixture.write_bytes(source)
    receipt = runner.evidence / "programs" / label
    receipt.mkdir(parents=True)
    (receipt / "input.mpl").write_bytes(source)
    (receipt / "input.sha256").write_text(digest(fixture) + "\n")
    if expected is not None:
        (receipt / "expected.stdout").write_bytes(expected)
    return path, receipt


def cli(runner, scratch, label, pins, env, source, expected, opt, unordered=False):
    path, receipt = project(runner, scratch, label, source, expected)
    (receipt / "oracle.txt").write_text("exact unordered complete lines\n" if unordered else "exact stdout bytes\n")
    binary = path / "program"
    runner.run(f"{label}-check", [pins / "meshc", "check", path], path, env, timeout=90)
    runner.run(f"{label}-build", [pins / "meshc", "build", path, "--opt-level", opt, "-o", binary],
               path, env, timeout=90)

    def match(output):
        actual = (output / "stdout").read_bytes()
        if unordered:
            require(sorted(actual.splitlines(keepends=True)) == sorted(expected.splitlines(keepends=True)),
                    "ordinary actor output mismatch")
        else:
            require(actual == expected, "stdout mismatch")
        require(not (output / "stderr").read_bytes(), "unexpected executable stderr")

    runner.run(f"{label}-execute", [binary], path, env, timeout=30, verify=match)
    require(digest(path / "main.mpl") == digest(receipt / "input.mpl"), "input changed")


def diagnostic(runner, scratch, pins, env, name, line, col):
    source = (FIXTURES / f"{name}.mpl").read_bytes()
    path, receipt = project(runner, scratch, f"diagnostic-{name}", source)
    expected = {"code": "E0001", "severity": "error", "message": "type mismatch: expected `Int`, found `Atom`",
                "file": str(path / "main.mpl"), "line": int(line), "col": int(col)}
    (receipt / "expected.json").write_text(json.dumps(expected, indent=2) + "\n")

    def json_match(output):
        require(not (output / "stdout").read_bytes(), "unexpected diagnostic stdout")
        rows = [json.loads(row) for row in (output / "stderr").read_text().splitlines() if row.strip()]
        require(len(rows) == 1 and all(rows[0].get(k) == v for k, v in expected.items()), "diagnostic mismatch")
        spans = rows[0]["spans"]
        require(len(spans) == 1 and spans[0]["file"] == expected["file"] and
                spans[0]["line"] == expected["line"] and spans[0]["col"] == expected["col"] and
                source[spans[0]["start"]:spans[0]["end"]] == b":ready", "diagnostic span mismatch")

    def human_match(output):
        stderr = (output / "stderr").read_text()
        rows = stderr.splitlines()
        headlines = [row for row in rows if re.match(r"^\[[^\]]+\] (?:Error|Warning):", row)]
        locations = [row.strip() for row in rows if row.lstrip().startswith("╭─[")]
        summaries = [row for row in rows if row.startswith(("error:", "warning:"))]
        require(not (output / "stdout").read_bytes() and ":ready" in stderr and
                headlines == [f"[E0001] Error: {expected['message']}"] and
                locations == [f"╭─[ {expected['file']}:{expected['line']}:{expected['col']} ]"] and
                summaries == ["error: 1 error (E0001)"], "human diagnostic mismatch")

    for mode, flags, match in (("json", ["--json"], json_match), ("human", [], human_match)):
        runner.run(f"diagnostic-{name}-{mode}", [pins / "meshc", "check", *flags, "--no-color", path],
                   path, env, timeout=60, expected_exit=1, verify=match)
    require(digest(path / "main.mpl") == digest(receipt / "input.mpl"), "input changed")


def current(runner, root, expected, scratch, actors):
    env, before = prepare(runner, root, "candidate", expected, scratch)
    manifest = read_manifest("actors.tsv" if actors else "patterns.tsv")
    programs = read_manifest("actor-programs.tsv" if actors else "pattern-programs.tsv")
    holds = {row[0]: row[2] for row in read_manifest("actor-holds.tsv")} if actors else {}
    diagnostics = [] if actors else read_manifest("pattern-diagnostics.tsv")
    boot = read_manifest("boot.tsv")
    (runner.evidence / "ordinary-slots.tsv").write_text("slot\tdisposition\n")
    profiles = None
    counts = {"ordinary_slots": 0, "held_slots": 0, "boot": 0, "named": 0, "programs": 0, "diagnostics": 0}
    for number in range(1, 11):
        slot = f"{number:02}"
        label = f"slot-{slot}"
        if slot in holds:
            with (runner.evidence / "ordinary-slots.tsv").open("a") as log:
                log.write(f"{slot}\tHOLD — {holds[slot]}\n")
            counts["held_slots"] += 1
            continue
        pins, profiles = build_profiles(runner, root, env, scratch, "candidate", label, profiles)
        for row in boot:
            runner.exact(f"{label}-boot", row, root, env)
            counts["boot"] += 1
        for selected, *row in manifest:
            if selected == slot:
                runner.exact(label, row, root, env)
                counts["named"] += 1
        for selected, name, opt in programs:
            if selected != slot:
                continue
            if actors:
                source = (root / "tests/e2e" / f"{name}.mpl").read_bytes()
                oracle = ACTOR_OUTPUT[name]
            else:
                source = (FIXTURES / f"{name}.mpl").read_bytes()
                oracle = (FIXTURES / f"{name}.stdout").read_bytes()
            cli(runner, scratch, f"{label}-{name}-O{opt}", pins, env, source, oracle, opt, unordered=actors)
            counts["programs"] += 1
        if slot == "04" and not actors:
            for row in diagnostics:
                diagnostic(runner, scratch, pins, env, *row)
                counts["diagnostics"] += 1
        after_gates(runner, root, env, pins, profiles, label, expected, before)
        with (runner.evidence / "ordinary-slots.tsv").open("a") as log:
            log.write(f"{slot}\tPASS\n")
        counts["ordinary_slots"] += 1
    # Supplemental named owners, optimization and compile-only SC5.
    for selected, *row in manifest:
        if selected == "11":
            runner.exact("owner", row, root, env)
            counts["named"] += 1
    after_gates(runner, root, env, pins, profiles, "owners", expected, before)
    final_source(runner, root, expected, before, "candidate")
    want = (dict(ordinary_slots=4, held_slots=6, boot=12, named=18, programs=6, diagnostics=0) if actors else
            dict(ordinary_slots=10, held_slots=0, boot=30, named=34, programs=22, diagnostics=4))
    (runner.evidence / "counts.json").write_text(json.dumps({"expected": want, "actual": counts}, indent=2) + "\n")
    require(counts == want, "incomplete ordinary manifest")
    if actors:
        with (runner.evidence / "ordinary-slots.tsv").open("a") as log:
            log.write(f"11\tHOLD — {holds['11']}\n")
    return "HOLD — selected healthy actor controls only; omitted gates remain HOLD" if actors else "PASS — selected ordinary pattern gates only"


def matched(runner, root, expected, scratch, actors):
    sides = {}
    source = (root / "tests/e2e/functions.mpl").read_bytes() if actors else (FIXTURES / "nested-atom.mpl").read_bytes()
    oracle = b"7\n10\n" if actors else b"7 0\n"
    if actors:
        require(source == (root.parent / "base/tests/e2e/functions.mpl").read_bytes(), "scalar comparator bytes differ")
        require(hashlib.sha256(source).hexdigest() == "d8ed918b2050d037a21cde6715696e9dfd0983b5a40e624f5910c6503488a424",
                "unexpected scalar comparator bytes")
    else:
        require(hashlib.sha256(source).hexdigest() == "3f174599108753f3a210cc98a1fdea37f9ecb3bf793ee09a9b12f834805b20ab",
                "unexpected nested-Atom comparator bytes")
    for label, path, source_id in (("parent", root.parent / "base", BASE), ("candidate", root, expected)):
        env, before = prepare(runner, path, label, source_id, scratch)
        pins, profiles = build_profiles(runner, path, env, scratch, label, label)
        shutil.rmtree(Path(env["CARGO_TARGET_DIR"]))
        sides[label] = (path, source_id, env, before, pins, profiles["standalone"])
    order = ("parent", "candidate", "candidate", "parent", "parent", "candidate")
    for i, label in enumerate(order, 1):
        _, _, env, _, pins, profile = sides[label]
        check_pins(pins, profile)
        cli(runner, scratch, f"matched-{i}-{label}", pins, env, source, oracle, "0")
    for label, (path, source_id, env, before, pins, profile) in sides.items():
        check_pins(pins, profile)
        (runner.evidence / f"{label}-pins-after.json").write_text(json.dumps({
            name: digest(pins / name) for name in FILES
        }, indent=2) + "\n")
        runner.run(f"{label}-final-source-version", ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], path, env)
        final_source(runner, path, source_id, before, label)
    (runner.evidence / "counts.json").write_text(json.dumps({"parent": 3, "candidate": 3, "order": order}, indent=2) + "\n")
    return "PASS — six matched healthy O0 observations; no performance qualification claim"


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
            os.environ.get("RUNNER_OS") == "Linux" and
            os.environ.get("GITHUB_EVENT_NAME") == "push" and
            os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-restricted-ordinary-bff5",
            "carrier runs only on its fixed GitHub-hosted branch")
    lane = os.environ["AUDIT_LANE"]
    require(lane in {"patterns-current", "patterns-matched", "actors-current", "actors-matched"}, "unknown lane")
    actors = lane.startswith("actors-")
    is_matched = lane.endswith("-matched")
    expected = ACTORS if actors else PATTERNS
    root = Path(os.environ["GITHUB_WORKSPACE"]) / "source"
    carrier = root.parent / "carrier"
    temp = Path(os.environ["RUNNER_TEMP"])
    evidence = temp / "audit-evidence"
    evidence.mkdir()
    scratch = temp / "audit-ordinary-private"
    scratch.mkdir()
    env = os.environ.copy()
    env["CARGO_HOME"] = str(scratch / "cargo")
    env["TMPDIR"] = str(scratch / "tmp")
    Path(env["TMPDIR"]).mkdir()
    rust_bin = Path(env["AUDIT_RUST_BIN"])
    env["AUDIT_CARGO"] = str(rust_bin / "cargo")
    env["RUSTC"] = str(rust_bin / "rustc")
    env["RUSTDOC"] = str(rust_bin / "rustdoc")
    # Existing test helper invokes `cargo build -p mesh-rt -p mesh-test-rt`
    # without flags. Pin that exact nested command to direct locked/offline
    # cargo as well; nothing else is allowed through this wrapper.
    shim = scratch / "shim"
    shim.mkdir()
    (shim / "cargo").write_text('''#!/bin/sh
set -eu
[ "$#" -eq 5 ] && [ "$*" = 'build -p mesh-rt -p mesh-test-rt' ] || exit 65
exec "$AUDIT_CARGO" build --locked --offline -p mesh-rt -p mesh-test-rt
''')
    (shim / "cargo").chmod(0o555)
    env["PATH"] = f"{shim}:{rust_bin}:{env['PATH']}"
    runner = Runner(evidence, env, actors)
    try:
        require(capture(["git", "rev-parse", "HEAD"], carrier) == os.environ["GITHUB_SHA"], "wrong carrier")
        raw = capture(["git", "cat-file", "-p", "HEAD"], carrier).split("\n\n", 1)[0]
        require([p[7:] for p in raw.splitlines() if p.startswith("parent ")] == [BASE[0]], "wrong carrier base")
        identity(root, expected)
        if is_matched:
            identity(root.parent / "base", BASE)
        (evidence / "run.json").write_text(json.dumps({
            "lane": lane, "run": env["GITHUB_RUN_ID"], "attempt": env["GITHUB_RUN_ATTEMPT"],
            "carrier": env["GITHUB_SHA"], "expected_source": expected,
            "expected_comparator": BASE if is_matched else None,
        }, indent=2) + "\n")
        for name in COUNTS:
            read_manifest(name)
            if name == "boot.tsv" or name.startswith("actor" if actors else "pattern"):
                shutil.copyfile(MANIFESTS / name, evidence / name)
        for name in ("z3", "lean", "leanexport", "con-leche"):
            require(not shutil.which(name, path=env["PATH"]), f"unexpected external checker: {name}")
        for name in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_LEANEXPORT", "MESH_VERIFY_CON_LECHE",
                     "MESH_VERIFY_BUILD_BACKEND", "MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH", "RUSTFLAGS",
                     "CARGO_ENCODED_RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"):
            require(name not in env, f"unexpected override: {name}")
        (evidence / "environment.json").write_text(json.dumps({key: env[key] for key in (
            "AUDIT_RUST_BIN", "AUDIT_CARGO", "RUSTC", "RUSTDOC", "CARGO_HOME", "TMPDIR", "CARGO_BUILD_JOBS",
            "CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "RUST_TEST_THREADS",
            "INSTA_UPDATE", "LLVM_SYS_211_PREFIX")}, indent=2) + "\n")
        shutil.copyfile(shim / "cargo", evidence / "nested-cargo-policy.txt")
        runner.run("host", ["uname", "-sm"], root)
        runner.run("disk-before", ["df", "-h", str(temp)], root)

        def rust_match(output):
            stdout = (output / "stdout").read_text()
            require(stdout.startswith("rustc 1.99.0 ") and
                    "\ncommit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4\n" in stdout and
                    "\nhost: x86_64-unknown-linux-gnu\n" in stdout, "unexpected direct rustc version/host")

        runner.run("rustc", [env["RUSTC"], "--version", "--verbose"], root, verify=rust_match)
        runner.run("cargo", [env["AUDIT_CARGO"], "--version", "--verbose"], root,
                   verify=lambda o: require((o / "stdout").read_text().startswith("cargo 1.99.0 (5f94df478 "),
                                            "unexpected direct Cargo version"))
        runner.run("rustfmt", [rust_bin / "rustfmt", "--version"], root)
        llvm_bin = Path(env["LLVM_SYS_211_PREFIX"]) / "bin"
        runner.run("llvm", [llvm_bin / "llvm-config", "--version"], root,
                   verify=lambda o: require((o / "stdout").read_text().strip() == "21.1.8", "unexpected LLVM version"))
        runner.run("clang", [llvm_bin / "clang", "--version"], root)
        runner.run("lld", [llvm_bin / "ld.lld", "--version"], root)
        disposition = matched(runner, root, expected, scratch, actors) if is_matched else current(runner, root, expected, scratch, actors)
    finally:
        try:
            runner.run("disk-after", ["df", "-h", str(temp)], root)
        finally:
            for pins in scratch.glob("*-pins"):
                pins.chmod(0o755)
            shutil.rmtree(scratch)
            require(not scratch.exists(), "private scratch cleanup incomplete")
            (evidence / "cleanup.txt").write_text("Private targets, caches, temporary programs and pins removed.\n")
    (evidence / "qualification.txt").write_text(disposition + "\n")
    if disposition.startswith("HOLD"):
        # An incomplete actor contract must not be mistaken for a green gate.
        raise SystemExit(disposition)


if __name__ == "__main__":
    main()
