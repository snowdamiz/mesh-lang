# Formal assurance of the M3 abstract list proof judgments

**Status:** mechanically checked semantic soundness of the five abstract
list equality proof rules, with separate value-level provenance and
well-founded recursion theorems. This is not a verification of the Rust
checker, its normalizer, Mesh program extraction, or independent replay.
It does not establish parity, change default acceptance, or qualify a
release.

## Scope and interpretation

The standalone Lean source
[`ListJudgments.lean`](../../proof/native-verification/ListJudgments.lean)
formalizes the mathematical rule shapes of
[list-proof-judgments.md](list-proof-judgments.md) in the namespace
`MeshList`. Like the [M2 proof assurance](proof-formal-assurance.md), it is
maintainer-side formal assurance, not a runtime dependency. Unlike that
M2 artifact, it works directly at the level of typed denotations, without
an intrinsic syntax of expressions or a normalization algorithm.

| Type | Semantic carrier |
| --- | --- |
| Bool | Lean `Bool` |
| Int | Lean `Int64` |
| Unit | Lean `Unit` |
| List(A) | Lean finite homogeneous `List` over the carrier of A |

A context `Γ` is a list of types; `Env Γ` is a heterogeneous tuple of
values of those types. A term `Term Γ a` is a total Lean function from
`Env Γ` to the carrier of `a`. Thus an equality `Goal Γ` always has two
endpoints of the same type. It evaluates to ordinary value equality for
a particular valuation. Terms can denote arbitrary total mathematical
functions of the given type; the artifact does not constrain these
functions to the checker-admitted first-order expressions or model
machine operations beyond choosing the above carriers.

The central judgment and theorem are:

```lean
theorem Derives.sound {p : Goal Γ} {Δ : List (Goal Γ)}
    (d : Derives Δ p) : ∀ ρ : Env Γ, Holds Δ ρ → p.eval ρ
```

`Derives Δ p` represents a finite derivation of an equality goal `p`
under the equality assumptions `Δ`. `Holds Δ ρ` requires that every
assumption in `Δ` evaluate to true at the valuation `ρ`. The theorem is
proved by induction on the derivation, not by testing finitely many
values. In particular, `unconditional_sound` proves that a derivation
from an empty assumption list entails the requested equality for every
valuation of its parameter telescope, including open goals with
nonempty parameter contexts.

## Rule coverage

| List evidence | Abstract rule | Semantic justification |
| --- | --- | --- |
| `Refl` | `Derives.refl` | Reflexivity of an identical typed denotation. |
| `Assumption(i)` | `Derives.assumption` | The exact ordered equality is a member of the satisfied assumption list. |
| `ConsCongruence {head, hypothesis}` | `Derives.consCongruence` | Applying the same typed head constructor to both endpoints of a tail equality preserves equality. The tail equality must be a member of the assumption list. |
| `CasesBool` | `Derives.casesBool` | Exhaustiveness of the two Boolean values, specializing both goal and assumptions. |
| `InductionList` | `Derives.inductionList` | Structural induction on a finite list, retaining the other parameters, with existing independent assumptions and exactly the specialized tail goal as a new assumption in the cons branch. |

The abstract constructors rely on Lean's equality of typed terms at
their indices, not on a raw evidence decoder, the Rust normalizer, or
its structural comparison. Assumption membership abstracts successful
numeric lookup; it does not validate an actual index. There is no rule
for swapping hypothesis endpoints, accepting a caller-provided
unchecked equality, or assuming a new fact other than the induction
hypothesis (although the theorem itself is conditional on any explicitly
given assumption context).

For conversion, `equality_of_converted` proves a conditional lemma: if
each original endpoint denotes the same value as its respective converted
endpoint at every valuation, and the converted endpoints are equal,
then the original endpoints are equal. **The preservation premises are
not proved for the Rust normalizer.** This distinction applies equally
to conversion of goals, stored hypotheses, and head annotations in the
checker.

### Specialization and induction

A typed `Slot Γ a Ξ` chooses a variable of type `a` anywhere in `Γ` and
specifies the context `Ξ` with that variable removed. The `value`,
`remove`, and `insert` operations read the selected value, remove the
selected slot while keeping all other values, and reconstruct the
original context with a designated value in that slot. The theorems
`Slot.insert_remove`, `Slot.value_insert`, and `Slot.remove_insert`
prove their reconstruction and projection identities.

This is a semantic abstraction, not the checker representation: Lean
uses newest-first tuples and removes the eliminated slot, whereas Rust
uses absolute levels and retains specialized slots with replacements.
In particular, this artifact proves no correspondence for numeric
levels, replacement tracking, or the remapping of syntax under local
binders. Specialization is composition with an environment map
(`Goal.pullback`, `Goal.eval_pullback`), so there is no syntactic capture
operation in this mathematical model. `Holds.pullback` proves that every
mapped assumption still holds in the branch when the original
assumptions hold under the reconstructed valuation.

Boolean cases use the maps which insert `false` and `true` respectively,
specializing the goal and every assumption separately in each branch.
There is no independence requirement on existing assumptions for this
rule.

For list induction, write `P(xs)` for the equality goal at the selected
slot, with the other variables fixed. The nil branch has the goal
`P([])` and the mapped assumptions. The cons branch has fresh typed head
and tail slots, the goal `P(h :: t)`, mapped existing assumptions and
one appended assumption `P(t)`. The maps `consEnv` and `tailEnv`
distinguish the reconstruction of the original slot by the cons and by
its tail, respectively.

