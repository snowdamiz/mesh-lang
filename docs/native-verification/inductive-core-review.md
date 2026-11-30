# Independent M3 inductive and list core review

**Disposition: conditional scoped preview; not M3 acceptance.** I found no
incorrect positive typing/proof judgment in the inspected rules of the
concrete list checker or the isolated dependent checker. The latter has a
representation-sensitive conversion budget (D1 below). Keep the dependent
checker isolated; there is not yet a checked Mesh admission path for it.
The concrete list result-law fragment is suitable for explicit experimental
opt-in from the perspective of this rule-level review, conditional on the
parent's tests of source/model correspondence, negative cases and reference
comparison. Unsupported inputs and all checker errors must remain
unverified. Neither a default switch nor an independent replay or formal
Rust soundness claim follows from this review.

## Scope and evidence

I read [AGENTS](../../AGENTS.md), the [native verification
plan](../native-verification-plan.md), the M1–M3 [proof migration
design](proof-migration-design.md), the M2 [core judgments](core-judgments.md),
the [dependent judgments](dependent-core-judgments.md) and the [list proof
judgments](list-proof-judgments.md). I inspected the following implementation
and its focused test source, and checked the boundary to the compiler list
adapter, not the full source extraction implementation.

| Reviewed implementation | SHA-256 of working-tree content |
| --- | --- |
| [dependent.rs](../../compiler/mesh-verify-core/src/dependent.rs) | `8a3445bdfd1dea5a8c759e83b32cce133e65b69ba78b6c6882dd59b557fcb4a4` |
| [dependent/inductive.rs](../../compiler/mesh-verify-core/src/dependent/inductive.rs) | `7d42fefa60cf45b70cd6156533941cd7d1d3c62f4a14d57cf84583ad3af6f044` |
| [list_proof.rs](../../compiler/mesh-verify-core/src/list_proof.rs) | `be9625b44bbc139b1aef6ef7c3d6e676f2395585cc95e40133faf303a6dcf940` |

This is a read-only source and mathematical judgment review on a shared
development checkout; the only authored file is this report. No builds,
tests, external checkers, commits, installs or worktrees were run or
created by this reviewer. Test references below identify assertions in
source, not observed passing receipts. Changes to these inputs require
rechecking the affected arguments. The M2 [formal assurance
development](proof-formal-assurance.md) does not cover these M3 extensions.

## 1. Dependent core: formation, conversion and declaration integrity

| Judgment | Inspection | Verdict |
| --- | --- | --- |
| Universe formation | `dependent.rs:725–768` | Distinct encoded sort levels; `Sort(i):Sort(i+1)` below the ceiling; Pi into Prop impredicative, otherwise maximum encoded level. No Type-in-Type, downward coercion or general cumulativity. |
| Local lookup and binders | `dependent.rs:170–230,390–483,734–785` | Telescope domains stored in pre-binder scope; lookup weakens by index+1. Substitution replaces precisely cutoff, weakens the argument across intervening binders, and decrements outer indices. Only Pi/Lam body and third Let child extend cutoff. Eliminator motive and branches are explicit terms in the same scope. |
| Application and let | `dependent.rs:769–785` | Argument/value checked before instantiation; let checks body under an assumption, not reflection of value equality. Conservative rejection of some dependent lets is consistent with the judgments. |
| Equality and transport | `dependent.rs:843–875,950–966` | Carrier formation and both endpoints checked; motive's actual Pi domain and sort-valued codomain checked; evidence at the ordered equality, value at actual left motive application. Refl reduction is justified by convertibility of the typed endpoints, not by any neutral equality hypothesis. |
| Primitive computation | `dependent.rs:832–842,1014–1058` | Arity and each argument type checked. Signed word comparisons, wrapping Int operations; bounded Nat computation errors rather than wraps. No scalar-to-Prop cast. |
| Environment / authority | `dependent.rs:490–663` | Exact ID lookup; signatures and bodies validated before insertion, theorem types separately constrained to Prop. No unchecked environment mutation or open-to-closed handle conversion. Comparison of handles requires the same borrowed environment. |
| Conversion | `dependent.rs:232–270,878–1012` | Beta/zeta/delta and typed transport/iota, then structural comparison of heads and children's syntax. Distinct globals remain distinct when opaque. Structural comparison includes eliminator family, kind, result sort and branch count. No proof irrelevance, equality reflection or arbitrary equational rewriting. D1 concerns limits, not the equality relation. |

