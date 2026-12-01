# M0 reference baseline measurement (receipt schema 1)

**Status:** the clean pinned baseline run completed successfully on 2026-11-30.
See the [summary](baseline-summary.json) and [full compressed receipt](baseline-receipt.json.gz).
A passing receipt is evidence about these measured CLI fixtures, not a
workspace-wide or release qualification claim.

## Reproduce

The baseline is the exact existing implementation at
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. The harness reads the fixture
sources from that Git commit, refuses a different HEAD or changed tracked
files in the source checkout, and checks the full revision printed by
`meshc --version`. It allows only untracked M0 documentation and the harness
files in that checkout. If migration work is already in progress, give it an
independently clean baseline checkout with the same revision, not the
concurrently edited compiler. Build the reference binary there with
`cargo build --locked -p meshc --bin meshc` (debug), or specify the actual
release build command and profile. Build provenance is an operator
attestation, not a cryptographic proof that an arbitrary supplied binary
was produced from the inspected source.

Use the pinned reference packages in
[authoritative verification](../../.github/workflows/authoritative-verification.yml).
On Linux x86-64 the workflow verifies the distribution archive hashes:

| Reference | Version / identity | Linux archive SHA-256 |
| --- | --- | --- |
| Z3 | 4.15.7 | `4436ab6381f0b9c68075a267ab13a5f3ad25f7c25f7626dec959c76805c9f2cb` |
| Lean (including leanexport and con-leche) | 4.36.0, commit `611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9` | `2b7ab1ed8b92d2e6abfaf41344823b510064dbc9c0260cac73eb496ab2dea6eb` |

The harness does not download, install or build anything. It uses explicit
paths, probes the executable versions, records executable hashes and finds
leanexport and con-leche under Lean's reported toolchain prefix exactly as
the reference implementation does. It checks the export header against the
pinned Lean commit and format 3.1.0. The caller is responsible for acquiring
the verified distributions and building the clean revision. No external
Python libraries or GNU time executable are required.

From the directory containing the new harness:

```sh
python3 -B scripts/native-verification-baseline.py --list-fixtures

python3 -B scripts/native-verification-baseline.py \
  --repo /absolute/path/to/clean-baseline-checkout \
  --meshc /absolute/path/to/clean-baseline-checkout/target/debug/meshc \
  --z3 /absolute/path/to/z3-4.15.7/bin/z3 \
  --lean /absolute/path/to/lean-4.36.0/bin/lean \
  --build-command 'cargo build --locked -p meshc --bin meshc' \
  --build-profile debug \
  --repeats 10 \
  --output /absolute/path/to/new-baseline-receipt.json
```

Run the build and measurement in the authorized disposable execution
environment (in Acid, use `t3 fork-exec -- <command>` for the build and its
dependent measurement). Do not install tools into a shared checkout. The
receipt destination must not already exist; omitting it writes JSON to
stdout and progress to stderr. Preserve the receipt from the disposable
run, rather than assuming a path in that environment survives teardown.
The harness removes its private temporary projects and emitted artifacts
on completion. It stores artifact hashes, metadata and sizes rather than
large copies of the evidence.

Other parameters:

- `--fixture ID` (repeatable): select particular fixture IDs for iteration.
  A selected-fixtures receipt is not a full baseline.
- `--repeats N`: N measured invocations **after** the first observed
  invocation for each fixture; at least 1. Default 10.
- `--timeout N`: outer process-group timeout in seconds, default 120.
  This is distinct from the reference implementation's own time limits.
  The harness removes inherited `MESH_VERIFY_TIMEOUT_MS` except for the
  explicit 0-ms exhaustion case. The reference defaults remain 5,000 ms
  for Z3 and 30,000 ms for Lean.
- `--build-profile debug|release`: record the actual build profile; don't
  compare measurements across different profiles as though equivalent.
- `--list-fixtures`: print the stable fixture identifiers without requiring
  any tools or clean working tree. This reads the pinned Git objects.

Exit 0 means the selected fixture checks matched their encoded expectations;
exit 1 means at least one fixture failed expectations and a receipt was
written; exit 2 means invalid invocation or setup failed. An incomplete
or unsuccessful receipt must not be used to establish budgets.

