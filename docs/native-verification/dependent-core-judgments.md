# Experimental dependent core judgments

**Status:** isolated M3 foundation for review, not a migration gate, parity
claim, formal soundness result, or native compiler verdict. The implementation
is [dependent.rs](../../compiler/mesh-verify-core/src/dependent.rs), with focused
[tests](../../compiler/mesh-verify-core/src/dependent/tests.rs). It does not
replace the first-order checker or the current reference path. This is a
conservative subset of sections 3–4 of the
[proof migration design](proof-migration-design.md). It includes checked
single inductive families, explicit dependent case and induction, and
structural recursion expressed using induction, and dependent elimination of
primitive Bool and mathematical Nat.

## 1. Syntax and scope

One expression language contains types, propositions, values and evidence.
The public `Node` enum is **untrusted syntax**, not a derivation. Its children
are immutable, acyclic, size- and depth-bounded `Expr` handles. No raw mutable
arena indices, unresolved metavariables, user-defined primitive names,
unchecked type caches or deserialization path are provided.

| Syntax | Meaning |
| --- | --- |
| `Sort(i)` | Universe; `Sort(0)` = Prop, `Sort(1)` = Type(0), etc. |
| `Local(i)` | Relative de Bruijn index, zero = nearest binder |
| `Global(id)` | Exact checked declaration identity |
| `Pi(A,B)`, `Lam(A,b)` | Explicit domain; second child scoped under one binder |
| `App(f,a)` | Explicit application |
| `Let(A,v,b)` | Typed binding; only the third child scoped under one binder |
| `Bool`, `Int`, `Nat` | Primitive data types |
| `BoolLit`, `IntLit`, `NatLit` | Typed literals |
| `BoolEliminate { motive_sort, motive, subject, on_false, on_true }` | Dependent case on primitive Bool with separate false and true branches |
| `NatEliminate { kind, motive_sort, motive, subject, zero, succ }` | Dependent case or induction on primitive Nat, with zero and successor branches |
| `Prim(op,args)` | Fixed arity, homogeneous typed operation from the table below |
| `Eq(A,x,y)`, `Refl(A,x)` | Homogeneous equality proposition and reflexivity evidence |
| `ScalarProof { proposition, certificate }` | Explicit evidence for a closed finite scalar proposition, independently reconstructed and checked |
| `Transport(A,x,y,D,q,v)` | Dependent equality elimination from D(x) to D(y) |
| `Eliminate { family, kind, motive_sort, motive, subject, branches }` | Dependent case or induction with explicit motive and ordered branches |

Write E for a checked global environment and Γ for a well-formed local
telescope. A context stores each domain in the scope *before* its associated
binder. The type of `Local(i)` in the current telescope is that domain
weakened by i+1, not its original unshifted expression. Declaration
signatures and bodies and the closed checked-handle API must be closed. Family and constructor telescope entries are scoped as described
below. The open-context API validates every supplied domain in order before
checking the open expression. A caller cannot provide an unchecked context.

For weakening by k at cutoff c, a local index n ≥ c becomes n+k; smaller
indices are retained. To instantiate the binder at cutoff c with v:

- n < c: retain n;
- n = c: substitute v weakened by c at cutoff zero;
- n > c: decrement n.

Both traversals increment the cutoff precisely in the binder-body positions
in the table. All other child positions retain the cutoff. Closed global
definitions are unfolded without a shift; their own binders are internal.
Eliminator children are ordinary expressions in the ambient scope; they
introduce no implicit binders. Motives and branches with arguments use explicit
lambdas; the two Bool branches and the Nat zero branch take no constructor
arguments. The Nat successor branch takes an explicit predecessor binder,
followed by an explicit induction hypothesis binder for induction only.

## 2. Formation and typing

Notation: Γ ⊢ t : A is a typing judgment; Γ ⊢ A : Sᵢ is formation at
`Sort(i)`; A ≡ B is the definitional conversion relation below. The
environment E is implicit. Every premise is required, including premises for
subterms that would be erased or unused by reduction.

### Universes and functions

- Sᵢ : Sᵢ₊₁. The implementation bounds universe levels by 8;
  `Sort(8)` may arise as a synthesized type, but synthesizing its own
  type fails. This is a finite checker restriction, not identification of
  levels or an axiom `Type : Type`.
- Bool, Int and Nat each have type S₁. Their respective literals have the
  corresponding data type.
