#!/usr/bin/env python3
"""Measure reference verification on a pinned, clean source revision (Linux)."""

import argparse
from dataclasses import dataclass, field
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import signal
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

BASELINE_REVISION = "79e4c6e8985deb680aff63eb2e2b3d1288d77df9"
LEAN_COMMIT = "611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9"
FIXTURES = "compiler/meshc/tests/fixtures"
MANIFEST = '[package]\nname = "law-fixture"\nversion = "0.1.0"\n'
MAIN = "fn main() do nil end\n"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_info(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return {"bytes": path.stat().st_size, "sha256": digest.hexdigest()}


def checked(*args, env=None):
    return subprocess.check_output([str(arg) for arg in args], env=env).decode().strip()


def git(repo, *args):
    return checked("git", "-C", repo, *args)


def assert_baseline(repo):
    if git(repo, "rev-parse", "--show-toplevel") != str(repo):
        raise ValueError("--repo must be the root of the baseline checkout")
    if git(repo, "rev-parse", "HEAD") != BASELINE_REVISION:
        raise ValueError(f"HEAD must be pinned to {BASELINE_REVISION}")
    if git(repo, "status", "--porcelain", "--untracked-files=no"):
        raise ValueError("baseline tracked files must be clean")
    untracked = git(repo, "ls-files", "--others", "--exclude-standard", "-z")
    allowed = {"scripts/native-verification-baseline.py",
               "scripts/tests/test_native_verification_baseline.py"}
    if any(path not in allowed and not path.startswith("docs/native-verification/")
           for path in untracked.split("\0") if path):
        raise ValueError("unexpected untracked files in baseline checkout")


def fixture(repo, relative):
    return subprocess.check_output(["git", "-C", str(repo), "show",
                                    f"{BASELINE_REVISION}:{FIXTURES}/{relative}"]).decode()


def replace(source, before, after):
    if before not in source:
        raise ValueError(f"fixture mutation did not match {before!r}")
    return source.replace(before, after)


@dataclass
class Case:
    fixture_id: str
    files: dict
    count: int
    status: str = "verified"
    flags: tuple = ()
    codes: tuple = ()
    reason: str = ""
    artifacts: tuple = ()
    env: dict = field(default_factory=dict)
    witness: dict = field(default_factory=dict)


def cases(repo):
    def f(path):
        return fixture(repo, path)

    def project(files):
        return {"mesh.toml": MANIFEST, "main.mpl": MAIN, **files}

    def mutation(files, name, old, new):
        return {**files, name: replace(files[name], old, new)}

    policy = project({"policy.mpl": f("laws/policy.mpl"), "laws/retry.law": f("laws/retry.law"),
                      "tests/budget.test.mpl": f("laws/budget.test.mpl")})
    integer = project({"policy.mpl": "pub fn charge(credit :: Int) -> Int do credit - 1 end\n",
                       "laws/charge.law": "from Policy import charge\nlaw charge(credit :: Int) -> Int do credit + -1 end\n"})
    flags = project({"flags.mpl": f("proofs/flags.mpl"), "laws/flags.law": f("proofs/flags.law")})
    propositions = project({"laws/z-propositions.law": f("proofs/propositions.law"),
                            "laws/a-use.law": "logic\n\ntheorem copying_twice(T :: Type, chain :: Chain<T>) do\n  copy(T, copy(T, chain)) == chain\nend\n\nproof copying_twice do\n  exact Eq.trans(copy_is_identity(T, copy(T, chain)), copy_is_identity(T, chain))\nend\n"})
    packets = project({"packets.mpl": f("proofs/packets.mpl"), "laws/packets.law": """logic
from Packets import Chain
from Packets import Meter
from Packets import copy_chain
from Packets import meter_value

theorem copies_links(chain :: Chain) do
  copy_chain(chain) == chain
end
proof copies_links do
  induction chain do
    Chain.Empty() -> refl
    Chain.Link(head, tail, ih) ->
      exact congr(fn rest :: Chain -> Chain.Link(head, rest) end, ih)
  end
end

theorem reads_meter(value :: Int, active :: Bool) do
  meter_value(Meter.mk(value, active)) == value
end
proof reads_meter do refl end
"""})

    def proof_project(folder, sources, laws):
        return project({**{name: f(f"proofs/{folder}/{name}") for name in sources},
                        **{f"laws/{name}": f(f"proofs/{folder}/{name}") for name in laws}})

    index = proof_project("indexed_native", ["vector.mpl"], ["first.law"])
    vector = proof_project("indexed_native", ["vector.mpl", "main.mpl"], ["parametric.law", "copy.law"])
    evidence = proof_project("evidence_native", ["vector.mpl", "main.mpl"], [])
    trees = proof_project("native_generics", ["trees.mpl", "main.mpl"], ["concrete.law", "parametric.law"])
    sort = proof_project("sort", ["sort.mpl", "main.mpl"], ["requirements.law", "proofs.law"])
    verdict = ("--verdict",)
    emit = ("--emit-proof", ".proof-artifacts")
    result = [
        Case("scalar.retry", policy, 1),
        Case("scalar.retry-list", policy, 1, "inventory", ("--list",)),
        Case("scalar.retry-falsified", mutation(policy, "policy.mpl", "remaining > 0", "remaining > 0 && remaining <= 8"),
             1, "falsified", codes=("V0001",), witness={"expected": True, "actual": False}),
        Case("scalar.integer", integer, 1),
        Case("scalar.integer-falsified", mutation(integer, "policy.mpl", "credit - 1 end", "\n  if credit == 10 do\n    -11\n  else\n    credit - 1\n  end\nend"),
             1, "falsified", codes=("V0001",), witness={"inputs": {"credit": 10}, "expected": 9, "actual": -11}),
        Case("scalar.division-unsupported", {**policy, "policy.mpl": "pub fn retry(status :: Int, left :: Int) -> Bool do status / left > 0 end\n"},
             1, "unverified", codes=("V0003",), reason="division"),
        Case("scalar.recursion-unsupported", {**policy, "policy.mpl": "pub fn retry(status :: Int, left :: Int) -> Bool do retry(status, left) end\n"},
             1, "unverified", codes=("V0003",), reason="recurs"),
        Case("scalar.effect-unsupported", {**policy, "policy.mpl": "fn hidden() do DateTime.utc_now() end\npub fn retry(status :: Int, left :: Int) -> Bool do\n  let _ = hidden()\n  left > 0\nend\n"},
             1, "unverified", codes=("V0003",), reason="mesh_datetime_utc_now"),
        Case("scalar.timeout", policy, 1, "unverified", codes=("V0203",), reason="budget", env={"MESH_VERIFY_TIMEOUT_MS": "0"}),
        Case("scalar.missing-z3", policy, 1, "unverified", codes=("V0201",), reason="Z3", env={"MESH_VERIFY_Z3": "./unavailable-solver"}),
        Case("proof.flags-rejected", mutation(flags, "laws/flags.law", "exact ih", "exact tail"), 1, "unverified", codes=("V0301",)),
        Case("proof.flags-missing-lean", flags, 1, "unverified", codes=("V0202",), reason="could not start Lean", env={"MESH_VERIFY_LEAN": "./unavailable-kernel"}),
        Case("proof.propositions-rejected", mutation(propositions, "laws/z-propositions.law", "Chain.Link(head, copy(T, tail))", "Chain.End()"), 4, "unverified", verdict, ("V0301",)),
        Case("proof.indexed-rejected", mutation(index, "vector.mpl", "= first(values)", "= 41"), 1, "unverified", verdict, ("V0301",), "proof did not check"),
        Case("proof.trees-rejected", mutation(trees, "trees.mpl", "Branch(mirror(right), mirror(left))", "Branch(mirror(right), mirror(right))"), 4, "unverified", verdict, ("V0301",), "proof did not check"),
        Case("proof.sort-rejected", mutation(sort, "sort.mpl", "value <= head", "value >= head"), 10, "unverified", verdict, ("V0301",), "proof did not check"),
    ]
    for name, files, count in [("flags", flags, 1), ("propositions", propositions, 4),
                               ("packets", packets, 2), ("indexed", index, 1), ("vector", vector, 2),
                               ("evidence", evidence, 2), ("trees", trees, 4), ("sort", sort, 10)]:
        result.append(Case(f"proof.{name}", files, count, flags=emit, artifacts=(".lean",)))
        result.append(Case(f"verdict.{name}", files, count, flags=verdict + emit, artifacts=(".lean", ".ndjson")))
    return result


def run_measured(command, cwd, env, timeout):
    """Linux wait4 RSS for each command (max single process, not sum)."""
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        start = time.monotonic_ns()
        child = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                 stdout=stdout, stderr=stderr, start_new_session=True)
        timed_out = False
        try:
            while True:
                pid, status, usage = os.wait4(child.pid, os.WNOHANG)
                if pid:
                    break
                if (time.monotonic_ns() - start) / 1e9 >= timeout:
                    timed_out = True
                    os.killpg(child.pid, signal.SIGKILL)
                    _, status, usage = os.wait4(child.pid, 0)
                    break
                time.sleep(0.001)
        except BaseException:
            os.killpg(child.pid, signal.SIGKILL)
            _, status, _ = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            raise
        elapsed = (time.monotonic_ns() - start) / 1e6
        child.returncode = os.waitstatus_to_exitcode(status)
        stdout.seek(0)
        stderr.seek(0)
        return {"wall_ms": round(elapsed, 3), "peak_rss_kib": usage.ru_maxrss,
                "exit_code": child.returncode, "harness_timeout": timed_out,
                "stdout": stdout.read().decode(errors="replace"),
                "stderr": stderr.read().decode(errors="replace")}


