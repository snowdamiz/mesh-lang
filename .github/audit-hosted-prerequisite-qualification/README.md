# Hosted prerequisite qualification — current bff5

Supplemental, ordinary-only CI carrier; not a product change, integration
branch, or replacement for required checks. The sole carrier parent is
`bff5fc60ada7400c46da8dc996a519f8d8e90e94`. The only workflow trigger is a
push to `audit/ci-hosted-prerequisite-qualification-bff5`. Do not merge this
branch or use it to publish either candidate. Publication and execution are
coordinator-only after independent source review.

## Fixed lanes

| Lane | Reviewed candidate / tree | Ordered candidate parents |
| --- | --- | --- |
| fun2 (#96) | `b23b029a20aa72b592f3bdfca853f99c44d02376` / `7edf7b139ac6d6c8cfc96925a22fe8e638dd4f41` | `45c3206f5c599b664e673147c072ff4dad572ff1`, exact bff5 |
| actor4 (#108) | `b7e4ffe5166859f1b7887a4288a930a886b61b86` / `7a15186be162390ec06b2f91d5cc7ea8ef192011` | `2a6000795537b7e09668feae6bc9379e416b7f06`, exact bff5 |
| Shared comparator (built independently on each runner) | `bff5fc60ada7400c46da8dc996a519f8d8e90e94` / `b658b4e495e5ecaa5ab8391ad6a7dd1822ca65b1` | `0204b87bcc5a20060b70b1928ac3857804bbf40e`, `078ccd494bf8c1ca96d88ee0ef41c2b2992055d9` |

Two independent Ubuntu 24.04 runners, no cross-runner artifacts or shared
build cache, no services, no dispatch parameters. Each runner checks
candidate and comparator commit, tree, ordered parents, clean checkout and
lockfile hash before Cargo operations. The carrier SHA must match the event
and its sole parent must match bff5. All checkouts omit persisted credentials;
the workflow has contents-read permission only.

The direct Rust 1.99.0 toolchain and its expected rustc commit/host, Cargo
version, and the checksum-verified Linux LLVM 21.1.8 bundle follow reviewed
carrier `283f5030`. Each side gets a private target. Only the locked target
dependency fetch is online. Builds and exact tests are locked and offline;
the private Cargo guard also enforces these flags on the test helper's
standalone runtime refresh. The combined build is followed by a runtime-only
build. SHA-256 attestations preserve the compiler and the matching standalone
runtime archives (read-only, with explicit `MESH_RT_LIB_PATH` and
`MESH_TEST_RT_LIB_PATH` for that side only). The base target is retired before
building the candidate. The test compiler is checked before and after each
named test, and both source identities and pinned tuples are rechecked at
the end.

## Restricted planned gates

| Lane | Named exact tests | Positive CLI check/build/execute at O0 and O2 | Matched healthy O0 |
| --- | ---: | ---: | --- |
| fun2 | 14 (10 common + 4 grouped dispatch) | 9 fixtures, 18 observations | typed-local, three pairs |
| actor4 | 17 (10 common + 7 healthy actor owners) | 9 fixtures, 18 observations | productive channel, three pairs |

`common.tsv` contains the three checker-free Boot selectors, five positive
integrated binder owner selectors, simple optimization-level control and
SC5. The two lane manifests add only current affected ordinary owner tests.
A named test must produce exactly one named passing test, with no failed or
ignored tests. No broad test enumeration, workspace, or proof suite is run.

The finite CLI fixtures and literal stdout oracles come from the prior
ordinary-positive `live-7fe` receipts except:

- `valid-binders`: only the valid, successful portion of #92's combined
  E2E test, without any rejected inputs (reviewed oracle).
- `callable-binders`: a fresh ordinary #96/#92 composition; distinct
  clause binders, a nested callable binder, and a wildcard, with an
  independently computed arithmetic oracle. This is candidate-only.

The actor fixture set contains a finite callback with a live main, sleep,
typed delayed message, successful channel round trip, ordinary job,
service call/cast/reply, finite service-timer coordination, valid binders
and ordinary short circuit. No actor shutdown classifier or failure probe
is selected. A healthy comparator uses the same source and expected output
on both sides. After successful positive observations, fresh O0 matched
observations are ordered base/candidate, candidate/base, base/candidate.
The exact source hash, stdout, empty executable stderr, status and wall
times are retained for every invocation. SC5 has its own repository budget;
matched observations are completion comparisons, not a speed ranking.

## Evidence boundary and missing gates

Source reviews and prior 7fe receipts are selection/provenance only. The
historical hosted successes on the first parents do not qualify either
candidate or the new comparator. At carrier preparation, no retained
authoritative named success logs with verified identical current candidate
tree were present for #96/#108 in the coordinator's current receipts or
collected-hosted-gates. The following mapped selectors remain external
current-tree evidence obligations, not reruns in this carrier:

| Package/target | Exact selector | Reason |
| --- | --- | --- |
| mesh-typeck / edge_cases | duplicate_clause_and_closure_parameters_are_rejected | #92 combined diagnostic regression; only valid binder controls selected |
| meshc / e2e_language_fixes | duplicate_parameters_are_rejected_across_clauses_and_closures | #92 combined diagnostic regression; only valid part extracted |
| meshc / e2e_codegen_edges | short_circuit_return_break_and_continue_only_when_taken | historical failing-path scope excluded; ordinary short circuit only |
| meshc / e2e_codegen_edges | short_circuit_skips_diverging_rhs | historical failing-path scope excluded; ordinary short circuit only |

For #96, the two combined callable regressions
`mir::lower::tests::local_callable_preserves_lexical_identity_over_trait_and_global_dispatch`
and `local_callable_shadows_trait_methods_and_preserves_lexical_resolution`
are omitted (prior reproducer inputs). Fresh/retained ordinary positive
callable behavior does not stand in for those exact selectors. For #108, the three mapped added selectors
`apply_after_runs_while_actor_sleep_keeps_program_alive`,
`apply_after_runs_while_channel_recv_keeps_program_alive`, and
`apply_after_runs_while_job_sleep_keeps_program_alive` in
`meshc/e2e_language_fixes` remain external named-log obligations: this
carrier does not replay the original lifecycle/timing regression paths.
Only the selected healthy finite owners are repeated; prior service
reply-isolation, actor shutdown/failure and abnormal-path controls receive
no current execution credit. Broader historical count and qualification
remain separate. Current required checks, named identities not proven in
this carrier, the separate dependent F-COL-2/F-ACTOR-2 combined gates, and
post-merge qualification must be reconciled by the coordinator. This
carrier does not qualify the dependent integrations.

## Review the hosted evidence

On coordinator-authorized publication, select the exact reviewed carrier
commit/run, and verify the two attempt-specific individual job artifacts
rather than a workflow aggregate. The source checkouts are content-addressed
to the fixed SHAs; if any source is unavailable, do not substitute a moving
ref. Inspect each `run.json`, `named-planned.tsv`, `cli-planned.tsv`,
`results.tsv`, before/after identities, profile SHA-256 records, and
per-gate command/stdout/stderr. The `cli/` evidence includes the fixture,
expected stdout, input hash and explicit runtime profile, with distinct
portable artifact names. Confirm the three interleaved pairs per lane and
`qualification.txt` only after all planned gates and cleanup pass. Failed,
canceled, missing or unexecuted gates remain unqualified.

No CI was dispatched or run in preparing this source; no local compiler
or package build/test was performed.
