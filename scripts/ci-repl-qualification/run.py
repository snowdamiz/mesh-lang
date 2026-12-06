"""Hosted-only exact-source ordinary REPL qualification; no dynamic fixture selection."""

import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

import fixtures as fx

BASE = "bff5fc60ada7400c46da8dc996a519f8d8e90e94"
SOURCES = {
    "base": (BASE, "b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1"),
    "116": ("e1c5e642bdb1c5a09cbd35d9c3107238afbc2bbd", "05f8d8f5eed5f329e1727aff8232100ce8ff19c1"),
    "118": ("03a7c911665c1cbd0dff35fc314ee9bf189a8bf3", "73a1a0a31fd43fbde60381e42d8124d6aa8c1ec7"),
}
BOOT = [
    ("mesh-verify-core", "scalar_reference", "fixed_scalar_examples"),
    ("meshc", "e2e_native_verification", "native_scalar_model_matches_compiled_machine_arithmetic"),
    ("meshc", "e2e_scalar_audit", "native_scalar_laws_and_every_reported_witness_agree_with_compiled_results"),
]
COMMON = [
    ("mesh-repl", "lib", "jit::tests::test_eval_expressions_through_the_jit"),
    ("mesh-repl", "lib", "tests::test_format_result_definition"),
    ("meshc", "e2e_repl", "compound_results_print_their_values"),
    ("mesh-typeck", "inference", "for_map_entry_bindings_accept_names_and_wildcards"),
    ("meshc", "e2e_language_fixes", "valid_map_entry_binders_bind_values_at_both_optimization_levels"),
    ("meshc", "e2e_language_fixes", "valid_top_level_let_and_for_patterns_still_bind_values"),
    ("mesh-parser", "parser_tests", "identifier_headed_parameter_patterns"),
    ("meshc", "e2e_language_fixes", "identifier_headed_parameter_patterns_execute"),
    ("meshc", "e2e_codegen_edges", "builtin_arguments_are_evaluated_once"),
    ("meshc", "e2e_codegen_edges", "loops_shadow_their_variables_and_leave_early"),
    ("mesh-typeck", "edge_cases", "duplicate_clause_and_closure_parameters_are_rejected"),
    ("meshc", "e2e_language_fixes", "duplicate_parameters_are_rejected_across_clauses_and_closures"),
]
OWNERS = {
    "116": [
        ("mesh-codegen", "lib", "tests::repl_and_application_lowering_select_different_entry_points"),
        ("mesh-codegen", "lib", "tests::merge_mir_modules_prefers_entry_module_mesh_main_when_multiple_modules_define_main"),
        ("mesh-codegen", "lib", "mir::mono::tests::monomorphize_keeps_reachable_functions"),
        ("mesh-codegen", "lib", "mir::mono::tests::monomorphize_keeps_all_without_entry"),
        ("mesh-codegen", "lib", "mir::lower::tests::lower_main_sets_entry_function"),
        ("mesh-codegen", "lib", "mir::lower::tests::lower_function_def"),
        ("mesh-codegen", "lib", "mir::lower::tests::lower_int_literal"),
        ("mesh-codegen", "lib", "mir::lower::tests::lower_if_expr"),
        ("mesh-repl", "lib", "tests::test_type_command_with_expression"),
        ("mesh-repl", "lib", "session::tests::test_wrap_expression_basic"),
        ("mesh-repl", "lib", "session::tests::test_wrap_expression_replays_bindings_inside_the_wrapper"),
        ("mesh-repl", "lib", "session::tests::test_wrap_expression_includes_definitions"),
        ("meshc", "tooling_e2e", "test_repl_help"),
        ("meshc", "e2e", "e2e_functions"),
        ("meshc", "e2e", "e2e_closures"),
        ("meshc", "e2e", "e2e_hello_world"),
        ("meshc", "e2e_repl", "a_piped_session_evaluates_defines_and_answers_commands"),
        ("meshc", "e2e_repl", "end_of_input_ends_the_session"),
        ("meshc", "e2e_repl", "defining_main_does_not_end_expression_evaluation"),
        ("meshc", "e2e_repl", "loading_main_keeps_definitions_without_running_main"),
        ("meshc", "e2e_codegen_edges", "short_circuit_return_break_and_continue_only_when_taken"),
    ],
    "118": [
        ("mesh-repl", "lib", "jit::tests::definition_displays_its_own_type_only"),
        ("mesh-repl", "lib", "jit::tests::additional_function_clause_displays_the_group_signature"),
        ("mesh-repl", "lib", "jit::tests::test_is_definition_others"),
    ],
}
SC5 = ("meshc", "e2e_performance", "e2e_performance")
ARTIFACTS = ("meshc", "libmesh_rt.a", "libmesh_test_rt.a")
BUILD = ["build", "--locked", "--offline", "-p", "meshc", "-p", "mesh-rt", "-p", "mesh-test-rt"]
STANDALONE = ["build", "--locked", "--offline", "-p", "mesh-rt", "-p", "mesh-test-rt"]


