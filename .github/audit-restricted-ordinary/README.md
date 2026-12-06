# Restricted ordinary hosted carrier (#98 / #126)

Supplemental CI evidence only. Do not merge this branch into main or either
source branch. The sole carrier parent is
`bff5fc60ada7400c46da8dc996a519f8d8e90e94`. The workflow is triggered only by
a push to `audit/ci-restricted-ordinary-bff5`; it has no dispatch input,
schedule, deployment, shared cache or writable token. Publication and review
belong to the coordinator, not the author of this carrier.

## Exact source selection

Each of four Ubuntu 24.04 jobs checks out the carrier separately from a
fixed source SHA. The two matched jobs also check out the fixed comparator.
The harness requires exact HEAD, tree, ordered original parent IDs, clean
status and unchanged lockfile before/after work; it will not accept a moving
ref or a synthetic PR merge commit in place of the direct candidate.

| Source | HEAD | Tree | Ordered parents |
|---|---|---|---|
| #98 F-PAT-5 | `0f7c5337ccde206f66270ab4ed75a3ce48eb7660` | `a22d259fa52e8f1af02554ecb43d48d5d9f5e38f` | `911131df261e38f17a478107438716d101e5e72d`, `bff5fc60ada7400c46da8dc996a519f8d8e90e94` |
| #126 F-ACTOR-1 | `4da024e5838a0d7de7b657ea22afddf6613142c4` | `961e6ee3abf490e826c1a1be50a84899f40de8ef` | `4b7a1d5e36b9c00c560d8a2c7be803ff8f21a1d1`, `bff5fc60ada7400c46da8dc996a519f8d8e90e94` |
| Comparator | `bff5fc60ada7400c46da8dc996a519f8d8e90e94` | `b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1` | `0204b87bcc5a20060b70b1928ac3857804bbf40e`, `078ccd494bf8c1ca96d88ee0ef41c2b2992055d9` |

The source-review publication receipts identify the existing remote source
branches `fix/f-pat-5-atom-parameter-7ff417ae` and `audit/f-actor-1-51a8bcdb`.
The workflow checks out the immutable SHAs, not those branch names. Before
publication, the coordinator must verify reachability and source/branch
identity; stop on a mismatch rather than update either source branch.

## Planned direct gates (unexecuted)

| Job | Fixed planned evidence |
|---|---|
| `patterns-current` | 10 bounded ordinary slots, 10 combined and standalone build/profile pairs, 30 named Boot tests, 34 other named passes including SC5 and opt control, 22 direct positive source check/build/run observations, 4 checker-only type mismatch diagnostics each in JSON and human format |
| `patterns-matched` | Two separate builds with both profiles; six healthy nested-Atom O0 check/build/run observations (3 parent, 3 candidate); independent `7 0\n` oracle |
| `actors-current` | **HOLD overall**: four explicitly allowed healthy ordinary slots, 12 Boot tests, 18 separate exact named runs including SC5 and opt control, six direct positive actor observations (O0/O2 for basic, messaging and typed PID), six held ordinary matrix slots plus the held owner disposition |
| `actors-matched` | Two separate builds with both profiles; six unaffected scalar O0 check/build/run observations (3 parent, 3 candidate); independent `7\n10\n` oracle; no parent actor execution |

The manifests list actual test names, targets and packages rather than
substring filters. Every exact Cargo invocation must produce one actual
named test pass, zero failures and zero ignored tests. No zero-selection
credit. The same Boot3 selectors run in each admitted slot, not once with
multiplied credit. Named subsets and direct programs have separate counts.
The extra `11` rows are supplementary owner/control selectors, not another
Boot slot.

### #98 ordinary pattern slots

The ten-slot plan follows the prior safe ordinary positive receipt
`F-PAT-5/live-7fe-r2/REPORT.md` and its exact safe source and diagnostic
oracles. It reuses source bytes, not any executable, profile or pass result.
The direct check-only diagnostics are three ordinary Atom-vs-Int annotations
and one case scrutinee/pattern mismatch, requiring exit 1, one E0001 and
the expected primary file and line/column in both formats, with the
offending `:ready` byte span in JSON. They never build or execute a native
program. Some prior slots deliberately use the same source bytes in
separately created projects at different times or
optimization levels. All 22 direct programs have independent saved stdout,
zero exit and empty executable stderr.

| Slot | Ordinary scope |
|---|---|
| 01–02 | Named and bare parameter dispatch at O0, each prior slot reconstructed |
| 03 | Nested Atom and ordinary case patterns |
| 04 | Four checker-only type mismatch diagnostics |
| 05 | Named, bare, parenthesized and annotated dispatch at O2 |
| 06 | Parenthesized and later-clause controls |
| 07 | Annotated fixture O0 and O2 |
| 08 | Five parser and five typeck exact owners |
| 09 | Four ordinary closure/multi-clause/identifier compatibility sources |
| 10 | Separate projects at O0/O2 and healthy Atom/Bool composition |
| 11 (supplement) | 18 prior language/legacy/codegen tests, both #92 ordinary named binder diagnostic regressions, map binder and short-circuit controls, optimization levels, SC5 |