- If Γ ⊢ A : Sᵢ and Γ,x:A ⊢ B : Sⱼ, then
  Γ ⊢ Πx:A.B : S₀ if j=0, and Sₘₐₓ₍ᵢ,ⱼ₎ otherwise.
  This is impredicative proposition formation with predicative data
  universes, in the encoded-level convention above.
- If Γ ⊢ A : Sᵢ and Γ,x:A ⊢ b : B, with B also checked to have a sort,
  then Γ ⊢ λx:A.b : Πx:A.B.
- If Γ ⊢ f : Πx:A.B (up to weak-head reduction) and Γ ⊢ a : A,
  then Γ ⊢ f a : B[a/x].
- If Γ ⊢ A : Sᵢ, Γ ⊢ v : A, and Γ,x:A ⊢ b : B,
  then Γ ⊢ let x:A = v in b : B[v/x]. The binder is checked as a
  local assumption, not a local definitional equality; this conservatively
  rejects some otherwise valid dependent lets. Reduction is zeta.
- A local's type is obtained by the weakening rule in section 1.
- A global's type is obtained only from E, by exact ID.

No universe cumulativity, sort subtyping, implicit applications, eta
conversion, proof irrelevance, function extensionality or unification is
implemented. Distinct sort levels never compare equal. The upper bound can
cause a derivation to fail even when a larger universe hierarchy could type it.

### Equality and transport

- If Γ ⊢ A : Sᵢ, Γ ⊢ x : A and Γ ⊢ y : A, then
  Γ ⊢ Eq(A,x,y) : S₀.
- If Γ ⊢ A : Sᵢ and Γ ⊢ x : A, then
  Γ ⊢ Refl(A,x) : Eq(A,x,x).
- If Γ ⊢ A : Sᵢ, Γ ⊢ x : A and Γ ⊢ y : A,
  Γ ⊢ D : Πa:A.Sⱼ, Γ ⊢ q : Eq(A,x,y), and Γ ⊢ v : D(x),
  then Γ ⊢ Transport(A,x,y,D,q,v) : D(y).

For transport, the synthesized type of D must weak-head reduce to a Pi
with domain convertible to A, and its codomain must weak-head reduce to a
sort under the binder. It is not enough that D has a function type or that
some alleged result annotation looks like a type. The equality must check at
the exact carrier and ordered endpoints, and v must check at the actual
application D(x). This permits transport into propositions and data,
including equality between well-typed types. It does not permit general
large elimination from arbitrary propositions.

A local equality assumption never becomes a definitional equality.
Reflexivity does not establish arbitrary equality or arbitrary Prop.
`check_proof` first checks the requested input has type S₀, then checks the
explicit evidence at that exact proposition. A proposition alone is not
evidence of its inhabitance.

### Primitive operations

Int is the bit pattern of a signed 64-bit machine integer (not mathematical
integer). Nat literals currently carry a u64 magnitude, but Nat is *not* a
finite cyclic sort. The supported computations are:

| Operation | Input | Output and semantics |
| --- | --- | --- |
| BoolNot | Bool | Bool complement |
| BoolAnd, BoolOr, BoolEq | Bool × Bool | Boolean truth tables |
| IntNeg | Int | Int, wrapping negation |
| IntAdd, IntSub, IntMul | Int × Int | Int, modulo 2⁶⁴ |
| IntEq, IntLt, IntLe | Int × Int | Bool, equality or signed ordering |
| NatSucc | Nat | Nat, exact successor when representable |
| NatAdd, NatMul | Nat × Nat | Nat, exact arithmetic when representable |
| NatSub | Nat × Nat | Nat, subtraction truncated at zero |
| NatEq, NatLt, NatLe | Nat × Nat | Bool, unsigned magnitude comparison |

All input arguments are checked at their specified type and arity, even
for Boolean operations. Primitive reduction only occurs when all arguments
are literals of the appropriate type. Nat computation beyond u64 reports
`NaturalLimit` when reduction is attempted, never wrapping or
approximating. Such an expression can be well typed without being
normalizable within this implementation's numeric bound.
There is no Boolean-to-Prop coercion: a proposition about a computed Boolean
can be expressed as Eq(Bool,b,true).

### Closed finite scalar evidence

This is an explicit proof introduction rule; a solver result or an automatic
acceptance claim is not itself a term of the calculus. Write
`T_E(P) = M` for the bounded translation below in the checked environment E.
Require:

