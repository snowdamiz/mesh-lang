# Experimental dependent built-ins (v1)

Status: checked declaration templates for the experimental dependent core,
not a new compiler admission policy, independent verdict, or release claim.
See [core judgments](dependent-core-judgments.md) and
[M1–M3 migration design](proof-migration-design.md).

## Adapter contract and identity

`compiler/meshc/src/verify_dependent_builtins.rs` provides fixed
`GlobalId` constants and two ordered declaration collections:

- `declarations() -> Result<Vec<Declaration>, CheckError>` contains the
  foundational data, proposition, computation and equality declarations.
- `list_predicate_declarations()` is an optional extension: append its
  declarations to the foundational collection in that order. It is separate
  so executable-model clients need not consume kernel fuel on unrelated
  proof-side predicates and logical lemmas. The extended collection currently
  exceeds the default 100,000-step kernel allowance; use an explicitly
  bounded shared request budget adequate for the full environment and proof
  checks (the focused library tests reserve two
  `SCALAR_PROOF_CHECK_COST` allowances plus 2,000,000 ordinary steps).

Both return **raw syntax**, not an environment or approval. Prepend them to
admitted model declarations and call `dependent::check_environment` on the
complete sequence with the request's shared budget. A construction error,
declaration error, invalid application, or exhausted budget must not result
in verified evidence. Do not trust an ID alone or install an unresolved
global with an assumed signature.

All IDs have owner bytes `mesh-dependent-builtins-v1` followed by six zero
bytes and an explicitly assigned u32 ordinal in the implementation. Adapters
must reserve that owner rather than allocate source IDs within it. Family,
constructor, definition and theorem IDs are distinct. Never recycle an
ordinal or change an existing signature within this version. A model using
a new built-in version must establish the version's semantics afresh.
Display names are a convenience of the source binding adapter; the kernel
looks up only exact IDs. No Lean text parsing or implicit axiom admission
occurs.

The signatures below use Type for core `Sort(1)` and Prop for `Sort(0)`.
All argument positions, including type and proposition parameters,
constructor parameters, dependent predicates, and equality endpoints,
are **explicit**. Apply a constant by a chain of core `Node::App`.
No universe polymorphism, coercion, proof irrelevance, unification,
or implicit argument inference occurs in the built-in collection.

## Data types and computation

In each row, the names in uppercase are Rust constants. `A, B : Type`
unless otherwise stated. Constructor declaration order is the order shown;
the core derives the branch telescope from these signatures, omitting
uniform parameters as branch binders.

| ID | Signature |
| --- | --- |
| `UNIT` | Unit : Type |
| `UNIT_INTRO` | Unit |
| `EMPTY` | Empty : Type (no constructors) |
| `LIST` | (A : Type) → Type |
| `LIST_NIL` | (A : Type) → List A |
| `LIST_CONS` | (A : Type) → A → List A → List A |
| `PROD` | (A B : Type) → Type |
| `PROD_MK` | (A B : Type) → A → B → Prod A B |
| `SIGMA` | (A : Type) → (B : A → Type) → Type |
| `SIGMA_MK` | (A : Type) → (B : A → Type) → (a : A) → B a → Sigma A B |
| `SUBTYPE` | (A : Type) → (P : A → Prop) → Type |
| `SUBTYPE_MK` | (A : Type) → (P : A → Prop) → (a : A) → P a → Subtype A P |

A Mesh tuple of arity greater than two may be represented by the adapter as
the existing right-nested product convention. That mapping is not itself a
kernel rule, and must preserve both arity and nesting of the admitted model.

Checked definitions:

| ID | Explicit arguments and result |
| --- | --- |
| `PROD_FST` | A, B, p : Prod A B ↦ A |
| `PROD_SND` | A, B, p : Prod A B ↦ B |
| `SIGMA_FST` | A, B, p : Sigma A B ↦ A |
| `SIGMA_SND` | A, B, p : Sigma A B ↦ B (Sigma.fst A B p) |
| `SUBTYPE_VAL` | A, P, p : Subtype A P ↦ A |
| `SUBTYPE_PROPERTY` | A, P, p : Subtype A P ↦ P (Subtype.val A P p) |
| `EMPTY_ELIM` | A : Type, x : Empty ↦ A |
| `EMPTY_ELIM_PROP` | P : Prop, x : Empty ↦ P |
| `LIST_APPEND` | A, xs : List A, ys : List A ↦ List A |
| `LIST_LENGTH` | A, xs : List A ↦ Nat |