The encoded universe convention is important: the type of an
ordinary data type is `Sort(1)`, not `Sort(0)`. Prop is itself
a type with type `Sort(1)`; it is not evidence of an arbitrary proposition.
The implementation allows `Sort(8)` to appear as a synthesized type but
rejects direct inference on `Sort(8)`. This is a conservative finite
cutoff, not a collapsed universe. Correspondence with Lean's cumulative
universe elaboration is still outside this implementation.

The shared checkout advanced during review to add primitive dependent Bool
case analysis and public bounded syntax transforms. The table references
the updated snapshot above. The Bool eliminator (dependent.rs:803–827,
916–940) checks its exact sort-valued motive, Bool subject and both branches
at the respective literal motive applications, including a discarded branch.
It synthesizes the motive at the actual subject and reduces only on a Bool
literal. All four children are covered by syntax traversal, positivity and
structural comparison; no implicit binder is introduced. The helper functions
shift and substitute (456–483) return untrusted syntax, check input depth
and use checked cutoff/index arithmetic. Open reduction APIs
(inductive.rs:447–474) validate the telescope and expression before
reduction and likewise return syntax, not proof handles. These additions
do not introduce unchecked proof admission. New focused test source covers
these cases, including malformed unselected branches and syntax limits.

The conversion proof obligation is preservation of typing by weakening,
substitution and each reduction, plus congruence and constructor/family
head injectivity for opaque declarations. The inspected implementation
uses untyped structural conversion after independently checking expressions;
the positive equality judgment is consequently justified only under those
invariants. I did not establish confluence or normalization of the full
dependent calculus. Bounded execution is not a replacement for such an
argument, and a failed conversion is not an independent proof of inequality.

## 2. Single families: positivity and universe discipline

Review of `dependent/inductive.rs:25–133,172–226`:

- The family arity is closed and checked before its ID becomes visible.
  Parameter and index domains cannot refer to the new family, and earlier
  globals cannot refer forward to it. Only the arity is provisionally
  installed, never the constructors or eliminator. Failure discards the
  whole environment. Constructor IDs cannot alias the family, a preceding
  global or another constructor in the same block.
- Each constructor domain is checked in the parameters plus preceding
  fields. A raw recursive occurrence must be a fully applied family
  at uniform parameter locals, with family-free index operands. The
  family-occurrence walk visits every child including binder annotations,
  arguments, branches, and the family ID on an eliminator. Negative,
  nested, partially applied and nonuniform direct occurrences do not
  pass that check. Result applications have the exact family head and
  parameter identity and checked dependent index arguments. Their
  fields are not checked in a context containing independent index binders.
- The check is more conservative than the main design's positivity modulo
  conversion: e.g. even a beta-redex around a direct recursive field is
  rejected. Under the ordered closed-environment invariant, older
  transparent definitions cannot introduce the fresh family ID during
  unfolding; they can only propagate occurrences already supplied in
  their argument syntax. A direct recursive field local stands for a
  value of the opaque family, not a type alias for it. The intended
  polarity argument relies on that typed distinction and scope invariant;
  source-level alias resolution must stay outside this raw kernel check.
  This is not a general positivity checker for mutually recursive
  families, abstract higher-order signatures or arbitrary nested
  recursion. I found no accepted negative occurrence in the admitted
  direct-field rule.
- Constructor field formation is checked even when the constructor may
  be unreachable. A data family's fields cannot have a sort higher than
  the family's declared sort. Higher-universe parameters/indices are not
  unrestricted higher-universe payload fields. Prop families may have
  larger fields but all their elimination motives must target Prop.
  Equality transport remains the separately specified equality rule.
  The isolated implementation deliberately also rejects large elimination
  of empty Prop families (more restrictive than the larger M3 design's
  empty elimination exception).

