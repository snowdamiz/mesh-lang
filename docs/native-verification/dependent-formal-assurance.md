# Abstract dependent rule assurance

**Status:** mechanically checked rule-level semantic soundness for a selected
fragment of the experimental M3 dependent calculus. Not a verified Rust
checker, an independent executable verdict, or a migration/release gate.

The artifact is
[`DependentJudgments.lean`](../../proof/native-verification/DependentJudgments.lean),
namespace `MeshDependent`. Its intended rules come from the
[dependent core judgments](dependent-core-judgments.md), in particular
formation, typing and the computation rules for dependent eliminators.
It implements the rule-assurance work of section 4.4 of the
[native verification plan](../native-verification-plan.md), not the entire
M3 gate.

## Judgment and interpretation

This is a shallow, universe-polymorphic interpretation in Lean's dependent
type theory. There is no representation of raw Rust syntax, no executable
checking algorithm, and no postulate that a successful check has a
denotation. A semantic environment type `Γ : Sort u` represents the
valuations of the context. A semantic type is a family
`A : Γ → Sort v`. The semantic typing judgment is a type of witnesses:

```lean
abbrev Term {Γ : Sort u} (A : Ty.{u,v} Γ) := (ρ : Γ) → A ρ
```

A rule is sound in this interpretation when, given witnesses of all its
semantic premises, it constructs a witness of its semantic conclusion.
For propositions this is entailment over every context valuation; for
data it is a total, well-typed dependent function of the valuation.
The declarations implementing the rules have these premise/conclusion
types. Their bodies, including branch dispatch and structural recursive
calls, are checked by Lean. The computation theorems establish pointwise
equations between the resulting denotations, not equality of Rust syntax.

The denotation of context extension by `A` is the dependent pair
`PSigma A`. This permits dependent domains, including domains over
preceding proof values. Projection interprets the most recent binder,
weakening is projection followed by pullback, and instantiation by a
well-typed value `a` is pullback along `ρ ↦ ⟨ρ, a ρ⟩`.
`substitution_newest` and `substitution_weaken` establish the two
corresponding lookup equations. Earlier variables can be obtained by
iterating weakening. These operations are semantic substitution, not an
implementation or verification of capture-avoiding operations on
de Bruijn indices.

The model assumes that every family, premise, parameter, subject and branch
supplied to a rule already has the indicated semantic type. These are
arguments to proved rules, not unchecked axioms. In particular, assuming
that a type is well formed does not supply an inhabitant, and an open
context may have no valuations if a domain is impossible. The theorem
`closed_sound` extracts evidence of exactly a closed proposition from a
semantic term in the unit context. Rules can be composed since their
outputs are witnesses of the same judgment as their inputs. There is no
separate inductive syntax of complete derivations and no theorem that
arbitrary source-level derivations translate into this model.

## Rule coverage

The following declarations establish the specified semantic inference
rules and computation laws.

| Abstract rule | Lean artifact | Coverage |
| --- | --- | --- |
| Sort and dependent Pi formation | `sortFormation`, `piFormation` | `Sort v : Sort (v+1)`; Pi result sort `imax v w`, hence Prop if the codomain is Prop, otherwise the maximum level. |
| Lambda, application, typed let | `piIntro`, `piElim`, `letIntro` | The dependent result is instantiated with the actual argument; `beta_sound` and `zeta_sound` prove the pointwise computation equations. |
| Homogeneous equality and reflexivity | `eqFormation`, `refl_sound` | Both endpoints at one exact carrier; equality is Prop, reflexivity is only at identical endpoints. |
| Dependent equality elimination | `transport`, `transport_refl` | Both endpoints, motive, equality at the ordered endpoints, and input at the left fiber are required; result at the right fiber, in Prop or data; reflexivity equation. |
| Primitive Bool case | `boolElim`, `bool_false`, `bool_true` | Both branch witnesses at their exact motive fibers are required; dependent result in Prop or data. |
| Primitive mathematical Nat case and induction | `natCase`, `natInduction`, the four `natCase_*`/`natInduction_*` equations | Zero and successor branch witnesses; a hypothesis at the immediate predecessor only for induction; exact motive at the subject, with case and induction iota equations. |
| Strictly positive indexed data, selected schema | `Indexed`, `indexedCase`, `indexedInduction`, `indexedInductionOpen`, six constructor equations | Uniform parameters, arbitrary index type and transitions, zero/one/two direct recursive fields, dependent motives and ordered immediate-child hypotheses. |
| Nonempty indexed Prop, selected schema | `Reach`, `reachCase`, `reachInduction` | Base and one directly recursive step; result restricted to Prop. |
| Empty indexed Prop | `EmptyAt`, `emptyElim` | Arbitrary motive sort and no branch arguments, requiring an actual witness at the chosen empty index. |
| Semantic conversion, conditional | `convert` | Requires pointwise equality of semantic types as a premise. Does not establish that the Rust conversion algorithm justifies the premise. |