```text
E; ∅ ⊢ P : S₀
N = normalize_E(P)
T_E(N) = Model(inputs, nodes, actual, expected = true)
scalar_certificate::check(Model, certificate) = Ok(())
────────────────────────────────────────────────────────────
E; Γ ⊢ ScalarProof { proposition: P, certificate } : P
```

The first premise checks the original syntax in the **empty** context,
even when the proof term appears under ambient binders. All subterms must
type-check before reduction; a free local or unknown global cannot be hidden
in a discarded subexpression. Then the bounded kernel normalization unfolds
checked definitions (including proposition definitions such as Not). The
kernel reconstructs the model from that normal form and does not use a
producer-supplied model, interpretation of a global's display name, or
axiom. The certificate is untrusted immutable data, with no expression
references or local binders of its own.

Define translation on the normalized syntax by the following fragment:

- A Pi over primitive Bool or Int introduces a fresh input of that type in
  outer-to-inner binder order. All inputs are universally quantified by the
  scalar equivalence judgment. These quantifiers are permitted only in
  the outer prefix or recursively in implication consequents.
- A Pi over a supported quantifier-free proposition A translates to
  Boolean implication `not(T(A)) or T(B)`. The body is translated with an
  extra de Bruijn slot denoting a proof, not a scalar input. No remaining
  value occurrence of a proof local is permitted. Quantified antecedents
  are rejected rather than flattened into the universally quantified
  input list.
- `Eq(A,x,y)` translates to scalar equality of the two translated values
  at carrier A, where A is exactly Bool or Int. Values are scalar literals,
  corresponding bound scalar locals, or the exact Bool/Int primitive
  operations in the table above. Signed order and wrapping word arithmetic
  are preserved. No Boolean-to-Prop coercion is added.
- An opaque global denotes Boolean false only when checked inductive
  metadata identifies a zero-constructor Prop family with no parameters or
  indices. Other opaque globals, Nat values or carriers, neutral eliminators
  or transports, arbitrary data types, and unsupported dependencies do not
  translate. The fragment restriction applies after checked normalization,
  so reducible computations may disappear before translation.

The lowered DAG's actual result is the Boolean formula itself, and the
expected result is the literal true. Every translated model is validated,
and replay reconstructs the circuit again according to the
[scalar certificate judgments](scalar-certificate-judgments.md).
The public `CheckedEnv::scalar_obligation` API exposes only the same
reconstruction for untrusted certificate production; inference never
delegates acceptance to that producer.

The mathematical justification is by induction on supported proposition
syntax: scalar equality respects its typed finite interpretation, Boolean
implication is valid for these decidable propositions and proof-independent
consequents, the empty inductive proposition has no inhabitants, and
universally quantifying the introduced finite scalar inputs is exactly
universal validity. Consequent quantification can move outward through an
implication since its newly bound input is not in the antecedent's scope.
Thus, conditional on the typed normalization and model/circuit translation
contracts, a checked certificate establishes validity of the exact proposition.
This argument is not a mechanically checked soundness or Rust correspondence
proof. The rule adds no equality reflection, arbitrary proof search, or
reduction from scalar evidence to executable values.

Scalar evidence is neutral under weak-head reduction. Structural traversal,
substitution and weakening visit the proposition at the current cutoff and
retain the immutable certificate by Arc; conversion requires matching
certificate contents and convertible propositions, not arbitrary proof
irrelevance. Distinct certificates may legitimately establish the same
proposition independently.

### Primitive Boolean elimination

With a specified result sort j strictly below the maximum sort, require all
of the following premises in the same ambient context:

```text
Γ ⊢ M : Π b:Bool. Sⱼ
Γ ⊢ t : Bool
Γ ⊢ f : M(false)
Γ ⊢ g : M(true)
──────────────────────────────────────────────
Γ ⊢ BoolEliminate(j,M,t,f,g) : M(t)
```

The checker forms the motive's required function type and checks M at that
exact type, then checks the subject and **both** branches at their actual
motive applications. Bool is a data type, so the motive may produce
propositions or data types (within the universe bound). In particular a
nondependent executable conditional of type A in Sⱼ uses
M = λ b:Bool. A, with the outer A weakened under the motive binder.
A Boolean case proof may instead use a dependent proposition as its motive.
For example, the motive λ b:Bool. Eq(Bool,b,b) requires reflexivity at
false and at true respectively. No branch-local equality assumption is
introduced implicitly. Comparisons such as IntLt still return Bool; a
proposition asserting such a comparison is Eq(Bool,IntLt(x,y),true).
Elimination does not add an axiom about signed comparisons or a Bool-to-Prop
coercion. The branch terms must supply evidence of the required type.

