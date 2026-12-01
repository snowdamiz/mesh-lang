# Formal assurance of the M2 abstract proof judgments

**Status:** mechanically checked soundness of the experimental abstract
logical calculus, including its typed scalar and Boolean-case extensions.
This is not a verification of the executable Rust checker, a Mesh-model
correspondence proof, independent artifact replay, or a release qualification.
It does not change default verification or acceptance.

## Statement

The standalone Lean source
[`ProofJudgments.lean`](../../proof/native-verification/ProofJudgments.lean)
formalizes counterparts of the logical rules and scalar conversion in
[core-judgments.md](core-judgments.md) and proves their semantic soundness.
It is a maintainer-side proof, not a runtime or installed Mesh toolchain
dependency.

The intrinsic syntax distinguishes three sorts:

| Sort | Lean semantic carrier | Literal payload |
| --- | --- | --- |
| Bool | `Bool` | `Bool` |
| Int | `Int64` (signed 64-bit values) | `Int64` |
| Nat | `Nat` (unbounded mathematical naturals) | `UInt64`, interpreted by `toNat` |

Terms are typed by both a term context and a result sort. Variables are typed
members of the context. Both branches of a conditional must have the same
sort, and its condition must be Boolean. Equality operands must have the same
sort. Quantifiers extend the term context, and all formulas are indexed by
the context in which they are formed. Bool terms and propositions are
distinct syntactic categories. The denotation of a formula is a Lean
`Prop`: quantifiers range over the stated carriers, and connectives and
equality have their usual intuitionistic interpretation.

Scalar operations use intrinsically typed operator families `Unary a b`
and `Binary a b`, where `a` is the operand sort and `b` the result sort.
The binary operators take two operands of the same sort.

| Operand sort | Operations | Result sort |
| --- | --- | --- |
| Int | Neg, Add, Sub, Mul | Int |
| Int | Lt, Gt, LtEq, GtEq, Eq, NotEq | Bool |
| Bool | Not, And, Or, Eq, NotEq | Bool |

There is no scalar operation on Nat, no mixed-sort operation, and no
coercion between Boolean terms and propositions. Propositional equality
still admits any pair of terms of the same sort. Integer operations use
Lean's `Int64` semantics. The four `intNeg_wrap`, `intAdd_wrap`,
`intSub_wrap`, and `intMul_wrap` theorems prove that the signed
mathematical integer denoted by each result is the corresponding
mathematical operation reduced by the centered modulus `Int.bmod (2 ^ 64)`
(in the range −2^63 through 2^63 − 1). The four `intLt_signed`,
`intGt_signed`, `intLe_signed`, and `intGe_signed` theorems prove that
the Boolean comparisons give true exactly when the corresponding signed
mathematical inequality holds. Scalar equality and inequality use decidable
value equality and its negation; Boolean operations use ordinary Boolean
truth functions. These are statements about Lean's mathematical carriers
and operations, not a comparison to Rust or Mesh execution.

In the Lean namespace `MeshProof`, the central judgment is
`Derives Δ p`, where `p : Formula Γ` is the requested formula and
`Δ : List (Formula Γ)` is the local assumption context. Its constructors
are derivation witnesses, not raw evidence accepted by an executable
checker. The theorem has the following type:

```lean
theorem Derives.sound {p : Formula Γ} {Δ : List (Formula Γ)}
    (d : Derives Δ p) : ∀ ρ : Env Γ, Holds Δ ρ → p.eval ρ
```

Here `ρ` is a sort-preserving valuation of all term variables, and
`Holds Δ ρ` says every member of the assumption list evaluates to a true
proposition in that valuation. Thus the theorem holds for all valuations,
not a finite test sample. It is proved by induction on the derivation,
using mechanized renaming, substitution, and normalization lemmas.

In particular, `closed_sound` shows that a derivation with empty term and
assumption contexts implies the truth of its formula in the empty valuation.
`no_closed_false` proves that no such derivation of the false proposition
exists. Neither assertion supplies an unchecked premise or axiom to the
calculus.

## Rule coverage

All 18 evidence-rule shapes in the current M2 specification have an abstract
counterpart in the judgment. Evidence annotations are indices or
intrinsically typed arguments, never assumptions of their own truth.

| Core evidence | Lean constructor | Soundness justification |
| --- | --- | --- |
| Truth | `truth` | True introduction |
| Refl | `refl` | Identical normalized terms have equal denotations |
| Assumption | `assumption` | Membership in the satisfied local context |
| Theorem | `theoremRef` | Reuse an empty-context derivation via context-independent renaming |
| ForallIntro | `forallIntro` | Extend the valuation by an arbitrary value; weaken all assumptions |
| ImpliesIntro | `impliesIntro` | Extend the satisfied assumption context by the premise |
| AndIntro | `andIntro` | Conjunction introduction |
| OrLeft / OrRight | `orLeft` / `orRight` | Disjunction introduction |
| ExistsIntro | `existsIntro` | Typed witness and semantic substitution |
| Apply | `apply` | Implication elimination |
| Instantiate | `instantiate` | Universal elimination and semantic substitution |
| AndLeft / AndRight | `andLeft` / `andRight` | Conjunction elimination |
| OrElim | `orElim` | Separate case contexts, each extending the original assumptions |
| FalseElim | `falseElim` | False elimination |
| Transport | `transport` | Substitute equal denoted values in the typed predicate |
| BoolCases | `boolCases` | Remove any selected Bool binder, substitute its literal value in the goal and every active assumption, and use the matching branch |

