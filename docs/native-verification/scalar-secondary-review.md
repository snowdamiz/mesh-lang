# Secondary independent scalar certificate review (M5)

**Disposition: approve wiring this checker as an additional, opt-in positive
scalar evidence verdict, subject to fail-closed integration and fresh tests.
No confirmed logical acceptance defect identified in the reviewed source.
Do not qualify the default backend, complete M5, replace stronger reference
assurance, or claim a mechanically verified Rust implementation on this
basis.**

## Scope and provenance

Follow-up to [the M0/M4 independent core review](core-independent-review.md),
especially its C1–C5 trust, binding and resource findings. Reviewed the new
`scalar_independent.rs` and [its design note](scalar-independent-verdict.md)
against the current primary checker, producer, typed circuit semantics,
certificate judgments and the abstract Lean judgment. The relevant previous
review's scalar model, circuit, certificate and decision source digests are
unchanged. This is ordinary numerical/compiler correctness review, not a
new implementation or an end-to-end frontend/release review.

The checkout is dirty, based on HEAD
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. Reviewed snapshots:

| Path | SHA-256 |
| --- | --- |
| compiler/mesh-verify-core/src/scalar_independent.rs | 221ea17f735b17544f19b164dd9eb7ab063ff5c4fc2ee093aa3ff6cba13c5f80 |
| compiler/mesh-verify-core/src/scalar_certificate.rs | 97a9a263c16b0cbe3c7067e5a1dad09c81cdebec4c198becd7e71a353e5f3ba2 |
| compiler/mesh-verify-core/src/scalar_circuit.rs | ef6d1cc910dfcfc6d1a7182ce404522883190146c1695549cae94cd65104699a |
| compiler/mesh-verify-core/src/scalar.rs | 9aaa722c1819314e8859eb053bef3a8f98ea7d4976b7d347b172a09c8f864a06 |
| compiler/mesh-verify-core/src/scalar_decision.rs | ecc4bd66846df969adec7dc33a367a365aec3b46c947758dbdd8580e2b250098 |
| docs/native-verification/scalar-independent-verdict.md | 3658b5cc846b39263ca8712c1c09977a660092d1fa9a0e908efe59be08e37657 |
| docs/native-verification/scalar-certificate-judgments.md | becaf3cbf6aad0ca851223f226571e4b7a22ae5a4284b7d69c66d10cbb032ca5 |
| docs/native-verification/scalar-circuit-semantics.md | 891616bea10774155eaf6bb728b882f0182b102a36da2edaf7f9531b9f1359cf |
| proof/native-verification/ScalarEvidence.lean | b3b8fcf7d7688a058711303e5afc01255c1ceb96ce1ebf30d3cde1694e8153d6 |

No builds, test executions or proof checks were performed. Coverage below is
source inspection and recommendations, not a fresh execution receipt.

## Findings

| ID | Severity | Finding and disposition |
| --- | --- | --- |
| S1 | Medium (documentation/robustness; prior C4) | The design note says every allocation failure returns an error. This is too broad for the public entry point: shared `Model::validate` reserves its sort vector infallibly and constructs allocated diagnostic strings. Checker-owned table/worklist growth is fallible; the whole call is not guaranteed recoverable on OOM. Qualify the wording and require unsuccessful process/internal failure to remain unverified. |
| S2 | Medium (coverage; prior C3/C5) | No cross-implementation or nonconstant symbolic Int certificate test exercises the new public checker yet. Its exhaustive two-variable local test uses a table containing all 16 functions, so alone it does not establish lookup completeness on sparse real certificates. Add the existing numerical differential corpus to the integration lane and measure both checkers. |
| S3 | Low (coverage/documentation) | The redundancy test reduces an unused redundant node and tests duplicate nodes in a reachable root, but does not positively exercise a reachable redundant nonterminal operation root. The public model test described as ill-typed changes an output ID out of range; it does not actually exercise a sort mismatch. Add both cases. |
| S4 | Medium (integration gate; prior C1–C3) | Shared reconstruction and abstract proof scope are unchanged. The module is an independent implementation of BDD evidence checking relative to the primary, not independent scalar lowering, program identity, proof checking or a Lean-verified executable. Preserve the existing stronger proof/reference assurance contracts and require both scalar checks on the exact obligation before reporting this narrower assurance. |

