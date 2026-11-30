"""Harness contract tests; actual proof checks require a staged meshc."""

import contextlib
import errno
import hashlib
import io
import json
import os
from pathlib import Path
import re
import runpy
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SMOKE = runpy.run_path(str(Path(__file__).resolve().parents[1] /
                            "native-verification-install-smoke.py"))


class InstallSmokeTests(unittest.TestCase):
    def test_private_environment_and_expected_failure(self):
        with tempfile.TemporaryDirectory(prefix="native smoke test ") as directory:
            root = Path(directory)
            home = root / "staged home"
            home.mkdir()
            with patch.dict(os.environ, {
                "MESH_VERIFY_Z3": "ambient-z3",
                "MESH_VERIFY_LEAN": "ambient-lean",
                "MESH_VERIFY_TIMEOUT_MS": "0",
                "MESH_VERIFY_BUILD_BACKEND": "reference",
                "MESH_RT_LIB_PATH": "ambient-runtime",
                "MESH_TEST_RT_LIB_PATH": "ambient-test-runtime",
                "LEAN_PATH": "ambient-lean-path",
                "CARGO_TARGET_DIR": "ambient-target",
            }), contextlib.redirect_stdout(io.StringIO()):
                smoke = SMOKE["Smoke"](Path(sys.executable).resolve(), home, root)
                env = smoke.env
                for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN"):
                    self.assertEqual(Path(env[key]).parent, root)
                    self.assertFalse(Path(env[key]).exists())
                for key in ("MESH_VERIFY_TIMEOUT_MS", "MESH_VERIFY_BUILD_BACKEND",
                            "MESH_RT_LIB_PATH", "MESH_TEST_RT_LIB_PATH", "LEAN_PATH"):
                    self.assertNotIn(key, env)
                self.assertEqual(env["HOME"], str(home))
                self.assertEqual(list(Path(env["CARGO_TARGET_DIR"]).iterdir()), [])
                self.assertEqual(Path(env["TMPDIR"]).parent, root)

                failure = subprocess.CompletedProcess(
                    [], 1, "", '{"code":"V0003","message":"open Mesh proof goal"}\n')
                with patch.object(subprocess, "run", return_value=failure):
                    smoke.run(["test"], success=False, diagnostic=("V0003", "V0301"),
                              reason="open Mesh proof goal")
                    with self.assertRaisesRegex(RuntimeError, "unexpected exit"):
                        smoke.run(["test"])
                    with self.assertRaisesRegex(RuntimeError, "expected diagnostic"):
                        smoke.run(["test"], success=False, diagnostic="V0003",
                                  reason="wrong reason")
                with patch.object(subprocess, "run") as run:
                    with self.assertRaisesRegex(RuntimeError, "MESH_VERIFY_LEAN must remain nonexistent"):
                        smoke.run(["verify"], build_env={"MESH_VERIFY_LEAN": "ambient-lean"})
                    Path(env["MESH_VERIFY_Z3"]).touch()
                    with self.assertRaisesRegex(RuntimeError, "MESH_VERIFY_Z3 must remain nonexistent"):
                        smoke.run(["verify"])
                    run.assert_not_called()

    def test_content_address_and_fresh_artifact_required(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            data = {"format": "mesh-native-replay"}
            raw = json.dumps(data).encode()
            valid = root / f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json"
            valid.write_bytes(raw)
            self.assertEqual(SMOKE["Smoke"].artifact(root, data["format"]), (valid, data))
            with self.assertRaisesRegex(RuntimeError, "unexpected artifact format"):
                SMOKE["Smoke"].artifact(root, "mesh-native-proof-replay")
            valid.write_bytes(raw + b"\n")
            with self.assertRaisesRegex(RuntimeError, "content-addressed"):
                SMOKE["Smoke"].artifact(root, data["format"])
            (root / "stale.json").write_bytes(raw)
            with self.assertRaisesRegex(RuntimeError, "exactly one fresh artifact"):
                SMOKE["Smoke"].artifact(root, data["format"])

    def test_authored_fresh_verdict_contract(self):
        # Run the actual harness command/diagnostic plumbing against a mock
        # compiler, and inject regressions in each of the assurance checks.
        regressions = {
            None: None,
            "wrong label": "unexpected verdict",
            "changed artifact": "verdict artifact differs",
            "implicit export": "verdict without export emitted proof",
            "failed export": "rejected proof emitted positive evidence",
            "failed assurance": "unexpected verdict",
        }
        for regression, error in regressions.items():
            with self.subTest(regression=regression), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                home = root / "staged home"
                home.mkdir()
                commands = []

                def export(emit, data):
                    raw = json.dumps(data).encode()
                    emit.mkdir(exist_ok=True)
                    (emit / f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json").write_bytes(raw)

                def compiler(command, **kwargs):
                    for key, basename in (("MESH_VERIFY_Z3", "missing-z3"),
                                          ("MESH_VERIFY_LEAN", "missing-lean")):
                        path = Path(kwargs["env"][key])
                        self.assertEqual(path, root / basename)
                        self.assertFalse(path.exists())
                    args = command[1:]
                    if args == ["-V"]:
                        return subprocess.CompletedProcess(command, 0, "meshc test", "")
                    independent = "--verdict" in args
                    if args[0] == "replay":
                        artifact = json.loads(Path(args[1]).read_bytes())
                        data = {key: artifact[key] for key in ("requirement", "requirements") if key in artifact}
                        data.update(format="mesh-native-replay-report", schema_version=1,
                                    status="verified", project_match="matched",
                                    assurance="native_second_checker" if independent else "native_replay",
                                    independent_verdict=independent, obligation_digest=artifact["obligation_digest"])
                        return subprocess.CompletedProcess(command, 0, json.dumps(data), "")
                    self.assertEqual(args[0], "verify")
                    self.assertEqual(args[args.index("--backend") + 1], "native")
                    project = Path(args[1])
                    simple = project.name == "simple proof"
                    self.assertIn(project.name, ("simple proof", "structural proof"))
                    module, function = ("policy", "choose") if simple else ("flags", "drop_false_prefix")
                    source = (project / "laws" / f"{module}.law").read_text()
                    rejected = ("proof choose do\n  refl" if simple else "true -> exact ih") in source
                    emit = Path(args[args.index("--emit-proof") + 1]) if "--emit-proof" in args else None
                    commands.append((project.name, independent, emit is not None, rejected))
                    requirement = {"package": "native-install-smoke", "module": module,
                                   "function": function, "arity": 2 if simple else 1,
                                   "signature": "test", "access": "public", "requirement_digest": "a" * 64}
                    data = {"format": "mesh-native-proof-replay" if simple else "mesh-native-list-replay",
                            "obligation_digest": "b" * 64}
                    if simple:
                        data["requirements"] = [{"theorem": 0, "requirement": requirement}]
                    else:
                        data["requirement"] = requirement
                    law = {"target": {k: v for k, v in requirement.items()
                                      if k not in ("access", "requirement_digest")},
                           "access": "public", "requirement_digest": "a" * 64,
                           "status": "unverified" if rejected else "verified", "backend": "native"}
                    if not rejected:
                        law["assurance"] = "native_second_checker" if independent else "native_checked"
                        if independent and regression == "wrong label":
                            law["assurance"] = "reference_crosschecked"
                        if emit:
                            if independent and regression == "changed artifact":
                                data["obligation_digest"] = "c" * 64
                            export(emit, data)
                        elif regression == "implicit export":
                            export(project, data)
                    else:
                        self.assertTrue(independent)
                        if regression == "failed export" and emit:
                            export(emit, data)
                        if regression == "failed assurance":
                            law["assurance"] = "native_second_checker"
                    diagnostic = {"code": "V0301",
                                  "message": "native result proof did not check" if simple
                                  else "native list proof did not check"}
                    return subprocess.CompletedProcess(
                        command, int(rejected), json.dumps({"schema_version": 1, "laws": [law]}),
                        json.dumps(diagnostic) if rejected else "")

                with patch.object(subprocess, "run", side_effect=compiler), contextlib.redirect_stdout(io.StringIO()):
                    smoke = SMOKE["Smoke"](Path(sys.executable).resolve(), home, root)
                    if error:
                        with self.assertRaisesRegex(RuntimeError, error):
                            smoke.authored_proofs()
                    else:
                        smoke.authored_proofs()
                        for project in ("simple proof", "structural proof"):
                            self.assertEqual([cmd[1:] for cmd in commands if cmd[0] == project], [
                                (True, False, False), (True, True, False), (False, True, False),
                                (True, False, True), (True, True, True),
                            ])
                        self.assertEqual(len(list(root.rglob("*.mesh-proof.json"))), 4)
                        self.assertFalse(list(root.glob("failed * artifacts")))

    def test_dependent_fixture_verdict_commands_and_mutations(self):
        for binary_only in (True, False):
            with self.subTest(binary_only=binary_only), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                home = root / "staged home"
                runtime = home / ".mesh/lib" / ("mesh_rt.lib" if os.name == "nt" else "libmesh_rt.a")
                if not binary_only:
                    runtime.parent.mkdir(parents=True)
                    runtime.touch()
                smoke = SMOKE["Smoke"].__new__(SMOKE["Smoke"])
                smoke.root = root
                commands = []
                artifacts = {}

                def mutated(project):
                    markers = {
                        "named project": ("laws/propositions.law", "witness 8 do exact h"),
                        "native_generics project": ("laws/parametric.law", "        refl\n"),
                        "indexed_native project": ("laws/copy.law", "Vec.Push(head, tail, ih) -> refl"),
                        "sort project": ("sort.mpl", "value >= head"),
                    }
                    path, marker = markers[project.name]
                    return marker in (project / path).read_text()

                def compiler(args, **kwargs):
                    commands.append((args, kwargs))
                    if not args:
                        self.assertEqual(kwargs["executable"].parent, root)
                        return (SMOKE["FIXTURES"] / "proofs/sort/native.expected").read_text()
                    if args[0] == "build":
                        self.assertFalse(binary_only)
                        self.assertEqual(args[1].name, "sort project")
                        self.assertIn("value <= head", (args[1] / "sort.mpl").read_text())
                        self.assertEqual(kwargs["build_env"]["MESH_VERIFY_BUILD_BACKEND"], "native")
                        Path(kwargs["build_env"]["MESH_BUILD_TRACE_PATH"]).write_text(json.dumps({
                            "success": True, "linkCompleted": True, "runtimeLibraryPath": str(runtime),
                        }))
                        return ""
                    preserved = {"preserved": True, "changes": []}
                    if args[0] == "verify":
                        self.assertIn("--backend", args)
                        self.assertEqual(args[args.index("--backend") + 1], "native")
                        project = args[1]
                        names = sorted(name for path in (project / "laws").glob("*.law")
                                       for name in re.findall(r"^theorem (\w+)\(", path.read_text(), re.M))
                        laws = [{"target": {"package": "native-install-smoke", "module": "Logic",
                                            "function": name, "arity": 0, "signature": "() -> Prop"},
                                 "access": "theorem", "requirement_digest": "a" * 64}
                                for name in names]
                        report = {"schema_version": 1, "laws": laws}
                        if "--list" in args:
                            self.assertNotIn("--verdict", args)
                            return json.dumps(report)
                        baseline = args[args.index("--preserve") + 1]
                        self.assertEqual(json.loads(baseline.read_text()), report)
                        self.assertEqual(baseline.parent, root)
                        report["preservation"] = preserved
                        rejected = mutated(project)
                        self.assertEqual(kwargs.get("success", True), not rejected)
                        independent = "--verdict" in args
                        if rejected:
                            self.assertEqual(kwargs["diagnostic"], ("V0003", "V0301"))
                        if "--emit-proof" in args and not rejected:
                            emit = args[args.index("--emit-proof") + 1]
                            self.assertFalse(emit.exists())
                            data = {"format": "mesh-native-dependent-replay",
                                    "obligation_digest": "b" * 64,
                                    "source_model_digest": None if project.name == "named project" else [0] * 32,
                                    "requirements": [
                                        {"theorem": i, "requirement": dict(
                                            law["target"], access=law["access"],
                                            requirement_digest=law["requirement_digest"])}
                                        for i, law in enumerate(laws)]}
                            raw = json.dumps(data).encode()
                            emit.mkdir()
                            artifact = emit / f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json"
                            artifact.write_bytes(raw)
                            artifacts[artifact] = project
                        for law in laws:
                            law.update(status="unverified" if rejected else "verified", backend="native")
                            if not rejected:
                                law["assurance"] = "native_second_checker" if independent else "native_checked"
                        return json.dumps(report)
                    self.assertEqual(args[0], "replay")
                    artifact = args[1]
                    data = json.loads(artifact.read_bytes())
                    project = artifacts[artifact]
                    matched = "--project" in args
                    self.assertEqual(matched, "--preserve" in args)
                    if matched:
                        self.assertEqual(args[args.index("--project") + 1], project)
                    rejected = matched and mutated(project)
                    self.assertEqual(kwargs.get("success", True), not rejected)
                    independent = "--verdict" in args and not rejected
                    return json.dumps({
                        "format": "mesh-native-replay-report", "schema_version": 1,
                        "status": "unverified" if rejected else "verified",
                        "project_match": "not_matched" if rejected else "matched" if matched else "not_checked",
                        "assurance": "native_second_checker" if independent else "native_replay",
                        "independent_verdict": independent, "obligation_digest": data["obligation_digest"],
                        "requirements": data["requirements"], "preservation": preserved if matched else None,
                    })

                with patch.object(smoke, "run", side_effect=compiler), contextlib.redirect_stdout(io.StringIO()):
                    smoke.dependent_proofs(home, binary_only=binary_only)
                self.assertEqual(sorted(len(json.loads(p.read_bytes())["requirements"]) for p in artifacts),
                                 [3, 3, 3, 3, 4, 4, 10, 10])
                for project in set(artifacts.values()):
                    verifies = [(args, kw) for args, kw in commands if args[:2] == ["verify", project]
                                and "--list" not in args]
                    good = [args for args, kw in verifies if kw.get("success", True)]
                    self.assertEqual([("--verdict" in a, "--emit-proof" in a) for a in good],
                                     [(True, False), (True, True), (False, True)])
                    failed = [args for args, kw in verifies if kw.get("success") is False]
                    self.assertEqual([("--verdict" in a, "--emit-proof" in a) for a in failed],
                                     [(True, False), (True, True)]
                                     + ([(False, True)] if project.name == "sort project" else []))
                    self.assertTrue(mutated(project))
                    ordinary = next(p for p, owner in artifacts.items()
                                    if owner == project and not p.parent.name.endswith(" verdict"))
                    verdict = next(p for p, owner in artifacts.items()
                                   if owner == project and p.parent.name.endswith(" verdict"))
                    self.assertEqual(ordinary.name, verdict.name)
                    self.assertEqual(ordinary.read_bytes(), verdict.read_bytes())
                    replays = [args for args, kw in commands if args[:2] == ["replay", ordinary]]
                    self.assertTrue(any("--project" in args and "--verdict" in args for args in replays))
                    self.assertTrue(any("--project" not in args and "--verdict" in args for args in replays))
                self.assertEqual(sum(bool(args) and args[0] == "build" for args, _ in commands),
                                 0 if binary_only else 1)
                self.assertEqual(sum(not args for args, _ in commands), 0 if binary_only else 1)
                self.assertEqual(sum(kw.get("success") is False for _, kw in commands), 10)
                self.assertIn("value >= head", (root / "sort project/sort.mpl").read_text())
                self.assertFalse(list(root.glob("failed * artifacts")))

    def test_replay_report_requires_exact_project_match_and_coverage(self):
        data = {"requirements": [{"theorem": 1}], "obligation_digest": "digest"}
        report = dict(data, format="mesh-native-replay-report", schema_version=1, status="verified",
                      project_match="not_checked", assurance="native_second_checker",
                      independent_verdict=True)
        check = SMOKE["Smoke"].replay_result
        check(report, data, independent=True, project_match="not_checked")
        with self.assertRaisesRegex(RuntimeError, "unexpected replay result"):
            check(report, data, independent=True)
        with self.assertRaisesRegex(RuntimeError, "replay requirement does not match"):
            check(dict(report, requirements=[]), data, independent=True, project_match="not_checked")
        with self.assertRaisesRegex(RuntimeError, "unexpected replay result"):
            check(dict(report, independent_verdict=False), data, independent=True, project_match="not_checked")

    def test_network_claim_requires_loopback_only_and_unreachable_route(self):
        with contextlib.redirect_stdout(io.StringIO()), patch.object(sys, "platform", "linux"):
            with patch.object(socket, "if_nameindex", return_value=[(1, "lo"), (2, "eth0")]):
                with self.assertRaisesRegex(RuntimeError, "unexpected network interfaces"):
                    SMOKE["check_network"](True)
            with patch.object(socket, "if_nameindex", return_value=[(1, "lo")]), \
                    patch.object(socket, "socket") as factory:
                connection = factory.return_value.__enter__.return_value
                connection.connect_ex.return_value = 0
                with self.assertRaisesRegex(RuntimeError, "expected no external route"):
                    SMOKE["check_network"](True)
                connection.connect_ex.return_value = errno.ENETUNREACH
                SMOKE["check_network"](True)


if __name__ == "__main__":
    unittest.main()