def require(value, why):
    if not value:
        raise RuntimeError(why)


def sha(path):
    with Path(path).open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def receipt_path(name):
    require(not any(c in name for c in '":<>|*?\r\n\\\x00') and
            all(part not in ("", ".", "..") for part in name.split("/")),
            f"invalid receipt path: {name!r}")
    return receipt / name


def write(name, content):
    dest = receipt_path(name)
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(content, encoding="utf-8")


def record(name, value):
    write(name, json.dumps(value, sort_keys=True, indent=2) + "\n")


def run(label, argv, cwd, env=None, stdin=None, timeout=1800):
    argv = [str(x) for x in argv]
    d = receipt_path("commands/" + label)
    d.mkdir(parents=True, exist_ok=False)
    cfg = {
        "argv": argv, "cwd": str(cwd), "timeout_seconds": timeout,
        "environment": {k: v for k, v in (env or environment).items()
                        if k in config_keys},
    }
    record(f"commands/{label}/command.json", cfg)
    print(label, shlex.join(argv), flush=True)
    if stdin is not None:
        (d / "stdin.txt").write_text(stdin, encoding="utf-8")
    start = time.monotonic()
    minimum = shutil.disk_usage(scratch).free
    outcome = "exited"
    code = None
    try:
        require(minimum >= disk_floor, f"{label}: disk admission failed")
        with (d / "stdout.txt").open("wb") as out, (d / "stderr.txt").open("wb") as err:
            with subprocess.Popen(
                argv, cwd=cwd, env=env or environment,
                stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                stdout=out, stderr=err, start_new_session=True,
            ) as p:
                try:
                    if stdin is not None:
                        p.stdin.write(stdin.encode())
                        p.stdin.close()
                    while p.poll() is None:
                        free = shutil.disk_usage(scratch).free
                        minimum = min(minimum, free)
                        if free < disk_floor or time.monotonic() - start > timeout:
                            outcome = "disk-floor" if free < disk_floor else "timeout"
                            os.killpg(p.pid, signal.SIGTERM)
                            try:
                                p.wait(timeout=10)
                            except subprocess.TimeoutExpired:
                                os.killpg(p.pid, signal.SIGKILL)
                                p.wait()
                            break
                        time.sleep(0.2)
                    code = p.returncode
                finally:
                    if p.poll() is None:
                        os.killpg(p.pid, signal.SIGKILL)
                        p.wait()
    finally:
        record(f"commands/{label}/result.json", {
            "outcome": outcome, "exit": code, "wall_seconds": time.monotonic() - start,
            "minimum_free_bytes": minimum,
            "sha256": {f.name: sha(f) for f in (d / "stdout.txt", d / "stderr.txt", d / "stdin.txt") if f.exists()},
        })
    require(outcome == "exited" and code == 0, f"{label}: {outcome}, exit {code}; see receipts")
    return (d / "stdout.txt").read_text(), (d / "stderr.txt").read_text()


def git(label, repo, *args):
    return run(label, ["git", *args], repo)[0].strip()


def checker_free(label):
    found = {n: shutil.which(n, path=environment["PATH"]) for n in ("z3", "lean", "leanexport", "con-leche")}
    configured = [k for k in ("MESH_VERIFY_Z3", "MESH_VERIFY_LEAN", "MESH_VERIFY_BUILD_BACKEND") if k in environment]
    record(f"{label}/checker-free.json", {"commands": found, "configured": configured})
    require(not any(found.values()) and not configured, "external checker present")


