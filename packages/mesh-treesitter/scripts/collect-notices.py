#!/usr/bin/env python3
"""Collect verbatim license/notice files from Cargo's resolved crate sources.

Run on a hosted qualification checkout after locked cargo metadata. This
script itself performs no dependency resolution or network access.
"""

import hashlib
import json
import tomllib
from pathlib import Path
import shutil
import sys


def is_notice(name):
    name = name.upper()
    # Include nested notices of bundled C code, not just the Cargo package.
    return any(
        name == stem or name.startswith(stem + "-") or name.startswith(stem + ".")
        or name.startswith(stem + "_")
        for stem in ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
    )



def typescript_source_notice(package, directory, lock, target):
    """Recover only the known omitted MIT notice from the exact released source."""
    if (package["name"], package["version"]) != ("tree-sitter-typescript", "0.23.2"):
        return None
    supplement = Path(__file__).resolve().parents[1] / "notices" / "tree-sitter-typescript-0.23.2"
    provenance = json.loads((supplement / "provenance.json").read_text(encoding="utf-8"))
    commit = "f975a621f4e7f532fe322e13c4f79495e0a7b2e7"
    checksum = "6c5f76ed8d947a75cc446d5fccd8b602ebf0cde64ccf2ffa434d873d7a575eff"
    repository = "https://github.com/tree-sitter/tree-sitter-typescript"
    release = [item for item in lock["package"] if
               item["name"] == package["name"] and item["version"] == package["version"]]
    vcs = json.loads((directory / ".cargo_vcs_info.json").read_text(encoding="utf-8"))
    if (package.get("license") != "MIT" or package.get("repository") != repository
            or len(release) != 1 or release[0].get("source") != package["source"]
            or release[0].get("checksum") != checksum
            or vcs.get("git", {}).get("sha1") != commit or vcs.get("path_in_vcs") != ""
            or provenance.get("name") != package["name"]
            or provenance.get("version") != package["version"]
            or provenance.get("license") != "MIT"
            or provenance.get("repository") != repository
            or provenance.get("source_commit") != commit
            or provenance.get("path") != "LICENSE"
            or provenance.get("source_url") != repository + "/blob/" + commit + "/LICENSE"
            or provenance.get("crate_sha256") != checksum):
        raise SystemExit("Tree-sitter TypeScript supplemental notice provenance mismatch")
    data = (supplement / "LICENSE").read_bytes()
    blob = hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()
    digest = hashlib.sha256(data).hexdigest()
    if (blob != "aa9f858db5722d9576104726471b11cc0e31f131"
            or digest != "49bf33cf78ef5897e4e161ce1517df7de1ae5042a65b6bcfd44401e0fc606559"
            or provenance.get("git_blob_sha1") != blob or provenance.get("license_sha256") != digest):
        raise SystemExit("Tree-sitter TypeScript supplemental notice bytes mismatch")
    target.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(supplement / "LICENSE", target / "upstream-LICENSE")
    shutil.copyfile(supplement / "provenance.json", target / "upstream-provenance.json")
    return provenance



