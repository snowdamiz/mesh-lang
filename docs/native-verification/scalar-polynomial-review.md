# Independent review of bounded modular scalar polynomial sharing

**Disposition: conditional approval for the existing opt-in native scalar
backend.** No confirmed mathematical incorrectness in the reviewed
normalization or its integration into circuit construction. The new
translation rule is sound by the construction argument below, conditional
on the existing validated-model and primitive bit-blasting semantics.
This is not a qualification receipt, a recommendation to switch the
default backend, or a mechanized proof of the executable.

## Scope and provenance

Follow-up to [the secondary scalar certificate review](scalar-secondary-review.md)
and its shared-reconstruction, resource and independent-verdict findings.
Review of the new polynomial module, circuit integration, scalar replay
version boundary and relevant tests by source inspection. The checkout
is dirty, based on HEAD `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`.

Reviewed snapshots (SHA-256):

| Path | SHA-256 |
| --- | --- |
| compiler/mesh-verify-core/src/scalar_polynomial.rs | ee3c617629e84ae69c3e9a335fb0db3a10867657463780abf066886fbc1cd812 |
| compiler/mesh-verify-core/src/scalar_circuit.rs | 2582bc37b7235e9190c264a0e2750b4abc2c51680b611964e72393f5c06b727d |
| compiler/mesh-verify-core/src/scalar.rs | 9aaa722c1819314e8859eb053bef3a8f98ea7d4976b7d347b172a09c8f864a06 |
| compiler/mesh-verify-core/src/scalar_certificate.rs | 97a9a263c16b0cbe3c7067e5a1dad09c81cdebec4c198becd7e71a353e5f3ba2 |
| compiler/mesh-verify-core/src/scalar_independent.rs | 221ea17f735b17544f19b164dd9eb7ab063ff5c4fc2ee093aa3ff6cba13c5f80 |
| compiler/mesh-verify-core/src/scalar_decision.rs | ecc4bd66846df969adec7dc33a367a365aec3b46c947758dbdd8580e2b250098 |
| compiler/mesh-verify-core/src/replay.rs | 3bf4c15fdf5dfbf84d62a241f553e5faf5260d1546e0e14d29586d1f5ea5209b |
| compiler/mesh-verify-core/tests/scalar_reference.rs | 760bf5fd4e8c8a4118330970f5d2d1bc61cd65b9fa85f2c2fb3a88db5702b9af |
| docs/native-verification/scalar-circuit-semantics.md | 67d0f4b08b00d1c4378ee2a04c7edde3a08b4d7bf27609830c4ea6b93dfcc783 |
| proof/native-verification/ScalarEvidence.lean | b3b8fcf7d7688a058711303e5afc01255c1ceb96ce1ebf30d3cde1694e8153d6 |

No builds, tests, reference solver executions or proof checks performed.
All findings below are source-level; test names describe inspected
coverage, not observed passes.

## Findings

| ID | Severity | Finding and disposition |
| --- | --- | --- |
| P1 | Medium (coverage) | Only degree-limit fallback has a full-circuit differential test. Term and work limits are tested locally, not through the mixed successful/failed-key circuit path. Require boundary and downstream fallback regressions. |
| P2 | Medium (coverage; prior S2/S4) | The new successful distributive/associative/commutative identities compact to a single false gate. Both evidence algorithms accept the intended one-gate certificate in the test assertions, but this is not independent validation of the normalization or of symbolic gate relations after reuse. Extend the fixed reference corpus to execute both checkers on positive evidence and add nontrivial observations of reused words. |
| P3 | Medium (resource qualification; prior C4/S1) | Deterministic limits bound logical work and retained terms, not actual hash-table probes, allocation time, or aggregate memory/deadline. The shared validation allocation remains infallible. Native replay also performs repeated reconstruction without the normal native scalar wall-clock deadline wrapper. Scope the resource claims, and measure combined operations and map failures before qualification. |
| P4 | Low (compatibility coverage) | Evidence/verifier bumps to 2 are correct; old preview evidence version is explicitly rejected. The replay golden fixture is Boolean and insensitive to this translation change. Add a version-2 arithmetic-sharing artifact round trip, explicit old verifier-header rejection and repeatability across processes. |
| P5 | Medium (qualification limitation) | The optimization is eager and incomplete. Gates for the first representative and unrelated model nodes still consume pre-compaction limits. Polynomial limits decline sharing, not ordinary circuit limits. No guarantee of acceptance-set containment, universal distributivity support or performance improvement follows. Report measured coverage rather than generalizing the new identities. |

P1, P2 and P4 identify gaps in regression coverage, not demonstrated
incorrect results. P3 and P5 are limitations to account for in
qualification; in particular, P3's replay deadline issue predates or lies
outside the new polynomial rule. No implementation changes were made.