The universe variables are mathematical Lean universe parameters used to
state rule schemas. They are not a feature claimed for the Rust calculus.
In particular there is no mechanized finite bound of eight universe levels,
proof that the checker enforces the bounds, or validation of declaration
or motive sort annotations. Lean's definitional equality and proof
irrelevance are part of its own foundations; the model does not add them
as conversion rules to the restricted Rust calculus.

### Indexed structural recursors

`Indexed` is one generic family schema rather than a universal encoding
of arbitrary inductive declarations. Fix a data index type `I` and
label families `L : I → Type v`, `U : I → I → Type v`,
`B : I → I → I → Type v`. The constructors have shapes

```text
leaf   (i : I) (a : L i)                                  : F i
unary  (i j : I) (a : U i j) (x : F i)                     : F j
binary (i j k : I) (a : B i j k) (x : F i) (y : F j)       : F k
```

The parameters are fixed throughout each family, and all recursive fields
are direct applications of that family. The labels may constrain index
transitions; a single data index type may itself represent a tuple of
indices. Lean's kernel checks this inductive declaration and generates
its structural recursor. For motive `M : (i : I) → F i → Sort w`, the
binary induction branch, for example, must inhabit

```text
Π (i j k : I) (a : B i j k) (x : F i) (y : F j).
    M i x → M j y → M k (binary i j k a x y)
```

Both hypotheses occur after all fields, in field order, at the actual
indices and subjects of the two recursive fields. Case has the same
field telescope but no hypotheses. All branches are required, irrespective
of the actual subject index. The six constructor equations prove the
specific iota equations, using the structurally recursive result of the
same eliminator on each immediate child for induction. This is not a
principle allowing arbitrary recursive calls.

The open-context rule `indexedInductionOpen` makes the pointwise lifting
explicit even when the chosen parameters, index, subject and motive
depend on the ambient context valuation. Case likewise lifts pointwise.
The nonempty Prop schema `Reach` has a seed and a recursive edge step,
with arbitrary data index and Prop-valued seed/edge families.
`reachInduction` and `reachCase` only assert Prop elimination; they
do not justify general large elimination from nonempty Prop.

The indexed data schema covers useful instances (e.g. unary constructions
with length-indexed transitions and binary trees), but does **not**
mechanize arbitrary lists of constructors, arbitrary recursive field
counts, general dependent field/index telescopes (including later field
types depending on an earlier recursive value), arbitrary Prop-family
recursors, positivity checking, or the soundness of the dynamic family
declaration checker. The labels in the specific schema are independent
of the recursively defined family's own values and are at a fixed data
universe. An extension to all syntactically admitted single families
would need a general semantics for their declarations and a theorem
relating admitted signatures to that semantics.

### Empty Prop elimination

`EmptyAt I i` is a genuine zero-constructor indexed inductive family
in Lean's Prop. It eliminates to any result sort under the assumption of
a witness of that very fiber. This models the empty-family exception, not
large elimination based on an asserted index incompatibility or on a
caller-provided empty branch list. There is no iota rule because there
is no constructor. The proof uses absence of constructors, not classical
choice, an assumed contradiction, or any axiom that gives an inhabitant.