def validate(case, sample):
    errors = []
    if sample["harness_timeout"] or sample["exit_code"] < 0:
        errors.append("command timed out or was killed")
    success = case.status in ("verified", "inventory")
    if (sample["exit_code"] == 0) != success:
        errors.append("unexpected exit status")
    try:
        report = json.loads(sample["stdout"])
        laws = report["laws"]
        if not isinstance(laws, list) or any(not isinstance(law, dict) for law in laws):
            raise ValueError("laws must be a list of objects")
        if report["schema_version"] != 1 or len(laws) != case.count:
            errors.append("unexpected inventory schema or count")
        if any(not law.get("target") or not law.get("requirement_digest") for law in laws):
            errors.append("missing requirement identity")
        expected = None if case.status == "inventory" else case.status
        if any(law.get("status") != expected for law in laws):
            errors.append("unexpected law status")
        if case.reason and any(case.reason not in law.get("reason", "") for law in laws):
            errors.append("unexpected rejection reason")
        for law in laws:
            if any(law.get(key) != value for key, value in case.witness.items()):
                errors.append("unexpected counterexample")
        if case.fixture_id == "scalar.retry-falsified" and laws:
            inputs = laws[0].get("inputs", {})
            if inputs.get("status") not in (429, 503) or not isinstance(inputs.get("left"), int) or inputs["left"] <= 8:
                errors.append("invalid retry counterexample")
        sample["report"] = report
        del sample["stdout"]
    except (ValueError, KeyError, TypeError, AttributeError) as error:
        errors.append(f"invalid verification report: {error}")
    codes = []
    for line in sample["stderr"].splitlines():
        try:
            codes.append(json.loads(line)["code"])
        except (ValueError, KeyError, TypeError):
            errors.append("non-diagnostic stderr")
    sample["diagnostic_codes"] = codes
    if (success and codes) or (not success and not codes):
        errors.append("unexpected presence or absence of diagnostics")
    if case.codes and (not codes or not set(codes).issubset(case.codes)):
        errors.append("unexpected diagnostic codes")
    artifacts = sample["artifacts"]
    if sorted({Path(name).suffix for name in artifacts}) != sorted(case.artifacts):
        errors.append("unexpected proof artifact types")
    if any(info["bytes"] <= 0 for info in artifacts.values()):
        errors.append("empty artifact")
    for name, info in artifacts.items():
        if Path(name).suffix == ".ndjson" and info.get("metadata") != {
            "format": "3.1.0", "lean_version": "4.36.0", "lean_commit": LEAN_COMMIT
        }:
            errors.append("unexpected replay artifact metadata")
    for extension in case.artifacts:
        if sum(Path(name).suffix == extension for name in artifacts) != 1:
            errors.append(f"expected one {extension} artifact")
    sample["errors"] = errors
    return errors


