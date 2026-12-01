# Independent review — heap-continuation evidence checking

**Disposition: approve the local judgment-preservation refactor by source
inspection; platform stack qualification remains pending.** No change to
accepted judgments, ordinary rejection results, metered visits, or scope
discipline was identified. The replacement removes recursive evidence
dispatch, including the formerly nested Boolean-branch checker. It does not
establish a universal native-stack or memory bound. No builds, tests, proof
gates, or hosted jobs were run by this reviewer.

## Scope and snapshot

Compared the dirty `compiler/mesh-verify-core/src/proof.rs` and
`proof/tests.rs` against HEAD
`bb3999b2107e9485fbda48ac43cbbdd01df9dd4c`. Inspected the unchanged
typing/normalization helpers, public entry points, accompanying
[resource contract](core-judgments.md), and existing tests. The concurrent
dependent-core, compiler and parity-receipt changes are outside this review.
The transient dirty tree is identified by the following SHA-256 values:

| Inspected file | SHA-256 |
| --- | --- |
| `compiler/mesh-verify-core/src/proof.rs` | `7b46792bf2b02c1e11b6456956b2004e2c3c0027478164f506f9e26e246d3d01` |
| `compiler/mesh-verify-core/src/proof/tests.rs` | `3f2f8694a881dae8a0aa957dd75eb069009f6c720ae70d22e6e73bfed5f3cbbc` |
| `docs/native-verification/core-judgments.md` | `617fc65c165fa67b2d1c07250454a00e3e7210c9cf81beefd61e39a74834a568` |

Line references below refer to the dirty proof source. The requested
hosted macOS failure motivates this review; its original runner log and
stack-frame measurements were not supplied. This report is neither an
independent executable receipt nor a claim that the reported failure is
resolved on that platform.

## 1. Judgment and operational equivalence

Let the current state be the checked declaration prefix D, ordered term
context Γ, ordered assumptions Δ (each paired with its formation context
length), shared remaining budget B, depth limit L, and current evidence depth
d. For ordinary terminating runs with sufficient machine resources, the
local equivalence claim is stronger than logical acceptance: starting at
the same state with the same checked goal and raw evidence, old and new
evaluation return the same `Result<(), CheckError>`, consume the same B,
and restore the same Γ and Δ on exit, on success or error. The argument
does not assume the raw evidence is valid.

The public calls at proof.rs:245–292 are unchanged: check the goal first,
use one budget, and admit a declaration only after its checking succeeds.
The previous environment, theorem/definition distinctions, normalization,
and error wrapping are unchanged. Neither raw evidence nor a newly
generated goal becomes a checked theorem merely by being scheduled.

### Goal representation

At proof.rs:303–369, a borrowed goal is a reference into the checked
proposition; an owned goal is an immutable `Rc<Proposition>` plus a path
to the selected subtree. Interpret either representation as `get()`.
For all child operations actually executed, `get(g.child(c))` is exactly
the child selected by c from `get(g)`.

* Body is selected only for a matching Forall goal during introduction.
* Left/right select And/Or children or the consequent of an implication.
* Apply's argument selects Left of an implication constructed by that
  same rule; no unchecked shape is used to form this child.
* Cloning a goal duplicates a reference or a root reference and path,
  not the logical proposition. Roots are immutable and cannot disappear
  while any of their child views is alive.

Thus the selector's unreachable arm is an internal invariant, not a new
user-visible rule. The borrowed False in FalseElim is the same constant
proposition checked by the old rule. The ownership machinery neither
performs a logical substitution nor changes the public AST/API.

### Continuation simulation

Inductively interpret the continuation stack, from its top, as the
remaining suffix of the old depth-first evaluation:

* `Check` corresponds to entering the old evidence judgment with its
  recorded goal, evidence and depth.
* `UnderAssumption` is the old assumption helper: enter the premise
  with the **current** Γ length, check the child, then leave that scope.
  Merely scheduling this item does not enter a scope.
* `BoolCase` is the old branch preparation and evaluation, using the
  current unspecialized contexts; `RestoreContexts` is the branch return.
* `PopVariable` and `PopAssumption` are returns from entered binder
  and premise scopes.

A step executes precisely the old rule's local work (see table below).
It then pushes children in the reverse of their old order. All the
continuations scheduled by an earlier child finish before the later
child can run. Completed children leave their original contexts in
place; therefore the old and new states agree at every next judgment.
Local helper failures occur before the same next judgment in both
evaluators. On an error, pending judgments are skipped and only entered
scopes are unwound (proof.rs:699–745). This simulates the old recursive
error return, without spending additional budget or introducing a second
logical error. The invariant holds for every finite checked prefix of
the proof, including exhaustion.

### Rule-by-rule comparison

