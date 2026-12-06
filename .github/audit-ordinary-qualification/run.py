"""CI-only fixed ordinary qualification. No user-supplied commands or selectors."""

from dataclasses import dataclass
from enum import Enum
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
BRANCH = "refs/heads/audit/ci-ordinary-qualification-bff5-r3"
PRS = (94, 95, 97, 99, 102, 103, 104, 105, 106, 107, 110, 112, 113, 115)
FILES = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")
COMBINED = ("build", "--locked", "--offline", "-p", "meshc", "-p", "mesh-rt", "-p", "mesh-test-rt")
STANDALONE = ("build", "--locked", "--offline", "-p", "mesh-rt", "-p", "mesh-test-rt")
TARGETS = {
    "mesh-verify-core": {"scalar_reference"},
    "meshc": {"e2e", "e2e_native_verification", "e2e_scalar_audit", "e2e_language_fixes",
              "e2e_codegen_edges", "e2e_performance", "e2e_supervisors"},
    "mesh-parser": {"parser_tests"},
    "mesh-typeck": {"lib", "traits", "edge_cases", "inference", "supervisors"},
    "mesh-pkg": {"lib"}, "mesh-codegen": {"lib"}, "mesh-fmt": {"lib"},
    "mesh-diagnostics": {"artifacts"},
}


