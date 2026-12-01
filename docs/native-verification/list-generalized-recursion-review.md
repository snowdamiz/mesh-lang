# Independent review — generalized list recursion motive

**Disposition: approve the scoped definition-translation change by source
inspection.** No incorrect positive mathematical judgment, argument-order
error, escaping binder, unchecked recursive call or introduced axiom was
identified in the reviewed change. This widens the independently checked
definition fragment to permit changing non-decreasing arguments, not the
source evidence calculus or the entire primary list recursion language.
Retain dual acceptance wherever the independent verdict is required.
This review is not a release qualification, formal proof of the Rust
implementation or new execution receipt.

## Scope and snapshot

I reviewed the dirty diff and surrounding implementation of
[list_independent.rs](../../compiler/mesh-verify-core/src/list_independent.rs),
against the primary [list judgments](list-proof-judgments.md) and their
[list_proof.rs](../../compiler/mesh-verify-core/src/list_proof.rs)
implementation. I also inspected the relevant dependent kernel declaration,
elimination, reduction and final proof checks, the updated
[independent verdict specification](list-independent-verdict.md), and the
previous [secondary review](list-secondary-review.md). This is a focused
follow-up, not a fresh audit of replay dispatch, extraction, arbitrary
dependent families or source/runtime correspondence.

HEAD: `3e5b1e51f54954cbe0e384ad34cae2b9c553ec38` (dirty checkout).
SHA-256 of the inspected contents:

| File | SHA-256 |
| --- | --- |
| `compiler/mesh-verify-core/src/list_independent.rs` | `78a22e7e9d8c23db3189dc31fe7c036ab525ec513f8d38b28fe4859b44146850` |
| `compiler/mesh-verify-core/src/list_proof.rs` | `3981fc617dac80d1e69a10c87a7137ba2534f091933e01557401e3a513c7e87a` |
| `compiler/mesh-verify-core/src/dependent.rs` | `bd951054123c74f22cc200c9af5fa887977ada1627f9eb3a34400e77fcd9b55b` |
| `compiler/mesh-verify-core/src/dependent/inductive.rs` | `f0d873dcd7acd995fb2dc4e42326bfe1ece8fe2d1eddf402da037fa736500dc2` |
| `docs/native-verification/list-proof-judgments.md` | `8c58d6f33820b29bef438af642ec270c48b2147354c689e64e310479befa3ae5` |
| `docs/native-verification/list-independent-verdict.md` | `3bf36c1e2a43cab9b08b6fee88407eb5985261ef68e4bc94aab78ac211f813` |

The requesting parent reports nine focused core tests passing. I inspected
all nine test functions, but did not independently execute them. The
reviewed adapter diff passes `git diff --check`. No builds, tests,
installs, staging, commits or worktrees were performed or created by this
reviewer. This report is the only authored file.

## 1. Formation and mathematical correspondence

The primary structural recursion judgment marks the designated list
parameter Root, its direct cons tail Strict, and the other parameters
Unknown. Self calls require Strict provenance at the designated position,
but impose only ordinary typing at every other position. In particular
they do **not** require those arguments to remain equal to the original
ones. This follows both from the specification and from primary
`Checker::infer` (call and match cases, and Root initialization in
`check`).