S1 is a concrete specification/implementation mismatch; S2–S3 are
concrete test omissions, not demonstrated incorrect verdicts. S4 is an
unmet integration/qualification prerequisite. No implementation edits
were made.

## 1. Exact local acceptance relation

The [primary judgment](scalar-certificate-judgments.md) requires complete
structural validation, exact literal gate shapes, universal primitive
relations, and a literal false disagreement. Both public checkers rebuild
the circuit from the supplied model, not a certificate-declared circuit.

| Premise | Secondary implementation | Correspondence |
| --- | --- | --- |
| Transport size, valid model, circuit | lines 96–99, 296–305, 376–384 | Shared ceilings and reconstruction; also checks the input-bit ceiling at internal replay. |
| Entire ordered, positional BDD graph | lines 141–195 | Checks every raw variable and every raw edge before reducing that node. Earlier ID implies an existing child under the length bound; nonterminal variables increase strictly. Duplicate and redundant nodes are legal. |
| All gate roots exist; root count exact | lines 300–313 | Uses the supplied-ID table with entries for both terminals and every supplied record. Includes roots not used at disagreement. |
| Constant/input gates | lines 324–338 | Tests the original literal terminal or exact raw `(var,0,1)` input shape, not semantic equivalence to those shapes. |
| NOT, AND, XOR | lines 218–294, 314–359 | References only earlier gates. Independently computes the canonical function and requires equality to the canonical claimed result. NOT ignores its false dummy operand; XOR uses Boolean inequality. |
| Designated disagreement | lines 364–370 | Requires literal original ID 0 at the reconstructed disagreement gate, after every gate is checked. Does not confuse gate IDs with BDD terminals or assume the designated gate position from the certificate. |

These premises are equivalent to the primary's logical acceptance relation
on the same rebuilt circuit when resource exhaustion and allocation
failure are excluded. Neither implies identical operational acceptance
sets under finite budgets. In particular, a semantically false but
nonliteral final root is rejected by both, whereas a semantically equivalent
noncanonical operation root (not subject to the literal shape rules) is
permitted. Negative decisions are not a judgment of this module.

## 2. Canonicalization and independent operation computation

In `Functions::read` (lines 140–197), induct on raw positional IDs.
The terminal mapping is the identity. Each mapped child already denotes
its raw child function and, if nonterminal, tests a variable strictly
later than the raw parent's variable. A reduction to either child on
equal canonical children preserves denotation and can only skip
variables. Otherwise full-key interning on (variable, low, high) preserves
denotation and order and provides unique canonical nodes. Hash equality
alone is never treated as function equality. All canonical IDs therefore
exist and denote reduced ordered functions. The uniqueness argument in
the design note is valid: by induction on remaining variables, unequal
canonical children denote unequal cofactors, hence a nonterminal's root
is its least essential variable; equal functions have equal essential
roots and equal canonical cofactors. This also covers constant functions
and graphs with skipped variables.

In `Functions::apply` (lines 223–276), the invariant of the completed
pair map is stronger than “visited”: each stored ID denotes the exact
primitive operation for its two canonical operand IDs. A terminal pair is
computed by the truth table. Otherwise the split variable is the minimum
of the operand roots, and skipping a variable means retaining that operand
unchanged. A parent can finish only after both child pairs are complete.
Every nonterminal child pair strictly advances the minimum variable, so
an unfinished ancestor cannot recur in the active path. The two branches
partition all assignments; equal result IDs permit reduction and unequal
IDs require an exact existing canonical triple. No unknown cofactor is
assigned a provisional truth value. The claimed output does not influence
the pair decomposition. Thus every completed result has the asserted
denotation; the comparison at each gate establishes its universal local
relation.

