"""Focused M0 parity harness tests; no compiler or reference installations."""

import copy
from dataclasses import replace
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / "native-verification-parity.py"
spec = importlib.util.spec_from_file_location("native_verification_parity", SCRIPT)
parity = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = parity
spec.loader.exec_module(parity)


class ParityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.repo = SCRIPT.parents[1]
        cls.cases = {c.fixture_id: c for c in parity.baseline.cases(cls.repo)}
        docs = cls.repo / "docs/native-verification"
        cls.summary_path = docs / "baseline-summary.json"
        cls.receipt_path = docs / "baseline-receipt.json.gz"
        cls.summary, cls.records = parity.load_baseline(
            cls.summary_path, cls.receipt_path, list(cls.cases.values()))

    def sample(self, fixture, backend="reference"):
        sample = copy.deepcopy(self.records[fixture]["samples"][0])
        if backend == "native":
            for law in sample["report"]["laws"]:
                if fixture in parity.TOOL_REMOVAL:
                    law["status"] = "verified"
                    law.pop("reason", None)
                    sample.update(exit_code=0, stderr="")
                if "status" in law:
                    law["backend"] = "native"
                if law.get("status") == "verified":
                    law["assurance"] = ("native_second_checker" if "--verdict" in
                                         self.cases[fixture].flags else "native_checked")
        sample["stdout"] = json.dumps(sample.pop("report"))
        return sample

    def validate(self, fixture, sample, backend="reference"):
        return parity.validate(self.cases[fixture], backend, sample, self.records[fixture]["samples"][0]["report"])

    def test_recorded_corpus_and_tamper_detection(self):
        self.assertEqual(len(self.cases), 32)
        with tempfile.TemporaryDirectory() as temp:
            altered = Path(temp) / "summary.json"
            summary = copy.deepcopy(self.summary)
            summary["fixtures"][0]["proposed_budgets"]["first_wall_ms"] += 1
            altered.write_text(json.dumps(summary))
            with self.assertRaisesRegex(ValueError, "summary/receipt mismatch"):
                parity.load_baseline(altered, self.receipt_path, list(self.cases.values()))
            summary["raw_receipt_sha256"] = "0" * 64
            altered.write_text(json.dumps(summary))
            with self.assertRaisesRegex(ValueError, "receipt hash mismatch"):
                parity.load_baseline(altered, self.receipt_path, list(self.cases.values()))

    def test_identity_and_status_against_pinned_report(self):
        for fixture in ("scalar.retry", "scalar.retry-list"):
            for backend in ("reference", "native"):
                with self.subTest(fixture=fixture, backend=backend):
                    sample = self.sample(fixture, backend)
                    self.assertEqual(self.validate(fixture, sample, backend), [])
                    self.assertIn("stdout", sample)  # keep original raw output
                    report = json.loads(sample["stdout"])
                    report["laws"][0]["requirement_digest"] = "a" * 64
                    sample["stdout"] = json.dumps(report)
                    self.assertIn("inventory identity differs from pinned baseline",
                                  self.validate(fixture, sample, backend))
        report = self.records["scalar.retry"]["samples"][0]["report"]
        duplicate = copy.deepcopy(report)
        duplicate["laws"] += duplicate["laws"]
        with self.assertRaisesRegex(ValueError, "duplicate target"):
            parity.inventory(duplicate)

    def test_witness_evaluation_not_exact_oracle_input(self):
        fixture = "scalar.retry-falsified"
        sample = self.sample(fixture, "native")
        report = json.loads(sample["stdout"])
        report["laws"][0]["inputs"] = {"status": 503, "left": 2**63 - 1}
        sample["stdout"] = json.dumps(report)
        self.assertEqual(self.validate(fixture, sample, "native"), [])
        for inputs in ({"status": 503, "left": 8}, {"status": 429, "left": 2**63},
                       {"status": 429, "left": True}, {"status": 503, "left": 20, "extra": 0}):
            with self.subTest(inputs=inputs):
                report["laws"][0]["inputs"] = inputs
                self.assertTrue(parity.witness_errors(self.cases[fixture], report["laws"][0]))
        fixture = "scalar.integer-falsified"
        sample = self.sample(fixture)
        self.assertEqual(self.validate(fixture, sample), [])
        law = json.loads(sample["stdout"])["laws"][0]
        law["inputs"]["credit"] = 9
        self.assertTrue(parity.witness_errors(self.cases[fixture], law))

    def test_explicit_tool_environment_and_expected_differences(self):
        env = {"MESH_VERIFY_Z3": "/pinned/z3", "MESH_VERIFY_LEAN": "/pinned/lean"}
        project = Path("/fixture")
        for fixture, case in self.cases.items():
            with self.subTest(fixture=fixture):
                ref = parity.tool_environment(case, "reference", env, project)
                self.assertEqual(ref, dict(env, **case.env))
                self.assertIs(parity.expected_case(case, "reference"), case)
                native = parity.tool_environment(case, "native", env, project)
                self.assertEqual(native, dict(ref, MESH_VERIFY_Z3="/fixture/unavailable-z3",
                                              MESH_VERIFY_LEAN="/fixture/unavailable-lean"))
                ref_sample = self.sample(fixture)
                self.assertEqual(self.validate(fixture, ref_sample), [])
                outcome = ref_sample["outcome"]
                native_outcome = "verified" if fixture in parity.TOOL_REMOVAL else outcome
                comparison = parity.compare(case, {"samples": [ref_sample], "passed": True},
                                            {"samples": [{"outcome": native_outcome}], "passed": True})
                self.assertTrue(comparison["status_and_identity_expectations_met"])
                self.assertEqual(comparison["native_offline_verdict_requested"],
                                 "--verdict" in case.flags)
                self.assertNotIn("native_authored_verdict_transitional", comparison)
        for fixture in parity.TOOL_REMOVAL:
            ref, native = self.sample(fixture), self.sample(fixture, "native")
            self.assertEqual(self.validate(fixture, ref), [])
            self.assertEqual(self.validate(fixture, native, "native"), [])
            comparison = parity.compare(self.cases[fixture], {"samples": [ref], "passed": True},
                                        {"samples": [native], "passed": True})
            self.assertTrue(comparison["status_and_identity_expectations_met"])
            self.assertFalse(comparison["same_outcome"])
            self.assertEqual(comparison["reference_outcomes"], ["reference_tool_error"])

    def test_error_categories_do_not_substitute_for_rejections(self):
        for fixture, outcome in (("scalar.timeout", "resource_limit"),
                                 ("scalar.division-unsupported", "unsupported"),
                                 ("proof.flags-rejected", "proof_rejected")):
            sample = self.sample(fixture, "native")
            self.assertEqual(self.validate(fixture, sample, "native"), [])
            self.assertEqual(sample["outcome"], outcome)
        sample = self.sample("proof.flags-rejected", "native")
        sample["stderr"] = '{"code":"V0203"}'
        self.assertTrue(self.validate("proof.flags-rejected", sample, "native"))
        self.assertEqual(sample["outcome"], "resource_limit")
        sample = self.sample("scalar.retry-falsified")
        sample["exit_code"] = 2
        self.assertIn("expected exact exit code 1", self.validate("scalar.retry-falsified", sample))

    def test_native_artifact_identity_format_and_assurance(self):
        # Exercise the wire metadata of all four serializers, including scalar
        # emission (not requested by any of the pinned scalar workloads).
        formats = (
            ("mesh-native-replay", "scalar-bdd-equivalence", 2, "scalar.retry", None),
            ("mesh-native-replay", "scalar-bdd-factored-equivalence", 3, "scalar.retry", None),
            ("mesh-native-list-replay", "list-proof", 1, "verdict.flags", None),
            ("mesh-native-proof-replay", "first-order-proof", 1, "verdict.propositions", "module"),
            ("mesh-native-dependent-replay", "dependent-proof", 2, "verdict.sort", "owner"),
        )
        with tempfile.TemporaryDirectory() as temp:
            def check(data, sample, case, report):
                raw = json.dumps(data).encode()
                path = Path(temp) / f"Proof_{parity.baseline.sha(raw)}.mesh-proof.json"
                path.write_bytes(raw)
                sample["artifacts"] = {path.name: parity.artifact_info(path)}
                return parity.validate(case, "native", sample, report)

            for fmt, kind, version, fixture, owner in formats:
                with self.subTest(format=fmt):
                    case = self.cases[fixture]
                    sample = self.sample(fixture, "native")
                    report = json.loads(sample["stdout"])
                    recorded = self.records[fixture]["samples"][0]["report"]
                    reqs = [dict(law["target"], access=law["access"],
                                 requirement_digest=law["requirement_digest"]) for law in report["laws"]]
                    data = {"format": fmt, "evidence_kind": kind, "hash_algorithm": "sha256",
                            "obligation_digest": "a" * 64, "artifact_version": 2,
                            "model_version": 1, "semantics_version": 1,
                            "evidence_version": version, "verifier_version": version}
                    if owner:
                        data["requirements"] = [
                            {"requirement": req, "theorem": {owner: [0] * 32, "ordinal": i}}
                            for i, req in enumerate(reqs)]
                        data["source_model_digest"] = [7] * 32 if owner == "owner" else None
                    else:
                        data["requirement"] = reqs[0]
                        if fixture.startswith("scalar."):
                            case = replace(case, flags=("--verdict", "--emit-proof", ".proof-artifacts"),
                                           artifacts=(".json",))
                            report["laws"][0]["assurance"] = "native_second_checker"
                            sample["stdout"] = json.dumps(report)
                            data["bindings"] = {"frames": [{"role": "Actual"}, {"role": "Expected"}]}
                            self.assertEqual(parity.tool_environment(
                                case, "native", {"MESH_VERIFY_LEAN": "/pinned/lean"}, Path("/fixture")
                            )["MESH_VERIFY_LEAN"], "/fixture/unavailable-lean")
                        else:
                            data["source_model_digest"] = [7] * 32
                    self.assertEqual(check(data, sample, case, recorded), [])
                    for field in parity.VERSION_FIELDS:
                        for bad in (data[field] + 1, data[field] - 1, True, str(data[field])):
                            with self.subTest(field=field, bad=bad):
                                self.assertTrue(check(dict(data, **{field: bad}), sample, case, recorded))
                    for bad in (dict(data, evidence_kind="wrong"),
                                dict(data, hash_algorithm="sha512"),
                                dict(data, obligation_digest="a" * 63)):
                        self.assertTrue(check(bad, sample, case, recorded))
                    bad = copy.deepcopy(data)
                    if owner:
                        bad["requirements"][0]["requirement"]["requirement_digest"] = "b" * 64
                        for invalid in (
                            dict(data, requirements=reqs),
                            dict(data, requirements=data["requirements"][:-1]),
                            dict(data, requirements=data["requirements"] + data["requirements"][:1]),
                            dict(data, requirement=reqs[0]),
                        ):
                            self.assertTrue(check(invalid, sample, case, recorded))
                        wrong_owner = copy.deepcopy(data)
                        wrong_owner["requirements"][0]["theorem"]["wrong"] = (
                            wrong_owner["requirements"][0]["theorem"].pop(owner))
                        self.assertTrue(check(wrong_owner, sample, case, recorded))
                    else:
                        bad["requirement"]["requirement_digest"] = "b" * 64
                        self.assertTrue(check(dict(data, requirements=[data["requirement"]]),
                                              sample, case, recorded))
                    self.assertTrue(check(bad, sample, case, recorded))
                    binding = "bindings" if fmt == "mesh-native-replay" else "source_model_digest"
                    self.assertTrue(check({k: v for k, v in data.items() if k != binding},
                                          sample, case, recorded))
                    self.assertTrue(check(dict(data, **{binding: [256] * 32}), sample, case, recorded))
                    if owner is None:
                        self.assertTrue(check(dict(data, **{binding: None}), sample, case, recorded))
                    for wrong_assurance in ("native_checked", "reference_crosschecked", None):
                        with self.subTest(assurance=wrong_assurance):
                            report["laws"][0]["assurance"] = wrong_assurance
                            sample["stdout"] = json.dumps(report)
                            self.assertIn("unexpected native assurance", check(data, sample, case, recorded))

    def test_budgets_only_like_for_like(self):
        for fixture in ("proof.flags", "scalar.missing-z3", "scalar.retry"):
            recorded = self.records[fixture]
            measured = {"passed": True, "summary": dict(recorded["summary"], first_wall_ms=10**9)}
            comp = parity.budget_comparison(self.cases[fixture], "native", measured, recorded, True)
            self.assertFalse(comp["first_wall_ms"]["within_recorded_budget"])
            self.assertEqual(comp["first_wall_ms"]["applicable"], fixture != "scalar.missing-z3")
            self.assertEqual(comp["max_artifact_bytes"]["applicable"], fixture == "scalar.retry")
            measured["passed"] = False
            self.assertFalse(any(v["applicable"] for v in parity.budget_comparison(
                self.cases[fixture], "native", measured, recorded, True).values()))
            measured["passed"] = True
            self.assertFalse(any(v["applicable"] for v in parity.budget_comparison(
                self.cases[fixture], "reference", measured, recorded, False).values()))

    def test_measurement_fresh_directories_and_cleanup(self):
        for fixture in ("scalar.retry", "proof.propositions-rejected"):
            with self.subTest(fixture=fixture):
                case = self.cases[fixture]
                projects = []

                def invoke(command, cwd, env, timeout):
                    projects.append(cwd)
                    self.assertEqual(command, ["/candidate/meshc", "verify", ".", "--json",
                                               "--backend", "native", *case.flags])
                    for relative, source in case.files.items():
                        self.assertEqual((cwd / relative).read_text(), source)
                    self.assertEqual(Path(env["MESH_VERIFY_Z3"]), cwd / "unavailable-z3")
                    self.assertEqual(Path(env["MESH_VERIFY_LEAN"]), cwd / "unavailable-lean")
                    self.assertFalse(Path(env["MESH_VERIFY_Z3"]).exists())
                    self.assertFalse(Path(env["MESH_VERIFY_LEAN"]).exists())
                    return self.sample(fixture, "native")

                with tempfile.TemporaryDirectory() as temp:
                    with patch.object(parity.baseline, "run_measured", side_effect=invoke):
                        measured = parity.measure(case, "native", Path(temp), Path("/candidate/meshc"),
                                                  {"MESH_VERIFY_Z3": "/pinned/z3",
                                                   "MESH_VERIFY_LEAN": "/pinned/lean"},
                                                  2, 30, self.records[fixture]["samples"][0]["report"])
                    self.assertTrue(measured["passed"])
                    self.assertEqual([s["phase"] for s in measured["samples"]], ["first", "repeat", "repeat"])
                    self.assertEqual(len(set(projects)), 3)
                    for sample, project in zip(measured["samples"], projects):
                        self.assertEqual(sample["tool_environment"], {
                            "MESH_VERIFY_Z3": str(project / "unavailable-z3"),
                            "MESH_VERIFY_LEAN": str(project / "unavailable-lean"),
                        })
                    self.assertFalse(any(p.exists() for p in projects))

    def test_output_refuses_existing_file(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "existing.json"
            path.write_text("keep")
            result = subprocess.run([sys.executable, "-B", str(SCRIPT), "--repo", str(self.repo),
                                     "--meshc", "/missing", "--z3", "/missing", "--lean", "/missing",
                                     "--build-command", "example", "--output", str(path)],
                                    capture_output=True, text=True, env=os.environ)
            self.assertEqual(result.returncode, 2)
            self.assertIn("--output already exists", result.stderr)
            self.assertEqual(path.read_text(), "keep")


if __name__ == "__main__":
    unittest.main()
