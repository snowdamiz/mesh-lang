# Secondary review — independent concrete list verdict

**Disposition: conditionally approve scoped experimental dual-checker
native replay wiring.** No incorrect positive mathematical judgment was
identified in the inspected adapter. Require the primary and dependent
checkers to accept the **same** ordered definition closure, goal and
evidence, keep all existing replay binding checks, and retain the
reference verifier as default and as a mandatory live reference
cross-check wherever currently required. This is permission to wire and
qualify the narrow experiment, not a test receipt, general M3 admission,
formal Rust soundness theorem, or release approval.

## Scope and reviewed snapshot

Follow-up to [the inductive core review](inductive-core-review.md), with
particular attention to its D1–D4 findings and independent replay boundary.
I read the full [secondary adapter](list-independent-verdict.md) and
implementation, the primary list rules, the relevant dependent kernel
formation, conversion and List elimination code, the list formal assurance
contract, and the existing replay interfaces to identify integration
requirements. I did not re-audit Mesh extraction, arbitrary indexed
families, Nat elimination, runtime code or the external reference checker.
The formal assurance of the abstract list rules does not mechanically
establish the Rust translation or the dependent kernel's correctness.

HEAD was `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`; the checkout is
dirty. The following SHA-256 values identify the reviewed contents more
precisely than HEAD:

| File | SHA-256 |
| --- | --- |
| `compiler/mesh-verify-core/src/list_independent.rs` | `ba2f5d3a3e58df00baf15118ad697fa2e8311a9a39b4d9dff468c502c262076d` |
| `compiler/mesh-verify-core/src/list_proof.rs` | `3981fc617dac80d1e69a10c87a7137ba2534f091933e01557401e3a513c7e87a` |
| `compiler/mesh-verify-core/src/dependent.rs` | `05c63472c35aee44b4f55101d40514f6dc7a8c69899806266853133eb76ecfd8` |
| `compiler/mesh-verify-core/src/dependent/inductive.rs` | `090f25f4d3d6d36284d5f8260e12132b4e5dd379c31147a1ceceb494a04547d5` |
| `compiler/mesh-verify-core/src/list_replay.rs` | `6924735e638cd2c1638c757cb4cc1031b6fa878a8194d35b8d1ba09851364bfe` |
| `docs/native-verification/list-independent-verdict.md` | `f63ebc75b52ff341dd78f8b4a2f6bb3760d2d196451124c60b4595eb5e28f6ce` |

No builds, tests, installs, commits, worktrees or external checker runs
were performed. This report is the only file authored by this reviewer.
Examples are inspection-based arguments or proposed tests, not observed
executions. Recheck substantive changes to these inputs.

## Findings

| ID | Severity | Finding |
| --- | --- | --- |
| L1 | High (integration gate) | At inspection the module was not exported by `lib.rs`, and both replay dispatchers rejected list independent verdicts. Wire the same checked payload, without replacing canonical decoding, primary evidence checks, project matching or reference verification. Do not claim executed independent replay until this is qualified. |
| L2 | Medium (scope) | The second checker has narrower recursive-definition admission but a different conversion relation. It is a logically meaningful additional verifier, not a drop-in equivalent decision procedure for every primary artifact. Reject secondary failure as unverified; preserve ordinary replay and default reference behavior. |
| L3 | Medium (resource qualification) | Bounded visits, expression metadata and context depth do not meter all copying, allocations, or total process memory/stack/time. No focused independent budget/boundary regressions are present in this module's tests. Retain the bounded replay entry point, fail closed on process failure and qualify combined resource use. |
| L4 | Medium (coverage) | The hand-authored flags/append fixtures are useful but do not compare the same artifacts with the primary or actual extraction. Combined repeated Boolean specialization of several IHs, local binders in head annotations, nontrivial nested induction, scalar edge semantics and explicit resource failures need regressions. |
| L5 | Low (documentation) | The specification should distinguish metered exhaustion (returned error) from allocation/process failure (no positive verdict, not necessarily a recoverable Rust error). Clarify the distinct fixed translation, transform, and kernel allowances and that the 64-binder limit concerns the adapter's scope, not a universal kernel context limit. |

