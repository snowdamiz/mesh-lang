# Experimental independent verdict for ordinary proof declarations

**Status:** second implementation of the ordinary proof AST judgments,
pending independent review and integration. Not a default backend,
release claim, formal Rust verification result, or proof of Mesh
model extraction.

## Scope and interface

`mesh-verify-core::proof_independent::check_declarations(&[proof::Declaration],
proof::Limits) -> Result<(), IndependentProofError>` checks a sequence from
an empty declaration environment. It shares the public raw syntax and limit
types with [the ordinary proof core](core-judgments.md), but does not invoke
`CheckedEnvironment`, its normalization/substitution helpers, its checked
environment, proof elaboration or proof search. The primary checker is used
only in differential tests.

The input language is exactly the current ordinary AST: Bool, signed
64-bit machine Int, and mathematical Nat (u64 literals only); typed
conditionals, unary and binary scalar operations; equality, truth,
falsehood, universal and existential quantification, implication,
conjunction and disjunction. The implementation checks every currently
represented evidence constructor, including application, instantiation,
conjunction projections, disjunction elimination, ex falso, equality
transport and exhaustive Boolean cases. It does not decide arbitrary
propositions, enumerate Nat or Int, assume algebraic identities on open
terms, extend the accepted scalar signature, or add rules for inductive,
dependent or list proof ASTs.

All declaration identities are exact structural keys, and definition
and theorem identities occupy the same namespace. An identity can become
visible only after its declaration has been checked against the previous
prefix. There are no external axioms, caller-installed premises, recursive
definitions, forward references or unchecked theorem facts. Failure aborts
the sequence; no partially checked environment escapes. An empty sequence
is vacuously well-formed, not evidence that any particular requested
obligation was present.

## Independent representation and conversion

The primary checker recursively constructs normal-form trees with absolute
binder levels and shifts them when moving a proposition between contexts.
The second checker instead converts the public syntax into flat arenas:

- Every lexical term binder receives a fresh variable node identity, distinct
  from every other binder even if their raw absolute levels coincide.
  The local term context is a vector of these variable handles. A raw
  variable level selects a handle from that vector; assumptions are stored
  as proposition handles in a separate vector.
- Semantic term nodes record their exact sort, and formulas refer to
  already-checked term or formula handles. Closed definitions store
  their resulting typed term. Typed smart constructors validate the
  scalar signatures and both branches/operands before reducing a literal
  operation. Integer arithmetic uses unsigned 64-bit words with wrapping
  operations; signed comparisons flip the sign bit and compare unsigned
  words. This implements the specified signed two's-complement ordering.
- Comparison of normal forms traverses the arenas. For matching
  quantifiers, it temporarily pairs their variable identities, requiring
  their sorts and quantifier kinds to agree. Variable occurrences must
  refer to the same paired binder, or to the same free identity when
  neither is paired. This explicit alpha comparison does not renumber
  terms or use the primary checker's derived tree equality.

For example, the premise `forall n : Nat. n = n` has its own fresh Nat
identity. Introducing an unrelated Bool binder leaves that premise
unchanged. Comparing it with a quantified goal pairs its Nat binder with
the goal's corresponding Nat binder rather than shifting a numeric level.

## Context and evidence invariants

The typing and evidence rules are the ones in
[core-judgments.md](core-judgments.md), not a new proof calculus.

Substitution is replacement of a specific variable handle with an
already-typed term handle. All other binder identities stay unchanged.
The witness is checked in the outer context, before the quantified
variable is available to it, so it cannot refer to that fresh identity
or to inner quantifier identities. The substitution traversal rebuilds
affected scalar nodes through typed smart constructors, permitting
previously open expressions to reduce. It stops at any binder of the
substituted identity. Shared term handles require neither copying nor
renumbering to insert the witness under another binder.

Assumptions retain their original free variable identities and can be
compared under extended contexts without weakening. Similarly, a closed
theorem can be compared in an arbitrary local context: all its variable
uses were bound during its own formation, and alpha comparison preserves
the distinction between free and bound variables.

Boolean cases remove the selected variable handle from the active raw-level
lookup vector and substitute its literal value in the goal and every
active premise. Quantifiers with the same original raw numeric level in
an earlier premise have unrelated identities and are unaffected. Each
branch restores the original variable and assumption context afterward;
the second branch starts from the original context, not the first
branch's specialization. Both branches must check. Exhaustiveness rests
on Bool's two possible values, not on a new assumption.

Existential introduction and universal elimination check the witness
against the annotated binder sort and check the resulting exact instance.
Transport forms the predicate in a fresh extended context, checks both
terms against its sort, compares the target instance with the requested
goal, and separately checks equality of the endpoints and evidence of
the source instance. Other elimination annotations likewise describe
required subjudgments rather than asserting facts. Every local assumption
is introduced only by an appropriate implication or disjunction rule;
branches discharge their assumptions independently.

## Bounds and failure

One deterministic budget is shared across the entire declaration sequence.
Visits to raw and semantic nodes, fresh arena allocations, alpha-pair
lookup scans and Boolean context compaction consume steps. Every arena
node stores its structural height; allocation checks this height,
and insertion of a shared witness checks its height at the actual
substitution depth. Recursive traversals check their own depth as well.
Arena references always point to previously allocated internal nodes, so
they cannot introduce cycles. Arenas store nonrecursive handles, not
recursive owned trees. No arbitrary input tree is cloned or compared
without a bounded traversal.

The caller's depth limit must not exceed `proof::MAX_DEPTH`. Bounds apply
to borrowed AST checking and internally generated terms, not to the
caller constructing, deserializing or dropping unbounded syntax. Step
accounting is intentionally independent of the primary implementation;
resource limits can produce different rejection thresholds. In particular,
substitutions share witness handles rather than allocating repeated copies,
whereas alpha comparison visits the unfolded structure with a budget.
The arena may retain intermediate nodes until the call returns, and its
allocation count is bounded by the step budget. These are abstract
deterministic work/depth bounds, not wall-clock or byte guarantees.

Unknown identities, unsupported or mismatched types/rules, unbound
references, proposition mismatches and resource exhaustion all return
errors. Errors in a declaration carry its identity. Integration must
treat any failure or disagreement as unverified; it must not substitute
a second-checker success for a primary rejection.

## Validation and assurance limits

The module's differential tests use independently specified expected
acceptance/rejection, checking both implementations against those outcomes.
They cover every evidence constructor, all scalar operator/sort
combinations, signed/wrapping boundaries, dead-branch typing, nested
quantifiers, free-versus-bound comparisons, witness capture avoidance,
Boolean specialization and branch isolation, transport, exact declaration
identity and ordering, resource bounds and invalid annotations.
Tests are evidence of implementation behavior, not a proof of correctness.

This check provides independent implementation evidence for the modeled
ordinary proof calculus only. Both implementations share the public AST,
primitive semantic specification and caller-supplied model. They may share
specification mistakes; neither authenticates the source-to-model
translation, model identity or theorem inventory. Exact theorem identity,
requirement binding, canonical artifacts, bounded decoding, current
compiler/model correspondence and replay integration remain necessary
outside this module. This is not independence from the Rust toolchain,
a machine-checked proof of the Rust implementation, or assurance for
arbitrary Mesh execution. No release or parity claim follows from this
experimental checker.