def require(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def shape(obj, fields):
    require(isinstance(obj, dict) and set(obj) == set(fields), f"invalid manifest fields: {fields}")
    return obj


def token(value, pattern):
    require(isinstance(value, str) and re.fullmatch(pattern, value), f"invalid token: {value!r}")
    return value


def sha(value):
    return token(value, r"[0-9a-f]{40}")


@dataclass(frozen=True)
class Identity:
    head: str
    tree: str
    parents: tuple[str, ...]

    @classmethod
    def read(cls, row):
        shape(row, ("head", "tree", "parents"))
        require(isinstance(row["parents"], list) and len(row["parents"]) in {1, 2}, "invalid parents")
        return cls(sha(row["head"]), sha(row["tree"]), tuple(map(sha, row["parents"])))


@dataclass(frozen=True)
class Named:
    package: str
    target: str
    name: str

    @classmethod
    def read(cls, row):
        require(isinstance(row, list) and len(row) == 3, "invalid named selector")
        package, target, name = row
        require(package in TARGETS and target in TARGETS[package], "unknown package/target")
        return cls(package, target, token(name, r"[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*"))

    def command(self):
        target = ["--lib"] if self.target == "lib" else ["--test", self.target]
        return ["test", "--locked", "--offline", "-p", self.package, *target,
                self.name, "--", "--exact", "--test-threads=1"]


BOOT = (
    Named("mesh-verify-core", "scalar_reference", "fixed_scalar_examples"),
    Named("meshc", "e2e_native_verification", "native_scalar_model_matches_compiled_machine_arithmetic"),
    Named("meshc", "e2e_scalar_audit", "native_scalar_laws_and_every_reported_witness_agree_with_compiled_results"),
)
SC5 = Named("meshc", "e2e_performance", "e2e_performance")
COMMON = (
    Named("mesh-typeck", "edge_cases", "duplicate_clause_and_closure_parameters_are_rejected"),
    Named("mesh-typeck", "inference", "for_map_entry_bindings_accept_names_and_wildcards"),
    Named("mesh-parser", "parser_tests", "identifier_headed_parameter_patterns"),
    Named("meshc", "e2e_language_fixes", "valid_map_entry_binders_bind_values_at_both_optimization_levels"),
    Named("meshc", "e2e_language_fixes", "valid_top_level_let_and_for_patterns_still_bind_values"),
    Named("meshc", "e2e_codegen_edges", "short_circuit_return_break_and_continue_only_when_taken"),
    Named("meshc", "e2e", "e2e_optimization_levels"),
)


class Mode(str, Enum):
    RUN = "run"
    COMPILE = "compile"
    CHECK = "check"


@dataclass(frozen=True)
class Diagnostic:
    code: str
    message: str
    file: str | None = None
    span: tuple[int, int] | None = None

    @classmethod
    def read(cls, row):
        shape(row, ("code", "message", "file", "span"))
        span = row["span"]
        require(span is None or (isinstance(span, list) and len(span) == 2 and
                all(type(n) is int for n in span) and 0 <= span[0] < span[1]), "invalid diagnostic span")
        require(isinstance(row["message"], str) and row["message"], "empty diagnostic message")
        require(row["file"] is None or isinstance(row["file"], str), "invalid diagnostic file")
        return cls(token(row["code"], r"[A-Z][0-9]{4}"), row["message"], row["file"],
                   tuple(span) if span is not None else None)


@dataclass(frozen=True)
class Program:
    label: str
    files: dict[str, str]
    mode: Mode
    stdout: str | None
    diagnostics: tuple[Diagnostic, ...]

    @classmethod
    def read(cls, row):
        shape(row, ("label", "files", "mode", "stdout", "diagnostics"))
        label = token(row["label"], r"[a-z][a-z0-9-]{0,60}")
        files = row["files"]
        require(isinstance(files, dict) and "main.mpl" in files and len(files) <= 8, "invalid project")
        for name, source in files.items():
            token(name, r"(?:[a-z][a-z0-9_]*/)*[a-z][a-z0-9_]*\.mpl")
            require(isinstance(source, str) and 0 < len(source) < 12000 and source.endswith("\n"), "invalid source")
        mode = Mode(row["mode"])
        require(isinstance(row["diagnostics"], list), "diagnostic list required")
        diagnostics = tuple(Diagnostic.read(d) for d in row["diagnostics"])
        require((mode == Mode.RUN) == isinstance(row["stdout"], str), "stdout oracle required only for run")
        require((mode == Mode.CHECK) == bool(diagnostics), "check-only requires a diagnostic oracle")
        require(all(d.file is None or d.file in files for d in diagnostics), "diagnostic outside fixture")
        return cls(label, files, mode, row["stdout"], diagnostics)


@dataclass(frozen=True)
class Lane:
    pr: int
    id: str
    source: Identity
    owners: tuple[Named, ...]
    affected: tuple[Program, ...]
    matched: Program
    holds: tuple[str, ...]


def load():
    revisions = shape(json.loads((HERE / "revisions.json").read_text()), ("base", "lanes"))
    base = Identity.read(revisions["base"])
    plans = json.loads((HERE / "gates.json").read_text())
    require(tuple(sorted(map(int, plans))) == PRS, "wrong manifest PR set")
    lanes = {}
    for row in revisions["lanes"]:
        shape(row, ("pr", "id", "source"))
        pr = row["pr"]
        require(type(pr) is int and pr in PRS and pr not in lanes, "unexpected/duplicate PR")
        source = Identity.read(row["source"])
        require(len(source.parents) == 2 and source.parents[1] == base.head, "not current-base source")
        plan = shape(plans[str(pr)], ("owners", "affected", "matched", "holds"))
        owners = tuple(Named.read(n) for n in plan["owners"])
        affected = tuple(Program.read(p) for p in plan["affected"])
        matched = Program.read(plan["matched"])
        require(owners and affected and any(p.mode == Mode.RUN for p in affected), "missing ordinary coverage")
        require(len(set((*BOOT, *COMMON, *owners, SC5))) == len(BOOT) + len(COMMON) + len(owners) + 1,
                "duplicate exact selector")
        require(matched.mode == Mode.RUN and len({p.label for p in (*affected, matched)}) == len(affected) + 1,
                "invalid/duplicate matched project")
        holds = plan["holds"]
        require(isinstance(holds, list) and all(isinstance(h, str) and h for h in holds), "invalid hold")
        lanes[pr] = Lane(pr, token(row["id"], r"[A-Z0-9-]+"), source, owners, affected, matched, tuple(holds))
    require(tuple(sorted(lanes)) == PRS, "incomplete revision manifest")
    return base, lanes


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def capture(args, cwd):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def identity(root, expected):
    head = capture(["git", "rev-parse", "HEAD"], root)
    raw = capture(["git", "cat-file", "-p", "HEAD"], root).split("\n\n", 1)[0]
    tree = next(line[5:] for line in raw.splitlines() if line.startswith("tree "))
    parents = tuple(line[7:] for line in raw.splitlines() if line.startswith("parent "))
    require(Identity(head, tree, parents) == expected, f"unexpected source identity: {root}")
    require(not capture(["git", "status", "--porcelain"], root), f"dirty source: {root}")
    return {"head": head, "tree": tree, "parents": list(parents), "lock_sha256": digest(root / "Cargo.lock")}


def out(path, name, value):
    (path / name).write_text(json.dumps(value, indent=2) + "\n")


class Runner:
    def __init__(self, evidence, env, cargo):
        self.evidence, self.env, self.cargo = evidence, env, cargo
        (evidence / "gates").mkdir()
        (evidence / "results.tsv").write_text("gate\texit\tseconds\tverdict\n")
        (evidence / "named-counts.tsv").write_text("gate\tpackage\ttarget\tname\tpassed\tfailed\tignored\n")
        self.serial = 0

    def run(self, gate, command, cwd, env=None, timeout=1800, expected=0, verify=None):
        args = [str(a) for a in command]
        # Canonical path components, never raw libtest names with ::.
        name = token(gate, r"[a-zA-Z0-9_-]{1,100}")
        self.serial += 1
        output = self.evidence / "gates" / f"{self.serial:03d}-{name}"
        output.mkdir()
        (output / "command.txt").write_text(f"cwd={cwd}\n{shlex.join(args)}\n")
        start = time.monotonic()
        status, verdict = "NOT_STARTED", "FAIL"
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
            require(status == expected, f"{gate}: exit {status}, expected {expected}")
            if verify:
                verify(output)
            verdict = "PASS"
            return output
        finally:
            elapsed = time.monotonic() - start
            with (self.evidence / "results.tsv").open("a") as stream:
                stream.write(f"{output.name}\t{status}\t{elapsed:.6f}\t{verdict}\n")
            print(f"{gate}: {verdict} (exit {status}, {elapsed:.3f}s)", flush=True)

    def cargo_run(self, gate, args, root, env, **kwargs):
        return self.run(gate, [self.cargo, *args], root, env, **kwargs)

    def named(self, gate, selector, root, env):
        def exact(output):
            stdout = (output / "stdout").read_text()
            # Default libtest capture intentionally kept: --nocapture can put
            # arbitrary test stdout between the test name and its final 'ok'.
            # Verify a whole one-test execution, not a substring or exit only.
            require(re.findall(r"^running (\d+) tests?\s*$", stdout, re.M) == ["1"], "wrong actual test count")
            require(re.findall(r"^test (.+) \.\.\. ok\s*$", stdout, re.M) == [selector.name],
                    f"wrong actual named test: {selector.name}")
            require(len(re.findall(r"^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out;.*$",
                                   stdout, re.M)) == 1, "missing exact one-test result")
        self.cargo_run(gate, selector.command(), root, env, verify=exact)
        with (self.evidence / "named-counts.tsv").open("a") as stream:
            stream.write(f"{gate}\t{selector.package}\t{selector.target}\t{selector.name}\t1\t0\t0\n")


def hashes(directory):
    return {name: digest(directory / name) for name in FILES}


def prepare(runner, root, label, expected, scratch):
    before = identity(root, expected)
    out(runner.evidence, f"{label}-source-before.json", before)
    env = runner.env.copy()
    target = scratch / f"{label}-target"
    env["CARGO_TARGET_DIR"] = str(target)
    env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(root / "scripts/ci-x86_64-linux-gnu-clang")
    env.pop("CARGO_NET_OFFLINE", None)
    runner.cargo_run(label + "-fetch", ["fetch", "--locked", "--target", "x86_64-unknown-linux-gnu"], root, env)
    require(identity(root, expected) == before, "fetch changed source")
    env["CARGO_NET_OFFLINE"] = "true"
    return env, target, before


def check_pins(pins, expected):
    require(hashes(pins) == expected, "immutable pins changed")


def build_profiles(runner, root, label, env, target, scratch):
    runner.cargo_run(label + "-combined-build", COMBINED, root, env)
    combined = hashes(target / "debug")
    runner.cargo_run(label + "-standalone-build", STANDALONE, root, env)
    standalone = hashes(target / "debug")
    require(combined["meshc"] == standalone["meshc"], "standalone build changed compiler")
    pins = scratch / (label + "-pins")
    pins.mkdir()
    for name in FILES:
        shutil.copy2(target / "debug" / name, pins / name)
        (pins / name).chmod(0o555 if name == "meshc" else 0o444)
    pins.chmod(0o555)
    check_pins(pins, standalone)
    env["MESH_RT_LIB_PATH"] = str(pins / "libmesh_rt.a")
    env["MESH_TEST_RT_LIB_PATH"] = str(pins / "libmesh_test_rt.a")
    out(runner.evidence, f"{label}-profiles.json",
        {"combined": combined, "standalone": standalone, "selected": "standalone", "pins": str(pins),
         "link_inputs": {k: env[k] for k in ("MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH")}})
    runner.run(label + "-source-version", ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], root, env)
    return pins, standalone, combined