### Primitive natural-number elimination

Write `succ(p)` for `Prim(NatSucc,[p])`, and 0 for `NatLit(0)`.
The result sort j must be strictly below the maximum sort. The shared
premises for both case analysis and structural induction are:

```text
Γ ⊢ M : Π n:Nat. Sⱼ
Γ ⊢ t : Nat
Γ ⊢ z : M(0)
```

The additional successor-branch premise is exactly one of:

```text
Γ ⊢ s : Π p:Nat. M(succ(p))                  (Case)
Γ ⊢ s : Π p:Nat. Π h:M(p). M(succ(p))        (Induction)
```

With all premises established, `NatEliminate(kind,j,M,t,z,s)` has
type M(t). The kernel checks the motive type and reconstructs the whole
successor branch type using capture-avoiding weakening across the predecessor
and (for induction) hypothesis binders. It checks formation of that branch
type and checks both branches even for a known zero or positive literal.
The only recursive hypothesis is at the immediate predecessor, not at the
successor or an arbitrary smaller value. Nat is data, so motives may target
Prop or any permitted data universe. The rule is ordinary dependent
elimination for mathematical naturals, with compact literals representing
repeated successors; no arbitrary well-founded recursion or unchecked
arithmetic/equality lemma is introduced. In particular this rule does not
add symbolic equations for NatAdd, NatSub, NatMul or comparisons.

### Single inductive families

The raw declaration form is `Declaration::Inductive(InductiveFamily)`.
Its unique family ID F, ordered parameter telescope P, ordered index
telescope I, result sort Sₖ, and ordered constructors are explicit. The
family arity is Π P. Π I. Sₖ. Telescope domains are in the scope of all
earlier domains: parameters first, then indices. The arity must be closed
and well formed before F is available. There is no mutual block.

Each `Constructor` has its own distinct global ID C, a field telescope
D (scoped over P and earlier fields, **not** over I), and a result
expression in the scope of P and all D. Its checked signature is
Π P. Π D. F P r, where r is the constructor's full index tuple.
In particular:

- The result must be syntactically headed by exactly F with exactly the
  declared number of arguments. Its parameter operands must literally
  be the corresponding parameter locals at their current relative
  indices. All index operands are checked at the exact dependent
  index types. No occurrence of F is permitted inside an index operand.
- For each field, every occurrence of F is forbidden except as the
  literal head of a single fully applied F P i. In this case the
  parameters must again be the same binder locals and the indices
  must contain no occurrence of F and check at their required types.
  This field is recorded as directly recursive. The occurrence
  check traverses all syntax (including annotations, erased terms,
  and eliminator family IDs); it does not attempt to prove positivity
  modulo conversion. In particular, arrows returning F, negative
  occurrences, occurrences under other type constructors, partial
  applications and nonuniform recursion are rejected.
- Every field must be well formed; for a data family at Sₖ (k > 0),
  its field domain must have sort at most Sₖ. Prop families may
  quantify over data and types, but cannot eliminate into data except
  for the separately stated zero-constructor rule below.
  Parameters and indices may range over higher universes subject
  to the ordinary finite sort hierarchy.
- Only the already checked arity F is provisionally available to
  the constructor checker. No constructor of this family, nor
  its eliminator, is available until the whole family succeeds.
  Previously declared globals cannot reference F. As in ordinary
  declaration checking, unknown and duplicate IDs fail.

The resulting family and constructors are opaque global constants with
checked signatures, not externally supplied type/evidence axioms. Empty
families are allowed. Families are admitted one at a time; arbitrary
recursive definition bodies are still not admitted.

### Dependent case and induction

For a subject t : F p i (its type weak-head reduced), the checker derives
the actual parameter tuple p and index tuple i from that type. With a
declared motive result level j, it synthesizes the required motive type

```text
M : Π I[p/P]. Π z:F p I. Sⱼ
```

and independently checks formation and M at that exact type. If F is
a Prop family with one or more constructors, j must be zero, even for
singleton families or particular indices that might be impossible.
The result type of elimination is M i t.

