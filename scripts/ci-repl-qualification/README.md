# Hosted ordinary REPL qualification (temporary carrier)

This branch is a CI carrier, not a product change or a replacement for the
required PR checks. It pins all three source checkouts independently of the
carrier's own Git identity:

| Role | Commit | Tree |
| --- | --- | --- |
| Base | `bff5fc60ada7400c46da8dc996a519f8d8e90e94` | `b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1` |
| #116 | `e1c5e642bdb1c5a09cbd35d9c3107238afbc2bbd` | `05f8d8f5eed5f329e1727aff8232100ce8ff19c1` |
| #118 | `03a7c911665c1cbd0dff35fc314ee9bf189a8bf3` | `73a1a0a31fd43fbde60381e42d8124d6aa8c1ec7` |

The workflow fires only on a push to
`audit/ci-repl-qualification-bff5`. A coordinator must first independently
review this branch and confirm that the exact commits are fetchable in the
repository. Only the coordinator should publish it after authorizing the
hosted execution. Do not open a PR of this branch, merge it to main, or
run the driver locally. There are no dispatch inputs or schedules.

## Scope and receipts

- **#116 first:** current ordinary affected gates in the F-F10-REPL-1
  current-bff5 source review: locked three-package build, exact CLI/source and
  archive identities, formatting, four focused direct/load/call sessions,
  Boot3, exact lowering/mono and REPL owners, ordinary E2E REPL owners,
  integrated #91/#92 controls, SC5, app O0/O2 and matched healthy controls.
- **#118 second:** all ten source-reviewed live-7fe lanes, each performing
  its own locked combined build, source identity, ordinary stdin session,
  three exact Boot tests, standalone archive restoration and identity,
  and formatting. No credit for the old partial run. Then exact positive
  declaration and neighboring owner tests, ordinary #92 diagnostics and
  subsequent valid definitions, SC5, final combined restoration, O0/O2
  applications and three interleaved healthy REPL/O0 pairs.
- Both runners build an exact base comparator, retain and hash only its CLI and
  two runtime archives, then delete that job-owned heavy parent target before
  building the candidate. Each job has its own runner and scratch. Identical
  archive hashes are required only within each source/feature profile; the
  parent and candidate are not expected to be byte-identical. Each compared
  application uses explicit runtime archive paths for its own role.
- The historical source-reviewed healthy inputs are in `fixtures.py`:
  F-F10-REPL-1/live-5049/lanes-runner-revised.py.txt,
  F-F10-REPL-1/live-5049/oracle-revised.py.txt (exact semantic stdout), and
  F-F10-REPL-2/live-7fe/harness.py.txt (only ordinary fixture definitions and
  expectations, not their executors). The prior #118 exact ten lanes are
  retained byte-for-byte in content; their historical suite does not contain
  a separately executed service/supervisor declaration lane. The existing
  safe declaration classification owner supplements service classification.
  Added ordinary #92 diagnostics and healthy multi-clause/closure/control
  session compose the exact current source owner syntax with reviewed
  ordinary fixture syntax to cover the incoming base.
- Only fixed exact test selectors are executed. No wildcard tests or full
  broad REPL/codegen/proof suites; exclude intentionally panicking/diverging
  RHS panic fixtures, actor failure, wide-actor/runtime-risk, stress, GC,
  security, vulnerability and historical risky-failure replay. The ordinary
  return/break/continue successful control is selected for #116. No crafted
  proof artifacts, no external checker setup. This is ordinary qualification,
  not a waiver of out-of-scope authoritative checks.

The Linux setup mirrors `authoritative-verification.yml`: Ubuntu 24.04,
LLVM 21.1.8 X64 with the existing read-only cache and repo linker wrapper,
the repository-pinned archive SHA-256 on cache miss, Rust 1.99.0 and rustfmt,
line-table debug profiles. Exact resolved versions,
profile configuration, and LLVM executable hashes are recorded. Cargo target
caches are not shared or saved. Cargo fetch is locked and subsequent builds
and tests are offline (including test-support runtime refreshes). The runner
requires 8 GiB free after setup and protects a 2 GiB floor; these are hosted
runner resource guards, not replacements for the historical local 85/65 GiB
admission policy. A resource stop is a HOLD and never a lane PASS.

Download each job's artifact, named
`pr116-ordinary-e1c5e642-ATTEMPT` or
`pr118-ordinary-03a7c911-ATTEMPT`. On a trusted review machine inspect
`SHA256SUMS`, `setup/recipe.json`, the source-version and identity receipts,
each command's exact argv/config/output hashes/exit and lane/test receipts.
Require the job to succeed and `PASS.json` to match its exact source and all
counts. A missing PASS, incomplete upload, timeout, cancellation, source or
archive drift, unexpected test count or transcript mismatch is not a pass.
There is no measured-performance inference from matched wall durations.
The ordinary SC5 test's existing bound is unchanged.

#116 requires a subsequent actual merge into main before #119 can use the
new hosted REPL wiring. Neither this carrier nor its results authorize a
merge, prove full PR check rollups, or transfer results to a successor head.
