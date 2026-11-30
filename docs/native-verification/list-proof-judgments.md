# Native list result-law judgments (M3 experimental fragment)

This document specifies the bounded checker in
[`mesh-verify-core::list_proof`](../../compiler/mesh-verify-core/src/list_proof.rs).
It is a rule-level specification and rationale, **not** a mechanized
soundness proof of the Rust implementation or of Mesh program extraction.
The reference path remains authoritative until the independent review,
translation fidelity, native execution and differential gates are met.

## Interface and trust boundary

`check(definitions: &[Definition], goal: &Goal, evidence: &Evidence,
limits: Limits) -> Result<(), CheckError>` validates every supplied definition,
both terms of the goal, and the requested proof. The definition index is its
absolute position in `definitions`; there are no names, implicit references,
external axioms, or injected assumptions. A goal is an equality of two typed
terms in its supplied parameter telescope. Success means equality for all
values of those parameters in this model, not that the caller supplied the
correct executable program. The caller must establish the definition IDs,
parameter and result signatures, admitted concrete types, and correspondence
of both the implementation and the law to the checked Mesh model. Effects,
foreign calls, unsupported patterns and any unknown data semantics must be
rejected at extraction, not represented as unspecified values or facts.

The abstract syntax is untrusted serializable/deserializable syntax. The
[list replay format](list-replay-format.md) separately bounds decoding before
constructing recursive syntax and binds the checked model and goal to the
requirement identity. Raw serialization alone supplies no canonical artifact
format or trust.

## Types, levels and definition formation

Types are `Bool`, signed machine `Int` (64-bit), `Unit`, and finite homogeneous
`List(A)` for any admitted A, including nested lists. `Nil(A)` means the empty
list with **element** type A. All terms are total, pure, and first-order.
The term context Γ is a vector of types; `Var(i)` denotes absolute level i
from its start. Unlike de Bruijn indices, entering a binder leaves references
to earlier levels unchanged. `Let` extends Γ by its value's type in its body
only. `MatchList` extends Γ by A followed by `List(A)` in its cons arm only.
No annotations on a variable or call can override a type in the context.

Write `D; Γ ⊢ t : A`. Types are checked structurally; the term rules are:

| Term | Required premises / result |
| --- | --- |
| `Bool(b)`, `Int(n)`, `Unit` | Corresponding primitive type. |
| `Var(i)` | Γ[i] exists; result Γ[i]. |
| `Unary(op,a)` | Neg: Int → Int; Not: Bool → Bool. |
| `Binary(op,a,b)` | Same-type operands. Eq/NotEq on Bool or Int; And/Or on Bool; Add/Sub/Mul and signed Lt/Gt/LtEq/GtEq on Int. Comparisons and Boolean operations return Bool; arithmetic Int. |
| `If(c,a,b)` | c : Bool; both a,b : A; result A. |
| `Let {value,body}` | value : A; body : B in Γ,A; result B. |
| `Nil(A)` | A is a formed type; result List(A). |
| `Cons(h,t)` | h : A, t : List(A); result List(A). |
| `Concat(a,b)` | Both List(A); result List(A). |
| `MatchList {subject,nil,cons}` | subject : List(A); nil : B in Γ; cons : B in Γ,A,List(A); result B. |
| `Call {definition,args}` | Visible definition; exact arity and matching argument types; result declared result type. Additional self-call restriction below. |

Every term of every branch is independently checked, even if the condition
or match subject is already a constructor and conversion would discard that
branch. Scalar equality is not admitted for Unit or List, though the goal
itself may be equality of these types. No implicit coercions, division,
remainder, partial operations or arbitrary nominal constructors are admitted.

A definition contains its exact parameter vector, result type, body and
optional `decreasing` parameter index. Its signature must be well formed,
and its body must have its declared result type in exactly its parameter
context. Only earlier definitions are visible, except for self calls
satisfying the following recursion rule. Consequently no mutual recursion,
forward calls or external definitions are possible.

### Structural recursion

For a definition with designated decreasing parameter x, x must be a
List(A) binder in its own parameter context. Independently of source
annotations, check a provenance classification on each expression:

- `Root` guarantees the value is the original x or a suffix of x reached
  by finitely many tail steps, possibly zero.
- `Strict` guarantees one or more such tail steps.
- `Unknown` provides no guarantee.

Initially x is Root and every other parameter Unknown. A variable inherits
its binder's provenance. A let binder receives the value's provenance and
the let expression receives its body's provenance. A match on a Root or
Strict list gives its cons tail binder Strict; for an Unknown subject the
cons tail binder is Unknown. The head binder is always Unknown. A match's
result joins the nil and cons arm classifications, and a conditional joins
its two result classifications: Strict with Strict gives Strict; any other
pair of known classifications gives Root; either Unknown gives Unknown.
Every other expression (in particular constructors, concatenations and
**all** calls, even to checked helper definitions) gives Unknown.

A self call requires `decreasing = Some(i)` and the argument at i to have
Strict provenance. This applies to every self call, including ones in
nested arguments, inactive branches and aliased terms. No self call is
permitted when `decreasing = None`. This conservative rule does not infer
strict descent from arbitrary equalities, semantic length comparisons,
other functions, or arbitrary list-producing expressions.

For any concrete valuation of the original parameters, a Strict value has
strictly smaller list length than x. The provenance judgment follows by
structural induction on checked expressions (the cons binder exists only
when the subject is nonempty), so self calls are well-founded by this
length, even if other arguments change. Earlier definitions are already
independently admitted. The lexicographic measure of definition position and
current designated-list length establishes totality of the admitted call
fragment. This argument is not a formal verification of the code that
implements the provenance rules.

## Definitional conversion

Only checked terms, or capture-safe substitutions of checked terms, are
normalized. Reduce the scalar operators on literal operands with the same
wrapping i64 arithmetic and signed comparisons as the scalar core. A
conditional on literal Bool reduces to its selected arm; otherwise retain
the conditional with normalized children. No algebraic rewriting or
identical-arm simplification is assumed. Lists and matches use the rules:

```text
let x = v in b               --> b[v/x]
match nil with nil:n | h::t:c --> n
match cons(a,b) with ...      --> c[a/h,b/t]
concat(nil, ys)              --> ys
concat(cons(h,t), ys)        --> cons(h, concat(t,ys))
```

A match on a neutral subject remains a match; normalize both arms in their
proper scopes. A concat on a neutral first operand remains a concat; normalize
both its operands. A call normalizes all argument terms first. A definition
without a designated decreasing argument unfolds by simultaneous
substitution of its arguments. A definition with a designated decreasing
argument unfolds only if that normalized argument is `Nil` or `Cons`; if it
is neutral, leave the call with normalized arguments and its original
structural definition ID. This restriction also applies when a designated
argument was declared but no self call occurs. All recursive unfolding is
subject to the single checker budget. No opaque neutral self-call is equated
with a call to a different definition ID unless ordinary conversion makes
their full endpoints identical.

### Capture-safe transformation

A term formed in outer context Γ of length k may contain local binders
inside lets and match cons arms. When remapping into an outer context of
length m, every local level i >= k shifts to m+(i−k); the free levels i < k
are mapped simultaneously to their replacement terms, or kept unchanged
where they have the same meaning. The outer context of each replacement is
the destination context of length m. At an insertion beneath j local binders,
its own local levels >= m are shifted by j. The replacement is copied without
reapplying the outer substitution to it. For example, a call argument that
contains an open match with its own bound variables cannot capture a let
binder in the callee body. Let elimination removes its one local binder,
match elimination removes the two cons binders, and call unfolding substitutes
all the definition's parameters. Proof branch specialization uses the same
visitor, retaining the original parameter slots rather than removing them.

Compare normalized terms by exact structural equality (literal types,
variable levels, constructor structure and definition identities). No
propositional rewriting or unification is used; this conversion is
intentionally incomplete for true equalities outside those reductions.

## Evidence

Use `D; Γ; Δ ⊢ e ⇐ (a = b)` for the checking judgment. Δ contains only equality
hypotheses internally derived by induction; every index is in this separate
absolute-level context. The top-level Δ is empty. Every equality is ordered:
there is no implicit symmetry or endpoint swapping.

