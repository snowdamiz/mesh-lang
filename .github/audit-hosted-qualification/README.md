# One-shot hosted language-correctness carrier

This branch is supplemental evidence, not a change to the product or to its
required workflows. Its only trigger is a push to
`audit/ci-hosted-qualification-bff5`. Do not merge it into main or the source
branches. The carrier must have sole parent
`bff5fc60ada7400c46da8dc996a519f8d8e90e94`.

## Source publication (coordinator only)

After independent review of this carrier, check that the following remote
refs are absent or already equal to their listed SHA. Stop on a conflicting
ref; do not force-push. Push the three reviewed source objects first, then the
carrier. These source refs are reachability anchors, not PRs or integration
branches. The comparator is the already published exact historical main
commit, not the moving main branch.

```sh
git push origin 14f5575e144f2581d46da5c7a51fa58097b99151:refs/heads/audit/ci-source-f-col-3-14f5575e
git push origin cf86500e150a1bb4bc88cca41a289a452bbb9395:refs/heads/audit/ci-source-lsp-step3-cf86500e
git push origin e38d99acdb5c8533b4c9e9778dc7e8409a4f9562:refs/heads/audit/ci-source-lsp-combined-e38d99ac
git ls-remote origin refs/heads/audit/ci-source-f-col-3-14f5575e refs/heads/audit/ci-source-lsp-step3-cf86500e refs/heads/audit/ci-source-lsp-combined-e38d99ac
# After checking the three advertised refs against the exact SHAs above:
git push origin refs/heads/audit/ci-hosted-qualification-bff5:refs/heads/audit/ci-hosted-qualification-bff5
```

Use the branch's reviewed carrier SHA to select the run (not the latest
unrelated run); the carrier must be at that SHA when publishing. A source ref
moving before checkout causes a hard failure before any Cargo command.
Carrier and source checkouts are separate, use read-only contents permission,
and do not persist credentials. There are no dispatch inputs, schedules,
services, deployment actions, or cache writes.

## Gate mapping

Five matrix lanes use separate Ubuntu 24.04 runners, with at most two lanes
active. Cargo runs are serial within each lane and bounded to four build jobs;
a clean private target and Cargo home are used per runner. Only dependency
fetches are online; planned Cargo work is locked/offline. The comparator
builds the revisions separately and retires each large target after copying
its authenticated compiler/runtime tuple, before the next build. Native
compiler jobs use the repository's pinned, checksum-verified LLVM 21.1.8
Linux bundle and Rust 1.99.0. Checker-free preflight fails rather than silently
falling back to an external checker.

| Lane | Exact source | Planned supplemental qualification |
| --- | --- | --- |
| col-current | `14f5575e144f2581d46da5c7a51fa58097b99151` | Combined locked build, runtime-only profile, source-version/hash attestation, Boot3, ordinary collection-source owner, candidate-only fresh wrapping/empty/negative/closure controls at O0 and O2, SC5 |
| col-matched | candidate above and `bff5fc60ada7400c46da8dc996a519f8d8e90e94` | Two separate authenticated builds and immutable runtime tuples; one healthy bounded source, alternating parent/candidate, candidate/parent, parent/candidate; six fresh O0 check/build/execute observations and strict stdout/stderr match |
| step3-owners | `cf86500e150a1bb4bc88cca41a289a452bbb9395` | 45 of 67 approved commands: 41 exact package/LSP tests plus formatting, tooling dependency check, dependency tree exclusion, no-default diagnostics check |
| step3-compiler | same Step 3 commit | Other 22 of 67: 19 exact compiler/stdio/Boot3/SC5 tests plus exact build, identity and final identity; supplemental runtime-only pinning; seven actual UTF-8 stdio traces and empty paired server stderr |
| combined | `e38d99acdb5c8533b4c9e9778dc7e8409a4f9562` | Full 29 wire + 10 bundle prior owner selector/feature parity, plus recommended local manifest-routing control = 40 exact tests |

