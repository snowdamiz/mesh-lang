"""Run the two fixed ordinary qualification lanes on GitHub-hosted Linux only."""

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

HERE = Path(__file__).resolve().parent
BRANCH = "refs/heads/audit/ci-hosted-prerequisite-qualification-bff5"
BASE = (
    "bff5fc60ada7400c46da8dc996a519f8d8e90e94",
    "b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1",
    "0204b87bcc5a20060b70b1928ac3857804bbf40e",
    "078ccd494bf8c1ca96d88ee0ef41c2b2992055d9",
)
LANES = {
    "fun2": (
        "b23b029a20aa72b592f3bdfca853f99c44d02376",
        "7edf7b139ac6d6c8cfc96925a22fe8e638dd4f41",
        "45c3206f5c599b664e673147c072ff4dad572ff1",
        BASE[0],
    ),
    "actor4": (
        "b7e4ffe5166859f1b7887a4288a930a886b61b86",
        "7a15186be162390ec06b2f91d5cc7ea8ef192011",
        "2a6000795537b7e09668feae6bc9379e416b7f06",
        BASE[0],
    ),
}
NAMED_COUNTS = {"fun2": 14, "actor4": 17}
POSITIVE = {
    "fun2": (
        "typed-local", "lexical-shadow", "lexical-capture", "grouped-default",
        "grouped-compare", "valid-binders", "callable-binders",
        "callable-short-circuit", "ordinary-short-circuit",
    ),
    "actor4": (
        "actor-callback", "actor-sleep", "actor-message", "actor-channel",
        "actor-job", "actor-service", "actor-service-timer", "valid-binders",
        "ordinary-short-circuit",
    ),
}
MATCHED = {"fun2": "typed-local", "actor4": "actor-channel"}
ORDER = ("base", "candidate", "candidate", "base", "base", "candidate")
BUILD = ["cargo", "build", "--locked", "--offline", "-p", "meshc", "-p", "mesh-rt", "-p", "mesh-test-rt"]
RUNTIME_BUILD = ["cargo", "build", "--locked", "--offline", "-p", "mesh-rt", "-p", "mesh-test-rt"]
FILES = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def slug(value):
    require(re.fullmatch(r"[a-z0-9][a-z0-9-]*", value), f"invalid evidence name: {value}")
    return value


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def capture(command, cwd):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


def raw_identity(root):
    head = capture(["git", "rev-parse", "HEAD"], root)
    header = capture(["git", "cat-file", "-p", "HEAD"], root).split("\n\n", 1)[0]
    tree = next(line[5:] for line in header.splitlines() if line.startswith("tree "))
    parents = [line[7:] for line in header.splitlines() if line.startswith("parent ")]
    require(not capture(["git", "status", "--porcelain"], root), f"dirty checkout: {root}")
    return head, tree, *parents


def identity(root, expected):
    observed = raw_identity(root)
    require(observed == expected, f"unexpected source identity: {root}: {observed}")
    return {
        "head": observed[0], "tree": observed[1], "parents": observed[2:],
        "lock_sha256": digest(root / "Cargo.lock"),
    }


