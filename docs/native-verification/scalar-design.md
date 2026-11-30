# Native scalar result-law verification

**Status:** design proposal for M1/M4/M5 of the
[native verification plan](../native-verification-plan.md). Source audit at
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`; not an implementation, measured
baseline, formal soundness result or release qualification.

## Decision and scope

Use a typed finite-domain model, a small evidence checker, and an untrusted,
bounded search component. Start with workspace-owned Rust code: checked
word-level rewrites and Boolean tautology checking for common laws, then
deterministic bit-blasting and proof-producing propositional search. Use a
restricted, hinted reverse-unit-propagation (RUP) certificate, not an SMT
solver's success flag. A concrete evaluator separately validates every
reported counterexample. A third-party SAT search engine can replace the
initial search implementation if it meets the qualification criteria below;
it must not enlarge the trusted checker.

Keep the existing Z3 adapter as the reference and production path until
parity and performance are demonstrated. This component covers automatic
result laws **without** an authored proof. It neither implements the explicit
proof calculus nor grants axioms to it. Explicit proofs over scalar values
(including the sort theorems) remain in that separate workstream. No changes
to compiled program representations, runtime ABI, syntax or law preservation
rules are needed.

## 1. Existing contract: source audit

Primary sources:
[verify_solver.rs](../../compiler/meshc/src/verify_solver.rs) (`Query::encode`,
`Encoder`, `Solver::solve`, `parse_witness`),
[verify.rs](../../compiler/meshc/src/verify.rs) (`bind_law`, `prove`,
`digest`, reporting), [verify_process.rs](../../compiler/meshc/src/verify_process.rs),
[MIR definitions](../../compiler/mesh-codegen/src/mir/mod.rs),
and native [expression code generation](../../compiler/mesh-codegen/src/codegen/expr.rs)
and [type mapping](../../compiler/mesh-codegen/src/codegen/types.rs).

### 1.1 Exact encoding

For automatic laws, the compiler checks the target and law signature for
equality and concreteness, lowers checked project modules and the separately
type-checked expected expression, and selects the actual function in the
bound module. The encoder requires equal MIR parameter types in order and
equal result type. It introduces free SMT constants `input0`, `input1`, etc.,
using expected parameter names only for witness presentation; target parameter
names need not match. It emits QF_BV, defines actual and expected expressions
over the same inputs and asserts `(distinct actual expected)`. There are no
preconditions restricting inputs: unsatisfiability is universal result
equality, not validity on a sampled range.

| MIR sort / operation | Existing SMT encoding | Meaning |
| --- | --- | --- |
| Int literal | `#x` plus 16 hexadecimal digits | All 64 bits of an i64, interpreted as a u64 bit pattern |
| Bool literal | `true`, `false` | Two values |
| Int/Bool Eq, NotEq | `=`, `distinct` | Equality/disequality of same-sort values; Bool result |
| Int Add, Sub, Mul | `bvadd`, `bvsub`, `bvmul` | Low 64 bits, modulo 2^64 |
| Int unary Neg | `bvneg` | Modular additive inverse (MIN negates to MIN) |
| Int Lt, Gt, LtEq, GtEq | `bvslt`, `bvsgt`, `bvsle`, `bvsge` | Signed two's-complement order; Bool result |
| Bool And, Or, unary Not | `and`, `or`, `not` | Boolean truth functions |
| If / case | `ite` for scalar result | Bool condition; same-sort branch values |
| Unit | no SMT term | Internal singleton value only, not a law input/result |

All operations above are total for admitted values. Native codegen uses
LLVM i64 and i1, plain integer add/sub/mul/neg (no signed-no-overflow
assumption in these builders), signed integer comparison and short-circuit
Boolean control flow. Native Bool ordering exists but the scalar encoder
**does not admit it**. Division/remainder are explicitly rejected before
search, regardless of constant operands or reachability; their native lowering
has separate exceptional behavior. Do not infer verifier coverage from
codegen's larger operator set. No Nat, arbitrary-precision integer, floating
point, shift, bitwise integer operation, string, list, product, nominal data,
pointer/PID, higher-order or effect semantics are added here.

The modular ring is Z/(2^64); signed interpretation is
`s(u) = u` for `u < 2^63`, otherwise `u - 2^64` mathematically. For example
MAX + 1 = MIN, MIN - 1 = MAX, MIN * -1 = MIN. Addition cancellation is valid
for equality, but signed order is not translation-invariant. Arbitrary
cancellation of a common multiplication factor is invalid (nonunits can
have zero divisors). No reasoning over unbounded Int or Nat is substituted.

### 1.2 Exact admission and lowering

| Feature | Current behavior and migration requirement |
| --- | --- |
| Var / let | Reverse-scope local lookup, binding value type checked, body uses lexical scope, shadowing allowed. Nonlocals rejected. `MirExpr::ty()` on Let is the binding's type, not the continuation's type: infer the latter separately. |
| Block | Visit every expression; empty is Unit; otherwise last value. Unused pure expressions may disappear only **after** admission. |
| If | Visit condition and both branches; require Bool condition and equal scalar sorts or Unit/Unit. |
| Match | Scalar scrutinee; literal Int/Bool, typed variable binding or wildcard only. Optional Bool guards evaluated in each arm's binding scope; literal test AND guard. Visit every arm (even shadowed); final syntactically unguarded variable/wildcard required, including for Bool. Fold right-to-left to preserve first-match semantics; an earlier unguarded arm overrides later ones. No arbitrary pattern/destructuring or inferred exhaustiveness. |
| Function call | Direct `Call` whose callee is a Var not shadowed by a local; inspect uniquely resolved MIR function in project; exact argument count and types and return type; inline the body with a fresh parameter scope. Internal Unit parameters/return values are permitted by `Value::require`. |
| Identity | Index functions by lowered symbol across all modules; duplicates ambiguous; native declaration name OR symbol collision invalidates lookup. Reject `mesh_` / `__mesh_` prefixes (runtime/builtin precedence). Actual target must be the exact selected declaration, not merely another same-named function. |
| Expected side | Initially independently type-checked; clear the implementation function lookup before encoding expected. No calls to program bodies or other expected helpers; do not accidentally grant an imported definition to the law. |
| Rejection | Active function symbol on stack (direct or mutual recursion); all TailCall, closure functions/captures, indirect/closure calls, MakeClosure, Panic, explicit Return; all other unlisted MIR forms, runtime/native calls and mismatched types. |
| Resource bounds | 20,000 expression visits including repeated inline expansions on both sides; depth >= 96 rejected (each root starts at 0). This counts traversal, not emitted SMT terms. |