**Empty-family exception.** If the checked declaration of F has exactly
zero constructors, j may instead be any permitted result sort even when
F is Prop. The branch list must be empty, and the subject must still check
at F p i with a motive of the exact type above. The justification is the
empty inductive elimination principle: there are no constructor
introduction rules and hence no branch premises. This gives a function out
of an assumed impossible inhabitant, not evidence that such an inhabitant
exists. There is no iota equation for an empty family. The exception
depends only on the checked family metadata; neither a syntactically
empty branch list for a nonempty family nor alleged index incompatibility
grants large elimination. Equality transport remains a separate rule.
For example, to resolve an impossible branch under an assumed equality
`0 = succ(p)`, define a Prop-valued Nat case motive D with D(0) equal to
`Eq(Nat,0,0)` and D(succ(p)) equal to an empty Prop family. Transport of
reflexivity at zero along the assumed equality yields evidence of that
empty family. Empty elimination can then produce the required data type.
The contradiction must be derived from checked evidence; the checker does
not simply discard the indexed branch.

For each constructor C, exactly one branch b is required in constructor
declaration order, including constructors whose result indices do not
match the particular subject's indices. Instantiate its signature with p,
then peel its field telescope D. Let r denote its result indices, and
let C p d be the constructor application to the corresponding field
locals. For case, check the branch at

```text
Π d:D. M r (C p d)
```

For induction, append one hypothesis for each direct recursive field
dₖ : F p iₖ, **after all field binders**, in field declaration order:

```text
Π d:D. Π hₖ:M iₖ dₖ (for recursive fields k). M r (C p d)
```

The kernel reconstructs each IH at that field's exact index and subject,
weakening from the scope before the field to the scope containing all
fields and earlier hypotheses. Neither callers nor branches supply the
IH types, constructor instantiations, or result-index constraints as
trusted metadata. All branch types are checked for formation and all
branch terms are checked, even for constructors not selected by the
subject. No impossible-branch omission or index unification is performed.
Dependent predicates can be proved by induction; structural functions
are ordinary definitions whose bodies use induction with a data motive.
There is no general fixpoint, recursive global call, measure annotation,
or unchecked termination certificate.

## 3. Definitional equality and normalization

The implementation synthesizes a type and checks it by conversion against
the required type. The public expected type is itself checked for formation.
Internal expected types come from checked signatures, checked annotations,
or instantiation of checked function/family domains. Conversion is called
on previously checked expressions in a common scope, not on arbitrary raw
syntax to grant a typing judgment.

The fixed weak-head reduction rules are:

- beta: (λx:A.b) a → b[a/x];
- zeta: let x:A = v in b → b[v/x];
- delta: Global(id) → its checked body for definitions and theorems;
  family and constructor IDs remain opaque;
- transport: Transport(A,x,y,D,q,v) → v when q weak-head reduces to Refl;
- primitive reduction as above;
- Bool iota: when the subject of BoolEliminate weak-head reduces to
  BoolLit(false) or BoolLit(true), reduce to on_false or on_true,
  respectively, without introducing or substituting any binder. A neutral
  subject leaves the eliminator neutral, with the reduced subject and the
  unchanged motive and both branches. This rule is only used on previously
  typed expressions; no discarded branch escapes checking.
- Nat iota: first weak-head reduce the subject, propagating any error
  from that reduction (including `NaturalLimit`). If it is `NatLit(0)`,
  reduce to z. If it is `NatLit(n)` with n > 0, take p = `NatLit(n-1)`;
  if it is a remaining `Prim(NatSucc,[p])`, take that symbolic predecessor.
  In case analysis reduce to s(p); in induction reduce to
  s(p, NatEliminate(Induction,j,M,p,z,s)). No unary literal expansion or
  unchecked subtraction at zero is used. Each recursive elimination has
  precisely the same motive and branches, with the immediate predecessor as
  its subject, and is constructed through the ordinary metered syntax builder.
  Other subjects leave the eliminator neutral, with the reduced subject
  and unchanged remaining children. A concrete successor of the maximum
  magnitude fails if reduction attempts to compute it; it does not wrap.
- inductive iota: when the eliminator subject weak-head reduces to a fully applied
  constructor C p d of the designated family, case reduces to its
  checked branch applied to the fields d. Induction additionally applies
  the branch to the same induction eliminator on each directly recursive
  field, with unchanged motive and branches. Parameters are not branch
  arguments. The actual subject determines its constructor; no reduction
  is selected by index matching alone. A neutral subject leaves the
  eliminator neutral.