## 1. Exact atom identity and canonical polynomial representation

Let R = Z/(2^64), and fix an arbitrary assignment to the model's typed
inputs. Write V(i) for the original model semantics of its Int node i,
interpreted in R. This interpretation is a bijection between the signed
machine Int values and 64-bit residues; it does not impose a signed order
on R.

`Model::validate` checks all positions, references and types before any
normalization (`scalar.rs:263–339`, `scalar_circuit.rs:113–125`).
Consequently the private normalizer can rely on an earlier argument
having a corresponding positional entry. Model node and input caps also
make the positional conversions to u32 exact.

Use the following valuation on the normalizer's formal atom namespace
(`scalar_polynomial.rs:14–19,168–217`):

- `Input(k)` evaluates to input k's residue. Multiple positional input
  nodes referring to that index denote the same atom. Distinct input
  positions are not identified merely because their types or any sampled
  values agree.
- `Opaque(i)` evaluates to V(i) for that exact model node. Currently the
  only nonarithmetic Int constructor needing this treatment is an Int
  select. Distinct selects remain distinct formal atoms even when their
  children agree. The tagged enum separates opaque IDs from input IDs
  even when their numeric payloads coincide. The table is local to one
  model reconstruction, never reused across models.
- Padding is not an atom in the occupied prefix. The constant monomial
  has degree zero, all padding. The single-atom constructor sets just the
  initial slot; product appends only the other occupied prefix and sorts
  that prefix. The remaining slots stay padded. No operation discards
  repeated factors.

For every initialized monomial, its degree and sorted occupied prefix
determine its formal multiset; full equality and hashing of the whole
fixed-size record are therefore consistent with that multiset (including
canonical padding). A monomial evaluates to the product of its factors
in R, the empty product being one. A polynomial evaluates to the sum of
its coefficient-weighted monomials; the empty sum is zero.

The sparse vector invariant is strictly sorted monomials and nonzero
coefficients. It is maintained by exact binary search and insertion,
wrapping coefficient addition at existing monomials, and removal only
when that new coefficient is zero (`scalar_polynomial.rs:54–55,80–147`).
A zero contribution changes no entry. No hash digest is used as
mathematical identity. The derived Eq/Hash and the full-key map compare
entire polynomial records.

## 2. Modular soundness and preservation of circuit denotation

Induct on positions of the original validated DAG, with two simultaneous
invariants:

1. Every present polynomial at position i evaluates to V(i) for every
   typed assignment.
2. Every previously translated circuit value denotes exactly the original
   typed node, bit-for-bit.

For invariant 1, literals cast to u64 yield their two's-complement
residues; input and opaque valuations satisfy the definition. For a
successful negation, additive coefficients are negated with
`wrapping_neg`. Addition and subtraction sum the left terms and signed
right terms. Multiplication visits each pair of terms, multiplies
coefficients with `wrapping_mul`, and concatenates/sorts factors.
Ring distributivity, associativity and commutativity justify these steps.
Collecting and deleting zero coefficients preserves the sum in R.
No ordering property, integer division, integral-domain assumption,
cancellation of nonunits, or assumption that arithmetic does not
overflow is required. Correlations among opaque atoms are immaterial:
formal polynomial equality implies equality under *any* valuation, hence
also under the valuations induced by the original model. In particular
the proof does not depend on an opaque atom being a new independent
circuit input.

For invariant 2, a failed or first-time normalization uses the existing
bit-blaster operating on the already correct prior values. A full key hit
selects the first previously observed position with that polynomial
(`scalar_polynomial.rs:220–253`). At the time of a hit that position is
strictly earlier and has a completed translated value; if construction
had failed at that earlier node there would be no later hit because
circuit construction would already have returned an error. The reused
value must be `Bits::Int` (`scalar_circuit.rs:148–189`). By invariant 1
the two residues agree, by earlier invariant 2 the referenced word
represents that residue, and the residue determines all 64 bits uniquely.
Therefore reusing the word proves the current value too. No cycle,
uninitialized reference, new constraint on inputs or test-based
substitution is introduced.

Bool nodes never acquire a polynomial. In particular, equality,
inequality and all four signed ordering operations continue through
`binary` and `different`/`lt` (`scalar_circuit.rs:330–387,458–474`).
Replacing a word by an equal bit pattern inside signed comparison is
valid substitution into the existing sign-bit-flipped comparison. It is
not a rewrite of an order relation in a ring. The existing comparison
tests involving multiplication by two and signed overflow are appropriate:
modular equality does not allow cancelling a nonunit, and addition can
reverse signed order.