class Runner:
    def __init__(self, evidence, env):
        self.evidence = evidence
        self.env = env
        (evidence / "gates").mkdir()
        (evidence / "results.tsv").write_text("gate\texit\tseconds\tverdict\n")

    def run(self, gate, args, cwd, env=None, timeout=1800, verify=None, test=None):
        args = [str(arg) for arg in args]
        output = self.evidence / "gates" / slug(gate)
        output.mkdir()
        (output / "command.txt").write_text(f"cwd={cwd}\n{shlex.join(args)}\n")
        start = time.monotonic()
        verdict = "FAIL"
        status = "NOT_STARTED"
        try:
            with (output / "stdout").open("wb") as stdout, (output / "stderr").open("wb") as stderr:
                process = subprocess.Popen(args, cwd=cwd, env=self.env if env is None else env,
                                           stdout=stdout, stderr=stderr, start_new_session=True)
                try:
                    status = process.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                    status = "TIMEOUT"
            require(status == 0, f"{gate}: {status}")
            if test is not None:
                require(args[:2] == ["cargo", "test"] and args[-4:] ==
                        [test, "--", "--exact", "--test-threads=1"], f"non-exact test: {gate}")
                lines = (output / "stdout").read_text().splitlines()
                require(lines.count("running 1 test") == 1 and
                        lines.count(f"test {test} ... ok") == 1 and
                        sum(line.startswith("test result: ok. 1 passed; 0 failed; 0 ignored;")
                            for line in lines) == 1,
                        f"{gate}: expected one real named passing test")
            if verify is not None:
                verify(output)
            verdict = "PASS"
            return output
        finally:
            elapsed = time.monotonic() - start
            with (self.evidence / "results.tsv").open("a") as stream:
                stream.write(f"{gate}\t{status}\t{elapsed:.3f}\t{verdict}\n")
            print(f"{gate}: {verdict} (status {status}, {elapsed:.3f}s)", flush=True)
            if verdict != "PASS":
                for path in (output / "stdout", output / "stderr"):
                    if path.exists():
                        print(path.read_text(errors="replace")[-4000:], flush=True)


def named_plan(lane):
    rows = []
    for manifest in ("common", lane):
        for line in (HERE / f"{manifest}.tsv").read_text().splitlines():
            gate, package, target, name = line.split("\t")
            slug(gate)
            slug(package)
            require(re.fullmatch(r"[a-z][a-z0-9_]*", target), "invalid target")
            require(re.fullmatch(r"[a-zA-Z0-9_]+(?:::[a-zA-Z0-9_]+)*", name), "invalid test name")
            args = ["cargo", "test", "--locked", "--offline", "-p", package]
            args += ["--lib"] if target == "lib" else ["--test", target]
            args += [name, "--", "--exact", "--test-threads=1"]
            rows.append((gate, args, name))
    count = NAMED_COUNTS[lane]
    require(len(rows) == count and len({gate for gate, _, _ in rows}) == count and
            len({tuple(args) for _, args, _ in rows}) == count, "named gate count or duplication")
    return rows


def install_cargo_guard(scratch):
    # The meshc test helper invokes plain 'cargo build' for standalone runtime
    # refresh. Enforce the same flags there without changing candidate source.
    cargo = shutil.which("cargo")
    require(cargo, "cargo not found")
    wrapper = scratch / "bin" / "cargo"
    wrapper.parent.mkdir()
    wrapper.write_text(
        "#!/bin/bash\n"
        "set -euo pipefail\n"
        "case \"$1\" in build|test) ;; *) echo 'unexpected nested Cargo command' >&2; exit 2;; esac\n"
        "subcommand=$1; shift\n"
        "flags=()\n"
        "locked=false; offline=false\n"
        "for arg in \"$@\"; do\n"
        "  case \"$arg\" in --locked) locked=true;; --offline) offline=true;; --) break;; esac\n"
        "done\n"
        "$locked || flags+=(--locked)\n"
        "$offline || flags+=(--offline)\n"
        f"exec {shlex.quote(cargo)} \"$subcommand\" \"${{flags[@]}}\" \"$@\"\n"
    )
    wrapper.chmod(0o500)
    return str(wrapper.parent)


def prepare(runner, root, label, expected, scratch, guard):
    before = identity(root, expected)
    (runner.evidence / f"{label}-source-before.json").write_text(json.dumps(before, indent=2) + "\n")
    env = runner.env.copy()
    env["CARGO_TARGET_DIR"] = str(scratch / f"{label}-target")
    env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(root / "scripts/ci-x86_64-linux-gnu-clang")
    # The only online Cargo operation: fixed target dependency fetch.
    env.pop("CARGO_NET_OFFLINE", None)
    runner.run(f"{label}-fetch", ["cargo", "fetch", "--locked", "--target", "x86_64-unknown-linux-gnu"],
               root, env)
    require(identity(root, expected) == before, "source changed during fetch")
    env["CARGO_NET_OFFLINE"] = "true"
    env["PATH"] = guard + os.pathsep + env["PATH"]
    return env, before


