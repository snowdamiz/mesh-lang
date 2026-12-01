# Experimental dependent logic elaboration

`compiler/meshc/src/verify_logic_dependent.rs` is an experimental
adapter for the [dependent core](dependent-core-judgments.md). This document
describes the adapter, not a compiler-wide verdict or release/parity claim.

The no-import entry point `evidence(&Program)` uses the existing dependency
sorter and shared binding plan. Bound local identities become relative de Bruijn
indices; declaration and constructor identities are allocated within the
ordered program, with an owner disjoint from the seeded environment. It
returns explicit core declarations and a source theorem name-to-ID map only after the kernel has checked the entire batch. It checks
the seed once, then checks each new declaration against that checked prefix
with `CheckedEnv::append`. Contextual elaboration shares the same bounded budget:
one million steps for the ordinary library, or 100 million when resolved source
references select the optional signed/list-predicate library. The kernel still checks each completed declaration,
including every theorem's full telescope and proof, independently of the
adapter's elaboration decisions. The no-import declaration batch starts with
the [versioned dependent builtins](dependent-builtins.md), checked by the same
kernel before any source declaration is elaborated. Their reserved owner
and stable IDs are disjoint from source identities. Only source theorem IDs
are placed in the theorem-name map; builtin declarations are retained in
the replayable environment.

The supported fragment includes `Type`, `Prop`, `Nat`, `Bool`, typed
variables and functions, arrows, `forall`, lambdas, explicit function
application, homogeneous equality, annotations and typed lets. It also
includes `exists`, `&&`, `||`, `!=` (negated equality), the checked
`True`, `False`, `And`, `Or`, `Not` and the data families `Unit`,
`Empty`, `List`, `Prod`, `Sigma` and `Subtype`. User-defined unindexed
families and single-index families of kind `Nat -> Type` or `Nat -> Prop`
are checked for formation and positivity by the kernel. Indexed constructors
must state their exact result explicitly; source constructor fields (including
index witnesses) are explicit. While elaborating constructor signatures, the
adapter represents the current family as an outermost local with its closed
arity, so it can use ordinary checked contextual inference even after a
recursive field. It substitutes the allocated family global for this local
in each completed field type and result, yielding untrusted declaration
syntax. No global or constructor is added to the checked environment until
the complete inductive declaration passes kernel admission, including
positivity, uniformity and universe checks.

Polymorphic constructor calls obtain their implicit parameters from an
expected family type (an annotation can provide one); list cons also
infers its element type from its head. Fully explicit builtin constructor
applications are supported. Pair syntax requires an expected `Prod`,
`Sigma`, or `Subtype` type. The short form `Sigma(predicate)` infers
the base carrier from the checked predicate's function type; both parameters
are explicit in the core. Checked projections and `List.length` infer
family parameters from the operand, and `List.append` uses its expected
list type or a typed operand. The short forms `Eq.symm(h)`,
`Eq.trans(h1,h2)` infer their explicit arguments from the premise
equalities; incompatible endpoints or carriers are rejected. Ordinary
source theorem applications use the checked function telescope, also
when the source declarations originate in different files.

For example:

```mesh
inductive Chain(T :: Type) do
  End()
  Link(head :: T, tail :: Chain<T>)
end
fn copy(T :: Type, chain :: Chain<T>) -> Chain<T> do
  case chain do
    Chain.End() -> Chain.End()
    Chain.Link(head, tail) -> Chain.Link(head, copy(T, tail))
  end
end
theorem copy_is_identity(T :: Type, chain :: Chain<T>) do
  copy(T, chain) == chain
end
proof copy_is_identity do
  induction chain do
    Chain.End() -> refl
    Chain.Link(head, tail, ih) -> exact congr(Chain.Link(head), ih)
  end
end
```

Structural definition recursion is restricted to a top-level case on the
final parameter. A self application must pass the unchanged earlier
parameters and precisely a direct recursive constructor field. It is
elaborated to the induction result for that field, not a recursive global
call. Constructor cases and induction proofs require complete, distinct
constructor arms with explicit field and (for induction) hypothesis slots.
The adapter emits explicit motives and branch lambdas, including for
supported builtin families such as `List`. Ordinary indexed cases
specialize the motive at a single bare named Nat index. The restricted
empty-case exceptions are described below. The implicit form of `congr`
uses the target equality carrier to elaborate a partial constructor and
applies the checked builtin congruence theorem, itself derived by equality
transport.

