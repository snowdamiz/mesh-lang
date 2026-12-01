# Native verification

**Status:** native-by-default verification follows the qualified opt-in
preview. Exact native-default workspace, proof and six-target installer
qualification is recorded in the ledger; this guide is not a release
announcement or a claim about an untested future revision. Earlier compiler
revisions with the native preview retain their opt-in behavior. See the
[qualification ledger](qualification.md) for exact revisions and gate results,
the [implementation plan](../native-verification-plan.md),
the [replay and release design](replay-release-design.md), the
[offline verdict review](offline-verdict-review.md), and the
[proposed release notes](release-notes.md).

## Select a backend

```sh
meshc verify . --json
meshc verify . --verdict --json
meshc verify . --backend reference --json
```

Omitting `--backend` selects `native`.
Both backends use the existing requirement discovery and binding; listing
requirements with `--list --json` does not run a checker. Use `--preserve`
with a trusted inventory to prevent requirements from being removed or changed.
Native failures do not silently fall back to the reference backend.

Embedded proofs also use native checking by default.
No external checker is needed for admitted obligations. To retain the pinned
Lean proof gate during build and test, select it explicitly:

```sh
MESH_VERIFY_BUILD_BACKEND=reference meshc build .
MESH_VERIFY_BUILD_BACKEND=reference meshc test .
```

Unset it to restore the installed compiler's default. On older versions
with the native preview, use `--backend native` for verification and
`MESH_VERIFY_BUILD_BACKEND=native` for build and test.
The native gate requires ordinary proof acceptance, not an independent
verdict. Failed embedded checks stop compilation; neither gate verifies
standalone `.law` files automatically. Run `meshc verify` separately for
those laws.

For staged tests, the gate checks displaced original-entry proofs before
substitution and retains the original checked executable bindings of
captured imports. It checks the combined original/staged declaration
environment and proof evidence again. Captured aliases are restricted to
imports admitted from the original program; arbitrary staged-only aliases
are not inferred from displaced executable names.

| Verification form | Native scope | Reference path (unchanged) |
| --- | --- | --- |
| Automatic result laws | Supported pure, terminating Bool and signed 64-bit Int models | Pinned Z3 4.15.7 |
| Authored scalar result-law proofs | Supported nonrecursive scalar definitions with `refl` and Bool `cases` | Pinned Lean 4.36.0 |
| Authored concrete list result-law proofs | Supported concrete list definitions, structural recursion and restricted proof forms, including list induction | Pinned Lean 4.36.0 |
| Named theorems | Admitted first-order and dependent logic, including theorem reuse, supported checked imports, generic `Tree`, indexed vectors, Nat cases and induction, and the compiled insertion sort fixture | Pinned Lean 4.36.0, including proof forms outside native admission |
| Embedded build/test proof gate | Native check of admitted embedded theorems | Pinned Lean 4.36.0 via `MESH_VERIFY_BUILD_BACKEND=reference` |

Native `Int` means machine arithmetic, not unbounded mathematical integers;
proof-side `Nat` is distinct. The admitted subset is intentionally limited.
The independent list checker is more restrictive than the primary checker
for recursion through aliased or deeper tails and recursion outside a direct
outer match. An unsupported operation, rejected proof, exceeded resource
budget or checker failure is `unverified`. An automatic scalar disagreement is `falsified` with
concrete inputs and both results. Neither native nor reference verification
certifies effects, arbitrary recursion, foreign calls or all behavior of
the compiled executable. Continue to test native execution.

## Evidence and independent verdicts

The native scalar decision engine produces evidence for positive results;
the core checks the certificate rather than trusting the search. Authored
proofs must be accepted by the appropriate first-order, list or dependent
proof core. Ordinary native verification of admitted obligations requires
no external proof checker. `--verdict` requires additional assurance:

| Requested check | Meaning of success |
| --- | --- |
| Ordinary native verification (automatic or authored) | Primary native evidence checker accepted the modeled obligation (`native_checked`). |
| Native verification with `--verdict` | Both the primary and the corresponding independently implemented second native checker must accept the same current obligation and evidence (`native_second_checker`) for automatic scalar laws, authored scalar/first-order and concrete list proofs, and named first-order and dependent theorems. No external reference tools are required. |
| Native artifact replay with `--verdict` | Both native checkers must accept the artifact's evidence (`native_second_checker`), for automatic scalar, authored scalar/first-order, concrete list and dependent proof artifacts. No reference checker is invoked for replay. |
| Reference verification with `--verdict` (explicit `--backend reference`) | Authored proofs still require pinned Lean 4.36.0 and independent rechecking of the exports by ConLeche, including `leanexport` and `con-leche`; automatic scalar laws continue to use pinned Z3 4.15.7. |

The second check is mandatory even without `--emit-proof`. If either
checker rejects the evidence or cannot complete, the obligation remains
`unverified`; there is no primary-only success or reference fallback.
Falsified, unverified and inventory-only entries do not carry positive
independent assurance. Overall success still requires at least one verified
obligation, all discovered obligations verified, and any requested
preservation to pass. See the independent checker designs for
[scalar evidence](scalar-independent-verdict.md),
[first-order proofs](proof-independent-verdict.md),
[list proofs](list-independent-verdict.md), and
[dependent proofs](dependent-independent-verdict.md). Independent native
checking shares compiler extraction and parts of the syntax and semantic
infrastructure. In particular, the scalar checkers share the typed model,
circuit construction and certificate representation. Dual acceptance does
not independently establish faithful compiler extraction or circuit
correctness, general equivalence to the reference checkers, or correctness
of native execution. This is not a claim of release-platform qualification.

## Export and replay native evidence

For a project containing supported automatic scalar laws or authored proofs,
run ordinary native verification to export checked evidence without external
checkers:

```sh
meshc verify . --emit-proof .proof-artifacts --json
```

Add `--verdict` to verification when the additional checks described above
are required:

```sh
meshc verify . --verdict --emit-proof .proof-artifacts --json
```

The native verdict runs offline for all admitted automatic and authored
obligations, including projects that
mix these forms. It does not require Lean, Z3, `leanexport` or `con-leche`.
Use separate fresh output directories when comparing runs.

The exporter writes canonical, versioned `Proof_HASH.mesh-proof.json`
artifacts, named by SHA-256 of their bytes. Each verified result law (automatic
scalar, authored scalar or concrete list) can have its own artifact. Named
theorems are exported together in a first-order or dependent proof batch **per
checked package program**. Distinct dependency packages can have the same
local theorem name. Replay selects precisely one matching complete target
set; preservation still checks the entire project inventory.
Artifacts contain the typed model, requirement identity, obligation digest
and the same positive evidence accepted by the requested checker(s). They
are not a whole-project receipt; even a
failed verification run can leave previously checked artifacts. Use a fresh
directory to collect evidence of a particular run.

Replace `Proof_HASH.mesh-proof.json` below with the actual filename emitted
for the obligation of interest:

```sh
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --preserve /trusted/base-laws.json --verdict --json
```

- Detached replay validates evidence for the recorded model and reports
  `project_match: not_checked`. It does not authenticate the source checkout.
- `--project` regenerates the obligation from the current checked project and
  requires the artifact's requirement(s) and modeled obligation(s) to match.
  A changed admitted model invalidates that match even if the law is unchanged.
  For authored proofs, project matching also checks the current proof in the
  selected scope rather than allowing an old artifact to excuse a rejected
  proof. A named batch must match the complete current theorem coverage of its
  package program.
  Independent project-bound replay checks the saved evidence with both
  checkers and matches it to the freshly primary-checked obligation; it
  does not independently recheck a different replacement proof script.
- `--preserve` requires `--project` and compares the full current requirement
  inventory with the trusted baseline. Requirement retention is separate
  from proof validity. Replay checks the selected result law or named batch,
  not necessarily every law in the project. Run fresh verification for
  whole-project acceptance.
- Ordinary replay uses the same native evidence checker, not independent
  assurance. `--verdict` additionally runs the corresponding second native
  checker offline, including for authored proofs. Fresh native
  `verify --verdict` instead validates the current generated evidence
  with both checkers.

