# Abstract scalar certificate and modular polynomial soundness

**Status:** mechanically checked soundness of an abstract Boolean
certificate calculus and a separate modular polynomial normalization model,
not verification of the Rust checker, the scalar translator, or the Mesh
program-to-model translation. These results do not qualify the native
verifier for a default switch.

The proof is in
[`proof/native-verification/ScalarEvidence.lean`](../../proof/native-verification/ScalarEvidence.lean).
It uses Lean 4.36.0 and only the bundled `Init` library. Lean is a maintainer
assurance tool here; the result introduces no dependency into Mesh users'
verification or execution paths.

## Calculus and theorems

The abstract calculus models the semantic part of the
[BDD certificate judgments](scalar-certificate-judgments.md):

- `Tree v` represents the finite unfolding of a BDD root with variables in
  `Fin v`. An assignment is a total function `Fin v → Bool`.
  `Tree.eval` selects the low subtree on false and the high subtree on true.
  `OrderedFrom k t` requires all variables to be at least `k`, with a
  strictly increasing variable index on each branch. Terminal trees are
  valid at every lower bound. Reduction and canonicity are not required.
- `Tree.cofactor i b` selects the corresponding child if the tree's top
  variable is `i`, and otherwise leaves the tree unchanged.
  `Tree.eval_cofactor` proves that evaluating the cofactor selected by an
  assignment gives exactly the original evaluation.
  `cofactor_ordered` establishes that cofactoring a tree ordered from
  variable `i` yields a tree ordered from `i + 1`.
- `Shannon op x y z` is an inductively defined **local validation
  judgment**, not a hypothesis of semantic equality. Its terminal rule
  checks the operator's concrete truth-table row. Its split rule requires
  the least nonterminal root variable (all three trees ordered from that
  variable, and at least one testing it at its root), and a derivation for
  each of the two child triples. `Shannon.sound` proves

  ```text
  Shannon op x y z
    ⇒ ∀ a, eval(a,z) = op(eval(a,x), eval(a,y)).
  ```

  Induction on the finite derivation, followed by a case split on the
  assignment's value at the selected variable, proves the result. No
  unproved relation, producer-supplied claim, or search heuristic is a rule.
  The strict-order lemma additionally captures variable progress in the
  decomposition. The theorem is soundness, not completeness or a bound on
  the number of worklist entries.
- `Circuit v n` is a length-indexed, topologically ordered circuit of
  `n` gates. It has constant, input, NOT, AND and XOR gates. An operand of
  a gate appended to a circuit of length `n` has type `Fin n`, so it can
  reference only a preceding gate. The interpretation `Circuit.eval`
  is independent of the certificate.
- `Gate.checked` checks a constant's literal terminal, an input's exact
  `(i,false,true)` tree, or a local Shannon derivation for a logic gate
  using its operands' roots (and a false dummy second operand for NOT).
  `Gate.checked_sound` establishes semantic correctness with respect to
  the given operand roots.
- A complete `Circuit.certified` judgment supplies one ordered root per
  gate and checks each gate against the previously checked roots.
  Induction on the circuit proves `Circuit.certified_sound`:

  ```text
  certified(c,roots)
    ⇒ ∀ a i, eval(a,roots[i]) = circuitEval(a,c,i).
  ```

  `Circuit.false_root` then proves that any designated gate whose root is
  literally the false terminal denotes false for **every** assignment.
  `Circuit.equivalent` specializes this to a circuit with an appended
  XOR of two earlier Boolean outputs: a certified false root at that
  disagreement gate implies the two outputs agree on every assignment.

## Separate bit-level facts

The same file establishes two exact results about Boolean word semantics,
independent of the circuit translator:

- `wordDisagreement` defines the OR of corresponding XORs for any finite
  bit width, including zero and 64. `wordDisagreement_false` proves it is
  false **if and only if** every corresponding bit is equal.
  `Circuit.word_equivalent` combines this with the certificate theorem:
  **if** a designated gate denotes this word disagreement for the modeled
  actual and expected words, a certified literal-false root implies
  pointwise equality of the two words for every input assignment.