def source_environment(repo, target):
    env = environment.copy()
    env["CARGO_TARGET_DIR"] = str(target)
    env["CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"] = str(repo / "scripts/ci-x86_64-linux-gnu-clang")
    return env


def identity(label, role, repo, artifacts):
    head, tree = SOURCES[role]
    got_head = git(label + "/head", repo, "rev-parse", "HEAD")
    got_tree = git(label + "/tree", repo, "rev-parse", "HEAD^{tree}")
    status = git(label + "/status", repo, "status", "--porcelain", "--untracked-files=no")
    require((got_head, got_tree, status) == (head, tree, ""), f"{label}: source identity drift")
    commit = git(label + "/commit", repo, "cat-file", "-p", "HEAD")
    if role != "base":
        parents = re.findall(r"^parent ([0-9a-f]{40})$", commit.split("\n\n", 1)[0], re.M)
        require(len(parents) == 2 and parents[1] == BASE, "candidate second parent is not exact base")
    auth = {
        "head": head, "tree": tree, "lock": sha(repo / "Cargo.lock"),
        "artifacts": {n: sha(artifacts / n) for n in ARTIFACTS} if artifacts else {},
    }
    record(label + "/identity.json", auth)
    return auth


def cargo(label, args, repo, env, timeout=1800):
    return run(label, [cargo_bin, *args], repo, env, timeout=timeout)


def version(label, repo, binaries, env):
    run(label, ["sh", "scripts/verify-meshc-source-version.sh", binaries / "meshc"], repo, env)