Every row starts with exactly one `visit(d)` and matching on evidence
and goal. In the table, `E(P,e)` means an evidence judgment at d+1;
numbers in parentheses are the independent starting depths for the
other traversals. Operations are ordered left to right.

| Rule | Preserved work / children in execution order |
| --- | --- |
| Truth, Refl | Truth requires True; Refl requires Equal, copies left term (0) before structural comparison with right. |
| Assumption | Look up absolute premise level; weaken at its formation length by current context growth (0); compare via `same_prop`. |
| Theorem | Look up checked theorem kind; weaken closed telescope by current Γ length (0); compare via `same_prop`. |
| ForallIntro | Match Forall; push binder sort; E(body, proof); pop binder. |
| ImpliesIntro | Match Implies; copy premise (0); push premise with current formation length; E(conclusion, proof); pop premise. |
| AndIntro | E(left, left proof); E(right, right proof). |
| OrLeft, OrRight | E(selected disjunct, proof). |
| ExistsIntro | Type witness (0) at existential sort; instantiate body (0); E(instance, proof). |
| Apply | Check annotated premise (1); copy requested conclusion (1); E(premise ⇒ conclusion, implication); E(premise, argument). |
| Instantiate | Check quantified body under its binder (1); type witness (0); instantiate (0); compare instance with goal; E(Forall(sort, body), universal). |
| AndLeft | Check right annotation (1); copy requested left goal (1); E(left ∧ right, conjunction). |
| AndRight | Check left annotation (1); copy requested right goal (1); E(left ∧ right, conjunction). |
| OrElim | Check left then right annotations (1); copy left then right (1); E(left ∨ right, disjunction); E(goal, left case) under left premise only; E(goal, right case) under right premise only. |
| FalseElim | E(False, proof), independent of requested goal. |
| BoolCases | Look up variable and require Bool; specialize goal and every active premise (0) for false, E(false instance, false proof); restore; repeat for true; restore. |
| Transport | Type from then to (1); check quantified predicate (0); instantiate source then target (0); compare target with requested goal; E(Equal(from,to), equality); E(source, proof). |
| Other evidence/goal shape | RuleMismatch. |

The table follows the old evidence function (HEAD lines 629–815) and
the new `evidence_step` (lines 748–966). In Apply, the old post-implication
shape check cannot fail: the value was constructed as Implies and is
immutable. Selecting its left child when scheduling the argument is
therefore equivalent. No argument judgment has yet been entered.
Transport and Instantiate still validate annotations and compare the
target/instance before checking their evidence. No comparison is replaced
with a pointer-identity comparison.

## 2. Scope and branch isolation

The separate absolute-level contexts are preserved. ForallIntro pushes a
sort and queues its pop below the body. ImpliesIntro and OrElim use the
under-assumption continuation: the formation length is recorded at actual
entry, and the premise pop is below its body. Consequently the premise
lookup and weakening calculation at lines 769–783 see the same ordered Δ
and Γ as the original implementation.

For Boolean specialization at binder i, the original transformation is
unchanged (lines 669–688): remove i from Γ; substitute the corresponding
literal into the goal; for each premise formed at length k, substitute
and decrement k exactly when k > i, otherwise copy the premise and keep k.
This protects a premise's own quantified level i when formed before the
split binder. Assumption order and absolute assumption levels are retained.
The original contexts are not replaced until **all** transformations
succeed. The same shared budget pays for goal and premise transformations
in their original order. Installation saves the old vectors as an owned
restore item, not pointers into potentially relocated vectors.

False preparation and proof execute to completion before true preparation.
A branch's nested binder/assumption pops precede its restore; nested
restores run innermost first. After restoring a branch, a sibling uses
the original variables and premises, rather than already-specialized
versions. In particular:

* Successful subtree return processes its own restorations before a
  sibling, even when the sibling is an Apply argument or an OrElim case.
* If a preparation fails, no context was installed, hence no corresponding
  restoration is necessary.
* If a child fails after entry, the remaining stack contains exactly the
  active scope exits interleaved with not-yet-entered work. Discarding the
  latter and executing the former restores the caller state in reverse
  entry order. A discarded `UnderAssumption` never pops a premise.
* Cleanup does not refund fuel. The old Boolean checker shared the
  parent's budget; the new one uses the same checker budget throughout.

No evidence of scope leakage, stale formation lengths, capture, or
incorrect branch sequencing was found. This is a Result-return argument;
there is no new promise of recovery from allocation failure or panic.

## 3. Budget and first-error order

`Budget::new` and `visit` (lines 209–226) are unchanged. A checked depth
is inclusive: d == L is allowed; d > L yields DepthLimit before testing or
decrementing fuel. The maximum L remains 128. `next = d + 1` is calculated
only after a successful visit, so cannot overflow for an admissible d.