Historical PostgreSQL evidence is outside the carrier. There is no PG
service, test selection, investigation, replay or waiver in this branch.

### #126 restricted ordinary scope

Only published, finite positive basic, messaging and typed-PID actor
fixtures are executed. Their scheduler-dependent line order may vary; the
full stdout line multiset must match exactly (including duplicates and
newlines), with empty stderr and successful exit. No actor-specific
comparator runs on the parent. The matching scalar source is the unchanged
committed `tests/e2e/functions.mpl` in both checkouts.

The previous ordinary matrix slots 02, 04, 06 and 10 are admitted; 01, 03,
05, 07 and 09 are **HOLD** because cleanup-specific gates are not selected.
Slot 08 is **HOLD** because the previous arguments fixture includes an
explicit scheduling wait. No substitute is credited to those held slots.
The supplemental cleanup owner and any controls not clearly within this
scope are also **HOLD** (`actor-holds.tsv`). These omissions deliberately
prevent complete F-ACTOR-1 qualification. No targeted cleanup fixture,
incident path, unsafe or abnormal behavior, stress, specialized failure
probe or broad actor/runtime suite is selected or exported. If an unexpected
actor-lane outcome occurs, stop without retaining its detailed command
output. No diagnostic retry.

Even if all selected #126 current observations pass, `actors-current`
records a HOLD disposition and exits nonzero intentionally. Do not interpret
that expected job state as a pass or as observed abnormal behavior; inspect
its completed count and HOLD receipt separately. A missing or prematurely
failed receipt is not a completed selected-control run.

## Toolchain and provenance

This follows the corrected `283f5030` hosted carrier pattern. It installs
Rust 1.99.0 and uses its direct cargo/rustc/rustfmt binaries, checking the
rustc commit and host and Cargo version. LLVM 21.1.8 is the fixed Linux x64
archive whose SHA-256 is pinned in the workflow from `versions.env` at bff5.
Each runner uses private Cargo home, target and temporary projects. Only
`cargo fetch --locked --target x86_64-unknown-linux-gnu` is online; ordinary
builds/tests use exact `--locked --offline`. The existing test helper's
nested runtime build is routed through a fixed wrapper that permits only
that known command and adds the same locked/offline flags. No checker
binaries or override paths are admitted.

For each admitted slot, record the combined build profile and then build the
standalone runtime profile in the same target directory, reused across current
slots (not cold rebuilds). The compiler hash and lockfile agree between
profiles; subsequent builds must match their own prior profile (not unlike
profiles). The first source-matching compiler and standalone runtime pair
are copied to read-only pins and checked before/after each slot. Both
runtime overrides explicitly reference the standalone pins for all CLI and
exact E2E tests; final target artifacts must agree with the standalone
profile. Source-version script checks the pinned and target compiler. Each
matched job builds its two sides separately, keeps only their pinned tuples
and removes each large target before building the next side. The matched
order is parent/candidate, candidate/parent, parent/candidate, same literal
source bytes and expected output on each side. Each observation has one
fresh project shared by check, build and execution, each with its own
subprocess wall duration. These are bounded completion observations, not a
speedup or performance release claim.

## Standard hosted evidence is separate

The coordinator's `hosted-qualification-carrier/gate-map/{candidates,named-tests}.tsv`
records no retained exact terminal current snapshot for these two heads;
the named rows are pending in that map. Historical source review and prior
ordinary positive receipts supply coverage design only. Existing standard
hosted results, if collected independently by the coordinator, must identify
the workflow attempt, actual individual jobs and actual selected tests, and
prove the PR merge commit's parents and tree match the fixed candidate.
That is current-tree evidence, not the direct exact-SHA evidence this
carrier is intended to produce. Do not re-credit historical output or infer
individual test passes from a green aggregate. The carrier does not change
or replace any authoritative required checks, initiate standard broad
checks manually, or waive a missing/out-of-scope gate.

## Receipt review

After independent source review and coordinator-authorized publication,
identify the run by its exact carrier push SHA. Download only the four
attempt-specific `ordinary-*` receipts. Check `run.json`, exact source and
comparator identity before/after, manifest counts, per-command exit/name
and duration, `ordinary-slots.tsv`, `counts.json`, immutable matched
profile hashes and runtime override paths, exact safe input/oracle bytes,
and `qualification.txt` against the planned rows above. The matched jobs
must have exactly three observations per side, with no mismatched output.
Do not treat missing or aborted commands, a green subset, or the intentional
actor HOLD as full qualification. No generated executables, runtime
archives, build targets, full worktree or caches are uploaded.

This carrier was authored by static source/receipt inspection only; its
workflow, builds, tests and timing observations have not run. It is neither
release evidence nor merge or postmerge admission.
