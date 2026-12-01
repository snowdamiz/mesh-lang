# Mesh diagnostics

Find the code below or run `meshc explain <CODE>` for its meaning, repair,
and examples. Use `meshc guide <topic>` for the related language feature.

## Diagnostic JSON v2

Mesh writes one JSON diagnostic per line to stderr (NDJSON). Command results
go to stdout. `meshc explain --json` writes a separate catalog schema to stdout.

| Fields | Meaning |
| --- | --- |
| `code`, `name`, `severity`, `category` | Stable ID, kebab-case name, `error` or `warning`, and code family. |
| `message`, `fix`, `notes` | Problem, repair instruction (always a string), and array of extra details. |
| `file`, `line`, `col` | Primary location. Invocation-level diagnostics have an empty filename. Line and column can be null. |
| `spans` | Primary span first, then related spans. Each has `file`, `start`, `end`, `label`, `line`, `col`, `end_line`, and `end_col`. Empty if no span exists. |
| `guide`, `docs_url` | `guide.explain` gives the CLI command, `guide.skill` the local reference and anchor, and `guide.topic` the topic or null. `docs_url` links to the web entry. |
| `edits` | Suggested changes with `file`, `start`, `end`, `replacement`, and `applicability`. |

Offsets count UTF-8 bytes from zero. Lines and columns start at one.
Columns count Unicode scalar values. End positions are exclusive.
Apply `machine-applicable` edits to the source that produced them. Review
`maybe-incorrect` edits first.

## Repair loop

1. Run `meshc check --json`. For each code, start with its first occurrence.
2. Read the primary span, related labels, and notes. Apply the `fix` and rerun the check until it passes.
3. Address findings from `meshc lint --json`, then run `meshc test`.