Lookup-only evaluation is also logically complete for valid evidence,
independent of producer internals: each pair reached is a restriction of
the original operands under a prefix assignment (fill any skipped earlier
variables arbitrarily). Applying the operator commutes with restriction.
For a correct claimed gate, every such result is the corresponding
restriction of its canonicalized output. In a reduced ordered diagram a
prefix restriction is an existing descendant or terminal. Those canonical
nodes all exist after bottom-up reduction of the supplied graph: reduction
cannot create a node except by interning a raw node with its mapped
children. Consequently no new canonical triple is required for any true
gate relation. A missing lookup is a rejection, not a heuristic fallback.
This argument holds even if the producer's unused intermediate diagrams
have been omitted and even when the raw output is not reduced.

Induction on gates, followed by the literal false check, establishes that
the reconstructed disagreement is false for every assignment. The
[bit-blasting contract](scalar-circuit-semantics.md) then implies equality
of the typed modeled values, conditional on exact signed 64-bit/Bool
reconstruction. The secondary checker adds no new primitive semantics
and does not independently establish that reconstruction contract.

## 3. Independence and formal scope

The module imports only the model, certificate data/terminal constants
and ceilings, and the circuit types/builder. No call to primary
`scalar_certificate::check`, its triple traversal, `scalar_decision::decide`,
or search-produced caches occurs. Both primary and secondary implement
Shannon-based reasoning; the primary checks triples of raw roots
including the proposed result, whereas the secondary canonicalizes all
raw evidence and independently computes operand-pair results from a
read-only canonical table. Their state representation, memoization and
acceptance mechanisms differ. The secondary does use a related
mathematical operation to the producer's canonical BDD apply, but not its
code, table, simplifications, memoization or ability to construct new
functions during checking. This provides a meaningful separately
implemented evidence algorithm, not algorithmically or operationally
independent end-to-end verification.

The Lean file's `Gate.checked` uses literal tree shapes or a finite
three-tree `Shannon` derivation; `Circuit.certified` requires all roots
ordered and all gates checked. The secondary's paper invariant gives
the same semantic local relation. To connect it to that exact
inductive judgment, one additionally needs the converse of the existing
`Shannon.sound` theorem for ordered trees: universal equality implies
a Shannon derivation by induction on remaining variables, using the
minimum of all three roots and cofactor independence from removed
variables. Together with a justified raw DAG unfolding and executable
canonicalization/apply correspondence, this can connect secondary
success to `Circuit.certified`, and hence to `Circuit.false_root`.
This is a paper bridge, not an existing mechanized result. No theorem
here proves either Rust worklist, bounds, serialization, model extraction,
or the entire circuit translation. Use the word-disagreement theorem only
with its explicit denotation premise. Do not upgrade the prior abstract
formal assurance label.

## 4. Bounds, failure and completeness under limits

- Public size checks precede reconstruction; internal size and input-bit
  checks precede reading nodes. On supported 32/64-bit hosts the capped
  positional/canonical IDs fit in u32 and all mapped indices fit in usize.
  Raw child indexing is justified by the validated earlier-ID condition.
- At most 500,000 canonical nonterminals and unique keys, and at most
  500,002 supplied mappings; every new key comes from one raw record.
  Per-gate completed pair storage is capped at 500,000 entries, including
  terminal pairs. The worklist holds at most 4,097 active pairs (one per
  increasing variable plus a terminal pair). No recursive BDD traversal.
- One charge per raw node, root inspection, gate and loop iteration.
  With p distinct resolved pairs, each is completed once, and each pushed
  child produces one extra deferred-parent iteration; in a completed
  operation there are 2p−1 loop iterations. Low and high coinciding uses
  the completed result rather than pushing it twice. No unmetered
  combinatorial traversal is apparent. Initial map allocation/build,
  hashing, resizing and dropping are not separately charged per byte.
- The secondary hard-rejects when it needs a new completed pair beyond
  the cache cap; the primary stops inserting distinct triples at its
  cap and continues traversal. Primary traverses raw representations,
  secondary reduces them first and has different step costs. Therefore
  either may exhaust where the other succeeds; same numeric fuel does
  not guarantee parity. Rejection/exhaustion does not establish a
  counterexample. The integration must not downgrade the assurance.
- Checker-owned reserve calls are fallible before each growth. The
  shared validation allocation noted in S1, allocator/runtime costs,
  already allocated model/certificate data, aggregate memory, multiple
  reconstructions and end-to-end time are outside those local ceilings.
  The design note should explicitly scope its allocation-error statement
  to recoverable checker-owned allocation failures and retain C4.
  Verify deadline and failure propagation around the combined pipeline.

