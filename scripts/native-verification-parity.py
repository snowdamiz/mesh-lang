#!/usr/bin/env python3
"""Measure candidate reference/native verification against the pinned M0 corpus."""

import argparse
from dataclasses import replace
from datetime import datetime, timezone
import gzip
import importlib.util
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile

BASELINE_SCRIPT = Path(__file__).with_name("native-verification-baseline.py")
spec = importlib.util.spec_from_file_location("native_verification_baseline", BASELINE_SCRIPT)
baseline = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = baseline
spec.loader.exec_module(baseline)

TOOL_REMOVAL = {"scalar.missing-z3", "proof.flags-missing-lean"}
NATIVE_FORMATS = {
    "mesh-native-replay": ((2, 2, "scalar-bdd-equivalence"),
                           (3, 3, "scalar-bdd-factored-equivalence")),
    "mesh-native-proof-replay": ((1, 1, "first-order-proof"),),
    "mesh-native-list-replay": ((1, 1, "list-proof"),),
    "mesh-native-dependent-replay": ((2, 2, "dependent-proof"),),
}
VERSION_FIELDS = ("artifact_version", "model_version", "semantics_version",
                  "evidence_version", "verifier_version")
THEOREM_ID_FIELDS = {"mesh-native-proof-replay": "module",
                     "mesh-native-dependent-replay": "owner"}


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def require(condition, message):
    if not condition:
        raise ValueError(message)


def inventory(report):
    """Canonical target -> (requirement digest, access, verdict); disallow duplicates."""
    require(type(report["schema_version"]) is int and report["schema_version"] == 1,
            "unexpected report schema")
    require(isinstance(report["laws"], list), "invalid law inventory")
    result = {}
    for law in report["laws"]:
        target = law["target"]
        require(isinstance(target, dict) and set(target) ==
                {"package", "module", "function", "arity", "signature"}, "invalid target")
        require(type(target["arity"]) is int and target["arity"] >= 0 and
                all(isinstance(target[key], str) and target[key]
                    for key in ("package", "module", "function", "signature")), "invalid target fields")
        key = canonical(target)
        require(key not in result, "duplicate target")
        digest = law["requirement_digest"]
        require(isinstance(digest, str) and re.fullmatch(r"[0-9a-f]{64}", digest),
                "invalid requirement digest")
        require(law["access"] in ("public", "private", "theorem"), "invalid access")
        result[key] = (digest, law["access"], law.get("status"))
    return result


def identities(report):
    return {key: value[:2] for key, value in inventory(report).items()}


def source_files(case):
    return {name: baseline.sha(source.encode()) for name, source in sorted(case.files.items())}


def load_baseline(summary_path, receipt_path, cases):
    summary = json.loads(summary_path.read_bytes())
    raw = gzip.decompress(receipt_path.read_bytes()) if receipt_path.suffix == ".gz" else receipt_path.read_bytes()
    receipt = json.loads(raw)
    require(summary["raw_receipt_sha256"] == baseline.sha(raw), "baseline receipt hash mismatch")
    for key in ("schema_version", "baseline_revision", "baseline_tree", "harness_sha256",
                "build", "parameters", "environment", "tools", "scope", "passed"):
        require(summary[key] == receipt[key], f"baseline summary/receipt mismatch: {key}")
    require(summary["schema_version"] == 1 and summary["baseline_revision"] == baseline.BASELINE_REVISION
            and summary["scope"] == "all-fixtures" and summary["passed"] is True
            and summary["baseline_tracked_clean"] is True and receipt["baseline_tracked_clean"] is True,
            "expected a complete passing pinned baseline")
    require(summary["harness_sha256"] == baseline.file_info(BASELINE_SCRIPT)["sha256"],
            "baseline fixture/measurement harness differs from recorded version")
    summaries = {f["fixture_id"]: f for f in summary["fixtures"]}
    records = {f["fixture_id"]: f for f in receipt["fixtures"]}
    require(len(summaries) == len(summary["fixtures"]) == len(records) == len(receipt["fixtures"])
            == len(cases) and set(summaries) == set(records) == {c.fixture_id for c in cases},
            "baseline fixture set differs")
    for case in cases:
        f = records[case.fixture_id]
        s = summaries[case.fixture_id]
        expected = {"law_count": case.count, "status": case.status, "diagnostic_codes": list(case.codes),
                    "reason_contains": case.reason, "artifact_extensions": list(case.artifacts),
                    "witness": case.witness}
        require(f["source_files"] == source_files(case) and f["environment_overrides"] == case.env
                and f["command"][1:] == ["verify", ".", "--json", *case.flags]
                and f["expected"] == expected, f"pinned fixture mismatch: {case.fixture_id}")
        for key in ("expected", "passed", "summary", "proposed_budgets", "stable_artifacts_and_identities"):
            require(f[key] == s[key], f"fixture summary/receipt mismatch: {case.fixture_id}: {key}")
        require(f["passed"] is True and f["stable_artifacts_and_identities"] is True
                and len(f["samples"]) == summary["parameters"]["repeats"] + 1,
                f"incomplete baseline fixture: {case.fixture_id}")
        require(baseline.summarize(f["samples"]) == f["summary"] and
                baseline.proposed_budgets(f["summary"]) == f["proposed_budgets"],
                f"invalid recorded metrics: {case.fixture_id}")
        first = inventory(f["samples"][0]["report"])
        require(len(first) == case.count and
                all(not sample["errors"] and inventory(sample["report"]) == first
                    for sample in f["samples"]), f"inconsistent baseline inventory: {case.fixture_id}")
    return summary, records


