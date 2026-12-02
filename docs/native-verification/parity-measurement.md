# Candidate native/reference parity measurement (receipt schema 1)

**Status:** the first full integrated preview measurement is retained in
[candidate-parity-bb3999.json.gz](candidate-parity-bb3999.json.gz). It records
all 32 pinned workloads, with one first and ten repeat runs per backend,
on exact clean revision `bb3999b2107e9485fbda48ac43cbbdd01df9dd4c`.
All status, requirement identity, diagnostic and evidence expectations were
met; 291 of 294 applicable performance checks passed. The only misses were
ordinary native sort first/median/p95 latency. The candidate did not pass
the performance gate, and this receipt must not be reused for later source
revisions.

| Sort (ordinary, including export) | Native observed | M0 budget |
| --- | ---: | ---: |
| First wall time (ms) | 1451.945 | 887 |
| Repeat median (ms) | 1287.400 | 913 |
| Repeat p95 (ms) | 1606.810 | 1455 |
| Peak RSS (KiB) | 94164 | 980416 |

Independent native sort verdict/export also passed its applicable budgets
(repeat median 1628.340 ms, 101784 KiB peak RSS). The ordinary sort artifact
was 2486464 bytes; the reference format was 10451 bytes. These are distinct
formats, so the baseline size threshold is not a native size acceptance
threshold. Raw uncompressed receipt SHA-256:
`a43082811774c33f415423a09fd0bf3461266ad343fe7096899ad54c20467b67`.

A second full measurement after stack-safe traversal and checked-declaration
export on clean revision `3e5b1e51f54954cbe0e384ad34cae2b9c553ec38` is
retained in [candidate-parity-3e5b.json.gz](candidate-parity-3e5b.json.gz).
All 32 fixture expectations again matched. Ordinary native sort improved to
1060.611 ms first, 1078.050 ms repeat median, and 1411.565 ms p95. The p95
now fits its 1455 ms budget; first and median still exceed their original
budgets. Two other checks missed (native unsupported-division repeat p95
149.629 ms vs 95 ms; reference missing-Lean first wall time 147.764 ms vs
145 ms). The complete receipt therefore remains a failed performance gate,
not a qualification. Raw receipt SHA-256:
`e41b6f11d6cd543828c228f30e5f6221367d012bad16371da91cbeab4d63d93c`.

On clean revision `ad0eb93e8ba2ffe896ea2b19c0d592ed940ff0d5`, the
fixed-width signed-library transport and canonical writer passed every
workload expectation and all ordinary sort timing thresholds. The initial
[ten-repeat receipt](candidate-parity-ad0e.json.gz) missed one budget due
to an isolated zero-timeout scalar p95 sample (168.345 ms against 96 ms).
A second full run on the same unmodified sources, compiler and tools used
20 repeats per backend to estimate the tail from more observations. It
passed **all 294 applicable budget checks** and all 32 workload expectations
([twenty-repeat receipt](candidate-parity-ad0e-20.json.gz)). No expectation
or threshold was changed. The first receipt remains available rather than
being discarded. The passing run records 1,344 CLI invocations.

| Metric (native, ordinary sort including export) | Passing run | M0 budget |
| --- | ---: | ---: |
| First wall time (ms) | 710.051 | 887 |
| Repeat median (ms) | 717.799 | 913 |
| Repeat p95 (ms) | 946.721 | 1455 |
| Peak RSS (KiB) | 90284 | 980416 |

Independent sort verdict/export had a median of 1048.992 ms and p95 of
1177.040 ms. The zero-timeout scalar case had a p95 of 50.982 ms. These are
local benchmark observations for the explicit native preview, not claims
about every proof shape or an installed shipping revision.

Raw receipt SHA-256 (uncompressed):

- ten-repeat: `277c126a805ec16efebe193180d4173e05154977e00f254232032418c1b873de`
- twenty-repeat: `1b39a6dfdb1eec88dbcad37eca02f9b7bb9b75c442c987b22a86925dfc1014ad`.


