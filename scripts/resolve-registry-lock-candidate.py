#!/usr/bin/env python3
"""Parent-side hosted resolver for the standalone Mesh registry workspace.

Only run on a full upstream checkout with the staged Cargo.toml already applied.
No advisory bypasses, lockfile forgery or changes outside registry/Cargo.lock.
"""
import argparse
from pathlib import Path
import subprocess
import tomllib

# Ordered, exact published, non-yanked candidates from the public sparse index.
# First upgrade the direct dependency families, then owners of pin-utils, then
# advisory-bearing transitives. A package may legitimately leave the lockfile.
TARGETS = [
    ("sqlx", "0.9.1", None),
    ("tower-sessions", "0.15.0", None),
    ("tower-sessions-sqlx-store", "0.16.0", None),
    ("aws-sdk-s3", "1.163.0", None),
    ("aws-credential-types", "1.3.1", None),
    ("tokio", "1.54.1", None),
    ("chrono", "0.4.45", None),
    ("aws-runtime", "1.10.4", None),
    ("aws-smithy-runtime", "1.16.4", None),
    ("aws-smithy-http", "0.64.3", "0.64."),
    ("aws-smithy-types", "1.9.5", None),
    ("aws-smithy-http-client", "1.5.3", None),
    ("aws-sigv4", "1.6.6", None),
    ("hyper", "1.13.0", "1."),
    ("cookie", "0.18.3", None),
    ("libsqlite3-sys", "0.40.0", None),
    ("rsa", "0.10.0", None),
    ("crypto-bigint", "0.7.11", None),
    ("ctutils", "0.4.8", None),
    ("h2", "0.4.21", "0.4."),
    ("quinn-proto", "0.11.19", "0.11."),
    ("quinn-udp", "0.5.16", "0.5."),
    ("rustls", "0.23.46", "0.23."),
    ("rustls-webpki", "0.103.17", "0.103."),
    ("url", "2.5.9", None),
    ("webpki-roots", "1.0.12", "1."),
    ("anyhow", "1.0.105", None),
    ("event-listener", "5.4.2", "5."),
    ("rustix", "1.1.6", "1."),
    ("spin", "0.9.9", "0.9."),
]
REQUIRED = {
    "mesh-registry": "0.1.0",
    "sqlx": "0.9.1",
    "tower-sessions": "0.15.0",
    "tower-sessions-sqlx-store": "0.16.0",
    "tower-sessions-core": "0.15.0",
    "aws-sdk-s3": "1.163.0",
    "aws-credential-types": "1.3.1",
    "tokio": "1.54.1",
    "chrono": "0.4.45",
}
# For reported advisories use the selected stable fixed version (or absence).
# A future release requires refreshing these reviewed resolution targets, not
# silently accepting another version. 0.26.11 is the old webpki-roots shim,
# which was not the version flagged; require its removal with SQLx 0.8.
REMEDIATED = {
    "cookie": {"0.18.3"},
    "crypto-bigint": {"0.7.11"},
    "ctutils": {"0.4.8"},
    "h2": {"0.4.21"},
    "libsqlite3-sys": {"0.40.0"},
    "quinn-proto": {"0.11.19"},
    "quinn-udp": {"0.5.16"},
    "rsa": {"0.10.0"},
    "rustls": {"0.23.46"},
    "rustls-webpki": {"0.103.17"},
    "url": {"2.5.9"},
    "webpki-roots": {"1.0.12"},
    "anyhow": {"1.0.105"},
    "event-listener": {"5.4.2"},
    "rustix": {"1.1.6"},
    "tokio": {"1.54.1"},
    "pin-utils": set(),
}

def read_lock(lock):
    with lock.open("rb") as f:
        return tomllib.load(f)["package"]

def versions(lock, name, prefix=None):
    return sorted({p["version"] for p in read_lock(lock)
                   if p["name"] == name and (prefix is None or p["version"].startswith(prefix))})

def verify(lock):
    issues = []
    for name, expected in REQUIRED.items():
        if versions(lock, name) != [expected]:
            issues.append(f"{name}: {versions(lock, name)} != [{expected}]")
    for name, allowed in REMEDIATED.items():
        unexpected = set(versions(lock, name)) - allowed
        if unexpected:
            issues.append(f"{name}: unexpected locked versions {sorted(unexpected)}")
    if "0.9.8" in versions(lock, "spin"):
        issues.append("spin: 0.9.8 remains")
    for p in read_lock(lock):
        if p["name"].startswith("sqlx-") and p["version"] != "0.9.1":
            issues.append(f"{p['name']}: mismatched SQLx release {p['version']}")
    if issues:
        raise SystemExit("FAIL: registry lock version checks:\n" + "\n".join(issues))
    print("PASS: selected registry lock version checks (not a cargo audit)")
    print("OUTSTANDING: chrono 0.4.45, RUSTSEC-2026-0543, no patched range")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("registry", type=Path, help="path to registry directory in full Mesh checkout")
    parser.add_argument("--check-only", action="store_true", help="read the lockfile without invoking Cargo")
    args = parser.parse_args()
    registry = args.registry.resolve()
    if registry.name != "registry":
        parser.error("expected the standalone registry directory")
    manifest = registry / "Cargo.toml"
    lock = registry / "Cargo.lock"
    if not args.check_only:
        # Workspace-only update reconciles direct manifest constraints without
        # gratuitously updating the compiler workspace or deleting its locks.
        with manifest.open("rb") as f:
            data = tomllib.load(f)
        assert data["workspace"]["members"] == ["."]
        assert data["package"]["name"] == "mesh-registry"
        def update(*flags):
            subprocess.run(["cargo", "update", "--manifest-path", str(manifest), *flags], check=True)
        update("--workspace")
        for name, target, prefix in TARGETS:
            # Re-read after each update: a previous update can remove a
            # dependency, or resolve its target automatically.
            for old in versions(lock, name, prefix):
                if old != target:
                    if old in versions(lock, name, prefix):
                        print(f"Resolving {name} {old} -> {target}", flush=True)
                        update("-p", f"{name}@{old}", "--precise", target)
    verify(lock)

if __name__ == "__main__":
    main()
