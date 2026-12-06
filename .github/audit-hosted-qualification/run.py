"""Run the fixed audit manifests only on disposable GitHub-hosted Linux runners."""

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
BASE = (
    "bff5fc60ada7400c46da8dc996a519f8d8e90e94",
    "b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1",
    "0204b87bcc5a20060b70b1928ac3857804bbf40e",
    "078ccd494bf8c1ca96d88ee0ef41c2b2992055d9",
)
COL = (
    "14f5575e144f2581d46da5c7a51fa58097b99151",
    "3f7722c52ceaabc1a3b01b12997eb034f6028085",
    "b48c1841ce8822b6ddfacf1d2f67ed17b6d1810c",
    BASE[0],
)
STEP3 = (
    "cf86500e150a1bb4bc88cca41a289a452bbb9395",
    "8c8625705886c5d6fc983222954b0a80f6e43208",
    "bde075206551895a897919179fd3ecbf7da20ed5",
)
COMBINED = (
    "e38d99acdb5c8533b4c9e9778dc7e8409a4f9562",
    "38652860e545f98b48586bfd5d171127fff4631a",
    "00620a77ad2730d0b6318d2f880f11c405e5a7e6",
    "88b7ff1641f08b6c34ae3f8df7de2b2ee23a9fb0",
)
LANES = {
    "col-current": COL,
    "col-matched": COL,
    "step3-owners": STEP3,
    "step3-compiler": STEP3,
    "combined": COMBINED,
}
BUILD = "cargo build --locked --offline -p meshc -p mesh-rt -p mesh-test-rt"
RUNTIME_BUILD = "cargo build --locked --offline -p mesh-rt -p mesh-test-rt"
FILES = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")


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
    require((head, tree, *parents) == expected, f"unexpected source identity: {root}")
    require(not capture(["git", "status", "--porcelain"], root), f"dirty source: {root}")
    return {"head": head, "tree": tree, "parents": parents, "lock_sha256": digest(root / "Cargo.lock")}


class Runner:
    def __init__(self, evidence, env):
        self.evidence = evidence
        self.env = env
        (evidence / "gates").mkdir(parents=True)
        (evidence / "results.tsv").write_text("gate\texit\tseconds\tverdict\n")

    def run(self, gate, command, cwd, env=None, timeout=1800, verify=None):
        args = shlex.split(command) if isinstance(command, str) else [str(a) for a in command]
        output = self.evidence / "gates" / gate
        output.mkdir()
        (output / "command.txt").write_text(f"cwd={cwd}\n{shlex.join(args)}\n")
        start = time.monotonic()
        verdict = "FAIL"
        status = "NOT_STARTED"
        try:
            with (output / "stdout").open("wb") as stdout, (output / "stderr").open("wb") as stderr:
                process = subprocess.Popen(args, cwd=cwd, env=env or self.env,
                                           stdout=stdout, stderr=stderr, start_new_session=True)
                try:
                    status = process.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                    status = "TIMEOUT"
            require(status == 0, f"{gate}: {status}")
            if args[:2] == ["cargo", "test"]:
                index = args.index("--")
                name = args[index - 1]
                require("--exact" in args[index + 1:], f"non-exact test: {gate}")
                stdout = (output / "stdout").read_text()
                require("running 1 test" in stdout and f"test {name} ..." in stdout and
                        "test result: ok. 1 passed; 0 failed; 0 ignored;" in stdout,
                        f"{gate}: expected a real single-test pass")
            if verify:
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


def read_manifest(name, count):
    rows = [line.split("\t", 1) for line in (MANIFESTS / name).read_text().splitlines()]
    require(len(rows) == count and len({row[0] for row in rows}) == count and
            len({row[1] for row in rows}) == count, f"ledger count or uniqueness: {name}")
    return rows


def prepare(runner, root, label, expected, scratch, llvm):
    before = identity(root, expected)
    (runner.evidence / f"{label}-source-before.json").write_text(json.dumps(before, indent=2) + "\n")
    env = runner.env.copy()
    env["CARGO_TARGET_DIR"] = str(scratch / f"{label}-target")
    if llvm:
        env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(root / "scripts/ci-x86_64-linux-gnu-clang")
    # The only online Cargo operation is the dependency download. The lockfile
    # and source identity are checked again before any build or test.
    env.pop("CARGO_NET_OFFLINE", None)
    runner.run(f"{label}-fetch", "cargo fetch --locked --target x86_64-unknown-linux-gnu", root, env)
    require(identity(root, expected) == before, "source changed during dependency fetch")
    env["CARGO_NET_OFFLINE"] = "true"
    return env, before