The additional `convert` constructor represents conversion implicit in
the core's goal comparisons. It requires equality of the *syntax* obtained
by normalizing the two formulas, not logical equivalence or a decision
procedure. It allows conversion as a general separate derivation step; this
is an abstract presentation rather than the Rust checker's exact
goal-directed acceptance relation.

### Binding and conversion lemmas

- `Term.eval_rename` and `Formula.eval_rename` prove renaming preserves
  denotation whenever corresponding variables have equal denotations.
  Renaming is lifted under both quantifier forms. Weakening under a new
  binder is a special case; `Holds.weaken` proves that all weakened
  assumptions are still satisfied in the extended valuation.
- `Term.eval_subst` and `Formula.eval_subst` prove the semantic
  simultaneous-substitution property. Lifting under either quantifier
  preserves its bound variable and weakens the replacement terms.
  `Formula.eval_instantiate` specializes this to the capture-avoiding
  substitution of one typed witness for the most recently introduced binder.
- `Term.eval_normalize` and `Formula.eval_normalize` prove that
  recursive folding of literal Boolean conditions and scalar operations
  (including those under quantifiers) preserves meaning. The scalar
  folding lemmas `Term.eval_foldUnary` and `Term.eval_foldBinary`
  justify replacing an operation with the literal denoting its result
  only when all its operands are literals. Both operands and conditional
  arms are well typed by construction. Open expressions retain their
  operator/conditional nodes with normalized children; no algebraic
  identity, short-circuit simplification of open expressions,
  open-condition equal-arm simplification, or logical equivalence
  heuristic is used. The semantic substitution result and normalization
  result together justify normalization after typed substitution in this
  abstract syntax.
- `Term.eval_inContext` proves inlining an already closed typed term is
  independent of the recipient valuation. `Formula.eval_inContext`
  does the same for closed formulas. The theorem-reference rule takes a
  *derivation* of a closed proposition, not an arbitrary formula asserted
  to hold. Inlining a closed definition body is represented without a
  definition-reference node.

### Boolean case specialization

The abstract rule supports an arbitrary active Bool binder, not only
the newest one. `BoolSlot Γ Ξ` is an intrinsically typed witness of
which Bool binder is deleted from Γ to produce Ξ: `here` removes the
newest Bool, while `there` retains a newer binder of any sort and
recurses into the older context. It cannot name a non-Bool or absent
variable. For each branch literal, `BoolSlot.sub` substitutes that
literal at the chosen slot and reindexes all other variables by
type-preserving substitution lifting. The same lifting protects
quantified variables nested in formulas.

The supporting theorems establish the following properties for every
slot and valuation:

- `BoolSlot.sub_preserves` proves pointwise that the substitution of the
  actual Boolean value at the slot, evaluated in the restricted valuation
  `slot.restrict ρ`, recovers every original variable's denotation.
- `Formula.eval_specialize` combines this property with general
  substitution and normalization soundness:
  ```lean
  (p.specialize slot (slot.value ρ)).eval (slot.restrict ρ) ↔ p.eval ρ
  ```
  Specialization therefore applies to the whole formula, including its
  nested quantifiers, conditions and scalar operations.
- `Holds.specialize` proves that the complete specialized assumption
  list is satisfied in the restricted valuation whenever the original
  assumptions held. Assumption order is preserved by mapping over the
  list. `Formula.eval_specialize_weaken` also explicitly establishes
  that weakening a preexisting formula into a newly introduced Boolean
  context and then eliminating that binder with either literal
  preserves the formula's meaning.

The `boolCases` constructor requires derivations of the normalized
specialized goal in both separately specialized contexts. The induction
case of `Derives.sound` splits on the actual Boolean value in the
original valuation and invokes the relevant branch's induction
hypothesis with the restricted valuation and the proved satisfied
specialized assumptions. It transfers the truth of the specialized
goal back to the original goal using `Formula.eval_specialize`. There
is no new branch-equality assumption, unchecked annotation, or general
excluded-middle rule.

### Representation boundary

