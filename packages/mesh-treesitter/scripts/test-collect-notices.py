#!/usr/bin/env python3
"""Exercise notice collection against both real locked Cargo metadata graphs."""

import copy
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def run(collector, metadata, out, failure=None):
    result = subprocess.run(
        [sys.executable, str(collector), str(metadata), str(out)],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=False,
    )
    if failure is None:
        require(result.returncode == 0, result.stdout)
    else:
        require(result.returncode != 0 and failure in result.stdout,
                f"Expected {failure!r}; got {result.stdout}")
        require(not (out / "inventory.json").exists(),
                "Incomplete notice evidence must not produce an inventory.")


def check_positive(collector, production, fuzz, work):
    package_out, fuzz_out = work / "package", work / "fuzz"
    run(collector, production, package_out)
    run(collector, fuzz, fuzz_out)
    package_rows = json.loads((package_out / "inventory.json").read_text())
    fuzz_rows = json.loads((fuzz_out / "inventory.json").read_text())
    require(not any(r["name"] == "libfuzzer-sys" for r in package_rows),
            "libfuzzer-sys must not be in the production lock graph")
    row, = [r for r in fuzz_rows if r["name"] == "libfuzzer-sys"]
    require(row["declared_license"] == "(MIT OR Apache-2.0) AND NCSA", "Cargo declaration changed")
    source = row["bundled_source_provenance"]
    require(source["observed_source_spdx_header"] == "Apache-2.0 WITH LLVM-exception",
            "Bundled source declaration not preserved")
    directory = fuzz_out / "libfuzzer-sys-0.4.13"
    manifest = json.loads((directory / source["provenance_file"]).read_text())
    bundled = manifest["bundled_files"]
    require(len(bundled) == source["bundled_files_verified"] == 56, "Incomplete bundled inventory")
    require(sum("license_header" in record for record in bundled.values()) == 55,
            "Incomplete source header evidence")
    expected = {
        "LICENSE-APACHE", "LICENSE-MIT", "README.md", "Cargo.toml.orig", "libfuzzer/README.txt",
        "upstream/llvm-project/LICENSE.TXT", "upstream/llvm-project/compiler-rt/LICENSE.TXT",
        "upstream/llvm-project/compiler-rt/CREDITS.TXT", "upstream/rust-fuzz/update-libfuzzer.sh.txt",
    }
    require(expected <= set(row["notice_files"]), "Incomplete collected license and provenance material")
    for name in expected:
        if name.startswith("upstream/"):
            record = manifest["upstream_material"][name.removeprefix("upstream/")]
        elif name == "libfuzzer/README.txt":
            record = bundled[name]
        else:
            record = manifest["packaged_declarations"][name]
        require(hashlib.sha256((directory / name).read_bytes()).hexdigest() == record["sha256"],
                f"Collected bytes not verbatim: {name}")
    # The two complete runs must emit identical files, independent of output path.
    again = work / "again"
    run(collector, fuzz, again)
    first = {p.relative_to(fuzz_out): p.read_bytes() for p in fuzz_out.rglob("*") if p.is_file()}
    second = {p.relative_to(again): p.read_bytes() for p in again.rglob("*") if p.is_file()}
    require(first == second, "Fuzz notice collection is not deterministic")
    print(f"PASS: {len(package_rows)} production and {len(fuzz_rows)} fuzz dependency rows; "
          "all libfuzzer-sys notices and 55 source headers verified; deterministic output.")