def compiler_hashes(root, env):
    files = Path(env["CARGO_TARGET_DIR"]) / "debug"
    return {name: digest(files / name) for name in FILES} | {"Cargo.lock": digest(root / "Cargo.lock")}


def build_and_pin(runner, root, env, label, scratch):
    runner.run(f"{label}-combined-build", BUILD, root, env)
    combined = compiler_hashes(root, env)
    runner.run(f"{label}-standalone-runtime-build", RUNTIME_BUILD, root, env)
    runtime = compiler_hashes(root, env)
    require(combined["meshc"] == runtime["meshc"] and combined["Cargo.lock"] == runtime["Cargo.lock"],
            "runtime-only build changed compiler or lockfile")
    pins = scratch / f"{label}-pins"
    pins.mkdir()
    for name in FILES:
        shutil.copy2(Path(env["CARGO_TARGET_DIR"]) / "debug" / name, pins / name)
        (pins / name).chmod(0o555 if name == "meshc" else 0o444)
    env["MESH_RT_LIB_PATH"] = str(pins / "libmesh_rt.a")
    env["MESH_TEST_RT_LIB_PATH"] = str(pins / "libmesh_test_rt.a")
    (runner.evidence / f"{label}-profiles.json").write_text(json.dumps({
        "combined": combined, "standalone": runtime,
        "MESH_RT_LIB_PATH": env["MESH_RT_LIB_PATH"],
        "MESH_TEST_RT_LIB_PATH": env["MESH_TEST_RT_LIB_PATH"],
        "pinned_meshc": str(pins / "meshc"),
        "CARGO_TARGET_DIR": env["CARGO_TARGET_DIR"],
    }, indent=2) + "\n")
    check_pins(pins, runtime)
    runner.run(f"{label}-pinned-source-version",
               ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], root, env)
    return pins, runtime


def check_pins(pins, hashes):
    require(all(digest(pins / name) == hashes[name] for name in FILES), "pinned artifacts changed")


def check_test_compiler(root, env, pins, hashes):
    check_pins(pins, hashes)
    require(digest(Path(env["CARGO_TARGET_DIR"]) / "debug" / "meshc") == hashes["meshc"],
            "named test compiler does not match attested compiler")
    require(digest(root / "Cargo.lock") == hashes["Cargo.lock"], "Cargo.lock changed")


def final_source(runner, root, label, expected, before):
    after = identity(root, expected)
    (runner.evidence / f"{label}-source-after.json").write_text(json.dumps(after, indent=2) + "\n")
    require(after == before, f"{label}: source/lockfile changed")