The abstract binder representation deliberately uses newest-first typed
de Bruijn **indices**, unlike the Rust core's outermost-first absolute
levels. Assumptions are also newest-first and are weakened eagerly upon
universal introduction. The Rust checker stores the assumption's original
context depth and shifts the formula at lookup. The Lean proof establishes
semantic weakening, substitution and arbitrary-position Boolean
specialization for its representation; it does not establish that Rust's
level arithmetic, lazy shifts, or variable lookup are equivalent to these
operations. In particular Lean eagerly weakens every earlier assumption
into the current context before specializing it; Rust uses recorded
assumption context lengths to decide which premises to specialize or leave
unchanged. The equivalence of these implementations (including updating
the recorded lengths and subsequent weakening) is not proved. Likewise,
Lean list membership abstracts successful assumption lookup, and checked
closed derivations abstract
successful theorem lookup rather than implementing declaration identities.

Several explicit derivations exercise nested universal binders,
existential introduction with an open witness, weakening an assumption
containing its own quantifier, instantiating a closed theorem with an open
witness underneath another binder, and transport through a quantified
predicate. Additional derivations exercise deleting a Bool binder under
a later Int binder while protecting a quantified Nat binder in the goal,
using both an assumption introduced before a split (with its own nested
Bool quantifier) and an assumption depending on the split variable,
weakening again inside the branches, and reducing a signed comparison
after overflowing addition. They are supplementary sanity checks, not
the soundness argument itself.

## Reproduction and axiom audit

Use the pinned Lean maintainer toolchain. From the repository root:

```sh
lean --version
lean --trust=0 -DwarningAsError=true proof/native-verification/ProofJudgments.lean
```

No Lake project, third-party Lean package, or generated proof file is needed.
The final source was checked with Lean **4.36.0**, Linux x86_64, commit
`611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9`. The extended source was checked
locally with the command above; it exited successfully without warnings.
The file ends with `#print axioms` commands for the semantic lemmas,
soundness results, and example derivations. The key results were:

```text
'MeshProof.Derives.sound' depends on axioms: [propext, Quot.sound]
'MeshProof.closed_sound' depends on axioms: [propext, Quot.sound]
'MeshProof.no_closed_false' depends on axioms: [propext, Quot.sound]
```

These are the standard Lean propositional extensionality and quotient
soundness axioms. The remaining printed results were:

- `[propext, Quot.sound]`: the four wrapping arithmetic theorems and
  `Holds.weaken`, `Holds.specialize`.
- No axioms: `Unary.eval_quote`, `Binary.eval_quote`,
  `Term.eval_rename`, `Ren.lift_preserves`, `Term.eval_weaken`,
  `Term.eval_subst`, `Sub.lift_preserves`, `Term.eval_inContext`, and
  `BoolSlot.sub_preserves`.
- `[propext]`: the four signed comparison theorems, literal-value and
  folding lemmas, term normalization, all printed formula-level semantic
  lemmas (including specialization and weakening), and all eight printed
  example derivations.

There is no dependency on `sorryAx`, `Classical.choice`, or user-declared axioms, and no admitted
proof holes or unsafe declarations in the source. Trust includes Lean's
kernel and the imported standard foundations; this is not an axiom-free
metatheory claim.

## What remains outside the theorem

This result justifies derivations in a precisely typed, reference-free
abstract syntax. It does **not** yet prove the crucial executable refinement
statement that a successful call to
[`CheckedEnvironment::check`](../../compiler/mesh-verify-core/src/proof.rs)
or `check_declarations` yields such a derivation for the exact requested
proposition. In particular, the following remain outside the mechanized
result:

- The Rust AST's raw formation/typing checks, integer and natural literal
  decoding, exact normal-form comparison, level shifting and substitution
  (including Boolean split slot selection and premise context lengths),
  scalar folding implementation, traversal order, failure propagation, and
  implementation safety.
- Declaration ID uniqueness, kind and scope checking, dependency ordering,
  reference resolution, definition unfolding and stored-normal-form
  invariants, rejection of cycles and partial environments. The abstract
  theorem rule demands a finite closed derivation but does not model
  identifiers or the order in which declarations are checked.
- Resource accounting, arithmetic on bounded indices and depths,
  cancellation/exhaustion, and correspondence between the checker limits
  and any executable resource bounds.
- Model extraction from checked Mesh, elaboration of tactics and annotations,
  binding to source declarations and requested obligations, native execution
  semantics, and the congruence of Mesh and Lean machine-integer semantics.
- Artifact encoding/decoding, authentication, correspondence to the actual
  compiled target, independent replay, and the scalar result-law engine.

The abstract calculus does not include existential elimination, arbitrary
recursion, constructors and inductive elimination, dependent sorts,
generic specialization, arithmetic beyond the specified scalar operations,
effects, arbitrary Mesh calls, or proof search. It supplies no unchecked facts, excluded-middle rule,
or unrestricted conversion. Extension to any new logical or computational
form requires its own typed semantics and assurance work;
unsupported inputs remain unverified.

This Lean artifact by itself changes no checker, compiler path, CI or
default behavior. Independent rule and implementation review, a correspondence
argument (or other explicit executable assurance), differential corpus and
translation checks, and the relevant authoritative workspace and proof
gates remain necessary before the broader native verification milestones
or a default switch can be claimed.