For detached replay without the compiler or LLVM, the repository also
contains a standalone binary in `mesh-verify-core`:

```sh
cargo build --locked -p mesh-verify-core --bin mesh-proof-replay
target/debug/mesh-proof-replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict
```

This is a source-checkout build instruction, not a promise that the standalone
binary ships in the installer. The standalone tool does not perform project
binding or preservation. Native replay is distinct from the legacy reference
exports (`.lean` and `.ndjson`), which retain their existing toolchain and
ConLeche replay instructions. To emit new reference proof exports, run
`meshc verify . --backend reference --verdict --emit-proof .reference-proof-artifacts`
with the pinned reference tools; replay those exports with
`con-leche --verified <artifact.ndjson>`.

### Artifact compatibility

All four native artifact formats currently use `artifact_version: 2` and
model and semantics version 1. Evidence and verifier versions are 2 for
automatic scalar and dependent replay, and 1 for first-order and list replay.
Version 2 binds the executable source-model digest for authored proofs of
compiled definitions, and the resolved compiled call trace for automatic
scalar laws. Pure logic artifacts need no executable source-model binding.
See [proof model identity](proof-model-identity.md) and
[scalar replay binding](scalar-replay-binding.md). Neither binding is a
hash of the complete checkout or proof of correct compiler translation.

Version 1 preview artifacts and unsupported version combinations are
rejected, not automatically migrated or treated as verified. Regenerate
them from a checked project with compatible tools. The requirement inventory
remains version 1; preserving a requirement does not preserve a proof
artifact's validity. Existing reference `.lean` and `.ndjson` exports and
pinned toolchain replay remain supported independently of the native format.
Do not assume future native format compatibility. Cross-platform exchange
claims apply only to the exact qualified revisions and targets recorded in
the qualification ledger.

## Maintainer verification gates

The authoritative workflow retains the existing production reference checks,
including `meshc`'s law/proof tests and ignored pinned Z3 tests. It adds a
native-core and native CLI lanes without external-checker installation, and
a separate pinned differential and formal-judgment lane. From the checkout, with
the existing compiler build prerequisites available for the CLI tests, the
corresponding commands are:

```sh
cargo test --locked -p mesh-verify-core
cargo test --locked -p meshc --test e2e_native_verification --test e2e_native_verification_upstream \
  --test e2e_native_historical_models --test e2e_native_historical_binding \
  --test e2e_native_historical_evidence --test e2e_native_historical_diagnostics -- --test-threads=2
```

Run the explicit numerical reference test with pinned Z3 4.15.7 selected by
`MESH_VERIFY_Z3` or `PATH`. With `MESH_VERIFY_LEAN` set to the pinned Lean
4.36.0 executable, also check all four abstract formal developments with
`--trust=0` and warnings treated as errors:

```sh
cargo test --locked -p mesh-verify-core --test scalar_reference pinned_z3_fixed_scalar_reference -- --ignored --exact
"$MESH_VERIFY_LEAN" --trust=0 -DwarningAsError=true proof/native-verification/ScalarEvidence.lean
"$MESH_VERIFY_LEAN" --trust=0 -DwarningAsError=true proof/native-verification/ProofJudgments.lean
"$MESH_VERIFY_LEAN" --trust=0 -DwarningAsError=true proof/native-verification/ListJudgments.lean
"$MESH_VERIFY_LEAN" --trust=0 -DwarningAsError=true proof/native-verification/DependentJudgments.lean
```

These proof scripts concern abstract judgments, not a verified executable Rust
checker. See [scalar formal assurance](scalar-formal-assurance.md),
[first-order proof formal assurance](proof-formal-assurance.md),
[list formal assurance](list-formal-assurance.md) and
[dependent formal assurance](dependent-formal-assurance.md) for their
statements and remaining executable/model correspondence obligations. Passing
these focused checks is not sufficient for default migration or release:
corpus parity, performance, authoritative workspace and proof gates, clean
installer and offline coverage, and cross-platform artifact exchange remain
separate gates.
Do not make claims about a shipping revision from stale or unrelated results.