Finally, disagreement compares the correct original output bit patterns;
backwards compaction retains every gate on which it depends and remaps
references in topological order. Thus a checked false disagreement still
means exactly equality of the original modeled outputs. A normalization
failure does not imply non-equivalence, and unequal polynomial keys do
not imply different word functions. For example
`MIN * (x*x - x)` is identically zero since x(x-1) is even, but has a
nonzero formal polynomial over R. Completeness over polynomial functions
of the finite ring is neither asserted nor needed.

## 3. Fallback and deterministic local ceilings

The relevant error distinction is `Stop::Limit` versus
`Stop::Allocation` (`scalar_polynomial.rs:59–78,223–253`):

- At most 64 nonzero monomials are permitted in each intermediate
  polynomial; attempting a new nonzero term at the cap fails before
  inserting it. Equal terms and zero contributions need not grow it.
  Degree is capped at eight before copying factors; an over-degree
  product can be declined even if its coefficient would wrap to zero.
  A temporary 65th term can be declined even if later terms would cancel.
- Each polynomial attempt charges Int-node work; each coefficient
  contribution charges current sparse length plus one, including zero
  contributions; each product pair adds a separate charge. Key processing
  charges length plus one before lookup/copy/insertion. The global
  per-build budget is 1,000,000 units and a failed subtraction sets it
  to zero. A fresh later Int attempt cannot succeed at zero work.
- A missing arithmetic operand key causes limit fallback. Any partially
  computed result belongs only to the discarded candidate, not to the
  persisted previous-key map. No insertion occurs until the complete
  key and final charge succeed. The node gains a `None` entry, preserving
  positional alignment with Bool nodes and the translated values. This
  is deliberately distinct from a present empty polynomial. A later
  independent literal/input/select may still acquire a key after a
  term/degree failure if work remains; a later opaque select may depend on
  earlier failed-key arithmetic nodes because its denotation is the
  select's exact bit-blasted value. Neither case requires trusting
  a partial key.
- Allocation failures in this normalizer are propagated as circuit
  errors, not silently treated as optimization misses (which could
  otherwise change gate positions depending on memory availability).

There are at most 60,000 positional entries and at most that many
distinct first representatives; no polynomial exceeds 64 terms of
bounded-size monomials. More strongly, the sum of lengths of all
successfully retained positional polynomials is at most 1,000,000,
since each retention charges at least its length. Unique representative
copies increase this occupied-term bound by at most a factor of two.
There are also bounded temporary vectors, spare vector/hash-table
capacity, positional storage and the existing circuit workspaces.
Product traversal is iterative; it visits at most 64 squared pairs per
attempt, sorts at most eight factors per pair, and inserts/removes in
bounded vectors. There is no recursive algebraic expansion.

For the same model and profile, successful normalization decisions,
chosen representatives and fallback positions depend on the ordered
node/term operations and logical charges, not random HashMap iteration
order. The same applies to gate interning and relative-order compaction.
The key-processing charge is a logical measure, not an exact upper
bound on machine instructions: map probes, equality comparisons within
a bucket, rehashing, allocation and destruction have additional actual
costs. Sparse insertion charges bound work up to fixed factors, not
literal aggregate comparison-plus-shift counts. Hash-map seeds can
affect runtime, not full-key equality. A wall-clock timeout or allocation
failure may change success versus unverified, not the meaning of a
successful result.

The ordinary input-bit, pre-compaction gate and construction-step
ceilings remain in force. Fallback is not a second unrestricted build
and does not undo earlier valid sharing. In particular only a prior
representative is reused, so the first form must be bit-blasted even
if a later cheaper expression would have had the same key. Eager
translation still processes unused and subsequently discarded nodes.
A more compact final circuit is no guarantee of fewer construction
steps in every case.

The prior S1 qualification still applies: fallible translator-owned
reservations do not make all shared validation/decoder memory failures
recoverable. The parent should measure peak memory and elapsed time for
the whole pipeline, including repeated reconstruction, not only BDD
limits. Normal native checking checks the shared deadline before/after
decision, secondary checking and artifact creation
(`verify_native.rs:75–107`); this does not preempt work inside a stage.
At the reviewed source snapshot, scalar artifact load, replay's optional
second check and project `check_project` have no equivalent scalar
deadline guard in `verify.rs:303–329,1438–1449`. Their local structural
and logical-work bounds still apply. Do not claim a hard aggregate
wall-clock ceiling for replay. Decide and test the replay time-budget
contract explicitly before qualification.

## 4. Certificate reconstruction and compatibility

There is no certificate-supplied polynomial key or circuit. The
producer (`scalar_decision.rs:321–365`), primary checker
(`scalar_certificate.rs:356–361`) and secondary checker
(`scalar_independent.rs:376–384`) all invoke the same public
`Circuit::build`, which always enables this rule; the plain builder is
private and used for differential testing. Both checkers retain
their prior literal and local relation checks, including the complete
gate-root count and false disagreement. A positive decision still
requires primary verification, and a requested second scalar verdict
must additionally check the same model and certificate. Negative
decisions retain independent concrete model evaluation of the witness.