def expected_case(case, backend):
    if backend == "reference":
        return case
    if case.fixture_id in TOOL_REMOVAL:
        return replace(case, status="verified", codes=(), reason="")
    # Different proof implementation: diagnostic category must agree, not Lean's prose.
    reason = "" if "proof." in case.fixture_id and case.status == "unverified" else case.reason
    return replace(case, reason=reason, artifacts=(".json",) if case.artifacts else ())


def tool_environment(case, backend, env, project):
    result = dict(env)
    result.update(case.env)
    if backend == "native":
        result["MESH_VERIFY_Z3"] = str(project / "unavailable-z3")
        result["MESH_VERIFY_LEAN"] = str(project / "unavailable-lean")
    return result


def witness_errors(case, law):
    """Evaluate the two pinned falsified laws independently over signed Int64."""
    if case.status != "falsified":
        return []
    try:
        inputs = law["inputs"]
        names = {"status", "left"} if case.fixture_id == "scalar.retry-falsified" else {"credit"}
        require(isinstance(inputs, dict) and set(inputs) == names, "wrong witness input names")
        require(all(type(v) is int and -(2**63) <= v < 2**63 for v in inputs.values()),
                "witness inputs are not signed Int64")
        if case.fixture_id == "scalar.retry-falsified":
            expected = inputs["status"] in (429, 503) and inputs["left"] > 0
            actual = expected and inputs["left"] <= 8
        elif case.fixture_id == "scalar.integer-falsified":
            expected = (inputs["credit"] - 1 + 2**63) % 2**64 - 2**63
            actual = -11 if inputs["credit"] == 10 else expected
        else:
            raise ValueError("no independent witness semantics for fixture")
        require(expected != actual and canonical(law["expected"]) == canonical(expected)
                and canonical(law["actual"]) == canonical(actual), "witness does not reproduce disagreement")
        require(all(canonical(law[key]) == canonical(value) for key, value in case.witness.items()),
                "witness differs from expected properties")
    except (ValueError, KeyError, TypeError) as error:
        return [str(error)]
    return []


def byte_digest(value):
    return (isinstance(value, list) and len(value) == 32 and
            all(type(byte) is int and 0 <= byte <= 255 for byte in value))