`Independent Δ slot` requires that the truth of every existing equality
in `Δ` be invariant under changing the selected slot, for all values of
the remaining variables. `Holds.changeSlot` shows that such assumptions
can be reused throughout induction. The soundness proof first derives
that the original assumptions are satisfied at **every** alternate list
value with other parameters fixed. It then performs induction: the nil
premise establishes the base case and, in the cons case, the induction
hypothesis provides the appended tail equality. The original goal
follows by reconstruction of the original list value. This semantic
independence condition is sufficient and can be weaker than the checker's
syntactic absence-of-free-occurrences condition. Establishing that the
implemented syntactic test implies semantic independence remains a
separate correspondence obligation. Without independence one cannot in
general assume the unconditional tail equality from assumptions valid
only at the original list.

## Value-level recursion assurance

`Suffix xs root` is the inductive relation obtained from reflexivity
and removing zero or more heads of `root`. `StrictSuffix xs root` requires
at least one such removal. The following are mechanically established:

- `Suffix.length_le`: a suffix is no longer than the original list.
- `StrictSuffix.length_lt`: a strict suffix is strictly shorter.
- `Suffix.tail_strict`: taking the tail of any nonempty suffix produces
  a strict suffix of the original list.
- `StrictSuffix.suffix`: a strict suffix is also a suffix.

`Origin.Valid` interprets `Unknown` as no constraint on a list value,
`Root` as a suffix, and `Strict` as a strict suffix. The theorems
`Origin.join_left` and `Origin.join_right` prove that the stated join of
two origin labels is valid whichever branch supplies the value, and
`Origin.tail_valid` proves the tail transfer property for a nonempty
subject. These are value-level properties of the provenance labels,
not a proof that inference over Rust terms assigns a valid label to
all subexpressions.

For arbitrary element type `α`, other parameter tuple `σ`, and result
type `β`, `tailRec` constructs a total mathematical recursive function
on `List α × σ` by well-founded recursion on the first component's
length. The body may invoke its recursive callback on a new pair only
with a proof that the new list is a strict suffix of the current list;
other parameters can change arbitrarily. The unfolding equation is
also proved:

```lean
theorem tailRec_eq {α σ β : Type}
    (step : (x : List α × σ) → ((y : List α × σ) → StrictSuffix y.1 x.1 → β) → β)
    (x : List α × σ) :
    tailRec step x = step x (fun y _ => tailRec step y)
```

This establishes a mathematical recursion principle, conditional on
strict suffix descent at each recursive call. It does not construct
or verify a denotation for a Rust definition environment, justify its
call validation or visibility rules, or establish termination or
completeness of the checker normalizer.

## Mechanized examples

The following derivations mirror the abstract proof trees of the
`authored_integer_append` and `authored_drop_false_prefix` checker
fixtures in
[`list_proof/tests.rs`](../../compiler/mesh-verify-core/src/list_proof/tests.rs).
The Lean functions are directly authored mathematical counterparts;
Lean's own computation justifies their endpoint reductions.

- `append_derives`: induction on the older of two list parameters,
  with reflexivity for nil and same-head constructor congruence from
  the tail hypothesis for cons. `appendLeft_eq_append` proves the
  resulting universal equality of the recursive Int64 append and list
  concatenation.
- `dropFalse_derives`: induction on a Boolean list, then case analysis
  on the cons head, using the tail hypothesis in the false case and
  reflexivity in the true case. `dropFalse_eq` proves equality of the
  two recursive Boolean formulations for every list.
- `dependentBoolPremise_derives`: a Boolean split with a more recent
  unrelated Int parameter and an existing assumption depending on
  the selected Bool, which is specialized before being used.
- `emptyPremise_not_independent`: the premise that the selected list
  is empty fails the semantic independence condition.

These examples exercise the judgment; they are not evidence of model
translation or executable parity.

## Verification and trust

Checked directly with pinned Lean 4.36.0 (maintainer toolchain), from the
repository root:

```sh
lean --trust=0 -DwarningAsError=true proof/native-verification/ListJudgments.lean
```

The invocation exited successfully. The source prints axiom dependencies
of its principal theorems. Observed dependencies:

- `[propext, Quot.sound]`: `Holds.pullback`, `Derives.sound`,
  `unconditional_sound`, `appendLeft_eq_append`, and `dropFalse_eq`.
- `[propext]`: `Origin.join_left`, `Origin.join_right`, and
  `Origin.tail_valid`.
- No axioms: the three slot identities, `Goal.eval_pullback`,
  `Holds.changeSlot`, `equality_of_converted`, the three example
  derivations, `emptyPremise_not_independent`, the four suffix lemmas,
  and `tailRec_eq`.

There are no admitted proof holes, user-declared axioms, `unsafe`
declarations, or reported dependencies on `sorryAx` or `Classical.choice`.
Trust includes Lean's kernel and standard foundations. This is not an
axiom-free metatheory claim.

## Remaining obligations

The central refinement statement **“Rust `list_proof::check` returns
success only if the exact requested, correctly denoted goal has a
sound derivation”** is not established by this artifact. In particular,
no mechanized correspondence covers:

- The raw syntax typing and scope checks, scalar operator semantics
  in Rust, evaluation and normalizing conversion of terms (including
  neutral recursive calls), capture-safe remapping, active replacements,
  hypothesis lookup, or syntactic independence checks.
- Full provenance inference over source expressions, validation of all
  definitions and branches, dependency ordering/identity, or the
  interpretation of checked calls as total recursive functions.
- Step/depth limits, resource accounting, bounded indices, error
  propagation, or executable implementation safety.
- Mesh elaboration, extraction/identity of the actual checked program
  and law, compiled native semantics, or differential checking with
  the retained reference backend.
- Artifact decoding, authentication, replay or correspondence to the
  executable program, independent executable review, or release gates.

Those obligations remain alongside the rule-level assurance. The
existing reference paths and authoritative verification and release
requirements are unchanged.