For the eq reduction rule, checked typing of q and structural conversion
imply the refl endpoints coincide definitionally. Equality evidence does
not otherwise rewrite terms. A neutral function application, transport with
neutral evidence, or primitive with neutral inputs stays neutral.
All definitions and theorems are transparent. Inductive iota reduction uses
only checked constructor metadata; Bool and Nat iota use their fixed
primitive constructor forms. Nat's nonzero literal decrement and syntactic
successor step implement structural descent, not arbitrary recursive calls.
There is no recursive global unfolding, equational rewrite database or
symbolic arithmetic identity.

Conversion weak-head reduces both sides and compares their constructors,
payloads, and corresponding children recursively, even for identical
immutable handles. Binders are alpha-invariant through
relative indices. There is no conversion of distinct neutral expressions
based on logical equivalence or assumptions. Exact declaration IDs determine
lookup; distinct transparent definitions can still be definitionally equal
if their checked bodies convert. Full normalization weak-head reduces, then
recursively normalizes the remaining children, including binder bodies.

These are syntax-directed, conservative implementations of conversion
and normalization. Exhaustion is returned as an error, not as completed
inequality. This document describes rules for review; it is not a proof
of subject reduction, confluence, normalization, consistency, or
implementation correspondence.

## 4. Checked declarations and public trust boundary

`check_environment(&[Declaration], &mut Budget)` produces a
`CheckedEnv` only if the entire ordered slice succeeds. It uses the same
checked extension operation as `CheckedEnv::append(&Declaration, &mut Budget)`,
which validates a single declaration against the already checked prefix.
Each definition must supply a closed type and checked body. Each theorem
must supply a closed proposition and checked evidence. A definition or theorem
enters the lookup map only after both its signature and body have been checked.
An inductive family uses the provisional arity rule above: constructor
signatures and family metadata are committed together only on success, and
the provisional arity is removed on failure. A failed append leaves all
previous declarations and cumulative resource counts unchanged; it does not
refund any budget spent. Duplicate IDs, unknown/forward references, recursive
definition references and cycles fail. There is no general axiom,
opaque-definition declaration form, or unchecked insertion operation.