Admission is deliberately stricter than runtime evaluation: it inspects
short-circuit RHS, both branches, discarded bindings, call arguments and
shadowed arms before erasing or simplifying anything. Otherwise `false &&
effectful_call()` or an unused panic might be incorrectly accepted. Totality
follows by finite acyclic calls and composition of admitted total operations,
not from an optimizer discarding reachable effects. Require consistent types
for every node, binding, arm and call in the extracted model even though the
legacy encoder relies partly on the already-checked MIR for this invariant.
Audit malformed typed MIR separately; it is not a source-compatibility target.

Every expression currently attaches its MIR source span to errors if a more
specific nested span has not already been supplied. Preserve that innermost
span and call context. The expected expression has a distinct synthetic
source ID which `verify.rs` translates back into the law file's byte offsets;
do not lose helper-file provenance during inlining.

### 1.3 Existing result and tool behavior

- Z3 4.15.7 is required from `MESH_VERIFY_Z3` or PATH. Version check, decision
  and SAT witness rerun share a 5,000 ms default deadline (configured by
  unsigned `MESH_VERIFY_TIMEOUT_MS`, zero fails). Today the deadline starts
  after encoding; the separate traversal caps limit encoding. Output read
  cap is 64 KiB per stream for scalar checks; elapsed subprocesses are killed
  and reaped. No equivalent native resource limits have been measured yet.
- Unsat with empty `reason-unknown` directly gives Verified. Sat triggers
  another query with `get-value`; the response must again be sat. The parser
  requires exact input/result entries, no duplicates, full-width hex/binary
  Int or Bool text, and unequal reported results. **It does not actually
  evaluate the query**: a syntactically valid but false witness can pass this
  parser. Native acceptance must close that gap (for reference comparison,
  independently validate Z3 witnesses too).
- `Verdict` JSON is `verified`, `falsified` (law-name input map, expected,
  actual) or `unverified` (reason). Int JSON is signed i64, not unsigned
  bits, floating-point or a truncated JavaScript number. Preserve V0001
  falsified, V0002 unverified, V0003 unsupported, V0203 exhausted time;
  V0201 missing Z3 remains reference-backend-specific. Invalid timeout
  configuration retains invalid-arguments handling.
- `--list` does not invoke the solver. `--preserve` uses a requirement digest
  (`mesh-law-v1`, target/access + CST hash ignoring trivia); it is not a
  digest of the implementing function. Keep it unchanged; separate model
  identity below. Empty discovery must not count as successful verification.
  Ordinary build/test checks embedded proof evidence, not standalone scalar
  sidecars; do not accidentally impose scalar solver execution on every build.
- Today the scalar path ignores proof settings routed to the explicit proof
  branch of `prove`; it does not export independent scalar evidence for
  `--verdict` / `--emit-proof`. Native scalar replay must be stated explicitly
  and not conflate checking a certificate with a formally verified kernel.

## 2. Corpus and required coverage

This is a **source-derived expected-outcome matrix**, not executed results.
The tracked [laws fixture directory](../../compiler/meshc/tests/fixtures/laws)
contains one automatic law, its implementation and an ordinary finite sweep.
The other tracked .law files in
[proofs](../../compiler/meshc/tests/fixtures/proofs) are authored proofs or
named propositions, including the recursive flag result law. Numeric
equivalence through explicit proofs is not an automatic scalar test.
Many additional scalar cases are generated inline by tests.