## 5. Tests and recommended regressions

The existing tests are well targeted: all primitive gates and forged
individual roots, exhaustive two-variable masks (NOT/AND/XOR and distinct
canonical IDs), duplicate and redundant evidence, raw shape rejections,
unused invalid nodes, invalid root counts/references, missing function,
invalid gate topology, model change, accurate nonfalse disagreement,
constant wrapping Int identity, maximum-depth iterative NOT and small
step/cache budgets. The exact step-budget boundary is checked by
repeating with the observed counted cost and one fewer step. The
maximum-depth test exercises the private pair evaluator, not a full
public reconstruction at the input-bit ceiling.

Recommended before treating opt-in integration as qualified:

1. Add a reachable redundant operation root in a valid circuit, with
   duplicate equivalent children on a skipped variable, and use it as
   an operand of a subsequent operation. Check both algorithms accept.
   Continue to check literal input/constant/final-root shape separately.
   Include a mixed three-variable case with skipped variables, a sparse
   certificate containing only the actual gate-root closures, and
   independently generated truth-table expectations.
2. Extend the existing `scalar_reference` fixed numeric suite to require the
   secondary check on every positive certificate, not on negative
   witnesses. Exercise nontrivial symbolic Int wrapping arithmetic,
   signed ordering, selection, and mixed Bool/Int input bit ordering.
   Retain the independent concrete evaluator and pinned Z3 comparison;
   they assess shared reconstruction in a way that same-circuit replay
   cannot. Add a true sort-mismatched model and distinguish it from an
   invalid output reference. Confirm symbolic cases do not all compact
   to a trivial constant circuit.
3. Exercise positive exact node/root ceilings where practical, limit
   rejection through the public path, exact pair-cache boundary
   (success at the required number, rejection one below), and the shared
   input-bit ceiling including unused inputs. Use bounded cases rather
   than forcing host OOM; record actual runtime, peak memory and
   combined check deadlines on the parent-managed qualification lane.
4. In integration, verify native checking and ordinary replay are not
   labeled independent, and that a stronger scalar request actually
   executes both checkers on the same model/certificate. Exercise typed
   independent-check error and exhaustion through the caller with no
   accepted status or positive assurance receipt. Include current-model
   identity mismatch, detached versus project-bound replay, and mixed
   scalar/proof or counterexample outcomes. No positive verdict for a
   partially covered project.

## 6. Wiring recommendation

For an explicitly opted-in native scalar **positive** verdict, it is
reasonable to call the new checker after successful primary verification,
before emitting any positive assurance result. Use the exact validated
model and exact certificate from that successful primary check; do not
regenerate different evidence or substitute an artifact-supplied model
for a current-project obligation. For replay, establish the requested
identity/binding and primary acceptance first. A detached result remains
detached regardless of algorithm count. Any secondary rejection, resource
error, deadline expiration or unavailable coverage leaves that requested
independent verdict unverified; do not silently fall back to ordinary
native acceptance or interpret failure as inequivalence.

Label the result specifically as independent **scalar certificate**
checking (two evidence algorithms, shared typed reconstruction), with
implementation/version, identity and explicit per-obligation coverage.
The current Z3 reference comparison is a different assurance measure;
retain its existing contract where required, and retain the explicit
proof reference-verdict contract. This checker cannot satisfy independent
proof obligations or negative-witness coverage, and must not justify a
project-wide stronger verdict where coverage is absent. Do not turn the
default backend or build/test behavior over to it based on this review.

The source-level approval is permission to integrate and test the narrow
opt-in feature, not evidence that the integration or release gates have
passed. Fresh parent-owned focused tests, corpus parity, identity and
failure mapping, combined-resource measurements, authoritative workspace
and proof gates remain necessary on the actual candidate. The prior
M0/M4 review's source/model fidelity, complete artifact/inventory binding,
proof replay coverage and formal correspondence prerequisites remain open.

Only this review document was created; no external files, worktrees,
installs, builds, commits or temporary assets were created.