def compiler_hashes(root, env):
    return {name: digest(Path(env["CARGO_TARGET_DIR"]) / "debug" / name) for name in FILES} | {
        "Cargo.lock": digest(root / "Cargo.lock"),
    }


def pin_runtime(runner, root, env, label, scratch):
    combined = compiler_hashes(root, env)
    runner.run(f"{label}-runtime-only-build", RUNTIME_BUILD, root, env)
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
    (runner.evidence / f"{label}-profiles.json").write_text(
        json.dumps({"combined": combined, "runtime_only": runtime}, indent=2) + "\n")
    runner.run(f"{label}-pinned-source-version",
               ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], root, env)
    return pins, runtime


def check_pins(pins, hashes):
    require(all(digest(pins / name) == hashes[name] for name in FILES), "pinned artifacts changed")


def final_source(runner, root, label, expected, before):
    after = identity(root, expected)
    (runner.evidence / f"{label}-source-after.json").write_text(json.dumps(after, indent=2) + "\n")
    require(after == before, f"{label}: source/lockfile changed")


def cli(runner, label, pins, env, source, oracle, opt, scratch):
    project = scratch / label
    project.mkdir()
    fixture = project / "main.mpl"
    fixture.write_text(source)
    expected = oracle.encode()
    receipt = runner.evidence / "cli" / label
    receipt.mkdir(parents=True)
    (receipt / "input.mpl").write_text(source)
    (receipt / "expected.stdout").write_bytes(expected)
    (receipt / "input.sha256").write_text(digest(fixture) + "\n")
    binary = project / "program"
    runner.run(f"{label}-check", [pins / "meshc", "check", fixture], project, env, timeout=90)
    runner.run(f"{label}-build", [pins / "meshc", "build", fixture, "--opt-level", opt, "-o", binary],
               project, env, timeout=90)
    def match(output):
        require((output / "stdout").read_bytes() == expected, f"{label}: output mismatch")
        require(not (output / "stderr").read_bytes(), f"{label}: unexpected executable stderr")
    runner.run(f"{label}-execute", [binary], project, env, timeout=90, verify=match)


def wrap_source():
    # Fresh candidate-only finite positive operations, including wrapping totals.
    # The parent never builds or executes these inputs.
    groups = [
        ("pos", [3200000000000000000, 3100000000000000000, 3000000000000000000, 250000000000000000]),
        ("neg", [-3300000000000000000, -3100000000000000000, -3000000000000000000]),
        ("small", [-13, 5, -6]),
    ]
    lines = ["fn main() do",
             "  let empty :: List<Int> = []",
             '  println("#{Iter.sum(Iter.from(empty))}")']
    values = [0]
    for name, items in groups:
        lines.append(f"  let {name} :: List<Int> = {items}")
        lines.append('  println("#{Iter.sum(Iter.from(' + name + '))}")')
        lines.append('  println("#{Iter.reduce(Iter.from(' + name + '), 0, fn a, x -> a + x end)}")')
        number = ((sum(items) + 2**63) % 2**64) - 2**63
        values.extend([number, number])
    lines.extend([
        '  println("#{Iter.from(small) |> Iter.map(fn x -> x + 2 end) |> Iter.sum()}")',
        "end",
    ])
    values.append(sum(n + 2 for n in groups[-1][1]))
    return "\n".join(lines) + "\n", "".join(f"{v}\n" for v in values)


MATCHED = """fn main() do
  let xs :: List<Int> = [12, -7, 28, 4, -11, 19, 6]
  let scalar = 12 + (-7) + 28 + 4 + (-11) + 19 + 6
  println("#{scalar}")
  println("#{Iter.sum(Iter.from(xs))}")
  println("#{Iter.reduce(Iter.from(xs), 0, fn a, x -> a + x end)}")
end
"""


def require_clean_final_compiler(root, env, pins, hashes):
    check_pins(pins, hashes)
    require(digest(Path(env["CARGO_TARGET_DIR"]) / "debug" / "meshc") == hashes["meshc"],
            "test build changed the attested compiler")
    require(digest(root / "Cargo.lock") == hashes["Cargo.lock"], "Cargo.lock changed")


def lsp_tree(output):
    forbidden = {"meshc", "mesh-codegen", "mesh-verify-core", "mesh-rt", "mesh-test-rt"}
    found = {line.split()[0] for line in (output / "stdout").read_text().splitlines() if line.strip()}
    require("mesh-lsp" in found, "missing LSP dependency tree")
    require(not (found & forbidden), f"unexpected LSP dependency: {found & forbidden}")