- `Refl`: require the two normalized endpoints to be identical.
- `Assumption(i)`: require an in-range Δ entry and conversion of its left
  endpoint to a and its right endpoint to b, respectively.
- `ConsCongruence {head,hypothesis}`: independently typecheck head in Γ,
  then normalize it under branch specialization. Require both normalized
  goal endpoints to be cons cells with that exact convertible head, and
  require their tails to convert respectively to the stored hypothesis's
  left and right endpoints. This is only equality congruence for a shared
  constructor head. The hypothesis cannot be supplied by the caller.
- `CasesBool {variable,on_false,on_true}`: require an available Bool slot.
  In each branch specialize the goal, all assumptions, and active branch
  replacements by the corresponding literal. Keep the original slot and
  all later slot numbers. Both branches must check in separate contexts.
- `InductionList {variable,nil,cons}`: require an available List(A) slot x.
  Let P(x) denote the current equality goal, with other slots fixed. For
  this rule require all existing assumptions to be syntactically independent
  of x (no free occurrences at that slot). Check the nil proof of P(nil)
  without extending Γ or Δ. For the cons branch extend Γ by fresh A and
  List(A) slots h,t, in that order. Check the proof of P(cons(h,t)) with one
  additional Δ entry, exactly P(t), appended after all previous entries.
  Perform capture-safe weakening and specialization from the original Γ
  context to the extended one. Both branches have independent contexts.

The independence side condition matters: from induction with assumptions
A(x), the induction hypothesis would in general only give P(t) **if** A(t)
holds, not P(t) under A(cons(h,t)). This API does not express a generalized
motive or conditional IH. Requiring syntactic independence conservatively
permits the unconditioned IH used in the cons branch. Boolean case analysis
on a variable occurring in a previously introduced IH does not need this
restriction because it specializes that IH itself.

Retained specialized slots are no longer available for another elimination.
Evidence term annotations referring to them are interpreted by the currently
recorded replacements, which are themselves specialized in later branches.
New head/tail levels always start at the previous context length. Local
binders within a goal, earlier IH or annotation do not become accessible
as proof-context variables. Later specialization of a fresh variable does
not accidentally treat a local binder at the same numeric level as free.
No sibling proof can access a new assumption or replacement from the other
branch. Assumption equality and congruence require the exact specialized
endpoints, not merely the same result type or presence of an IH.

The rule-level rationale is exhaustiveness of Bool and the finite list
constructors, ordinary structural induction over finite lists for fixed
other variables and independent assumptions, and preservation of equality
by cons. For the authored `drop_false_prefix` proof, induction on the list
followed by cases on its head yields the tail IH in the false branch and
reflexivity in the true branch. For recursive Int append against concat,
the nil branch is reflexive and the cons branch is congruence with precisely
the same head and tail IH.

## Limits and failures

Defaults are 100,000 steps and depth 128; a depth over 128 is rejected.
A depth of zero is valid and allows root visits only. The maximum term
context length is 4,096. The step budget is shared across all definitions,
validation, remapping, conversion, comparisons and proof branches. Every
visited term, type or evidence node consumes a step, including cloned
syntax and repeated substitutions; constructing and retaining intermediate
normal forms also incurs a metered shape traversal before comparison.
Contexts are checked and copied under the budget. A neutral form contributes
its whole syntax to the cost. Depth limits apply to each recursive traversal,
including substituted syntax at its insertion depth and generated normal
forms; proof depth is checked separately. Small constant per-node operations
and structural equality on already bounded values are not a separate time
estimate; this is a deterministic abstract visit budget, not a runtime SLA.

The borrowed AST caller remains responsible for construction, allocation,
parsing, serialization and destruction of arbitrary inputs. No partial
acceptance is returned on resource exhaustion or invalid syntax. Wrong
hypotheses, malformed types, wrong arities and undefined references fail
closed. Core unit tests cover the authored result proofs, mutations, scope
and capture, inactive arms, provenance aliasing and invalid recursion,
helper dependencies, nested induction restrictions, scalar conversion and
resource failure. These tests do not establish formal Rust assurance,
complete Lean parity or soundness of the Mesh-to-model translation.