def summarize(samples):
    timings = sorted(sample["wall_ms"] for sample in samples[1:])
    return {
        "first_wall_ms": samples[0]["wall_ms"],
        "repeat_median_ms": statistics.median(timings),
        "repeat_p95_ms": timings[math.ceil(0.95 * len(timings)) - 1],
        "repeat_min_ms": timings[0], "repeat_max_ms": timings[-1],
        "peak_rss_kib": max(sample["peak_rss_kib"] for sample in samples),
        "max_artifact_bytes": max(sum(info["bytes"] for info in sample["artifacts"].values()) for sample in samples),
    }


def proposed_budgets(summary):
    return {key: math.ceil(summary[key] * 2) for key in
            ("first_wall_ms", "repeat_median_ms", "repeat_p95_ms", "peak_rss_kib", "max_artifact_bytes")}


def artifact_info(path):
    info = file_info(path)
    if path.suffix == ".ndjson":
        try:
            with path.open(encoding="utf-8") as stream:
                meta = json.loads(stream.readline())["meta"]
            info["metadata"] = {"format": meta["format"]["version"],
                                "lean_version": meta["lean"]["version"],
                                "lean_commit": meta["lean"]["githash"]}
        except (ValueError, KeyError, TypeError):
            info["metadata"] = None
    return info


