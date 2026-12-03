# Source-bound adjacent-divmod artifact: held replay prerequisite

Historical initial candidate; rejected by protected source review. See
[the source-identity successor](adjacent-source-bound-artifact-source-identity.md)
for the correction and current held scope.

## Authority and scope

Direct parent `78b42a417a0c4134b9fe099861f8a329208a3561`, tree
`cf5d63d9c24c45fc7bb7f414e11fbdd577247763`. Ordinary run `47036018910`,
attempt 1, terminal PASS (15 success, one expected skip), both compiler
lanes 304 passed / four ignored. The independently audited report is
`~/.local/state/t3-pstack/audits/mesh-run47036018910-attempt1-terminal/AUDIT.md`,
SHA256 `225e994e0cb83c714de5c952626c8b247496d1213ae9feeb66e832e2c9e7340b`.
All 82 manifest entries were locally rehashed, without a new hosted run.
That parent executed the authentic all-signed `round_up` source-derived
checkpoint and fresh checked-model replay, including semantic mutations.
Its bound requirement is `ba590c8c70b21a9898c68b3491c3c421027bc6274feabf0d9c15b8270c890fb0`.
It did not publish checkpoint artifact bytes or change ordinary admission.

This unit adds an explicit, positive-only artifact and actual replay dispatch,
not an ordinary verification route. The public core issuance API uses the
original DAG and existing adjacent-divmod proof and independent checker. The
compiler regenerates the exact checked source obligation for project replay.
Compiler issuance via that extractor and the existing artifact writer is
staged in tests, not a new CLI issuance option. Compiler execution remains
required. The ordinary checker-free and reference verification decisions,
resource arbitration, and verdict handling are unchanged; a future ordinary
issuance route must independently qualify this prerequisite and address the
reference solver's existing failure/timeout without turning it into success.
Historical native V0002, reference V0203 and authentic assess V0002/no-proof
controls retain their original scope. No law or premise becomes admitted.

## Wire and check boundaries

- Distinct `mesh-native-adjacent-divmod-replay` format, artifact version 1.
  Model, scalar semantics and checkpoint versions are enforced separately;
  all existing scalar, proof, list and dependent formats are unchanged.
- Mandatory exact requirement, full original scalar model, two-root binding
  trace, checked-source digest, obligation digest and checkpoint evidence.
  Existing model/trace validation and canonical scalar obligation identity
  are reused. SHA256 domain `mesh-native-adjacent-divmod-obligation-v1\0`
  binds LE artifact/model/semantics/checkpoint versions, fixed 64-byte
  lowercase scalar identity and fixed 32-byte source identity.
- Decode rejects over 64 MiB before deserialization, requires byte-exact
  canonical serialization, validates identity and checks evidence. Issuance
  runs both the primary and independent validators and checks the artifact
  size. Nested bounds are the existing scalar and checkpoint bounds. The
  original adjacent arithmetic derivation is shared by the validators; the
  reduced BDD evidence has a separate independent checker. This is not two
  independent mathematical derivations of the quotient lemma.
- Detached replay establishes the stated mathematical model, not source
  authority. The producer-supplied source digest alone authenticates nothing.
  Standalone `--verdict` and compiler `replay --verdict` run the second
  checker; detached results say `project_match=not_checked`.
- Project replay regenerates the requirement, original DAG, binding trace
  and exact source identity from the checked project, not the artifact's
  asserted model. The dedicated replay arm cannot fall through to another
  decision route. The current scope is direct automatic Int/Bool scalar
  roots without context, premises, authored proof or helper frames. It
  verifies checked owner, unique symbol, registry, checked signature and
  exact MIR declaration source/span correspondence on both roots. It uses
  the existing partial scalar extractor, including `erases_evaluation`.
- `mesh-checked-adjacent-source-v1\0` hashes length-framed checked owner
  name, declaration relative path, full checked owner module bytes, law
  relative path and exact checked law parse text, followed by LE declaration
  and law location coordinates. The total framed text payload is bounded
  by the existing artifact size limit. This is the selected source binding,
  not a claim that every project file or every unselected law byte is bound.
  No absolute checkout location or fixture name participates. There is no
  inferred source authority for helper frames.