## Executable imports

The separate entry point `evidence_with_imports(&Program, &PreparedImports,
DependentModel)` consumes the admitted binding table and the translated
session from the [executable-model adapter](dependent-model-adapter.md).
The caller must have succeeded at import preparation and executable
model admission; it may not substitute a partial session. The entire
seeded declaration list, including otherwise unused definitions and
builtins, is checked before any source declarations are admitted.

The same logic binder assigns local, import and constructor identities.
The reference adapter's table *shape* is reused with synthetic labels
derived from checked family IDs, not emitted Lean names. The dependent
adapter resolves each exact import ID to a core global or concrete
nominal application, and each constructor reference to its checked
family and original ordinal. It checks family membership and retains
concrete alias carriers, so distinct specializations cannot be exchanged
in constructor patterns. Distinct aliases of the same specialization
are interchangeable. Definition applications use their checked Pi
telescopes; generic executable function type and index arguments remain
explicit.

Concrete imported constructors take family parameters from their
alias type. Generic imported constructor applications infer parameters
from an expected family type or from first-order matching of their
checked field types against typed operands. Unresolved arguments are
rejected. Leading implicit Nat witnesses of indexed executable
constructors can be inferred from the expected constructor result
(e.g. inverting a known successor) or from argument types; the
kernel checks the complete explicit application. An indexed case or
induction is limited to a single bare named Nat index, with all
constructors present and their implicit witness slots hidden from
source patterns. Each branch's motive is specialized to the exact
constructor result and recursive field indices. Ill-typed or missing
branches, ground-indexed eliminations, and unresolved witnesses are
rejected. General impossible-branch elimination is not supported for imported
families; the specific empty-list membership eliminator below is an exception.

Imported Int type and contextually typed integer literals use the
model's signed-word carrier. Record constructors preserve nominal
identity, and tuple constructors and projections use the checked
right-nested product representation. There are no extra unchecked
theorems or imported axioms.

Adapter-only regressions use a synthetic checked seed to exercise the
existing concrete and parametric Tree fixture theorem texts, alias
identity, record and tuple construction, and indexed copy theorem
elaboration. They deliberately supply invalid renderer display keys
and verify rejection of incompatible aliases and corrupt unused
definitions. These tests do not replace compiled-model correspondence
or end-to-end fixture gates.

## Proof tactics

In addition to `refl`, `intro`, `exact`, `cases` and `induction`:

- `witness v do ... end` constructs an existential with a typed witness
  and checks the remaining proof of the predicate instantiated at `v`.
- `split`, `left`, and `right` select checked conjunction/disjunction
  constructors and check each argument against its exact proposition.
- `change` requires kernel-confirmed definitional equality of the old
  and new propositions.
- `rewrite h do ... end` replaces syntactic occurrences of the left
  endpoint of the inferred equality in the goal (with binder-aware
  indexing). The continuation proves the rewritten goal. A motive
  abstracting the matched occurrences and transport along checked
  `Eq.symm(h)` recover the original goal. Matching is deliberately
  limited to locals, literals, globals, applications and primitive
  expressions; no occurrence or an ill-typed motive is a rejection.
- `branch b == true do ... end` checks that `b` has carrier Bool.
  Its yes arm receives the actual equality and its no arm receives
  `Not(b == true)`. A dependent Bool eliminator inspects the original
  Boolean; equality transport and Bool constructor discrimination derive
  the negative assumption. Branch claims are checked against the original
  goal, not against an unchecked assumption about the condition.
- `rewrite ite_eq_left(h)` and `rewrite ite_eq_right(h)` obtain the branch
  type, condition and two values from a matching normalized conditional
  occurrence in the goal. The checked lemma must have the matching equality
  type. Ordinary equality transport then recovers the original goal.
  Unrelated conditions or unavailable occurrences are rejected.
- `cases impossible do end` on `List.Mem(item, List.nil)` builds a
  motive indexed by the list, returning the ambient proposition at nil
  and True at cons. Both membership constructors target nonempty lists,
  so their branches prove True. The kernel checks this motive, both
  branches and the final result; empty cases on nonempty or unknown lists
  are not admitted.