def finish_profiles(runner, root, label, env, target, pins, standalone, combined):
    runner.cargo_run(label + "-standalone-repeat", STANDALONE, root, env)
    repeat = hashes(target / "debug")
    require(repeat == standalone, f"{label}: standalone profile drift")
    runner.cargo_run(label + "-combined-restore", COMBINED, root, env)
    restored = hashes(target / "debug")
    require(restored == combined, f"{label}: combined profile drift")
    check_pins(pins, standalone)
    out(runner.evidence, f"{label}-profiles-final.json", {"standalone_repeat": repeat, "combined_restore": restored})
    runner.run(label + "-final-source-version", ["sh", "scripts/verify-meshc-source-version.sh", pins / "meshc"], root, env)


def clean_check(output):
    require(not (output / "stdout").read_bytes() and not (output / "stderr").read_bytes(),
            "unexpected checker output")


def program(runner, tag, p, pins, env, scratch, opt=None):
    project = scratch / tag
    project.mkdir()
    receipt = runner.evidence / "programs" / tag
    receipt.mkdir(parents=True)
    for name, source in p.files.items():
        for root in (project, receipt / "sources"):
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(source)
    out(receipt, "input-hashes.json", {name: digest(project / name) for name in p.files})
    if p.mode == Mode.CHECK:
        def diagnostics(output):
            require(not (output / "stdout").read_bytes(), "diagnostic stdout not empty")
            rows = [json.loads(line) for line in (output / "stderr").read_text().splitlines() if line.strip()]
            require(len(rows) == len(p.diagnostics), "wrong diagnostic count")
            for actual, expected in zip(rows, p.diagnostics):
                require(actual["code"] == expected.code and actual["severity"] == "error" and
                        actual["message"] == expected.message, "ordinary diagnostic mismatch")
                if expected.file:
                    require(Path(actual["file"]) == project / expected.file, "wrong diagnostic file")
                if expected.span:
                    require((actual["spans"][0]["start"], actual["spans"][0]["end"]) == expected.span,
                            "wrong diagnostic span")
        runner.run(tag + "-check", [pins / "meshc", "check", "--json", project], project, env,
                   timeout=90, expected=1, verify=diagnostics)
        return
    require(opt in {"0", "2"}, "invalid optimization")
    runner.run(tag + "-check", [pins / "meshc", "check", "--json", project], project, env,
               timeout=90, verify=clean_check)
    binary = project / "program"
    runner.run(tag + "-build", [pins / "meshc", "build", project, "--opt-level", opt, "-o", binary],
               project, env, timeout=90)
    require(binary.is_file() and os.access(binary, os.X_OK), "missing fresh executable")
    (receipt / "binary.sha256").write_text(digest(binary) + "\n")
    if p.mode == Mode.RUN:
        expected = p.stdout.encode()
        (receipt / "expected.stdout").write_bytes(expected)
        def match(output):
            require((output / "stdout").read_bytes() == expected, "semantic stdout mismatch")
            require(not (output / "stderr").read_bytes(), "unexpected native stderr")
        runner.run(tag + "-run", [binary], project, env, timeout=90, verify=match)