Projections are constructor case splits, including explicitly dependent
motives for Sigma.snd and Subtype.property. Their branch result types
convert by constructor reduction; no cast or proof irrelevance is used.

Append uses structural induction on its first list with the second list
fixed. Its equations are `append A nil ys = ys` and
`append A (cons h t) ys = cons h (append A t ys)`. Length is structural
induction on the list, with nil returning Nat zero and cons using exact
`NatSucc` on the induction hypothesis. Length is not machine Int; it
inherits the core's bounded Nat normalization behavior. These equations
describe the definitions, not global axioms or symbolic rewrite rules.

## Propositions and equality

Here P and Q are Prop; A and B are Type.

| ID | Signature |
| --- | --- |
| `TRUE` | True : Prop |
| `TRUE_INTRO` | True |
| `FALSE` | False : Prop (no constructors) |
| `AND` | Prop → Prop → Prop |
| `AND_INTRO` | (P Q : Prop) → P → Q → And P Q |
| `OR` | Prop → Prop → Prop |
| `OR_INL` | (P Q : Prop) → P → Or P Q |
| `OR_INR` | (P Q : Prop) → Q → Or P Q |
| `EXISTS` | (A : Type) → (P : A → Prop) → Prop |
| `EXISTS_INTRO` | (A : Type) → (P : A → Prop) → (a : A) → P a → Exists A P |
| `NOT` | Prop → Prop; definition P ↦ (P → False) |

`AND_LEFT(P,Q,h)` and `AND_RIGHT(P,Q,h)` respectively produce P and Q
from h : And P Q by a case split with a Prop motive. `FALSE_ELIM(P,h)`
produces P from h : False by an empty case split. The core intentionally
disallows data elimination from nonempty Prop families, even singleton
families. The checked empty-family exception permits empty elimination
into data, not extraction of a witness. In particular there is no
projection extracting a witness from Exists into Type; use an explicit Prop elimination instead.

Equality formation and reflexivity are kernel nodes, not assumed globals.
The library provides these additional, transparent theorem bodies:

| ID | Explicit parameters | Result |
| --- | --- | --- |
| `EQ_SYMM` | A, x : A, y : A, p : Eq(A,x,y) | Eq(A,y,x) |
| `EQ_TRANS` | A, x : A, y : A, z : A, p : Eq(A,x,y), q : Eq(A,y,z) | Eq(A,x,z) |
| `CONGR` | A, B, f : A → B, x : A, y : A, p : Eq(A,x,y) | Eq(B,f x,f y) |

Symmetry transports reflexivity with motive z ↦ Eq(A,z,x);
transitivity transports p with motive t ↦ Eq(A,x,t) along q;
congruence transports reflexivity of f x with motive z ↦ Eq(B,f x,f z).
The core checks each motive, the equality evidence and its endpoints,
and the transported term. These are the fixed Type(0)-carrier instances,
not a polymorphic equality library across arbitrary universes.

## Optional proof-side logical lemmas

These declarations are appended by `list_predicate_declarations()`; the
foundational collection and its existing signatures remain unchanged.

| ID (ordinal) | Explicit arguments and result |
| --- | --- |
| `IFF` (54) | P, Q : Prop ↦ Prop |
| `IFF_INTRO` (55) | P, Q, f : P → Q, g : Q → P ↦ Iff P Q |
| `IFF_MP` (56) | P, Q, h : Iff P Q ↦ P → Q |
| `IFF_MPR` (57) | P, Q, h : Iff P Q ↦ Q → P |
| `MT` (58) | P, Q, f : P → Q, h : Not Q ↦ Not P |

Iff is a Prop family with one constructor containing both implications.
Its projections use Prop elimination and return functions, including when
partially applied to the equivalence witness. `mt` is the lambda
`fun p => h (f p)`, not a classical reasoning axiom.