def cli(runner, label, pins, env, fixture, opt, scratch):
    slug(label)
    slug(fixture)
    require(opt in ("0", "2"), "unexpected optimization level")
    project = scratch / label
    project.mkdir()
    source = project / "main.mpl"
    shutil.copyfile(HERE / "fixtures" / f"{fixture}.mpl", source)
    expected = (HERE / "fixtures" / f"{fixture}.stdout").read_bytes()
    receipt = runner.evidence / "cli" / label
    receipt.mkdir(parents=True)
    shutil.copyfile(source, receipt / "input.mpl")
    (receipt / "input.sha256").write_text(digest(source) + "\n")
    (receipt / "expected.stdout").write_bytes(expected)
    (receipt / "profile.json").write_text(json.dumps({
        "fixture": fixture, "opt": opt, "meshc": str(pins / "meshc"),
        "MESH_RT_LIB_PATH": env["MESH_RT_LIB_PATH"], "MESH_TEST_RT_LIB_PATH": env["MESH_TEST_RT_LIB_PATH"],
    }, indent=2) + "\n")
    binary = project / "program"
    runner.run(f"{label}-check", [pins / "meshc", "check", source], project, env, timeout=90)
    runner.run(f"{label}-build", [pins / "meshc", "build", source, "--opt-level", opt, "-o", binary],
               project, env, timeout=90)

    def match(output):
        require((output / "stdout").read_bytes() == expected, f"{label}: output mismatch")
        require(not (output / "stderr").read_bytes(), f"{label}: unexpected executable stderr")

    runner.run(f"{label}-execute", [binary], project, env, timeout=90, verify=match)


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
            os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64" and
            os.environ.get("GITHUB_EVENT_NAME") == "push" and os.environ.get("GITHUB_REF") == BRANCH,
            "carrier runs exclusively on its fixed GitHub-hosted Linux push branch")
    lane = os.environ["AUDIT_LANE"]
    expected = LANES[lane]
    workspace = Path(os.environ["GITHUB_WORKSPACE"])
    root, base, carrier = (workspace / part for part in ("source", "base", "carrier"))
    temp = Path(os.environ["RUNNER_TEMP"])
    evidence = temp / "audit-prerequisite-evidence"
    evidence.mkdir()
    scratch = temp / "audit-prerequisite-private"
    scratch.mkdir()
    env = os.environ.copy()
    for key, directory in (("CARGO_HOME", "cargo"), ("TMPDIR", "tmp"),
                           ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_CONFIG_HOME", "xdg-config")):
        path = scratch / directory
        path.mkdir()
        env[key] = str(path)
    runner = Runner(evidence, env)
    try:
        observed_carrier = raw_identity(carrier)
        require(observed_carrier[0] == os.environ["GITHUB_SHA"] and observed_carrier[2:] == (BASE[0],),
                "wrong carrier SHA or sole parent")
        identity(root, expected)
        identity(base, BASE)
        plan = named_plan(lane)
        (evidence / "run.json").write_text(json.dumps({
            "lane": lane, "run": os.environ["GITHUB_RUN_ID"], "attempt": os.environ["GITHUB_RUN_ATTEMPT"],
            "carrier": observed_carrier, "expected_candidate": expected, "expected_base": BASE,
            "named_count": NAMED_COUNTS[lane], "positive_fixtures": POSITIVE[lane],
            "matched_fixture": MATCHED[lane], "matched_order": ORDER,
        }, indent=2) + "\n")
        (evidence / "named-planned.tsv").write_text("gate\tcommand\n" + "".join(
            f"{gate}\t{shlex.join(args)}\n" for gate, args, _ in plan))
        cli_plan = [(f"positive-{fixture}-o{opt}", "candidate", fixture, opt)
                    for fixture in POSITIVE[lane] for opt in ("0", "2")]
        cli_plan += [(f"matched-{i}-{side}", side, MATCHED[lane], "0")
                     for i, side in enumerate(ORDER, 1)]
        (evidence / "cli-planned.tsv").write_text("gate\tside\tfixture\topt\n" + "".join(
            "\t".join(row) + "\n" for row in cli_plan))
        for checker in ("z3", "lean", "leanexport", "con-leche"):
            require(not shutil.which(checker), f"unexpected external checker: {checker}")
        for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_LEANEXPORT",
                    "MESH_VERIFY_CON_LECHE", "MESH_VERIFY_BUILD_BACKEND",
                    "MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH"):
            require(key not in env, f"unexpected override: {key}")
        require(env.get("RUSTUP_TOOLCHAIN") == "1.99.0", "unexpected direct Rust pin")
        (evidence / "environment.json").write_text(json.dumps({
            key: env[key] for key in ("RUSTUP_TOOLCHAIN", "LLVM_SYS_211_PREFIX",
                                      "CARGO_BUILD_JOBS", "CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG",
                                      "CARGO_PROFILE_TEST_DEBUG", "RUST_TEST_THREADS", "INSTA_UPDATE",
                                      "CARGO_HOME", "TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME")
        }, indent=2) + "\n")
        runner.run("host", ["uname", "-sm"], root)
        runner.run("disk-before", ["df", "-h", str(temp)], root)
        runner.run("rustc", ["rustc", "--version", "--verbose"], root,
                   verify=lambda o: require(
                       (o / "stdout").read_text().startswith("rustc 1.99.0 ") and
                       "\ncommit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4\n" in
                       (o / "stdout").read_text() and "\nhost: x86_64-unknown-linux-gnu\n" in
                       (o / "stdout").read_text(), "unexpected rustc version or host"))
        runner.run("cargo", ["cargo", "--version", "--verbose"], root,
                   verify=lambda o: require((o / "stdout").read_text().startswith("cargo 1.99.0 "),
                                            "unexpected cargo version"))
        runner.run("rustfmt", ["rustfmt", "--version"], root)
        llvm_bin = Path(env["LLVM_SYS_211_PREFIX"]) / "bin"
        runner.run("llvm", [llvm_bin / "llvm-config", "--version"], root,
                   verify=lambda o: require((o / "stdout").read_text().strip() == "21.1.8",
                                            "unexpected LLVM version"))
        runner.run("clang", [llvm_bin / "clang", "--version"], root)
        runner.run("lld", [llvm_bin / "ld.lld", "--version"], root)
        guard = install_cargo_guard(scratch)

        # Serial builds on a single runner per candidate; base first, with
        # only its immutable compiler/standalone-runtime tuple retained.
        base_env, base_before = prepare(runner, base, "base", BASE, scratch, guard)
        base_pins, base_hashes = build_and_pin(runner, base, base_env, "base", scratch)
        shutil.rmtree(Path(base_env["CARGO_TARGET_DIR"]))
        cand_env, cand_before = prepare(runner, root, "candidate", expected, scratch, guard)
        cand_pins, cand_hashes = build_and_pin(runner, root, cand_env, "candidate", scratch)
        for gate, args, name in plan:
            check_test_compiler(root, cand_env, cand_pins, cand_hashes)
            runner.run(gate, args, root, cand_env, test=name)
            check_test_compiler(root, cand_env, cand_pins, cand_hashes)
        runner.run("candidate-final-source-version",
                   ["sh", "scripts/verify-meshc-source-version.sh",
                    Path(cand_env["CARGO_TARGET_DIR"]) / "debug/meshc"], root, cand_env)
        side_profiles = {
            "base": (base_pins, base_env, base_hashes),
            "candidate": (cand_pins, cand_env, cand_hashes),
        }
        # Candidate ordinary controls at both levels, followed by three
        # alternating fresh base/candidate O0 pairs on the same runner.
        for gate, side, fixture, opt in cli_plan:
            pins, side_env, hashes = side_profiles[side]
            check_pins(pins, hashes)
            cli(runner, gate, pins, side_env, fixture, opt, scratch)
            check_pins(pins, hashes)
        check_test_compiler(root, cand_env, cand_pins, cand_hashes)
        final_source(runner, root, "candidate", expected, cand_before)
        final_source(runner, base, "base", BASE, base_before)
    finally:
        try:
            runner.run("disk-after", ["df", "-h", str(temp)], root)
        finally:
            shutil.rmtree(scratch)
            require(not scratch.exists(), "private scratch cleanup incomplete")
            (evidence / "cleanup.txt").write_text("Private targets, Cargo home, fixtures and pins removed.\n")
    (evidence / "qualification.txt").write_text(
        f"PASS — {lane}: restricted supplemental ordinary gates only, {NAMED_COUNTS[lane]} named tests, "
        f"{2 * len(POSITIVE[lane])} positive CLI observations and 6 matched O0 observations.\n")


if __name__ == "__main__":
    main()
