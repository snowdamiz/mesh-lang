#!/usr/bin/env python3
"""Exercise default native verification using a staged installed meshc (no Cargo builds).

--binary-only is deliberately narrower: it exercises an extracted compiler
archive without asserting installer or runtime/linker support (currently musl).
An inventory captured here tests preservation mechanics, not release policy.
"""

import argparse
import errno
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

from native_verification_evidence import FIXTURE_FORMATS, require_exact_names

FIXTURES = Path(__file__).resolve().parents[1] / "compiler/meshc/tests/fixtures"
MANIFEST = '[package]\nname = "native-install-smoke"\nversion = "0.1.0"\n'
SIMPLE_IMPL = """pub fn choose(flag :: Bool, value :: Int) -> Int do
  if flag do
    value
  else
    0
  end
end
"""
SIMPLE_LAW = """from Policy import choose
law choose(enabled :: Bool, n :: Int) -> Int do
  if !enabled do
    0
  else
    n
  end
end
proof choose do
  cases enabled do
    false -> refl
    true -> refl
  end
end
"""
EMBEDDED = """logic do
  pub theorem reflexive(n :: Nat) do n == n end
  proof reflexive do refl end
end
"""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8", newline="\n")


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_network(isolated):
    if not isolated:
        print("Network isolation: not asserted on this run (missing checker paths only).")
        return
    # Both CI isolation mechanisms (Linux netns and Docker --network none)
    # have only loopback. Check that no external route is usable, without DNS.
    require(sys.platform == "linux", "network isolation assertion needs Linux")
    interfaces = {name for _, name in socket.if_nameindex()}
    require(interfaces == {"lo"}, f"unexpected network interfaces: {interfaces!r}")
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as connection:
        connection.settimeout(2)
        error = connection.connect_ex(("192.0.2.1", 443))
    require(error == errno.ENETUNREACH, f"expected no external route, got errno {error}")
    print("Network isolation: asserted loopback-only namespace and no external route.")


