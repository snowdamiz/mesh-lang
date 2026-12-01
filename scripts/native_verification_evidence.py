#!/usr/bin/env python3
"""Compare the exact positive evidence produced and replayed by release smokes.

The comparator is intentionally not a verifier. Each target's successful smoke
has already replayed its own original bytes with both native checkers.
"""

import argparse
import hashlib
import json
from pathlib import Path

ARTIFACT_PREFIX = "native-proof-evidence-"
TARGETS = (
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-musl",
)
FIXTURE_FORMATS = {
    "scalar.mesh-proof.json": "mesh-native-replay",
    "first-order.mesh-proof.json": "mesh-native-proof-replay",
    "list.mesh-proof.json": "mesh-native-list-replay",
    "named.mesh-proof.json": "mesh-native-dependent-replay",
    "tree.mesh-proof.json": "mesh-native-dependent-replay",
    "vector.mesh-proof.json": "mesh-native-dependent-replay",
    "sort.mesh-proof.json": "mesh-native-dependent-replay",
}


def require_exact_names(actual, expected, label):
    actual, expected = set(actual), set(expected)
    if actual != expected:
        raise RuntimeError(f"{label}: missing={sorted(expected - actual)}, "
                           f"unexpected={sorted(actual - expected)}")


def compare(root):
    """Require every target and fixture, and compare unmodified artifact bytes."""
    require_exact_names((p.name for p in root.iterdir()),
                        (ARTIFACT_PREFIX + t for t in TARGETS), "target evidence")
    reference = {}
    for target in TARGETS:
        directory = root / (ARTIFACT_PREFIX + target)
        if not directory.is_dir() or directory.is_symlink():
            raise RuntimeError(f"{target}: expected evidence directory")
        require_exact_names((p.name for p in directory.iterdir()), FIXTURE_FORMATS,
                            f"{target} fixtures")
        for name, expected_format in FIXTURE_FORMATS.items():
            path = directory / name
            if not path.is_file() or path.is_symlink():
                raise RuntimeError(f"{target}/{name}: expected regular file")
            raw = path.read_bytes()
            data = json.loads(raw)
            if not isinstance(data, dict) or data.get("format") != expected_format:
                raise RuntimeError(f"{target}/{name}: wrong artifact format")
            digest = hashlib.sha256(raw).hexdigest()
            if target == TARGETS[0]:
                reference[name] = (raw, digest)
            elif reference[name] != (raw, digest):
                raise RuntimeError(
                    f"{target}/{name}: byte mismatch (sha256={digest}; "
                    f"{TARGETS[0]} sha256={reference[name][1]})")
            print(f"{target}/{name}: sha256={digest}")
    print("Exact fixture evidence matches across all six locally replayed targets.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="unmerged downloaded target artifact directories")
    compare(parser.parse_args().root)