The traversal depths in the table are intentionally independent of d.
Their local term/proposition descendants and replacement copies still
advance depth as before, including same-depth entry for an inserted
witness or expanded checked definition. `same_prop` still meters a copy
of its actual normal form at zero before derived comparison. All explicit
copies needed for logical transformations remain; handles introduce no
additional abstract visits. Scheduling a child does not visit it, and
administrative stack/restore/path operations consume no fuel.

In particular a mismatch in an earlier child beats any error in later
children; errors in the rule's preparatory traversals beat its child
errors; an unbound or non-Bool split variable is rejected before any
specialization; false-branch preparation can exhaust fuel even if the
false child would exceed proof depth. The last case must not be changed
to a global precheck of child depth. Current code correctly retains this
order. Likewise there is no early visit of the second branch just because
its continuation was allocated. The declaration-level InDeclaration
wrapper still observes exactly the first failed declaration/judgment.

The updated core-judgments.md description is consistent with the code.
The equivalence is for abstract visits and returned results, not for
identical allocation lifetimes, timing, or failure to obtain machine
resources.

## 4. Stack and resource assessment

**Targeted stack fix is structurally credible.** The old evidence frame
and auxiliary branch/assumption frames stayed live across every recursive
evidence child. Thus a bounded-depth but deep proof could accumulate
those frames and then enter an independently deep annotation traversal.
In the new call graph, `evidence → run_evidence → evidence_step` returns
to the loop before dispatching another evidence node. Neither
`evidence_step` nor `bool_case` calls `evidence` or `run_evidence`.
Scope cleanup also loops. Evidence nesting no longer multiplies native
dispatch frame size, irrespective of debug-codegen frame layout.

Residual considerations (not a discovered judgment defect):

* Recursive term typing, proposition formation/quantified-body checking,
  transforms, reductions' destruction of discarded terms, derived Eq and
  destruction of owned normal forms remain. Their structural depth is
  bounded by the existing limit; the latter is not a byte bound on native
  stack usage. A few nested helper frames, including same-depth entries
  into transforms, can be present per structural level. These do not
  accumulate with the entire evidence path anymore.
* For successful construction of internal goals, children of added
  Forall/And/Or/Implies or Equal wrappers are checked/copied starting at 1,
  or goal instances are transformed at 0. Hence generated normal-form
  roots stay within the structural depth bound. The last Rc release can
  still recursively drop the retained tree (including siblings and term
  children), also on error. There is no chain of Rc-owned continuations:
  the vector stores flat items and goal roots own only propositions.
* If D is the configured depth, the DFS frontier has O(D+1) pending
  items, since each level inserts only a constant number of siblings
  and scope exits. A generated-goal path has O(D+1) selectors. Its clone
  and resolution cost O(D+1) in the worst case, not O(1); simultaneously
  retained paths can take O((D+1)^2) small selector space. This is
  unmetered administrative overhead, bounded by the hard depth cap,
  not duplication of whole goal trees.
