# Independent correctness review — experimental native verification core

**Disposition: conditional approval of the local calculus and scalar evidence
architecture for opt-in development only; hold the M2/M4/M5 acceptance gates
and the M6 default switch.** No confirmed false-positive acceptance rule was
identified by this source review of the current narrow core. This is not a
soundness theorem, test receipt, full compiler review, independent executable
verdict, or release approval.

## Scope and method

Reviewed the six core modules named below, their in-tree test cases, the
[plan](../native-verification-plan.md), repository
[agent rules](../../AGENTS.md), [baseline contract](baseline-contract.md),
[proof judgments](core-judgments.md),
[circuit semantics](scalar-circuit-semantics.md),
[certificate judgments](scalar-certificate-judgments.md), and relevant
[replay design](replay-release-design.md) contracts. This is a read-only
compiler correctness review, independent of implementation authorship.
Compiler admission, elaboration, MIR/native-code correspondence, CLI status
mapping, preservation, and build/test integration are dependencies of the
conclusions, not reviewed implementations in this assignment.

The shared checkout is dirty; HEAD alone does not identify the reviewed
implementation. The following SHA-256 values identify the inspected source
snapshot (HEAD `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`):

| File under `compiler/mesh-verify-core/src/` | SHA-256 |
| --- | --- |
| scalar.rs | 9aaa722c1819314e8859eb053bef3a8f98ea7d4976b7d347b172a09c8f864a06 |
| scalar_circuit.rs | ef6d1cc910dfcfc6d1a7182ce404522883190146c1695549cae94cd65104699a |
| scalar_certificate.rs | 97a9a263c16b0cbe3c7067e5a1dad09c81cdebec4c198becd7e71a353e5f3ba2 |
| scalar_decision.rs | ecc4bd66846df969adec7dc33a367a365aec3b46c947758dbdd8580e2b250098 |
| replay.rs | 756db7cbacc7fad558324dbd755ed8de15efe2c4a4ab180ab639d08777091303 |
| proof.rs | 6f4ac694f8de3c6539cdedd154d3944718b7b151b4619660214bf58dbc85185f |

The reviewed judgment documents were:

| File | SHA-256 |
| --- | --- |
| core-judgments.md | 6413879b8c3badf2e802ff75f06e6344a0209dabcd43d7e70f6893153f9e3d74 |
| scalar-certificate-judgments.md | becaf3cbf6aad0ca851223f226571e4b7a22ae5a4284b7d69c66d10cbb032ca5 |
| scalar-circuit-semantics.md | 891616bea10774155eaf6bb728b882f0182b102a36da2edaf7f9531b9f1359cf |

The proof implementation and its judgment document changed during review;
the updated proof source, new tests and revised judgments were inspected
before finalizing this report.

No builds or tests were launched by this reviewer, to avoid concurrent work
with the parent-managed pinned-tool/build verification. Tests mentioned below
are inspected source coverage or proposed regressions, not observed passing
runs. Re-review substantive changes to this snapshot; use fresh parent-owned
test/proof evidence on the actual candidate. No implementation edits made.

## Findings and gate impact

Severity here measures verification-contract impact, not a claim of a
demonstrated incorrect verdict. **High (gate)** means an unmet prerequisite
for a milestone or stronger claim. **Medium** means a concrete robustness,
specification, or coverage issue requiring resolution before production
qualification. **Low** means a documentation/quality improvement.