def measure_case(case, root, meshc, env, repeats, timeout):
    samples = []
    for index in range(repeats + 1):
        with tempfile.TemporaryDirectory(prefix="sample-", dir=root) as work:
            project = Path(work)
            for relative, source in sorted(case.files.items()):
                path = project / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            command = [str(meshc), "verify", ".", "--json", *case.flags]
            sample = run_measured(command, project, {**env, **case.env}, timeout)
            sample["phase"] = "first" if index == 0 else "repeat"
            sample["artifacts"] = {path.name: artifact_info(path) for path in sorted((project / ".proof-artifacts").glob("*")) if path.is_file()}
            validate(case, sample)
            samples.append(sample)
    stable = all(sample["artifacts"] == samples[0]["artifacts"] for sample in samples)

    def identities(sample):
        return sorted(json.dumps({key: law.get(key) for key in ("target", "requirement_digest")}, sort_keys=True)
                      for law in sample.get("report", {}).get("laws", []))

    stable = stable and all(identities(sample) == identities(samples[0]) for sample in samples)
    passed = stable and all(not sample["errors"] for sample in samples)
    summary = summarize(samples)
    return {"fixture_id": case.fixture_id, "command": [str(meshc), "verify", ".", "--json", *case.flags],
            "source_files": {name: sha(source.encode()) for name, source in sorted(case.files.items())},
            "environment_overrides": case.env,
            "expected": {"law_count": case.count, "status": case.status, "diagnostic_codes": case.codes,
                         "reason_contains": case.reason, "artifact_extensions": case.artifacts, "witness": case.witness},
            "samples": samples, "stable_artifacts_and_identities": stable, "passed": passed,
            "summary": summary, "proposed_budgets": proposed_budgets(summary) if passed else None}


def tool(path, args, env, cwd):
    path = path.resolve(strict=True)
    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"not an executable: {path}")
    info = {"path": str(path), **file_info(path)}
    if args is not None:
        invocation = run_measured([str(path), *args], cwd, env, 30)
        if invocation["exit_code"] or invocation["harness_timeout"]:
            raise ValueError(f"tool probe failed: {path}: {invocation}")
        info["version"] = invocation["stdout"].strip()
        info["version_probe"] = invocation
    return info


def available_version(command):
    if not shutil.which(command[0]):
        return None
    try:
        return checked(*command)
    except (OSError, subprocess.CalledProcessError):
        return None