def test(label, selection, repo, env):
    package, target, test_name = selection
    selector = ["--lib"] if target == "lib" else ["--test", target]
    out, _ = cargo(label, ["test", "--locked", "--offline", "-p", package, *selector,
                            test_name, "--", "--exact", "--test-threads=1"], repo, env)
    summaries = re.findall(r"^test result: .*", out, re.M)
    require(len(summaries) == 1 and re.search(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", summaries[0]),
            f"{label}: expected one executed passing test")
    write(label + "/test-pass.txt", summaries[0] + "\n")


def run_boot(label, repo, env):
    checker_free(label)
    for case in BOOT:
        test(label + "/" + case[2], case, repo, env)


def session(label, binaries, input_text, expected, files=None, forbidden=(), diagnostic_count=0):
    home = scratch / "sessions" / label
    home.mkdir(parents=True)
    for filename, contents in (files or {}).items():
        (home / filename).write_text(contents)
        write(label + "/files/" + filename, contents)
    record(label + "/oracle.json", {"expected": expected + ["Goodbye!"], "forbidden": forbidden, "exact": True,
                                           "expected_duplicate_diagnostics": diagnostic_count})
    env = environment.copy()
    env.update(HOME=str(home), MESH_RT_LIB_PATH=str(binaries / "libmesh_rt.a"),
               MESH_TEST_RT_LIB_PATH=str(binaries / "libmesh_test_rt.a"))
    out, err = run(label + "/repl", [binaries / "meshc", "repl"], home, env, stdin=input_text, timeout=120)
    if diagnostic_count:
        headlines = re.findall(r"\[[A-Z]\d{4}\] Error: .*", err)
        require(headlines == ["[E0068] Error: parameter `a` is defined twice"] * diagnostic_count and
                len(re.findall(r"^Error: ", err, re.M)) == diagnostic_count,
                f"{label}: expected ordinary duplicate parameter diagnostics")
    else:
        require(not err, f"{label}: unexpected stderr")
    require(out.endswith("Goodbye!\n"), f"{label}: no clean quit")
    lines = out.removesuffix("\n").split("\n")
    require(lines.pop(0) == "Mesh REPL v0.1.0 (type :help for commands)", "unexpected REPL banner")
    actual = [re.sub(r"^(?:(?:mesh> |  \.\.\. ))+", "", line) for line in lines]
    write(label + "/semantic.txt", "\n".join(actual) + "\n")
    require(actual == expected + ["Goodbye!"], f"{label}: transcript differs")
    require(not any(token in out for token in forbidden), f"{label}: unexpected execution marker")
    write(label + "/session-pass.txt", "PASS\n")
    return out


def app(label, binaries, opt, source, expected):
    project = scratch / "projects" / label
    project.mkdir(parents=True)
    (project / "main.mpl").write_text(source)
    write(label + "/source.mpl.txt", source)
    write(label + "/expected.txt", expected)
    env = environment.copy()
    env.update(MESH_RT_LIB_PATH=str(binaries / "libmesh_rt.a"),
               MESH_TEST_RT_LIB_PATH=str(binaries / "libmesh_test_rt.a"))
    output = project / "program"
    run(label + "/build", [binaries / "meshc", "build", project, "--opt-level", opt, "--output", output],
        project, env, timeout=180)
    record(label + "/executable.json", {"sha256": sha(output)})
    out, err = run(label + "/execute", [output], project, env, timeout=30)
    require(out == expected and not err, f"{label}: standalone output differs")
    write(label + "/app-pass.txt", "PASS\n")
    return out


def qualify(pr):
    base = workspace / "source/base"
    candidate = workspace / "source/candidate"
    carrier = workspace / "carrier"
    require(git("carrier-head", carrier, "rev-parse", "HEAD") == os.environ["GITHUB_SHA"], "carrier SHA mismatch")
    for key, cmd in (
        ("rustc", ["rustc", "-vV"]), ("cargo", [cargo_bin, "-V"]), ("rustfmt", ["rustfmt", "-V"]),
        ("llvm", [environment["LLVM_SYS_211_PREFIX"] + "/bin/llvm-config", "--version"]),
        ("machine", ["uname", "-a"]), ("disk", ["df", "-h", str(scratch)]),
    ):
        out, _ = run("setup/" + key, cmd, carrier)
        if key == "rustc":
            require(re.findall(r"^release: (.*)$", out, re.M) == ["1.99.0"], "unexpected Rust release")
    checker_free("setup")
    base_source = identity("base/source", "base", base, None)
    head_source = identity("candidate/source", pr, candidate, None)
    require(head_source["lock"] == base_source["lock"], "unexpected lockfile difference")

    # Fetch locked dependencies before the offline execution phase. Parent and
    # candidate use independent target roots; retain only the actual comparator
    # artifacts before discarding the parent build root to avoid two heavy trees.
    for role, repo in (("base", base), ("candidate", candidate)):
        cargo("setup/fetch-" + role, ["fetch", "--locked"], repo, source_environment(repo, scratch / ("target-" + role)))
    environment["CARGO_NET_OFFLINE"] = "true"
    base_target = scratch / "target-base"
    parent = scratch / "parent-artifacts"
    be = source_environment(base, base_target)
    cargo("base/combined-build", BUILD, base, be)
    version("base/source-version", base, base_target / "debug", be)
    parent.mkdir()
    for name in ARTIFACTS:
        shutil.copy2(base_target / "debug" / name, parent / name)
    base_start = identity("base/combined", "base", base, parent)
    require(base_start["artifacts"] == identity("base/built", "base", base, base_target / "debug")["artifacts"],
            "copied comparator identity differs")
    shutil.rmtree(base_target)
    version("base/retained-source-version", base, parent, be)

    target = scratch / "target-candidate"
    binary = target / "debug"
    ce = source_environment(candidate, target)
    cargo("candidate/format", ["fmt", "--all", "--", "--check"], candidate, ce)
    combined_ref = standalone_ref = None
    # #116 only needs the affected direct/load/call ordinary gates and one
    # Boot3; #118 must run the entire historical ten-lane recipe afresh.
    lanes = [fx.MAIN_LANES[i] for i in (1, 2, 3, 5)] if pr == "116" else fx.DISPLAY_LANES
    expected_boot = 3 if pr == "116" else 30
    require(len(lanes) == (4 if pr == "116" else 10), "unexpected fixture count")
    boot_count = 0
    for i, lane in enumerate(lanes, 1):
        label = f"L{i:02d}"
        cargo(label + "/combined-build", BUILD, candidate, ce)
        version(label + "/source-version", candidate, binary, ce)
        before = identity(label + "/combined", pr, candidate, binary)
        if combined_ref is None:
            combined_ref = before
        require(before == combined_ref, f"{label}: combined profile drift")
        if pr == "116":
            desc, src, expected, files, forbidden = lane
            session(label + "/ordinary", binary, src + ":quit\n", expected, files, forbidden)
        else:
            desc, src, expected, files = lane
            session(label + "/ordinary", binary, src, expected, files)
        boot = len(BOOT) if pr == "118" or i == len(lanes) else 0
        if boot:
            run_boot(label + "/boot", candidate, ce)
            boot_count += boot
        cargo(label + "/standalone-build", STANDALONE, candidate, ce)
        after = identity(label + "/standalone", pr, candidate, binary)
        require(after["artifacts"]["meshc"] == before["artifacts"]["meshc"], f"{label}: CLI drift")
        if standalone_ref is None:
            standalone_ref = after
        require(after == standalone_ref, f"{label}: standalone profile drift")
        version(label + "/source-version-after", candidate, binary, ce)
        if pr == "118":
            cargo(label + "/format", ["fmt", "--all", "--", "--check"], candidate, ce)
        record(label + "/lane-pass.json", {"description": desc, "boot": boot, "pass": True})
    require(boot_count == expected_boot, "incomplete Boot count")
    # Ordinary #92 definitions and continuation; no invalid program is executed.
    # The duplicate syntax is from the current base's safe type-diagnostic owner.
    duplicate = fx.inp(
        "fn same(a, a) -> Int = a",
        "let invalid = fn (a, a) -> a end",
        "fn same(a :: Int, b :: Int) -> Int do a + b end",
        "same(1, 2)",
    )
    session("scoped/duplicate-diagnostics", binary, duplicate,
            ["Defined: same :: (Int, Int) -> Int", "3 :: Int"], forbidden=("Defined: invalid",),
            diagnostic_count=2)
    healthy_lines = [
        ":load clauses.mpl", "classify(true)", "classify(false)",
        "let twice = fn (n :: Int) -> n * 2 end", "twice(4)",
        "false and true", "true or false",
    ]
    healthy_expected = ["Loaded 'clauses.mpl'", "1 :: Int", "0 :: Int", "Defined: twice",
                        "8 :: Int", "false :: Bool", "true :: Bool"]
    if pr == "116":
        healthy_lines.insert(0, "fn main() -> Int do 37 end")
        healthy_expected.insert(0, "Defined: main :: () -> Int")
    session("scoped/healthy-group-closure-boolean", binary, fx.inp(*healthy_lines),
            healthy_expected, fx.group)

    selections = OWNERS[pr] + COMMON
    record("scoped/selection.json", selections)
    for case in selections:
        test("scoped/" + case[0] + "-" + case[1] + "-" + case[2].replace("::", "-"), case, candidate, ce)
    test("SC5", SC5, candidate, ce)
    cargo("final/combined-build", BUILD, candidate, ce)
    require(identity("final/restored-combined", pr, candidate, binary) == combined_ref,
            "final combined archive profile drift")
    version("final/source-version", candidate, binary, ce)
    # Same reviewed healthy fixtures, same machine and profile, interleaved
    # parent/candidate; no timing threshold or inferred speedup.
    for opt in ("0", "2"):
        for role, art in (("base", parent), ("candidate", binary)):
            app(f"matched/entry-O{opt}/{role}", art, opt, fx.APP_MAIN, "total=42\n")
            app(f"matched/boolean-O{opt}/{role}", art, opt, fx.SHORT_CIRCUIT, fx.SHORT_CIRCUIT_EXPECTED)
    for i in range(1, 4):
        if pr == "116":
            args = (fx.MAIN_NEIGHBOR, fx.MAIN_NEIGHBOR_EXPECTED, {})
        else:
            args = (fx.neighbor, fx.neighbor_exp, fx.defs)
        left = session(f"matched/{i}-base", parent, *args)
        right = session(f"matched/{i}-candidate", binary, *args)
        require(left == right, "healthy matched REPL transcript differs")
        for role, art in (("base", parent), ("candidate", binary)):
            app(f"matched/O0-{i}/{role}", art, "0", fx.APP_MAIN, "total=42\n")
    require(identity("final/parent", "base", base, parent) == base_start, "retained parent drift")
    require(identity("final/candidate", pr, candidate, binary) == combined_ref, "candidate drift")
    version("final/parent-version", base, parent, be)
    cargo("final/format", ["fmt", "--all", "--", "--check"], candidate, ce)
    record("PASS.json", {"pr": pr, "head": SOURCES[pr][0], "base": BASE, "lanes": len(lanes),
                         "boot": expected_boot, "scoped": len(selections), "SC5": 1,
                         "matched_repl_pairs": 3, "matched_O0_pairs": 3})


if __name__ == "__main__":
    require(len(sys.argv) == 2 and sys.argv[1] in ("116", "118"), "fixed PR id required")
    require(os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REF") == "refs/heads/audit/ci-repl-qualification-bff5",
            "only the branch-specific hosted push may execute this carrier")
    require(os.environ.get("GITHUB_JOB") == "pr" + sys.argv[1], "job/recipe mismatch")
    workspace = Path(os.environ["GITHUB_WORKSPACE"]).resolve()
    receipt = Path(os.environ["RUNNER_TEMP"]) / "repl-receipt"
    scratch = Path(os.environ["RUNNER_TEMP"]) / "repl-qualification-owned"
    scratch.mkdir()
    # Runner-specific protective floor, not the historical local 85/65 GiB rule.
    disk_floor = 2 * 1024**3
    environment = os.environ.copy()
    config_keys = set("""
        PATH HOME CARGO_HOME RUSTUP_HOME RUSTC TMPDIR XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME
        LLVM_SYS_211_PREFIX CARGO_TARGET_DIR CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER CARGO_NET_OFFLINE
        CARGO_INCREMENTAL CARGO_BUILD_JOBS CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG RUST_TEST_THREADS
        MESH_RT_LIB_PATH MESH_TEST_RT_LIB_PATH
    """.split())
    try:
        require(not any(k.startswith("MESH_") for k in environment), "unexpected Mesh environment override")
        require(not any(k in environment for k in ("RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                                                   "CARGO_ENCODED_RUSTFLAGS")), "unexpected toolchain override")
        for key, value in {"CARGO_INCREMENTAL": "0", "CARGO_BUILD_JOBS": "2", "RUST_TEST_THREADS": "1",
                           "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
                           "CARGO_PROFILE_TEST_DEBUG": "line-tables-only"}.items():
            require(environment.get(key) == value, "unexpected profile " + key)
        cargo_bin = shutil.which("cargo")
        require(cargo_bin, "cargo missing")
        wrapper = scratch / "bin" / "cargo"
        wrapper.parent.mkdir()
        wrapper.write_text("#!/bin/sh\ncase \"$1\" in\n"
                           "build) shift; exec " + shlex.quote(cargo_bin) + " build --locked --offline \"$@\";;\n"
                           "*) exec " + shlex.quote(cargo_bin) + " \"$@\";;\nesac\n")
        wrapper.chmod(0o755)
        write("setup/cargo-wrapper.sh.txt", wrapper.read_text())
        environment["PATH"] = str(wrapper.parent) + os.pathsep + environment["PATH"]
        for key, subdir in (("TMPDIR", "tmp"), ("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config"),
                            ("XDG_DATA_HOME", "data")):
            directory = scratch / subdir
            directory.mkdir()
            environment[key] = str(directory)
        record("setup/recipe.json", {"source": SOURCES[sys.argv[1]], "base": SOURCES["base"],
                                      "carrier": os.environ["GITHUB_SHA"], "run_id": os.environ["GITHUB_RUN_ID"],
                                      "attempt": os.environ["GITHUB_RUN_ATTEMPT"], "disk_floor": disk_floor,
                                      "recipe_sha256": sha(__file__), "fixtures_sha256": sha(fx.__file__)})
        require(shutil.disk_usage(scratch).free >= 8 * 1024**3, "hosted build admission: less than 8 GiB free")
        qualify(sys.argv[1])
    except BaseException as exc:
        write("HOLD.txt", f"{type(exc).__name__}: {exc}\n")
        raise
    finally:
        shutil.rmtree(scratch)
