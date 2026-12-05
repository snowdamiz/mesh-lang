#!/usr/bin/env python3
"""Verify the actual linked Mesh binary on fresh, ordinary fixture files."""

import json
import os
from pathlib import Path
import subprocess
import sys

FIXTURES = (
    ("javascript", "sample.js", "area(width, height)", "program"),
    ("jsx", "sample.jsx", "decorate(name)", "program"),
    ("typescript", "sample.ts", 'normalize(`${prefix}: ${item.title}`)', "program"),
    ("tsx", "sample.tsx", "decorate(icon, props.title)", "program"),
    ("swift", "sample.swift", r'format("\(prefix): \(item)")', "source_file"),
)


def validate(document, source, language, call, root_kind):
    assert document["schema"] == 1
    assert document["language"] == language
    assert document["source_bytes"] == len(source)
    assert document["has_error"] is False
    nodes = document["nodes"]
    assert 0 < len(nodes) <= 20_000
    assert nodes[0]["kind"] == root_kind
    assert nodes[0]["parent"] is None
    assert nodes[0]["field"] is None
    depths = [1]
    active = [0]
    for i, node in enumerate(nodes):
        assert set(node) == {
            "parent", "field", "kind", "role", "start_byte", "end_byte",
            "named", "extra", "missing", "error",
        }
        start, end = node["start_byte"], node["end_byte"]
        assert 0 <= start <= end <= len(source)
        assert node["error"] is False
        assert node["missing"] is False
        if i:
            parent = node["parent"]
            assert type(parent) is int and 0 <= parent < i
            # A preorder stream cannot return to a closed subtree.
            while active[-1] != parent:
                active.pop()
                assert active
            active.append(i)
            assert nodes[parent]["start_byte"] <= start <= end <= nodes[parent]["end_byte"]
            depths.append(depths[parent] + 1)
            assert depths[i] <= 128

    call_bytes = call.encode("utf-8")
    start = source.index(call_bytes)
    end = start + len(call_bytes)
    assert len(source[:start].decode("utf-8")) < start
    calls = [
        node for node in nodes
        if node["start_byte"] == start and node["end_byte"] == end
        and node["kind"] == "call_expression" and node["role"] == "call_like"
    ]
    assert calls, f"{language}: no call at exact byte span {start}..{end}"
    roles = {node["role"] for node in nodes}
    assert {"function", "import", "literal", "arguments", "token"} <= roles
    if language in ("jsx", "tsx"):
        assert "jsx" in roles
    if language != "swift":
        name = call_bytes.split(b"(", 1)[0]
        assert any(
            node["start_byte"] == start and node["end_byte"] == start + len(name)
            and node["field"] == "function" and node["role"] == "identifier"
            for node in nodes
        )


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: verify-fixtures.py MESH_EXECUTABLE RECEIPT_DIR")
    binary = Path(sys.argv[1]).resolve(strict=True)
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    fixtures = Path(__file__).resolve().parents[1] / "fixtures"
    for language, name, call, kind in FIXTURES:
        path = fixtures / name
        source = path.read_bytes()
        env = dict(os.environ, TREE_FIXTURE_LANGUAGE=language, TREE_FIXTURE_PATH=str(path))

        def run():
            return subprocess.run(
                [str(binary)], env=env, check=True, stdout=subprocess.PIPE, timeout=30,
            ).stdout

        result = run()
        assert len(result.rstrip(b"\n")) <= 8 * 1024 * 1024
        assert result == run(), f"{language}: non-deterministic output"
        document = json.loads(result)
        validate(document, source, language, call, kind)
        # Persist the exact native JSON bytes printed by the Mesh executable,
        # one file per language, to compare across qualified targets.
        (out / f"{language}.json").write_bytes(result)
        print(f"{language}: {len(document['nodes'])} facts, exact byte spans verified")


if __name__ == "__main__":
    main()