def positive_int(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be at least 1")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[1],
                        help="clean pinned Git source used to build meshc")
    parser.add_argument("--meshc", type=Path, help="already built reference compiler")
    parser.add_argument("--z3", type=Path, help="pinned Z3 executable")
    parser.add_argument("--lean", type=Path, help="pinned Lean executable with its replay tools")
    parser.add_argument("--build-command", help="actual reference build command (operator attestation)")
    parser.add_argument("--build-profile", choices=("debug", "release"), default="debug")
    parser.add_argument("--repeats", type=positive_int, default=10, help="samples after first invocation")
    parser.add_argument("--timeout", type=positive_int, default=120, help="outer timeout in seconds per invocation")
    parser.add_argument("--fixture", action="append", help="exact fixture ID, repeatable; default all")
    parser.add_argument("--output", type=Path, help="receipt path, defaults to stdout; never overwrite")
    parser.add_argument("--list-fixtures", action="store_true")
    args = parser.parse_args()
    repo = args.repo.resolve()
    all_cases = cases(repo)
    if args.list_fixtures:
        print("\n".join(case.fixture_id for case in all_cases))
        return 0
    if not all((args.meshc, args.z3, args.lean, args.build_command)):
        parser.error("--meshc, --z3, --lean and --build-command are required")
    if platform.system() != "Linux":
        parser.error("RSS measurement currently requires Linux")
    if args.output and args.output.exists():
        parser.error("--output already exists")
    selected = set(args.fixture or (case.fixture_id for case in all_cases))
    if selected - {case.fixture_id for case in all_cases}:
        parser.error(f"unknown fixture ID(s): {selected - {case.fixture_id for case in all_cases}}")
    assert_baseline(repo)
    env = os.environ.copy()
    for name in ("MESH_VERIFY_TIMEOUT_MS", "LEAN_PATH", "LEAN_SRC_PATH", "LEAN_SYSROOT"):
        env.pop(name, None)
    meshc, z3, lean = (path.resolve(strict=True) for path in (args.meshc, args.z3, args.lean))
    env.update(MESH_VERIFY_Z3=str(z3), MESH_VERIFY_LEAN=str(lean), LC_ALL="C")
    started = datetime.now(timezone.utc).isoformat()
    with tempfile.TemporaryDirectory(prefix="mesh-native-baseline-") as temporary:
        root = Path(temporary)
        env["TMPDIR"] = str(root)
        info = {name: tool(path, ["--version"], env, root)
                for name, path in (("meshc", meshc), ("z3", z3), ("lean", lean))}
        if not info["meshc"]["version"].endswith(f"(git {BASELINE_REVISION})"):
            raise ValueError("meshc --version does not report the pinned revision")
        if not re.match(r"^Z3 version 4\.15\.7(?:\s|$)", info["z3"]["version"]):
            raise ValueError("Z3 is not pinned version 4.15.7")
        if not info["lean"]["version"].startswith("Lean (version 4.36.0,"):
            raise ValueError("Lean is not pinned version 4.36.0")
        reported_commit = re.search(r"commit ([0-9a-f]+)", info["lean"]["version"])
        if reported_commit and not LEAN_COMMIT.startswith(reported_commit.group(1)):
            raise ValueError("Lean commit differs from pinned toolchain")
        prefix = Path(checked(lean, "--print-prefix", env=env))
        if not prefix.is_absolute():
            raise ValueError("Lean did not report absolute toolchain prefix")
        for name in ("leanexport", "con-leche"):
            info[name] = tool(prefix / "bin" / name, None, env, root)
        cpu = next((line.partition(":")[2].strip() for line in
                    Path("/proc/cpuinfo").read_text().splitlines() if line.startswith("model name")), None)
        memory = next((line.partition(":")[2].strip() for line in
                       Path("/proc/meminfo").read_text().splitlines() if line.startswith("MemTotal:")), None)
        receipt = {
            "schema_version": 1, "baseline_revision": BASELINE_REVISION,
            "baseline_tree": git(repo, "rev-parse", "HEAD^{tree}"),
            "baseline_tracked_clean": True, "harness_sha256": file_info(Path(__file__))["sha256"],
            "started_at_utc": started, "build": {"command": args.build_command, "profile": args.build_profile,
                                                 "source_provenance": "operator attestation; version and clean tree checked",
                                                 "rustc_on_path": available_version(["rustc", "-Vv"]),
                                                 "cargo_on_path": available_version(["cargo", "-V"]),
                                                 "llvm_config_on_path": available_version(["llvm-config", "--version"]),
                                                 "llvm_sys_211_prefix": env.get("LLVM_SYS_211_PREFIX")},
            "tools": info, "lean_export_expected": {"format": "3.1.0", "lean_version": "4.36.0", "lean_commit": LEAN_COMMIT},
            "environment": {"platform": platform.platform(), "machine": platform.machine(), "cpu": cpu,
                            "logical_cpus": os.cpu_count(), "cpu_affinity_count": len(os.sched_getaffinity(0)),
                            "memory_total": memory, "python": platform.python_version()},
            "parameters": {"repeats": args.repeats, "outer_timeout_seconds": args.timeout,
                           "reference_timeout": "defaults: Z3 5000 ms; Lean 30000 ms unless case overrides",
                           "parallelism": 1, "cache_policy": "fresh project/process; OS caches not flushed"},
            "scope": "all-fixtures" if len(selected) == len(all_cases) else "selected-fixtures",
            "fixtures": [],
        }
        for case in all_cases:
            if case.fixture_id not in selected:
                continue
            print(f"Measuring {case.fixture_id}", file=sys.stderr, flush=True)
            measured = measure_case(case, root, meshc, env, args.repeats, args.timeout)
            receipt["fixtures"].append(measured)
            print(f"  {'PASS' if measured['passed'] else 'FAIL'}: {measured['summary']}", file=sys.stderr, flush=True)
        assert_baseline(repo)
        receipt["finished_at_utc"] = datetime.now(timezone.utc).isoformat()
        receipt["passed"] = all(case["passed"] for case in receipt["fixtures"])
        result = json.dumps(receipt, indent=2, sort_keys=True) + "\n"
        if args.output:
            with args.output.open("x", encoding="utf-8") as output:
                output.write(result)
        else:
            sys.stdout.write(result)
        return 0 if receipt["passed"] else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        print(f"baseline: {error}", file=sys.stderr)
        sys.exit(2)
