# Experimental independent scalar certificate verdict (M5)

**Status:** separate, experimental evidence checker; not a default switch,
a release claim, or a mechanically verified executable. This document
specifies the implementation in `mesh-verify-core::scalar_independent`.
It uses the current ordered BDD certificate format, not the earlier
proposed RUP format. See [certificate judgments](scalar-certificate-judgments.md)
and [circuit semantics](scalar-circuit-semantics.md).

## Scope and interface

```rust
pub fn check(
    model: &scalar::Model,
    cert: &scalar_certificate::Certificate,
) -> Result<(), IndependentError>
```

The primary evidence checker checks each gate relation by simultaneous
Shannon decomposition of two operand roots (one for NOT) and a claimed
result root. This experimental checker instead reconstructs the *function*
of each gate from its operands in a separately implemented canonical
function table, and compares it with the canonical function of the
claimed result. It calls neither the primary checker nor the decision
engine. The two paths share the typed model, `Circuit::build`, certificate
data types and transport size ceilings.

The circuit is rebuilt from the supplied model, not taken from evidence.
Its gate order, input bit order, primitive semantics and disagreement gate
are therefore the same as those of primary replay. The evidence checker
does not establish source-to-model correspondence or bit-blasting
correctness independently.

## Canonicalization of the supplied evidence

A certificate has literal terminals 0 and 1, positional nonterminal IDs
starting at 2, and exactly one root for every reconstructed gate. All
original nodes are examined in position order, including unused ones.
For each node `(i,l,h)`, require:

- `i` is a declared input bit.
- Both children are terminals or strictly earlier nodes.
- Each nonterminal child tests a strictly later variable than `i`.

These checks precede canonicalization, so an invalid edge cannot escape
validation through a redundant-node reduction. All gate roots are also
checked for existence, including gates which need no BDD operation.

Maintain a mapping from each supplied ID to a local canonical ID. The
canonical terminals are again 0 and 1. After mapping both children to their
canonical IDs `L,H`, map the parent to `L` if `L=H`. Otherwise intern the
full triple `(i,L,H)` in a checker-owned unique table. This is a bottom-up
reduction, not a requirement that the evidence itself be reduced. Neither
raw node identity nor producer data structures are trusted. Canonical IDs
are local to the checker and depend only on the fixed input traversal, not
on hash-table iteration order.

For a fixed variable order, reduced ordered BDDs are canonical: the
constant functions have unique terminal representations; a nonconstant
function's first essential variable must be its root; its distinct low
and high cofactors have unique reduced representations by induction on
the remaining variables. Thus two functions represented in this table
are equal on every assignment exactly when their canonical IDs agree.
Reduction and interning preserve the denotation of every supplied node by
induction on its original positional ID.

## Independent gate computation

For each gate in topological order, first check that every operand gate
precedes the current gate. Constants require their literal terminal and
inputs require a raw `(i,0,1)` node, matching the current primary
certificate contract. For the other operations, compute the canonical ID
of their result as follows. NOT uses a dummy second operand 0 and ignores
it in the terminal truth table.

1. Start with the pair of canonical operand IDs. A pair of terminals
   reduces to the corresponding truth-table entry for NOT, AND or XOR.
2. Otherwise split the pair on the smallest variable at either root.
   A root skipping that variable is its own cofactor in both branches.
3. Resolve both child pairs first. Look up their canonical results
   `L,H`. If equal, return that ID. Otherwise find the full triple
   `(i,L,H)` in the canonicalized supplied table.
4. Reject if the triple is absent; otherwise compare the resolved result
   for the original operand pair with the canonicalized claimed gate root.

In particular, no proposed output root participates in the pair
expansion, and no new decision-diagram node can be created during this
phase. The pair computation uses an explicit postorder worklist and a
table of completed pairs local to the current operation; an unfinished
pair is never considered a completed result. Missing triples are
permitted to terminate replay with rejection, not to assume their result
or fill in evidence.

