# Secondary review — independent first-order proof verdict

**Disposition: conditionally approve wiring the second checker for the
experimental first-order `--verdict` path, as an additional mandatory check,
not a replacement for the primary or existing reference verdict.** I found no
confirmed false-positive rule in the inspected ordinary checker. This is a
source-level mathematical/correctness review, not a test receipt, formal
soundness theorem, compiler correspondence proof, or release approval.

## Scope and snapshot

Follow-up to [the independent core review](core-independent-review.md),
especially C3 (independent executable verdict), C4 (limits), and C6 (narrow
proof fragment). Reviewed the entire secondary checker, its test source,
the primary ordinary proof checker, [core judgments](core-judgments.md) and
[secondary checker specification](proof-independent-verdict.md). Inspected
the first-order replay and compiler call sites only to identify integration
requirements; did not independently audit model extraction or reference
translation. List, dependent, scalar-certificate, runtime, and native-code
correctness are outside this follow-up.

The dirty checkout was at HEAD
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. Source hashes, rather than
HEAD alone, identify this review:

| File | SHA-256 |
| --- | --- |
| `compiler/mesh-verify-core/src/proof_independent.rs` | a54ad2018a39f8171fb247a303c643201712f619798785be69189d85920bf2d7 |
| `compiler/mesh-verify-core/src/proof.rs` | 93ecd4e80476f435a98d92e21578edcb5f83aea6a6402ae4fc9f052d87f8c28d |
| `docs/native-verification/core-judgments.md` | 6413879b8c3badf2e802ff75f06e6344a0209dabcd43d7e70f6893153f9e3d74 |
| `docs/native-verification/proof-independent-verdict.md` | 56023a57e5b2d04b70f5e39d2fd9d0bd4989735bf81f5dd8992a47cdce700a10 |
| `docs/native-verification/core-independent-review.md` | c14a98931d15623dfb0f225fd5f2cc9d0194df9da522102961ff746fb2207e77 |

No builds, installs, tests, worktrees or commits were made by this reviewer.
Examples below are inspection-based arguments or proposed regressions, not
observed executions. Re-review substantive changes and qualify the integrated
candidate with fresh parent-owned checks.

## Findings and disposition

Severity denotes contract impact; a high gate finding is not a demonstrated
false-positive rule.

| ID | Severity | Finding and disposition |
| --- | --- | --- |
| S1 | High (integration gate) | At inspection, `lib.rs` did not export the secondary module and the CLI rejected independent first-order replay. Its presence on disk is not a running independent verdict. Export, compile, test and wire both checkers on the exact requested evidence; retain the existing live reference path. |
| S2 | High (integration gate) | Secondary success means every **supplied** declaration checked; it does not establish the inventory, target, current project, or evidence freshness. Even an empty list returns success. Require the existing binding/structure/identity checks; distinguish saved artifact evidence from regenerated current evidence. |
| S3 | Medium | Primary and secondary resource accounting differ, and both use infallible allocation in places. This is not a logical disagreement or guarantee of recoverable exhaustion. Apply fixed caller limits, fail closed on either failure, and measure parity/resource headroom. Clarify the failure wording in the secondary specification. |
| S4 | Medium (coverage) | Broad differential fixtures are present, but combined binder/substitution/transport/case composition, precise resource boundaries, and verdict call-site behavior need explicit qualification. A paper review and source-visible tests do not replace running those tests. |
| S5 | Low (documentation) | The core judgment document's statement that recursive raw syntax does not implement generic Serde deserialization is stale: the current primary syntax derives it and directs callers to bounded replay preflight. Correct the document without weakening the decoding rule. |
| S6 | Low (documentation) | Secondary test comment at lines 1087–1088 says the other disjunct is reflexive equality, but it is actually `False`. The negative disjunct is appropriate; correct the comment. |

No soundness defect requiring a change to the reviewed second checker's
logical rules was identified. S1/S2 must be satisfied for a positive
experimental independent verdict; S3/S4 constrain qualification. The original
review's extraction, full reference parity, replay, formal assurance and
default-switch gates remain in force.

## 1. Formation and exact conversion