## Optional proof-side list predicates

The following are true indexed Prop families; their witnesses are
constructor applications and not opaque assumptions. A is Type, a and h
are elements of A, xs, ys, zs and t are lists of A, and R : A → A → Prop.
Notation h::t abbreviates the explicit list constructor.

| ID | Explicit arguments and result |
| --- | --- |
| `LIST_MEM` | A, a, xs ↦ Prop |
| `LIST_MEM_HEAD` | A, a, t ↦ Mem A a (a::t) |
| `LIST_MEM_TAIL` | A, a, h, t, p : Mem A a t ↦ Mem A a (h::t) |
| `LIST_PAIRWISE` | A, R, xs ↦ Prop |
| `LIST_PAIRWISE_NIL` | A, R ↦ Pairwise A R nil |
| `LIST_PAIRWISE_CONS` | A, R, h, t, lower : (∀ z : A, Mem A z t → R h z), p : Pairwise A R t ↦ Pairwise A R (h::t) |
| `LIST_PERM` | A, xs, ys ↦ Prop |
| `LIST_PERM_NIL` | A ↦ Perm A nil nil |
| `LIST_PERM_CONS` | A, h, xs, ys, p : Perm A xs ys ↦ Perm A (h::xs) (h::ys) |
| `LIST_PERM_SWAP` | A, a, h, t ↦ Perm A (h::a::t) (a::h::t) |
| `LIST_PERM_TRANS` | A, xs, ys, zs, p : Perm A xs ys, q : Perm A ys zs ↦ Perm A xs zs |

Mem's element and Pairwise's relation are uniform parameters, and their
list is an index; Perm has two list indices. Each recursive constructor
field is a direct uniform occurrence of the same family.

| Derived theorem ID | Explicit arguments and result |
| --- | --- |
| `LIST_PERM_REFL` | A, xs ↦ Perm A xs xs |
| `LIST_EQ_OR_MEM_OF_MEM_CONS` | A, a, h, t, p : Mem A a (h::t) ↦ Or (Eq(A,a,h)) (Mem A a t) |
| `LIST_PAIRWISE_OF_CONS` | A, R, h, t, p : Pairwise A R (h::t) ↦ Pairwise A R t |
| `LIST_REL_OF_PAIRWISE_CONS` | A, R, h, t, p : Pairwise A R (h::t) ↦ (∀ z : A, Mem A z t → R h z) |

Perm.refl inducts structurally on the list. The inversion theorems use
dependent indexed case splits with a motive that itself cases on the
list index. This gives a valid proposition at every index, including nil:
False for Mem inversion (which has no nil witness constructor),
True for Pairwise inversion (with a checked trivial nil branch).
For a cons index the motive computes the actual conclusion. No
unchecked index unification, impossible-branch omission or constructor
injectivity is required.

### Membership preservation under permutation

| Derived theorem ID (ordinal) | Explicit arguments and result |
| --- | --- |
| `LIST_MEM_OF_EQ` (59) | A, a, h, t, e : Eq(A,a,h) ↦ Mem A a (h::t) |
| `LIST_MEM_CONS_CASE` (60) | A, a, h, t, P : Prop, f : Eq(A,a,h) → P, g : Mem A a t → P, p : Mem A a (h::t) ↦ P |
| `LIST_MEM_CONS_MAP` (61) | A, a, h, xs, ys, f : Mem A a xs → Mem A a ys ↦ Mem A a (h::xs) → Mem A a (h::ys) |
| `LIST_MEM_SWAP` (62) | A, a, h, k, t ↦ Mem A a (h::k::t) → Mem A a (k::h::t) |
| `LIST_PERM_MEM_IFF` (63) | A, xs, ys, p : Perm A xs ys, a : A ↦ Iff (Mem A a xs) (Mem A a ys) |

The first helper transports head membership along Eq(A,a,h) with motive
`z ↦ Mem A a (z::t)`. The case helper eliminates the checked disjunction
from Mem inversion, applying the appropriate continuation. The map helper
preserves head membership and maps tail membership; swap splits membership
at each of the first two positions, reconstructing the indexed witness at
the corresponding position in the new list.