def refi_packaged_notice(package, directory, lock, target):
    """Recognize the exact license-bearing AUTHORS file of r-efi 6.0.0."""
    if (package["name"], package["version"]) != ("r-efi", "6.0.0"):
        return None
    repository = "https://github.com/r-efi/r-efi"
    commit = "7e1b0322d31d625f81a5656096330934f9cd835d"
    checksum = "f8dcc9c7d52a811697d2151c701e0d08956f92b0e24136cf4cf27b57a6a0d9bf"
    license_expression = "MIT OR Apache-2.0 OR LGPL-2.1-or-later"
    release = [p for p in lock["package"] if
               (p["name"], p["version"]) == (package["name"], package["version"])]
    vcs = json.loads((directory / ".cargo_vcs_info.json").read_text(encoding="utf-8"))
    if (package.get("repository") != repository or package.get("license") != license_expression
            or len(release) != 1 or release[0].get("source") != package["source"]
            or release[0].get("checksum") != checksum
            or vcs.get("git", {}).get("sha1") != commit or vcs.get("path_in_vcs") != ""):
        raise SystemExit("r-efi packaged notice provenance mismatch")
    expected = {
        "AUTHORS": ("79c8b7c4a1dabcfbc718b7fe6d43b1892f9850cd",
                    "d027e91dbc9cdbb2f1190068e498bd6b61cff022b6a032b191021ba658d96111"),
        "README.md": ("b5b8f8757693ddeeda3e45e2a8a6488cb9bb6a82",
                      "420f65fec3ba2e89d49da51b222d2881d26959037a7b7d3794143db4bd4627b1"),
    }
    provenance = {
        "source_commit": commit, "crate_sha256": checksum, "license": license_expression,
        "repository": repository, "files": {},
    }
    target.mkdir(parents=True, exist_ok=True)
    for name, (git_blob, digest) in expected.items():
        source = (directory / name).resolve(strict=True)
        source.relative_to(directory)
        data = source.read_bytes()
        blob = hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()
        if blob != git_blob or hashlib.sha256(data).hexdigest() != digest:
            raise SystemExit("r-efi packaged notice bytes mismatch")
        (target / name).write_bytes(data)
        provenance["files"][name] = {
            "git_blob_sha1": blob, "sha256": digest,
            "source_url": repository + "/blob/" + commit + "/" + name,
        }
    (target / "packaged-notice-provenance.json").write_text(
        json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
    return provenance


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: collect-notices.py CARGO_METADATA_JSON NEW_OUTPUT_DIR")
    metadata = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    lock = tomllib.loads((Path(metadata["workspace_root"]) / "Cargo.lock").read_text(encoding="utf-8"))
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=False)
    resolved = {node["id"] for node in metadata["resolve"]["nodes"]}
    packages = [
        p for p in metadata["packages"]
        if p["id"] in resolved and p["source"] is not None
    ]
    packages.sort(key=lambda p: (p["name"], p["version"]))
    rows = []
    missing = []
    for package in packages:
        name, version = package["name"], package["version"]
        directory = Path(package["manifest_path"]).resolve(strict=True).parent
        key = f"{name}-{version}"
        # Only resolve files within the actual packaged crate.
        candidates = {
            p.relative_to(directory) for p in directory.rglob("*")
            if p.is_file() and is_notice(p.name)
        }
        if package.get("license_file"):
            candidates.add((directory / package["license_file"]).resolve().relative_to(directory))
        copied = []
        for relative in sorted(candidates):
            source = (directory / relative).resolve(strict=True)
            source.relative_to(directory)
            target = out / key / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
            copied.append(relative.as_posix())
        declared = package.get("license")
        supplemental = None
        if not copied:
            supplemental = typescript_source_notice(package, directory, lock, out / key)
            if supplemental is not None:
                copied.append("upstream-LICENSE")
        packaged_notice = None
        if not copied:
            packaged_notice = refi_packaged_notice(package, directory, lock, out / key)
            if packaged_notice is not None:
                copied.extend(["AUTHORS", "README.md"])
        if not copied or not (declared or package.get("license_file")):
            missing.append(key)
        row = {
            "name": name, "version": version, "source": package["source"],
            "declared_license": declared, "notice_files": copied,
        }
        if supplemental is not None:
            row["supplemental_notice"] = supplemental
        if packaged_notice is not None:
            row["packaged_notice_provenance"] = packaged_notice
        rows.append(row)
    (out / "inventory.json").write_text(
        json.dumps(rows, indent=2, ensure_ascii=False) + "\n", encoding="utf-8",
    )
    if missing:
        raise SystemExit(
            "Incomplete packaged license material; obtain authoritative notices "
            "and review before release: " + ", ".join(missing)
        )
    print(f"Collected notice files for {len(rows)} resolved crates; manual review still required.")


if __name__ == "__main__":
    main()