def check_negative(collector, fuzz, work):
    real = json.loads(fuzz.read_text())
    crate = next(p for p in real["packages"] if p["name"] == "libfuzzer-sys")
    crate_root = Path(crate["manifest_path"]).parent
    package_root = collector.parent.parent

    def case(name, failure, *, mutate_crate=None, mutate_supplement=None, mutate_metadata=None,
             mutate_lock=None):
        directory = work / name
        directory.mkdir()
        metadata = copy.deepcopy(real)
        selected = next(p for p in metadata["packages"] if p["id"] == crate["id"])
        candidate = collector
        if mutate_crate:
            test_crate = directory / "crate"
            shutil.copytree(crate_root, test_crate)
            selected["manifest_path"] = str(test_crate / "Cargo.toml")
            mutate_crate(test_crate)
        if mutate_supplement:
            candidate = directory / "scripts" / collector.name
            candidate.parent.mkdir()
            shutil.copyfile(collector, candidate)
            shutil.copytree(package_root / "notices", directory / "notices")
            mutate_supplement(directory / "notices" / "libfuzzer-sys-0.4.13")
        if mutate_metadata:
            mutate_metadata(metadata, selected)
        if mutate_lock:
            lock = directory / "Cargo.lock"
            shutil.copyfile(Path(real["workspace_root"]) / "Cargo.lock", lock)
            metadata["workspace_root"] = str(directory)
            mutate_lock(lock)
        meta = directory / "metadata.json"
        meta.write_text(json.dumps(metadata))
        run(candidate, meta, directory / "out", failure)
        print(f"PASS: rejected {name}")

    def append(path):
        with path.open("ab") as f:
            f.write(b"\nchanged\n")

    case("missing-compiler-rt-license", "provenance file unavailable: llvm-project/compiler-rt/LICENSE.TXT",
         mutate_supplement=lambda p: (p / "llvm-project/compiler-rt/LICENSE.TXT").unlink())
    case("missing-credits", "provenance file unavailable: llvm-project/compiler-rt/CREDITS.TXT",
         mutate_supplement=lambda p: (p / "llvm-project/compiler-rt/CREDITS.TXT").unlink())
    case("changed-llvm-license", "provenance bytes mismatch: llvm-project/LICENSE.TXT",
         mutate_supplement=lambda p: append(p / "llvm-project/LICENSE.TXT"))
    case("changed-provenance", "supplemental provenance manifest mismatch",
         mutate_supplement=lambda p: append(p / "provenance.json"))
    case("missing-vendoring-script", "provenance file unavailable: rust-fuzz/update-libfuzzer.sh.txt",
         mutate_supplement=lambda p: (p / "rust-fuzz/update-libfuzzer.sh.txt").unlink())
    case("changed-readme", "provenance bytes mismatch: README.md",
         mutate_crate=lambda p: append(p / "README.md"))
    case("missing-wrapper-notice", "provenance file unavailable: LICENSE-MIT",
         mutate_crate=lambda p: (p / "LICENSE-MIT").unlink())
    case("changed-source-header", "provenance bytes mismatch: libfuzzer/FuzzerBuiltins.h",
         mutate_crate=lambda p: (p / "libfuzzer/FuzzerBuiltins.h").write_bytes(
             (p / "libfuzzer/FuzzerBuiltins.h").read_bytes().replace(
                 b"Apache-2.0 WITH LLVM-exception", b"MIT")))
    case("missing-source", "bundled source inventory mismatch",
         mutate_crate=lambda p: (p / "libfuzzer/FuzzerFlags.def").unlink())
    case("extra-source", "bundled source inventory mismatch",
         mutate_crate=lambda p: (p / "libfuzzer/extra.h").write_text("extra"))
    case("changed-metadata-license", "locked release provenance mismatch",
         mutate_metadata=lambda _m, p: p.update(license="MIT"))
    case("changed-vcs-commit", "locked release provenance mismatch",
         mutate_crate=lambda p: (p / ".cargo_vcs_info.json").write_text(
             '{"git":{"sha1":"bad"},"path_in_vcs":""}'))
    case("changed-lock-checksum", "locked release provenance mismatch",
         mutate_lock=lambda p: p.write_text(p.read_text().replace(
             "a9fd2f41a1cba099f79a0b6b6c35656cf7c03351a7bae8ff0f28f25270f929d2", "0" * 64)))
    case("omitted-locked-crate", "does not cover the complete locked dependency graph",
         mutate_metadata=lambda m, p: m["resolve"]["nodes"].remove(
             next(n for n in m["resolve"]["nodes"] if n["id"] == p["id"])))


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: test-collect-notices.py PACKAGE_METADATA_JSON FUZZ_METADATA_JSON")
    production, fuzz = map(lambda p: Path(p).resolve(strict=True), sys.argv[1:])
    collector = Path(__file__).with_name("collect-notices.py").resolve()
    with tempfile.TemporaryDirectory(prefix="treesitter-notice-test-") as temp:
        work = Path(temp)
        check_positive(collector, production, fuzz, work)
        check_negative(collector, fuzz, work)


if __name__ == "__main__":
    main()