The exact integrated native-default compiler at
`3b6d586fdbae7aa12c4269daae9fcb0ba78b6ae9` also passed **all 32 workload
expectations and all 294 applicable budgets** after the default switch.
The [native-default twenty-repeat receipt](candidate-parity-default-20.json.gz)
records 1,344 invocations, matching source and tool identities, and the
same frozen baseline and budgets. Ordinary native sort verification/export
measured 714.972 ms first, 714.876 ms repeat median, 890.351 ms p95,
and 90,332 KiB peak RSS. The independent verdict variant had a
1,054.994 ms median and a 1,391.810 ms p95. Raw receipt SHA-256 is
`d6219604d398e97d6e68d7fed4c084cc6cdc4eeb426edbd73fb338ff3b668140`.
The benchmark still uses explicit backend flags; installed-default
qualification is performed separately. See the [qualification ledger](qualification.md).

After upstream language fixes, exact clean native-default revision
`2ef6588b5e3ffbb6b19283796567ce8411a63d95` passed all 32 workload
expectations in its [20-repeat receipt](candidate-parity-2ef6-20.json.gz),
with one timing miss (native unsupported-effect p95 102.297 ms versus
102 ms). The identical source and compiler's
[30-repeat receipt](candidate-parity-2ef6-30.json.gz) passed **all 294
applicable budgets** and all 32 expectations, across 1,984 invocations.
Both are retained. On the passing run, ordinary native sort
verification/export measured 728.244 ms first, 713.712 ms median,
950.734 ms p95 and 90,340 KiB peak RSS; independent verdict median
was 1047.184 ms, p95 1268.591 ms. Raw receipt SHA-256:
20-repeat `a3379ad40d6223a310d809b5c40849a650ab067abb44d55a1dfd9548f490ff01`;
30-repeat `898d4d15b3aed0d5093ac49064d2536e9b5cad69ad9f9205ae6307547a937db4`.
The [qualification ledger](qualification.md) separately records the
fully passing authoritative and six-target installer gates on this exact
source revision.

This accompanies M1–M6 of the [migration plan](../native-verification-plan.md).
It measures the exact 32 direct CLI workloads from M0, not the entire
law/proof suite. It imports the fixture generator, Linux wait4 measurement
and summary functions from [the baseline harness](../../scripts/native-verification-baseline.py).
The fixture sources come from Git revision
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`, not the candidate checkout's
possibly changed fixture files. Generated mutations are the same as M0.
The [recorded summary](baseline-summary.json) and
[compressed raw receipt](baseline-receipt.json.gz) are required; the
harness checks their cross-references, receipt and baseline harness hashes,
fixture bytes, flags, expected outcomes, recorded identities, and metrics.
It does not regenerate expectations from the candidate.

## Run

On Linux, after building the final candidate, use the actual compiler and
explicit pinned tools from the M0 [measurement instructions](baseline-measurement.md).
No installation, build, network access or new checkout is performed by this
script. In Acid, build and measure in the same authorized disposable
environment (`t3 fork-exec -- <command>` for the build and dependent
measurement). Do not overlap the measurement with other builds or tests.
Use an output destination that will be retained from the disposable run.

```sh
python3 -B scripts/native-verification-parity.py --list-fixtures

python3 -B scripts/native-verification-parity.py \
  --repo /absolute/path/to/candidate-checkout \
  --meshc /absolute/path/to/candidate-checkout/target/debug/meshc \
  --z3 /absolute/path/to/z3-4.15.7/bin/z3 \
  --lean /absolute/path/to/lean-4.36.0/bin/lean \
  --build-command 'cargo build --locked -p meshc --bin meshc' \
  --build-profile debug \
  --repeats 10 \
  --output /absolute/path/to/candidate-parity.json