## Corpus and expected outcomes

The 32 direct CLI fixture IDs are listed by `--list-fixtures`. They are
distinct from Rust e2e test case IDs and variant IDs in
[expected-acceptance.json](expected-acceptance.json). Join direct CLI
results by `fixture_id` only; never attribute a combined fixture's timing
to an individual obligation or Rust test variant.

| Fixture families | Expected |
| --- | --- |
| `scalar.retry`, `scalar.integer` | One verified law each |
| `scalar.retry-list` | One inventory entry, no verdict |
| `scalar.retry-falsified`, `scalar.integer-falsified` | One falsified law each; V0001 and concrete disagreement |
| `scalar.{division,recursion,effect}-unsupported` | One unverified law each; unsupported construct |
| `scalar.timeout`, `scalar.missing-z3` | One unverified law each; V0203, V0201 respectively |
| `proof.flags-missing-lean` | One unverified law; V0202 |
| `proof.{flags,propositions,indexed,trees,sort}-rejected` | Unverified, never accepted |
| `proof.{flags,propositions,packets,indexed,vector,evidence,trees,sort}` | Verified, one emitted Lean source per project |
| `verdict.{flags,propositions,packets,indexed,vector,evidence,trees,sort}` | Verified with independent verdict; one Lean source and one NDJSON export per project |

The positive proof cases expect respectively 1, 4, 2, 1, 2, 2, 4 and 10
law/theorem entries. The negative proof cases use mutations from the
existing e2e suite; the scalar falsifications validate the returned
counterexample fields, including the signed integer example. The harness
does not time native compilation, execution, preservation, packaging,
or all inline e2e variants. Those remain separately covered by the
full `e2e_laws`, pinned scalar oracle, workspace and release-proof
gates in the plan. Completing this measurement is not a substitute
for those gates.

## Measurement protocol

Run sequentially without concurrent build or test load. Each invocation
starts a new CLI process in a freshly materialized project, with no existing
proof artifact. Time includes CLI parsing, discovery/lowering, verification,
reference process startup and, when requested, proof artifact emission.
Fixture setup, artifact hashing and parsing the report are outside the
measured time. The monotonic clock and 1-ms polling interval mean results
are not microbenchmarks of individual kernel rules.

Record the first observed invocation separately from the repeated samples.
These are **fresh-process** starts, not guaranteed cold hardware or
filesystem-cache starts: the version preflight has already run and the
OS may have loaded the executables and libraries. The tool version probes
provide additional observed startup measurements, not a cold-cache
guarantee. A true cache-cold experiment would require a separately
controlled environment and must be labeled as such.

Linux `wait4` provides the command's `ru_maxrss` in KiB, including
accounted waited-for descendants as reported by Linux. It is **not** the
sum of simultaneous process RSS values or a cgroup-wide memory high-water
mark. Use the same metric when comparing a single-process native verifier
to the external reference path. Record hardware, OS and CPU affinity
alongside results; comparisons across heterogeneous runners are not
performance regressions by themselves.

## Receipt contract

The machine-readable JSON is versioned at top level by `schema_version: 1`.

| Field | Meaning |
| --- | --- |
| `baseline_revision`, `baseline_tree`, `baseline_tracked_clean` | Exact reference Git commit/tree and cleanliness check |
| `harness_sha256` | Hash of the exact measuring script |
| `started_at_utc`, `finished_at_utc` | Run timestamps |
| `build` | Actual command/profile supplied by caller, source provenance qualification and available Rust/Cargo/LLVM metadata |
| `tools` | Explicit resolved path, bytes, SHA-256 of meshc, Z3, Lean, leanexport and con-leche; version/probe for the first three |
| `lean_export_expected` | Pinned export format, Lean version and full commit |
| `environment` | Platform, architecture, CPU, logical and allowed CPU counts, memory, Python version |
| `parameters` | Repeat count, outer timeout, verifier timeout defaults, sequential execution and cache policy |
| `scope`, `passed` | Entire fixture set versus selection; whether all selected fixtures matched |
| `fixtures[]` | One record per measured fixture, keyed by `fixture_id` |