- `fullAdder_digit` proves the exact natural-number binary-digit identity
  for the full-adder expressions used in
  [scalar circuit semantics](scalar-circuit-semantics.md):

  ```text
  a + b + c = ((a xor b) xor c)
              + 2 * ((a and b) xor ((a xor b) and c))
  ```

  Each Boolean in the equation is interpreted as the natural digit 0 or 1.
  All eight combinations of input bits are covered by the kernel-checked
  proof. This is only a one-digit identity: it does not prove word-level
  modular addition, subtraction, multiplication, or signed comparison.

## Separate modular polynomial sharing fact

The `ScalarEvidence.ModularPolynomial` namespace models the arithmetic in
[exact bounded modular polynomial reuse](scalar-circuit-semantics.md#exact-bounded-modular-polynomial-reuse).
For any fixed width `w`, coefficients and atom values are `BitVec w`.
The bundled Lean arithmetic is modular: in particular, `BitVec.toNat_add`
and `BitVec.toNat_mul` interpret addition and multiplication modulo
`2^w`. The scalar case takes `w = 64`; signed interpretation of the
same bit patterns does not change these ring operations.

- A monomial is a list of atom IDs, interpreted as their product, with
  multiplicities preserved and the empty product one.
  `monomialEval_append` proves the concatenation/product law and
  `monomialEval_perm` proves evaluation is invariant under permutation,
  including sorting concatenated factors.
- A polynomial is a finite list of monomial/coefficient pairs, evaluated
  as the sum of coefficient-weighted monomials, with the empty sum zero.
  `eval_insertTerm` proves ordered insertion and combining exactly equal
  monomials preserves the sum, including removal of a zero coefficient
  after modular addition. `eval_collect` and `eval_add` lift this to
  collection and addition. `eval_row` and `eval_mul` prove the
  distributive product construction, combining coefficients and
  sorting factor lists. `eval_neg` and `eval_sub` establish modular
  negation and subtraction (unary negation can be expressed as subtraction
  from zero).
- `Expr.eval` independently interprets arithmetic expressions over literals
  and atoms. For each expression, `Expr.key` either returns a complete
  polynomial key or `none`. The `bounded` guard checks the candidate's
  term count and factor-list lengths, with an additional Boolean permission
  to decline a key, abstracting other budget refusals. Arithmetic
  constructors require successful keys for both children. Missing keys
  propagate rather than representing zero; a successful empty key is
  distinct from `none`. Induction on expressions using the evaluation
  lemmas proves `Expr.key_sound`: every successfully returned key denotes
  the expression for every total atom assignment.
- `Expr.share_sound` proves the sharing implication at any fixed width:

  ```text
  key(x) = some k ∧ key(y) = some k
    ⇒ ∀ a, exprEval(a,x) = exprEval(a,y).
  ```

  Both sides use the same atom interpretation; the permission flags for
  the two attempts may differ. Equality is of the complete monomial and
  coefficient lists, not a hash. No independence of atom values, absence
  of overflow, or cancellation of a nonunit coefficient is assumed.
  This is a sufficient condition; unequal keys do not imply unequal
  functions. Finally, `Expr.fallback_sound` establishes that interpreting
  a returned key on success and the original expression on refusal always
  yields the original expression value.

The model implements term collection and ordered insertion, but the
theorems assert semantic preservation, not uniqueness or completeness of
canonical forms. Its bound is a guard on a finished candidate, **not**
a resource-bound theorem for intermediate expansions or a shared work
counter. For applicability to a translator, input and opaque-node atom
IDs must have an unambiguous common interpretation (including a
collision-free distinction between their namespaces); successful keys must
correspond to these polynomial operations; and the previously constructed
word and the ordinary fallback circuit must denote their respective
expressions. No Rust implementation or circuit correspondence is proved.

## Reproducible check

From the repository root, run the pinned Lean 4.36.0 executable. For the
assurance run on this checkout, the executable was available at:

```sh
/tmp/mesh-native-verification-task-79e4c6e/tools/lean-4.36.0-linux/bin/lean --version
/tmp/mesh-native-verification-task-79e4c6e/tools/lean-4.36.0-linux/bin/lean --trust=0 -DwarningAsError=true proof/native-verification/ScalarEvidence.lean
```

The second command may equivalently be run with a locally installed
`lean` of the same version. No Lake project, external packages, generated
proofs, or network access are needed.

Observed compiler version:

```text
Lean (version 4.36.0, x86_64-unknown-linux-gnu, commit 611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9, Release)
```

Observed proof check: **exit code 0**, with `--trust=0` and warnings
promoted to errors.
The file prints the transitive axiom dependencies of the central results;
the actual output was:

```text
'ScalarEvidence.cofactor_ordered' depends on axioms: [propext]
'ScalarEvidence.Shannon.sound' depends on axioms: [propext]
'ScalarEvidence.Gate.checked_sound' depends on axioms: [propext]
'ScalarEvidence.Circuit.certified_sound' depends on axioms: [propext, Classical.choice, Quot.sound]
'ScalarEvidence.Circuit.false_root' depends on axioms: [propext, Classical.choice, Quot.sound]
'ScalarEvidence.Circuit.equivalent' depends on axioms: [propext, Classical.choice, Quot.sound]
'ScalarEvidence.wordDisagreement_false' depends on axioms: [propext, Quot.sound]
'ScalarEvidence.Circuit.word_equivalent' depends on axioms: [propext, Classical.choice, Quot.sound]
'ScalarEvidence.fullAdder_digit' does not depend on any axioms
'ScalarEvidence.ModularPolynomial.eval_insertTerm' depends on axioms: [propext]
'ScalarEvidence.ModularPolynomial.eval_add' depends on axioms: [propext]
'ScalarEvidence.ModularPolynomial.eval_mul' depends on axioms: [propext, Quot.sound]
'ScalarEvidence.ModularPolynomial.eval_sub' depends on axioms: [propext, Quot.sound]
'ScalarEvidence.ModularPolynomial.Expr.key_sound' depends on axioms: [propext, Quot.sound]
'ScalarEvidence.ModularPolynomial.Expr.share_sound' depends on axioms: [propext, Quot.sound]
'ScalarEvidence.ModularPolynomial.Expr.fallback_sound' depends on axioms: [propext, Quot.sound]
```

The listed dependencies are standard Lean axioms (propositional
extensionality, classical choice and quotient soundness), not
domain-specific assumptions. There are no admitted proofs, unsafe
definitions, user axioms, or `sorryAx` dependencies.

## Remaining trust boundary

The BDD theorem is about a finite, typed, tree-based representation. It
does not prove that the serialized Rust BDD table is well formed or
that the flat DAG unfolds to exactly these ordered trees. There is no
proof that a successful return from
[`scalar_certificate.rs`](../../compiler/mesh-verify-core/src/scalar_certificate.rs)
constructs a derivation of this judgment. In particular, serialized IDs,
decoding, root lookup, reconstruction, worklist and memoization behavior,
resource checks, and fail-closed error propagation are outside the
mechanized theorem. DAG sharing is abstracted away; the potentially much
larger unfolding is not proposed as an executable checker.

The theorem also does not prove that
[`scalar_circuit.rs`](../../compiler/mesh-verify-core/src/scalar_circuit.rs)
implements exact signed 64-bit semantics, that its simplifications and
compaction preserve semantics, or that the modeled obligation corresponds
to the current checked Mesh program. The word-disagreement theorem's
denotation hypothesis is explicit for precisely that reason. The modular
polynomial theorem likewise leaves Rust atom/key construction, exact key
comparison, budget accounting, fallback translation, and word reuse
outside the proof. The theorems do not address witnesses of disagreement,
unsupported input, implementation budgets,
termination or effects of the modeled Mesh program, artifact binding and
replay, performance, or release qualification.

A malformed certificate or failed check must remain unverified; the
abstract theorem only applies when all its judgment premises hold.
Establishing executable correspondence and translation correctness, and
passing differential, replay and performance gates, remain separate work
under the [native verification plan](../native-verification-plan.md).