`List.Perm.mem_iff` is dependent induction on the actual permutation
witness, holding `a` fixed. Its motive ranges over both list indices and
the witness with result `Iff (Mem A a xs) (Mem A a ys)`:

- Nil uses identity implications on empty-list membership.
- Cons maps the head-preserving constructor using the forward and backward
  implications from the recursive hypothesis.
- Swap applies the checked membership swap in opposite directions.
- Trans composes the two forward hypotheses in order, and the two backward
  hypotheses in reverse order (the common middle index is checked).

This proves membership preservation from a permutation, not the converse:
set membership alone does not characterize permutation multiplicities.

### Bool conditional equalities

Write `ite(b,x,y)` for core `BoolEliminate` with `motive_sort = 1`,
constant Type motive `fun _ : Bool => A`, subject b, `on_false = y`,
`on_true = x`. This is the core syntax used for executable Bool conditionals,
not a separate uninterpreted function.

| ID (ordinal) | Explicit arguments and result |
| --- | --- |
| `ITE_EQ_LEFT` (64) | A, b : Bool, x y : A, h : Eq(Bool,b,true) ↦ Eq(A,ite(b,x,y),x) |
| `ITE_EQ_RIGHT` (65) | A, b : Bool, x y : A, h : Not(Eq(Bool,b,true)) ↦ Eq(A,ite(b,x,y),y) |

The left lemma transports reflexivity from the true branch along the
symmetry of h. The right lemma uses dependent Bool elimination: the false
branch returns reflexivity; the true branch derives False by applying h
to reflexivity, then eliminates False into the required equality. The
condition proof varies with the scrutinee in the motive. These are
Bool-specific lemmas, not general decidable-Prop `ite` theorems. A source
adapter must establish the same condition and branches and supply exactly
the checked evidence; these names do not authorize rewriting by spelling.

### Signed 64-bit order compatibility

Let `LE(a,b) = Eq(Bool, Prim(IntLe,[a,b]), true)` for core machine
Int terms a and b. In the optional proof-side extension:

| ID (ordinal) | Explicit arguments and result |
| --- | --- |
| `INT_LE_TRANS` (66) | a b c : Int, p : LE(a,b), q : LE(b,c) ↦ LE(a,c) |
| `INT_LE_OF_NOT_LE` (67) | a b : Int, h : Not(LE(a,b)) ↦ LE(b,a) |
| `BITVEC_SLE_IFF_TO_INT_LE` (68) | a b : Int ↦ Iff(LE(a,b),LE(a,b)) |

The compatibility names `Int.le_trans` and `Int.le_of_not_le` are
restricted to signed, two's-complement 64-bit order, not unrestricted
mathematical Int. The name `BitVec.sle_iff_toInt_le` does not introduce a
new conversion or a separate mathematical integer sort. Both sides are
the exact same signed-word predicate; the theorem constructs Iff with
two checked identity implications. Thus `Iff.mp` and `Iff.mpr` can be
applied (including partially applied) using the ordinary checked Iff
projections.

Transitivity uses `Node::ScalarProof` with a certificate for the entire
closed quantified proposition. Reversal first establishes the scalar
implication from `Eq(Bool,Prim(IntLe,[a,b]),false)` to `LE(b,a)`, also
universally quantified over the two machine words. A dependent Bool
elimination turns the checked Not premise into that equality-to-false:
the false case returns reflexivity; the true case derives False by
applying the Not hypothesis to reflexivity at true and eliminates the
contradiction. There are no unchecked order axioms or assumptions that
an arbitrary Prop global denotes negation.

For each scalar subproof, the checked core reconstructs the finite
obligation from the exact proposition. Ordinary elaboration loads the
repository-owned evidence in
`compiler/meshc/src/verify_dependent_int_le_trans.bin` and
`compiler/meshc/src/verify_dependent_int_le_reversal.bin` instead of
running scalar search. These private binary fixtures contain exactly the
same finite obligation model and BDD certificate values as the prior
JSON fixtures. This representation is only for compiler-internal loading;
the public evidence and replay formats are unchanged.

The private transport has the following canonical byte layout:

| Field | Encoding |
| --- | --- |
| Transport magic/version | Eight ASCII bytes `MESHSB01` |
| Scalar evidence version | Little-endian u32 (currently 2) |
| Scalar model version | Little-endian u32 (currently 1) |
| Model byte length | Little-endian u32 |
| BDD node count | Little-endian u32 |
| Gate root count | Little-endian u32 |
| Exact model | Canonical compact JSON, using the core's model encoding |
| BDD nodes | In order, three little-endian u32 values per node: var, low, high |
| Gate roots | In order, one little-endian u32 per root |

The loader limits each file to 4 MiB, its model to 4 KiB, and each
certificate vector to the corresponding core count limit. It checks
versions and the exact expected total length before decoding or allocating
the vectors, uses the core's bounded model decoder, and reserializes only
the small model to reject noncanonical model JSON. Fixed-width records
have a unique encoding, with no padding, optional fields or trailing
data; there is no need to reserialize the large certificate. The loader
compares the stored model to the reconstructed proposition's obligation.

Only the decoded data is cached in memory, not a checked environment
or a proof verdict. Every consuming declaration check still invokes
the kernel's `ScalarProof` rule, including reconstruction of the
obligation, charging the bounded checking budget, and independent
certificate replay against that obligation. Invalid evidence or
insufficient resources cannot establish the theorem; there is no runtime
fallback to search or unchecked admission. The mathematical justification
is the universal certificate judgment over all input bit patterns, not
boundary sampling. See [scalar certificate judgments](scalar-certificate-judgments.md).
This shares the native scalar model, circuit semantics and certificate
checker and therefore is not independent assurance of those semantics.
It is not a formal proof of the Rust implementation or of the source
adapter's fidelity.

#### Maintainer certificate regeneration

The certificates are produced deterministically by the native scalar
decision procedure from the same closed proposition constructors used
by the library. The producer removes only BDD nodes unreachable from
every gate root and renumbers the remaining nodes in original topological
order; no gate roots are omitted. The regeneration test checks both
resulting certificates through the kernel before writing either file.
When the obligation reconstruction, scalar evidence or model version, or
private transport version changes, regenerate and review the two files,
then recompile and test:

```sh
cargo test -p meshc verify_proof::dependent_builtins::tests::regenerate_signed_scalar_certificates -- --ignored --exact
cargo test -p meshc verify_proof::dependent_builtins::tests::
```

The normal fixture test decodes the embedded data, compares its model
with the current obligations, checks it through the kernel, regenerates
the compact certificates using bounded search, and requires byte-for-byte
equality. Loader tests reject stale transport, model or evidence versions,
stale obligations, malformed or oversized lengths/counts, and noncanonical
model JSON. They also demonstrate
that a well-formed but corrupted certificate fails kernel replay even
when its model matches and its decoded data is cached. Search failure
during regeneration is an error, not permission to change the proposition.

## Tests and limitations

Focused Rust tests in the built-in module check both complete
declaration collections against the dependent kernel with bounded shared
budgets, compare concrete append/length and product/dependent projections,
apply equality, logic and list-predicate theorems at exact propositions,
and reject mismatched equality evidence, reversed permutation endpoints,
false evidence, inappropriate sorts, duplicate globals, and insufficient
checking fuel. Further tests apply both directions of membership preservation
for all permutation constructors, reject wrong member and permutation
endpoints, check Iff projections and partial application with `mt`, and
check Bool conditional equalities with correct and incorrect evidence.
Signed-order tests exercise the compatibility bridge and both order
lemmas at signed machine boundaries, reject reversed comparison
endpoints, and attempt to reuse a transitivity certificate with a false
conclusion.

This library does not provide a general elaborator or validation of
source-level spelling, type/index inference, implicit arguments, theorem
binding, executable model fidelity, or replay identity. It does not supply
general decidable-Prop conditionals, classical axioms, arbitrary universe
instances, unbounded mathematical integer order, or general constructor
no-confusion. Unsupported source forms must remain unverified. Checking
these terms is a local kernel test, not proof of the Rust kernel's
soundness or of Lean/reference parity. No production backend or default
verification mode is changed by the collection.
