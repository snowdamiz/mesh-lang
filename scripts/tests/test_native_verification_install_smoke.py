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

SCRIPTS = Path(__file__).resolve().parents[1]
with patch.object(sys, "path", [str(SCRIPTS), *sys.path]):
    import native_verification_evidence as EVIDENCE
    SMOKE = runpy.run_path(str(SCRIPTS / "native-verification-install-smoke.py"))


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

    def test_backend_selection_checks_default_native_and_reference(self):
        regressions = {
            None: None,
            "wrong default": "unexpected verdict",
            "changed explicit": "default and explicit native reports differ",
            "reference succeeds": "unexpected exit",
            "reference diagnostic": "expected diagnostic",
            "reference assurance": "reference escape did not fail closed",
        }
        for regression, error in regressions.items():
            with self.subTest(regression=regression), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                home = root / "staged home"
                home.mkdir()
                commands = []

                def compiler(command, **kwargs):
                    env = kwargs["env"]
                    self.assertNotIn("MESH_VERIFY_BUILD_BACKEND", env)
                    for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN"):
                        self.assertFalse(Path(env[key]).exists())
                    args = command[1:]
                    if args == ["-V"]:
                        return subprocess.CompletedProcess(command, 0, "meshc test", "")
                    self.assertEqual(args[0], "verify")
                    project = Path(args[1])
                    scalar = project.name == "scalar backend"
                    self.assertIn(project.name, ("scalar backend", "proof backend"))
                    backend = args[args.index("--backend") + 1] if "--backend" in args else None
                    verdict, listed = "--verdict" in args, "--list" in args
                    commands.append((project.name, backend, verdict, listed))
                    law = {"target": {"package": "native-install-smoke",
                                      "function": "retry" if scalar else "choose"},
                           "access": "public", "requirement_digest": "a" * 64}
                    exit_code, diagnostic = 0, ""
                    if not listed:
                        if backend == "reference":
                            law["status"] = "unverified"
                            exit_code = int(regression != "reference succeeds")
                            diagnostic = json.dumps({
                                "code": "V0201" if scalar else "V0202",
                                "message": "wrong reason" if regression == "reference diagnostic"
                                else "set MESH_VERIFY_Z3" if scalar else "set MESH_VERIFY_LEAN",
                            })
                            if regression == "reference assurance":
                                law["assurance"] = "native_checked"
                        else:
                            law.update(status="verified", backend="native",
                                       assurance="native_second_checker" if verdict else "native_checked")
                            if backend is None and regression == "wrong default":
                                law["backend"] = "reference"
                            if backend == "native" and regression == "changed explicit":
                                law["requirement_digest"] = "b" * 64
                    return subprocess.CompletedProcess(
                        command, exit_code, json.dumps({"schema_version": 1, "laws": [law]}), diagnostic)

                with patch.object(subprocess, "run", side_effect=compiler), contextlib.redirect_stdout(io.StringIO()):
                    smoke = SMOKE["Smoke"](Path(sys.executable).resolve(), home, root)
                    if error:
                        with self.assertRaisesRegex(RuntimeError, error):
                            smoke.backend_selection()
                    else:
                        smoke.backend_selection()
                        for name in ("scalar backend", "proof backend"):
                            self.assertEqual([cmd[1:] for cmd in commands if cmd[0] == name], [
                                (None, False, True),
                                (None, False, False), ("native", False, False), ("reference", False, False),
                                (None, True, False), ("native", True, False), ("reference", True, False),
                            ])

    def test_embedded_default_and_explicit_backends(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            home = root / "staged home"
            library_dir = home / ".mesh/lib"
            library_dir.mkdir(parents=True)
            libraries = ("mesh_rt.lib", "mesh_test_rt.lib") if os.name == "nt" else (
                "libmesh_rt.a", "libmesh_test_rt.a")
            for library in libraries:
                (library_dir / library).touch()
            commands, executed = [], []

            def compiler(command, **kwargs):
                env = kwargs["env"]
                for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN"):
                    self.assertFalse(Path(env[key]).exists())
                args = command[1:]
                if args == ["-V"]:
                    return subprocess.CompletedProcess(command, 0, "meshc test", "")
                if not args:
                    self.assertTrue(Path(command[0]).exists())
                    executed.append(Path(command[0]).stem)
                    return subprocess.CompletedProcess(command, 0, "2\n", "")
                action = args[0]
                self.assertIn(action, ("build", "test"))
                backend = env.get("MESH_VERIFY_BUILD_BACKEND")
                rejected = "do goal end" in (root / "embedded project/receipt.mpl").read_text()
                commands.append((action, backend, rejected))
                if backend == "reference" or rejected:
                    self.assertIn("--json", args)
                    self.assertNotIn("MESH_BUILD_TRACE_PATH", env)
                    if backend == "reference":
                        self.assertFalse(rejected)
                        diagnostic = {"code": "V0202", "message": "set MESH_VERIFY_LEAN"}
                    else:
                        diagnostic = {"code": "V0301", "message": "open Mesh proof goal"}
                    return subprocess.CompletedProcess(command, 1, "", json.dumps(diagnostic))
                self.assertIn("--no-color", args)
                runtime = library_dir / libraries[int(action == "test")]
                Path(env["MESH_BUILD_TRACE_PATH"]).write_text(json.dumps({
                    "success": True, "linkCompleted": True, "runtimeLibraryPath": str(runtime),
                }))
                if action == "build":
                    Path(args[args.index("--output") + 1]).touch()
                return subprocess.CompletedProcess(command, 0, "1 test file passed: checked evidence", "")

            with patch.dict(os.environ, {"MESH_VERIFY_BUILD_BACKEND": "reference"}), \
                    patch.object(subprocess, "run", side_effect=compiler), contextlib.redirect_stdout(io.StringIO()):
                smoke = SMOKE["Smoke"](Path(sys.executable).resolve(), home, root)
                smoke.embedded(home)
            self.assertEqual(commands, [
                (action, backend, rejected)
                for backend, rejected in ((None, False), ("native", False), ("reference", False),
                                          (None, True), ("native", True))
                for action in ("build", "test")
            ])
            self.assertEqual(executed, ["checked-default", "checked-native"])
            self.assertEqual(len(list(root.glob("*.trace.json"))), 4)
            self.assertFalse(list(root.glob("rejected-*")))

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
                replays = []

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
                        raw = Path(args[1]).read_bytes()
                        replays.append((Path(args[1]), independent, raw))
                        artifact = json.loads(raw)
                        data = {key: artifact[key] for key in ("requirement", "requirements") if key in artifact}
                        data.update(format="mesh-native-replay-report", schema_version=1,
                                    status="verified", project_match="matched",
                                    assurance="native_second_checker" if independent else "native_replay",
                                    independent_verdict=independent, obligation_digest=artifact["obligation_digest"])
                        return subprocess.CompletedProcess(command, 0, json.dumps(data), "")
                    self.assertEqual(args[0], "verify")
                    self.assertNotIn("--backend", args)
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
                        self.assertEqual(set(smoke.evidence),
                                         {"first-order.mesh-proof.json", "list.mesh-proof.json"})
                        for project, name in (("simple proof", "first-order.mesh-proof.json"),
                                              ("structural proof", "list.mesh-proof.json")):
                            accepted = [(independent, raw) for artifact, independent, raw in replays
                                        if artifact.parent.name == f"{project} artifacts"]
                            self.assertEqual(accepted, [(False, smoke.evidence[name]),
                                                        (True, smoke.evidence[name])])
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
                smoke.evidence = {}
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
                        self.assertNotIn("MESH_VERIFY_BUILD_BACKEND", kwargs["build_env"])
                        Path(kwargs["build_env"]["MESH_BUILD_TRACE_PATH"]).write_text(json.dumps({
                            "success": True, "linkCompleted": True, "runtimeLibraryPath": str(runtime),
                        }))
                        return ""
                    preserved = {"preserved": True, "changes": []}
                    if args[0] == "verify":
                        self.assertNotIn("--backend", args)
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
                    self.assertTrue(any("--project" in args and "--verdict" not in args for args in replays))
                    filename = {"named project": "named", "native_generics project": "tree",
                                "indexed_native project": "vector", "sort project": "sort"}[project.name]
                    self.assertEqual(smoke.evidence[f"{filename}.mesh-proof.json"], ordinary.read_bytes())
                self.assertEqual(set(smoke.evidence),
                                 {f"{fixture}.mesh-proof.json" for fixture in ("named", "tree", "vector", "sort")})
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

    def test_scalar_positive_replays_are_both_required_before_capture(self):
        for fail_primary, fail_secondary in ((False, False), (True, False), (False, True)):
            with self.subTest(fail_primary=fail_primary, fail_secondary=fail_secondary), \
                    tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                smoke = SMOKE["Smoke"].__new__(SMOKE["Smoke"])
                smoke.root = root
                smoke.evidence = {}
                target = {"package": "native-install-smoke", "function": "retry"}
                listed = {"target": target, "access": "public", "requirement_digest": "a" * 64}
                law = dict(listed, status="verified", backend="native",
                           assurance="native_second_checker")
                data = {"format": "mesh-native-replay", "obligation_digest": "b" * 64,
                        "requirement": dict(target, access="public", requirement_digest="a" * 64)}
                raw = json.dumps(data, indent=2).encode() + b"\n"
                replays = []

                def report(law, preserved=True):
                    return {"schema_version": 1, "laws": [law],
                            "preservation": {"preserved": preserved,
                                             "changes": [] if preserved else [{"change": "changed"}]}}

                def verify(project, *args, **kwargs):
                    if "--emit-proof" in args and kwargs.get("success", True):
                        output = args[args.index("--emit-proof") + 1]
                        output.mkdir()
                        (output / f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json").write_bytes(raw)
                        return report(law)
                    if "--emit-proof" in args:
                        return report(dict(law, status="falsified", assurance=None,
                                           inputs={"status": 429, "left": 9}, expected=True, actual=False))
                    return report(dict(law, assurance="native_checked"), preserved=False)

                def replay(project, artifact, *args, **kwargs):
                    independent = "--verdict" in args
                    self.assertEqual(artifact.read_bytes(), raw)
                    if kwargs.get("success", True):
                        self.assertFalse(smoke.evidence)  # Neither replay on its own suffices.
                        replays.append(independent)
                        status = "unverified" if (fail_secondary if independent else fail_primary) else "verified"
                        return dict(data, format="mesh-native-replay-report", schema_version=1,
                                    status=status, project_match="matched",
                                    assurance="native_second_checker" if independent else "native_replay",
                                    independent_verdict=independent, preservation={"preserved": True})
                    return {"status": "unverified", "project_match": "not_matched",
                            "independent_verdict": False}

                with patch.object(smoke, "run", return_value=json.dumps(report(listed))), \
                        patch.object(smoke, "verify", side_effect=verify), \
                        patch.object(smoke, "replay", side_effect=replay):
                    if fail_primary or fail_secondary:
                        with self.assertRaisesRegex(RuntimeError, "unexpected replay result"):
                            smoke.scalar()
                        self.assertEqual(smoke.evidence, {})
                        self.assertEqual(replays, [False] if fail_primary else [False, True])
                    else:
                        smoke.scalar()
                        self.assertEqual(replays, [False, True])
                        self.assertEqual(smoke.evidence, {"scalar.mesh-proof.json": raw})

    def test_optional_export_and_temporary_cleanup(self):
        for retain, fail in ((False, False), (True, False), (True, True)):
            with self.subTest(retain=retain, fail=fail), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                output = root / "evidence with spaces"
                args = ["smoke", "--meshc", sys.executable, "--home", str(root), "--binary-only"]
                if retain:
                    args += ["--artifact-output-dir", str(output)]

                raw = {name: json.dumps({"format": fmt}, indent=2).encode() + b"\n"
                       for name, fmt in EVIDENCE.FIXTURE_FORMATS.items()}
                temporary_roots = []

                def scalar(smoke):
                    temporary_roots.append(smoke.root)
                    for name, payload in raw.items():
                        fixture_dir = smoke.root / name.removesuffix(".mesh-proof.json")
                        fixture_dir.mkdir()
                        artifact = fixture_dir / f"Proof_{hashlib.sha256(payload).hexdigest()}.mesh-proof.json"
                        artifact.write_bytes(payload)
                        smoke.remember_artifact(fixture_dir.name, artifact)

                def dependent(smoke, home, *, binary_only):
                    self.assertTrue(binary_only)
                    if fail:
                        raise RuntimeError("late smoke failure")

                with patch.object(sys, "argv", args), contextlib.redirect_stdout(io.TextIOWrapper(io.BytesIO())), \
                        patch.object(SMOKE["Smoke"], "backend_selection"), \
                        patch.object(SMOKE["Smoke"], "scalar", scalar), \
                        patch.object(SMOKE["Smoke"], "authored_proofs"), \
                        patch.object(SMOKE["Smoke"], "dependent_proofs", dependent):
                    if fail:
                        with self.assertRaisesRegex(RuntimeError, "late smoke failure"):
                            SMOKE["main"]()
                    else:
                        SMOKE["main"]()
                self.assertEqual(len(temporary_roots), 1)
                self.assertFalse(temporary_roots[0].exists())
                self.assertEqual(output.exists(), retain and not fail)
                if retain and not fail:
                    self.assertEqual({p.name: p.read_bytes() for p in output.iterdir()}, raw)
                    with patch.object(sys, "argv", args), \
                            contextlib.redirect_stdout(io.TextIOWrapper(io.BytesIO())), \
                            self.assertRaisesRegex(RuntimeError, "artifact output directory must be fresh"):
                        SMOKE["main"]()

    def test_export_requires_complete_fixture_set(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "evidence"
            smoke = SMOKE["Smoke"].__new__(SMOKE["Smoke"])
            smoke.evidence = {}
            with self.assertRaisesRegex(RuntimeError, "missing=.*scalar"):
                smoke.export_evidence(output)
            self.assertFalse(output.exists())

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


class ReleaseEvidenceTests(unittest.TestCase):
    def test_exact_targets_fixtures_formats_and_bytes(self):
        cases = {
            None: None,
            "missing target": "target evidence: missing=",
            "extra target": "target evidence: .*unexpected=",
            "missing fixture": "fixtures: missing=",
            "extra fixture": "fixtures: .*unexpected=",
            "nested fixture": "expected regular file",
            "different bytes": "byte mismatch",
            "wrong format": "wrong artifact format",
        }
        for case, error in cases.items():
            with self.subTest(case=case), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                for target in EVIDENCE.TARGETS:
                    child = root / (EVIDENCE.ARTIFACT_PREFIX + target)
                    child.mkdir()
                    for name, fmt in EVIDENCE.FIXTURE_FORMATS.items():
                        (child / name).write_bytes(json.dumps({"format": fmt}).encode())
                fixture = child / "scalar.mesh-proof.json"
                if case == "missing target":
                    for path in child.iterdir():
                        path.unlink()
                    child.rmdir()
                elif case == "extra target":
                    (root / (EVIDENCE.ARTIFACT_PREFIX + "unexpected")).mkdir()
                elif case == "missing fixture":
                    fixture.unlink()
                elif case == "extra fixture":
                    (child / "unexpected.mesh-proof.json").touch()
                elif case == "nested fixture":
                    fixture.unlink()
                    fixture.mkdir()
                elif case == "different bytes":
                    # Same JSON model, different bytes: must not normalize.
                    fixture.write_bytes(fixture.read_bytes() + b"\n")
                elif case == "wrong format":
                    fixture.write_bytes(b'{"format":"mesh-native-dependent-replay"}')
                with contextlib.redirect_stdout(io.StringIO()):
                    if error:
                        with self.assertRaisesRegex(RuntimeError, error):
                            EVIDENCE.compare(root)
                    else:
                        EVIDENCE.compare(root)


if __name__ == "__main__":
    unittest.main()