| Evidence source | Expected outcome / invariant |
| --- | --- |
| `fixtures/laws/retry.law`, `policy.mpl` | Verified: case 429/503 -> left > 0 vs disjunction AND signed budget comparison; names differ. |
| `budget.test.mpl` | Native finite sweep passes baseline AND capped implementation; not a verification oracle. |
| `e2e_laws::proves_retry_and_replays_the_capped_counterexample_on_the_native_program` | Baseline verified, cap <= 8 falsified with status 429 or 503 and left > 8, expected true/actual false; compile and replay; restored baseline verifies. |
| `proves_an_integer_result_and_replays_its_signed_counterexample` | credit - 1 = credit + -1; mutation at credit = 10 gives expected 9, actual -11, native replay. |
| `authorized_429_requirement_change_fails_old_policy_then_verifies_the_update` | 503-only implementation/law verified; 429 addition to requirement falsifies old implementation with status 429; matching update verifies. |
| `library_laws_need_no_executable_entrypoint`, `private_laws_bind_the_checked_module_with_a_custom_entrypoint` | Verified without main; distinct zero-argument private definitions (true/false) selected correctly. |
| `dotted_imports_build_in_either_order_and_list_both_checked_targets` | Two constant Int targets 111/222 are listed with separate qualified identities (test exercises compiled native calls, not scalar verdicts); add positive replay cases. |
| `preserve_accepts_moves_and_detects_mutation_deletion_redirection_and_hidden_laws` | Retry + private constant true; moving unchanged law preserves digest; mutation, redirection, deletion and hiding requirements fail. |
| `list_binds_the_same_requirement_under_default_custom_and_overlapping_roots`, `rejects_invalid_inventory_and_signatures`, `rejects_malformed_roots_and_does_not_follow_symlinks`, `rejects_ambiguous_module_names` | Discovery-only and invalid binding outcomes stay unchanged; never infer verification from a listing. |
| `a_lowering_failure_is_reported_once_as_itself`, `unverified_cases_report_unsupported_operations_and_solver_failures`, `unverified_ranges_use_the_helper_and_law_source_files` | Failed lowering, discarded clock effect, recursion, division/remainder, expected self-call, missing reference tool, zero budget; source ranges incl. UTF-8 byte offsets. Native mode must not depend on a Z3 path. |
| `verify_solver::tests::pinned_z3_verifies_and_finds_a_witness_beyond_the_finite_sweep` | Helper + if/case identity, cap mutation, forced Z3 resource unknown -> unverified. |
| `pinned_z3_uses_wrapping_int_and_boolean_semantics` | `enabled && x + 1 < x` iff `enabled && x == MAX`; mixed sorts and overflow. |
| `pinned_z3_checks_the_typed_imported_helper_body` | Imported positive helper checked from its admitted body, not assumed. |
| `rejects_discarded_effect_on_a_short_circuited_path`, `rejects_recursion_and_division_before_starting_z3`, `expected_expression_cannot_use_an_implementation_body` | Reject dead-path effect, recursion, div/mod even unused, isolated law call. |
| `decodes_full_signed_witness_and_checks_all_values` | MIN and -1 bit pattern decoding; malformed, duplicate, short, missing, extra or equal result entries rejected. For native tests additionally re-evaluate inputs; the parser's illustrative valid-shaped witness need not be semantically valid. |
| `missing_solver_and_exhausted_budget_prove_nothing`, `kills_and_reaps_a_solver_that_exceeds_its_deadline` | Reference process failures never establish equivalence; native analogues check fuel and bounded cancellation. |

The [e2e suite](../../compiler/meshc/tests/e2e_laws.rs) currently skips some
positive/falsification tests if pinned Z3 is absent; the three pinned scalar
unit tests are explicitly ignored by default. Do not inherit those skips in
native coverage. The current corpus is small and has little direct coverage
of multiplication, general guards, deep calls, Bool equality and modular
arithmetic; broaden it before claiming fragment parity.

## 3. Typed model and API

Suggested ownership: compiler-dependent admission/extraction remains in
meshc (shared by the reference and native adapters); a standalone
`mesh-verify-scalar-core` or scalar module of the proposed `mesh-verify-core`
owns the validated model, concrete evaluator and certificate checker;
`mesh-verify-scalar-search` depends on core, never the reverse. Core has no
LLVM, SMT string parser, runtime, solver dependency, network or project I/O.
The replay entry point imports core without search. Target naming follows
the shared verification model work rather than creating competing identity
systems. Coordinate the scalar payload with the common declaration,
obligation and evidence envelope in the
[replay design](replay-release-design.md). The schema below is semantic,
not a requirement to rename the emerging scalar model's Rust types: signed
`i64` storage with explicit wrapping operations and the same canonical 64
bit representation is equivalent to unsigned bit-pattern storage.

A small immutable, topologically ordered DAG suffices after admission and
inlining. A possible schema (schematic, not Rust API already implemented):

```text
Sort     = Bool | I64
Value    = Bool(bool) | I64(u64)
Input    = { slot: u32, sort: Sort }
Node     = Input(slot) | BoolConst(bool) | IntConst(u64)
         | Not(node) | Neg(node)
         | Eq(node,node) | Ne(node,node)
         | And(node,node) | Or(node,node)
         | Add(node,node) | Sub(node,node) | Mul(node,node)
         | SLt(node,node) | SLe(node,node) | SGt(node,node) | SGe(node,node)
         | Ite(condition,yes,no)
Model    = { semantics_version, inputs, typed_nodes, actual, expected }
Identity = { package, module, declaration_id, specialization,
             arity, checked_signature, access, requirement_digest,
             admitted_definition_identities, model_digest }
```

Every checked node has its sort validated from op and operand sorts. Child
IDs strictly precede their parent; slots are dense, unique and in signature
order. Root sorts match. Int payload is a fixed-width little-endian u64 in
canonical bytes, not a parsed signed decimal in the kernel. Unit is an
extractor-only value, not a DAG node. Add deterministic sharing by full
structural keys (hash collisions resolved by equality), not hashes as
authority. No uncertified semantic rewrites during extraction; sharing
identical terms is safe. Preserve ordered input names for reports and a
side table mapping nodes/call paths to source spans. Validate both sides
fully before exposing an admitted model, even when a subterm is folded out
(e.g. Unit or dead local). Reachable definition identities include every
visited call, including discarded branches; use compiler-owned checked
identities after resolving symbols, not spelling alone.

Only canonical validated models should be supplied to either backend.
Re-render the existing reference query from this model with the same SMT
operator table and use an M1 side-by-side test against the pre-extraction
adapter. Model validation is mandatory on replay too; do not trust the
serialized node types, root IDs or metadata. Keep traversal deterministic
(left-to-right visitation, parameter order, no randomized map iteration in
emitted bytes).

Proposed APIs:

```text
admit(checked_project, bound_law, limits) -> ModelAndIdentity | AdmissionError
propose(validated_model, meter) -> Candidate
Candidate = EqualityEvidence | UnsatEvidence | Inputs | Inconclusive(reason)
evaluate(validated_model, inputs, meter) -> (actual, expected) | EvalError
check(validated_model, evidence, meter) -> AcceptedEquality | Reject(reason)
```