def artifact_info(path):
    info = baseline.artifact_info(path)
    info["format"] = {".lean": "lean-source", ".ndjson": "lean-export-ndjson"}.get(path.suffix, "unknown")
    if path.name.endswith(".mesh-proof.json"):
        try:
            data = json.loads(path.read_bytes())
            info["format"] = data["format"]
            require(info["format"] in NATIVE_FORMATS, "unknown native artifact format")
            info["metadata"] = {key: data[key] for key in (*VERSION_FIELDS, "evidence_kind", "hash_algorithm",
                                                           "obligation_digest")}
            if info["format"] in THEOREM_ID_FIELDS:
                require("requirement" not in data and isinstance(data["requirements"], list)
                        and data["requirements"], "expected a nonempty native theorem requirement list")
                owner = THEOREM_ID_FIELDS[info["format"]]
                bindings = data["requirements"]
                for entry in bindings:
                    require(isinstance(entry, dict) and set(entry) == {"requirement", "theorem"},
                            "invalid native theorem requirement entry")
                    theorem = entry["theorem"]
                    require(isinstance(theorem, dict) and set(theorem) == {owner, "ordinal"}
                            and byte_digest(theorem[owner]) and type(theorem["ordinal"]) is int
                            and 0 <= theorem["ordinal"] < 2**32, "invalid native theorem identity")
                require(len({canonical(entry["theorem"]) for entry in bindings}) == len(bindings),
                        "duplicate native theorem identity")
                info["requirements"] = [entry["requirement"] for entry in bindings]
            else:
                require("requirements" not in data, "expected a singular native requirement")
                info["requirements"] = [data["requirement"]]
            if info["format"] == "mesh-native-replay":
                bindings = data["bindings"]
                require(isinstance(bindings, dict) and isinstance(bindings.get("frames"), list)
                        and bindings["frames"], "missing scalar project bindings")
            else:
                source_digest = data["source_model_digest"]
                require(source_digest is None or byte_digest(source_digest), "invalid source model digest")
                info["metadata"]["source_model_digest"] = source_digest
        except (ValueError, KeyError, TypeError, RecursionError) as error:
            info["parse_error"] = str(error)
    return info


def artifact_errors(case, backend, sample):
    errors = []
    for name, info in sample["artifacts"].items():
        suffix = ".mesh-proof.json" if backend == "native" else Path(name).suffix
        if name != f"Proof_{info['sha256']}{suffix}":
            errors.append(f"unexpected content-addressed artifact name: {name}")
        if backend == "native":
            try:
                require("parse_error" not in info, info.get("parse_error"))
                supported = NATIVE_FORMATS[info["format"]]
                meta = info["metadata"]
                require(all(type(meta[key]) is int for key in VERSION_FIELDS)
                        and tuple(meta[key] for key in VERSION_FIELDS[:3]) == (2, 1, 1)
                        and (meta["evidence_version"], meta["verifier_version"],
                             meta["evidence_kind"]) in supported
                        and meta["hash_algorithm"] == "sha256"
                        and re.fullmatch(r"[0-9a-f]{64}", meta["obligation_digest"]), "native artifact metadata mismatch")
                laws = sample["report"]["laws"]
                expected = [dict(law["target"], access=law["access"],
                                 requirement_digest=law["requirement_digest"]) for law in laws]
                require(sorted(map(canonical, info["requirements"])) == sorted(map(canonical, expected)),
                        "native artifact requirements differ from report")
                scalar = case.fixture_id.startswith("scalar.")
                require((info["format"] == "mesh-native-replay") == scalar,
                        "native artifact format differs from workload")
                if not scalar and any(law["access"] != "theorem" for law in laws):
                    require(byte_digest(meta["source_model_digest"]),
                            "missing authored result-law source model digest")
            except (ValueError, KeyError, TypeError) as error:
                errors.append(f"invalid native artifact: {error}")
    return errors


def outcome(sample):
    if sample["harness_timeout"] or sample["exit_code"] < 0:
        return "harness_failure"
    codes = {code for code in sample["diagnostic_codes"] if isinstance(code, str)}
    laws = sample.get("report", {}).get("laws", [])
    if codes and codes <= {"V0201", "V0202"}:
        return "reference_tool_error"
    if codes == {"V0203"} or (codes == {"V0002"} and laws and
            all("limit exceeded" in law.get("reason", "") for law in laws)):
        return "resource_limit"
    if codes == {"V0003"}:
        return "unsupported"
    if codes == {"V0301"}:
        return "proof_rejected"
    if codes == {"V0001"}:
        return "falsified"
    if not codes and sample["exit_code"] == 0 and laws:
        if all(law.get("status") == "verified" for law in laws):
            return "verified"
        if all("status" not in law for law in laws):
            return "inventory"
    return "other_failure"


