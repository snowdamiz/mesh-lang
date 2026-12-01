#!/usr/bin/env python3
import json
import sys

metadata = json.load(sys.stdin)
packages = metadata["packages"]
tooling = {"mesh-fmt", "mesh-lint", "mesh-lsp"}
covered = tooling | {"mesh-pkg", "meshpkg", "meshc"}

affected = set(tooling)
while True:
    dependents = {
        package["name"]
        for package in packages
        if any(dependency["name"] in affected and dependency.get("path")
               for dependency in package["dependencies"])
    }
    if dependents <= affected:
        break
    affected |= dependents

if missing := affected - covered:
    sys.exit(
        "The focused tooling lane no longer covers the local Cargo dependency graph: "
        + ", ".join(sorted(missing))
        + ". Extend the verification lane or classify these changes as deep."
    )

print("Tooling dependency closure: " + ", ".join(sorted(affected)))