The replay header in `replay.rs:26–34,263–297` correctly distinguishes
the unchanged artifact/model/semantics v1 from evidence/verifier v2.
A different circuit construction can change both gate positions and
counts without changing the modeled proposition or BDD record schema.
The version checks precede acceptance. The obligation digest correctly
does not include these evidence/verifier versions; the model and
requirement are unchanged and still compared structurally for
project-bound replay. Artifact bytes and their content-derived filenames
can change. Regenerate old preview evidence; do not migrate it merely
by changing header numbers. The low-level unversioned Certificate API
has no legacy-version discrimination; any supplied evidence there
must pass the current reconstructed circuit check. Version enforcement
belongs to the artifact boundary.

For CLI project replay, the secondary check currently happens on the
already primary-checked detached artifact before project matching.
Successful project replay subsequently checks exact model and requirement
equality, so successful secondary evidence is for the same obligation;
it cannot substitute for project matching. Do not present the earlier
detached check as project assurance before binding succeeds.

Both independent evidence algorithms share the new normalizer and
ordinary circuit translation. They cannot independently detect a
shared arithmetic translation error solely by agreeing about that
circuit. The abstract Lean `Circuit.word_equivalent` result still
requires the correspondence between disagreement and original word
semantics. The above paper induction supplies a review rationale for
the new rule, not a machine-checked implementation correspondence.
The prior review's model admission, complete binding and formal
correspondence limitations stay open.

## 5. Focused follow-up before opt-in qualification

The reviewed tests already assert modular coefficient wrapping and
zero removal, duplicate input identity, distinct opaque nodes, term and
degree ceilings, an exhausted work budget refusing reuse, signed-order
and nonunit-cancellation negative examples, reproducible circuits,
normalized/plain/concrete disagreement on generated numeric cases,
and successful exact identities with both checkers. Extend as follows:

1. At the normalizer level exercise exact success at term 64, degree 8
   and the final required work charge, and refusal immediately beyond
   each boundary. Include a failure after accumulating a nonempty partial
   candidate and a missing dependency followed by an independent key
   while budget remains. At the full-circuit level, add term and work
   exhaustion followed by arithmetic/selection using the failed nodes.
   Require agreement with plain translation and concrete evaluation
   wherever both builders complete; otherwise require the typed
   construction-limit outcome. Keep numeric workloads bounded.
2. Check observable reused Int values against an independent Int output
   parameter, both agreeing and differing, rather than comparing only
   two equal expressions whose common wrong value could be masked by
   disagreement. Include repeated-factor multiplicity, opaque/input
   namespace separation, negation at MIN, reuse under both a signed
   comparison and a Bool-controlled select, and boundary patterns.
   Include a positive, nonconstant symbolic gate-root certificate with
   actual normalization reuse in a subexpression and Boolean reasoning
   above it; require both evidence algorithms, not just the one-gate
   false certificate.
3. The fixed `scalar_reference` corpus now includes distributivity and a
   nonunit-cancellation example, but its `check_native` currently calls
   only the primary checker (lines 450–467). Require the secondary for
   every positive certificate; retain independently specified samples,
   independently evaluated negative witnesses and pinned Z3 comparisons.
   Add the mixed-context and fallback cases above where practical.
   A skipped reference run or a reference timeout is not evidence of
   parity.
4. The current replay golden header exercises version 2, unknown
   versions and the old evidence-version-1 case. Add explicit
   verifier-version-1 rejection with otherwise current headers, and
   use a distributive arithmetic obligation whose plain and normalized
   gate lists differ for current artifact creation, encode/decode,
   detached and project replay, including requested secondary checking.
   Assert unchanged obligation identity across a profile change when the
   model/requirement is fixed, and deterministic current bytes from
   separate processes. Keep exact model mismatch tests. No reliance on
   a legacy artifact being accidentally compatible.
5. Record fresh focused tests, combined-resource measurements and
   caller failure propagation, before the authoritative workspace and
   proof gates on the actual parent candidate. Report limits as
   unverified, not falsified or verified, and preserve the established
   reference assurances and per-obligation evidence coverage.

The source-level recommendation is to retain the exact bounded sharing
rule under the *native opt-in*, with both builders' numeric differential
coverage and explicit evidence v2 boundary. Keep the reference backend
and existing stronger reference contracts available. Neither this
normalizer nor two shared-reconstruction evidence algorithms justify
automatic M5 completion or a default-backend switch. Prior secondary
review prerequisites that are unrelated to this change remain in force.

Only this review document was created. No external files, installs,
worktrees, builds, commits or temporary assets were created.