class Smoke:
    def __init__(self, meshc, home, root):
        self.meshc = meshc
        self.root = root
        self.evidence = {}
        self.env = os.environ.copy()
        for key in (
            "MESH_VERIFY_TIMEOUT_MS", "MESH_VERIFY_BUILD_BACKEND", "LEAN_PATH",
            "LEAN_SRC_PATH", "LEAN_SYSROOT", "MESH_RT_LIB_PATH",
            "MESH_TEST_RT_LIB_PATH", "MESH_BUILD_TRACE_PATH", "MESH_DIAGNOSTICS",
        ):
            self.env.pop(key, None)
        empty_target = root / "empty cargo target"
        empty_target.mkdir()
        child_temp = root / "child temp"
        child_temp.mkdir()
        self.env.update(
            HOME=str(home),
            USERPROFILE=str(home),
            CARGO_TARGET_DIR=str(empty_target),
            TMP=str(child_temp),
            TEMP=str(child_temp),
            TMPDIR=str(child_temp),
            MESH_VERIFY_Z3=str(root / "missing-z3"),
            MESH_VERIFY_LEAN=str(root / "missing-lean"),
        )
        for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN"):
            require(not Path(self.env[key]).exists(), f"{key} must not exist")
            print(f"{key}={self.env[key]} (nonexistent)")
        print(f"meshc={meshc}; sha256={sha256(meshc)}")
        print("Ambient PATH checker lookup (not assumed absent): "
              + ", ".join(f"{tool}={shutil.which(tool) or 'not found'}"
                          for tool in ("z3", "lean", "leanexport", "con-leche")))
        self.run(["-V"])

    def run(self, args, *, success=True, diagnostic=None, reason=None, build_env=None,
            executable=None):
        command = [str(executable or self.meshc), *map(str, args)]
        print(f"==> {command}", flush=True)
        env = self.env | (build_env or {})
        for key in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN"):
            require(env[key] == self.env[key] and not Path(env[key]).exists(),
                    f"{key} must remain nonexistent")
        result = subprocess.run(
            command, cwd=self.root, env=env, capture_output=True,
            encoding="utf-8", errors="replace", timeout=180,
        )
        print(f"exit={result.returncode}\n[stdout]\n{result.stdout}\n[stderr]\n{result.stderr}",
              flush=True)
        require((result.returncode == 0) == success, f"unexpected exit status: {command}")
        if diagnostic:
            codes = (diagnostic,) if isinstance(diagnostic, str) else diagnostic
            diagnostics = [json.loads(line) for line in result.stderr.splitlines() if line.strip()]
            require(any(d.get("code") in codes
                        and (reason is None or reason in d.get("message", ""))
                        for d in diagnostics),
                    f"expected diagnostic {codes} ({reason}), got {diagnostics}")
        return result.stdout

    def project(self, name):
        project = self.root / name
        write(project / "mesh.toml", MANIFEST)
        write(project / "main.mpl", "fn main() do nil end\n")
        return project

    def verify(self, project, *args, **kwargs):
        return json.loads(self.run(["verify", project, "--json", *args],
                                   **kwargs))

    def replay(self, project, artifact, *args, **kwargs):
        binding = [] if project is None else ["--project", project]
        return json.loads(self.run(["replay", artifact, *binding, "--json", *args], **kwargs))

    @staticmethod
    def law(report, function, status=None, assurance=None):
        require(report["schema_version"] == 1, "unexpected inventory schema")
        laws = report["laws"]
        require(len(laws) == 1, f"expected exactly one law: {report}")
        law = laws[0]
        require(law["target"]["package"] == "native-install-smoke"
                and law["target"]["function"] == function, f"wrong requirement: {law}")
        if status is None:
            require(not {"status", "backend", "assurance"} & law.keys(),
                    f"inventory unexpectedly contains verdict: {law}")
        else:
            require(law["status"] == status and law["backend"] == "native"
                    and law.get("assurance") == assurance, f"unexpected verdict: {law}")
        return law

    @staticmethod
    def artifact(directory, expected_format):
        paths = list(directory.iterdir())
        require(len(paths) == 1, f"expected exactly one fresh artifact: {paths}")
        path = paths[0]
        raw = path.read_bytes()
        require(path.name == f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json",
                f"wrong content-addressed artifact name: {path}")
        data = json.loads(raw)
        require(data["format"] == expected_format, f"unexpected artifact format: {path}")
        return path, data

    def remember_artifact(self, fixture, artifact):
        """Snapshot the exact positive bytes after both local replays succeed."""
        name = f"{fixture}.mesh-proof.json"
        require(name in FIXTURE_FORMATS and name not in self.evidence,
                f"unexpected or duplicate evidence fixture: {name}")
        raw = artifact.read_bytes()
        require(artifact.name == f"Proof_{hashlib.sha256(raw).hexdigest()}.mesh-proof.json",
                f"replayed artifact content changed: {artifact}")
        require(json.loads(raw)["format"] == FIXTURE_FORMATS[name],
                f"unexpected evidence format for {name}")
        self.evidence[name] = raw

    def export_evidence(self, directory):
        require_exact_names(self.evidence, FIXTURE_FORMATS, "smoke evidence fixtures")
        # No stale files and no rewriting/normalization of the checked artifact.
        directory.mkdir(parents=True, exist_ok=False)
        for name, raw in self.evidence.items():
            (directory / name).write_bytes(raw)
        print(f"Saved {len(self.evidence)} locally replayed fixtures to {directory}")

    @staticmethod
    def replay_result(report, data, *, independent, project_match="matched", status="verified"):
        require(report["format"] == "mesh-native-replay-report"
                and report["schema_version"] == 1
                and report["status"] == status
                and report["project_match"] == project_match
                and report["assurance"] == ("native_second_checker" if independent else "native_replay")
                and report["independent_verdict"] is independent
                and report["obligation_digest"] == data["obligation_digest"],
                f"unexpected replay result: {report}")
        field = "requirement" if "requirement" in data else "requirements"
        require(report[field] == data[field], "replay requirement does not match artifact")

    def backend_selection(self):
        # Exercise automatic and authored routes with both checker paths
        # nonexistent, including their explicit reference escape.
        for name, implementation, law_source, function, diagnostic, reason in (
            ("scalar backend", (FIXTURES / "laws/policy.mpl").read_text(encoding="utf-8"),
             (FIXTURES / "laws/retry.law").read_text(encoding="utf-8"),
             "retry", "V0201", "set MESH_VERIFY_Z3"),
            ("proof backend", SIMPLE_IMPL, SIMPLE_LAW,
             "choose", "V0202", "set MESH_VERIFY_LEAN"),
        ):
            project = self.project(name)
            write(project / "policy.mpl", implementation)
            write(project / "laws/policy.law", law_source)
            inventory = self.law(self.verify(project, "--list"), function)
            for flags, assurance in (((), "native_checked"), (("--verdict",), "native_second_checker")):
                default = self.verify(project, *flags)
                explicit = self.verify(project, "--backend", "native", *flags)
                law = self.law(default, function, "verified", assurance)
                self.law(explicit, function, "verified", assurance)
                require(default == explicit, "default and explicit native reports differ")
                require(law["target"] == inventory["target"]
                        and law["requirement_digest"] == inventory["requirement_digest"],
                        "backend changed requirement identity")
                reference = self.verify(project, "--backend", "reference", *flags,
                                        success=False, diagnostic=diagnostic, reason=reason)
                require(reference["schema_version"] == 1 and len(reference["laws"]) == 1,
                        f"unexpected reference report: {reference}")
                law = reference["laws"][0]
                require(law["status"] == "unverified" and not {"backend", "assurance"} & law.keys()
                        and law["target"] == inventory["target"]
                        and law["requirement_digest"] == inventory["requirement_digest"],
                        f"reference escape did not fail closed: {law}")

    def scalar(self):
        project = self.project("scalar project")
        impl_path = project / "policy.mpl"
        law_path = project / "laws/retry.law"
        policy = (FIXTURES / "laws/policy.mpl").read_text(encoding="utf-8")
        expectation = (FIXTURES / "laws/retry.law").read_text(encoding="utf-8")
        write(impl_path, policy)
        write(law_path, expectation)
        # This baseline is frozen before mutations, outside the candidate project.
        baseline = self.root / "baseline.json"
        inventory = self.run(["verify", project, "--list", "--json"])
        listed = self.law(json.loads(inventory), "retry")
        write(baseline, inventory)
        baseline_bytes = baseline.read_bytes()
        emit = self.root / "scalar artifacts"
        result = self.verify(project, "--verdict", "--preserve", baseline, "--emit-proof", emit)
        law = self.law(result, "retry", "verified", "native_second_checker")
        require(law["target"] == listed["target"]
                and law["requirement_digest"] == listed["requirement_digest"],
                "verification changed inventory identity")
        require(result["preservation"]["preserved"] is True, "verification did not preserve inventory")
        artifact, data = self.artifact(emit, "mesh-native-replay")
        requirement = dict(listed["target"], access=listed["access"],
                           requirement_digest=listed["requirement_digest"])
        require(data["requirement"] == requirement, "scalar artifact does not bind inventory")
        for options, independent in [((), False), (("--verdict",), True)]:
            result = self.replay(project, artifact, *options, "--preserve", baseline)
            self.replay_result(result, data, independent=independent)
            require(result["preservation"]["preserved"] is True, "replay did not preserve inventory")
        self.remember_artifact("scalar", artifact)

        # Same law, different implementation: old replay must fail; fresh
        # verification must falsify it and must not export positive evidence.
        write(impl_path, policy.replace("remaining > 0", "remaining > 0 && remaining <= 8"))
        result = self.replay(project, artifact, "--verdict", success=False, diagnostic="V0302")
        require(result["project_match"] == "not_matched" and result["status"] == "unverified"
                and result["independent_verdict"] is False, f"stale replay accepted: {result}")
        failed_emit = self.root / "failed artifacts"
        result = self.verify(project, "--verdict", "--preserve", baseline,
                             "--emit-proof", failed_emit, success=False, diagnostic="V0001")
        law = self.law(result, "retry", "falsified")
        require(law["inputs"]["status"] in (429, 503) and law["inputs"]["left"] > 8
                and law["expected"] is True and law["actual"] is False,
                f"unexpected counterexample: {law}")
        require(result["preservation"]["preserved"] is True, "implementation changed requirement")
        require(not failed_emit.exists() or not list(failed_emit.iterdir()), "failed law emitted proof")

        # A true but changed requirement is still a preservation violation.
        write(impl_path, policy)
        write(law_path, expectation.replace("left > 0", "left >= 1"))
        result = self.verify(project, "--preserve", baseline, success=False, diagnostic="V0002")
        self.law(result, "retry", "verified", "native_checked")
        require(result["preservation"]["preserved"] is False
                and [change["change"] for change in result["preservation"]["changes"]] == ["changed"],
                f"changed requirement not rejected: {result}")
        require(baseline.read_bytes() == baseline_bytes, "baseline was overwritten")

    def fresh_verdict(self, project, emit, artifact_format, check, *options):
        """Check fresh authored evidence, not a previously exported artifact."""
        verdict_emit = emit.with_name(f"{emit.name} verdict")
        require(not emit.exists() and not verdict_emit.exists(), "proof export directories must be fresh")
        existing = set(self.root.rglob("*.mesh-proof.json"))
        independent = check(self.verify(project, "--verdict", *options), "native_second_checker")
        require(set(self.root.rglob("*.mesh-proof.json")) == existing,
                "verdict without export emitted proof")
        require(not emit.exists() and not verdict_emit.exists(),
                "verdict without export created an export directory")

        result = self.verify(project, "--verdict", *options, "--emit-proof", verdict_emit)
        require(check(result, "native_second_checker") == independent,
                "verdict export changed requirement identities")
        verdict_artifact, _ = self.artifact(verdict_emit, artifact_format)
        verdict_bytes = verdict_artifact.read_bytes()
        require(not emit.exists(), "verdict export created the ordinary export directory")
        result = self.verify(project, *options, "--emit-proof", emit)
        require(check(result, "native_checked") == independent,
                "ordinary export changed requirement identities")
        artifact, data = self.artifact(emit, artifact_format)
        require(artifact.name == verdict_artifact.name
                and artifact.read_bytes() == verdict_bytes
                and verdict_artifact.read_bytes() == verdict_bytes,
                "verdict artifact differs from ordinary native export")
        return artifact, data

    def rejected_verdict(self, project, failed_emit, check, *options, diagnostic, reason=None):
        require(not failed_emit.exists(), "failed export directory must be fresh")
        existing = set(self.root.rglob("*.mesh-proof.json"))
        for export in ((), ("--emit-proof", failed_emit)):
            report = self.verify(project, "--verdict", *options, *export,
                                 success=False, diagnostic=diagnostic, reason=reason)
            check(report, None)
            require(not failed_emit.exists() or not list(failed_emit.iterdir()),
                    "rejected proof emitted positive evidence")
            require(set(self.root.rglob("*.mesh-proof.json")) == existing,
                    "rejected verdict emitted proof")

    def authored(self, name, module, implementation, law_source, function, artifact_format,
                 *, evidence_name, proof_mutation, rejection_reason):
        project = self.project(name)
        write(project / f"{module}.mpl", implementation)
        law_path = project / "laws" / f"{module}.law"
        write(law_path, law_source)

        def identity(report, assurance, status="verified"):
            law = self.law(report, function, status, assurance)
            return dict(law["target"], access=law["access"],
                        requirement_digest=law["requirement_digest"])

        emit = self.root / f"{name} artifacts"
        artifact, data = self.fresh_verdict(project, emit, artifact_format, identity)
        self.replay_result(self.replay(project, artifact), data, independent=False)
        self.replay_result(self.replay(project, artifact, "--verdict"), data, independent=True)
        self.remember_artifact(evidence_name, artifact)

        # The requirement remains true, but the authored proof is invalid.
        # Do not silently switch to automatic checking or produce evidence.
        mutated = law_source.replace(*proof_mutation)
        require(mutated != law_source, f"{name} proof mutation did not change source")
        write(law_path, mutated)

        def check_failure(report, assurance):
            requirement = identity(report, assurance, "unverified")
            saved = data["requirement"] if "requirement" in data else data["requirements"][0]["requirement"]
            require(requirement == saved, "rejected proof changed requirement identity")

        self.rejected_verdict(project, self.root / f"failed {name} artifacts", check_failure,
                              diagnostic="V0301", reason=rejection_reason)

    def authored_proofs(self):
        self.authored("simple proof", "policy", SIMPLE_IMPL, SIMPLE_LAW,
                      "choose", "mesh-native-proof-replay",
                      evidence_name="first-order",
                      proof_mutation=("cases enabled do\n    false -> refl\n    true -> refl\n  end", "refl"),
                      rejection_reason="native result proof did not check")
        self.authored("structural proof", "flags",
                      (FIXTURES / "proofs/flags.mpl").read_text(encoding="utf-8"),
                      (FIXTURES / "proofs/flags.law").read_text(encoding="utf-8"),
                      "drop_false_prefix", "mesh-native-list-replay",
                      evidence_name="list",
                      proof_mutation=("false -> exact ih\n        true -> refl",
                                      "false -> refl\n        true -> exact ih"),
                      rejection_reason="native list proof did not check")

    @staticmethod
    def named_requirements(report, functions, *, status=None, assurance=None):
        require(report["schema_version"] == 1, "unexpected inventory schema")
        laws = report["laws"]
        require(sorted(law["target"]["function"] for law in laws) == sorted(functions),
                f"wrong named theorem coverage: {report}")
        requirements = {}
        for law in laws:
            target = law["target"]
            require(target["package"] == "native-install-smoke" and law["access"] == "theorem",
                    f"wrong named theorem identity: {law}")
            if status is None:
                require(not {"status", "backend", "assurance"} & law.keys(),
                        f"inventory unexpectedly contains verdict: {law}")
            else:
                require(law["status"] == status and law["backend"] == "native"
                        and law.get("assurance") == assurance,
                        f"unexpected named theorem verdict: {law}")
            requirements[target["function"]] = dict(
                target, access=law["access"], requirement_digest=law["requirement_digest"])
        return requirements

    @staticmethod
    def preserved(report):
        require(report["preservation"] == {"preserved": True, "changes": []},
                f"named theorem inventory not preserved: {report}")

    def dependent(self, fixture, implementation, law_files, functions):
        project = self.project(f"{fixture} project")
        source = FIXTURES / "proofs" / fixture
        for filename in (implementation, "main.mpl"):
            write(project / filename, (source / filename).read_text(encoding="utf-8"))
        for filename in law_files:
            write(project / "laws" / filename, (source / filename).read_text(encoding="utf-8"))

        return self.check_dependent(project, fixture, functions, source_bound=True)

    def check_dependent(self, project, fixture, functions, *, source_bound):
        baseline = self.root / f"{fixture} baseline.json"
        inventory = self.run(["verify", project, "--list", "--json"])
        requirements = self.named_requirements(json.loads(inventory), functions)
        write(baseline, inventory)
        baseline_bytes = baseline.read_bytes()
        emit = self.root / f"{fixture} artifacts"

        def check(report, assurance):
            require(self.named_requirements(report, functions, status="verified", assurance=assurance)
                    == requirements, "verification changed named theorem identities")
            self.preserved(report)
            return requirements

        artifact, data = self.fresh_verdict(project, emit, "mesh-native-dependent-replay",
                                            check, "--preserve", baseline)
        requests = data["requirements"]
        require(len(requests) == len(requirements)
                and {r["requirement"]["function"]: r["requirement"] for r in requests} == requirements,
                "dependent artifact does not bind the complete theorem inventory")
        source_digest = data.get("source_model_digest")
        if source_bound:
            require(isinstance(source_digest, list) and len(source_digest) == 32,
                    "dependent artifact is missing its executable model binding")
        else:
            require(source_digest is None, "closed dependent artifact claimed an executable model binding")
        for options, independent in [((), False), (("--verdict",), True)]:
            result = self.replay(project, artifact, *options, "--preserve", baseline)
            self.replay_result(result, data, independent=independent)
            self.preserved(result)
            result = self.replay(None, artifact, *options)
            self.replay_result(result, data, independent=independent, project_match="not_checked")
            require(result["preservation"] is None, "detached replay claimed preservation")
        require(baseline.read_bytes() == baseline_bytes, "named baseline was overwritten")
        self.remember_artifact({"native_generics": "tree", "indexed_native": "vector"}.get(fixture, fixture),
                               artifact)
        return project, baseline, artifact, data

    def reject_dependent(self, project, baseline, functions, source_path, mutation, failed_emit):
        original = source_path.read_text(encoding="utf-8")
        mutated = original.replace(*mutation)
        require(mutated != original, f"{source_path} mutation did not change source")
        write(source_path, mutated)
        baseline_bytes = baseline.read_bytes()
        requirements = self.named_requirements(json.loads(baseline_bytes), functions)

        def check(report, assurance):
            require(self.named_requirements(report, functions, status="unverified", assurance=assurance)
                    == requirements, "rejected proof changed named theorem identities")
            self.preserved(report)

        self.rejected_verdict(project, failed_emit, check, "--preserve", baseline,
                              diagnostic=("V0003", "V0301"))
        require(baseline.read_bytes() == baseline_bytes, "named baseline was overwritten")

    def dependent_proofs(self, home, *, binary_only):
        project = self.project("named project")
        law = project / "laws/propositions.law"
        write(law, (FIXTURES / "proofs/propositions.law").read_text(encoding="utf-8"))
        functions = ("copy_is_identity", "invariant_has_witness", "preserves_equality")
        _, baseline, _, _ = self.check_dependent(project, "named", functions, source_bound=False)
        self.reject_dependent(project, baseline, functions, law,
                              ("witness 7 do exact h", "witness 8 do exact h"),
                              self.root / "failed named artifacts")

        functions = ("mirror_twice", "mirror_int_twice", "mirror_bool_twice", "wraps_payload")
        project, baseline, _, _ = self.dependent(
            "native_generics", "trees.mpl", ("parametric.law", "concrete.law"), functions)
        self.reject_dependent(project, baseline, functions, project / "laws/parametric.law",
                              ("rewrite ih_left do rewrite ih_right do refl end end", "refl"),
                              self.root / "failed native_generics artifacts")

        functions = ("only_returns_head", "first_returns_head", "copy_preserves_contents")
        project, baseline, _, _ = self.dependent(
            "indexed_native", "vector.mpl", ("first.law", "parametric.law", "copy.law"), functions)
        self.reject_dependent(project, baseline, functions, project / "laws/copy.law",
                              ("exact congr(Vec.Push(head), ih)", "refl"),
                              self.root / "failed indexed_native artifacts")

        functions = ("signed_le_trans", "signed_le_of_not_le", "insert_perm", "bound_from_cons",
                     "bound_cons", "lift_bound", "bound_insert", "empty_bound", "insert_ordered",
                     "sort_ordered_permutation")
        project, baseline, artifact, data = self.dependent(
            "sort", "sort.mpl", ("requirements.law", "proofs.law"), functions)
        baseline_bytes = baseline.read_bytes()
        artifact_bytes = artifact.read_bytes()
        if not binary_only:
            runtime = home / ".mesh/lib" / ("mesh_rt.lib" if os.name == "nt" else "libmesh_rt.a")
            require(runtime.is_file(), f"missing staged runtime: {runtime}")
            output = self.root / ("sort-native.exe" if os.name == "nt" else "sort-native")
            self.traced(["build", project, "--output", output, "--no-color"], runtime, "sort build")
            expected = (FIXTURES / "proofs/sort/native.expected").read_text(encoding="utf-8")
            require(self.run([], executable=output) == expected, "compiled sort output mismatch")

        # The same requirements must remain present, but changing the actual
        # insertion order invalidates their proof and the old project binding.
        failed_emit = self.root / "failed sort artifacts"
        self.reject_dependent(project, baseline, functions, project / "sort.mpl",
                              ("value <= head", "value >= head"), failed_emit)
        result = self.verify(project, "--preserve", baseline, "--emit-proof", failed_emit,
                             success=False, diagnostic=("V0003", "V0301"))
        require(self.named_requirements(result, functions, status="unverified")
                == self.named_requirements(json.loads(baseline_bytes), functions),
                "sort mutation changed named theorem identities")
        self.preserved(result)
        require(not failed_emit.exists() or not list(failed_emit.iterdir()),
                "rejected sort proof emitted positive evidence")
        result = self.replay(project, artifact, "--verdict", "--preserve", baseline,
                             success=False, diagnostic=("V0003", "V0301", "V0302"))
        self.replay_result(result, data, independent=False, project_match="not_matched",
                           status="unverified")
        self.preserved(result)
        # Detached evidence is still valid; it is not evidence for the new project.
        result = self.replay(None, artifact, "--verdict")
        self.replay_result(result, data, independent=True, project_match="not_checked")
        require(result["preservation"] is None, "detached replay claimed preservation")
        require(baseline.read_bytes() == baseline_bytes, "sort baseline was overwritten")
        require(artifact.read_bytes() == artifact_bytes, "sort artifact was overwritten")

    def traced(self, args, runtime, label, *, backend=None):
        trace = self.root / f"{label}.trace.json"
        require(not trace.exists(), f"{label} build trace must be fresh")
        build_env = {"MESH_BUILD_TRACE_PATH": str(trace)}
        if backend is not None:
            build_env["MESH_VERIFY_BUILD_BACKEND"] = backend
        stdout = self.run(args, build_env=build_env)
        record = json.loads(trace.read_text(encoding="utf-8"))
        require(record["success"] is True and record["linkCompleted"] is True
                and Path(record["runtimeLibraryPath"]).samefile(runtime),
                f"{label} did not link the installed runtime: {record}")
        print(f"{label} linked installed runtime {record['runtimeLibraryPath']}")
        return stdout

    def embedded(self, home):
        library_dir = home / ".mesh/lib"
        libraries = ("mesh_rt.lib", "mesh_test_rt.lib") if os.name == "nt" else (
            "libmesh_rt.a", "libmesh_test_rt.a")
        for lib in libraries:
            require((library_dir / lib).is_file(), f"missing staged runtime: {library_dir / lib}")
        project = self.project("embedded project")
        source = project / "receipt.mpl"
        write(source, EMBEDDED)
        write(project / "main.mpl", """from Receipt import reflexive
fn for_two() -> Proof<NatEq<2, 2>> do reflexive(2) end
fn consume(evidence :: Proof<NatEq<2, 2>>) -> Int = 2
fn main() do println("${consume(for_two())}") end
""")
        test_file = project / "tests" / "evidence.test.mpl"
        write(test_file, """from Receipt import reflexive

fn checked_value(evidence :: Proof<NatEq<2, 2>>) -> Int = 2

test("checked evidence") do
  assert_eq(checked_value(reflexive(2)), 2)
end
""")
        suffix = ".exe" if os.name == "nt" else ""
        for backend in (None, "native"):
            label = backend or "default"
            output = self.root / f"checked-{label}{suffix}"
            self.traced(["build", project, "--output", output, "--no-color"],
                        library_dir / libraries[0], f"{label} build", backend=backend)
            require(self.run([], executable=output).strip() == "2", "embedded executable output mismatch")
            stdout = self.traced(["test", test_file, "--no-color"],
                                 library_dir / libraries[1], f"{label} test", backend=backend)
            require("1 test file passed" in stdout and "checked evidence" in stdout,
                    "embedded test did not execute")

        # An explicit reference selection must still require Lean, even
        # for a valid proof. No executable or passing test may result.
        reference_env = {"MESH_VERIFY_BUILD_BACKEND": "reference"}
        missing = {"diagnostic": "V0202", "reason": "set MESH_VERIFY_LEAN"}
        rejected = self.root / f"rejected-reference{suffix}"
        self.run(["build", project, "--output", rejected, "--json"],
                 success=False, build_env=reference_env, **missing)
        require(not rejected.exists(), "reference build produced executable without Lean")
        stdout = self.run(["test", test_file, "--json"], success=False, build_env=reference_env, **missing)
        require("1 test file passed" not in stdout, "reference test ran without Lean")

        write(source, EMBEDDED.replace("do refl end", "do goal end"))
        # An open goal may be rejected during elaboration (V0003) or proof
        # checking (V0301). Require the actual reason, not an arbitrary error.
        open_goal = {"diagnostic": ("V0003", "V0301"), "reason": "open Mesh proof goal"}
        for backend in (None, "native"):
            rejected = self.root / f"rejected-{backend or 'default'}{suffix}"
            build_env = {"MESH_VERIFY_BUILD_BACKEND": backend} if backend else {}
            self.run(["build", project, "--output", rejected, "--json"],
                     success=False, build_env=build_env, **open_goal)
            require(not rejected.exists(), "invalid embedded proof produced executable")
            stdout = self.run(["test", test_file, "--json"], success=False, build_env=build_env, **open_goal)
            require("1 test file passed" not in stdout, "invalid embedded proof test ran")