The Step 3 manifest is byte-identical to its reviewed
`deep-publication/step3/planned-gates.tsv` (SHA-256
`e27cfef1caffbf499b8beca0dbaca121afb6560b390112c78339bc83be6cf3fe`).
The compiler lane runs build and identity before any compiler tests; the
other subset retains ledger order. The two independent subsets must have a
disjoint, complete 67-row union, with 60 actual named one-test passes.
The combined manifest preserves the exact selector, package, target and
feature setting from both parent execution ledgers and adds the optional
manifest anchor. Parent execution receipts are not credited to either new
LSP commit.

### Reused #100 hosted evidence

The coordinator's `F-COL-3/current-bff5/hosted/REPORT.md`, checkout identity,
and selected logs prove that PR #100's required checks executed on GitHub's
PR merge commit `2555369a077bb30e718f9b6829c72dad27605b00`, with parents
`bff5fc60ada7400c46da8dc996a519f8d8e90e94` and
`14f5575e144f2581d46da5c7a51fa58097b99151` and tree
`3f7722c52ceaabc1a3b01b12997eb034f6028085` (equal to the reviewed
candidate). This is exact-source-tree evidence, not exact-checkout-commit
evidence.

| Required-check evidence | Run/job; actual selected tests |
| --- | --- |
| Authoritative workspace | 47672411537 / 146154416075: `duplicate_clause_and_closure_parameters_are_rejected` |
| Authoritative e2e-proof | 47672411537 / 146154416093: `e2e_iter_sum_wrap`, `e2e_iter_terminals`, `iterators_carry_their_element_types`, `duplicate_parameters_are_rejected_across_clauses_and_closures` |
| Native verification core | 47672411537 / 146154416157: `fixed_scalar_examples` |
| Native verification CLI | 47672411537 / 146154416037: `native_scalar_model_matches_compiled_machine_arithmetic`, `native_scalar_laws_and_every_reported_witness_agree_with_compiled_results` |
| Compatibility | 47672411503: all six individual target jobs SUCCESS |
| Performance suite smoke | 47672411545 / 146155021097: SUCCESS |

The five affected owner regressions above are already covered by actual logs
on the identical candidate tree; they are not repeated in the carrier.
Boot3 is repeated at the exact candidate SHA alongside the independently
attested compiler/runtime profiles. SC5 is an explicit exact named gate,
not inferred from generic smoke. The fresh wrapping source is candidate
only; the historical failing parent input and historical wrap regression
fixture are not replayed by the carrier. No new negative/rejection probes,
stress suites, malformed proof/protocol/path tests, unfiltered owner suites,
or security-oriented checks are added. The known matched safe source has an
independent expected output of three lines, 51. Timings are ordinary bounded
completion observations, not a released speedup claim.

## Evidence and disposition

The coordinator can identify and inspect the run with:

```sh
carrier_sha=$(git rev-parse refs/heads/audit/ci-hosted-qualification-bff5)
gh run list --workflow audit-hosted-qualification.yml --branch audit/ci-hosted-qualification-bff5 --commit "$carrier_sha"
# Set run_id to the listed exact carrier push run after checking its head SHA.
gh run view "$run_id" --json headSha,event,status,conclusion,jobs,url
gh run download "$run_id" --dir <coordinator-receipt-download-dir>
```

Check the individual matrix jobs, not just the workflow aggregate. Inspect
all five attempt-specific artifacts, their `run.json`, source-before/after
identities, `results.tsv`, exact per-gate command/exit/stdout/stderr, compiler
and runtime profile hashes, and `qualification.txt`. For Step 3, compare
both `planned.tsv` subsets against the unchanged 67-row manifest and confirm
the seven paired stdio logs. For the comparator, compare the six receipts'
input hash, expected/actual stdout and empty stderr; verify both immutable
tuples and exact commit/tree identities. A failed, canceled, missing, or
unexecuted row is not qualified. Do not treat compiler tests from different
SHAs, historical logs or a green aggregate as substitutes.

This carrier is supplemental only; no release, post-merge, full LSP or
deeper-phase admission claim follows from it. Local execution is explicitly
out of scope. Any further integration requires the coordinator's review
and the governing plan's remaining gates.