No wider positivity or universe-elimination rule should be inferred from
the availability of the raw `InductiveFamily` syntax. The family and
constructor signatures are checked, and the inductive admissibility
principle itself remains part of the trusted rule set.

## 3. Dependent motives, indices, IHs and computation

Review of `dependent/inductive.rs:228–430`:

Let P be the subject's actual parameter tuple, I the family index
telescope, D a constructor field telescope of length n, and r its
result-index tuple.

1. Inference checks the subject and weak-head reduces its synthesized
   type to the exact family application. This derives P and the actual
   subject indices; the eliminator does not take independently trusted
   index annotations. Parameter substitution into the closed arity
   removes the outer Pi binders in order. The remaining index domains
   retain their dependencies on preceding index locals. Under all index
   binders the parameters are weakened by the index count, and fresh
   locals are in declaration order. Thus the constructed type is
   `Π I[P]. Π z:F P I. Sort(j)`, not a nondependent approximation.
2. Each branch starts from its checked constructor signature instantiated
   on P. After peeling exactly n domains, its result indices are in
   the scope of all n fields. The target applies the motive weakened
   by n to those indices and the actual constructor with P (also
   weakened by n) and the ordered field locals. Every constructor has a
   branch, even if its indices cannot coincide with the specific
   subject's current indices. The complete branch type is checked for
   formation before checking the branch term.
3. For a directly recursive field at zero-based position k, its domain
   was scoped before its own binder. Weakening by n-k places the
   domain in the all-field context; its subject there is
   `Local(n-1-k)`. The derived IH uses that field's actual index tuple,
   not the result tuple of the parent constructor. Each IH is further
   weakened by the number of earlier IHs since the new ones follow all
   fields. Finally the branch target is weakened by the total IH count.
   This matches the written branch judgment, including multiple
   recursive fields and dependent later fields. There is no general
   motive or proof hypothesis supplied by the caller outside ordinary
   checked dependent syntax.
4. Iota matches the designated family's actual constructor ID and exact
   saturation. It applies its branch to the actual fields (not the
   parameter arguments), then for induction constructs one recursive
   eliminator per stored recursive field, in the same order as typing.
   The motive and branches are unchanged. The parameter uniformity
   check and subject's well-typed family application justify reusing
   that motive for each recursive field. Case omits the recursive
   eliminations. Neutral subjects remain neutral, including cases
   with indices that look concrete but no constructor evidence.

The structural recursion argument is on the directly recursive
constructor descendants: the rule grants no IH for the entire subject,
arbitrary field, or reconstructed value. Global definitions are still
nonrecursive; iota is the only new recursive computation. This supports
the intended structural functions without general fixpoints, subject
to the usual typing-preservation obligation for the recursor. In
particular, substituting actual arguments into a branch must give
the instantiated constructor motive, using family parameter and index
conversion obtained from the checked subject type. No raw index
matching can select a branch or fabricate a proof.

Existing [dependent tests](../../compiler/mesh-verify-core/src/dependent/tests.rs)
cover generic lists/trees, order of two recursive IHs, dependent Vec
motive and index, normalization/rechecking of a Vec proof, dependent
parameter and two-index telescopes, Prop elimination restrictions,
recursive Prop induction, malformed branch types, invalid positivity
and resource rejection. I recommend the additional combined cases in D3
below before expanding the kernel scope.

## 4. Concrete list fragment: recursion and evidence

The [list checker](../../compiler/mesh-verify-core/src/list_proof.rs) is
a separate first-order calculus, not a compiler elaboration into the
dependent checker.

### Typing and structural recursion

`infer` (lines 195–324) independently checks all term branches and
arguments, including those that evaluation discards. Definitions are
checked in order before checking the goal. Only a current-definition
self-call with a declared list decreasing parameter is exempt from
the prior-definition visibility rule. All self-call sites, including
arguments and inactive branches, receive the same provenance check.

The provenance invariant is relative to the original designated list
parameter: Root is a suffix (possibly itself), Strict a proper suffix,
Unknown no claim. Only a match on a known suffix grants Strict to its
fresh cons tail; the head is always Unknown, even when it is itself a
list. A let preserves the proven origin, joins require both branches to
support the claim, and constructors/concat/calls do not invent origin.
An earlier checked helper call has no privilege here. Induction over
the syntax establishes this invariant on concrete valuations, with
the match tail considered only in the nonempty branch. Therefore all
self-calls strictly decrease list length, including when other
parameters vary, and calls to earlier IDs decrease the outer
definition-order component of the lexicographic measure. I found no
mismatch between this rule and the implementation.