Each fixture record contains:

- `command`, `source_files` (relative paths mapped to SHA-256 of
  exact materialized inputs), and `environment_overrides`.
- `expected`: law count, verdict or inventory status, permitted
  diagnostic codes, expected rejection-reason substring, artifact
  extensions and counterexample fields as applicable.
- `samples[]`: `phase` (`first` or `repeat`), `wall_ms`,
  `peak_rss_kib`, `exit_code`, `harness_timeout`, parsed verification
  `report` (raw stdout if unparsable), `stderr`, `diagnostic_codes`,
  `artifacts` (filename mapped to bytes, SHA-256 and NDJSON header
  metadata as applicable), and nonempty `errors` when expectations fail.
- `stable_artifacts_and_identities`: whether the artifact maps and
  target/requirement-digest identities agree across repeated samples.
- `summary`: first observed wall time, repeated median, p95
  (nearest rank), minimum, maximum, maximum RSS over every observed
  invocation, and maximum **total** emitted artifact bytes over all
  invocations.
- `passed`: all invocations and stability checks matched expectations.
- `proposed_budgets`: candidate thresholds in the same units and
  metric names as the summary, null for a failing fixture.

A successful exit alone cannot satisfy the harness: it checks expected
nonempty law inventory size, each law status, diagnostics, artifact
types and counts, independent export metadata, and stable identities.
The compiler's independent verdict actually invokes Lean, leanexport,
and ConLeche; the harness does not independently establish their
soundness or compare a native replacement.

## Initial performance budgets

Use full, successful measured receipts on the same machine/build profile.
For a reproducible initial **proposal**, the script takes twice each
observed first latency, repeated median, repeated p95, peak RSS and max
artifact total and rounds up to an integer. Zero observed emitted bytes
yields zero artifact allowance. The 2x headroom is an explicit proposed
engineering tolerance, not a measured property or automatic release
criterion. The first latency is not included in the repeat quantiles;
with 10 repeats the nearest-rank p95 is the maximum, so retain the raw
samples and gather more repetitions for a robust tail estimate.
Do not create budgets for a fixture with failed observations; review
and investigate unexpected results before considering any change to
expectations. Review the proposed tolerances against the actual
baseline data and adopt explicit M0 thresholds before later milestones.

### Recorded baseline

The exact clean revision `79e4c6e8985deb680aff63eb2e2b3d1288d77df9` passed
all 32 CLI fixture expectations (one first invocation and ten repeats each),
120 compiler unit tests, 36 law/proof integration tests, and the three
explicit pinned Z3 tests. Measurements used Z3 4.15.7, Lean 4.36.0 with its
pinned replay tools, Rust 1.99.0, and LLVM 21.1.8 on four x86-64 CPUs with
approximately 31 GiB RAM. The LLVM Ubuntu packages were built from the same
upstream commit as the CI release archive; official clang and LLD 21.1.8
were used with debuginfo and incremental compilation disabled. This local
debug build profile is recorded in the receipt and is not a release build.

Examples (milliseconds, KiB, and bytes respectively):

| Fixture | First | Median | p95 | Peak RSS | Emitted bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Scalar retry | 73.078 | 73.807 | 74.401 | 78,300 | 0 |
| Scalar integer | 66.472 | 67.167 | 68.024 | 78,484 | 0 |
| List proof | 395.771 | 375.749 | 395.370 | 479,328 | 746 |
| Sort proof | 443.277 | 456.336 | 727.261 | 490,208 | 10,451 |
| Independent sort verdict | 1,505.711 | 1,554.865 | 2,665.883 | 744,416 | 1,204,095 |

Adopt the per-fixture `proposed_budgets` in the recorded summary as initial
comparison thresholds for like-for-like commands on the same build profile.
These use the documented 2x headroom for observed latency and RSS, and for
comparable evidence formats. New native evidence formats require their own
size measurements: in particular, a zero-byte reference scalar export is
not an appropriate cap on a native scalar certificate. The native formats
have separate hard decoding limits. The comparison thresholds are not a
substitute for correctness, parity or supported-release qualification.
