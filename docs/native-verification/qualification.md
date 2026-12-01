# Native verification qualification ledger

This ledger distinguishes an implemented native preview, observed parity,
independent and formal assurance, and a production/default rollout. A
successful proof check concerns the admitted typed model, not arbitrary
native execution. The preview retained the reference default until its
applicable acceptance gates in the [plan](../native-verification-plan.md)
passed. The native-by-default candidate retains explicit reference selection.

## Baseline and first integrated candidate

The baseline is pinned to `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`.
See the [historical acceptance manifest](expected-acceptance.json),
[summary](baseline-summary.json) and [raw baseline receipt](baseline-receipt.json.gz).
The upstream audit through `0a688e88d52898d10b9dc31e78522a9e410d7bb6`
was integrated; it expanded the tests to cover package ownership, checked
source types, Boolean order, and original/staged-entry verification.

On exact clean revision `bb3999b2107e9485fbda48ac43cbbdd01df9dd4c`,
the Linux qualification run used pinned Z3 4.15.7, Lean 4.36.0, LLVM
21.1.8, and Rust 1.99.0. Its observations were:

| Local gate | Result |
| --- | --- |
| Native core | 222 unit and one fixed-scalar integration test passed |
| Compiler/refactoring, laws, native CLI, package and staged-entry regressions | 225 unit and 123 integration tests passed, four explicit-reference tests ignored |
| Explicit reference differential checks | Three pinned compiler Z3 tests and one pinned core Z3 test passed |
| Abstract formal judgments | All four pinned Lean checks passed with `--trust=0 -DwarningAsError=true` |
| Workspace build, examples, packages, mesh-slug and formatting | Passed |
| Staged Linux installer smoke | Passed with explicit absent checker paths; network isolation unavailable on the local host |
| Full 32-workload parity run | Every outcome, diagnostic, requirement identity and applicable evidence expectation passed; three latency budget checks failed |

The [raw candidate receipt](candidate-parity-bb3999.json.gz) records the
actual 704 CLI invocations (32 workloads, two backends, 11 invocations
per backend). Its three budget misses were all ordinary native sort
verification/export. See [parity measurement](parity-measurement.md)
for the numbers and the constraints on comparing distinct evidence formats.
This is historical failure evidence, not a performance qualification of
subsequent code.

The broad earlier workspace test also encountered the unchanged runtime
`ws::reactor::tests::writes_wait_for_a_slow_reader` failure (incomplete
payload/heartbeat timeout), including on focused retry. No full-workspace
pass is inferred from the passing compiler and verifier suites.

## Optimized preview qualification

The exact clean tested and measured source revision is
`ad0eb93e8ba2ffe896ea2b19c0d592ed940ff0d5` (draft PR head at measurement).
It incorporates the stack-safe checker, checked declaration export,
byte-equivalent bounded canonical writer, fixed-width signed-library evidence,
checked Bool induction, generalized list accumulator evidence, and expanded
historical functional tests. Independent reviews are retained alongside the
implementation in this directory. It also includes the latest upstream
repository documentation through `970b617556db55ff702337685a6f3c5d048da726`.

The full [20-repeat parity receipt](candidate-parity-ad0e-20.json.gz) passed
all 32 pinned workload expectations and all 294 applicable performance
comparisons. The earlier [10-repeat receipt](candidate-parity-ad0e.json.gz)
passed the workload expectations and sort timing thresholds but had one
isolated zero-timeout scalar tail-latency miss. Both are retained without a
budget change; see [measurements](parity-measurement.md).

Fresh local verification on this code passed 233 native-core unit tests,
one fixed-scalar integration test and the checked-token compile-fail doctest;
229 compiler unit tests and 146 end-to-end law/proof tests passed, with four
explicit-reference or regeneration tests deliberately ignored in the unit
suite. The signed-library generation comparison ran as a nonignored test
and reproduced the checked-in binary certificates from current search.
All four abstract Lean checks and 26 Python baseline/parity/installer tests
passed. Workspace build, formatting and committed whitespace/sidecar checks
also passed. These results supplement, not replace, hosted platform gates.
The authoritative non-runtime workspace package list passed 2021 tests
across 65 suites. All three explicitly selected compiler Z3 tests and the
one fixed native/Z3 numerical integration test also passed. The broader
12-suite compiler integration command passed 726 tests with two ignored.
The diagnostic no-terminal check, runtime dependency guard, source-version
check, fuzz workspace compilation and example/package/mesh-slug lint and
format checks also passed.