def final_source(runner, root, label, expected, before):
    after = identity(root, expected)
    out(runner.evidence, f"{label}-source-after.json", after)
    require(after == before, "source/lock changed")


def main():
    require(os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("RUNNER_OS") == "Linux" and os.environ.get("RUNNER_ARCH") == "X64"
            and os.environ.get("GITHUB_EVENT_NAME") == "push" and os.environ.get("GITHUB_REF") == BRANCH,
            "only the fixed GitHub-hosted push branch may execute")
    base, lanes = load()
    lane = lanes[int(os.environ["ORDINARY_PR"])]
    workspace = Path(os.environ["GITHUB_WORKSPACE"])
    carrier, source, base_root = (workspace / name for name in ("carrier", "source", "base"))
    temp = Path(os.environ["RUNNER_TEMP"])
    evidence = temp / "ordinary-evidence"
    scratch = temp / "ordinary-private"
    scratch.mkdir()
    env = os.environ.copy()
    cargo = shutil.which("cargo")
    require(cargo is not None, "missing installed cargo")
    env["CARGO_HOME"] = str(scratch / "cargo")
    env["TMPDIR"] = str(scratch / "tmp")
    Path(env["TMPDIR"]).mkdir()
    require(capture(["git", "rev-parse", "HEAD"], carrier) == os.environ["GITHUB_SHA"], "wrong carrier SHA")
    raw = capture(["git", "cat-file", "-p", "HEAD"], carrier).split("\n\n", 1)[0]
    require([p[7:] for p in raw.splitlines() if p.startswith("parent ")] == [base.head],
            "carrier must have exact base as sole parent")
    identity(source, lane.source)
    identity(base_root, base)
    for name in ("z3", "lean", "leanexport", "con-leche"):
        require(not shutil.which(name), f"unexpected external checker: {name}")
    for name in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_LEANEXPORT", "MESH_VERIFY_CON_LECHE",
                 "MESH_VERIFY_BUILD_BACKEND", "MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH", "RUSTFLAGS",
                 "RUSTC_WRAPPER", "CARGO_ENCODED_RUSTFLAGS"):
        require(name not in env, f"unexpected override {name}")
    # The reviewed E2E helper launches bare cargo build for these two runtime
    # crates. Permit exactly that argv, insert locked/offline, reject all other
    # nested Cargo invocations. Outer Cargo always uses its absolute path.
    shim = scratch / "shim"
    shim.mkdir()
    wrapper = shim / "cargo"
    wrapper.write_text("#!/bin/sh\nset -eu\n"
                       "if [ \"$#\" = 5 ] && [ \"$1 $2 $3 $4 $5\" = 'build -p mesh-rt -p mesh-test-rt' ]; then\n"
                       f"  exec {shlex.quote(cargo)} build --locked --offline -p mesh-rt -p mesh-test-rt\n"
                       "fi\nprintf '%s\\n' 'unexpected nested Cargo invocation' >&2\nexit 64\n")
    wrapper.chmod(0o555)
    env["PATH"] = str(Path(env["LLVM_SYS_211_PREFIX"]) / "bin") + os.pathsep + env["PATH"]
    runner = Runner(evidence, env, cargo)
    out(evidence, "run.json", {"pr": lane.pr, "id": lane.id, "run": env["GITHUB_RUN_ID"],
                              "attempt": env["GITHUB_RUN_ATTEMPT"], "carrier": env["GITHUB_SHA"],
                              "expected_source": lane.source.__dict__, "expected_base": base.__dict__,
                              "holds": lane.holds, "runner": env.get("RUNNER_NAME"),
                              "image": env.get("ImageOS"), "image_version": env.get("ImageVersion")})
    for name in ("revisions.json", "gates.json"):
        shutil.copyfile(HERE / name, evidence / name)
    out(evidence, "environment.json", {key: env[key] for key in (
        "CARGO_BUILD_JOBS", "CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG",
        "RUST_TEST_THREADS", "INSTA_UPDATE", "RUSTUP_TOOLCHAIN", "CARGO_HOME", "TMPDIR", "LLVM_SYS_211_PREFIX")})
    runner.run("host", ["uname", "-a"], source)
    runner.run("cpu", ["lscpu"], source)
    runner.run("memory", ["free", "-b"], source)
    runner.run("disk-before", ["df", "-h", str(temp)], source)
    def rust(output):
        lines = (output / "stdout").read_text().splitlines()
        require(lines[0].startswith("rustc 1.99.0 (b940084d7 ") and
                "release: 1.99.0" in lines and
                "commit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4" in lines and
                "host: x86_64-unknown-linux-gnu" in lines, "wrong exact rustc release/commit/host")
    runner.run("rustc", ["rustc", "--version", "--verbose"], source, verify=rust)
    runner.cargo_run("cargo", ["--version", "--verbose"], source, env)
    runner.run("rustfmt", ["rustfmt", "--version"], source)
    llvm = Path(env["LLVM_SYS_211_PREFIX"]) / "bin"
    runner.run("llvm", [llvm / "llvm-config", "--version"], source,
               verify=lambda o: require((o / "stdout").read_text().strip() == "21.1.8", "wrong LLVM"))
    runner.run("clang", [llvm / "clang", "--version"], source)
    runner.run("lld", [llvm / "ld.lld", "--version"], source)
    sides = {}
    try:
        for label, root, expected in (("base", base_root, base), ("candidate", source, lane.source)):
            side_env, target, before = prepare(runner, root, label, expected, scratch)
            pins, standalone, combined = build_profiles(runner, root, label, side_env, target, scratch)
            if label == "candidate":
                runner.cargo_run("format", ["fmt", "--all", "--", "--check"], root, side_env)
                for i, selector in enumerate((*BOOT, *lane.owners, *COMMON, SC5), 1):
                    check_pins(pins, standalone)
                    test_env = side_env | {"PATH": str(shim) + os.pathsep + side_env["PATH"]}
                    runner.named(f"named-{i:02d}", selector, root, test_env)
                    require(digest(target / "debug" / "meshc") == standalone["meshc"],
                            "named test rebuilt a different compiler")
                if lane.pr == 115:
                    runner.cargo_run("diagnostics-no-default", ["check", "--locked", "--offline", "-p",
                                                              "mesh-diagnostics", "--no-default-features"], root, side_env)
                    def explain(output):
                        result = json.loads((output / "stdout").read_text())
                        require(not (output / "stderr").read_bytes() and result["code"] == "E0071"
                                and result["name"] == "unknown-interface"
                                and result["guide"]["explain"] == "meshc explain E0071",
                                "unexpected E0071 explain entry")
                    runner.run("explain-E0071", [pins / "meshc", "explain", "E0071", "--json"],
                               root, side_env, timeout=90, verify=explain)
                for p in lane.affected:
                    check_pins(pins, standalone)
                    if p.mode == Mode.CHECK:
                        program(runner, p.label, p, pins, side_env, scratch)
                    else:
                        for opt in ("0", "2"):
                            program(runner, f"{p.label}-O{opt}", p, pins, side_env, scratch, opt)
            finish_profiles(runner, root, label, side_env, target, pins, standalone, combined)
            final_source(runner, root, label, expected, before)
            shutil.rmtree(target)
            sides[label] = (root, expected, before, side_env, pins, standalone)
        # Three paired observations, same host and immutable standalone profile.
        # Candidate-only inputs are never passed to the comparator.
        for label, (_, _, _, e, pins, h) in sides.items():
            check_pins(pins, h)
            runner.run(label + "-warm-version", [pins / "meshc", "--version"], source, e)
        for i, label in enumerate(("base", "candidate", "candidate", "base", "base", "candidate"), 1):
            _, _, _, side_env, pins, standalone = sides[label]
            check_pins(pins, standalone)
            program(runner, f"matched-{i}-{label}", lane.matched, pins, side_env, scratch, "0")
        for label, (root, expected, before, _, pins, standalone) in sides.items():
            check_pins(pins, standalone)
            final_source(runner, root, label + "-matched", expected, before)
    finally:
        try:
            runner.run("disk-after", ["df", "-h", str(temp)], source)
        finally:
            for path in scratch.glob("*-pins"):
                path.chmod(0o755)
            shutil.rmtree(scratch)
            require(not scratch.exists(), "private scratch cleanup incomplete")
            (evidence / "cleanup.txt").write_text("Private targets, pinned copies, Cargo home and project sources removed.\n")
    (evidence / "qualification.txt").write_text("PASS: fixed ordinary supplemental scope only; held rows and authoritative CI remain separate.\n")


if __name__ == "__main__":
    main()
