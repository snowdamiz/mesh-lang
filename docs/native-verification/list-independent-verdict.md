# Experimental independent concrete list verdict

The adapter in
[mesh-verify-core::list_independent](../../compiler/mesh-verify-core/src/list_independent.rs)
checks a concrete `list_proof::{Definition, Goal, Evidence}` artifact without
calling `list_proof::check` or using its inference, normalization, substitution
or proof-checking implementation. Its only acceptance path is successful
checking of explicit terms by the separately implemented
[dependent core](dependent-core-judgments.md). This is a restricted second
verdict, not a formal soundness proof or a replacement for the current
authoritative reference path.

## Translation and judgments

- Start a fresh checked dependent environment. Declare the generic inductive
  family `List : Type(0) -> Type(0)` with ordered nil and cons constructors,
  and the one-constructor Unit type. Define generic append by List induction.
  These declarations are checked, including the constructor telescopes,
  positivity and the append branches. No opaque assumptions, axioms or
  externally provided proofs are inserted.
- Translate the concrete primitive, Unit and nested List types directly.
  Preserve absolute source variable levels using a mapping to absolute
  dependent binder identities, converted to relative indices at each use.
  Use typed lambdas, applications, lets, constructors, Bool elimination,
  List case analysis and the checked append definition for source terms.
  Use the dependent primitive operations with wrapping machine-word
  integers and signed comparisons. The adapter synthesizes explicit
  annotations and rejects unsupported/mismatched types; the kernel still
  checks declarations and both sides of the requested proposition.
- Each input definition is mapped to a separate deterministic declaration
  ID in input order, with its exact parameter telescope and declared result.
  Calls can refer only to earlier definitions; there are no name-based
  lookups, forward calls or mutual recursion.
- The goal is the closed universally quantified equality of the two exact
  translated endpoints, over its supplied parameter telescope. The
  translated evidence is checked against that proposition, not against a
  proposition inferred from the evidence.

### Restricted recursive definition shape

A designated decreasing parameter must be a list. The definition body must
be a direct list match on that parameter. Translate the body as structural
induction on it, with motive `fun xs => Π other_parameters, result_type`.
The other parameters retain their original relative order, even when the
decreasing parameter is not the first. In the nil branch, the decreasing
parameter denotes nil; in the cons branch, it denotes cons of the fresh
head and tail. Both branches abstract fresh binders for the generalized
parameters while preserving the original source slot indices. The cons
branch's induction hypothesis is therefore a function from any typed
instantiation of the other parameters to the result at the direct tail.
The recursor result is applied to the original other parameters, preserving
the exact declared signature and call argument order.

Only self calls whose decreasing argument is exactly that cons branch's
tail variable are admitted. Every argument is translated and type-checked,
including inside nested expressions and inactive branches. The translated
self call applies the tail induction hypothesis to all its non-decreasing
arguments in order, so accumulator updates and other changes to these
arguments are supported. The direct tail is the only implicit argument.
Self calls in the nil arm or a definition without a decreasing parameter
are rejected. There is no unchecked recursive global or recursion axiom.

The broader first-order provenance judgment in
[list-proof-judgments.md](list-proof-judgments.md) admits aliases, nested
descent and more general recursive body shapes. This adapter still does
not implement recursion on aliased or deeper tails, or recursion outside
a direct outer list match on the designated parameter. Rejecting those
shapes is a coverage limitation rather than evidence that their laws
are false.

### Proof translation

| Source evidence | Explicit dependent term |
| --- | --- |
| Refl | Reflexivity at the translated left endpoint; the requested right endpoint must convert. |
| Assumption | The local proof binder created by induction or reintroduced by Boolean elimination; the exact requested equality must typecheck. |
| ConsCongruence | Transport over the equality of tails, in the family `t -> Cons(head,left) = Cons(head,t)`, starting at reflexivity. The target must match the requested equality. |
| CasesBool | Eliminate the selected Bool with a motive abstracting all preceding equality hypotheses as dependent function arguments. Each branch receives fresh, specialized hypotheses; apply the eliminated proof to the original hypotheses. |
| InductionList | Eliminate the selected list with the exact equality as motive, with ordered nil/cons branches; the cons arm receives the kernel-checked tail induction hypothesis after the two constructor fields. |

Source specialized slots retain their levels, but become unavailable for
another elimination. The slot map substitutes the relevant constructor or
literal consistently in the goal, evidence annotations and saved
hypothesis instances. Local term-syntax binders use a separate extension
of the source telescope; they do not become proof slots. Induction under
prior hypotheses requires their syntactic independence of the selected
binder (count only the goal's free parameter references in the stored
hypothesis instance). No hypothesis at a tail is obtained by simply
pretending a dependent hypothesis at the original list still holds.

## Limits and shared assumptions

This adapter is focused on the existing Boolean flags (drop-false-prefix),
recursive integer-list append and accumulator-based list reversal artifacts.
It has a bounded syntax traversal and transform budget, a 64-binder scope
bound (including the additional generalized branch binders), expression
size/depth and declaration bounds from the dependent core, and one shared kernel budget
for all declaration and final proof checks. Exhaustion and translation or
kernel errors produce no verdict of success. The public API takes borrowed
in-memory syntax, not unrestricted serialized inputs.

Definitional conversion differs from the first-order checker: in
particular independently translated recursive definitions can unfold to
convertible neutral eliminators, whereas the first-order checker can
retain distinct recursive definition IDs. This can accept reflexivity
proofs that the first-order conversion cannot establish, or reject
otherwise valid artifacts outside the supported translation. The goal
remains the identical supplied equality in the translated model;
agreement on every possible artifact is not claimed.

Both paths rely on the typed concrete artifact, its extraction from checked
Mesh declarations, the binding of definition identities and goal to the
requested source law, and the modeled data/primitive semantics. Independent
kernel acceptance does not independently establish extraction fidelity,
actual runtime correspondence, artifact authentication, or general Lean
parity. The dependent kernel and this adapter themselves remain subject to
correctness review. Tests for the concrete artifacts, modified proofs,
invalid definitions and recursive calls, typed nested lists and local
scope are regression evidence, not formal assurance. No CLI selection or
default verification behavior is changed by this module.
