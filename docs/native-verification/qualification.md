# Native verification qualification ledger

This ledger distinguishes an implemented native preview, observed parity,
independent and formal assurance, and a production/default rollout. A
successful proof check concerns the admitted typed model, not arbitrary
native execution. The reference path remains available and is the default
until the applicable acceptance gates in the [plan](../native-verification-plan.md)
are satisfied.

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

## Hosted qualification

The hosted candidate is developed in [draft PR #58](https://github.com/snowdamiz/mesh-lang/pull/58).
The first exact candidate hosted run exposed a macOS debug-stack overflow
in the first-order checker at the deterministic depth boundary. The
[stack-safe evidence review](stack-safe-evidence-review.md) documents the
subsequent heap-backed continuation implementation and its relationship to
the original judgments. The failure requires fresh hosted qualification;
raising Rust test-thread stack size is not a substitute for fixing retained
recursive checker frames.

Hosted release qualification is installer-only, never release publication.
The release gate must check all six targets and byte-for-byte exchange of
native artifacts, with network isolation on Linux. Local runs with missing
checker paths do not establish network isolation or a hosted platform pass.

## Assurance boundary

The reviewed native evidence checkers, formal specifications and reference
oracles address different obligations. See the [preview guide](preview.md)
for the exact `native_checked` and `native_second_checker` meanings.
Four Lean developments mechanically establish semantic properties of
abstract scalar, first-order, list and dependent judgments. They do not
establish executable Rust correspondence or correctness of compiler model
extraction. Independent checker acceptance is of the same artifact and
model, and is not an independent proof of shared extraction or translation.