The orchestrator may return Verified only from AcceptedEquality for the
exact obligation; return Falsified only after evaluate yields distinct
values. The search API cannot construct a success token. An inconsistent,
malformed or unsupported candidate is a failure, not an invitation to
trust a different result from the same solver. An explicit reference
backend invocation is a different labeled decision, not silent fallback.

### Concrete evaluator

Interpret the original admitted DAG iteratively in topological order with
a typed value array. Use Rust u64 `wrapping_add/sub/mul/neg` and `as i64` for
signed comparisons, Bool truth functions, equality of same-sort values,
and select the correct Ite child. Evaluating both children is equivalent
for admitted pure total terms. Require exactly one typed value per slot
and reject malformed inputs, including partial assignments; if SAT leaves
a variable free, search may choose a deterministic value but evaluation
must confirm the complete vector. Never read solver-supplied actual/expected
values for diagnostics. In tests compare against a second evaluator of
the original restricted MIR (with lexical environments/first-match semantics)
and compiled Mesh executions; the DAG evaluator alone cannot demonstrate
admission/translation correctness. Normal verification does not run a
compiled function or any effectful user code.

## 4. Checked common-law path

Avoid a 64-bit circuit for simple identities and predicate logic when
small evidence suffices. Search proposes bounded typed equality derivations
in a shared expression arena that extends, but never modifies, the original
model. Every added node is validated just like an original node; equality
steps refer only to previous steps, no cycles or assumptions. Judgments are
unconditional `a = b : S` for all input assignments.

| Evidence rule | Checker condition |
| --- | --- |
| Reflexivity, symmetry, transitivity | Same node; reverse a previous equality; exact same typed middle term in two prior equalities. |
| Congruence | Same operator/arity/sorts, child equalities for every differing operand; input slots and literal payloads cannot be changed by congruence. |
| Closed folding | Literal operands only; recompute using concrete operation semantics. Ite with literal condition may select the relevant child. |
| Boolean algebra | Enumerated exact rules: double Not, identity/annihilator, idempotence, complement, commutativity, associativity, De Morgan; Eq/Ne dual; Bool Ite expansion `(c && a) || (!c && b)`; same-branch Ite at either sort. |
| Modular identities | Sub(a,b) = Add(a,Neg(b)); double neg; additive/multiplicative identity and zero; additive inverse; add/mul commutativity and associativity; distributivity at Int sort only; equality cancellation for identical additive summands. |
| Comparisons | SGt(a,b) = SLt(b,a), SGe(a,b) = SLe(b,a), SLe(a,b) = Not(SLt(b,a)); self Eq true, self SLt false. Eq symmetry at same sort. |
| Boundary increment | Optional early reviewed rule: SLt(Add(x,1),x) = Eq(x,MAX). If x != MAX, signed x+1 is strictly greater; otherwise it wraps to MIN. Exact constant 1 and MAX only, not a general monotonicity rule. |

Rule application must match full typed constructor shape, including all
repeated variables, constants and operand positions; no user-supplied
rewrite table. A rule producing an equality returns precisely those two
endpoints, not an arbitrary claimed conclusion. Can orient rules during
search for canonical constant folding, associative/commutative sorting
and small factorizations, but checking validates local schemas plus
explicit congruence/transitivity. Limit term expansion; decline expensive
distributivity rather than eagerly expand large polynomials. Explicit
reversal is fine. No side-condition proving by heuristic ranges; no
integer order cancellation across addition or multiplication. Initial
rules may be introduced incrementally with soundness reviews.

For Boolean results, treat the same normalized scalar comparisons (and
Bool input nodes) as independent propositional atoms. After the above
equalities, collect distinct atoms by full node identity, sorted by node
ID, and check the two Boolean expressions agree for **every** assignment
of those atoms (proposed max 10 atoms and separate work fuel). Checker
reconstructs atom enumeration and the expressions from validated roots;
the certificate identifies the normalized roots and equality chain
from the original roots. It does not trust a table of precomputed results.
Any dependence between atoms only restricts attainable assignments, so
validity over the larger Boolean cube is sound. Failure in this abstraction
is *not* a concrete witness; move on to concrete evaluation or bit-blasting.
Bool Eq/Ne and Ite are truth functions at this layer; Int Eq/Ne and signed
comparisons are atoms unless constant/word rules simplified them. No
partitioning the full 64-bit input by unproved interval assumptions.

Expected routes (design examples, not benchmarks):

- Policy: let A = status==429, B = status==503, C = 0<left. Actual
  `(A || B) && C`; expected `ite(A,C,ite(B,C,false))`. Eight atom
  assignments suffice, without asserting A and B mutually exclusive.
  The helper inlining fixture adds `ite(A || B,C,false)`, also a tautology.
- credit - 1 vs credit + -1: Sub expansion and negation of constant;
  root equality without SAT. Constant/private laws and identical imported
  calls likewise share equal roots.
- Mixed Bool/Int overflow test: boundary-increment equality then two
  Boolean atoms. If that specialized rule is omitted, exact bit-blasting
  must establish the result in the measured budget.
- Addition reassociation, multiplication commutativity, zero/one
  identities, and small distribution are checked modular identities.
  Harder arithmetic and mutually dependent comparisons go to the Boolean
  engine. No blanket promise of fast arbitrary 64-bit multiplication.
- Cap mutation or 429 requirement change: search may first try small
  deterministic concrete probes (MIN/MAX, -1/0/1, literal constants and
  modular neighbors, Bool values). The candidate is accepted only by full
  concrete evaluation; exhaustion of probes never proves equality.

## 5. General decision component and evidence

### 5.1 Trusted circuit construction