## Controls

Executed locally, locked offline, with the dependency-light core package:

1. `canonical_bound_adjacent_artifact_and_both_validators`
2. `fresh_identity_and_corrupted_evidence_fail_closed`
3. `issuance_refuses_non_equivalence_undefinedness_and_invalid_bindings`
4. `adjacent_wire_rejects_over_limit_before_parsing`
5. `standalone_cli_reports_detached_identity_and_actual_independent_verdict`

The fifth control executes the actual `mesh-proof-replay` binary, with and
without the second checker, and rejects a corrupted source-digest identity.
Certificate corruption was tested through the core APIs in the second
control, not through the original standalone negative. The local
synthetic artifact is not from authentic Mesh source and is only detached
mathematical evidence. Its exact 1,946,901 bytes are retained in the local
receipt directory as `synthetic-adjacent-standalone.mesh-proof.json`;
obligation `896e0fa81733196333aa2d713ff452e3c5863cf7db49ecae30ccb0fbd6c30d09`,
SHA256 `8535e949e36c01f9da70d9db2f23338b1e83f0caf3875a2ed4e95bd765a6158b`.

Two new compiler tests are source-staged, **not compiled or executed locally**:

- `adjacent_artifact_generic_active_law_uses_actual_project_replay_api`:
  different checked source/law names, public replay API on fresh active-law
  projects with and without independent verdict, changed implementation/law
  rejection and retained eager-division extraction refusal.
- `authentic_round_up_adjacent_artifact_issues_and_replays_fresh_checked_source`:
  exact archive and original requirement, comparison against previously
  qualified checked model/trace, actual artifact writer and loader, fresh
  independently bound pending law via production replay arm, source-only
  identity change and actual result/definedness changes. This pending-law
  test does not promote the law into default verified inventory.

All previous authentic observation tests are an exact 61,216-byte prefix;
all previous contextual-admission test bodies are an exact 143,507-byte
module prefix. Checkpoint implementation, scalar semantics and evidence,
ordinary scalar/reference solvers, fixtures, prior executable integration
suite, workflows, lockfile and existing proof sources are unchanged.

## Local receipt

`target/m17-adjacent-artifact-replay-receipt/` in the exclusive Mesh worktree.
The following are actual local exits 0; no heavyweight compiler or consumer
execution was attempted. Existing cached toolchain 1.100.0, locked offline,
CARGO_BUILD_JOBS=2. Disk checked before bounded test batches (above 12 GiB).

| File | Actual result | SHA256 |
|---|---|---|
| `core-adjacent-receipt.log` | 5 passed, 0 failed or ignored | `e3bd2e26fbecfeabba39e371b887387a8d613adc6f3729e8dd9a713cbd2c65b2` |
| `legacy-replay.log` | 59 passed, 191 filtered | `d8e23f8b0b104f2f6bf53f304086db732dd7f35ee5705c8a1a7df7a79d88bd88` |
| `checkpoint-core.log` | 7 passed, 243 filtered | `488fb50a8e2144033442a38ee3d6613bf89a36d5a7a840bbfe7fb725dd2b4c38` |
| `diagnostics.log` | 20 passed | `5c5446745a64d257a8f0469f03a1aeb56a81d70f7f348a98795a4a7dafec426e` |
| `fmt-check.log` | full formatting PASS | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `metadata.json` | offline locked no-deps metadata PASS | `5fc6349ede79fd6c843fb6e5cd7c2d8a1990a57108e8db952717e5bfac02d10f` |
| `source-preservation.txt` | source prefix and invariant checks | `bbb65d4ea1ec94fa6c06885c49f896fa7c04c32b962ff6e2ef0a48a9570849dc` |
| `parent-audit-manifest-check.log` | 82 historical evidence hashes checked | `c00140e0cf6e26d16b94568b80f133397d20f55531f1f1bb3a26254f58b512b0` |

Future protected review and ordinary authority must establish compilation,
actual fresh project replay (including the report and independent verdict),
actual source-issued artifact refusal controls and all prior preservation.
The PR-only trusted inventory/consumer preservation remains a separate HOLD.
No push, dispatch, PR, Bind modification, pin change or promotion. #39 first;
no new queue slot.