Each successful append also retains the exact accepted declaration syntax
(including the theorem's evidence and ordered constructor declarations) and
records the difference in remaining kernel steps across that append. This
ledger is bounded by the existing environment limits. It is independent of
the caller's initial or remaining fuel: using fresh budgets cannot reset
the cumulative charge. Failed appends spend caller fuel but do not change
the retained syntax or charge; unrelated queries, conversions, and term or
proof checks do not enter the ledger either.
`CheckedEnv::into_checked_declarations(self)` consumes the environment and
returns an opaque core-owned `CheckedDeclarations` token. Its read-only
`as_slice()` exposes the dependency-ordered syntax, with no constructor
from raw declarations and no operation to edit or replace that syntax.
The token witnesses only the kernel acceptance of this exact sequence,
not frontend correspondence or compliance with narrower artifact limits.

The checked API is deliberately distinct from the raw syntax constructor:

- `CheckedEnv::infer` checks a closed expression and returns a
  `CheckedTerm` holding its synthesized type.
- `CheckedEnv::check_term` checks the expected type and the expression
  before returning a `CheckedTerm`.
- `CheckedEnv::check_proof` checks a proposition and its evidence before
  returning a `CheckedProof`.
- Checked handles borrow the exact environment and have private fields.
  Appending requires an exclusive mutable borrow, so a live checked handle
  cannot be used across an extension of that environment. Comparison of
  checked terms from different environment instances returns `EnvironmentMismatch`; within the same environment it first
  checks that their types convert, then compares their expressions.
- `CheckedTerm::normalize` returns syntax, not an independent acceptance
  receipt or a new theorem. A client can check that syntax again.
- `CheckedEnv::infer_open(telescope, expr, budget)` returns the inferred
  type syntax in the supplied, independently checked outer-to-inner local
  telescope. `convertible_open(telescope, a, b, budget)` first checks both
  terms and requires convertible types, then compares the terms. Neither
  returns a closed proof, permits environment mutation, nor checks open
  syntax without validating its local domains.
- `CheckedEnv::whnf_open(telescope, expr, budget)` and
  `normalize_open(telescope, expr, budget)` also validate the telescope and
  infer the entire input expression before weak-head or full normalization.
  They return syntax in the same scope, not a proof receipt.
- The environment-independent `shift(expr, amount, cutoff, budget)` and
  `substitute(expr, arg, cutoff, budget)` expose the same capture-avoiding
  transformations used by the checker. They use the caller's budget and
  bounded expression constructor, and reject overflowing index/cutoff
  arithmetic. These helpers intentionally do not validate binding or types:
  an elaborator may manipulate partially formed syntax, but it must submit
  the completed term to the checked API to gain any acceptance.

The `GlobalId` pair (owner bytes, ordinal) is exact structural lookup
identity within an environment. Assigning those bytes and validating their
correspondence to the logical source declaration remain the model
adapter's responsibility. Environment borrowing is not a portable digest.
No serialization schema, canonical semantic encoding, proof replay,
obligation digest, compiler lowering, or compiler admission is provided.
The new inductive and eliminator forms likewise have no serialization,
source correspondence, or compiler admission path.

## 5. Resource bounds and failure

A caller supplies one mutable `Budget` per request; environment checking,
proof checking and subsequent evaluation can use the same budget.
The default is 100,000 charged steps and recursion depth 128.
The hard constructor bounds are:

- depth 128 and 262,144 expanded semantic nodes per expression;
- 16,384 declaration identities (including families and constructors)
  and 1,048,576 aggregate expanded nodes for signatures and bodies in an
  environment, including generated constructor signatures;
- 64 parameters plus indices, or parameters plus constructor fields,
  and 64 domains in a public open telescope; 256 constructors per family
  and 256 branches per inductive eliminator; primitive Bool and Nat
  eliminators always have exactly four expression children (motive,
  subject and the two branches);
- at most eight as the highest representable *checked* universe level
  reached by inference;
- at most 64 bits per scalar or Nat literal;
- at most two primitive arguments;
- at most the scalar checker ceilings of 500,000 certificate records and
  250,000 gate roots per scalar evidence node. These are separate from the
  expression-node count; the certificate vectors are immutable and shared
  rather than copied during kernel traversal;
- 1,000,000 aggregate certificate elements (BDD records plus gate roots)
  per expression, and 4,000,000 across all retained environment signatures
  and bodies, including generated family arities and constructor signatures.
  These sums count expanded occurrences even when the syntax or certificate
  Arc is shared, and do not reset with a fresh caller budget.

Expression construction is bounded by the maximum child count per node, with stored
expanded size/depth and certificate-element metadata. Saturating addition
prevents overflow; sharing cannot hide exponential semantic expansion from
either size cap. These are logical element counts, not allocator capacity
or byte limits: callers that construct vectors with excess capacity, or
decode external evidence, must separately enforce memory/transport policy. The checker separately charges every recursive
typing, conversion, substitution, weakening and normalization operation
and every weak-head loop iteration and internally constructed node.
Conversion follows the same charged reduction and child traversal for
structurally identical syntax regardless of allocation or sharing. Even a
term compared with itself may exhaust its budget or encounter a reduction
limit; handle identity does not bypass these errors.
Scalar model translation charges each traversal and emitted node, checks
input and input-bit bounds, and charges linear model validation. As the
scalar certificate checker has a separately bounded reconstruction/replay
API rather than a shared-fuel API, each invocation reserves
`SCALAR_PROOF_CHECK_COST` (currently 34,000,000 steps: circuit construction,
polynomial normalization and certificate checking ceilings combined,
derived from the authoritative constants of those implementations) from
the same non-resetting dependent budget before starting replay, plus charges
for linear model and certificate size. This conservative reservation is
deliberately independent of certificate sharing or early checker failure.
Comparing scalar proof heads charges both certificate vector sizes before
comparison. A caller must explicitly supply enough budget to use this
rule; the ordinary default has not been increased. Failed reservation
exhausts the remaining dependent budget. The bounded scalar checker still
enforces its own limits: reconstruction or replay fuel exhaustion maps
to `StepLimit`, traversal depth to `DepthLimit`, model/circuit/certificate
size limits to `SizeLimit`, and recoverable allocation failures to
`Allocation`. Malformed or non-establishing certificates instead yield
`InvalidScalarCertificate`. Every failure returns no evidence and the
dependent reservation is not refunded.

The checker recursion limit also limits the number of context extensions.
The expression depth cap bounds destruction depth independently of the
caller budget. The recursion limit may reject inputs below the constructor
depth limit because several kernel operations can be nested per expression
level. No cache bypasses scope or fuel checks. The environment lookup
map is bounded and deterministic. The budget counts kernel operations,
not literal CPU instructions; decoding and wall-clock limits are out of
scope and must be enforced separately if an artifact or compiler adapter
is added.

`StepLimit`, `DepthLimit`, `SizeLimit`, `Allocation`,
`UniverseLimit` and `NaturalLimit` are distinct from a completed type mismatch.
Declaration checking errors preserve their existing ID/cause context.
Whole-environment checking returns no environment on partial success;
incremental extension preserves the checked prefix on failure. Both paths
enforce the same cumulative declaration-identity, expanded-node and
certificate-element limits, including generated family and constructor
signatures. Both prospective counters are committed only after successful
checking; failure (including late constructor validation or scalar replay)
leaves them unchanged. Whole-environment
checking also rejects an oversized input slice before traversal. No budget
parameter is reset internally between declarations. With the same initial
budget and an input slice within the declaration-count preflight limit,
successive appends consume the same fuel and report the same errors as
whole-environment checking. Extension does not revalidate the existing prefix or replay its scalar
certificates merely because a new declaration is appended. The checked handles cannot be
constructed from an error.

## 6. Review and testing scope

Focused standalone Rust tests cover universe formation and impredicative
Prop, exact sort mismatch, dependent local weakening, capture-avoiding beta
and let substitution, dependent application, reflexivity and abstract
family transport into Prop and data, rejected motives/endpoints/values,
nonreflection of equality assumptions, absence of proof irrelevance and
arbitrary axioms, exact global identity and ordered declarations, malformed
and unused subterms, signed word boundaries, Nat nonwrapping arithmetic,
shared depth/size limits, deterministic fuel exhaustion through delta,
and conversion step/depth budget equivalence for shared and separately
allocated equal syntax.
Incremental extension tests cover equivalence with whole-environment
checking under shared fuel (including exhaustion), atomic rollback of
failed family and theorem checks, cross-environment handle identity,
cumulative global and expanded-node ceilings including constructor
signatures, and extension of a previously checked scalar theorem without
replaying its certificate.
Inductive tests additionally cover generic List and Tree, structural length
and a two-child recurrence, indexed Vec constructor typing, motives depending
on both index and subject, dependent parameter and multi-index telescopes,
recursive IH order and type, recursive Prop predicates and empty-family
elimination, rejection of malformed, negative, nested, partial,
nonuniform and ill-indexed signatures, exact branch arity and motive sorts,
and open-context and resource limits.
Bool elimination tests cover both iota rules, computed signed comparisons
at word boundaries, dependent proposition and data motives, exact branch
endpoints, malformed motives and unselected branches, neutral conversion,
capture-avoiding transformations, checked open normalization, positivity
traversal of discarded branches, and syntax/fuel bounds.
Nat elimination tests cover both case and induction on literals and open
successors, dependent proposition and data motives, use of the exact
predecessor hypothesis, invalid motives and unselected branches, neutral
conversion, capture-avoiding transformations, positivity, bounded literal
recursion and arithmetic overflow. Empty-family tests distinguish valid
large elimination of checked empty Prop families (including indexed ones)
from arbitrary Prop elimination, wrong subjects, malformed motives and
incorrect branch counts. The Nat eliminator and empty Prop exception extend
the trusted typing and computation rules; these tests are not a formal
proof of their soundness or an independent review.

Scalar proof tests cover signed comparison transitivity and totality,
checked Not unfolding and empty-family recognition, wrong and malformed
certificates, wrong requested propositions, open locals, unsupported
quantification and proof-dependent values, traversal and bounded repeated
replay. No default verifier switch or implementation-level formal assurance
is claimed.

Not yet supported: mutual or nested inductives, recursion through function
fields, positivity modulo conversion, nonuniform parameters, omitted
impossible indexed branches, general fixpoints, Sigma/subtypes,
decidability, general classical principles, universe
polymorphism, proof irrelevance, propext, or the source-level elaboration
and model fidelity requirements for M3. This fragment and its tests do
not establish Lean equivalence or M3 corpus parity. The parent integration
and independent review must precede any wider exposure.