In [secondary source:146–319](../../compiler/mesh-verify-core/src/proof_independent.rs#L146-L319),
all term nodes store exact sorts; raw variable levels index the current
term-context vector and definition references use only checked global
definitions. The scalar signature agrees with
[primary source:434–496](../../compiler/mesh-verify-core/src/proof.rs#L434-L496)
and the judgment table:

- Bool, Int and Nat are distinct, and propositional equality requires equal
  sorts (including Nat). Scalar Eq/NotEq accept only Bool or Int, not Nat.
- Conditionals require Bool condition and identical arm sorts; both arms are
  formed before selection. Binary operands and unary argument are checked
  before folding. No dead branch admits an unbound or mistyped term.
- Neg, Add, Sub and Mul use wrapping unsigned words. The mapping from i64
  to its u64 bit pattern preserves modular arithmetic, including MIN
  negation. Flipping bit 63 maps signed order to unsigned order; all four
  ordered comparisons agree with i64 ordering. Bool operations agree with
  the two-element truth functions.
- Apart from unfolding closed checked definitions and reducing the specified
  literal operations/conditionals, open syntax is retained. No algebraic
  equivalence or special equality of distinct sorts is admitted. A closed
  definition normalizes to a literal by induction on term formation and the
  earlier declaration prefix. Nat is not interpreted as a finite u64 domain.

Proposition formation matches every constructor. Equality of normal forms
requires the same literal, operator, connective, ordered children, and
binder sort/kind, subject only to alpha equivalence. This is the same
conversion relation as the primary's reference-free absolute-level trees,
not a more powerful logic.

## 2. Binder identity, weakening and substitution

Relevant code: [binder and formation](../../compiler/mesh-verify-core/src/proof_independent.rs#L283-L319),
[substitution](../../compiler/mesh-verify-core/src/proof_independent.rs#L321-L375)
and [comparison](../../compiler/mesh-verify-core/src/proof_independent.rs#L377-L447),
contrasted with [primary transformations](../../compiler/mesh-verify-core/src/proof.rs#L349-L416)
and [primary evidence contexts](../../compiler/mesh-verify-core/src/proof.rs#L641-L683).

The representation invariant needed at an evidence call is that the active
term context contains distinct variable handles, free variable handles of
the requested formula and every active premise are drawn from that context,
and locally bound handles are not active free handles of those formulas.
Each raw binder formation allocates a new arena identity; reuse of an
already-formed quantifier during a proof is not fresh allocation, but its
identity is introduced only in its own body scope and popped on return.
Annotations are formed afresh, argument/predicate contexts are popped before
witness formation, and no checked theorem is inserted with free variables.
Generated implication/conjunction/disjunction goals combine already-formed
formulas in the same context with freshly formed annotations. Branches
cannot export a local binder. Closed global propositions are compared, not
opened using their global binder identities.

A way to relate this to the primary representation is to read each variable
handle back as its position in the active context extended by the
quantifiers on the current path. A free handle keeps its readback position
when fresh binders are appended; an inner quantified handle reads back at
the corresponding shifted level. Thus assumptions need no physical
weakening in the arena representation. Under this invariant:

- Alpha comparison starts with no paired binders. Matching quantifiers push
  a pair after checking sort and quantifier kind, then pop on return.
  Each occurrence must have the same index in the left and right pairing
  projections, or be unpaired on **both** sides and the exact same free
  identity. The two one-sided lookups are essential: neither raw handle
  equality alone nor a single-side membership test suffices. The code
  checks both, including for nested quantifiers. It has no unconditional
  same-handle shortcut for formulas.
- Substitution replaces exactly the target handle, checks its sort and
  rebuilds operations through the same typed constructors. All remaining
  handles are unchanged, and a quantifier binding the target is not
  traversed. Because the witness is typed in the outer context, none of
  its free identities can belong to the eliminated binder or an inner
  binder of the predicate. The insertion is capture-free without lifting.
  Readback establishes the same keep/replace/decrement behavior as the
  primary substitution. Renormalization after replacement is necessary
  and implemented.
- Forall introduction adds the goal's bound identity temporarily; originally
  active assumptions cannot have that identity free. Implication and
  disjunction assumptions are scoped to their respective subproofs. Both
  term and premise scopes are restored even when the subproof returns
  an error. Conjunction siblings use the same original contexts.

These are local representation and rule arguments, not mechanized
invariants or an implementation correspondence theorem.

## 3. Declaration dependencies and evidence judgments

[Declaration checking](../../compiler/mesh-verify-core/src/proof_independent.rs#L642-L674)
starts with empty local contexts, rejects duplicate keys in a single
structural-ID map and inserts only after full typing/evidence acceptance.
The exact module bytes and ordinal must match; neither display names nor
a hash-only comparison can identify a declaration. Definition and theorem
lookups distinguish kinds. The earlier-prefix invariant excludes self,
forward and cyclic references, including those hidden in dead scalar arms.
A failure aborts the entire call; no partially trusted environment escapes.

[Evidence checking](../../compiler/mesh-verify-core/src/proof_independent.rs#L491-L640)
covers all current ordinary constructors. The introduction rules require
the appropriate goal shape and check the corresponding child or children.
Reflexivity compares same-sort normal terms, not proposition-valued Bool
tests. Assumption/theorem references compare the exact well-formed goal.
Apply requires both the annotated implication and argument. Both
conjunction projections require a proof of the correctly ordered pair;
OrElim proves the annotated disjunction then checks the same goal separately
under each corresponding branch premise. FalseElim requires a proof of
False. None of these annotations authorizes a fact by itself.

ExistsIntro requires an exact-sort witness and evidence of the instantiated
body. Instantiate separately validates the quantified body in an extended
context, witness in the outer context, exact target instance, and universal
evidence. There is no arbitrary existential elimination or axiom introduced
by the secondary checker.

### Boolean cases

[bool_branch and dispatch](../../compiler/mesh-verify-core/src/proof_independent.rs#L462-L489)
and [BoolCases](../../compiler/mesh-verify-core/src/proof_independent.rs#L620-L637)
implement the same specialization as
[the primary](../../compiler/mesh-verify-core/src/proof.rs#L589-L627)
using identity rather than stored premise lengths. The selected active
handle must be Bool. Both literal substitutions affect the goal and each
active premise. An earlier premise formed before that binder cannot refer
to its identity, even if its own quantifier has the same original raw level.
Removing the handle from the raw-level lookup vector shifts subsequent
annotation levels without changing their surviving variable identities.
Premise indices do not shift; the old vector is restored between branches
and after checking. Nested splits therefore use the compacted context.
Shared fuel is not restored.

For any valuation satisfying the original premises, select the branch for
the actual value of the removed Bool. The corresponding substituted premises
hold under the restricted valuation; the checked branch supplies the
specialized goal, which has the original goal's interpretation at that
valuation. Both branches are mandatory. No case equality is asserted as
an extra premise and the first branch cannot specialize the second.

### Equality transport

[Transport](../../compiler/mesh-verify-core/src/proof_independent.rs#L597-L619)
matches [the primary rule](../../compiler/mesh-verify-core/src/proof.rs#L794-L813):
both endpoints are checked in the outer context at the declared sort;
the predicate is formed with a fresh last binder. The source and target
instances are independently substituted and normalized; the target must
compare to the exact requested goal. Evidence must check for the ordered
equality of the endpoints and for the source instance. Term sorts and
binder kinds are preserved. Substitution under internal quantifiers
cannot capture either endpoint; the equality justifies transport in the
specified simply sorted extensional term/proposition semantics. This does
not license transport of arbitrary dependent types or source effects.

## 4. Limits and documentation

[Visit and allocation](../../compiler/mesh-verify-core/src/proof_independent.rs#L129-L176)
charge a single fuel counter for declarations, raw nodes, semantic nodes,
fresh allocations, comparisons and explicit alpha lookup scans. Both
Bool branches share this counter and charge compaction work. Arena edges
point to already allocated handles; no input handle can manufacture a
cycle. Heights are bounded at allocation, and a shared replacement's
height is checked at its actual insertion depth (line 329). Comparison
traverses repeated substructures, charging the unfolded visits rather than
accepting on pointer identity. Proof depth and each subordinate traversal
are bounded separately by the configured maximum (hard maximum 128).
The active context is bounded by evidence/formation nesting; heights and
depth additions are small independently of raw level values.

Concrete accounting difference: for one declaration `True := Truth`,
`Limits { steps: 3, depth: 0 }` suffices for the primary declaration,
proposition and evidence visits; the secondary also charges proposition
allocation (four visits). The secondary rejects at three steps. This
follows directly from source, not a test run. More generally a secondary
arena retains intermediate nodes across the entire sequence, while the
primary often drops trees and charges copies. Both resource rejection
thresholds and peak memory can differ. No evidence of exact parity at the
default policy budget follows from a rule-level comparison.

The secondary document correctly distinguishes abstract visits from
wall-clock/byte limits. It should qualify its line 134 assertion that
resource exhaustion returns errors: **metered step/depth exhaustion**
returns errors, but ordinary Vec/BTreeMap pushes/inserts (e.g. lines
157, 174, 671) can terminate on allocation failure. The caller must also
handle process/internal failure as non-success; pin budgets rather than
letting an artifact choose them. Neither checker bounds external AST
construction/decode/drop or the entire combined native call stack.
Retain bounded canonical replay decoding, check deadline around the
additional work, and measure end-to-end memory, cumulative steps and
stack headroom. Map operations and allocator work are not fully metered.

The separate transport issue S5 is at
[core judgments:49–55](core-judgments.md#L49-L55) versus
[raw syntax derives](../../compiler/mesh-verify-core/src/proof.rs#L34-L39).
Direct generic deserialization is available at the type level, but is
not a supported untrusted entry point. The bounded artifact decoder is
still required. This is a stale specification sentence, not a newly
identified acceptance defect in the arena checker.

## 5. Integration recommendation (mandatory dual acceptance)

The secondary module imports only the shared public syntax/limits and
scalar operator enums; primary checker calls are in its test module only.
This is meaningful implementation diversity for this modeled calculus:
fresh handles versus numeric shifting, explicit alpha equivalence versus
derived tree equality, and unsigned word reductions versus signed Rust
operations. It is not independent elaboration or independent proof of the
semantics, and it shares the Rust toolchain.

At the inspected call sites:

- [lib.rs](../../compiler/mesh-verify-core/src/lib.rs) did not export
  `proof_independent`; export it for integration and focused tests.
- [Named live proofs](../../compiler/meshc/src/verify.rs#L731-L765)
  already use the primary native check and, under `--verdict`, the reference
  path. The no-export branch currently discards native evidence
  (`verify_logic.rs:279–286`). Retain the exact primary-checked ordered
  sequence from `logic.native_evidence()` whenever a first-order verdict
  is requested, even without `--emit`. Check complete named inventory and
  structural ID associations, then check the same sequence with the
  secondary implementation. Do not replace the existing reference call.
- [Authored result laws](../../compiler/meshc/src/verify.rs#L1424-L1492)
  return the exact closed primary-checked pair for first-order evidence
  (`verify_proof_native.rs:375–482`); scalar definitions have been inlined.
  Use its existing `result_proof_payload` singleton theorem wrapper
  (`verify.rs:481–503`) to give the second checker that same exact goal
  and proof, not a reconstruction with a different telescope or weaker
  proposition. Check the primary result too; if a common sequence API is
  used, check the same singleton with both. Keep the existing fresh
  reference model extraction and reference verdict. Lists retain their
  existing separate path; this checker does not validate list evidence.
- [Replay dispatcher](../../compiler/meshc/src/verify_native.rs#L146-L150)
  rejected first-order independent replay at inspection. The bounded
  `ProofArtifact::decode` already checks structure, bindings, canonical
  bytes, declared digest and primary evidence
  ([proof replay:605–625, 663–715](../../compiler/mesh-verify-core/src/proof_replay.rs#L605-L715)).
  Require secondary acceptance of those **same saved declarations** before
  reporting independent detached replay. A bare secondary call on a raw
  mutable artifact does not replace its existing structural/primary checks.
  Detached replay checks the artifact's stated obligations, not a current
  project or a reference verdict. Keep list independent replay unsupported
  unless it acquires its own qualified checker.
- [Project replay](../../compiler/mesh-verify-core/src/proof_replay.rs#L631-L660)
  additionally matches current requirements and ordered semantic declarations.
  That comparison intentionally excludes proof evidence. A second check of
  saved evidence alone is therefore not a second check of a newly authored
  script. Preserve current-project regeneration/primary checking and
  requirement matching; if claiming both implementations checked current
  authored evidence, run the secondary on the regenerated declarations too
  (named or singleton). Do not weaken current project match checks or alter
  the meaning of detached replay.
- [Report mapping](../../compiler/meshc/src/verify.rs#L319-L355) currently
  labels detached independent replay text as a scalar checker. Use
  calculus-appropriate wording for first-order replay. Live authored
  verdicts already use `reference_crosschecked` on success
  (`verify.rs:637–651`); preserve that truthful claim and distinguish dual
  native evidence checking from reference acceptance rather than implying
  the same code was used for both. Do not set an independent success flag
  merely because the user requested `--verdict`.

All required checks must succeed, under applicable deadlines, before
reporting positive independent status or publishing verdict-qualified proof
evidence. Secondary failure, disagreement, unsupported fragment, missing
target, or limit failure is unverified, never a positive result, silent
fallback, or a counterexample. First-order ordinary native behavior without
`--verdict`, existing default/reference verification, and scalar/list paths
must retain their current contracts. This review authorizes opt-in wiring
only, not changing the authoritative acceptance path.

## 6. Validation still needed

Inspected the fixtures in secondary lines 676–1437. They use separate
expected outcomes for both implementations (not primary acceptance as the
oracle), exercise every evidence constructor, operator/sort matrix,
literal results, scope and branch isolation, closed dependency ordering,
nested quantifiers, Nat witness mismatch, transport source/target/equality,
and resource limits. They include nested Bool cases and a theorem
instantiation/application, but not a combined scope stress test involving
transport during specialized branches. The low-severity comment S6 is in
the Boolean test: the actual `False` disjunct makes the assumption-only
route meaningful.

Recommended additions or explicit parent-owned checks:

1. Nested quantifiers of the same sort with swapped binder occurrences,
   positive alpha matches in distinct contexts, free-versus-bound mismatch
   in both directions, vacuous binder sort/kind mismatches, and repeated
   use of one earlier quantified fact under different extensions. Check
   evidence conversion itself, even when the requested proposition is
   independently provable by other evidence.
2. Combine middle-binder Bool specialization, premises formed before
   and after that binder, a subsequent split, transport under an inner
   quantified predicate with an outer witness, and theorem instantiation.
   Mutate a branch annotation's surviving level, target/source occurrence,
   or assumption index to ensure rejection. Test use of a theorem in one
   scope cannot introduce its binder identity into a sibling.
3. Positive same-ordinal distinct-module identities with different facts,
   wrong-kind/missing/duplicate IDs, exact-sort transport endpoints and
   definition references hidden in discarded branches; verify the entire
   declaration batch fails if any required theorem fails.
4. Exact zero/one and three/four step limits, zero depth, compare fuel on
   deeply paired binders, shared witness insertion at/over the height
   boundary, cumulative declaration budgets and nested Bool branch fuel.
   Treat resource differences as bounded non-success, not semantic
   mismatch; measure default-limit parity on the actual corpus.
5. End-to-end first-order live result and named-batch verdicts with and
   without evidence export, detached and project-bound replay of the exact
   payload, missing/wrong theorem associations, changed definitions and
   evidence, unsupported list replay, reference rejection, and explicit
   secondary failure/limit propagation. Demonstrate that neither primary
   nor reference rejection can be turned into verified by secondary success,
   and secondary rejection cannot be hidden by primary/reference success.
   Use focused tests first, then the authoritative workspace/proof gates
   on the actual integrated revision.

**Bottom line:** the independent ordinary proof checker is a reasonable
second implementation of the written first-order judgments. Require both
native implementations for an experimental independent first-order verdict;
keep the existing live reference cross-check and authoritative defaults.
This meaningfully advances C3 for this narrow modeled fragment, but does
not close model fidelity, full M2/M5 qualification, M6, or formal Rust
assurance. No claim that the reviewed code compiles or passes tests is
made here.

Only this review document was created; no external temporary or generated
files were created by this reviewer.