The exact local runtime command did **not** pass: 1635 runtime library tests
passed, two failed, 58 were ignored, and the three library embedding/memory
tests passed. The failures were `ws::reactor::tests::writes_wait_for_a_slow_reader`
(incomplete payload) and
`db::pg::jobs_effect_session::tests::fragmented_frame_cannot_cross_the_exchange_deadline`
(expected error instead returned success). `compiler/mesh-rt` is unchanged
from the integrated upstream revision. The fragmented-frame test passed on
a focused retry; the slow-reader test failed again on a fresh isolated
focused run (incomplete payload after 42.52 seconds). No runtime gate is
waived or represented as passing. The hosted authoritative workspace is required for
qualification.

The final local staged installer command `bash scripts/verify-m034-s03.sh`
passed with both reference executable paths absent (no network namespace
on this host). All seven emitted artifacts were byte-identical to the
earlier bb3999 Linux smoke despite the internal export/transport optimizations.
All seven also passed fresh detached `mesh-proof-replay <artifact> --verdict`
with nonexistent reference executable paths:

| Artifact fixture | Bytes | SHA-256 |
| --- | ---: | --- |
| first-order | 1176 | `fa88e3e656052a7b0df439885bab7ca70094f79e0e75c3216762272ee8048b53` |
| list | 1420 | `5f93a096832743ace4b19e41f48b2262f264d1e4913f7a642e67cb305f0306c9` |
| named | 40510 | `1d81e183d5205eaf9ded51345b095b6ba232e97a9ea5bb798f17ac89fa9a0c2a` |
| scalar | 222412 | `fcb4fa9ef48d2acb7d41118fe910edd2c805fae7519ae1f11fe2d9aca6aefa02` |
| sort | 2486546 | `31a20281a87d7e1a87422d6b12cc7aad494e8732ba378d71299ee13579a634ce` |
| tree | 88232 | `8618d034574ed2ac3b2e2145f9e44ea1924952a85498e4e66479c886f41d832c` |
| vector | 51979 | `cd39a2230bb327d2985097d3c8ba234bd4cf2df496d1937dfd5f95e3a393ed97` |

The historical native suites add direct tests for recursive append, typed
empty lists, nested tuples, specialized recursive lists, packets, private and
parametric binding, Bool induction revealing a shadowed theorem, bitvector
equality, parameterized and inline embedded evidence consumption, and open
proof diagnostics. They exercise actual checked source, native outputs,
negative variations, package/requirement identities and independent replay
rather than substituting the benchmark for functional correctness.

Native independent list checking intentionally remains more restricted than
primary checking for recursion through aliased or deeper tails and recursions
outside a direct outer match. The CLI has a regression requiring a requested
second-checker rejection to remain unverified with no positive artifact or
assurance downgrade. Current support is the documented admitted fragment,
not a claim of unrestricted Lean proof-language parity.

## Hosted qualification

