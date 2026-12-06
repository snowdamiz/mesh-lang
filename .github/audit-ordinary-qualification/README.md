# Ordinary qualification carrier (current bff5)

This is an isolated, **supplemental** GitHub Actions carrier. Do not merge it
into a product branch. It runs only on a push to
`audit/ci-ordinary-qualification-bff5-r3`, whose reviewed commit must have
`bff5fc60ada7400c46da8dc996a519f8d8e90e94` as its sole parent. There are no
dispatch inputs, pull-request triggers, schedules, cache writes, deployment
jobs, or external checker installations.

## Publication and refresh

The coordinator must independently review the carrier and make all fourteen
exact candidate commits reachable on GitHub before publishing the carrier.
Use normal non-force publication or non-conflicting source anchors, and verify
every advertised SHA first. The workflow checks out by literal commit SHA,
never a moving source branch. It independently compares the candidate and
comparator commit, tree, ordered parents, clean tracked/untracked state, and
lockfile before and after use. A mismatch stops before Cargo.

- `revisions.json`: fixed current comparator and candidate identities, with
  PR numbers and finding IDs. Update this file and the literal workflow
  matrix/branch together only after a successor source review.
- `gates.json`: separately maintained exact named owner selectors, source
  projects with independent expected stdout or ordinary diagnostic oracles,
  matched healthy projects, and deliberate holds. Review every changed
  selector and fixture at the new exact head. Do not import a mixed-scope
  historical command ledger.
- `run.py`: typed selector, identity, mode, diagnostic, and project schema;
  all executable argv are constructed in code. No free-form commands or
  shell strings from either manifest.

The runner is GitHub-hosted Linux only. Each PR has its own disposable Ubuntu
24.04 runner, with max two in parallel. Rust 1.99.0 is installed directly and
its full commit hash, release and host asserted; LLVM 21.1.8 is installed
from the pinned checksum-verified archive. Both revisions have private targets,
share only that runner's private dependency-download cache, and use locked
fetch and locked/offline build/test/check commands. Formatting uses offline
Cargo with no dependency build. The scoped E2E helper's nested Cargo runtime
build is constrained to its known two-package invocation with locked/offline
flags added.

Combined and standalone runtime graphs are measured separately; both sides'
direct native and E2E work explicitly uses the immutable standalone archive
pair and compiler identity. Standalone repeat and combined restore are
compared to their *own* profile on each revision, not across unlike graphs.
The base target is retired before the candidate build; candidate target is
retired after its source gates. Named tests use default libtest capture,
`--exact --test-threads=1`, and require the actual unique full test name and
one pass, zero failed/ignored/measured. No `--nocapture` ambiguity.

Each candidate runs one fresh checker-free Boot3, focused named owners and
ordinary integrated positive/typechecking controls, SC5, targeted O0/O2 work
with independent exact stdout, and check-only ordinary diagnostics. Job and
Timer callback projects are compile-only. The base sees **only** the reviewed
healthy matched project (three interleaved pairs, base/candidate,
candidate/base, base/candidate). No failing candidate input is replayed on
the base. Expected native output must match exactly with no executable stderr.
Matched elapsed check/build/run times are descriptive observations, not a
speedup claim. Reference proof qualification is outside this scope.

No unfiltered owner suite, unsafe, GC, stress, non-returning callback
execution, historical incident, security, crafted proof artifact, or
vulnerability test is scheduled here. Pure MIR owner models for #102 do not
execute a native non-returning program. #113 runs only prior healthy startup
oracles in normal local and imported forms, not failure or shutdown cases.
The mixed rejected-build #92 E2E and other held selections are not silently
substituted or credited. See each plan's holds. PRs #96, #108, #126 and all
other out-of-scope rows are absent.

## Evidence and disposition

Every attempt retains its own PR artifact: run and source identity JSON,
checked toolchain versions and LLVM archive checksum, host/CPU/memory/disk,
profile hashes and explicit runtime paths, the frozen manifests, named
actual-count ledger, per-gate argv/exit/time/stdout/stderr, and independent
project sources, input and executable hashes, and expected stdout. A
qualification marker is written only after all scheduled gates and identity
checks succeed. Missing, canceled, failed or unexecuted rows are not passes.

This is the **affected current-base refresh**, not a repetition of the
historical 10-lane/30-Boot qualification and not a replacement for mandatory
exact-tree authoritative workspace, E2E, native/reference, compatibility,
docs or performance checks and independent post-merge qualification. Retain
any already established exact-tree named log evidence separately; historical
heads, bare aggregate job success, and source reviews do not establish actual
current execution. A full matrix, held rows, or release admission remains
separately pending where required by the governing plan. The coordinator
alone publishes, dispatches, monitors, and dispositions the result.