L1 is an integration gate, not a false proof. L2–L5 constrain qualification;
no logical repair to the reviewed adapter was identified as a prerequisite
to wiring. D1 from the earlier review is addressed in the current
`dependent.rs`: conversion no longer uses the pointer-identity shortcut,
and `dependent/tests.rs::conversion_budget_is_independent_of_sharing`
contains a targeted regression. That regression was not run here. D2–D4
remain relevant.

## 1. Exact typed model and structural recursion

[Prelude and helpers](../../compiler/mesh-verify-core/src/list_independent.rs#L37-L168)
construct a fresh List family with one Type(0) parameter, no indices, and
ordered constructors `nil : List A` and `cons : A -> List A -> List A`
after applying the parameter. The Unit family has exactly one constructor.
The prelude uses no axioms. In the append motive's scope A is at index 2
before abstracting the subject and 3 thereafter. In its step body
`A,xs,ys,h,t,ih`, the indices 5, 2, 0 are respectively A, h, ih.
Consequently its two equations are exactly append(nil,ys)=ys and
append(cons(h,t),ys)=cons(h,append(t,ys)). The checked List constructor
telescope contains the single direct recursive tail; the kernel obtains
that field and its IH from the family metadata, not from source-supplied
assertions.

[Term translation](../../compiler/mesh-verify-core/src/list_independent.rs#L295-L474)
preserves all four ground type constructors, including nested Lists.
All type annotations constructed from source types are closed. Every
ordinary term form has the same mathematical interpretation as in
[list-proof-judgments.md](list-proof-judgments.md):

- Variables resolve through the exact slot map; no name-based lookup.
  Nil carries the element type; cons requires the head to have that type
  and the tail to have List of it. Concat takes two matching list types.
- Integer literals are cast to their unsigned 64-bit pattern; dependent
  primitives implement wrapping negation/add/subtract/multiply and signed
  comparisons. Gt and GtEq reverse operands for Lt and Le; NotEq negates
  the matching Bool or Int equality. The Bool truth functions agree.
  Unit and List scalar comparisons are rejected, but propositional
  equality of those types is admitted.
- If uses a constant data motive with false arm the source else and true
  arm the source then. Let introduces exactly one value binder in its
  body. List case takes nil in the ambient scope and cons under head then
  tail, with a constant result motive and **no** IH. Both conditional and
  list arms are translated/typechecked even when inactive.
- Calls have the exact declared arity, positional argument types and
  return type. Distinct definition positions map injectively to IDs
  starting at 6, disjoint from the six prelude globals. The count bound
  excludes overflow. Forward references and ordinary self references
  fail; no external definition lookup occurs.

For a recursive definition
([lines 510–574](../../compiler/mesh-verify-core/src/list_independent.rs#L510-L574)),
let the designated argument be x : List(A), other parameters be y,
and the result be R. The accepted shape is a direct match on x.
The induced function has equations

- f(nil,y) = translation of the nil body with x := nil;
- f(cons(h,t),y) = translation of the cons body with x := cons(h,t)
  and every self call f(t,y) replaced by the recursive result at t.

The first branch cannot self-call. In the second, even a nested or dead
self-call must give exactly the fresh source tail level n+1 at the
designated position (n is the parameter count) and the original parameter
levels elsewhere. Arity is checked before replacing the call, so all
erased arguments are known typed variables and cannot conceal other
expressions. The IH/result binder is inserted in the kernel telescope,
not in the source variable telescope. Additional Let or Match binders
cannot shadow the old absolute levels. This also works when the decreasing
position is nonzero. There is no recursive global in the generated body.

Induction on the finite designated list length, and then on its
branch expressions, gives denotational correspondence for this restricted
recursive shape, assuming the modeled data and scalar semantics.
Earlier calls use already translated non-mutually-recursive definitions,
so the argument extends in definition order. It would not justify
replacing calls with changed non-decreasing parameters or an arbitrary
proper suffix by this same IH. Their rejection is appropriate.

The dependent kernel validates the prelude and each generated signature
and body before registering the global. No adapter type inference result
alone is accepted as proof. The List recursor's formation checks the
actual family application, constructor branch types, and the motive at
the tail; its reduction uses the exact constructor ID and saturation,
applies the branch to the actual fields, and recursively eliminates the
tail with the same motive and branches. This is the specific unindexed
direct-recursion instance of the prior review's structural argument.

## 2. Scope and exact goal invariant

See [slot operations](../../compiler/mesh-verify-core/src/list_independent.rs#L170-L271),
[goal reconstruction](../../compiler/mesh-verify-core/src/list_independent.rs#L475-L611)
and [entry point](../../compiler/mesh-verify-core/src/list_independent.rs#L782-L812).

An invariant at each traversal is that a slot denotes a term of its
closed type in the active dependent context. `Binder(level)` reads back
as index `depth-1-level`; levels are unique along that path. Adding a
binder does not change old level identities. The retained specialized
slot is a Bool literal or well-typed list constructor tree, or a fresh
binder in a motive. Recursively replacing an identity in these trees
implements simultaneous specialization without accidental replacement of
a newly introduced field or locally bound term variable. Fresh identities
are strictly above all previously active identities. Sibling scopes are
cloned, not merged. A specialized source slot remains usable in
annotations as its replacement, but is no longer available for another
elimination.

Every hypothesis stores the original goal parameter slots at a particular
instantiation and a proof binder for that equality. Reconstruction of
either endpoint uses **only** the original goal parameter slice as the
source telescope, even beneath newly introduced proof fields and
hypotheses. Thus a Let/Match binder at a source level coinciding with a
proof field level still appends to its own local term scope and reads back
with the correct dependent depth. Evidence annotations instead start
from the full active proof slot telescope. These are distinct operations.

The initial goal is formed independently of the proof as
`Pi params. Eq(A, translate(actual), translate(expected))`, with both
endpoints translated at the exact supplied parameter telescope and
required to have the same type. The closed proposition is formed and
checked to have sort Prop by `CheckedEnv::check_proof`; only then is the
wrapped evidence checked against it. No endpoint, goal telescope or
declaration is selected by the evidence. `check` has no success bypass.

## 3. Evidence correspondence

[Evidence translation](../../compiler/mesh-verify-core/src/list_independent.rs#L612-L759)
has the following mathematical interpretation, using P for the current
goal and H_i for each saved hypothesis equality.

- **Refl:** the generated term proves equality of the translated left
  endpoint with itself. Typechecking against P requires conversion of
  the requested right endpoint, not merely type equality.
- **Assumption(i):** the indexed proof binder must exist, and the kernel
  checks its complete equality type against P. No equality reflection
  or unrestricted assumption is available.
- **ConsCongruence:** for H_i : l=r at List(A), the head annotation is
  translated in the active scope and required to have type A.
  Define D(t) = cons(head,l)=cons(head,t). Both the head and entire
  left constructor are weakened under the new t binder by the
  binder-aware dependent shift. The carrier and element type are
  closed. The explicit transport has source D(l) by reflexivity,
  equality H_i, and target D(r). The requested goal must convert to
  that ordered target. Neither head matching nor tail equality is
  replaced by a caller assertion.
- **CasesBool(b):** introduce a fresh Boolean z for the motive and
  replace b consistently in all saved hypothesis slot maps and the
  goal. Build
  `M(z) = Pi h_0:H_0(z). ... Pi h_k:H_k(z). P(z)`.
  Branch construction replaces b by the corresponding literal and
  makes fresh hypothesis proof binders, in the same order as M.
  Old proof variables remain in the ambient kernel scope but the
  annotation lookup selects the newly abstracted ones. The resulting
  eliminator has type M(b); applying the original hypothesis binders
  yields precisely P(b). Both branches are checked, including one
  for which the specialized premises might be uninhabited. Proofs
  cannot silently reuse H_i(b) at the other Boolean.
- **InductionList(x):** the motive is the exact P(z) with fresh list
  z and all other slots fixed; nil proves P(nil), and cons extends
  the source slots by head and tail, with one kernel binder of type
  P(tail) after them. The IH type is computed *before* adding its own
  binder, in the tail-specialized field scope. The saved IH slots are
  copied from that tail scope, separately from the cons-specialized
  goal. The checked branch is therefore
  `Pi h:A. Pi t:List(A). P(t) -> P(cons(h,t))`, not P(x) ->
  P(cons(h,t)). Existing hypotheses may be retained only if independent
  of x.

The last independence test scans the original goal terms once for free
parameter references: in an absolute-level language, a local binder in
a Let/Match is at level at least the original parameter count, so it
cannot be a reference to one of those parameters. It then checks
whether **any used original slot in that particular saved hypothesis**
contains the selected active binder, including embedded occurrences in
constructor replacements. This is the needed syntactic independence
condition on the specialized hypothesis, not just an occurrence test on
the original goal or an index comparison with the current proof slot.
Closed types and ordered closed definitions add no free dependence.
Consequently retaining an existing proof binder under this induction is
valid. The check can conservatively reject a semantically independent
hypothesis whose terms mention x.

The dependent checker independently reconstructs the motive's actual
branch types, performs capture-safe substitution, and compares the
resulting types. These explicit terms do not rely on the primary
checker's inference, remap, normalization, provenance or evidence
functions. This is meaningful diversity in rule implementation, while
sharing source syntax, operators, compiler extraction, Rust and the
mathematical semantics. The adapter and the dependent kernel are
themselves trusted executable implementations, not verified translations.

## 4. Conversion is not decision parity

There are genuine coverage differences, as the verdict document says.
For example, define two distinct recursive functions on List(Int),
each matching its argument, returning nil on nil and
`Cons(head, self(tail))` on cons. On a neutral goal argument their
primary normalized calls keep distinct definition IDs; Refl alone
cannot compare them. After secondary translation their closed recursor
bodies are identical up to the erased self-call IDs, so their neutral
eliminators can convert. This is a true modeled equality but not evidence
that the primary accepted the artifact. Conversely, a provably decreasing
aliased tail, a nested suffix, or changing other parameters may be valid
for the primary and unsupported by this adapter.

Neither discrepancy implies a mathematical false positive. Both prevent
advertising parity or using secondary success as a fallback for primary
failure. Require the intersection of the checkers' accepted artifacts.
Definition closure and endpoints are unchanged even where definitional
conversion is more permissive.

## 5. Limits

The borrowed syntax adapter has 100,000 metered visits, a separate default
100,000-step budget for shifts used in transport, and another default
100,000-step kernel budget shared across all prelude, definition and
final proposition/evidence checks. Traversal depths are bounded at 128;
the adapter's active kernel level count cannot grow beyond 64. Raw
definition count is bounded before ordinal assignment. Every constructed
dependent expression has bounded expanded size (262,144) and depth
(128), and the checked environment caps declarations and expanded
environment syntax. Neither a failed translation nor a failed kernel
check reaches Ok.

These are independent bounds, not one 100,000-step global budget or a
wall-clock/memory/stack guarantee. For example, `Scope::replace` traverses
all live and saved slots; `Value::replace`, `contains`, derived Type/Scope
clones, vector operations and type comparisons do not individually charge
the adapter visit allowance. The retained slots/hypotheses and value
trees are structurally bounded by fresh levels and specialization, and
source types are validated before copying; these traversals still consume
real work. The direct borrowed API does not bound external construction
or destruction of arbitrary input ASTs. Ordinary infallible allocation
can abort. Process failure, deadline failure and metered exhaustion must
all mean non-success. In particular, do not widen the public serialized
entry point to generic deserialization of raw recursive syntax.

Existing [list replay](list-replay-format.md) preflights JSON, bounds
typed syntax, requires canonical bytes, checks requirement/goal metadata
and digest, and runs the primary with fixed limits. Keep those limits
when adding a dependent check; its tighter telescope and different
conversion costs can reject a bounded, otherwise correct artifact.
The parent's actual integrated tests must measure combined costs and
stack/space headroom rather than infer them from this review.

## 6. Wiring and remaining qualification

At inspection [lib.rs](../../compiler/mesh-verify-core/src/lib.rs) did not
export the module. [Detached replay](../../compiler/mesh-verify-core/src/bin/mesh-proof-replay.rs)
and [compiler replay dispatch](../../compiler/meshc/src/verify_native.rs#L145-L154)
still reject independent list verdicts. The recommended narrow change is:

1. Export and qualify the secondary module. On detached list verdicts,
   retain successful bounded `ListArtifact::decode` (or equivalent
   revalidation of an in-memory artifact), then call the adapter on
   that artifact's exact definitions, goal and evidence. A bare adapter
   call does not validate the requirement, format, digest, canonical
   representation or result-law root shape.
2. Preserve project-bound replay's exact regenerated requirement,
   definition and goal comparisons and existing fresh native checks.
   Check the **saved** evidence with both checkers; matching obligations
   does not automatically make the newly authored evidence identical.
   If reporting dual validation of the current source script, also
   check the regenerated evidence. Detached replay makes no project or
   reference claim.
3. The [live result-law path](../../compiler/meshc/src/verify.rs#L1430-L1536)
   already holds the primary-checked concrete triple. If extending its
   explicit native verdict, pass that exact triple by reference before
   discarding/exporting it, preserve deadline checks and the fresh
   reference verification. Do not replace the reference path or label
   ordinary native verification as independent.
4. Emit independent success only after every required check completes.
   Missing support, mismatch, invalid evidence, resource failure or
   checker disagreement is unverified, not a positive report, silent
   fallback or proof of inequality. No changes to ordinary replay,
   default reference verification, or unrelated calculi are justified
   by this review.

Before a positive integrated claim, the parent should run:

- The actual extracted flags and integer append artifacts through both
  checkers at the fixed default limits, including model/evidence
  mutations, unchanged source/project binding, and actual compiled
  behavior/reference parity for the supported source slice. Run both
  standalone and compiler replay dispatchers with and without verdict.
  Demonstrate failure of each required check prevents independent success.
- A recursive-definition matrix including decreasing parameter at a
  nonzero position, direct self calls beneath Let and Match, a
  same-typed original-parameter mixup, self calls hidden in inactive
  branches, helper calls and outer references to the reconstructed
  subject. Exercise intentional primary-only recursive shapes and the
  neutral-recursive conversion difference above.
- All scalar operators at signed boundaries (including MIN negation,
  overflow, Gt/GtEq operand order and NotEq) and all Bool truth tables,
  with explicit wrong-result and wrong-sort alternatives. These check
  this adapter's mapping, not just underlying primitive tests.
- Repeated Boolean specialization and nested independent induction with
  two old hypotheses. Exercise dependent-assumption rejection when the
  selected tail occurs only in a saved constructor slot, and successful
  use of a prior IH independent of a later fresh binder. For example,
  with parameters xs:List(Int), b:Bool, c:Bool, use a goal whose endpoints
  both denote `if b then (if c then xs else nil) else nil`; induct on xs,
  then split both flags and use tail congruence in the both-true branch
  with a head annotation `let k = Var(3) in Var(5)` (three parameters,
  two proof fields, then one term-local binder). Mutate head and
  hypothesis indices; add nonreflexive-by-conversion cases so that an
  unused or wrong premise cannot pass simply because another proof
  exists. Check ordered hypothesis endpoints and sibling isolation.
- Concrete translation/step/depth/context-limit errors, including
  64/65 parameters, nested lists, repeated Bool/induction branches,
  cumulative declaration work and a large proof transport. Verify
  default-limit acceptance of the intended small artifacts and
  non-success under exhaustion, bounded decoding and process deadlines.
  The current independent tests assert positive/negative fixtures and
  scope cases, but none explicitly expects TranslationLimit or a
  dependent step/size/depth error.

Run the focused checks and authoritative workspace/proof gates on the
actual integrated revision; this review supplies no execution receipts.
The earlier model extraction and source-program correspondence gates
remain open. No stronger claim of Lean parity, M3 completion, general
dependent Mesh proof admission, artifact authentication, or formal
verification of either executable checker follows.

**Bottom line:** the explicit dependent translation is a substantive
second implementation for the reviewed concrete list artifact fragment.
Scoped opt-in dual-checker replay may be wired and tested now, with
mandatory dual acceptance, existing identity checks and unchanged
reference defaults. The verdict document's rule correspondence is
supported by inspection, subject to the bounded fragment, resource
qualifications and shared trust boundary above.
