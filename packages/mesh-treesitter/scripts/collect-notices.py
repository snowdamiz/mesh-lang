#!/usr/bin/env python3
"""Collect verbatim license/notice files from Cargo's resolved crate sources.

Run on a hosted qualification checkout after locked cargo metadata. This
script itself performs no dependency resolution or network access.
"""

import json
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


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: collect-notices.py CARGO_METADATA_JSON NEW_OUTPUT_DIR")
    metadata = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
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
        if not copied or not (declared or package.get("license_file")):
            missing.append(key)
        rows.append({
            "name": name, "version": version, "source": package["source"],
            "declared_license": declared, "notice_files": copied,
        })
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