- Empty `cases` on a source-defined single-Nat-indexed Prop, for a
  normalized literal index `k <= 32` and a Prop goal, can omit all
  constructors only when each constructor's index is discriminated by
  finite Nat case analysis. A closed discriminator `D` returns False at
  `k` and True elsewhere. The generalized motive at index `i` requires
  `i == k`; every constructor branch must type-check `True.intro` at
  `D(i)`. Equality transport turns it into evidence of `D(k)` (False),
  permitting checked empty-Prop elimination to the ambient goal. The
  completed eliminator is applied to reflexivity at the original index.
  Feasible or unresolved constructor indices are rejected, as are mixed
  explicit/omitted arms, unknown indices, and targets outside the bound
  (ordinary kernel size and budget limits still apply). This is not a
  recursive search for contradictions in constructor field propositions.
- Bool cases and induction use the same primitive dependent eliminator,
  with exactly one false and one true arm, no fields or induction
  hypotheses, and the goal specialized to the corresponding Boolean
  in each branch. The shared source binder removes the eliminated
  binding from branch name resolution, while the kernel checks both
  specialized branch proofs.
- Nat cases and induction support explicit zero and successor arms with
  the appropriate predecessor and induction hypothesis binders. The
  adapter also elaborates mathematical Nat addition by induction on its
  right operand, allowing the documented `n + 0 == n` example to reduce
  to reflexivity with no arithmetic assumption. General recursive Nat
  definitions and other unimplemented arithmetic are still rejected.
- `unfold` replaces occurrences of a named, previously checked
  definition by its closed body. Ordinary kernel conversion handles
  reduction; the continuation must still prove the original goal.

The no-import `propositions.law` fixture exercises structural induction,
a predicate-valued parameter with an existential witness, and equality
transport. A separate theorem uses `Eq.trans` and the previously checked
`copy_is_identity` from another file. Adapter tests request a fresh
kernel check of all returned declarations and proof terms, and reject
wrong witnesses, disjunction/conjunction branches, non-convertible
changes, incompatible equality chains, invalid rewrites, and false
induction conclusions.

## Optional list predicate and signed-order library

Source references to the indexed `List.Mem`, `List.Pairwise`, `List.Perm`,
their checked constructors and derived lemmas, Iff projections, modus tollens,
conditional rewrite lemmas or signed comparison lemmas select the optional
builtin declarations. They are appended once to the initial environment,
before source declaration admission. This library contains two finite scalar
certificates for signed 64-bit order transitivity and reverse order from
negated comparison; both are checked by the kernel, not treated as axioms.
No other inferred order fact is added. The surface signed comparison
`a <= b` is the proposition `Eq Bool (IntLe a b) true`;
`BitVec.sle(a,b)` denotes the Boolean itself. The checked bridge
`BitVec.sle_iff_toInt_le` relates identical signed-word propositions,
not an unbounded integer interpretation.

For the supported short forms, inference is restricted to specified hidden
slots in checked telescopes. It matches expected result and typed argument
shapes, deferring arguments that need more context. It uses the actual source
operands, never discarding a supplied operand in favor of the expected goal.
Iff projections take their parameters from the typed Iff evidence; when needed,
the signed bridge and permutation membership equivalence use their checked
endpoint types to infer implicit arguments. All inferred parameters and
indices are explicit in the emitted term, and the core checks the complete
application and final theorem. Unsolved slots, incompatible premises and
invalid endpoint conversions fail closed.

An adapter regression uses the exact requirements and proofs from the pure
insertion-sort fixture with checked structurally equivalent logic definitions
of insert and sort (including singleton append), then rechecks the resulting
environment. Negative tests cover an incorrect branch assumption, impossible
membership elimination on a nonempty list, a reversed signed bridge conclusion,
and invalid Nat addition. This adapter test does not itself demonstrate
executable-model correspondence or compiler-wide fixture acceptance.

Adapter-only regressions include the exact authored Vector/Sigma/Even
fixture from `e2e_laws.rs`: packing a one-element indexed vector, proving
the first projection by reflexivity, and eliminating `Even<1>`. They
recheck the complete explicit evidence and reject the changed pair
`(2, vector)`, malformed families, and feasible or unresolved omitted
branches. Separate malformed-signature variants require rejection specifically
by the final kernel positivity and uniformity checks, rather than by failure
to resolve the temporary family during elaboration.

Other indexed telescopes, general recursion, unconstrained implicit
parameter inference, other primitive case analysis, unimplemented tactics,
unsupported model imports, and unsupported syntax fail closed. No unchecked theorem or
reference-backend fallback is introduced. Runtime lowering, proof
serialization, and default backend selection are outside this adapter.