Regenerate a deterministic Boolean circuit from the **original** model, or
from normalized roots with checked equality certificates connecting both
to the original. Gate simplifications restricted initially to Boolean
constant folding, identical operands, complementary literals and exact
structural sharing. All gate identities include operator and operand
literals; no unconstrained substitution. Input slots map to one bit or
64 bits in little-endian bit order; distinct input slots never alias.
Allocate gate variables monotonically, with explicit constant semantics
(e.g. a single true variable fixed by a unit clause, false its negation).
Use a tiny gate set (AND, OR, XOR, ITE; Not is a complemented literal).

For each Int operator use exact width-64 circuits:

- Addition: ripple carry, initial carry 0, sum bit XOR of a, b, carry;
  next carry is majority of those three. Drop carry out of bit 63.
- Negation and subtraction: complement plus carry-in 1 for subtraction
  a + ~b + 1, negation 0 + ~b + 1.
- Multiplication: sum truncated shifted partial product rows. For bit i
  of multiplier, row bit j is a[j-i] AND b[i] when j >= i, otherwise 0.
  Sum rows modulo 2^64; ignore terms with index >= 64. Cost O(width^2).
  Share syntactically equal circuits and fold constant factors. Any more
  efficient circuit needs its own reviewed equivalence argument.
- Equality: conjunction of bit equalities; Ne is its complement.
- Signed comparison: flip the high sign bit in both words and compare
  unsigned lexicographically, most significant bit first. For unsigned
  less-than, track prefix equality and OR of first-difference conditions
  (!a[i] AND b[i] AND all higher bits equal). SLe adds equality or uses
  negated reverse SLt; SGt/SGe reverse operands or negate as specified.
- Ite: bitwise mux with the same Bool selector at every bit. Bool
  operations are one-bit truth functions. Final disagreement is XOR for
  Bool roots or OR of 64 per-bit XORs for Int roots.

Translate gates to canonical CNF with **full equivalences**, e.g. z = a AND b
gives (-z,a), (-z,b), (z,-a,-b). For each other primitive gate a fixed
truth-table template excludes precisely the false rows of its defining
relation (at most 4 inputs including output). Canonicalize duplicate
literals/tautologies deterministically; a false constant clause is empty,
not dropped. Include unit clause asserting disagreement. Assign base clause
IDs deterministically. The checker regenerates this formula, including
input layout, roots and disagreement assertion; no CNF supplied by search
is trusted as an axiom. The SAT solver receives the same base CNF.

Proof obligation for bit-blast: every assignment of model inputs extends
by unique gate-value assignment to the gate definitions; every satisfying
assignment of those definitions restricts to inputs and yields exactly
their modeled root values. This follows by induction over the gate order
once each operator circuit has been justified (for add by carry induction,
multiply by partial-sum induction, comparison by signed order isomorphism).
Thus base CNF satisfiable iff a disagreement exists. Include a separately
reviewable circuit/CNF encoder in core, not arbitrary preprocessing
performed by the solver. Validate constants, width, carry truncation and
all index arithmetic as part of that specification.

### 5.2 Proof format: hinted RUP subset, version 1

Let F be exactly the regenerated disagreement CNF. Store a sequence of
monotonically numbered clauses and ordered references to earlier active
clauses (a restricted LRAT-style format, not unrestricted DRAT or LRAT).
Initial IDs are assigned by the deterministic encoder, not proof records.
The only inference is:

```text
Add(id, C, hints):
    temporarily assume every literal of C false
    for each active prior clause in hints:
        if all literals false, conflict (must be final hint)
        else if exactly one literal unassigned and all others false:
            set that literal true
        else reject hint
    require final conflict
    clear temporary assignment
    insert C under fresh id
Drop(ids): remove listed active derived clauses (optional for v1)
End: final live empty clause was derived, or base CNF contains empty clause
```

To keep the rule small, clauses have unique variables, no tautologies,
canonical ordering, valid nonzero literals and bounded variable IDs
(within regenerated CNF, no extension variables). Reject non-unit hints,
stale/deleted/forward/repeated IDs, an already assigned or contradictory
non-unit step, no conflict, trailing bytes, unknown tags and inconsistent
sizes. Do not accept pure-literal elimination, RAT pivots, arbitrary
strengthening, unlogged preprocessing or solver-specific proof hashes as
proof rules. A unit hint must actually force its one remaining literal;
a fully false clause including an empty clause is a conflict. Deletion is
optional for the producer; limit it to active derived IDs, never reuse IDs;
the base formula remains immutable. Require a final empty clause and
successful end-of-input, not merely an early success flag. Empty input
and zero proof records prove nothing unless the base is already
contradictory by the explicit empty-clause condition.

Soundness argument: assume an assignment satisfies F. By induction it
satisfies all active derived clauses, because if it falsified C, the
temporary assumptions hold and every hinted unit propagation must hold
under it; the final conflict contradicts satisfaction. Dropping entailed
clauses cannot invalidate this invariant. Deriving the empty clause
contradicts the existence of that assignment. Together with the checked
root equalities and circuit correspondence, this proves actual = expected
for all inputs. This argument specifies what must be mechanized; it is
not itself a mechanically checked Rust implementation.

Checker is a separate module/library, with bounded vector-backed clause
store, literal/value arrays and explicit work accounting. It uses only
syntactic unit-clause scans of hints and no watched-literal search,
variable selection, conflict analysis or solver state. It is independent
of the engine but not automatically independent of the shared model
translation or Rust implementation. A later M5 stronger verdict needs
the independently implemented or mechanically justified replay mechanism
specified by the parent plan.

### 5.3 Search engine and deterministic bounded operation

