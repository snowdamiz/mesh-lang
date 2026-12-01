# M5 follow-up — offline fresh native verdict

**Disposition: approve the narrow, explicitly selected native preview
transition, subject to the focused acceptance conditions below.** The
previous requirement to keep the live Lean/ConLeche cross-check was a
qualification gate, not a permanent requirement that a native verdict
invoke those particular executables. The integrated second checkers and
the reported exact-artifact tests materially change the evidence for
that decision. I find no new demonstrated mathematical false-positive
rule or dispatch defect that requires keeping the external cross-check
in **fresh `verify --backend native --verdict`** indefinitely.

This authorizes changing that experimental path to require the primary
**and** the reviewed second native checker, with the truthful
`native_second_checker` assurance label. It is conditional approval of
the implementation direction, not certification of a switched binary
that has not yet been run. Keep the explicit reference backend, default
verification (including its existing stronger verdict and exports), and
default embedded build/test proof gate unchanged. Do not claim M5
complete, a verified Rust implementation, general Lean equivalence,
default migration, or release readiness on this review.

## Scope and evidence

This is a read-only independent follow-up to
[the first-order review](proof-secondary-review.md),
[the list review](list-secondary-review.md),
[the dependent review](dependent-secondary-review.md), and the
[M5 plan](../native-verification-plan.md#M5--native-replay-and-assurance).
It examines the current compiler acceptance and replay boundaries, the
reviewed rules' integration, new binding and resource changes, and
source-visible test assertions. It is not a full re-audit of executable
model extraction, every Rust rule, or compiler code generation. No
builds, tests, installs, external checker invocations, commits or
worktrees were made by this reviewer.

The checkout is dirty, based on
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. Important inspected file
identities (SHA-256; paths relative to checkout):

| Path | Observed digest |
| --- | --- |
| compiler/meshc/src/verify.rs | 047eb9ef4f7a7c4952a2d5ab92a692732ee262a9a5617e8e2fabaf345ef45761 |
| compiler/meshc/src/verify_native.rs | 95aa98294e62762fdda0c050a030720f2ff441a6c6f56bcb1c362c3bdc41d676 |
| compiler/meshc/src/verify_proof_native.rs | e9e2a009814989dd997d5f03cfd839688592ed3aa033b225c7df60dd1c8d2926 |
| compiler/meshc/src/verify_logic_native.rs | 3d22b36c718ca19f7539160f22b03c04969d20fb94aa31e34c8bedd04b5919f9 |
| compiler/meshc/src/verify_logic_dependent.rs | b82c6b8052c20ad951f9eda260de510999f0d7e74321328ee3f3b9d6df7eed34 |
| compiler/meshc/src/verify_proof_model.rs | 14db0abdaf0d1f8f20342d167ecddeb409004cd640b1fc514aa8a3230f49f0c7 |
| compiler/meshc/src/verify_proof_ir.rs | 5235e3c4ab2a57abc98394a335711ef686f37421fef9d4c739f457653a2fe79f |
| compiler/mesh-verify-core/src/proof_independent.rs | 7fa9e8b431c5f8d100529107e8fa4ae7b6aee14e0e1496a539c8b98fb8e38806 |
| compiler/mesh-verify-core/src/list_independent.rs | ba2f5d3a3e58df00baf15118ad697fa2e8311a9a39b4d9dff468c502c262076d |
| compiler/mesh-verify-core/src/dependent_independent.rs (initial observation) | d5ac597e2a95c69252e5db0859f2a98e10b252cc808b14d9dbe729ad3b8cdfc7 |
| compiler/mesh-verify-core/src/dependent_independent.rs (later observation) | ce11a873f069ef9df2ff71e475eeff6163904ef473fd6037cf2bffec07f5cf0e |
| compiler/mesh-verify-core/src/dependent/inductive.rs | f0d873dcd7acd995fb2dc4e42326bfe1ece8fe2d1eddf402da037fa736500dc2 |
| compiler/mesh-verify-core/src/scalar_independent.rs | 221ea17f735b17544f19b164dd9eb7ab063ff5c4fc2ee093aa3ff6cba13c5f80 |
| compiler/mesh-verify-core/src/proof_replay.rs | a809b769aaa0bd2af84d8413a01856e03835606256052cb8a038c29d284de7e5 |
| compiler/mesh-verify-core/src/list_replay.rs | e21718c0eb241473a8138c92320e77902b19a18d6f5fde0c0d3d521bb3379506 |
| compiler/mesh-verify-core/src/dependent_replay.rs | 522044aba25aac019e428840b4166e4ef237e93fbc669cc021469ae89aaf7728 |
| compiler/meshc/tests/e2e_native_verification.rs | ec2de64f29a66153f3a328f76220f43a9cd44da897204559406ed12285d4109f |

These are observations of concurrent work, **not one atomic candidate
snapshot**. In particular, the dependent secondary changed during this
inspection. The first-order secondary also differs from its older
review digest; the list adapter and scalar secondary match their
reviewed hashes. The current primary ordinary, list and dependent main
kernel files match the respective prior review digests; the dependent
inductive submodule differs. Do not assume hash-different files contain
only tests or accounting changes without checking their final delta.

The requesting parent reports actual integrated results: 218/218 native
core tests, 22/22 native CLI tests, including offline detached and
project-bound independent replay of first-order proofs, concrete list
proofs, dependent proofs (including compiled insertion sort and its
signed certificates), and automatic scalar certificates. The parent
also reports preliminary agreement on all 32 M0 workloads (except the
intentional successes with absent tools), and successful Lean checking
of the abstract formal sources. I use these as reported evidence, not
as tests run or receipts independently authenticated here. The retained
M0 baseline is not a candidate receipt; the current
[parity measurement document](parity-measurement.md) expressly describes
the *transitional* reference-assisted authored-verdict lane. I did not
find a retained final candidate receipt among these review documents.
The reported passes cannot be assumed to cover every concurrently
modified input or the proposed policy change.

## 1. Why the prior integration blockers are materially addressed

### Fresh acceptance

At the inspected `verify.rs:762–810` named-theorem path, the complete
selected evidence is retained even without export. It checks the named
inventory associations, dispatches the exact evidence to the second
checker, checks the deadline, then currently invokes the reference
verifier. Export occurs after those checks. At `verify.rs:1476–1573`
authored result-law verification similarly retains the exact
primary-checked evidence and currently adds both the second checker and
a fresh external reference run.

| Obligation | Primary acceptance before secondary | Exact secondary input |
| --- | --- | --- |
| First-order named batch | `verify_logic_native::evidence` builds a complete structural-ID declaration sequence and invokes `CheckedEnvironment::check_declarations` before returning it. | The same ordered declarations, not a newly elaborated proof; `named_proof_requirements` resolves every inventory name to its theorem ID. |
| First-order result law | `verify_proof_native::check_with_evidence` forms equality of the actual and expected inlined terms, quantifies every input in order, and checks the corresponding closed proof. | `result_proof_payload` wraps exactly that proposition and evidence in one local theorem. It does not select a different theorem, remove a binder or normalize into a weaker proposition. |
| Concrete list result law | `verify_proof_list::check_with_evidence` checks the exact ordered dependency definitions, root-call equality goal and authored evidence. | All three returned objects, by reference. The adapter translates into the dependent kernel, not the primary list checker. |
| Dependent named batch, with or without imports | `native_selected_evidence` selects by syntax/imports, not by retrying failures. `elaborate_plan` checks the seeded imported/library environment, then appends each exact elaborated declaration to the primary checked environment before returning the batch and theorem IDs. | The entire returned ordered declaration slice, including imported definitions/families, source terms and signed-library proof certificate payloads. The independent checker starts with an empty environment. |
| Automatic scalar | `scalar_decision::decide` checks its candidate positive certificate with `scalar_certificate::check` before returning `Equivalent`. A concrete disagreement is not positive evidence. | The identical model/certificate pair, using `scalar_independent::check`. Already offline and unchanged by this decision. |

The `verify_native.rs:157–184` dispatchers propagate second-checker
errors; the declaration wrappers reject empty slices. The ordinary and
dependent checkers use different term/binder/conversion machinery
from their primaries. The list checker uses a separate typed translation
and dependent elimination rather than re-invoking list proof checking.
The scalar checker independently checks the gate/BDD evidence, sharing
the modeled scalar semantics and circuit construction. These are
substantive second implementations for their particular judgments,
not merely another process running the same primary proof kernel.
Their independence is not mutual independence of all four calculi,
and does not extend to the common extraction/translation trusted base.

For dependent proof evidence, the two implementations independently
construct the finite scalar obligation from the proposition in the
same supplied proof term; they do not accept a proposition just
because a certificate exists for some other true proposition. The
current dependent test helper `dual_verdict` checks both APIs on the
same declarations, with semantic negatives distinguished from primary
resource exhaustion. The real sort fixture's independent replay is
especially important: it exercises the actual admitted compiled
environment and library certificate evidence together, not just
standalone favorable scalar examples. This addresses DS1 and the central
exact-evidence concern of DS2, subject to the reported execution scope
and exact final source.

### Replay and project binding

At `verify.rs:302–344`, `load_artifact` returns an artifact only after
format-specific bounded decode, canonical/identity validation and
primary evidence acceptance. `check_independent` checks the same saved
payload, before any detached success or project comparison. Both the
compiler and standalone replay binary now dispatch all four native
formats to their secondary checkers. This addresses S1/L1/DS1 from the
previous reviews rather than simply exposing an unused Rust module.

For project-bound replay the current project is freshly checked and
lowered. The selected result law or complete named theorem batch must
match the saved requirement(s) and structural semantic model. Authored
proofs are regenerated and primary checked; the saved artifact cannot
excuse a rejected current proof. For compiled obligations the current
project source/call binding must also match. Proof and dependent models
compare the entire ordered semantic declaration projection; list replay
compares definitions and exact goal; automatic scalar replay compares
the typed model and binding trace. A missing executable model digest
cannot satisfy a required bound match. Detached replay has no current
source claim. Preservation remains a separate comparison of the **full**
requirement inventory, including requirements outside the replay target.

Two details matter:

- A project-bound independent replay validates **saved evidence with
  both checkers**, and establishes the match to a freshly
  primary-checked current obligation. Proof evidence is deliberately
  not part of the semantic identity projection. Consequently this is
  not necessarily dual validation of the current source script if that
  script was replaced with a different primary-valid proof. Do not
  make that stronger claim. Fresh independent verification, the change
  considered here, *does* check current generated evidence with both.
- Named theorem coverage is not inferred from a second checker's
  vacuous success. Inventory association is generated from bound source
  declarations. First-order artifact validation enforces one-to-one
  theorem coverage; dependent artifact validation permits checked
  library theorems in addition to user-requirement theorems. The
  dependent producer inserts source theorem associations only when
  those declarations are checked, with a disjoint owner from the
  seeded environment. Every source theorem must have its distinct
  checked ID; library facts must remain checked declarations, not
  untrusted assumptions, and cannot stand in for a user requirement.
  In no-export fresh mode the compiler's trusted association map,
  rather than an artifact decoder, supplies that binding. Maintain
  those invariants without conditioning coverage on `--emit-proof`.

The new [project model identity](proof-model-identity.md) extends the
session digest with owners from checked project modules, ordered roots,
exact body bindings, and checked parametric specialization signatures.
`verify_proof::check_native_evidence` obtains this digest before
checking the result evidence; the imported dependent path does likewise
after preparing checked imports. The current `project_model_digest`
uses the actual checked MIR body and lowering signature, not a
guess based on symbol spelling or source byte spans. This is an
important improvement beyond comparing an inlined proposition alone.
The digest is freshness/correspondence metadata for the admitted model,
not a proof that that model faithfully implements Mesh or a hash of the
whole package revision. Concurrent ownership changes warrant focused
binding regressions and review of the final delta; do not lift the
source-model binding requirement simply to make offline tests pass.

## 2. Limitations that remain relevant to this transition

The former review dispositions were conditional: each approved rule-level
diversity and exact-evidence wiring but retained the reference check
until execution and binding qualification. The following issues remain
on the inspected implementation, without a demonstrated accepting
counterexample:

- **No independent frontend correspondence.** Dropping fresh external
  crosschecking removes one additional opportunity to catch a shared
  extraction error. The reference path for result proofs extracts
  afresh and checks a translated Lean proof; it is valuable as a
  comparator. Native dual acceptance instead establishes the modeled
  obligation through the two evidence judgments, not independent
  extraction. The checked-source model digest cannot repair a wrong
  extraction. Continue reference differential tests and reviewed
  admission/owner checks. If a concrete extraction mismatch is
  discovered, repair it or reject that fragment.
- **Resource and admission differences are real.** The secondary list
  adapter is narrower than primary list verification on certain
  recursive shapes (see L2), with different conversion. The dependent
  secondary reserves resources for just two scalar inference requests,
  including repeated visits rather than unique certificate identities.
  Successful actual sort replay is evidence about that batch, not
  unlimited scalar reasoning. Do not weaken either checker or retry
  with another calculus because the second rejects.
- **Resource delta:** the current dependent secondary uses the shared
  polynomial work ceiling (DS4), distinguishes scalar replay resource
  errors from invalid certificate errors (DS3), and charges imported,
  expanded and retained certificate payload elements, including
  constructed constructor signatures (DS6). The primary inductive
  code likewise accounts for retained expressions. These are sensible
  fail-closed changes; they are not a proof of memory usage. Existing
  adapters still map secondary errors into `ProofReplayMismatch`
  (V0302), including on fresh checks; error text should preserve the
  real reason and not claim a certificate was invalid merely because a
  budget ran out. More precise codes are desirable separately.
  `remaining(deadline)` checks at phase boundaries, not a preemptive
  wall-clock interruption of each native Rust computation. Allocation
  or process failure may not yield a structured diagnostic; it must
  never yield independent success. Re-test final budgets and
  deterministic resource failures. No exact resource equivalence to
  Lean is claimed.
- **Formal assurance:** the reported checked Lean developments concern
  abstract judgments with the scope described in the corresponding
  formal-assurance documents. They do not prove correspondence of the
  executable Rust checkers, scalar reconstruction, compiler extraction,
  or native runtime. The plan expressly allows an independently
  implemented/justified replay mechanism with explicit coverage and a
  stated trust boundary. A mechanically verified Rust compiler is not
  a reasonable prerequisite to this narrow opt-in claim. Conversely,
  abstract proofs alone would not have justified dropping the external
  checker without the independently reviewed implementations and
  exact-evidence integration.

## 3. Specific conditions for the offline fresh path

I recommend the implementation change now, followed by focused
qualification **before calling the new path qualified**. The prior
review findings are not an instruction to retain Lean forever while
these checks can be satisfied by integrated native evidence.

### Required implementation invariants

1. Change only the explicit native authored-verdict branch: remove the
   additional `logic.verify(... verdict: true ...)` and fresh reference
   `verify_proof::check` call inside the native branches. Keep the
   primary elaboration/check, exact payload and second check, named
   coverage, model digest generation, and budget checks. If ordinary
   verification or either checker fails, propagate non-success. Do not
   search for another proof or choose an alternative obligation.
   Do not make independent checking optional when no export is requested.
2. Preserve the trusted inventory/target binding and one-to-one mapping
   for named user theorems, exact root/parameter signature for result
   laws, and checked imported dependency closure. Consider explicitly
   asserting the distinct theorem IDs and their declaration membership
   in the named-verdict helpers irrespective of export (current
   producers supply those invariants by construction). Keep dependent
   library theorems separate from the user inventory. No need to
   serialize an artifact on every no-export verification; the same
   checked in-memory objects are sufficient. When emitting, keep the
   existing canonical, primary-checking constructors and no-clobber
   exporter, using the very evidence that passed the secondary check.
   Artifact validation and write errors remain failures.
3. Update the successful native report label in `verify.rs:661–679`
   and associated text/help. Verified + explicit native verdict means
   `native_second_checker` for **every admitted calculus**;
   ordinary positive native results mean `native_checked`.
   Falsified/unverified/list entries carry no independent success
   assurance. All required obligations and requested preservation must
   succeed for the CLI's zero exit status. Partial previously checked
   artifacts are not whole-project independent receipts.
4. Keep the `Backend::Reference` branch and reference exports,
   default backend choice in `main.rs`, reference scalar Z3 semantics,
   and normal embedded proof gate intact. Explicit reference authored
   verdict still invokes the pinned Lean/ConLeche path. No automatic
   switch to native if a reference tool is absent, and no runtime
   fallback to reference or primary-only success after a native
   independent request fails.

### Required focused acceptance evidence

The reported 218/22 results and 32-workload preliminary parity justify
moving to this step. They are not a substitute for executing the
specific changed contract. Minimal remaining qualification:

| Check on the final candidate | Expected result |
| --- | --- |
| Fresh native verdict without either reference tool, for a first-order result law, named batch with reuse, concrete list induction (flags and append coverage), dependent pure/indexed/generic examples and the actual imported sort batch with signed certificates | All intended supported obligations verify as `native_second_checker`, with and without export. Use explicit missing-tool paths as the CLI tests already do, and record tool-removal policy. Compare each requirement and obligation to ordinary native results. |
| Export from those fresh verdicts, ordinary export of unchanged source, detached independent replay, project-bound independent replay, standalone replay | Identical evidence/semantic payload and canonical bytes for deterministic fixtures (or explicitly demonstrate exact evidence equality for the checked artifact); correct project match and assurance. Both implementations consume the produced payload, not separately manufactured test evidence. |
| Primary-rejected proofs, wrong branch/IH, wrong theorem reference, changed imported implementation, invalid evidence/certificate, changed or omitted requirements | Nonzero, no independent success for the rejected obligation, no artifact for that failing check. Preservation failure remains fatal even if other obligations verify. Include a fresh invalid proof of a still-true proposition, not only false propositions. |
| Actual secondary rejection where primary succeeds (e.g. a supported primary-only list shape or reproducible secondary-fuel/translation limit), with and without emit | Nonzero/unverified, no independent assurance and no artifact for the failed verdict; ordinary native path need not reject the same case. If no admitted source fixture reaches the differing rule, test the actual compiler gate adapter with exact primary-accepted but secondary-rejected payload and combine with CLI failure propagation. Mere absence of Lean or a zero timeout before either checker runs is not a second-checker failure test. |
| Ownership/binding delta | Fresh extraction and project replay agree for actual imports and specializations. Change a helper/module owner with the same modeled result and reject the stale binding; test distinct same-named declarations, missing/ambiguous owners and relocation where identities should remain stable. Reject wrong/duplicate/omitted named theorem associations without relying on proof failure. |
| Resource delta | Requalify exact shared-sequence dependent tests, signed built-ins in the actual batch, new certificate-count/limit accounting and first-order depth/step changes. Confirm limit failures fail closed in native verdict and replay. Check zero/small deadlines and export failure. Record final source/binary identities; do not use the earlier counts for a later dirty snapshot. |
| Reference and production default regression | Explicit reference and unqualified default still accept the pinned positive cases with the same reference exports and reject bad proofs; authored verdict without Lean/ConLeche remains unsuccessful in those modes; automatic reference laws still need Z3. Test mixed result laws and theorem batches, inventory-only mode, and unchanged default embedded proof gate. |

Source-visible tests already cover much of replay/matching:
`native_named_batch_artifact_replays_exact_full_theorem_coverage`,
`native_authored_list_induction_checks_proof_and_implementation`,
`native_dependent_mathematical_proofs_and_replay`,
`native_sort_proof_preservation_artifact_and_execution`,
`native_authored_result_artifact_replays_only_checked_current_proof`,
`native_automatic_verdict_and_independent_replay_without_reference_tools`,
and the helper-binding and preservation tests. They use explicitly
nonexistent Z3/Lean paths. But the current
`native_named_theorem_acceptance_rejection_and_reference_requirement`
and authored-result artifact tests **assert failure** on fresh native
authored verdict without Lean (V0202), not offline success. Such a
failure at the reference boundary is consistent with prior native dual
acceptance, but not an observation of the proposed acceptance contract.
The list and imported sort tests use ordinary export followed by
independent replay, not positive fresh offline authored verdict.
Replace the transitional expectations, retaining the separate default/
reference missing-tool negatives; add the with/without-export and
secondary-specific failure assertions. Run the actual tests, not merely
the source-level review of those assertions.

For the preliminary M0 parity, the current
`scripts/native-verification-parity.py` intentionally gives authored
native verdict cases Lean and expects `reference_crosschecked`. Change
that *native* lane to absent reference paths and
`native_second_checker` and keep the reference lane and M0 expectations
fixed. Re-run all 32 workloads on the final candidate, checking actual
positive and negative results, inventories, diagnostics and evidence;
the intentional missing-reference-tool differences are not logical
disagreements. Do not turn proof failures into passing parity by
accepting arbitrary lack-of-support or resource failures. Update the
authored install-smoke cases (currently ordinary export plus independent
replay) to exercise fresh offline verdict as well.

The independent reviews, actual core and CLI tests, and exact M0
workloads constitute the focused basis for the experimental change.
Broader authoritative workspace/proof gates, supported-platform
canonical artifact exchange, performance budget measurements and clean
offline installation still must pass for completion/release claims
under the repository rules and M5–M7 plan. This follow-up does not
require those shipping gates as a precondition to *implementing* the
explicit preview path, nor does it waive them. The parent should review
the final concurrent source-owner and accounting deltas and retain
fresh receipts rather than claiming that the two successive secondary
hashes were both covered by the reported test run.

## 4. Recommended assurance wording

> With the experimental native backend, a successful fresh
> `--verdict` means two separately implemented native evidence checks
> accepted the same admitted obligation and evidence generated from the
> current checked project. The checks share compiler extraction and
> parts of their syntax and semantic infrastructure. Neither a
> mechanically verified Rust implementation nor independent source
> translation is claimed. External reference tools are not required
> for this native-mode verdict. Explicit reference mode and the
> production default retain their existing reference-checking contracts.

For replay, replace “generated from the current checked project” with
“recorded in the artifact”; additionally describe project-match and
preservation if requested. Do not equate an obligation digest with
dual acceptance of a replacement proof. Update the preview, CLI help,
website, skill reference, parity and install-smoke documentation that
currently describe authored verdicts as reference-assisted; preserve
the explicit reference instructions and the formal trusted-base notes.

**Conclusion:** the remaining material blockers are *specific
integration qualification* of the changed fresh contract and the final
concurrent binding/resource inputs, not the absence of formal Rust
perfection. Exact modeled dual acceptance is a legitimate independent
mechanism for this preview's documented scope. Keep mandatory
Lean/ConLeche for the reference/default path; the experimental native
fresh verdict may drop its extra reference call once the focused
conditions above are satisfied. If any of those checks fails, fix or
explicitly reject the affected independent coverage rather than
publishing a stronger label on weaker evidence.