The hosted candidate is developed in [draft PR #58](https://github.com/snowdamiz/mesh-lang/pull/58).
The first exact candidate hosted run exposed a macOS debug-stack overflow
in the first-order checker at the deterministic depth boundary. The
[stack-safe evidence review](stack-safe-evidence-review.md) documents the
subsequent heap-backed continuation implementation and its relationship to
the original judgments. The failure requires fresh hosted qualification;
raising Rust test-thread stack size is not a substitute for fixing retained
recursive checker frames.

The subsequent exact `ad0eb93e8` hosted
[authoritative run](https://github.com/snowdamiz/mesh-lang/actions/runs/46544991429)
passed checker-free native CLI tests, native core tests on Ubuntu, macOS and
Windows, separate pinned Z3/Lean formal checks, formatting, docs/site build,
and extension package checks. Workspace and PostgreSQL compatibility jobs
were still outstanding at the observation time. Its matching
[installer-only release run](https://github.com/snowdamiz/mesh-lang/actions/runs/46544986397)
completed successfully on the same exact commit (2026-12-01). All six
build targets and native smoke gates passed: Linux GNU x86_64 and aarch64,
Windows x86_64, macOS x86_64 and aarch64, and the Linux musl archive-only
smoke. GNU Linux and musl verification used checked network isolation;
Windows and macOS explicitly configured absent reference tools without
claiming network isolation. The [artifact exchange comparison job](https://github.com/snowdamiz/mesh-lang/actions/runs/46544986397/job/142312298230)
passed, confirming all 42 artifacts (seven fixtures times six targets) were
byte-for-byte equal for each fixture, with the SHA-256 values in the local
artifact table above. The performance smoke and cross-platform compatibility
workflows for this exact head also passed.

This qualifies explicit native preview installation and native replay on
those targets, not a change to default command selection. Hosted release
qualification was installer-only; no release has been published or merged.
The broader authoritative run subsequently completed with all PostgreSQL
compatibility jobs and the `Run core workspace tests` step passing, including
the runtime suite. The next step, `Check skill updates and verify policy laws`,
timed out on its ten-minute watchdog on 2026-12-01 while Cargo/Rustc/LLD were
still compiling and linking the compiler audit binaries; no failing test was
reported by that step. The final two database proof steps of that particular
job did not run. This is an incomplete authoritative gate, not a pass.

The reference compiler audits and trusted-base preservation have therefore
been moved to their own authoritative job, with separately bounded compilation
and execution steps. The broad workspace keeps its reference tools until the
rollout gate is satisfied. No tests or preservation requirements are removed.
The revised opt-in preview must pass the authoritative workflow before the
production default is changed.

The [revised run](https://github.com/snowdamiz/mesh-lang/actions/runs/46553813222)
for `e95cbe14b` passed the native CLI and core runtime tests (1,637 runtime
library tests and three embedding/memory tests). Its broad job then failed
before the source-version fixture executed: the GitHub pull-request merge
checkout included the upstream skill-validation module added by PR #59,
but the fixture copied `build.rs` alone, so the fixture build could not
resolve `skill_validation.rs`. This is an independent upstream test-fixture
integration error, not a failed native verification. The new upstream main
revision `cbbc1baf3` has been integrated, and the source-version fixture now
copies the build script together with its required module. The local fixture
checks pass; the local Git lacks reftable support, which remains covered by
the hosted fixture. The full authoritative gate will be rerun on the
integrated preview, without relaxing its tests.

## Preview rollout gate passed

The final integrated preview at `312b862468757914b91da54b37149cfcd8b90deb`
passed the complete [authoritative workflow](https://github.com/snowdamiz/mesh-lang/actions/runs/46556568048)
on 2026-12-01. All applicable jobs passed, including all three native-core
platforms, the checker-free native CLI, pinned formal and reference
assurance, explicit compiler audit and trusted-policy preservation, broad
workspace and runtime tests, and all six PostgreSQL compatibility jobs.
The docs-examples lane was skipped by its existing change-area condition.
The matching [cross-platform](https://github.com/snowdamiz/mesh-lang/actions/runs/46556568029)
and [performance smoke](https://github.com/snowdamiz/mesh-lang/actions/runs/46556568033)
workflows also passed. The earlier revised run's standalone reference
audit and trusted-policy job (job 142323783041) passed before that obsolete
run was canceled.

The native implementation was unchanged from the optimized preview in the
subsequent workflow and source-version fixture changes. That preview's
six-target installer-only workflow and seven-fixture artifact exchange
had already passed. With these gates satisfied, the default command,
embedded build/test selection, user guides, and checker-free CI split
are enabled in the next candidate. Its own exact-revision qualification
is required before claiming the final rollout gates have passed. A
temporary preflight of the migration passed 62 native CLI tests, the
diagnostic catalog artifact test and twelve installer harness tests.
The explicit reference backend remains available and never acts as an
automatic fallback.

The native default was enabled in `1550385b4` only after the preview
rollout gate passed. Upstream `545a6ff77` subsequently added guided and
agent installer modes; these were integrated without dropping the staged
native smoke or artifact exchange. The Windows proof cleans up all
renamed isolated installer PATH entries. The final authoritative lane
also preserves candidate default-native verification against inventories
generated by the trusted base compiler for both policy projects, even for
compiler-only changes, while retaining the pre-existing reference check.
It includes checker-free compiler units, the native scalar audit and the
baseline/parity harness regression suites. The final packet of hosted
runs must cover this integrated installer and CI configuration, not a
superseded intermediate default candidate.

### Binary size and toolchain impact (measured preview)

The pinned baseline and the optimized preview parity receipts report the
actual executable byte lengths and SHA-256 identities, using the same
Linux x86-64 debug build profile with debug information disabled. The
baseline `79e4c6e8985d` was 243,947,904 bytes (232.65 MiB); preview
`ad0eb93e8ba2` was 258,281,912 bytes (246.32 MiB), an increase of
14,334,008 bytes (+5.88%). This is an integrated-revision comparison, not an
isolated estimate of the verifier alone or a release-build size estimate.
The standalone native `mesh-proof-replay` from that preview build was
6,085,120 bytes; `ldd` listed only the Linux ELF loader, libc and libgcc.
The native core's direct normal/build crate dependencies are `serde`,
`serde_json` and `sha2`. Neither `mesh-rt` nor `mesh-test-rt` includes
`mesh-verify-core` in its normal/build dependency tree.

The exact preview [installer workflow](https://github.com/snowdamiz/mesh-lang/actions/runs/46544986397)
reported the following GitHub Actions artifact sizes for the uploaded
compiler distribution archives (including archive packaging overhead):

| Target | Uploaded compiler artifact bytes |
| --- | ---: |
| Linux GNU x86-64 | 96,578,450 |
| Linux GNU aarch64 | 101,026,519 |
| Linux musl x86-64 | 115,603,392 |
| macOS x86-64 | 88,769,556 |
| macOS aarch64 | 80,535,957 |
| Windows x86-64 | 83,766,938 |

The locally unpacked pinned Z3 and Lean reference distributions occupied
158,056,894 and 3,216,410,922 apparent bytes respectively (`du -sb`,
including Lean's replay tools). Both are unnecessary end-user dependencies
for admitted native verification. They remain explicit development-time
oracles; this does not assert that every system's package footprint is the
same. Normal compiled executables still link the language runtime rather
than the verification core. Final default-release archive sizes will be
recorded from its distinct exact-revision installer-only run.

## Native-default local qualification

A fresh exact clean build on `3b6d586fdbae7aa12c4269daae9fcb0ba78b6ae9`
was measured with the recorded Linux debug profile and pinned reference
tools. The [20-repeat native-default parity receipt](candidate-parity-default-20.json.gz)
passed all 32 workload expectations and all 294 applicable budget checks
(1,344 invocations), with stable fixture identities and source and tool
hashes. The native side explicitly used nonexistent checker paths,
including independent verdict. No thresholds were changed.

| Native sort verification and export | Observed | Recorded budget |
| --- | ---: | ---: |
| First wall time (ms) | 714.972 | 887 |
| Repeat median (ms) | 714.876 | 913 |
| Repeat p95 (ms) | 890.351 | 1455 |
| Peak RSS (KiB) | 90332 | 980416 |

Independent sort checking/export measured 1054.994 ms repeat median and
1391.810 ms p95. The measured compiler binary was 258,302,944 bytes
(SHA-256 `6c8841850ae7839d842840cb5909ba91dd0f7bbfc3560e5aa4381f7ffb8b9c3e`).
The raw receipt SHA-256 is
`d6219604d398e97d6e68d7fed4c084cc6cdc4eeb426edbd73fb338ff3b668140`.
The measurement used explicit native and reference selection to retain
the frozen M0 workload contract; default selection itself is exercised
by the CLI and installed smoke suites.

Before the exact clean parity run, the final integrated default compiler
passed 233 core unit tests, one fixed-scalar integration and one
compile-fail doctest; 239 compiler unit tests (four intentionally ignored),
62 checker-free native CLI cases, 85 explicit reference and entry/package
integration cases, four explicit pinned Z3 tests, all four abstract Lean
checks, diagnostic catalog generation tests, and all 28 Python harness
tests. The source-version fixture passed its six runnable cases (local
Git lacks reftable support). The updated synthetic Unix installer-mode
test passed. Full site-build output and Windows installer behavior
remain hosted gates, not local pass claims.

The clean exact candidate also passed the newly unflagged staged Linux
smoke using its built compiler and runtime libraries in a private install
home. Both default and explicit native choices passed the positive and
negative cases, and explicit reference selection with absent tools was
properly rejected. The installed runtime linkage, sort output, embedded
build/test and independent project-bound and detached replay checks
passed. All seven artifacts were byte-identical to the preview table and
were independently replayed by the standalone verifier. This staged
local smoke did not assert network isolation; hosted GNU/Linux and musl
release gates enforce it.

The initial final-default [authoritative run](https://github.com/snowdamiz/mesh-lang/actions/runs/46565478706)
exposed that the new recurring frozen-M0 Python test step was running on
a shallow Actions checkout without the pinned tree. The checker-free
environment and installer harness tests passed, but the historical
fixture retrieval failed. The CI step now fetches the exact pinned
baseline revision if its tree is absent, without changing any frozen
fixture, test, expectation or performance budget. This is a CI setup fix,
not an altered verifier. The two historical harness suites pass locally;
fresh hosted qualification is required on the corrected tree.

## Integrated native-default release candidate: all gates passed

The native-default source revision
`2ef6588b5e3ffbb6b19283796567ce8411a63d95` includes upstream PR #60
(`fd127c574`) and both native/reference compiled scalar audit cases for
qualified `Int.default()` and `Bool.default()`. The exact integrated compiler
passed the 239 ordinary compiler units (four ignored), 219 language-fix
regressions, 69 tooling cases, the diagnostic catalog executable examples,
62 native CLI cases, 85 reference/entry/package integration cases and
the explicit pinned solver cases. The type-checker export and generated
diagnostic tests also passed. The frozen M0 workload contract is unchanged.

The [20-repeat exact measurement](candidate-parity-2ef6-20.json.gz) passed
all 32 workload expectations and 293 of 294 budgets; one native
unsupported-effect p95 was 102.297 ms against the 102 ms budget. The
[30-repeat measurement](candidate-parity-2ef6-30.json.gz) of the identical,
unchanged compiler, tools and clean source passed **all 32 expectations
and all 294 applicable budgets** across 1,984 invocations. No threshold,
fixture, checker version, or expectation was changed. Both receipts are
retained. Raw SHA-256: 20-repeat
`a3379ad40d6223a310d809b5c40849a650ab067abb44d55a1dfd9548f490ff01`;
30-repeat
`898d4d15b3aed0d5093ac49064d2536e9b5cad69ad9f9205ae6307547a937db4`.

| Native sort verification and export | Observed, passing 30-repeat run | M0 budget |
| --- | ---: | ---: |
| First wall time (ms) | 728.244 | 887 |
| Repeat median (ms) | 713.712 | 913 |
| Repeat p95 (ms) | 950.734 | 1455 |
| Peak RSS (KiB) | 90340 | 980416 |

Independent sort checking/export measured 1047.184 ms repeat median and
1268.591 ms p95. This exact clean Linux debug `meshc` was
258,315,592 bytes (SHA-256
`8579cff6d5524050c7a4483d69011858fdd8376982dd1a37ee248c6f032cb2b4`),
14,367,688 bytes (+5.89%) larger than the M0 compiler in the same build
profile. This integrated comparison includes unrelated upstream compiler
changes. It is not an isolated verifier size estimate.

The exact staged Linux default smoke and all seven standalone independent
replays passed. Its seven artifacts were byte-identical to both the earlier
default candidate and the preview table above.

On 2026-12-01, the following hosted workflows completed successfully on
this exact revision:

| Gate | Receipt |
| --- | --- |
| Full authoritative workspace, checker-free CLI, three-platform verifier, trusted native and reference inventory and pinned assurance; six PostgreSQL compatibility jobs | [Authoritative verification](https://github.com/snowdamiz/mesh-lang/actions/runs/46568805558) |
| All release-target compatibility checks | [Cross-platform compatibility](https://github.com/snowdamiz/mesh-lang/actions/runs/46568805471) |
| Performance smoke | [Performance suite smoke](https://github.com/snowdamiz/mesh-lang/actions/runs/46568805579) |
| Five staged installers, musl compiler archive smoke, exact fixture proof exchange and merged archive checksums | [Installer-only release qualification](https://github.com/snowdamiz/mesh-lang/actions/runs/46568798557) |
| Exact byte-for-byte equality of all seven fixture artifacts across six targets (42 artifacts) | [Cross-platform artifact comparison](https://github.com/snowdamiz/mesh-lang/actions/runs/46568798557/job/142404292218) |

The revised CI historical fetch, trusted-base inventory generation and
candidate default preservation steps passed. Normal workspace and native
CLI checks ran without external checkers. The staged installers included
the upstream guided and unattended agent modes; the Windows ConPTY
proof exercised the real prompts and PATH cleanup. GNU/Linux and musl
qualification asserted network isolation. macOS and Windows explicitly
selected absent reference tools but did not assert network isolation.
The successful native proof fixture digests exactly match the table
above. The release creation step was skipped: this was an
installer-verification-only dispatch, not publication.

The exact native-default release archive uploads (GitHub artifact bytes,
including archive packaging overhead) were:

| Target | Compiler artifact bytes |
| --- | ---: |
| Linux GNU x86-64 | 96,589,956 |
| Linux GNU aarch64 | 101,032,766 |
| Linux musl x86-64 | 115,649,595 |
| macOS x86-64 | 88,779,143 |
| macOS aarch64 | 80,562,434 |
| Windows x86-64 | 83,796,748 |

Upstream PR #61 (`ada9da56a`) introduces CI routing and cache changes.
The follow-up integration preserves the native checker-free ordinary
workspace shards, explicit pinned reference and formal lanes, every
PostgreSQL version/platform, and the mandatory six-target native artifact
exchange. The workflow contract tests now guard these native invariants.
The compiler and installed smoke implementation are unchanged from
`2ef6588b5`. The exact-revision receipts above establish the tested source
and workflow; future CI-only changes are separately qualified by their
own workflow runs and must not be described as having run on the earlier
measurement's SHA.

### Follow-up CI-routing qualification

The subsequent CI-routing/evidence-only revision
`620bdde7ed15ed1831cfe36bc52c5e167fc924c5` again passed
[all staged release targets and archive checksums](https://github.com/snowdamiz/mesh-lang/actions/runs/46578057740),
including the [42-artifact exchange](https://github.com/snowdamiz/mesh-lang/actions/runs/46578057740/job/142415206265).
It also passed its [compatibility](https://github.com/snowdamiz/mesh-lang/actions/runs/46578066219)
and [performance](https://github.com/snowdamiz/mesh-lang/actions/runs/46578066132)
workflows. Its
[authoritative workflow](https://github.com/snowdamiz/mesh-lang/actions/runs/46578066236)
passed native CLI, native core, formal/reference, preservation, workspace,
and the broad compiler E2E suites. The split E2E shard subsequently failed
the separate durable Jobs PostgreSQL runner test
`postgres_runner_executes_schedules_and_settles_renewed_timed_out_and_cancelled_attempts`:
the stop report counted three finished attempts instead of the expected
four. This unchanged runtime test had passed the full `2ef6588b5` gate.
The failure is retained, not waived or attributed to a verified native
checker defect; the split workflow is not an all-green authoritative
receipt.

Upstream PR #62 (`15c8ee8f5`) further optimizes CI routing. The integration
keeps both ordinary workspace shards checker-free and retains the
pinned native-reference/formal and trusted inventory lanes for all
non-tooling compiler changes (including unknown paths), all main compiler
changes and manual qualification. Only the newly classified pure tooling
PRs and the dedicated Jobs nightly skip these duplicate proof lanes.
The classifier regressions explicitly require proof-core, compiler
verification, formal-assurance and release-smoke changes to select deep
coverage. Local workflow routing, whitespace-base, Jobs command contract
and tooling dependency-closure checks passed. No verifier source,
release workflow, installed smoke or proof artifact changes are made
by this routing integration. The complete final branch workflow must
verify the routing and unchanged runtime tests again.

## Assurance boundary

The reviewed native evidence checkers, formal specifications and reference
oracles address different obligations. See the [preview guide](preview.md)
for the exact `native_checked` and `native_second_checker` meanings.
Four Lean developments mechanically establish semantic properties of
abstract scalar, first-order, list and dependent judgments. They do not
establish executable Rust correspondence or correctness of compiler model
extraction. Independent checker acceptance is of the same artifact and
model, and is not an independent proof of shared extraction or translation.