Start with a small nonincremental CNF search engine, no new trusted rules:
unit propagation, deterministic branching, conflict learning and bounded
backtracking. For the first implementation ordinary DPLL suffices to
exercise proof production: a conflicting branch yields a RUP clause
negating its decision trail (propagation reasons are hints). Two proved
child clauses under opposite next decisions imply the parent clause by
RUP using those child IDs; propagate upwards to an empty clause.
This is complete without limits for finite CNF, but may be exponential.
For performance, use watched literals and first-UIP CDCL learning when
needed: record a learned clause only with an actual ordered RUP hint
chain (can reconstruct via bounded unit propagation on current clauses).
At root conflict emit the empty clause. A learned clause with no valid
RUP derivation cannot be silently used. Restarts, tie-breaking, clause
deletion and branch polarity are search heuristics, not proof rules.
Stable numeric ordering, deterministic tied scores and a single search
thread for initial release. Do not require implementing industrial SMT
preprocessing, quantifiers or theories.

A satisfiable branch returns input bits only; the concrete evaluator must
confirm disagreement. An unsatisfiable branch returns proof records;
the independent checker must accept. Any internal error, out-of-budget
search, failed conversion or rejected evidence is unverified. Do not
report verified simply because all probes passed or the solver returned
unsat without the required certificate.

## 6. Solver selection and licensing (desk evaluation)

No SAT/Z3 crate appears in the current Cargo workspace or lockfile. Mesh
is MIT-licensed. Sources consulted for this comparison are upstream
repository manifests, license files, API docs and author documentation;
no dependency installed, benchmarked or vendored in this design task.

