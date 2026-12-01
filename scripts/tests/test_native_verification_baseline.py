"""Focused harness checks; no external tools or compiler build required."""

import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "native-verification-baseline.py"
spec = importlib.util.spec_from_file_location("native_verification_baseline", SCRIPT)
baseline = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = baseline
spec.loader.exec_module(baseline)


class BaselineTests(unittest.TestCase):
    def sample(self, **overrides):
        return {
            "exit_code": 0, "harness_timeout": False,
            "stdout": json.dumps({"schema_version": 1, "laws": [
                {"target": {"function": "f"}, "requirement_digest": "digest", "status": "verified"}
            ]}),
            "stderr": "", "artifacts": {}, "wall_ms": 10, "peak_rss_kib": 100,
            **overrides,
        }

    def test_fixture_manifest_is_pinned_and_unique(self):
        cases = baseline.cases(SCRIPT.parents[1])
        ids = [case.fixture_id for case in cases]
        self.assertEqual(len(ids), 32)
        self.assertEqual(len(ids), len(set(ids)))
        self.assertEqual(next(case.count for case in cases if case.fixture_id == "verdict.sort"), 10)
        self.assertIn("remaining <= 8", next(case.files["policy.mpl"] for case in cases
                                              if case.fixture_id == "scalar.retry-falsified"))

    def test_acceptance_manifest_contract_matches_harness(self):
        repo = SCRIPT.parents[1]
        manifest = json.loads((repo / "docs/native-verification/expected-acceptance.json").read_text())
        self.assertEqual(manifest["baseline_revision"], baseline.BASELINE_REVISION)
        expected = {case["fixture_id"]: case for case in manifest["benchmark_cases"]}
        actual = {case.fixture_id: case for case in baseline.cases(repo)}
        self.assertEqual(set(actual), set(expected))
        for name, case in actual.items():
            with self.subTest(fixture=name):
                entry = expected[name]
                self.assertEqual(entry["expected_status"], case.status)
                self.assertEqual(entry["expected_law_count"], case.count)
                self.assertEqual(entry["expected_artifact_extensions"], list(case.artifacts))
                self.assertEqual(entry["flags"], list(case.flags))
                self.assertEqual(entry["expected_diagnostic_codes"], list(case.codes))
                self.assertEqual(entry["expected_reason_contains"], case.reason or None)
                self.assertEqual(entry["expected_witness"], case.witness)
                self.assertEqual(entry["environment_overrides"], case.env)

    def test_expected_outcomes_are_not_inferred_from_exit_status(self):
        case = baseline.Case("test", {}, 1)
        self.assertEqual(baseline.validate(case, self.sample()), [])
        self.assertTrue(baseline.validate(case, self.sample(stdout='{"schema_version":1,"laws":[]}')))
        self.assertTrue(baseline.validate(case, self.sample(stdout='{"schema_version":1,"laws":[null]}')))
        self.assertTrue(baseline.validate(case, self.sample(exit_code=1)))
        rejected = baseline.Case("rejection", {}, 1, "unverified", codes=("V0203",), reason="budget")
        report = {"schema_version": 1, "laws": [{"target": {"function": "f"}, "requirement_digest": "digest",
                                                  "status": "unverified", "reason": "budget exhausted"}]}
        sample = self.sample(exit_code=1, stdout=json.dumps(report), stderr='{"code":"V0203"}')
        self.assertEqual(baseline.validate(rejected, sample), [])
        wrong_code = self.sample(exit_code=1, stdout=json.dumps(report), stderr='{"code":"V0201"}')
        self.assertIn("unexpected diagnostic codes", baseline.validate(rejected, wrong_code))

    def test_artifact_metadata_required(self):
        case = baseline.Case("test", {}, 1, artifacts=(".lean", ".ndjson"))
        files = {"Proof.lean": {"bytes": 1}, "Proof.ndjson": {"bytes": 1, "metadata": {
            "format": "3.1.0", "lean_version": "4.36.0", "lean_commit": baseline.LEAN_COMMIT
        }}}
        self.assertEqual(baseline.validate(case, self.sample(artifacts=files)), [])
        files["Proof.ndjson"]["metadata"]["lean_commit"] = "wrong"
        self.assertIn("unexpected replay artifact metadata",
                      baseline.validate(case, self.sample(artifacts=files)))

    def test_quantiles_exclude_first_and_budgets_are_observation_based(self):
        samples = [self.sample(wall_ms=120, peak_rss_kib=500)] + [
            self.sample(wall_ms=i, artifacts={"file": {"bytes": i}}) for i in range(1, 21)
        ]
        summary = baseline.summarize(samples)
        self.assertEqual(summary["first_wall_ms"], 120)
        self.assertEqual(summary["repeat_median_ms"], 10.5)
        self.assertEqual(summary["repeat_p95_ms"], 19)
        self.assertEqual(summary["peak_rss_kib"], 500)
        self.assertEqual(summary["max_artifact_bytes"], 20)
        self.assertEqual(baseline.proposed_budgets(summary)["repeat_p95_ms"], 38)

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux wait4 measurement")
    def test_command_measurement_and_timeout(self):
        with tempfile.TemporaryDirectory() as directory:
            result = baseline.run_measured([sys.executable, "-c", "print('ok')"], directory, os.environ, 5)
            self.assertEqual(result["stdout"], "ok\n")
            self.assertEqual(result["exit_code"], 0)
            self.assertGreater(result["peak_rss_kib"], 0)
            result = baseline.run_measured([sys.executable, "-c", "import time; time.sleep(10)"],
                                           directory, os.environ, 0.05)
            self.assertTrue(result["harness_timeout"])
            self.assertLess(result["exit_code"], 0)

    def test_dirty_checkout_cannot_pass_attestation(self):
        from unittest.mock import patch
        with patch.object(baseline, "git", side_effect=["/tmp/baseline", baseline.BASELINE_REVISION, " M Cargo.toml"]):
            with self.assertRaisesRegex(ValueError, "tracked files must be clean"):
                baseline.assert_baseline(Path("/tmp/baseline"))


if __name__ == "__main__":
    unittest.main()