| ID | Severity | Finding | Required disposition |
| --- | --- | --- | --- |
| C1 | High (gate) | Positive certificate checks are conditional on trusted model extraction and circuit reconstruction. Neither a valid BDD nor equality of model digests establishes fidelity to checked Mesh. | Validate exact extraction and compiled behavior, including all dependencies and totality restrictions; prove/review reconstruction separately. |
| C2 | High (gate) | Replay v1 is a positive scalar artifact for a flattened model. It is not the entire planned checked-declaration/environment identity, explicit proof replay, or complete project receipt. | Define precise scalar freshness contract and implement/validate remaining project and proof binding before claiming M5. |
| C3 | High (gate) | Evidence checking independent of search is not an independent executable verdict or mechanically established Rust soundness. | Retain reference/independent path, honest status labels and explicit formal correspondence scope. |
| C4 | Medium | Input/work sizes are bounded, but some allocations are infallible, proof fuel is caller-controlled, and budgets are not aggregate memory or deadline guarantees. | Pin policy limits at callers, bound decoding/admission and establish consistent resource-failure behavior; benchmark end-to-end. |
| C5 | Medium | BDD production and checking are conservative and may exhaust before demonstrating existing Z3-supported laws; even dead computation is translated before compaction. | Measure complete required corpus with pinned oracle; report limits as unverified, no default switch. |
| C6 | Medium | Proof core admits only a small simply sorted first-order fragment; no induction, recursion, indexed or generic type formation, or Nat arithmetic. | Unsupported elaboration must remain explicit; do not infer compatibility with production Lean obligations. |
| C7 | Low | Replay module wording uses a descriptive signature without explicitly saying it is not cryptographic; raw transport types and canonical profile need precise consumer guidance. | Clarify the API documentation and make version-change policy explicit. |
| C8 | Resolved during review | The initial judgment text lagged the new scalar operators, BoolCases and serialization. The revised document now describes these changes and their bounds. | Retain synchronized judgments for subsequent rule changes; prove and test their implementation correspondence. |

No critical/high **confirmed implementation soundness defect** was found in
the six modules as reviewed. High gate issues above are nevertheless release
blockers, not optional hardening. The following sections distinguish local
arguments from outstanding obligations.

## 1. Scalar model and denotation (C1)