def validate(case, backend, sample, recorded_report):
    raw = sample["stdout"]
    expectation = expected_case(case, backend)
    try:
        errors = baseline.validate(expectation, sample)
    except (ValueError, KeyError, TypeError, AttributeError) as error:
        errors = [f"malformed verification output: {error}"]
        sample["errors"] = errors
        sample.setdefault("diagnostic_codes", [])
    sample["stdout"] = raw
    expected_exit = 0 if expectation.status in ("verified", "inventory") else 1
    if sample["exit_code"] != expected_exit:
        errors.append(f"expected exact exit code {expected_exit}")
    try:
        report = sample["report"]
        require(identities(report) == identities(recorded_report), "inventory identity differs from pinned baseline")
        require(report["law_roots"] == recorded_report["law_roots"] and
                report["preservation"] == recorded_report["preservation"], "report roots/preservation differ")
        for law in report["laws"]:
            errors.extend(witness_errors(case, law))
            if case.status == "inventory":
                require(not any(key in law for key in ("status", "backend", "assurance")),
                        "inventory contains verdict fields")
            elif backend == "native":
                require(law.get("backend") == "native", "missing native backend label")
                assurance = "native_second_checker" if "--verdict" in case.flags else "native_checked"
                require(law.get("assurance") == (assurance if law.get("status") == "verified" else None),
                        "unexpected native assurance")
            else:
                require(law.get("backend") in (None, "reference") and not law.get("assurance"),
                        "reference backend unexpectedly claims native assurance")
    except (ValueError, KeyError, TypeError) as error:
        errors.append(str(error))
    errors.extend(artifact_errors(case, backend, sample))
    sample["outcome"] = outcome(sample)
    return errors


def command(meshc, case, backend):
    return [str(meshc), "verify", ".", "--json", "--backend", backend, *case.flags]


def measure(case, backend, root, meshc, env, repeats, timeout, recorded_report):
    samples = []
    for index in range(repeats + 1):
        with tempfile.TemporaryDirectory(prefix="sample-", dir=root) as temp:
            project = Path(temp)
            for relative, source in sorted(case.files.items()):
                path = project / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            tools = tool_environment(case, backend, env, project)
            sample = baseline.run_measured(command(meshc, case, backend), project, tools, timeout)
            sample["phase"] = "first" if index == 0 else "repeat"
            sample["tool_environment"] = {key: tools[key] for key in
                                          ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_TIMEOUT_MS")
                                          if key in tools}
            sample["artifacts"] = {str(path.relative_to(project / ".proof-artifacts")): artifact_info(path)
                                   for path in sorted((project / ".proof-artifacts").rglob("*")) if path.is_file()}
            validate(case, backend, sample, recorded_report)
            samples.append(sample)
    stable = all(sample["artifacts"] == samples[0]["artifacts"] for sample in samples)
    return {"command": command(meshc, case, backend), "samples": samples,
            "stable_artifacts": stable, "passed": stable and all(not s["errors"] for s in samples),
            "summary": baseline.summarize(samples)}


def budget_comparison(case, backend, measurement, recorded, comparable):
    result = {}
    for key, limit in recorded["proposed_budgets"].items():
        observed = measurement["summary"][key]
        reason = None
        if not measurement["passed"]:
            reason = "fixture expectations failed"
        elif backend == "native" and case.fixture_id in TOOL_REMOVAL:
            reason = "different workload: native verification instead of missing reference tool"
        elif backend == "native" and key == "max_artifact_bytes" and case.artifacts:
            reason = "different evidence format; no recorded native size budget"
        elif not comparable:
            reason = "unmatched build profile, machine, or reference tool binaries"
        result[key] = {"observed": observed, "baseline_observed": recorded["summary"][key],
                       "budget": limit, "within_recorded_budget": observed <= limit,
                       "applicable": reason is None, "not_applicable_reason": reason}
    return result


def compare(case, reference, native):
    # Per-sample identity and expected-status checks against the recorded baseline
    # already imply pairwise preservation; additionally expose the observed outcomes.
    r = sorted(set(s["outcome"] for s in reference["samples"]))
    n = sorted(set(s["outcome"] for s in native["samples"]))
    expected_difference = case.fixture_id in TOOL_REMOVAL
    passed = reference["passed"] and native["passed"]
    agreement = passed and (r == n or expected_difference and
                            r == ["reference_tool_error"] and n == ["verified"])
    return {"reference_outcomes": r, "native_outcomes": n,
            "reference_tool_specific_fixture": expected_difference,
            "expected_difference": expected_difference,
            "status_and_identity_expectations_met": agreement,
            "same_outcome": r == n,
            "native_offline_verdict_requested": "--verdict" in case.flags}