### Substitution and equality

`remap` (lines 331–379) shifts absolute local levels at or above the
source outer-context length to the destination context. Each replacement
is inserted simultaneously, not recursively re-substituted; its own
local binders shift by the number of intervening binders. Let body adds
one binder, cons branch adds two, and their other children add zero.
Call unfolding replaces all parameters; let/match removal replaces
the removed binder(s); proof specialization instead retains parameter
slots. These operations preserve the scope of independently checked
syntax. Definition unfolding uses only the declared ID and checked
arguments. Recursive calls on neutral decreasing arguments remain
neutral; full constructor-shaped arguments may unfold. Equality
is structural equality of the resulting typed term syntax and makes
no assumption about unrelated neutral calls. The reduction rules for
the pure total list model and wrapping scalars preserve semantics.

### Proof assumptions and branch specialization

`check` starts with an empty assumption context (lines 773–841).
`evidence` (lines 671–769) admits only the following:

| Proof rule | Why the premises suffice |
| --- | --- |
| Refl | Two normalized endpoints are structurally equal; no premise or asserted equality is injected. |
| Assumption | Both endpoints independently convert, in order, to an existing internally derived hypothesis. |
| Cons congruence | Typed head annotation is specialized, then must equal the head of both goal endpoints. Both tails must equal the ordered endpoints of the selected existing hypothesis. |
| Bool cases | The available slot has Bool type. Both branches are checked; the goal, all hypotheses and existing replacements are specialized on the same literal. |
| List induction | Available list slot, existing assumptions syntactically independent of the chosen variable; nil proves the exact base instance; cons creates fresh head and tail slots and one new hypothesis for the original motive at the tail, then checks the motive at cons(head,tail). |

The independence check scans free levels using the same scoped remapper.
It is essential: a previous hypothesis that depends on the new induction
variable cannot be silently assumed at a different value. Branch
contexts are copied, specialized slots cannot be eliminated again, and
the internally constructed replacement map is updated on each subsequent
specialization so annotations referring to retained slots continue to
mean the branch values. The original goal and hypotheses are specialized
directly, rather than accepting evidence-supplied branch goals.
Independence of a hypothesis from a variable is evaluated on the already
specialized hypothesis, not its pre-branch source spelling. I found
no ungrounded hypothesis or variable escape through this API.

The [list unit tests](../../compiler/mesh-verify-core/src/list_proof/tests.rs)
include the authored flags induction, integer append congruence,
implementation/evidence mutations, aliasing of proper suffixes, bad
recursion and dead arms, match/let capture, nested induction dependency
rejection, specialized slots, ordered hypothesis/congruence and default
limit errors. They support the intended review scope, subject to actual
execution by the parent.

## 5. Findings and remaining gates

### D1 — Medium: budget outcome depends on expression sharing (dependent core)

**Confirmed by source inspection; not a false proof.**
`dependent.rs:986–992` charges one visit then returns immediately for
pointer-identical Arc expressions. Equivalent separately allocated syntax
instead pays weak-head and structural comparison cost. For a mathematical
regression test, check two separately allocated occurrences of the same
Nat literal at the same shared expected Nat type. A fresh two-step budget
is sufficient for a checked handle compared with itself (one tick for
its type, one for its expression); comparison with the separately
allocated checked occurrence exhausts the same allowance. Identical syntax
can therefore have different limit outcomes across representations.
The recurrence is deterministic for a fixed realized DAG, not
necessarily for canonical expanded syntax. The existing repeated-budget
test repeats the same expression handle and does not test this distinction.

This shortcut is logically valid under a common scope and creates no
new equality; it only changes cost. Before claiming deterministic
portable limits or adding dependent replay, either remove the identity
shortcut, charge an invariant comparison cost, or define canonical
sharing as part of the representation and meter its construction.
Add a shared/unshared syntax regression at a tight budget. For the
current isolated experimental API, document the qualification explicitly;
do not let any resource error become a positive result.