[`scalar.rs:251–339`](../../compiler/mesh-verify-core/src/scalar.rs#L251-L339)
matches the documented sort table: same-sort equality/inequality, Bool
conjunction/disjunction, Int arithmetic and signed relations, Bool-only
select condition with equal arm sorts, unary negation on Int and not on Bool.
The earlier-node lookup makes validity inductive over node position, so
self/forward references and cycles cannot enter a validated view. Every node
is checked, not only reachable nodes. Output IDs and their equal sorts are
checked independently. The borrowed `Validated` view has private fields and
cannot outlive a mutation of the model.

[`evaluate:344–393`](../../compiler/mesh-verify-core/src/scalar.rs#L344-L393)
validates again, checks witness arity and sort including unused arguments,
and evaluates in DAG order. Int add/sub/mul/neg use explicit wrapping
operations, not debug-overflow-dependent Rust arithmetic. Signed comparisons
use i64 ordering; no implicit Nat interpretation or mixed Bool/Int equality.
Eager evaluation of both arms and discarded nodes is denotationally safe
**because all admitted operations are total and pure**, not because every
Mesh expression is total/pure. Admission must independently establish this
premise for checked MIR and expected law expressions. In particular division,
remainder, effects, foreign/indirect calls, unsupported control flow and
unjustified recursion are not made admissible by flattening them to a DAG.

The structural encoding
[`canonical_bytes:395–459`](../../compiler/mesh-verify-core/src/scalar.rs#L395-L459)
validates before encoding, frames vector lengths, fixes explicit
node/operator/sort tags, and preserves signed 64-bit bit patterns. The ordered
representation is intentionally not a quotient by semantic equality. Hash
equality can identify bytes under the ordinary collision-resistance
assumption; it cannot establish source/model fidelity. Exact structural
comparison is available and preferred at the project boundary.

**Regressions:** Existing tests include the sort matrix, bad unreachable
references, output mismatches, extra/missing/mistyped witnesses, boundary
values and canonical tagged encodings. Add compiler-level differential tests
for admitted direct helper calls, guarded/first-match case semantics, unused
arguments and both branches, signed extrema and scope-resolved imports.
Compare the model evaluator with actually compiled Mesh results at complete
typed input tuples, plus pinned Z3 outcomes on the full input domain. Keep
tests asserting unsupported operations fail even if their results are
discarded; do not treat sampled agreement as proof of equivalence.

## 2. Circuit construction and simplifications (C1)

[`scalar_circuit.rs:104–178`](../../compiler/mesh-verify-core/src/scalar_circuit.rs#L104-L178)
validates first and allocates one position per input bit in bit-major order.
Each Bool contributes only bit zero, each Int contributes all 64 bits, and
unused inputs retain positions. This gives a bijection between typed inputs
and bit assignments, including zero arguments. Repeated model references
reuse the same translated bits, not fresh input variables.

Reviewed the rules in
[`Builder:231–449`](../../compiler/mesh-verify-core/src/scalar_circuit.rs#L231-L449)
against the circuit semantics:

- Internal constant IDs 0 and 1 are valid throughout the builder's lifetime;
  NOT/AND/XOR identity, complement, idempotence and commutativity rules
  preserve Boolean denotation. The hash table compares full gate keys, not
  hashes alone; insertion/order is driven by deterministic requests.
- Mux is the XOR of disjoint guarded arms. Integer disagreement is OR of
  all 64 pairwise bit XORs; the Bool case uses one XOR. Equality negates
  disagreement; inequality does not.
- Ripple carry obeys the full-adder digit relation. Generate and
  propagated-carry are disjoint, so XOR is valid in the carry expression.
  Dropping the final carry is modular arithmetic, not a signed-overflow
  restriction. Subtraction adds the complement and initial carry one, or
  the wrapping negation of a constant operand. Equal word IDs imply
  equal words, so the self-subtraction shortcut is justified.
- Multiplication is the modular sum of truncated shifted rows; a zero row
  can be omitted. Operand permutation uses commutativity, and the selected
  constant -1 case is modular negation, including at i64::MIN.
- Flipping the sign bit maps signed order to unsigned lexicographic order;
  the low-to-high less-than fold retains the previous result on equality
  and otherwise takes the right bit. The highest unequal bit wins.
  Swapped/negated strict comparisons correctly define gt/le/ge.
- The reverse live-mark pass in
  [`finish:453–493`](../../compiler/mesh-verify-core/src/scalar_circuit.rs#L453-L493)
  visits all dependencies of live gates. Forward compaction preserves
  relative topological order and remaps earlier IDs consistently; its
  write index never exceeds its source index. Public gate IDs no longer
  stand for constant values. The BDD checker appropriately inspects
  `Gate::Const`, not gate-number conventions.

These are local construction arguments: induction over valid scalar model
nodes gives the intended output word denotation if every primitive and
simplification implements the stated identity, and the final compaction
preserves that denotation. They support the written judgments. They are
not a machine-checked theorem about the Rust functions.

**Regressions:** The existing independent evaluator/disagreement comparisons
use both an agreeing and disagreeing expectation, including signed boundaries,
carry chains, every pair of four-bit signed values at full width, random
fixed-seed bit patterns and mixed select. Extend to all single-bit changes of
an expected word in a manageable boundary subset; independently exercise
constant-folding paths (subtraction by i64::MIN, multiply by -1, zero and
sparse/dense constants, mixed constant and variable arms). Compare translated
composed DAGs with the interpreter, including repeated references, dead
gates, all Boolean input assignments, and input positions after compaction.
Keep full-width pinned-oracle differential obligations in addition to the
small finite exhaustive tests. A check of the disagreement root alone against
another use of the same simplifier would be circular; use the independent
value evaluator or independently specified primitive semantics.

## 3. Positive certificate relation and search (C1, C3, C5)

The public [`scalar_certificate::check:353–361`](../../compiler/mesh-verify-core/src/scalar_certificate.rs#L353-L361)
reconstructs the circuit from the supplied model; it accepts no
producer-authored circuit or claimed solver status.

The structural checks in
[`validate_nodes:172–197`](../../compiler/mesh-verify-core/src/scalar_certificate.rs#L172-L197)
cover every record. Terminal IDs are exactly 0/1, every other ID is a
positional index plus two. Earlier-child IDs ensure finite denotation and,
given the vector bound, also imply in-range child references; strict
increasing variable edges imply ordered paths. All roots are checked before
relation checking, so the terminal truth-table branch cannot confuse an
invalid nonterminal ID with false. Duplicate/redundant valid nodes do not
invalidate the semantic argument.

For the local relation
[`check_relation:208–273`](../../compiler/mesh-verify-core/src/scalar_certificate.rs#L208-L273),
let B(r,a) be the denotation of a validated BDD root under bit assignment a.
At a terminal triple the actual truth-table row is checked. Otherwise, split
on the minimum top variable across the triple, taking the matching child
where present and retaining a root that skips it. Because the BDDs are
ordered, the latter cannot depend on that variable below its root. Both
cofactor relations are scheduled. Minimum variable strictly increases along
every nonterminal successor, so induction on the remaining variable order
proves that accepting all reachable terminal rows establishes
`B(result,a) = op(B(lhs,a), B(rhs,a))` for every a. The cache is local to
one fixed operator and keyed by the entire triple; revisits skip only
obligations whose children were scheduled already. Success requires draining
the worklist, not merely inserting a state. Cache saturation changes work,
not the acceptance judgment.

[`check_circuit:275–351`](../../compiler/mesh-verify-core/src/scalar_certificate.rs#L275-L351)
checks the exact gate count, literal constants, exact input root shape and
each operator with earlier validated operand roots. Induction over
topological gate order yields equality of each proposed BDD denotation to
that gate's circuit denotation. Requiring the final literal FALSE establishes
that disagreement is never true. A semantically false but nonterminal final
root can be conservatively rejected; this is not unsoundness.

[`scalar_decision.rs:176–267,321–374`](../../compiler/mesh-verify-core/src/scalar_decision.rs#L176-L267)
implements reduced ordered BDD construction using exact keys and explicit
postorder frames. Trivial AND/XOR cases are sound; NOT is XOR with TRUE.
Search canonicalization is not required for the checker's positive argument.
Even an erroneous search-produced equivalence candidate must pass the
reconstructed certificate relation. For disagreements,
[`witness:269–315`](../../compiler/mesh-verify-core/src/scalar_decision.rs#L269-L315)
sets skipped bits to zero, reconstructs signed bit patterns and checks the
typed input with the separate scalar interpreter. A failed reconstruction,
identical interpreted outputs or exhaustion is an error, not a
counterexample. The chosen witness need not be numerically minimal.

The check is complete only for the work and representation it admits.
Arbitrary arithmetic can generate enormous ordered BDDs. A fixed ordering,
mandatory intermediate gate relations, and construction of all scalar nodes
before slicing can impose substantial cost even for simple final
equivalence. This is a coverage/performance issue, not justification for
weakening certificate checks, narrowing the quantified Int domain, or
silently falling back.

**Regressions:** The inspected tests already include handwritten certificates,
invalid node/order/root cases, earlier gate relations, noncanonical BDD
relations against truth tables, deep iterative traversal, explicit fuel
limits, generated exhaustive Bool and Bool-selected Int obligations, and
signed witnesses. Add independent tiny-domain model/circuit/BDD relation
enumeration across composed DAGs and independent checker cross-validation of
the exact versioned circuit. Include budget-bound equivalent and different
cases, with all outcomes distinguished from successful decisions. The
generated integer obligations whose input domain consists of two Bools
exercise full-width intermediate values but do **not** enumerate 64-bit
integer input domains. Measure real Int-input obligations against pinned Z3,
record limit failures alongside timings, peak memory and artifact sizes; all
required legacy scalar positives must pass agreed M4 bounds.

## 4. Proof formation, conversion, substitution and rule review (C6, C8)

[`proof.rs:218–282`](../../compiler/mesh-verify-core/src/proof.rs#L218-L282)
makes the checked environment opaque. Only a successful earlier prefix is
visible while validating closed definitions and theorems, and both kinds
share unique structural IDs. Failed construction returns no usable partial
environment. Public check starts with no local assumptions or term
variables. The IDs distinguish module and ordinal but cannot themselves
authenticate the checked Mesh declaration or specialization.

Formation and normalization
([`term/proposition:418–531`](../../compiler/mesh-verify-core/src/proof.rs#L418-L531))
jointly enforce sort correctness. Both conditional arms are typed before
reduction, and earlier definitions unfold only to checked closed normal
forms. In the updated literal/conditional/scalar fragment a closed normal form
must be a literal. Int, Nat and Bool remain separate sorts; Bool terms are not
propositions. Nat quantification denotes mathematical naturals, not the
finite set of representable literals. No enumeration of that domain occurs.
Definitional conversion is conservative structural equality of sorted normal
forms; missing eta-like/Boolean or algebraic equalities may cause rejection,
not newly admitted equalities.

The absolute-level bookkeeping in
[`transform_term/transform_prop:339–406`](../../compiler/mesh-verify-core/src/proof.rs#L339-L406)
matches the written judgments:

- A proposition formed in a context of length k is weakened under m new
  outer-context binders by preserving levels below k and shifting internal
  binders at/above k by m. This applies recursively through nested binders.
- Substituting at d, the outer-context length, preserves levels below d,
  copies the checked witness at d, and decrements levels above d. Witness
  free levels are strictly below d, so substitution beneath nested binders
  requires no capture-avoiding lift of the inserted witness. Local binders
  still move down one level. Normalizing conditionals after replacement
  preserves type and denotation.
- A stored assumption remembers the formation context length; a theorem is
  closed and weakened from k=0. Context extension is stack-disciplined;
  push/pop wraps the recursive result before returning, including errors.
  No sibling proof inherits another sibling's branch-only assumption.

**New scalar reduction rules:** [`reduce_unary/reduce_binary:308–337`](../../compiler/mesh-verify-core/src/proof.rs#L308-L337)
and [`term:452–485`](../../compiler/mesh-verify-core/src/proof.rs#L452-L485)
extend the original term grammar to typed scalar unary/binary operations.
Literal reduction matches the separate scalar evaluator: exact wrapping Int
arithmetic, signed comparisons, Bool logic and same-sort Bool/Int equality.
Nat is excluded from these scalar operators (but retained in propositional
equality). Both operands must pass typing; open operands are not erased by
short-circuit or algebraic rewriting. Substitution now renormalizes those
operations as well as If. This preserves type/denotation given the same
totality premise as scalar evaluation. The separate proof reduction and
scalar evaluation tables should be cross-tested for agreement.

**New BoolCases rule:** [`bool_case:579–617`](../../compiler/mesh-verify-core/src/proof.rs#L579-L617)
and [`evidence:768–783`](../../compiler/mesh-verify-core/src/proof.rs#L768-L783)
check that the selected variable exists and has Bool sort. The rule
removes its level j from the context, substitutes each literal into the
goal and shifts later levels down. For an assumption formed at context
length k, specialize and decrement k only when k > j; otherwise keep that
assumption unchanged because its internal quantifiers may reuse the
numeric level j without referencing the selected binder. Each branch has a
fresh context and assumption vector, but shares the same fuel. Both
branches must succeed. For any satisfying valuation of the original
context, the removed variable is exactly false or true; the matching
specialized context retains true assumptions and the specialized goal
has the same denotation. This extends the paper argument, conditional on
the stronger substitution lemma for removing any active Bool binder, not
only the final binder. No confirmed rule defect found in this extension.

**Specification update (C8, resolved):** the initial judgment text lagged
the new source; the revised document at the recorded digest now specifies
the scalar grammar, typed literal reduction, arbitrary-level Bool
specialization, adjusted assumption lengths, both branch judgments, shared
fuel, and Serialize-only tree API. These additions match the inspected rules.
Serialize on public tree types does not mean the syntax was checked or
that a bounded proof replay decoder exists. Minor wording: the evidence
judgment introduction describes exceptions to unchanged contexts only as
extensions; BoolCases also specializes/removes a term binder. Its detailed
rule is clear and takes precedence over that introductory shorthand.

Rule audit, [`evidence:619–804`](../../compiler/mesh-verify-core/src/proof.rs#L619-L804):

| Rule(s) | Local justification and checked premises |
| --- | --- |
| Truth; Refl | Only matching true or same-sort equality goals; normalized term equality is reflexivity after sound conversion. |
| Assumption; Theorem | Lookup checked context/environment entry, weaken to current term context, compare exact normalized proposition; no annotation-as-axiom. |
| ForallIntro; ImpliesIntro | Introduce a fresh absolute term level or scoped normalized premise, respectively. Older assumptions cannot mention the new variable except through correctly shifted internal binders. |
| AndIntro; OrLeft; OrRight | All required immediate evidence checked; unused disjunct already formed in the requested proposition. |
| ExistsIntro | Check witness sort in current context before instantiating body; require proof of that instance. |
| Apply | Form supplied premise; check implication against premise and the requested conclusion; check argument against same premise. |
| Instantiate | Form body in extended context; check witness in original context; compare instance with requested goal; separately prove the annotated universal. |
| AndLeft; AndRight | Form annotated opposite conjunct and check whole conjunction, including exact requested conjunct. |
| OrElim | Form both disjuncts, prove their disjunction, prove unchanged goal in each separately scoped branch. |
| BoolCases | Requires existing Bool level; checks both literal-specialized goals in independently specialized contexts, with one shared budget. |
| FalseElim | Requires evidence for False; does not accept arbitrary well-formed goals by itself. |
| Transport | Form typed same-sort endpoints and predicate; compare target instance with requested goal; check endpoint equality and source instance. Equality substitution is only over the admitted term/proposition language, not dependent types. |

The invariant for a paper soundness argument is that the ordered environment
contains only closed typed definitions and true checked theorems, local
contexts are well formed, the normalized goal is formed under the current
term context, and every active assumption is true under a satisfying
valuation of that context. Given typing/normalization preservation and the
weakening/substitution lemmas, induction on accepted evidence establishes
truth of the requested proposition under every such valuation. A second
induction over the declarations discharges the environment invariant.
This explains why the separate term and assumption contexts, exact identity,
and checked annotations matter. It is a review argument for the stated
calculus, **not** a mechanized theorem for this Rust implementation.

**Regressions:** Existing tests inspect acceptance/rejection for each rule,
closed definitions, nested substitution, assumption/theorem weakening,
branch scope, wrong witnesses, cycles, invalid IDs and fuel/depth limits.
Add positive and mismatched-goal pairs combining all three transformations:
transport under multiple external binders with an internally quantified
predicate; witnesses that depend on older outer binders; references to a
closed theorem under multiple differently sorted outer binders; nested
quantifier levels moved in distinct branches; conversion when substitution
selects a previously open conditional or folds scalar operands. The new
BoolCases tests already cover both branches, middle-binder removal,
assumptions formed before and after the split binder, nested quantifiers,
branch isolation and shared fuel. Add a combined nested BoolCases plus
transport/theorem-instantiation test, compare against independently
specified judgments, and cross-check scalar reduction for every operator. Verify rejected rule annotations
independently of whether the requested proposition is itself provable.
For a future mechanized model, state and prove weakening, substitution
formation and denotational substitution over absolute levels, normalization
preservation, evidence soundness and ordered-environment extension, not only
closed reflexivity cases. Compare actual checked proof terms and referenced
identities with the pinned reference path.

**Unsupported:** This kernel has no arithmetic operations on proof-side
Nat terms, function/lambda terms, product/list or nominal constructor rules,
non-Bool constructor case/induction principles, existential elimination, universe/positivity
discipline, recursive definitions, dependent sort formation or generic
specialization. These extensions require new justified rules; do not
translate unsupported source constructs into unchecked primitives or silently
weaken the goal. The current core is a useful M2 foundation only, not M3
compatibility.

## 5. Replay identity and scope (C2, C3, C7)

[`replay.rs:25–70,130–191`](../../compiler/mesh-verify-core/src/replay.rs#L25-L70)
defines distinct format/model/semantics/evidence/verifier version fields and
a domain-separated obligation digest. Requirement fields are length-framed,
arity is bounded and encoded as u32, and validated canonical model bytes
are included. The inventory digest is an opaque frontend-provided identity;
it is not a validated proof of source origin. The signature string is
descriptive metadata, not a cryptographic signature or parsed typing
judgment. The format permits only scalar positive result laws.

[`Artifact::decode/check/check_project:193–259`](../../compiler/mesh-verify-core/src/replay.rs#L193-L259)
checks version headers, requirement constraints, structural model identity
and positive evidence. Decode enforces the byte limit, parses bounded
vectors with unknown-field rejection and requires byte-identical canonical
reserialization. Encode rechecks the current payload; mutation of an
`Artifact` or raw Serde deserialization does not confer validity.
`check_project` compares the exact supplied regenerated requirement and
model, not just matching digest strings. Evidence need not be unique for
an obligation; changing an evidence object to another valid certificate
is not a violation of semantic identity.

There is a real scope difference from the broader replay design: the v1
obligation is a flattened scalar DAG plus requirement fields. There is
no separate checked declaration dependency/owner/specialization identity,
compiler/target build provenance, current proof-script binding, proof term
artifact, artifact-set index, or enforced inventory completeness in these
types. A compiler change or helper refactor that regenerates *identical*
model bytes and requirement identity is indistinguishable here, regardless
of its source identity. This is sufficient for a claim about the same
admitted scalar denotation if extraction faithfully binds all relevant
semantics. It does not fulfill the stronger design's requirement to bind
the exact checked dependency closure, including changes to admitted
dependencies even when the law remains true. Resolve the precise freshness
contract (or add checked-environment identity) before freezing production
format compatibility. Record source/build provenance separately from
semantic identity. Do not interpret detached success as current-project
verification or a complete law-inventory receipt.

The trusted project-bound caller must independently discover current
requirements, resolve actual checked implementations and expected laws,
regenerate the model and compare exact identities; it must not use a
model or identity supplied by the artifact as the regenerated project
oracle. The core has neither filesystem nor compiler context to provide
this guarantee. Embedded build/test must still check current source
evidence. Full M5 requires project/index completeness checks, preserved
inventory mapping, explicit proof replay and the independent assurance
path in addition to this scalar API.

**Regressions:** Existing replay tests inspect golden JSON/digest, exact
signed literals, all requirement fields, changed-but-equivalent models,
nontrivial handwritten certificate roundtrip, canonicality and header
rejection. Add end-to-end tests with unchanged law text but changed
implementation/helper/import binding, including a change which remains
semantically equivalent and one which changes the extracted model. Check
that detached replay reports only stated-model success, while bound
replay enforces the selected identity/freshness contract. Exercise renamed
or relocated packages according to inventory rules, duplicate/missing
members and empty discovery, and current proof source changes.
Cross-platform golden vectors should cover Unicode/control-character
escaping, exact i64 min/max, and nontrivial gate IDs. Publish a version
change policy that includes circuit reconstruction changes affecting gate
order/identity as well as actual changes to semantics. A fixed
`VERIFIER_VERSION` is a rule version, not a shipping executable hash.

## 6. Limits and failure handling (C4, C5)

| Layer | Current source ceiling / accounting |
| --- | --- |
| Scalar model | 60,000 nodes, 20,000 inputs; iterative validation/evaluation; bounded vector deserialization. |
| Circuit | 4,096 input bits, 250,000 pre-compaction gates, 8,000,000 charged construction steps; includes primitive requests simplified away and multiplication rows. |
| Search | 500,000 BDD records, 2,000,000 steps including gate visits, frames and witness traversal; fallible container reservations. |
| Certificate | 500,000 records, 250,000 gate roots, 25,000,000 visits; relation cache 500,000 triples and explicit DFS stack at most v+1 triples. |
| Replay transport | 64 MiB incoming artifact bytes, 256 KiB per requirement string, bounded model/certificate vectors; canonical JSON rebuilt in memory. |
| Proof core | Default 100,000 steps and maximum traversal depth 128; caller supplies step budget, shared across one environment build or one check. |

The certificate DFS stack bound follows from strictly increasing minimum
variables along a path, with one deferred sibling at each level. Search
uses explicit frames/results and shared fuel, rather than recursion over
input-variable depth. The bounded positional indices (u32) and 64-bit word
indices have no truncation issue on supported 32/64-bit hosts under these
caps. Proof levels fit u32 because the number of nested active contexts
and local quantified binders is bounded by traversal/evidence depth.

Proof typing, transformation and comparison charge visits to checked normal
forms. Witness copying is charged at the actual insertion depth; both
conditional arms are checked before folding.
[`same_prop:554–564`](../../compiler/mesh-verify-core/src/proof.rs#L554-L564)
meters a copy of one compared form before structural equality. This bounds
comparison work by the traversed side and a constant per visited node, not
by a pairwise expansion of both arbitrary trees. Generated goals in
elimination rules either have their children checked/copied at depth one
or (for transport equality) are formed from already depth-one-checked
endpoints. Traversal depth is not the aggregate native Rust stack depth:
evidence recursion and subordinate annotation/normalization traversals can
nest. The documented distinction is appropriate; establish operational
stack headroom on release targets.

**Concrete robustness gap:** Several paths still allocate without returning
an allocation error: scalar model decode uses `Vec::with_capacity` and
`push` ([`scalar.rs:203–240`](../../compiler/mesh-verify-core/src/scalar.rs#L203-L240)),
validation/evaluation reserve ordinary vectors, canonical bytes and replay
JSON allocate ordinary buffers, and proof transformations allocate boxed
terms/propositions, contexts and BTreeMap entries using infallible APIs.
The circuit and certificate modules' own fallible reservation does not make
these upstream/downstream calls fallible. Allocator exhaustion may terminate
the process instead of returning a typed unverified error. This is not a
logical acceptance defect, but it means blanket statements that all resource
failures are recoverable error variants are premature. The current byte
cap bounds incoming replay data, and vector limits bound many allocations;
requirement string sizes are checked after string decode rather than before
that allocation. Canonical reserialization, multiple validation passes and
checker reconstruction also contribute to peak memory. Public proof
`Limits.steps` is an arbitrary u64, so its default is not a universal hard
work ceiling. The caller must set production budgets. The borrowed proof
AST's construction and destruction are explicitly outside core visit limits;
compiler admission and any future proof wire decoder need independent
bounds.

**Disposition:** Maintain fail-closed result mapping, including process or
internal failure where recoverable errors are unavailable. Prefer fallible
allocation for bounded buffers where practical and document remaining
allocator/runtime assumptions. Apply fixed production policy limits at the
frontend; do not let artifact data specify them. Check overall wall time,
peak memory, cumulative per-project work and recursion headroom separately
from deterministic visit fuel. There is no evidence here that the chosen
limits meet M0's measured latency/memory targets or the legacy deadline
behavior. If those contracts cannot be met, retain the reference default.
No partial check, timeout or sampled pass constitutes a positive result.

**Regressions:** Test at/over each ceiling, including unused model inputs
with bit counts exceeding circuit limits, pre-compaction work that is
ultimately irrelevant, exact zero/one step proof and search/check budgets,
and a deep but permitted proof annotation under nested evidence. Assert
that limits and invalid inputs return unverified outcomes at the caller.
Measure the combined decode/identity/reconstruction/checker pipeline, not
only search, on representative staged installations. Avoid treating a
process crash as an ordinary successful verification result. This review
does not recommend deliberately exhausting the shared machine.

## 7. Assurance claims and milestone recommendation (C1–C3)

These distinct implications must remain visible:

1. **Native acceptance:** the Rust core checked evidence against this
   precise typed model or proposition in its checked environment.
2. **Same-checker replay:** the exported scalar artifact is checked again
   by that same Rust scalar certificate checker and reconstruction code.
   Project-bound replay is a stronger *binding* claim only when the caller
   independently reconstructs the current obligation. A new process,
   binary, machine or absence of search does not turn it into an
   independent verdict.
3. **Independent verdict:** a separately implemented checker validates
   the same typed obligation/evidence (or a faithfully and independently
   specified translation with exact correspondence). Lean/ConLeche
   reference acceptance has its own trust boundary; pinned Z3 solving
   the same scalar model is independent semantic comparison, not a check
   of the BDD certificate. Both need evidence of correct identity mapping.
4. **Formal assurance:** a mechanically checked theorem for a specified
   calculus and/or certificate semantics, plus justified correspondence of
   the shipping Rust checker, circuit builder, model extraction and
   relevant runtime assumptions to those judgments. A theorem about an
   idealized BDD relation does not prove the circuit translation, and a
   proof of the ideal calculus does not establish that this Rust
   implementation or its compiler caller satisfies its premises.

The written core, circuit and BDD judgments appropriately acknowledge these
gaps. An independent paper review adds assurance about those rules, but does
not itself provide either item 3 or 4. The proposed mechanical work should
prove typed term evaluation, exact bit-blasting including each rewrite and
slice, structural BDD validity/Shannon relation, gate induction and
fail-closed acceptance, then explicitly connect those results to exported
models and executable Rust. For proof terms, prove the absolute-level
context lemmas including arbitrary-level Bool specialization, and the evidence/environment judgments, then demonstrate
correspondence of normalization, rule checking and admitted source
elaboration. If only an abstract calculus is formalized, state that scope
rather than calling the Rust core formally verified.

| Milestone | Recommendation from this review |
| --- | --- |
| M1 | Partial foundation: scalar typing and structural encoding reviewed; full reference parity and model binding/fidelity are not established here. |
| M2 | Local rule review supports opt-in development of the stated subset. Hold milestone completion pending fresh focused/reference checks and compiler elaboration correspondence; no broader proof support implied. |
| M3 | Not satisfied by this core. It lacks required inductive/recursive/generic/dependent rules and corresponding qualified evidence. |
| M4 | Local reconstruction and certificate relation are plausible and agree with the specified judgments. Hold positive parity/performance gate until pinned oracle, full required law corpus, native concrete witness checks and bounds are measured. |
| M5 | Scalar detached/local binding API is a useful partial deliverable. Hold complete replay/independent assurance gate for exact current-project obligation mapping, proof artifacts and inventory coverage, formal correspondence and independent checking. |
| M6–M7 | **No default switch and no release claim.** Keep the existing reference acceptance and independent verdict behavior authoritative; qualify opt-in native behavior without silent fallback. Require authoritative workspace/proof/release gates on exact shipping revision, as the plan requires. |

The reviewer produced only this document. There were no temporary tools,
worktrees, installs, generated artifacts or external files to clean up.
