# mesh-treesitter

Optional, source-only native package for Mesh. Parses a single UTF-8 file
using the public Tree-sitter grammar crates for JavaScript (including JSX),
TypeScript, TSX and Swift. The result is a flat, versioned JSON document of
structural syntax facts. It has **no application-specific analysis**: no
symbol resolution, import loading, execution, runtime behavior inference,
network access, file reads, or logging classifications. The caller owns
the source file and any higher-level interpretation.

## Mesh API

After building the archive and adding the local package dependency:

```toml
[dependencies]
mesh-treesitter = { path = "../mesh-treesitter" }
```

```mesh
from Bindings.Treesitter import parse

fn example() -> Bytes!String do
  parse(Bytes.from_utf8("const size = area(2, 3);"), 0, 4096, 64, 1000, 65536, 1000)
end
```

`parse(source, language, max_input, max_depth, max_nodes, max_output,
timeout_ms) -> Bytes!String`

Language is a stable integer selector:

| Code | Document label | Grammar |
| ---: | --- | --- |
| 0 | javascript | tree-sitter-javascript |
| 1 | jsx | tree-sitter-javascript |
| 2 | typescript | tree-sitter-typescript (TypeScript) |
| 3 | tsx | tree-sitter-typescript (TSX) |
| 4 | swift | tree-sitter-swift |

The JavaScript grammar accepts JSX in either mode; the two labels record
the caller's chosen mode, not two different grammars. All bounds are
inclusive and must be supplied:

| Limit | Valid request | Meaning |
| --- | --- | --- |
| max_input | 0..1,048,576 | UTF-8 source bytes, checked before forming a borrowed slice at the ABI boundary |
| max_depth | 1..512 | exported concrete syntax tree depth, root = 1 |
| max_nodes | 1..100,000 | exported nodes, including root, anonymous tokens, extras and missing nodes |
| max_output | 1..8,388,608 | complete encoded JSON bytes, including separators and header |
| timeout_ms | 1..10,000 | cooperative monotonic elapsed-time budget |

Errors are fixed strings (not source text or implementation diagnostics):
`invalid_language`, `invalid_limits`, `invalid_input`, `invalid_utf8`,
`input_limit`, `depth_limit`, `node_limit`, `output_limit`,
`deadline`, `grammar_unavailable`, `native_failure`. Invalid limits,
input length, and UTF-8 are checked before parsing. No successful prefix
or partial JSON is returned if a limit is reached. If more than one
constraint fails, the first encountered determines the error.

Parser-recovered syntax errors are a **successful** result with
`has_error: true` and error/missing facts, provided all limits are met.
They are not a successful semantic validation of the file.

## Facts schema 1

Top-level fields: `schema` (1), `language` (the label above),
`source_bytes` (the original byte length), `has_error` (the root's
Tree-sitter recovery flag), `nodes` (an array in deterministic preorder).

Each array entry has ten fields:

| Field | Meaning |
| --- | --- |
| parent | earlier row index, or null for root |
| field | raw grammar field name at this parent, or null |
| kind | exact Tree-sitter node type, including anonymous token types |
| role | convenience structural label, described below |
| start_byte, end_byte | absolute, half-open offsets into the original UTF-8 bytes, not UTF-16 or character indices |
| named, extra, missing, error | Tree-sitter node flags |

Each fact's implicit ID is its array index. Direct children, argument
lists, declaration names, import syntax, interpolations, and other
relationships can be recovered from the parent index, kind and field
name. A zero-width missing node is permitted. No source substring,
path, decoded literal value, or resolved name is attached. Source bytes
can be sliced by the caller using the spans. Tree-sitter's exact node
boundaries are retained, even for trivia or syntax recovery.

`role` is a small syntactic convenience classification, not a replacement
for `kind`: `token`, `error`, `comment`, `call_like`, `arguments`,
`access`, `import`, `export`, `function`, `declaration`,
`identifier`, `literal`, `interpolation`, `jsx`, `syntax`.
Unclassified named nodes are `syntax`. For example, JS call targets
may be found through the grammar's `function` field. A Swift
`call_expression` is only call-like syntax, not proof of a callable
target; Swift grammar ambiguities and recovery remain visible in
the original facts. The exact grammar node kinds and field names
are not promised stable across grammar version changes.

## Bounds and ownership

Tree-sitter itself performs the parse before traversal. Input and
cooperative cancellation bound the work requested of it. The node and
depth caps constrain exported traversal, not the internal C parser's
peak memory or stack. Traversal is iterative using a single cursor
and a stack of ancestor indices bounded by max_depth. Each node and
ascent checks the deadline. The JSON writer checks its total byte budget
before each append; it does not build a recursive JSON tree first.
The deadline uses Tree-sitter's progress callback during parsing and
checks elapsed time before/after parsing, while traversing and before
returning a successful document.

This is **not** a preemptive timeout or a process memory limit. The C
parser and external scanners may take time between callbacks; releasing
the tree and copying the result into Mesh-owned memory also take time.
A native call blocks its Mesh scheduler worker. Use a separate supervised
OS process/job attempt, with an outer time and memory budget, for
untrusted source. Do not run it in the long-lived main worker.
A native C fault or process abort cannot be converted to a Mesh Result.

Mesh native ABI 1 borrows the inline Bytes allocation for the duration
of the call. The bridge checks its header length before borrowing the
payload and never retains it. Success and error values are returned
using the Mesh runtime's Bytes/String copy constructors; no Rust-owned
pointer is transferred. All parser state is per call, with no retained
global state.