The old adapter's fixed-argument result IH was inadequate for that wider
rule. The new translation
([definition](../../compiler/mesh-verify-core/src/list_independent.rs#L545-L618))
correctly uses function-valued induction.

Let the original declaration have n parameters, decreasing position d,
x : List(A) at that position, ordered remaining parameters y : B, and
result R. Here B denotes the telescope of the original parameter types
with position d removed, preserving order. All these source types are
closed, so moving them into a different binder context requires no
dependent substitution or lifting. In schematic notation:

```text
G      = Π y : B. R
M      = λ xs : List(A). G
base   = λ y : B. translate(nil_arm)[x := nil]
step   = λ h : A. λ t : List(A). λ ih : G.
           λ y : B. translate(cons_arm)[x := cons(h,t)]
           where self(...,t,...) becomes ih(other arguments)
f      = λ original_parameters.
           List.ind(M, x, base, step)(original other arguments)
```

The recursor has type G at every subject. Its kernel-derived branch
signatures are G for nil and A → List(A) → G → G for cons. Hence the
translated declaration still has the exact original parameter sequence
and result R, not a reordered signature or an externally exposed
function-valued result.

The defining equations after beta/iota reduction agree with the source:

- At nil, apply the base function to the actual non-decreasing arguments.
- At cons(h,t), apply the step to h, t, the recursion on t, and the actual
  non-decreasing arguments. Applying that recursive function to any
  independently translated argument tuple gives the value of f on t and
  that tuple, **not** on the original tuple.

A correspondence argument is by induction on the designated list length,
generalizing *all* other values at each length. Within a cons arm use
structural induction on its expression syntax, applying the tail IH for
each self call. This also covers self calls used as changing arguments to
other self calls: first interpret each such subexpression, then use the
same smaller-list IH at the resulting tuple. Growth or change in another
list argument does not invalidate the decrease. Earlier definitions are
handled in definition order. No assumption that another argument is
fixed, decreased, or independent of x is needed. The argument relies on
the pure, total concrete semantics of the primary list model.

## 2. Binder scope and positional ordering

[Scope and rebinding](../../compiler/mesh-verify-core/src/list_independent.rs#L217-L282)
maintain distinct source absolute levels and absolute kernel binder
identities; lookup converts the latter to `depth - 1 - level`.

For n original parameters and d designated, write q_j for the fresh
generalized binder corresponding to parameter j ≠ d. The actual scope
layout is:

| Context | Kernel binders (outer to inner) | Source slots (absolute levels) |
| --- | --- | --- |
| Outer | p_0, …, p_(n−1) | p_0, …, p_(n−1) |
| Nil branch body | original p, ordered q | n original slots; d denotes nil, every other j denotes q_j |
| Cons branch body | original p, h, t, ih, ordered q | n original slots; d denotes cons(h,t), every other j denotes q_j; h at n, t at n+1 |

In particular:

- `rebind_parameters` allocates kernel identities with `binder()`, not
  source slots with `push()`. It overwrites only the original
  non-decreasing slots, whose types are unchanged. It runs only on cloned
  definition-branch scopes without hypotheses. The original parameter
  scope is untouched; the decreasing slot remains specialized.
- Cons fields are appended to source slots **before** the administrative
  IH and generalized binders are allocated. Neither the IH nor generalized
  binders can be named by guessing a source level. Nested lets and matches
  append their locals at the correct next source slot and get fresh
  kernel identities; existing absolute source levels do not shift.
- All three ordering operations use ascending original parameter order
  excluding d: construction of the generalized Pi domains, allocation
  of replacement binders, and supplying arguments to both the IH and the
  finished recursor. `wrap` reverse-folds lambdas/Pis, making their
  outer-to-inner order exactly the domain order. The outer declaration
  wraps the unfiltered domain sequence.

For a concrete middle-position case with parameters (Int, List(Int), Int)
and d = 1, the step body kernel context is
`[p0,x,p2,h,t,ih,q0,q2]`. Its source slots are
`[q0,cons(h,t),q2,h,t]`. Thus source levels 0, 2, 3 and 4 map to relative
indices 1, 0, 4 and 3, and the IH is at relative index 2. A source let at
level 5 binds a new kernel level 8, not the IH or either q. At the outer
recursor application, the original other arguments are p0 and p2 in that
order (relative indices 2 and 0). This explicitly checks the case where
a same-typed parameter on either side of the decreasing argument could
otherwise be swapped without triggering a type error.

The apparent retention of the original p binders around the recursor
is harmless: branch terms use the fresh q's instead of those p's, and
x is reconstructed from the constructor. The nested source term
translation reads only from the resulting slot map. Closed annotations
do not accidentally refer to ambient parameters.

## 3. Recursive call admission and complete checking

The [self-call path](../../compiler/mesh-verify-core/src/list_independent.rs#L455-L494)
requires an active recursion record for the current definition, exact
arity, and syntactically `Var(n+1)` at the designated position.
That level denotes the fixed outer cons tail throughout all nested
expressions of the branch. Absolute levels and append-only local scopes
prevent another binding from impersonating that tail. The designated
index has already been checked to exist and be a list parameter; the
arity guard short-circuits before indexing the arguments.

All arguments, including the direct tail, are recursively translated
and compared with their declared types. Only the checked tail is
implicit in the generated IH application. All other translated
arguments are retained, even if later conversion erases an unused one.
There is no unchecked arbitrary expression at an erased argument position.
The same recursion context propagates into nested term syntax, including
both conditional/match arms and let values and bodies; nested matches
do not retarget the recursive hypothesis.

The primary checker necessarily assigns Strict to this direct tail
variable. The adapter remains a conservative restriction of primary
**definition formation**: it rejects recursion on the root, arbitrary
constructed arguments, aliases of the tail, or deeper suffixes in the
designated position, regardless of their eventual values. Self calls
in the outer nil arm, or in a definition without a designated argument,
have no active recursion record. A call to any later definition is
rejected; valid earlier calls preserve all argument positions. There is
no newly permitted mutual recursion or opaque self-reference.

Both the nil and cons branch types must match R. Every supplied
definition is translated, including definitions unused by the goal.
Early translation failure ends the check; successfully translated
declarations undergo full kernel checking.

## 4. Kernel acceptance and proof boundary

The prelude still consists exclusively of checked List and Unit inductive
families and a checked induction definition for append. The new motive
uses ordinary Pi and Lam nodes, and the recursive call uses a local IH
and App nodes. Nothing inserts an axiom, theorem stub, arbitrary
hypothesis, or recursive global.

In [dependent/inductive.rs](../../compiler/mesh-verify-core/src/dependent/inductive.rs#L320-L465),
the kernel determines the actual family and instantiated parameters
from the subject type, checks the motive against the family-to-sort
type, and reconstructs a branch type from each checked constructor
telescope. The IHs follow all fields and are derived from the motive at
the actual recursive fields (here only the List tail). It checks every
branch against its reconstructed type. Reduction selects a fully
applied constructor of the checked family, applies the branch to its
fields, then applies the same elimination on the recursive tail. This
supports the exact function-valued IH and equations above without
assuming them as axioms.

[CheckedEnv](../../compiler/mesh-verify-core/src/dependent.rs#L706-L854)
validates each declaration against the already checked prefix before
inserting it. The adapter's final
[`check`](../../compiler/mesh-verify-core/src/list_independent.rs#L826-L855)
forms a closed Pi over the original goal parameter types, with Eq of
the supplied actual and expected translations. The kernel checks that
this proposition has sort Prop and checks the translated evidence
against it. In particular Refl carries the left endpoint, but can
succeed only when its equality type converts to the proposition
including the requested right endpoint.

The generalized motive is only for **computing definitions**. It does
not change the source `Evidence::InductionList` rule: that still fixes
other goal parameters, constructs the exact tail equality IH, and
rejects dependent old assumptions. Bool cases, assumption lookup,
ordered congruence transport, and final target checking are unchanged.
A closed wrong equality is not accepted just because a general
recursive function was admitted.

As before, dependent definitional conversion can prove valid equalities
that primary conversion cannot establish (e.g. convertible neutral
eliminators instead of distinct stuck recursive globals). The result
of this review is mathematical correspondence for the admitted
definition shape, not equality of the two algorithms' accepted
evidence sets. Do not treat independent success as a fallback for a
primary rejection.

## 5. Regression evidence and remaining qualification

The changed tests are relevant and their expected results agree with
the source equations by inspection:

| Test coverage | Review |
| --- | --- |
| Accumulator reverse and wrapper | Primary and independent checks are asserted for [1,2] → [2,1]; the independent check is also required to reject the unreversed result. |
| Changing parameters on both sides of d | (10,[3,5],2) evolves to (13,[5],3) then (18,[],4); nil returns 18−4 = 14. The source let and distinct arithmetic on same-typed surrounding arguments exercise capture and ordering. Both checkers are asserted. |
| Specialized original list as changing argument | Passing the reconstructed original subject at each recursive step produces [2] from [1,2]; this exercises the specialized slot, not an unchanged outer list. |
| Nested calls on the same strict tail | For f(h::t,a)=f(t,f(t,h::a)) and f([],a)=a, f([1,2],[])=[2,2,1]. Both calls descend on t and the inner result must survive as the outer accumulator. |
| Negative recursion/type cases on an otherwise reflexive goal | Malformed unused definitions, wrong arity/type/level, root/constructed/aliased/deeper tail, wrong match subject, nil-arm or hidden nondecreasing calls and inactive ill-typed argument arms fail. This is important because checking the goal alone would not detect those definitions. |
| Existing flags, append and proof-scope tests | Retain no-other-parameter induction, fixed other arguments, wrong evidence/endpoints, typed nested local scopes, dependent-assumption rejection, Bool specialization and nested independent induction. |

The last two positive changed-argument subcases (specialized subject,
nested strict call) currently assert only independent acceptance.
Useful future non-blocking regression additions: assert the primary
verdict on those exact artifacts and reject explicit wrong endpoints;
add a wrong-result mutation to the middle-position arithmetic fixture;
exercise a positive direct-tail call underneath a nested match and
inside a changed argument involving an earlier helper. A symbolic goal
using changed arguments and an ordinary source induction proof would
also complement the existing closed accumulator examples. These are
coverage improvements, not identified correctness defects or tests run
by this reviewer.

### Remaining restrictions

- The adapter still requires a designated list parameter and a direct
  outer match on it (even for a declared decreasing function that never
  self calls). The primary provenance rule admits more general body
  shapes, let aliases, nested proper suffixes and certain joined Strict
  expressions. The adapter must continue to reject unsupported shapes.
- Source types remain concrete, closed Bool/Int/Unit/List types. The
  argument for using the same domains in different scopes does not
  extend to arbitrary source-dependent telescopes.
- Function-value generalization adds administrative binders and
  conversion work, even if a source parameter happens to be unchanged.
  With n parameters, the initial cons-body scope depth is
  n+3+(n−1)=2n+2, before nested locals. The 64-binder adapter bound thus
  rejects n > 31 for this shape (and smaller definitions may fail other
  limits). This is a safe coverage/resource cost, not a logical error.
  Translation visits, dependent transforms, expression bounds and the
  shared kernel budget remain separate limits. Exhaustion is non-success;
  process/allocation failures are not necessarily recoverable errors.
- Prior resource and integration qualifications remain in force,
  including bounded decoding, exact source/model/goal identity, both
  required verdicts, fail-closed handling of errors and disagreement,
  and unchanged reference-verifier requirements. No conclusion about
  arbitrary Mesh extraction, runtime behavior, general dependent Mesh
  proof admission, full Lean parity, or release readiness follows here.

**Conclusion:** the function-valued motive, source-slot rebinding and
ordered IH application implement the intended relaxation exactly within
the direct-tail adapter fragment. No blocking source-correctness
finding was identified. The updated independent-verdict specification
accurately describes the change; the older review's fixed-other-argument
restriction is superseded for this fragment, not its remaining proof,
resource and trust-boundary qualifications. Recheck any further
substantive changes and use fresh authoritative workspace and proof
gates before making integrated or release claims.