### D2 — Scope limitation: end-to-end resource guarantees not established

The dependent expressions have private immutable children with fixed
expanded-size and depth metadata; family arity/count and environment size
are capped, all main recursive visits are charged, and no unlimited
global unfolding loop was identified. List checking shares the step
counter across all definitions, normalization, substitutions, and proof
branches, and measures generated forms. Its borrowed Box-based input
syntax deliberately does not bound caller allocation/destruction or
generic decoding. Per-traversal depth is not a measured process stack
bound (a proof traversal can nest term traversals); the abstract fuel
also is not a wall-clock or aggregate memory budget.

That is consistent with the standalone judgments' exclusions, but is
not sufficient for exposing arbitrary recursive serialized input. Require
bounded decoding/construction, combined stack/space stress tests and
outer request limits when introducing replay or widening the compiler
adapter. Test maximum admitted context and branch width as well as
recursive depth, with explicit resource errors; keep decoder failure,
process failure and budget exhaustion unverified. No new replay path
is authorized by this review.

### D3 — Coverage gap: combined inductive dependency and preservation tests

Separate tests of multi-index cases, recursive Vec and two-recursive-field
Tree do not fully exercise their interaction. Add a checked family with
dependent multiple parameters/indices, multiple direct recursive fields
at different indices, and a nonrecursive field following a recursive
field. Use open parameters and a motive depending on all indices and the
subject, checking the result before and after iota and the corresponding
neutral case. Mutate branch IH order/type or actual index and assert
rejection. Also cover prior transparent definitions used in a
family-free field/index and conservative rejection of a recursive
occurrence wrapped in transparent/beta syntax; test small indexed
families with high-sort indices and explicit rejection of high-sort
data fields. These are recommended coverage additions, not identified
false-positive judgments.

For list proof, add combinations of a proof annotation containing its own
match binder beneath multiple specializations, and nested independent
induction where existing replacements depend on a newly specialized
variable; check both correct and wrong hypotheses. Existing unit tests
cover separate portions of these cases. Keep the regression expectations
at the exact judgment/error granularity, not just process exit codes.

### D4 — Material M3 gap: model fidelity, parity and assurance

The dependent module currently has no Mesh elaboration, canonical replay
schema or project binding. It cannot certify generic/indexed source
declarations merely by accepting analogous raw syntax. The concrete list
adapter ([verify_proof_list.rs](../../compiler/meshc/src/verify_proof_list.rs))
does call the list checker over compacted dependency-ordered definition
IDs, exact model root calls and independently elaborated evidence.
That does not establish that the shared model accurately represents
the compiled program, including list pattern order, native binding,
discarded expressions/effects and checked declaration identities.
The authored list e2e test source covers flags proof and implementation
mutation; the core also has append tests. The parent must run the
actual intended native and reference corpus checks and compiled
execution comparisons for the exposed slice. No stale results establish
this gate.

M3 is not complete: generic/dependent Mesh elaboration, dependent
suffix generalization, impossible-constructor handling, Sigma/subtype,
sort/permutation and full expected rejection corpus parity remain
distinct work. The larger design also specifies reviewed additional
logical/data principles not present in this isolated fragment. No
fallback may turn native rejection or missing stronger assurance into
a native verified verdict. Keep the validated reference path as
production default; native authored proof verdict/replay claims must
have their separately specified assurance, not a second invocation of
the same checker. Nothing here establishes formal verification of
the executable Rust implementations, of source extraction, or of
the eventual shipped toolchain.

## Final recommendation to the parent

Proceed only with the explicitly selected, bounded concrete list
result-law experiment and fail-closed handling, provided the parent
obtains fresh focused and integration evidence and confirms the exact
source-model correspondence for the supported fixtures. The isolated
dependent module may continue as reviewed experimental research syntax
and checked handles, not as a native Mesh proof-admission or replay
authority. Qualify/fix D1 before claiming representation-independent
limits, and retain D2–D4 as scope/assurance gates for expansion. No default
switch, release claim, M3 parity claim or Rust formal-verification
claim is supported by this source review.
