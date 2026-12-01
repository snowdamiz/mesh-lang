# Native proof core: initial judgments and scalar/Boolean extension

**Status:** implementation specification for the experimental subset in
[`mesh-verify-core::proof`](../../compiler/mesh-verify-core/src/proof.rs).
It is not a formal soundness proof, an independent replay verifier, or a parity
or release claim. The current Mesh reference checkers and acceptance gates
remain authoritative.

## API and boundary

The core is a Rust library without compiler, LLVM, native runtime, process or
network dependencies in this module. Its input consists of typed abstract
syntax; the caller must elaborate actual admitted checked Mesh declarations
and bind them to the correct requested obligation. The core has no opinions
about Mesh syntax, tactics, source imports, effects, or source locations. A
caller must reject unsupported elaboration, and attach its own source spans to
core errors. A core success is only success for the proposition supplied to
the API in the particular checked environment.

- `CheckedEnvironment::check_declarations(&[Declaration], Limits)` checks a
  declaration sequence from the empty environment and returns an opaque
  environment on success. `Default` constructs only the empty environment.
- `CheckedEnvironment::check(&Proposition, &Evidence, Limits)` validates the
  proposition as closed and checks the evidence against it, returning `Ok(())`
  only on acceptance. Each call starts with empty local contexts and a fresh
  budget.
- `CheckError` distinguishes unbound variables, assumptions and references,
  wrong declaration kinds, duplicate identities, sort mismatches, rule/goal
  mismatches and resource exhaustion. Environment errors also carry the
  identity of the failed declaration.

No proof assumption can be supplied to either public entry point. References
are resolved only against successfully checked environments. There are no
unchecked primitive axioms, opaque external facts, holes, unchecked theorem
constructors or public environment insertion APIs.

### Identity

A `DeclarationId` is the exact structural pair
`(module: [u8; 32], ordinal: u32)`. It is not a name lookup. Different modules
with the same ordinal are different keys; a repeated key is rejected even
across definition/theorem kinds. The admitted model is responsible for
assigning deterministic module identities and ordinals, including checked
specialization where relevant. The pair does **not** authenticate its own
provenance or bind a program to a proof artifact; replay must establish that
separately. Within a proposition, binder levels, literal types and exact node
structure matter. Local source binder names do not appear in the AST.

The syntax types `DeclarationId`, `Sort`, `Term`, `Proposition`, `Evidence`
and `Declaration` implement Serde serialization and deserialization as
untrusted syntax. Raw deserialization does **not** confer validity or a
canonical artifact identity. The [proof replay format](proof-replay-format.md)
bounds input before constructing recursive syntax and checks the typed
environment and evidence. Arbitrary trees should not be decoded directly
as a replay API before those bounds apply.

## Syntax and typing

Use `D` for the ordered checked declaration environment, `Γ` for the term
context (a sequence of sorts), and `Δ` for the local assumption context
(a sequence of well-formed propositions with their original term-context
length). Write `d = |Γ|`. Term variables are **absolute binder levels**:
`Var(i)` refers to `Γ[i]`, with zero outermost. Quantifier introduction
extends Γ at level d. Assumption levels likewise count from the outermost
assumption, but in a separate context.

The following grammar is exhaustive for this version.

```text
S ::= Bool | Int | Nat

t ::= Bool(b) | Int(n: i64) | Nat(n: u64)
    | Var(i) | Definition(id) | If(t, t, t)
    | Unary(op, t) | Binary(op, t, t)

P ::= True | False | Equal(t, t)
    | Forall(S, P) | Exists(S, P)
    | Implies(P, P) | And(P, P) | Or(P, P)
```

`Int` denotes signed 64-bit machine integers. `Nat` denotes mathematical
naturals; this fragment can express only the u64 subset of their literals and
does not enumerate or bound the quantified domain. `Bool` is a term sort;
`True` and `False` are propositions, not Boolean terms. No coercions exist
between these sorts. Only the explicitly enumerated scalar operators below
are admitted, using the operator enums from `mesh_verify_core::scalar`.
No universe, type-valued term, or proposition-valued term is admitted.

Define term typing `D; Γ ⊢ t : S`:

| Term | Conditions | Sort |
| --- | --- | --- |
| Boolean literal | Rust bool | Bool |
| Machine integer literal | Rust i64 | Int |
| Natural literal | Rust u64 | Nat |
| Variable i | i < d | Γ[i] |
| Definition(id) | earlier checked definition of sort S, not a theorem | S |
| If(c, a, b) | c : Bool, a : S, b : S | S |
| Unary(Neg, a) | a : Int | Int |
| Unary(Not, a) | a : Bool | Bool |
| Binary(Add/Sub/Mul, a, b) | a,b : Int | Int |
| Binary(Lt/Gt/LtEq/GtEq, a, b) | a,b : Int | Bool |
| Binary(Eq/NotEq, a, b) | a,b : Int or a,b : Bool | Bool |
| Binary(And/Or, a, b) | a,b : Bool | Bool |

**Both** arms of a conditional must be typed, even if normalization will discard
one. A definition is closed and cannot capture a caller's variables.
Both binary operands must likewise be well typed, including the right
operand of Boolean `And` or `Or` when the left operand is a literal.
There are no Nat scalar operations (including scalar Eq/NotEq on Nat),
mixed-sort comparisons, division, remainder, shifts or effects in this
fragment. Propositional `Equal` on two Nat terms remains admitted.

Define proposition formation `D; Γ ⊢ P prop`:

- `True` and `False` are formed in any well-formed context.
- `Equal(a,b)` requires both terms to have the same sort.
- `Forall(S,P)` and `Exists(S,P)` require P formed in Γ extended by S.
- `Implies(P,Q)`, `And(P,Q)` and `Or(P,Q)` require both P and Q formed
  in Γ, independently of proof assumptions.

### Definitional conversion

Normalize after typing (implemented as a joint checking/normalization
traversal). Recursively normalize children, unfold a checked definition to
its stored closed normal form, and reduce a conditional with a literal
Boolean condition to the selected normalized arm:

```text
If(Bool(true),  a, b) --> a
If(Bool(false), a, b) --> b
Definition(id)       --> stored checked normal form of id
```

Otherwise retain an open conditional with normalized children. Literals and
variables are already normal forms. Reduce a unary operation only when its
operand is a literal, and a binary operation only when both operands are
literals. `Neg`, `Add`, `Sub` and `Mul` compute modulo 2^64 (Rust i64
wrapping operations); comparisons interpret those results as signed i64,
and scalar Eq/NotEq compare the two values of the same sort. `Not`, `And`
and `Or` use ordinary Boolean truth functions. These reductions match the
typed scalar evaluator's admitted operator meanings. Otherwise retain the
operator node with normalized children; no algebraic identities,
short-circuit simplifications of open expressions, commutativity or
reassociation are assumed. Normalize propositions structurally,
including under quantifiers. Compare normal forms by exact structural
equality. Absolute levels make conversion independent of source binder names.
Distinct sorts are never interchangeable, and there is no Boolean/proposition
coercion or logical equivalence heuristic. For example, an open conditional
with identical arms is not simplified just because its arms are equal.

Definitions must be well typed before storage, are nonrecursive and can
mention only earlier definitions. In the current literal/conditional/scalar fragment
a closed term always normalizes to a literal. The stored checked normal forms
contain no references, so normalizing references cannot initiate recursive
unfolding.

### Context shifts and substitution

A proposition originally formed in a term context of length k can be weakened
to an extension of length k+m by increasing every contained variable level
i >= k by m. Levels i < k refer to the original context and are preserved.
This shift applies through all nested quantifiers. A closed theorem is
weakened using k = 0.

For a predicate P formed in Γ extended with one binder of sort S, and an
already-typed term t : S in Γ, define the instance `P[t/d]` by applying
this transformation to its normal form:

- For level i < d, keep Var(i).
- For i = d, replace Var(i) with t.
- For i > d, replace Var(i) with Var(i-1).

Descend through both quantifiers without altering d; levels identify binders
absolutely. The inserted term refers only to levels less than d, so does not
require additional lifting under inner binders. Renormalize conditionals and
scalar operations after substitution, which may turn previously open
operations into literal reductions. This is
capture-avoiding even when the resulting proposition itself contains nested
binders. Shifts and substitution operate only on checked, reference-free
terms and preserve sorts in their respective transformed contexts.

Boolean case specialization uses the same substitution transformation at
an arbitrary active binder level i for which Γ[i] = Bool, with literal
`Bool(false)` or `Bool(true)` as the replacement. The branch context is Γ
with binder i removed. Levels above i decrease by one, including levels
bound by quantifiers nested in the goal. The inserted literal is closed.
For an assumption originally formed in a term context of length k:

- If i < k, specialize the premise by the same substitution and update its
  recorded context length to k-1.
- If i >= k, keep the premise and its recorded context length unchanged.
  In particular a quantified binder inside such an earlier premise may
  have level i but is not the binder being eliminated.

The assumption order and assumption levels stay fixed. Later weakening of
a premise uses its updated context length, not the original length.

## Evidence judgment

Write `D; Γ; Δ ⊢ e ⇐ P` for evidence e checking against a **requested**
well-formed P. All proposition comparisons below are comparisons of well-typed
normal forms in the same Γ. The checker never treats an annotation as a fact:
propositions and terms in evidence are themselves validated in the indicated
contexts. Γ and Δ are unchanged across sibling checks unless a rule explicitly
extends one context for a subproof.

| Evidence | Requested P and required subjudgments |
| --- | --- |
| `Truth` | P = True. |
| `Refl` | P = Equal(a,b); normalized a and b are identical. |
| `Assumption(i)` | i indexes Δ; weaken the assumption from its original Γ length to current Γ; compare it with P. |
| `Theorem(id)` | id references an earlier checked theorem, not a definition; weaken its closed proposition from length zero to current Γ; compare with P. |
| `ForallIntro(e)` | P = Forall(S,Q); check e ⇐ Q in Γ extended by S with the same Δ. |
| `ImpliesIntro(e)` | P = Implies(A,B); check e ⇐ B in Δ extended by A (formed in current Γ). |
| `AndIntro(e,f)` | P = And(A,B); check e ⇐ A and f ⇐ B. |
| `OrLeft(e)` | P = Or(A,B); check e ⇐ A. |
| `OrRight(e)` | P = Or(A,B); check e ⇐ B. |
| `ExistsIntro { witness: t, evidence: e }` | P = Exists(S,Q); check t : S in Γ and e ⇐ Q[t/d]. |
| `Apply { premise: A, implication: e, argument: f }` | A formed in Γ; check e ⇐ Implies(A,P) and f ⇐ A. |
| `Instantiate { sort: S, body: Q, universal: e, witness: t }` | Q formed in Γ extended by S, t : S in Γ, Q[t/d] converts to P; check e ⇐ Forall(S,Q). |
| `AndLeft { right: B, conjunction: e }` | B formed in Γ; check e ⇐ And(P,B). |
| `AndRight { left: A, conjunction: e }` | A formed in Γ; check e ⇐ And(A,P). |
| `OrElim { left: A, right: B, disjunction: e, left_case: f, right_case: g }` | A,B formed in Γ; check e ⇐ Or(A,B), f ⇐ P in Δ extended by A, and g ⇐ P in Δ extended by B separately. |
| `FalseElim(e)` | Check e ⇐ False for any formed P. |
| `Transport { sort: S, from: a, to: b, predicate: Q, equality: e, evidence: f }` | a,b : S in Γ, Q formed in Γ extended by S, Q[b/d] converts to P; check e ⇐ Equal(a,b) and f ⇐ Q[a/d]. |
| `BoolCases { variable: i, on_false: e, on_true: f }` | i < d and Γ[i] = Bool; check e ⇐ P specialized at i with false, and f ⇐ P specialized at i with true, each in its own reduced term context and correspondingly specialized assumption context. |

These are intuitionistic introduction and elimination rules, not proof
search. There is no general decision procedure, conversion to a logically
equivalent proposition, general excluded-middle axiom, or existential elimination in
this version. Equality transport acts on propositions of the admitted sorts,
not dependent types. A theorem application with arguments is expressed by
`Instantiate` and/or `Apply` over checked `Theorem` evidence.

The soundness argument for the Boolean rule is the exhaustiveness of the
two-element term sort: every valuation of Γ maps binder i to exactly false
or true. Its restriction to the remaining binders is a valuation of the
corresponding branch context. Capture-safe substitution preserves the values
of terms and the meanings of propositions under this restriction; replacing
the binder by its actual value in premises preserves their truth as well.
Thus if the original assumptions hold, the specialized assumptions do, and
the corresponding branch establishes the specialized goal, whose meaning
equals that of the original goal under the valuation. Both branches must
check, independently. No new assumption asserts a case equality, no
untrusted annotation supplies a specialized goal, and no branch-local
assumption or specialization flows out of that branch. This is a
rule-level argument, not a mechanized proof of the executable checker.