def retain_stdio(root, evidence, check):
    path = root / ".tmp/lsp"
    traces = sorted(path.rglob("*.trace.log"))
    errors = sorted(path.rglob("*.stderr.log"))
    for log in traces + errors:
        target = evidence / "stdio" / log.relative_to(path)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(log, target)
    if check:
        require(len(traces) == len(errors) == 7, "expected seven real stdio sessions")
        require(all(log.read_text(encoding="utf-8").strip() not in {"", "<empty trace>"} for log in traces),
                "empty or non-UTF8 trace")
        require(all(log.stat().st_size == 0 for log in errors), "nonempty server stderr")
        require(len({p.parent for p in traces}) == 7 and
                {p.parent for p in traces} == {p.parent for p in errors}, "missing paired stdio log")


def step3(runner, root, env, lane, scratch):
    rows = read_manifest("step3.tsv", 67)
    compiler = lane == "step3-compiler"
    # Route all meshc/CLI/Boot controls together. Owners run on a separate
    # clean runner; no artifacts or compiler from that job are reused.
    def compiler_gate(row):
        gate, command = row
        return ("-p meshc " in command or gate.startswith("boot-") or
                gate in {"exact-build", "identity", "final-identity", "sc5"})
    own = [(gate, cmd) for gate, cmd in rows if compiler_gate((gate, cmd)) == compiler]
    (runner.evidence / "planned.tsv").write_text("".join(f"{g}\t{c}\n" for g, c in own))
    if not compiler:
        for gate, command in own:
            runner.run(gate, command, root, env, verify=lsp_tree if gate == "lsp-tree" else None)
        return
    # Move build+identity before all tests that can link or invoke meshc.
    commands = dict(own)
    runner.run("exact-build", commands["exact-build"], root, env)
    runner.run("identity", commands["identity"], root, env)
    pins, hashes = pin_runtime(runner, root, env, "step3", scratch)
    complete = False
    try:
        for gate, command in own:
            if gate not in {"exact-build", "identity", "final-identity"}:
                runner.run(gate, command, root, env)
        runner.run("final-identity", commands["final-identity"], root, env)
        require_clean_final_compiler(root, env, pins, hashes)
        complete = True
    finally:
        retain_stdio(root, runner.evidence, complete)


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and
            os.environ.get("RUNNER_OS") == "Linux" and
            os.environ.get("GITHUB_EVENT_NAME") == "push" and
            os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-hosted-qualification-bff5",
            "carrier runs exclusively on its pinned GitHub-hosted push branch")
    lane = os.environ["AUDIT_LANE"]
    expected = LANES[lane]
    root = Path(os.environ["GITHUB_WORKSPACE"]) / "source"
    carrier = root.parent / "carrier"
    temp = Path(os.environ["RUNNER_TEMP"])
    evidence = temp / "audit-evidence"
    evidence.mkdir()
    scratch = temp / "audit-private"
    scratch.mkdir()
    env = os.environ.copy()
    env["CARGO_HOME"] = str(scratch / "cargo")
    env["TMPDIR"] = str(scratch / "tmp")
    Path(env["TMPDIR"]).mkdir()
    require(capture(["git", "rev-parse", "HEAD"], carrier) == os.environ["GITHUB_SHA"], "wrong carrier")
    carrier_raw = capture(["git", "cat-file", "-p", "HEAD"], carrier).split("\n\n", 1)[0]
    require([p[7:] for p in carrier_raw.splitlines() if p.startswith("parent ")] == [BASE[0]],
            "carrier must have the exact requested base as sole parent")
    runner = Runner(evidence, env)
    (evidence / "run.json").write_text(json.dumps({
        "lane": lane, "run": os.environ["GITHUB_RUN_ID"], "attempt": os.environ["GITHUB_RUN_ATTEMPT"],
        "carrier": os.environ["GITHUB_SHA"], "expected_source": expected,
    }, indent=2) + "\n")
    for name in ("step3.tsv", "combined.tsv", "col.tsv"):
        shutil.copyfile(MANIFESTS / name, evidence / name)
    # Mirror the repository's checker-free admission, with no override paths.
    for name in ("z3", "lean", "leanexport", "con-leche"):
        require(not shutil.which(name), f"unexpected external checker: {name}")
    for name in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_LEANEXPORT",
                 "MESH_VERIFY_CON_LECHE", "MESH_VERIFY_BUILD_BACKEND",
                 "MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH"):
        require(name not in env, f"unexpected override: {name}")
    # Ref movement must stop before any Cargo command on either source.
    identity(root, expected)
    if lane == "col-matched":
        identity(root.parent / "base", BASE)
    (evidence / "environment.json").write_text(json.dumps({
        key: env[key] for key in ("CARGO_BUILD_JOBS", "CARGO_INCREMENTAL",
                                  "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG",
                                  "RUST_TEST_THREADS", "INSTA_UPDATE", "CARGO_HOME", "TMPDIR")
    }, indent=2) + "\n")
    runner.run("host", ["uname", "-sm"], root)
    runner.run("disk-before", ["df", "-h", str(temp)], root)
    runner.run("rustc", ["rustc", "--version", "--verbose"], root,
               verify=lambda o: require(
                   (o / "stdout").read_text().startswith("rustc 1.99.0 ") and
                   "\ncommit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4\n" in (o / "stdout").read_text() and
                   "\nhost: x86_64-unknown-linux-gnu\n" in (o / "stdout").read_text(),
                   "unexpected rustc version or host"))
    runner.run("cargo", ["cargo", "--version", "--verbose"], root)
    runner.run("rustfmt", ["rustfmt", "--version"], root)
    llvm = lane in {"col-current", "col-matched", "step3-compiler"}
    if llvm:
        llvm_bin = Path(env["LLVM_SYS_211_PREFIX"]) / "bin"
        runner.run("llvm", [llvm_bin / "llvm-config", "--version"], root,
                   verify=lambda o: require((o / "stdout").read_text().strip() == "21.1.8",
                                            "unexpected LLVM version"))
        runner.run("clang", [llvm_bin / "clang", "--version"], root)
        runner.run("lld", [llvm_bin / "ld.lld", "--version"], root)
    try:
        if lane == "col-matched":
            # Keep only immutable compiler/runtime pins after each separate
            # build: at most one large Cargo target on this runner at a time.
            sides = {}
            for label, path, source in (("parent", root.parent / "base", BASE), ("candidate", root, COL)):
                side_env, before = prepare(runner, path, label, source, scratch, True)
                runner.run(f"{label}-combined-build", BUILD, path, side_env)
                pins, hashes = pin_runtime(runner, path, side_env, label, scratch)
                del_target = Path(side_env["CARGO_TARGET_DIR"])
                shutil.rmtree(del_target)
                sides[label] = (path, source, before, side_env, pins, hashes)
            order = ("parent", "candidate", "candidate", "parent", "parent", "candidate")
            for i, label in enumerate(order, 1):
                _, _, _, side_env, pins, hashes = sides[label]
                check_pins(pins, hashes)
                cli(runner, f"matched-{i}-{label}", pins, side_env, MATCHED, "51\n51\n51\n", "0", scratch)
            for label, (path, source, before, _, pins, hashes) in sides.items():
                check_pins(pins, hashes)
                final_source(runner, path, label, source, before)
        else:
            source_env, before = prepare(runner, root, "source", expected, scratch, llvm)
            if lane == "combined":
                for gate, command in read_manifest("combined.tsv", 40):
                    runner.run(gate, command, root, source_env)
            elif lane.startswith("step3-"):
                step3(runner, root, source_env, lane, scratch)
            elif lane == "col-current":
                runner.run("combined-build", BUILD, root, source_env)
                pins, hashes = pin_runtime(runner, root, source_env, "col", scratch)
                for gate, command in read_manifest("col.tsv", 5):
                    runner.run(gate, command, root, source_env)
                fixture, oracle = wrap_source()
                for opt in ("0", "2"):
                    cli(runner, f"candidate-wrap-O{opt}", pins, source_env, fixture, oracle, opt, scratch)
                require_clean_final_compiler(root, source_env, pins, hashes)
                runner.run("final-source-version",
                           ["sh", "scripts/verify-meshc-source-version.sh",
                            Path(source_env["CARGO_TARGET_DIR"]) / "debug/meshc"], root, source_env)
            final_source(runner, root, "source", expected, before)
    finally:
        try:
            runner.run("disk-after", ["df", "-h", str(temp)], root)
        finally:
            shutil.rmtree(scratch)
            require(not scratch.exists(), "private scratch cleanup incomplete")
            (evidence / "cleanup.txt").write_text("Private build targets, Cargo home, temp programs and pins removed; runner is disposable.\n")
    (evidence / "qualification.txt").write_text("PASS — all required lane gates and identities\n")


if __name__ == "__main__":
    main()