## Build and target qualification

Like `packages/mesh-borsh`, this package ships native source, not a
precompiled archive or a machine-dependent native manifest. Mesh
does not shell out to Cargo when resolving a native package.
Use a complete upstream Mesh checkout, the same Rust toolchain used
for the Mesh runtime, Cargo, a C compiler and linker configured for the
target, Python 3, and the built `meshc`. The published grammar crates
contain their generated C parsers; the package does not run a grammar
generator or download grammar repositories at build time.

The committed package and fuzz locks are **separate** from the compiler
workspace lock. They were generated by the [hosted lock resolution and
grammar test run](https://github.com/snowdamiz/mesh-lang/actions/runs/46744487536)
at `1d8e8793f9ac203bef2ee44711afef4f74fae441`. All eight Rust grammar/bounds
tests and locked fuzz target compilation passed there. Both locks are
the exact bytes from artifact 15540015603 (ZIP SHA-256
`f0bc06687cd2c576a3e5864a012b33224e9a70ced1e5604427f6c5c34b020ad9`).
This is **not** linked ABI or cross-target qualification.

```sh
cd packages/mesh-treesitter
cargo metadata --locked --format-version 1 > /path/to/package-metadata.json
cargo metadata --locked --manifest-path fuzz/Cargo.toml --format-version 1 > /path/to/fuzz-metadata.json
```

Collect the exact packaged license/notice files, without a network
request by the collection script:

```sh
python3 scripts/collect-notices.py /path/to/package-metadata.json /path/to/package-notices
python3 scripts/collect-notices.py /path/to/fuzz-metadata.json /path/to/fuzz-notices
python3 scripts/test-collect-notices.py /path/to/package-metadata.json /path/to/fuzz-metadata.json
```

Review the complete resolution, grammar versions/checksums, crate
licenses and notices, and dependency audit. Retain the exact notices and
license evidence as described in THIRD_PARTY_NOTICES.md. All production
builds and tests use the committed locks. The permanent
`treesitter-package-qualification.yml` runs actual native package tests
on the four advertised hosts, requires byte-identical fixture receipts,
collects and tests notices, audits both lockfiles without exceptions,
and runs the existing bounded invariant target. Run it again after a
relevant native ABI or toolchain change. Passing the notice checks
establishes the recorded provenance, not license acceptance. The
development-only libFuzzer terms remain subject to the maintainer
decision in THIRD_PARTY_NOTICES.md before merge. Release approval is
separate.

```sh
# On the machine that will run the Mesh program:
sh build-native.sh
# Or request an exact target with a configured target C toolchain:
sh build-native.sh aarch64-unknown-linux-gnu

# Run the package Rust tests and the real linked Mesh ABI checks.
MESHC=/path/to/meshc TREE_FIXTURE_RECEIPTS=/path/to/target-facts sh check.sh
```

The build script installs a local, content-addressed static library
under `archives/<target>/<sha256>/` and generates `mesh.toml` with
native ABI 1 and an exact target/library/hash entry. It replaces the
local manifest for the selected target. These generated artifacts are
ignored; do not publish the local manifest or archive as source.

Requested qualification targets:

- `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` (deployment)
- `aarch64-apple-darwin`, `x86_64-apple-darwin` (development)

The script accepts only these exact target triples. Each target must
build and actually link/run with its matching Mesh runtime. A
cross-compiled archive is not evidence of ABI correctness. No target
fallback. Other Apple/mobile/Windows targets are not advertised.

`check.sh` runs package Rust regressions, compiles/runs the Mesh
native test project (both Result arms and managed payloads), and
compiles/runs a normal Mesh fixture reader against each of the five
bundled source files. It asserts exact byte spans, structural fields
and deterministic output, then emits one JSON receipt per language.
Compare receipts from all qualified target hosts (especially Swift):

```sh
diff -ru /path/to/linux-x86_64-facts /path/to/linux-arm64-facts
diff -ru /path/to/linux-x86_64-facts /path/to/macos-arm64-facts
diff -ru /path/to/linux-x86_64-facts /path/to/macos-x86_64-facts
```

Any discrepancy is a qualification finding, not something to normalize
away. The fixtures are ordinary fresh source, not a claim of exhaustive
accuracy on real projects.

The standalone fuzz target checks traversal/encoding invariants with
a bounded input and ordinary fixture seeds. On the upstream configured
nightly/cargo-fuzz host, from this package directory:

```sh
cargo metadata --locked --manifest-path fuzz/Cargo.toml --format-version 1 >/dev/null
mkdir -p fuzz/corpus/syntax_facts
python3 - <<'PY'
from pathlib import Path
for code, suffix in enumerate(("js", "jsx", "ts", "tsx", "swift")):
    source = Path("fixtures/sample." + suffix).read_bytes()
    Path("fuzz/corpus/syntax_facts/" + suffix).write_bytes(bytes([code]) + source)
PY
cargo +nightly fuzz run syntax_facts -- -runs=10000 -max_len=4097
```

Keep the qualification logs and exact lock/license evidence with the release.
The hosted lock-generation receipt establishes the Rust grammar tests and
fuzz compile only. Actual linked Mesh tests, target parity, audit/notice
review and bounded fuzz execution require the final locked qualification
receipts; their presence must not be inferred from the source or locks.