```

The build command above is an example; supply the actual command including
non-default compiler/profile settings. A dirty candidate is allowed:
the receipt records its Git HEAD/tree, Git status and a canonical hash
of tracked and nonignored untracked working-tree file identities (including
file sizes/hashes, missing entries and symlink targets), plus Cargo.lock,
the exact candidate executable hash, reported version, harness hash,
reference tool executable hashes and versions, and available build-tool
versions. The snapshot and tool hashes are rechecked at the end.
Run against stable source and binary inputs. The operator must attest that
the supplied binary was built from those inputs; a version string or
working-tree snapshot does not prove build correspondence, particularly
for dirty or source-archive builds.

Optional arguments:

- `--baseline-summary PATH`, `--baseline-receipt PATH`: explicit M0
  inputs; defaults are the two files under the candidate repo's
  `docs/native-verification/`. Receipt may be gzip or uncompressed JSON.
- `--fixture ID`: repeatable selection of exact fixture IDs; default all
  32. A subset is explicitly recorded and is never full-corpus evidence.
- `--repeats N`: number of measured invocations after the first, at least
  one (default ten).
- `--timeout N`: outer process-group timeout in seconds (default 120);
  different from compiler resource limits.
- `--output PATH`: exclusive creation only, no overwrite; omit to write
  JSON to stdout. Progress goes to stderr. The harness deletes private
  temporary projects and emitted artifacts, including when exceptions
  unwind; it keeps artifact identities, sizes and metadata in the receipt.

## Comparison protocol

For each fixture in baseline order, run the candidate binary with
`verify . --json --backend reference` and then with
`verify . --json --backend native`, retaining exactly the baseline action
flags. Every sample gets a fresh process, project and artifact directory.
There are no concurrent invocations.

Inherited `MESH_VERIFY_*` and Lean search-path overrides are removed; the
reference lane explicitly selects the pinned Z3 4.15.7 and Lean 4.36.0
(with its pinned commit and sibling leanexport/con-leche). Fixture
overrides apply to reference, including zero timeout and deliberately
missing executables. All native runs, including authored `--verdict`,
explicitly select two nonexistent paths inside each fresh project, not
merely unset environment variables that could permit PATH discovery.
The explicit `--backend native --verdict` requests an offline native verdict:
positive results require acceptance by both the primary and secondary
native checkers (`native_second_checker`), without either reference
executable or cached evidence. Native verification without `--verdict`
expects `native_checked` on positive results. No pinned M0 scalar fixture
requests `--verdict`. The exact per-sample tool paths and timeout override
are recorded. The per-fixture comparison records
`native_offline_verdict_requested` for fixtures carrying the flag; this
indicates the requested mode, not a successful verdict.

Every sample is checked independently, against the original recorded law
inventory keyed by full target and requirement digest (including access),
roots and preservation report. Reject duplicates, changed/missing/extra
requirements, schema changes, mismatched statuses, wrong diagnostics,
unexpected success/failure and harness kills/timeouts. Reference
expectations include M0 reason substrings; native proof rejection wording
may differ but must retain the diagnostic category. Require native
backend/assurance labels when appropriate, and no verdict fields for list.
Do not count a rejection caused by unsupported input, deadline, missing
checker or harness failure as a successfully checked incorrect proof.

| Workload | Reference expected | Native expected |
| --- | --- | --- |
| Scalar verified, inventory, falsified | Original verdict or no verdict for list | Same |
| Unsupported scalar division, recursion, effects | Unverified V0003 | Same category |
| Zero timeout | Unverified V0203 | Same category |
| Missing-Z3 and missing-Lean fixtures | Unverified V0201/V0202 | Verified without either executable; intentional outcome difference |
| Rejected authored proofs | Unverified V0301 | Same category, including verdict-mode mutations |
| Ordinary positive authored proofs | Verified, emitted Lean source | Verified/native_checked, native evidence |
| Positive authored verdicts | Verified, Lean source and NDJSON export | Verified/native_second_checker, native evidence; both native checkers required, neither reference executable available |

The raw outcome category distinguishes unsupported, resource limit
(including explicitly reported scalar search limits), missing reference
tool, rejected proof, falsified, verified, inventory, harness failure
and other failure. Unexpected safe rejection is still a gap, not parity.
For the two falsified scalar fixtures, independently evaluate the pinned
actual and expected functions at the reported signed Int64 inputs,
including exact value types, parameter names and expected properties:
retry must disagree at status 429/503 and left > 8; charge must disagree
at credit 10 (9 vs -11). Different valid retry witnesses are acceptable.
This is concrete witness evaluation for those two fixtures, not a
general expression oracle or a compiled-native execution test.

Artifacts are not byte-compared across different formats. Reference
requires the original Lean/NDJSON counts and NDJSON version/commit
header; native requires one content-addressed `.mesh-proof.json` per
positive emitting fixture, recognized current native replay format,
version header and SHA-256 obligation digest, and requirement identities
matching the report. The integrated formats use these exact versions:

| Format | Artifact | Model | Semantics | Evidence | Verifier | Evidence kind |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `mesh-native-replay` | 2 | 1 | 1 | 2 | 2 | `scalar-bdd-equivalence` |
| `mesh-native-replay` | 2 | 1 | 1 | 3 | 3 | `scalar-bdd-factored-equivalence` |
| `mesh-native-proof-replay` | 2 | 1 | 1 | 1 | 1 | `first-order-proof` |
| `mesh-native-list-replay` | 2 | 1 | 1 | 1 | 1 | `list-proof` |
| `mesh-native-dependent-replay` | 2 | 1 | 1 | 2 | 2 | `dependent-proof` |

Scalar evidence v2 reconstructs the legacy circuit. Evidence v3 reconstructs
the exact total-model common-terminal-pair factored circuit; mixed version
or kind tuples are rejected. The original requirement, model and binding
digest is unchanged by evidence mode. The v3 row specifies the supported
header, not a claim that the historical parity measurement used it.

Scalar and list artifacts carry a singular `requirement`. First-order and
dependent artifacts carry a `requirements` array of entries containing
`requirement` and a theorem identity (`module` or `owner`, respectively,
plus `ordinal`). The harness checks that the full requirement multiset
matches the report and that theorem identities have the expected shape
and are unique. It also checks the presence of scalar project bindings,
the shape of the nullable authored `source_model_digest`, and the presence
of that digest for authored result laws. These are metadata checks, not
verification of source/model correspondence. Both lanes require nonempty
artifacts, content-addressed filenames, and stable artifacts across each
backend's repeated samples. No artifact is expected for non-emitting
cases, including all pinned scalar fixtures; scalar artifact support
does not add or change a measured workload. The script does not prove
evidence soundness or independently replay the native payloads.

## Metrics and receipt

Reuse M0 units and definitions:

- First observed fresh-process wall time, not cache-cold hardware startup.
- Repeat median, nearest-rank p95, min and max (excluding first).
- Peak Linux wait4 RSS in KiB, not total simultaneous process-tree RSS.
- Maximum sum of artifact bytes in a single invocation.

Timing includes compilation of the verification model, checking,
reference checker startup and requested evidence export; fixture writing,
report parsing and artifact hashing are excluded. Reference-first order
can warm caches for native; no cold-cache claim is made.

Per backend and fixture, retain raw stdout/stderr, parsed report, exit
status, outer timeout, outcome category, errors, artifact hashes/sizes/
formats/metadata and tool environment for every sample. The receipt also
contains measured summaries and original observations and thresholds,
with one applicability/threshold result per metric. Compare against the
recorded M0 budgets, not new thresholds selected from candidate timings.
Latency/RSS budgets are applicable to successful comparable workloads:
same recorded architecture, CPU model, affinity count, build profile and
reference tool hashes. These are checks for comparability, not proof of
identical machine conditions; the operator must ensure comparable load and
build configuration. A different build profile, changed tools or
environment mismatch makes thresholds informational only. Native
tool-removal cases are different workloads and have no applicable M0
budget. Native evidence bytes are measured but not constrained by the
Lean/NDJSON byte budget; format-specific native size budgets need separate
measurements. Reference evidence bytes retain their M0 threshold.

Check the individual fixture `comparison` and `budget_comparison` records,
not just the process result. `fixture_expectations_met` is the conjunction
of both lanes' per-sample expectations and expected outcome differences.
`applicable_budget_checks` counts comparisons actually applied;
`applicable_budgets_met` is null when none apply. `passed` additionally
requires unchanged working-tree and executable identities and no applicable
budget exceedance. Exit 0 therefore means selected expectations and
applicable checks passed, not that every budget was assessed. Exit 1
means a mismatch, applicable budget violation, or changed input detected
and a receipt is written. Exit 2 means setup/invocation failed. Retain
failed receipts and investigate; do not silently change expectations
to manufacture agreement.

M1 reference refactoring, M2–M3 proof coverage, M4 scalar decision coverage
and M5–M6 artifact/performance/offline comparisons receive limited
evidence from this direct CLI corpus only, including the opt-in fresh
offline authored verdict workloads. Broader native verdict coverage,
compiled evidence-bearing examples, build/test gates, preservation,
scalar expression differential tests beyond these
fixtures, bound replay, assurance/review, installation and full workspace
and shipping-platform release qualification remain separate gates.
Neither an all-fixture passing receipt nor a fast failing native check
constitutes a native default-switch or release claim.