def snapshot(repo):
    """Hash candidate tracked and nonignored untracked working-tree bytes, not just HEAD."""
    require(baseline.git(repo, "rev-parse", "--show-toplevel") == str(repo), "--repo must be Git root")
    names = subprocess.check_output(["git", "-C", str(repo), "ls-files", "-z",
                                     "--cached", "--others", "--exclude-standard"]).split(b"\0")
    entries = {}
    for raw in sorted(set(names) - {b""}):
        name = os.fsdecode(raw)
        path = repo / name
        if path.is_symlink():
            entries[name] = {"symlink": os.readlink(path)}
        elif path.is_file():
            entries[name] = baseline.file_info(path)
        elif not path.exists():
            entries[name] = {"missing": True}
        else:
            raise ValueError(f"cannot attest non-file Git entry: {name}")
    return {"head": baseline.git(repo, "rev-parse", "HEAD"),
            "head_tree": baseline.git(repo, "rev-parse", "HEAD^{tree}"),
            "git_status": baseline.git(repo, "status", "--porcelain=v1", "--untracked-files=all"),
            "working_tree_sha256": baseline.sha(canonical(entries).encode()),
            "file_count": len(entries), "cargo_lock": entries.get("Cargo.lock")}


def machine_info():
    def field(file, label):
        return next((line.partition(":")[2].strip() for line in Path(file).read_text().splitlines()
                     if line.startswith(label)), None)
    return {"platform": platform.platform(), "machine": platform.machine(),
            "cpu": field("/proc/cpuinfo", "model name"), "logical_cpus": os.cpu_count(),
            "cpu_affinity_count": len(os.sched_getaffinity(0)), "memory_total": field("/proc/meminfo", "MemTotal:"),
            "python": platform.python_version()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=BASELINE_SCRIPT.resolve().parents[1])
    parser.add_argument("--baseline-summary", type=Path)
    parser.add_argument("--baseline-receipt", type=Path)
    for name in ("meshc", "z3", "lean", "output"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--build-command", help="actual candidate build command (operator attestation)")
    parser.add_argument("--build-profile", choices=("debug", "release"), default="debug")
    parser.add_argument("--fixture", action="append")
    parser.add_argument("--repeats", type=baseline.positive_int, default=10)
    parser.add_argument("--timeout", type=baseline.positive_int, default=120)
    parser.add_argument("--list-fixtures", action="store_true")
    args = parser.parse_args()
    repo = args.repo.resolve()
    cases = baseline.cases(repo)
    if args.list_fixtures:
        print("\n".join(case.fixture_id for case in cases))
        return 0
    if not all((args.meshc, args.z3, args.lean, args.build_command)):
        parser.error("--meshc, --z3, --lean and --build-command are required")
    if platform.system() != "Linux":
        parser.error("Linux wait4 RSS required")
    if args.output and (args.output.exists() or args.output.is_symlink()):
        parser.error("--output already exists")
    selected = set(args.fixture or (case.fixture_id for case in cases))
    if selected - {case.fixture_id for case in cases}:
        parser.error(f"unknown fixture IDs: {selected - {case.fixture_id for case in cases}}")
    summary_path = (args.baseline_summary or repo / "docs/native-verification/baseline-summary.json").resolve()
    receipt_path = (args.baseline_receipt or repo / "docs/native-verification/baseline-receipt.json.gz").resolve()
    recorded, records = load_baseline(summary_path, receipt_path, cases)
    source = snapshot(repo)
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("MESH_VERIFY_") and key not in ("LEAN_PATH", "LEAN_SRC_PATH", "LEAN_SYSROOT")}
    meshc, z3, lean = (path.resolve(strict=True) for path in (args.meshc, args.z3, args.lean))
    env.update(MESH_VERIFY_Z3=str(z3), MESH_VERIFY_LEAN=str(lean), LC_ALL="C")
    started = datetime.now(timezone.utc).isoformat()
    with tempfile.TemporaryDirectory(prefix="mesh-native-parity-") as temp:
        root = Path(temp)
        env["TMPDIR"] = temp
        tools = {name: baseline.tool(path, ["--version"], env, root)
                 for name, path in (("meshc", meshc), ("z3", z3), ("lean", lean))}
        revision = re.search(r"\(git ([0-9a-f]{40})\)$", tools["meshc"]["version"])
        if revision:
            require(revision.group(1) == source["head"], "meshc version revision differs from candidate HEAD")
        require(re.match(r"^Z3 version 4\.15\.7(?:\s|$)", tools["z3"]["version"]), "wrong Z3 version")
        require(tools["lean"]["version"].startswith("Lean (version 4.36.0,"), "wrong Lean version")
        commit = re.search(r"commit ([0-9a-f]+)", tools["lean"]["version"])
        require(commit and baseline.LEAN_COMMIT.startswith(commit.group(1)), "wrong Lean commit")
        prefix = Path(baseline.checked(lean, "--print-prefix", env=env))
        require(prefix.is_absolute(), "nonabsolute Lean prefix")
        for name in ("leanexport", "con-leche"):
            tools[name] = baseline.tool(prefix / "bin" / name, None, env, root)
        machine = machine_info()
        matches = {key: machine[key] == recorded["environment"][key]
                   for key in ("machine", "cpu", "cpu_affinity_count")}
        matches["build_profile"] = args.build_profile == recorded["build"]["profile"]
        matches.update({name + "_sha256": tools[name]["sha256"] == recorded["tools"][name]["sha256"]
                        for name in ("z3", "lean", "leanexport", "con-leche")})
        receipt = {
            "schema_version": 1, "started_at_utc": started, "baseline_revision": baseline.BASELINE_REVISION,
            "baseline_summary": {"path": str(summary_path), **baseline.file_info(summary_path)},
            "baseline_receipt": {"path": str(receipt_path), **baseline.file_info(receipt_path)},
            "harness_sha256": baseline.file_info(Path(__file__))["sha256"],
            "candidate_source": source, "tools": tools, "environment": machine,
            "build": {"command": args.build_command, "profile": args.build_profile,
                      "source_provenance": "operator attestation; inspected working-tree snapshot and binary hash, not proof of build correspondence",
                      "rustc_on_path": baseline.available_version(["rustc", "-Vv"]),
                      "cargo_on_path": baseline.available_version(["cargo", "-V"]),
                      "llvm_config_on_path": baseline.available_version(["llvm-config", "--version"]),
                      "llvm_sys_211_prefix": env.get("LLVM_SYS_211_PREFIX")},
            "parameters": {"repeats": args.repeats, "outer_timeout_seconds": args.timeout, "parallelism": 1,
                           "cache_policy": "fresh project/process, OS caches not flushed; reference first",
                           "tool_policy": "native explicitly selects nonexistent paths for both tools, including --verdict"},
            "budget_environment_matches": matches,
            "scope": "all-fixtures" if len(selected) == len(cases) else "selected-fixtures",
            "fixtures": [],
        }
        for case in cases:
            if case.fixture_id not in selected:
                continue
            print(f"Measuring {case.fixture_id}", file=sys.stderr, flush=True)
            old = records[case.fixture_id]
            entry = {"fixture_id": case.fixture_id, "source_files": source_files(case),
                     "baseline_expected": old["expected"], "baseline_summary": old["summary"]}
            for backend in ("reference", "native"):
                m = measure(case, backend, root, meshc, env, args.repeats, args.timeout, old["samples"][0]["report"])
                m["budget_comparison"] = budget_comparison(case, backend, m, old, all(matches.values()))
                entry[backend] = m
            entry["comparison"] = compare(case, entry["reference"], entry["native"])
            receipt["fixtures"].append(entry)
            print(f"  {entry['comparison']}", file=sys.stderr, flush=True)
        receipt["source_unchanged_during_run"] = snapshot(repo) == source
        receipt["tool_binaries_unchanged_during_run"] = all(
            baseline.file_info(Path(info["path"]))["sha256"] == info["sha256"] for info in tools.values())
        receipt["fixture_expectations_met"] = all(f["comparison"]["status_and_identity_expectations_met"]
                                                  for f in receipt["fixtures"])
        budgets = [v for f in receipt["fixtures"] for backend in ("reference", "native")
                   for v in f[backend]["budget_comparison"].values() if v["applicable"]]
        receipt["applicable_budget_checks"] = len(budgets)
        receipt["applicable_budgets_met"] = all(v["within_recorded_budget"] for v in budgets) if budgets else None
        receipt["passed"] = (receipt["fixture_expectations_met"] and receipt["applicable_budgets_met"] is not False
                             and receipt["source_unchanged_during_run"] and receipt["tool_binaries_unchanged_during_run"])
        receipt["finished_at_utc"] = datetime.now(timezone.utc).isoformat()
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
    except (ValueError, OSError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        print(f"parity: {error}", file=sys.stderr)
        sys.exit(2)