For a valid certificate, this lookup-only algorithm is sufficient in
principle: each nonconstant reduced result encountered while descending
through operand cofactors is the restriction of the gate result under a
prefix of the variable order. Such a restriction is represented by a
subnode of the canonicalized gate root (possibly the root itself, if the
result skips the prefix variables). Every such nonterminal subnode is
present in the canonical table because the checker reduced the entire
supplied graph. A missing triple therefore cannot occur if the claimed
gate function is correct and the computation finishes within its bounds.

To see soundness, induct on the remaining variables for the pair
computation. A terminal row has the exact primitive truth value. For
nonterminals, the common split partitions all assignments into two
disjoint and exhaustive subcubes. The returned canonical ID denotes the
function with the independently computed low and high cofactors, by
reduction or exact triple lookup. By induction it denotes the primitive
operation on the two operands. Matching canonical IDs establishes the
claimed gate function. Then induct on reconstructed gate order: each
accepted root denotes its gate for every assignment. Finally require the
original root of the disagreement gate to be literal 0. The reconstructed
circuit's disagreement is therefore false on every input bit assignment.
Conditional on the circuit semantics, this establishes equality of the
typed actual and expected results for all inputs.

A noncanonical representation of a gate result can be accepted when its
canonical function agrees; the format still requires literal constant,
input and final false root shapes. A malformed certificate must never
produce an acceptance even if its reachable final root is constant.
Negative verdicts (counterexamples) are outside this checker.

## Resource bounds and deterministic failure

The existing certificate ceilings of 500,000 supplied nonterminals and
250,000 gate roots are checked before circuit construction and again at
the internal replay boundary. Model/circuit building has its own limits.
The independent checker has these additional bounds:

| Resource | Ceiling |
| --- | ---: |
| Input variables | 4,096 (shared circuit limit) |
| Canonical nonterminals and unique table entries | At most supplied nodes |
| Supplied-ID mapping entries | At most supplied nodes + 2 |
| Pair worklist length | Input variables + 1 |
| Completed pair entries per gate | 500,000 |
| Total checking steps | 25,000,000 |

A step is charged for each supplied node, each root reference, each gate
and every pair-worklist iteration (including terminal resolution,
deferred parent visits and cached-child lookups). The minimum variable
strictly increases from active parent pair to pushed child pair; there
is no recursive BDD traversal or reliance on process stack depth. All
checker-owned vector and hash table allocations grow via fallible
reservation. Cache cardinality and traversal depth are checked before
adding entries. No arbitrary hash-table iteration order affects traversal
or logical work accounting. Hash-table operations and the allocator
still have runtime costs; these are resource ceilings, not a measured
wall-clock or aggregate-memory guarantee. The two checkers have different
algorithms and resource costs, so one can exhaust its budget when the
other finishes.

Every invalid node, reference, relation, nonfalse disagreement, allocation
failure, circuit-build error or resource exhaustion returns an error.
Partial canonicalization, a filled memo table, or a partial gate replay
does not establish equivalence. A caller requiring an independent verdict
must fail closed if either the primary verification or independent replay
does not succeed; it must not silently fall back to a primary-only verdict.

## Focused tests and remaining assurance

The module includes a small two-variable truth-table oracle independent
of BDD search, an exhaustive test of all pairs of the 16 two-variable
functions for the primitive relations, and a handwritten circuit exercising
every gate kind. It tests valid redundant/duplicate evidence, forged
individual gate roots, malformed unused nodes, illegal references and
ordering, missing required functions, root count and literal root shape
violations. It also tests public replay for a changed and ill-typed model,
a concrete wrapping Int identity, the maximum variable-order depth, input
size and internal work/cache exhaustion, and repeated deterministic step
accounting. The module does not invoke the primary checker or producer
even in its tests. Cross-implementation corpus and resource measurements
should be conducted at integration.

This is independence of the executable **evidence-checking algorithm**,
not independent model admission, circuit translation, source binding or
Rust execution. The paper arguments above concern the specified judgments
conditional on correct reconstruction, rather than a mechanical proof of
the implementation, the Rust compiler, or its standard library. A second
successful evidence check is additional assurance against bugs in the
primary checker, not a guarantee that shared assumptions or implementations
are sound. Neither this module nor its tests qualifies the native backend
for a default switch. Integration, exact artifact identity, corpus parity,
performance and release proof gates remain separate.