* A path view may keep a full generated root alive after its sibling
  is finished (notably Apply's argument). Conversely some original
  temporaries now drop sooner. Saved Boolean contexts duplicate work
  already done by the old fresh-checker design; retaining original
  contexts and new specialized premises is intentional. Vector clones
  and path copies, allocations, reference counts and drops are not
  separately charged visits. Generated proposition/term node allocation
  remains tied to metered construction/copies plus constant wrapper
  overhead per evidence step. Caller-supplied step limits, widths,
  environment size and input lifetimes still matter for heap use.
* Neither checker owns unchecked recursive evidence during checking.
  Construction, serialization, arbitrary raw AST destruction and
  replay input handling have distinct stack/size considerations;
  they are not solved by this local change. The replay bounds and
  near-limit wire test are separate from direct evidence checking.

For the reported hosted macOS issue, this removes the particular
proof-depth-dependent stack amplification, without increasing Rust thread
stack settings or weakening limits. But the comment's estimate of
~1.8 MiB former dispatch frames and the adequacy of a 768 KiB test stack
cannot be verified from source: frame sizes, test-thread setup, compiler
profiles, target ABI and remaining recursive helpers are platform
dependent. The requested stack size is not an exact cross-platform
measurement. A fresh macOS debug test run is needed to conclude that the
observed failure is fixed, and the original failing test should be
identified in that run. The in-repo authoritative core job currently
runs `cargo test --locked -p mesh-verify-core` on Linux, macOS and Windows
(.github/workflows/authoritative-verification.yml:74–97).

## 5. Regression coverage and independent arithmetic

The existing suite covers all evidence rules, absolute-level weakening,
nested substitutions, branch isolation, Boolean specialization of old and
new assumptions, checked declaration errors, exact small budgets and
substitution costs. Relevant named tests include
`universal_and_assumption_weakening`,
`universal_instantiation_and_nested_substitution`,
`disjunction_rules_and_branch_scope`,
`checked_theorem_application_and_structural_ids`,
`transport_checks_predicate_and_equality`,
`bool_cases_specializes_assumptions_but_not_their_unrelated_binders`,
`bool_cases_do_not_leak_specialization_to_a_sibling`,
`bool_cases_budget_covers_both_branches` (8 visits for its trivial split),
and `deterministic_depth_and_step_limits`.

The new `max_depth_evidence_and_mixed_annotations_on_small_stack`
(proof/tests.rs:1181–1316) is well targeted. With D = MAX_DEPTH = 128:

| Case | Independently checked expectation |
| --- | --- |
| D Forall introductions to True | D+1 proposition visits plus D+1 evidence visits = 258. Success at 258; StepLimit at 257. Root at 0, final evidence at D. |
| False ⇒ True, then D−1 FalseElim wrappers and assumption 0 | Three goal visits + one premise copy + D+1 evidence visits + one weakened premise visit + one comparison copy = D+7 = 135. Success at 135; StepLimit at 134. |
| D+1 FalseElim wrappers, budget D+2 | One goal visit and D+1 permitted evidence visits leave zero fuel at depth D+1; DepthLimit takes precedence over StepLimit. |
| Mixed Instantiate at d=D−1, witness depth D | Witness traversal starts at 0 and validates both branches of each If before folding to Int(0). Body False and premise Forall(Int,False) match, universal proof at d=D; success. |
| Mixed witness at depth D+1 | Witness's traversal rejects before preparing its universal proof. |
| One extra proof wrapper in mixed test | Instantiate is admitted at d=D but its universal child is at D+1; DepthLimit. |
| AndLeft annotation with D−1 / D Forall wrappers | Annotation root starts at 1: former's leaf at D fits, then Truth mismatches the generated conjunction; latter's leaf at D+1 fails before checking the child. |

These tests distinguish the evidence depth from annotation depth and
retain the original inclusive depth and error precedence. They also
exercise AST destruction after successful and rejected calls within the
small worker stack.

The second new test, `continuations_restore_entered_scopes_on_error`
(proof/tests.rs:1319–1343), checks internal state rather than just public
rejection. Starting with a Nat and True premise, the introduced Bool
and its equality premise are in scope when false specialization starts.
The latter premise becomes Equal(false,true), which mismatches True;
the pending true case would instead produce UnboundAssumption(99).
GoalMismatch plus the original exact vectors establishes first-branch
failure precedence and unwind across RestoreContexts, PopAssumption and
PopVariable. The test does not separately assert remaining fuel.

### Findings / recommended follow-up

| ID | Impact | Finding and disposition |
| --- | --- | --- |
| S1 | No blocker | The rule table and continuation invariant establish source-level equivalence. No logical, scope, metering, or ordinary first-error regression located. |
| S2 | Platform qualification gate | Reduced-stack tests are inspected, not executed; residual recursive helpers remain. Validate the actual candidate on the hosted macOS target and normal authoritative matrix. Do not infer a stack-byte guarantee from depth 128. |
| S3 | Coverage improvement | New deep positive tests mostly exercise borrowed goals. Existing Instantiate and Boolean split tests do exercise owned paths, but not deep successful descent on a generated root. Add a small-stack positive regression descending a generated proposition with a sibling, plus a precise visit-count assertion. |
| S4 | Coverage improvement | Add direct internal-context assertions for nested successful Boolean restores and for failure during branch preparation (before installation); distinguish first/second child errors for Apply, OrElim and Transport, and assert remaining fuel after rejection. Existing normal rule tests cover those logical cases but do not pin every scheduling boundary. |
| S5 | Documentation / measurement | State that path bookkeeping is bounded but not constant-cost, and shared roots may retain unused siblings. If measuring stack or heap, bind results to profile/platform and reviewed source. Existing budget documentation already disclaims wall-clock/byte guarantees. |

S3–S5 are suggested regressions/clarifications, not evidence that the
current code is incorrect. S2 is required before claiming the platform
failure fixed. None of the proposed implementation/test changes were
made in this read-only assignment.

## Conclusion

The mathematical rule set and its resource-accounting transition system
are unchanged under the new dispatch representation, conditional on
ordinary machine execution. The former recursive evidence-frame growth
has been removed, while independently bounded recursive syntax operations
remain. Recommend accepting the refactor for parent-owned verification
on the exact reviewed candidate; retain existing limits and do not
declare platform or release success from this report alone.