### Declarations

Check declarations in their supplied order, with unique identities shared
by both kinds of declaration:

- A definition `id : S = t` requires `D; ∅ ⊢ t : S`; store only
  S and its checked normal form.
- A theorem `id : P := e` requires `D; ∅ ⊢ P prop` and
  `D; ∅; ∅ ⊢ e ⇐ P`; store the checked proposition only after success.

Only the earlier prefix is visible during either check. Thus unknown,
forward and self references, including mutual recursion/cycles, fail. No
ordering, caching, or proof search may bypass these checks. Failure returns
no partially populated public environment.

## Resource accounting and failure

The checker accepts `Limits { steps, depth }`. Default limits are
100,000 visits and depth 128. The depth limit cannot exceed the hard maximum
128; setting it higher returns `InvalidLimits`. Zero is valid for either
limit. A visit at depth zero is a root visit. Depth limits apply to each
recursive traversal (proof, typing/normalization, copy, substitution or
weakening), including nested term children inside proposition traversals;
annotation traversals start at their own depths. They are not a count of the
whole Rust call stack.

The step budget is shared by all traversals in one public call, including all
declarations in an environment build. Every declaration and visited evidence,
proposition or term node consumes one step, including the nodes visited when
copying, weakening, substituting, comparing and unfolding definitions.
Substitution copies the witness under the **same** depth limit at its actual
insertion depth; repeated occurrences consume budget repeatedly. Normalization
checks both conditional arms before folding. Before derived structural equality,
a metered traversal charges against the size of the checked normal form being
compared. The checker does not clone or compare arbitrary unchecked input trees.
Small fixed per-node operations and map lookup are not separately metered;
the budget counts abstract visits, not wall-clock time or bytes.

Scalar operands are visited and normalized before a reduction; folding does
not exempt their work from the budget. Each Boolean branch independently
transforms the goal and all active premises, metering each traversal and
literal insertion. Branch evidence visits use the shared budget at the
next proof depth. The term/assumption contexts are independent across
branches; resource accounting is not reset.

Evidence checking uses heap-backed continuations rather than recursive Rust
calls between evidence nodes. Pending subjudgments retain their checked goals
without cloning proposition trees for dispatch. Continuations preserve the
depth-first, left-to-right visit order: annotations are checked at the same
rule-specific traversal depths, and branch preparation/checking occurs before
the next branch is prepared. Term binders, assumptions and Boolean
specializations are restored when leaving their subjudgments, including on
failure. These implementation details do not introduce new budget visits or
change their precedence: depth is checked before consuming a step.

Typing, normalization, copying, substitution and weakening still use bounded
recursive traversals. Their stack use does not accumulate with the evidence
depth. Tests exercise valid proofs at the maximum depth, independent deep
annotation traversal within deep evidence, and deterministic exhaustion on a
deliberately reduced thread stack.

These constraints bound checker recursion and work on the borrowed input.
They do not bound a caller's construction, parsing, serialization, allocation
or destruction of arbitrary Rust AST objects, or replace separate artifact
size/decode limits. Callers must treat any error, exhausted budget or internal
failure as unverified. There are no partial success statuses.

## Extension and assurance

Future inductive data, nominal constructor signatures, recursion, generic
specialization, dependent indices, non-Boolean case analysis and induction need explicit
formation, typing, conversion and elimination rules. In particular, this
version neither accepts recursive definitions nor provides a termination
oracle, positivity checker, dependent sort universe, constructor eliminator
or mechanism for admitting arbitrary Mesh implementation semantics. The
separate contexts, structural references and typed substitution are a starting
point, not admission of those features.

The tests in
[`proof/tests.rs`](../../compiler/mesh-verify-core/src/proof/tests.rs)
cover rule acceptance/rejection, conversion, typing, bound-level movement,
checked references, declaration ordering and resource failure. The scalar
extension adds exhaustive operator/sort combinations, signed and wrapping
boundary tests, preservation of open terms, and normalization on
substitution. Boolean cases are tested with both valid and invalid branch
proofs, non-Bool or out-of-scope binders, later and nested binders,
assumptions formed before and after the split binder, sibling isolation,
and shared step/depth limits. Testing these
judgments does not establish their soundness or their correspondence with
Rust, Mesh MIR, Lean, or native code. Independent rule and normalization review,
model translation fidelity checks, differential fixtures, and formal assurance
remain required by the native verification plan.
