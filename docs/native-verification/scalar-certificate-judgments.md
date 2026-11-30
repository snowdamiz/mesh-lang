# Native scalar BDD certificate judgments (M4)

**Status:** specification and implementation-level soundness argument for
`mesh-verify-core::scalar_certificate`. This is the M4 bounded BDD experiment,
not the RUP evidence format proposed in [scalar-design.md](scalar-design.md).
There is no claim of measured corpus parity, formal verification of the Rust
implementation, or readiness to change the default verifier.

## Obligation and trusted reconstruction

The checker takes a typed scalar `Model` and a proposed `Certificate`. It
revalidates the model by rebuilding its circuit via `Circuit::build`; it does
not accept a circuit supplied by the producer. The circuit has Boolean
variables `0 .. v`, in the order of `Circuit::input_bits` (bit-major across
arguments; Bool has bit zero, Int has bits 0 through 63). Each assignment
`a : {0, ..., v-1} -> {false,true}` corresponds to a complete typed input in
which Int bits represent a 64-bit two's-complement bit pattern. Conversely,
every typed input gives exactly one such assignment, including when there
are no inputs. No extra consistency constraints on assignments are needed.

Gate IDs are positions in a topologically ordered reconstructed circuit.
The gate denotation `G(g,a)` is defined by the five primitive cases:

- `Const(b)`: `b`;
- `Input(i)`: `a(i)`;
- `Not(x)`: `not G(x,a)`;
- `And(x,y)`: `G(x,a) and G(y,a)`;
- `Xor(x,y)`: `G(x,a) xor G(y,a)`.

The reconstruction contract is that `G(disagreement,a)` is true exactly
when the actual and expected results of the admitted typed model differ on
the input encoded by `a`. In particular, this contract requires exact
wrapping arithmetic modulo 2^64, signed comparisons, total Boolean and
selection semantics, and soundness of any circuit simplification or dead
gate elimination. It is **not** proved merely by validating BDD evidence.
The proof below is conditional on this reconstruction contract.

## Certificate structure

The two terminal IDs are `FALSE=0`, `TRUE=1`. A certificate carries a flat
vector of `BddNode { var, low, high }` records with positional IDs `2+i`, and
a vector `gate_roots` of exactly the reconstructed gate count. For every
nonterminal `n` in the certificate the structural judgment at variable count
`v` requires:

1. `n.var < v`.
2. Both child IDs are strictly less than `n`'s ID. Terminals are always valid;
   a nonterminal child must designate an earlier record.
3. Each nonterminal child has variable ID strictly greater than `n.var`.

Every gate root must be a terminal or an existing node. These checks apply
to **all** records and roots, not merely those reachable from disagreement.
No cyclic graph, forward reference, out-of-range variable or root, or
non-increasing variable edge is legal. A certificate is not required to be
canonical: duplicate and redundant nodes are structurally valid. The search
producer builds reduced ordered BDDs, but this checker does not rely on
uniqueness, reduction, or equality of IDs as a complete test of Boolean
function equality.

Define the denotation `B(r,a)` on valid root IDs:

- `B(FALSE,a)=false`, `B(TRUE,a)=true`.
- If `r` designates `(i,l,h)`, then `B(r,a)=B(l,a)` if `a(i)=false`, and
  `B(r,a)=B(h,a)` otherwise.

The child-ID rule makes this definition well-founded. The variable-order
rule additionally implies that a root-to-leaf path can test at most `v`
variables. Variables may be skipped; they are irrelevant on that path.

## Gate relation judgment

For a proposed root `r_g`, the semantic judgment is

```
forall a. B(r_g,a) = G(g,a)
```

The checker establishes it by proceeding in reconstructed circuit order:

- A constant gate must have its literal terminal as root.
- An input gate for variable `i` must have a root node exactly
  `(i,FALSE,TRUE)`.
- For a `Not`, `And` or `Xor` gate, look up the already checked operand
  roots. Check a local relation over these roots and the proposed result
  root. For `Not` use a dummy second operand `FALSE`.

The local relation for operator `op` is

```
R_op(x,y,z) := forall a. B(z,a) = op(B(x,a), B(y,a))
```

where `Not` ignores `y`. Unlike constructing a BDD for `op(x,y)`, checking
this relation works directly on the three supplied root IDs. It needs no
search-produced cache, unique table, or Boolean rewrite system.

### Synchronized Shannon traversal

For a triple of roots `(x,y,z)`:

- If all are terminals, test the corresponding truth-table row of `op`.
- Otherwise, let `i` be the least variable among the nonterminal roots of
  the triple. For each root `r`, form cofactors `r_0,r_1`: use its two
  children if its root variable is `i`, otherwise use `r` for both.
- Require **both** `R_op(x_0,y_0,z_0)` and `R_op(x_1,y_1,z_1)`.

Justification: every root either tests `i` at its top node or cannot test
`i` anywhere below it, by strict variable ordering and the choice of the
minimum. On the subcube `a(i)=b`, its denotation is that of `r_b`. Thus the
parent relation holds if and only if both cofactor relations hold: every
assignment lies in exactly one subcube, and the cofactors are independent of
`i`. Each nonterminal successor triple has strictly greater minimum
variable, so induction on the remaining variable order establishes that
accepting all reachable terminal rows proves the original universal gate
relation.

The executable uses depth-first worklist traversal instead of recursion. It
may memoize an entire triple within a single gate relation; the operator
is fixed for that traversal. When a triple has already been visited, all
of its child obligations were scheduled on its first visit. Acceptance
requires exhausting the worklist without any failing row or resource
failure; simply having recorded a triple does not make it a trusted
axiom. Skipping repeated triples therefore preserves the set of required
terminal rows. Once its cache reaches the fixed ceiling, the checker
continues without caching new states. This can consume additional work but
cannot change which truth-table rows are required.

## Acceptance theorem (paper argument)

Assume valid model semantics, sound circuit reconstruction and the
structural judgments above. If the checker returns success:

1. By induction on topological gate ID, the gate relation judgment holds
   for every gate. Constants and variables follow from the root shape;
   each other gate follows from its local Shannon relation and the
   induction hypotheses for its operand gates.
2. The final disagreement root is the literal `FALSE`, not merely a
   producer-provided claim that it is unsatisfiable. By the induction result,
   `G(disagreement,a)=B(FALSE,a)=false` for every bit assignment.
3. By the reconstruction contract and the correspondence of assignments
   with typed inputs, the model's actual result equals its expected result
   on every typed input.

The checker may reject semantically equivalent obligations when the
producer cannot provide a certificate within bounds. It may also reject
noncanonical representations at the literal constant/input shape checks
or at the final `FALSE` requirement. This does not weaken the acceptance
implication. A syntactic change to certificate bytes is not intrinsically an
error if the changed certificate still establishes the same exact
obligation. No separate digest or producer verdict substitutes for checking.
A negative verdict is a different judgment: the producer must supply a
concrete, typed input whose actual and expected results differ under
`Model::evaluate`. The BDD checker certifies positive equivalence only.

## Bounds and failure behavior

The checker's provisional ceilings are 500,000 nonterminal records,
250,000 gate roots (matching the circuit gate ceiling), and 25,000,000
checking steps. Serde decoding caps the two vector lengths independently,
rejects unknown fields and uses fallible allocation for vector storage.
Callers constructing certificates directly are subject to the same length
checks before circuit reconstruction. Reconstruction has separate model,
input-bit, gate and construction-step limits.

A checking step is charged for every structural node inspection, every
gate-root inspection, every gate relation initiation, and every popped
Shannon worklist triple (even repeated or terminal triples). Each step
performs a bounded number of ID/variable lookups and truth-table operations,
plus bounded memoization operations. The worklist holds at most `v+1`
triples (one deferred sibling per traversed variable), and the current
relation's cache holds at most 500,000 triples. Stack/cache storage grows
with fallible reserve operations; there is no recursive BDD traversal.
No partially checked certificate or partial worklist constitutes evidence.
Every structural, semantic, allocation or budget failure returns an error
and must remain unverified. The size/work ceilings are not a guarantee of
wall-clock time or a measured aggregate memory bound for the whole
verification pipeline. Outer transport byte limits, end-to-end deadlines,
canonical artifact identity and release qualification are separate concerns.

## Assurance boundary

This argument establishes the mathematical implication of the specified
judgments under their stated assumptions. It is not a mechanically checked
proof that Rust code implements those judgments, that Rust/Serde/hash table
implementations meet any particular absolute time bound, or that checked
Mesh source was faithfully bound and lowered to the model. In particular,
bit-blasting correctness and exact gate simplifications need their own
justification and tests; project replay must independently reconstruct and
bind the model to current source. Evidence search and its heuristics are
outside the positive-verdict trusted base, but the model admission and
reconstruction implementation, BDD checker, primitive semantics, and
relevant Rust/execution assumptions remain trusted. This is not a second
independent implementation of the whole verifier. M5 assurance and the
M4 differential/performance gates remain necessary before changing defaults.