## Mechanized examples

- `dependentRefl_at` composes Pi introduction and application, deriving
  the instantiated equality at the supplied argument.
- `boolData_false` and `boolData_true` exercise a motive that produces
  Nat at false and Bool at true, with distinct branch result types.
- `natData` uses a dependent data motive `Fin (n+1)` and the immediate
  predecessor's hypothesis; `natData_two` proves the computed value.
  Fin here is a Lean mathematical example, not a new admitted Mesh
  primitive.
- `countNodes_index` uses `Indexed` with label witnesses requiring
  precise size indices at leaf, unary and binary constructors. It proves
  that the structurally computed node count equals the exact index, with
  a motive depending on index **and** subject and both ordered recursive
  hypotheses used in the binary branch. PLift is only a Lean encoding of
  label premises, not a Mesh type constructor introduced by this work.
- `zero_succ_contradiction` uses Nat case to construct a Prop-valued
  motive equal to reflexive equality at zero and an empty Prop at a
  successor. Transport of reflexivity along the **assumed** homogeneous
  equality `0 = n.succ` produces a witness of the empty fiber.
  `impossible_zero_succ` then eliminates that witness into an arbitrary
  result sort. This proves a conditional contradiction eliminator, not
  evidence of the impossible equality or acceptance of omitted branches.

## Verification and axiom audit

Focused verification from the repository root used the existing pinned
maintainer toolchain. The executed commands (using the parent task's
shared temporary installation, not a new installation) were:

```sh
/tmp/mesh-native-verification-task-79e4c6e/tools/lean-4.36.0-linux/bin/lean --version
/tmp/mesh-native-verification-task-79e4c6e/tools/lean-4.36.0-linux/bin/lean \
  --trust=0 -DwarningAsError=true proof/native-verification/DependentJudgments.lean
```

The version reported
`Lean (version 4.36.0, x86_64-unknown-linux-gnu, commit 611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9, Release)`.
The proof invocation exited **0**, with no errors or warnings, and reported
**no axiom dependencies** for all 54 declarations queried with `#print axioms`
at the end of the file, including all the rule constructors, computation
theorems and composed examples listed above.

There are no admitted proof holes, user-declared axioms, or unsafe
declarations; the audit reports no dependencies on `sorryAx`,
`Classical.choice`, `propext` or `Quot.sound`. The source uses a
`noncomputable section` to bypass executable code generation for
dependent recursors: bodies and all computation equations are nevertheless
checked by the Lean kernel. The result trusts Lean's kernel, its dependent
type theory (including universe and inductive formation/elimination
principles), and the interpretation described above. It is not a proof
of consistency of Lean or of axiom-free Rust execution.

## Remaining trust and correspondence obligations

In particular, the implication **“the Rust dependent checker accepts the
exact requested proposition and evidence, therefore that proposition has
a sound denotation for the actual Mesh program”** is not established.
There is no verified relation from `Node`, `GlobalId`, `CheckedEnv` or
`CheckedTerm` to these semantic witnesses. Remaining obligations include:

- scope and de Bruijn operations, sort/formation checks, exact motive and
  branch checking, checked globals, context/environment formation, and
  semantic preservation of each syntactic inference rule in the Rust
  implementation;
- general admitted inductive-family semantics, syntactic positivity and
  uniform-parameter checks, declaration ordering, reconstructed dependent
  telescope/recursive-hypothesis types, and proof that only genuinely
  zero-constructor Prop families receive the empty-family exception;
- soundness of conversion and normalization (including delta, primitive
  arithmetic, dependent iota, resource bounds and failure propagation);
  the mathematical Nat model here has no u64 bound and does not prove the
  checker's overflow or literal semantics;
- Int64 and scalar operations/certificates, environment identity,
  serialization, replay, artifact binding and executable correspondence;
- adapter/elaborator correctness, correspondence to the exact checked
  Mesh declaration and compiled program, independent review, reference
  comparison and authoritative workspace/release gates.

No full workspace or release check was run as part of this focused
artifact check. Those gates and the existing reference paths remain
separate and unchanged.