| Candidate | Evidence and licensing | Decision |
| --- | --- | --- |
| Workspace-owned limited RUP-producing search | Pure Rust, no third-party solver license; core rules and search independent. DPLL is straightforward but expensive on some CNFs; CDCL and memory management are nontrivial. | Initial implementation choice. Qualify on measured corpus; not an assumption of performance parity. |
| Varisat | Pure Rust CDCL with proof generation; [upstream dual MIT/Apache-2.0 license](https://github.com/jix/varisat#license), [proof format documentation](https://jix.github.io/varisat/manual/0.2.1/print.html), [library API](https://jix.github.io/varisat/dev/varisat/solver/struct.Solver.html). Supports DRAT and author-described LRAT conversion, custom proof format unstable. | First external search candidate. Must demonstrate an in-process bounded path, complete RUP-only proof or bounded translation into accepted hints. API documentation consulted does not establish a usable hard allocation/work limit or RUP-only output; LRAT including RAT is not automatically our format. |
| BatSat | [Upstream MiniSat-style Rust implementation, MIT license and DRAT feature goal](https://github.com/c-cube/batsat). | Alternate candidate: confirm actual proof callbacks, interruption/budget controls and RUP-only output at a pinned revision, not from topic tags or goals. |
| Splr | [Upstream CDCL solver and proof-validation reports](https://github.com/shnarazk/splr); [manifest](https://github.com/shnarazk/splr/blob/main/Cargo.toml) declares MPL-2.0, Rust 1.98 at consulted main, optional no-I/O and default unsafe access/preprocessing. | Lower priority: DRAT conversion, embedded budget support, safe configurations, MSRV and file-level copyleft obligations require review. MPL is not a blanket prohibition on combining with MIT; distribution of covered modifications has obligations. |
| Existing Z3 4.15.7 | [Pinned upstream MIT license](https://github.com/Z3Prover/z3/blob/z3-4.15.7/LICENSE.txt); repo invokes executable and trusts SMT verdict. | Retain as optional differential oracle/current production reference until gate. Not a self-contained pure-Rust result-law component; a full SMT engine or system FFI/build stack is outside the design objective. |
| Reduced ordered BDD / exhaustive finite enumeration | Workspace-owned exact Boolean representation, potentially small for some formulas, exponential in general and especially problematic for some arithmetic and bad variable orders. | Propositional atom-table fast path only initially; full BDD certificate checker is an additional trusted calculus, unnecessary before measured need. |

If selecting an external library, pin exact release and source revision,
audit direct/transitive licenses, unsafe code, build scripts, toolchain
requirements and supported targets, use Cargo.lock and source provenance
(see [existing vendor provenance pattern](../../third_party/UREQ_PROVENANCE.md)).
Retain applicable notices/license obligations. If vendoring or patching,
record upstream checksum, modifications and release audit identities.
Public documentation is not a completed license or supply-chain audit.
Prefer the permissive candidates, but compatibility includes actually
packaging the precise selected version. A solver usable only by detached
worker threads with unbounded execution/memory is not qualified. Do not use
an external installed DRAT/LRAT converter in normal verification. A proof
converter, if needed, is an untrusted bounded Rust component; its output
still passes the independent checker. If RUP restriction blocks performance,
evaluate a separately specified/justified RAT checker as a later change,
not a silent expansion of this format.

M4 comparison experiment: use identical generated CNF and canonical
inputs; compare baseline workspace search against a pinned candidate
with preprocessing disabled or accounted for by accepted proof steps.
Record coverage, limit reason, time (including check), proof bytes,
peak live allocations, determinism and platform builds. Verify SAT results
by evaluator and UNSAT results by this checker. Choose only based on those
measurements; no library is pre-approved or required to implement M1.

## 7. Budgets and failure behavior

These numerical defaults are **provisional implementation ceilings**, not
measured performance targets. Preserve current encoding visits/depth and
timeout configuration; revise numerical ceilings from M0/M4 measured
baseline and workloads before switching defaults. All counters use checked
arithmetic and reserve before allocation/expansion; a zero allowed budget
must never produce acceptance, even for a trivially equal law.

| Limit per automatic obligation | Initial proposal |
| --- | --- |
| Admission | 20,000 expanded expression visits total; depth < 96; max 20,000 original DAG nodes; max 4,096 input bits (measure whether any existing accepted inputs exceed it, do not lower legacy coverage silently). |
| Normalization/fast path | 40,000 extra typed nodes, 50,000 rewrite/equality records; max 10 Boolean atoms, at most 1,000,000 node/atom-table evaluation steps; 256 complete concrete probe vectors (not Cartesian enumeration without a cap). |
| Circuit/CNF | 250,000 logical gates/variables plus bounded input bits; 1,000,000 base clauses; 4,000,000 base literals; enforce all limits (including intermediate products during construction). |
| Search | 100,000 decisions/conflicts/learned clauses each; 25,000,000 literal inspections/propagation and analysis work units; charge hint generation and any conversions as well. |
| Evidence replay | 16 MiB serialized evidence; <= 100,000 added clauses, <= 2,000,000 total derived literals, <= 4,000,000 hint references; 25,000,000 literal inspections plus separately metered model/circuit reconstruction and word-proof checking. |
| Memory | Proposed 128 MiB aggregate live allocations for one scalar obligation, including input/circuit/proof, temporary vectors, search arena, checker and parsing; free search state before replay. Account actual capacity and allocation sizes, not just logical counts. |
| Time | 5,000 ms default elapsed deadline for the native obligation, now including admission, search, replay and concrete evaluation. Preserve configurable timeout. Reserve checker time; no resetting deadline at phase transitions. |

Use cooperative checks at bounded units of work (including inside
propagation, construction, proof parsing, clause scans and witness
evaluation), shallow/iterative stacks, fallible allocation and bounded
decoding. A time limit alone cannot bound a large operation; counters
bound work reproducibly, deadline additionally limits latency. A solver
library must expose or be patched to expose cancellation, checked memory
growth and deterministic limits at sufficiently fine granularity. Do not
spawn a worker and return on timeout while it continues using resources.
On allocation error, reject rather than use partial state. Hard limits
cap the entire obligation; a soft fast-path cap may abandon that search
and use remaining resources for bit-blast. Reserve independent replay
capacity rather than letting successful search use all remaining fuel.
Measure aggregate project use too: sequential obligations release memory,
one law's failure does not mark others verified or skip undiscovered laws;
define project-level caps separately if needed without silently omitting
reports.

Return source-located V0003 for unsupported input (including current
encoding traversal exhaustion); V0203 for elapsed deadline and clearly
diagnosed V0002 for other native search/check/work/capacity exhaustion or
invalid evidence. Distinguish limit categories in internal receipts.
No proof artifact accepted after its deadline expires. Format/identity
rejection is not falsification. Preserve existing CLI nonzero status
unless every required obligation verifies and preservation succeeds.

## 8. Replay identity and independent assurance

Proposed scalar artifact is versioned separately from the existing
requirement inventory and explicit proof export. Envelope includes:

- format, scalar semantics, circuit encoding and evidence schema versions,
  Mesh verifier version/revision; bounded canonical serialization with
  fixed tag/field order, explicit lengths, fixed-width integer fields,
  checked integers and no ambiguous duplicate fields;
- target identity (package/module/declaration/concrete signature/access),
  existing requirement digest, ordered input sorts, checked definition
  identities and canonical original model bytes with both root IDs;
- typed equality/atom-table evidence, or optional typed equality prefix
  and hinted RUP proof, or typed concrete witness inputs; diagnostic names
  and relative source spans separate from semantic bytes;
- domain-separated SHA-256 of canonical semantic obligation bytes and
  identities (digest is an integrity/lookup key, never an inference).

Use stable numeric tags and explicit little-endian lengths/bit patterns;
if a JSON envelope is desired, represent wide bit patterns as fixed-width
hex strings, not JSON numbers parsed through f64. Reject unsupported
versions, trailing data, malformed indices, reordered semantics,
incomplete records or sizes beyond budget before allocation. The proof
must be checked against the reconstructed obligation, not just an
artifact-supplied digest or solver-reported CNF.

Provide two replay modes with explicit meanings: detached check proves
only the displayed typed obligation, not correspondence to a current
project; project replay rechecks binding and independently regenerates
the admitted model from the current checked implementation and law,
compares canonical identities/bytes (including helper dependencies),
then checks evidence. Requirement digest alone would allow stale
evidence after implementation mutation. Do not reject harmless relocation
of a law purely because diagnostic source paths differ. Do reject changed
implementation/model or mismatched resolved declaration even if the law
digest stays unchanged. Preserve trusted inventories separately from
proof exports. Cache is optional; acceptance through replay remains
required for an exact obligation match.

Trusted base: checked source binding/lowering, admission to model, typed
model validation, concrete evaluator for negative verdicts, word-rule
checker and atom semantics, circuit/CNF generation and RUP checker for
positive verdicts, artifact-to-project correspondence, and relevant
Rust/execution assumptions. Search, solver heuristics, proof conversion,
pretty printing, previously cached solver status and supplied proof
metadata are not trusted to establish a law. A second invocation of this
Rust checker is useful replay, not a separate independently justified
implementation. M5 needs a written/mechanized semantics and theorem
covering model, gate construction, equality rules and RUP entailment,
plus implementation-correspondence evidence and independent review.
The proof checker should be buildable by itself without search/LLVM. No
formal-verification claim before this evidence exists.

## 9. Verification work and acceptance gates

### Focused tests to add

1. **Admission:** each admitted/rejected MIR op/sort; all type and arity
   mismatches, missing local, shadowing, private/imported and colliding
   symbols, native symbol aliases, mutual recursion, closure captures,
   nested Unit bindings/branches/helpers, return/panic/unreachable
   unsupported branches and discarded arguments. Match literal/variable/
   wildcard and overlapping guarded arms, first-match order, final catchall
   requirement, malformed and empty arms. Exact expression/depth caps;
   repeated calls count even if shared. Verify source spans including
   multibyte law/helper files.
2. **Concrete evaluation:** evaluate original MIR, DAG, native code and
   reference results for MIN/MAX, adjacent values, -1/0/1, repeated
   parameters, Bool combinations; neg MIN, overflow add/sub/mul,
   signed comparisons both directions including cross-sign. Guarded
   cases, lets, discarded total Unit and mixed inputs. Include Int result
   values outside JSON's exact binary64 range and zero-argument laws.
3. **Primitive circuits:** exhaustive small widths 1..=4 for every operator
   using test-only parameterized width (production width always 64);
   for each input assignment evaluate reference mathematical semantics,
   circuit and gate clauses; check both output directions for each gate,
   including constant clauses. For 64 bits exercise all carry/sign
   boundaries, alternating bit patterns and seeded random operands.
4. **Word rules:** positive and negative instances per schema, wrong sort,
   repeated-variable mismatch, wrong literal and forged endpoints, broken
   congruence/transitive chains. Explicitly falsify unsound signed
   cancellation, multiplication factor cancellation and overflow-free
   assumptions. Test atom-table identities, limit overflow and consistent
   abstraction failure that is not a concrete disagreement.
5. **RUP:** known unsat CNFs from tiny truth tables and generated formulas;
   compare exhaustive truth assignments with accepted certificates.
   Reject wrong initial clause mapping/obligation root, missing final
   conflict, fabricated hint, wrong unit, tautological/out-of-range
   literals, oversized counts, reused/stale IDs, forward references,
   partial proof and additional trailing records. Mutate valid
   certificates and verify acceptance only if the modified derivation
   independently establishes the same conclusion. Test SAT candidates
   on satisfiable and unsatisfiable examples, wrong/partial input
   assignment and fabricated result claims.
6. **Differential corpus:** full matrix in section 2, generated pure
   well-typed expressions and acyclic helper DAGs; pairs from identity,
   valid rewrites and intentional mutations plus unrelated pairs. Include
   multiplication with constant and variable factors, distributivity,
   odd/even multiplication, branch products, equality/inequality of
   arithmetic, multi-input bit constraints and difficult unsat examples.
   Generate from specified IR with fixed seeds then render supported
   source or construct checked MIR independently; compare both legacy
   and new reference renderers with pinned Z3. For every SAT verdict
   replay the actual returned witness, without requiring identical
   witnesses from distinct solvers. Unknown/limit is not agreement with
   verified. On a disagreement keep minimized model, both outcomes,
   certificate/witness, versions and seed as a regression; no silent
   expected-outcome changes.
7. **Limits/replay/CLI:** interrupt every phase, proof byte/length limits,
   memory and deterministic work-limit boundaries, deep/large otherwise
   valid expressions, output and serialization round trips, stale helper
   or target/law/access/signature/version changes, reordered or truncated
   artifact, no proof on zero budget. Repeated runs with same work budget
   should give deterministic evidence/results absent elapsed-time cutoff.
   Native-only CLI tests run with missing external paths and no skips;
   reference-specific tests still check missing/wrong executable.
   Verify `--list`, `--preserve`, JSON, nonempty discovery, diagnostic
   source ranges, mixed explicit and scalar law reports and exported
   evidence; no new solver linkage in compiled user programs.

### Gate sequence and measurement

- **M0:** produce actual baseline from pinned Z3 4.15.7 on exact revision,
  versioned outcome manifest for the source-derived inventory above and
  timing/memory environment. Current source audit alone does not satisfy M0.
- **M1:** keep legacy production behavior; extracted model and reference
  renderer agree on every current case, errors/spans and requirement
  inventory. Compare model and native execution, including with optimizer
  enabled. Do not proceed by translating a rendered SMT string back to IR.
- **M4a:** land checked model/evaluator, minimal word evidence and
  bit-blast/RUP validation with rule-specific tests and review. Add
  bounded search behind an explicit native mode or internal test selector.
  Prove all positives through checker; validate all negatives concretely.
- **M4b:** run the corpus, generated cases and solver comparison. Record
  acceptance counts, witness replays, per-phase median/p95/max and cold
  start time, memory peaks, certificate/replay bytes and work counters.
  Include release-mode benchmarks and fixed-width arithmetic stress.
  Require every currently required scalar law to verify, every required
  negative case to retain its status, no unexplained oracle differences,
  no material common-case/tail regression and no new supported-fragment
  loss without resolving it before default switch. Set actual latency
  targets from M0 not invented benchmark figures. Document resource-bound
  generated cases and judge them separately from corpus parity.
- **M5/M6:** independently justify/check exported evidence; prove replay
  correspondence and reject stale artifacts. Retain labeled reference
  path and existing independent proof verdict until applicable gates
  are met. Demonstrate offline installed verification on supported
  platforms without Z3 before default selection; never mark the parent
  plan complete solely from scalar progress.

Existing authoritative entry points:
[authoritative-verification.yml](../../.github/workflows/authoritative-verification.yml)
installs pinned tools, runs e2e laws and pinned scalar tests, and uses a
trusted base checkout for preservation if relevant policy/sort fixtures
change. Extend this lane for both backends; do not rewrite trusted
inventories from the candidate. Focused commands from parent plan
(maintainer machine requires pinned reference executables for oracle lane):

```sh
cargo test --locked -p meshc --bin meshc --test e2e_laws -- --test-threads=2
cargo test --locked -p meshc --bin meshc verify_solver::tests::pinned_z3 -- --ignored
```

Once core/search packages exist, run their focused unit/property tests
independently before e2e and whole-workspace/proof gates. In the current
Acid cloud environment use `t3 fork-exec -- <command>` for all whole-repo
builds/test suites/checks; no extra worktrees or local installs. Store exact
revision, version, commands and results in repository-owned evidence at
implementation time. No compiler changes, dependency qualification,
reference baseline, proof execution, authoritative gate or release build
were performed by this design task.