def main():
    # Logs may contain UTF-8 compiler diagnostics even when PowerShell's
    # redirected output stream uses a legacy Windows code page.
    sys.stdout.reconfigure(errors="backslashreplace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--meshc", required=True, type=Path)
    parser.add_argument("--home", required=True, type=Path)
    parser.add_argument("--binary-only", action="store_true")
    parser.add_argument("--network-isolated", action="store_true")
    parser.add_argument("--artifact-output-dir", type=Path,
                        help="new directory for exact positive, locally replayed fixture artifacts")
    args = parser.parse_args()
    meshc, home = args.meshc.resolve(strict=True), args.home.resolve(strict=True)
    require(meshc.is_file() and home.is_dir(), "expected compiler file and home directory")
    if not args.binary_only:
        require(meshc == (home / ".mesh/bin" / ("meshc.exe" if os.name == "nt" else "meshc")).resolve(),
                "expected meshc under the staged install home")
    if args.artifact_output_dir is not None:
        require(not args.artifact_output_dir.exists(), "artifact output directory must be fresh")
    check_network(args.network_isolated)
    with tempfile.TemporaryDirectory(prefix="mesh native smoke ") as directory:
        smoke = Smoke(meshc, home, Path(directory).resolve())
        smoke.backend_selection()
        smoke.scalar()
        smoke.authored_proofs()
        smoke.dependent_proofs(home, binary_only=args.binary_only)
        if args.binary_only:
            print("Binary-only scope: sort execution, embedded build/test and installer not exercised.")
        else:
            smoke.embedded(home)
        if args.artifact_output_dir is not None:
            smoke.export_evidence(args.artifact_output_dir)
        print("Native default smoke: backend selection, scalar, preservation, falsification, simple, structural,"
              " named, generic Tree, indexed Vector and sort fresh native verdict/export/replay"
              " (including rejected mutations) passed"
              + (" (binary only)." if args.binary_only else "; sort execution and embedded build/test passed."))


if __name__ == "__main__":
    main()
