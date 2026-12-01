# Independent review — finite scalar bridge and incremental dependent core

**Disposition: conditional approval of the signed-word lemmas for the
explicitly experimental dependent sort proof, not M3 acceptance.** No
incorrect positive judgment was identified in the reviewed scalar
introduction or incremental extension rules. Admission must be by checking
the actual closed scalar evidence and the actual dependent proof against
the checked model, not by recognizing a theorem name. Hold independent
dependent-proof acceptance for this fragment until the newly added
independent ScalarProof path has been separately reviewed and qualified. Keep the reference/default path,
release gates and formal assurance claims unchanged.

## Scope and provenance

This is ordinary mathematical compiler correctness review, by source
inspection, of the new bridge and incremental environment extension.
Read the prior [core review](core-independent-review.md),
[inductive review](inductive-core-review.md),
[Nat/empty Prop review](nat-elimination-review.md),
[secondary scalar review](scalar-secondary-review.md) and
[polynomial review](scalar-polynomial-review.md), and the current
[dependent judgments](dependent-core-judgments.md). The arguments below
inherit their premises about typed reduction, admissible inductive
families, scalar model semantics and circuit reconstruction. They are not
a new proof of the whole calculus or of the Rust implementation.

Inspected snapshots (dirty worktree, HEAD
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`):

| File under compiler/mesh-verify-core/src/ | SHA-256 |
| --- | --- |
| dependent.rs | 04b9d103e47551ec389d735341830f84bd2b6ae3fe3e6352c2a606e8056a638d |
| dependent/scalar.rs | 568487e75277e4d92c7a584a489b2e0c86d28bc4e2f542fcbb4909fee2c3ea19 |
| dependent/inductive.rs | be6c4e5fc004d98281944c5c12dfe168e7b06c9c24d6635b9cf390c85d883582 |
| dependent/nat.rs | f9898c26473af49f6481a8befcf62df3d1bcf44fb4d06d8de5245634d0138a3d |
| dependent/tests.rs | 0a632963d0285551fde16d5e5828c4810e8ba4e6433639ef384d840cd5663fae |
| dependent_independent.rs (initial boundary check; superseded) | 4ff939eacc3980fa381677ef10661add74c0d78de83fec97a87f70f8b201e172 |
| scalar.rs | 9aaa722c1819314e8859eb053bef3a8f98ea7d4976b7d347b172a09c8f864a06 |
| scalar_circuit.rs | 2582bc37b7235e9190c264a0e2750b4abc2c51680b611964e72393f5c06b727d |
| scalar_certificate.rs | 97a9a263c16b0cbe3c7067e5a1dad09c81cdebec4c198becd7e71a353e5f3ba2 |
| scalar_polynomial.rs | ee3c617629e84ae69c3e9a335fb0db3a10867657463780abf066886fbc1cd812 |

Judgments SHA-256:
`d655700ffe0a5b43342461397925f6153accbdb432948f737b15aaaef6e16387`.
Also inspected the signed theorem constructors and data loader in
`compiler/meshc/src/verify_dependent_builtins.rs`
(`5234e885d6805888649d0bff590989d04f52b310a50aaa6e2646851983de6259`)
and the model portions of their two stored JSON fixtures. During review
the built-in file changed to SHA-256
`114f4dfc19a5b46407cf7febd26b8b28e0f4f6d3bf5fc5e869730bf84f467382`;
the inspected scalar loader and signed theorem constructors are unchanged.
The independent checker also gained a bridge during review (see B1). This last check
does not establish validity of the stored BDDs; the kernel must replay
them. Compiler-wide source binding, executable-model fidelity, complete
dependent replay and independent-checker implementation are not reviewed
in this assignment. No builds, tests, installs, commits or worktrees
were run/created. All references to tests below are source coverage only.
Re-review substantive changes to the identified inputs.

## 1. Findings and gate impact

| ID | Severity | Finding |
| --- | --- | --- |
| B1 | High (assurance gate) | The initial independent dependent checker rejected ScalarProof explicitly. A concurrent update now adds a separate named-binder translation and calls scalar_independent::check; the independent extension needs its own review and fresh complete-environment evidence. Replaying with the primary checker, comparing to search or invoking an independent scalar BDD checker on the same model alone would not independently establish dependent typing/translation. |
| B2 | Medium (resource/diagnostics) | `dependent/scalar.rs:78–79` erases every scalar checker error into InvalidScalarCertificate, including reconstruction/check fuel, size and recoverable allocation errors. This fails closed but conflates insufficient resources with malformed or non-establishing evidence. Preserve typed causes or map resource exhaustion separately before claiming distinct end-to-end resource diagnostics. |
| B3 | Medium (maintenance) | The fixed reservation at `dependent/scalar.rs:11–12` references the public circuit/checker ceilings but duplicates the polynomial ceiling as a literal 1,000,000. It is correct today; there is no compile-time coupling to `scalar_polynomial.rs:12`. Derive the combined charge from shared constants or expose a single authoritative checker cost contract. |
| B4 | Medium (resource scope) | Cumulative MAX_ENV_NODES counts expanded expression nodes, not retained certificate vector elements/capacity. Append can accumulate separately allocated valid evidence across requests even with small syntax; resetting a caller-owned budget does not limit total retained certificate storage. This is not a defect in the stated syntax-node cap, but it leaves a concrete aggregate payload bound missing. Enforce an additional environment/transport payload budget (with rollback) before promising bounded-memory admission of arbitrary serialized evidence. |
| B5 | Low (documentation) | The core judgments say there is no serialization or compiler admission path, while dependent replay and compiler integration are now under development in this checkout. Scope those statements to the isolated core API and synchronize integration status. The initial built-ins search-versus-replay description was corrected concurrently: current dependent-builtins.md distinguishes stored evidence loading/replay from maintainer regeneration. |

B2 is a concrete loss of error information, not an accepting path. B3
and B4 are resource-policy issues rather than logical counterexamples.
B1 blocks a stronger verdict from **this review**, not ordinary explicitly
selected experimental proof checking. The later independent checker
snapshot (SHA-256
`5a0397dd29826741ed719af08abcf4523f259a088d95902a79b7e09dfed3eac6`)
now imports each proof proposition in a fresh empty scope, checks the
original proposition at Prop before normalization, implements its own
named-variable lowering, and calls the secondary scalar certificate
algorithm. Its checked evidence import, normalization/capture avoidance,
resource accounting and full environment behavior need separate review;
these were not the assigned primary bridge. Do not treat the initial
unsupported status as a finding against this later code, or this
boundary inspection as qualification of it. Prior source/model fidelity
and formal correspondence gates remain independent prerequisites.

## 2. Exact formation and closed evidence rule

[`dependent.rs:797–884,954–974`](../../compiler/mesh-verify-core/src/dependent.rs)
and [`dependent/scalar.rs:26–80`](../../compiler/mesh-verify-core/src/dependent/scalar.rs)
implement the judgment

```text
E; empty |- P : Sort(0)
N = normalize_E(P)
M = translate_E(N)
validate(M), Bool outputs, expected = true
check(M, certificate) = Ok
-----------------------------------------
E; Gamma |- ScalarProof(P, certificate) : P
```

The empty context is freshly created even if the evidence itself occurs
inside a lambda, constructor field, or other open term. Thus free locals
cannot be discharged by ambient assumptions. `sort_of` synthesizes
the type and weak-head reduces that *type* to its sort. It does not equate
a Bool term or a proposition-valued function with a proposition. Eq
formation checks the actual carrier and both endpoints; Pi formation
checks domain and codomain including their scopes. A raw Sort(0) has
type Sort(1), a Bool type is data, and a Bool literal is a value, not
proof. Unknown IDs, bad arguments, bad motives and free locals are
checked in the original syntax, not merely its surviving normal form.

Only after these checks does normalization run. A well-typed expression
that uses a more complicated computation but reduces to the supported
fragment is admissible; a neutral unsupported term is not. The rule relies
on the existing typed beta/zeta/delta/iota/transport/primitive reduction
invariants. The kernel returns the original P as the evidence type, not
an arbitrary equivalent Boolean formula or the scalar expected-output
term. A request for another proposition still requires ordinary
definitional conversion to that type. `scalar_obligation` alone is only
an untrusted-production input, not a proof handle.

## 3. Interpretation of the normalized fragment

The proof argument is by syntax induction in the supported fragment,
under a well-typed assignment of its scalar locals. Each translated
scalar value denotes a value of its exact primitive carrier. A proof
binder has no value representation and no input variable. An accepted
quantifier-free proposition has a decidable interpretation independent
of proof inhabitants: homogeneous scalar equality, a checked empty
proposition, or an implication recursively made from these.

- **Pi over Bool or Int:** exact normalized primitive data domains only.
  Each such binder introduces a fresh, typed input in outer-to-inner
  order. Universal Bool is over two values and universal Int is over all
  2^64 signed word patterns. This is not mathematical unbounded Int,
  Nat, enumerated small integers or a sample of machine words.
- **Pi over propositions:** translate the domain in its current scope
  with `allow_quantifier = false`. Then append a None slot and translate
  its body at the prior quantifier permission. The result is
  `not(premise) or conclusion`. The domain cannot be an arbitrary data
  type: only translated Eq, implication or checked empty Prop is
  accepted by the recursive proposition parser. The entire expression
  has already been typed. A value occurrence of a proof local fails
  rather than being cast to Bool or an input.
- **Binding:** for binder stack length k, Local(i) resolves at k-1-i,
  including all None slots. The optional slot must contain the same
  required scalar sort. Pushing the implication slot *after* the premise
  and popping it after the body is necessary and implemented. Nested
  assumptions therefore cannot alias repeated scalar binder references.
- **Quantifier placement:** in an implication antecedent, false permission
  propagates recursively into its antecedents and consequents; there
  is no fresh input even for a scalar quantifier nested therein.
  Consequent quantifiers can be lifted because their new variables
  are not in the premise's scope and the residual formula has no
  proof dependence. For each assignment to earlier inputs,
  `A -> (forall x:D. B(x))` has the same validity as
  `forall x:D. (not A or B(x))`. It is not in general correct to
  equate a quantified antecedent with an antecedent evaluated at one
  newly universally bound input. The explicit rejection is appropriate
  rather than silently changing the quantifier structure.
- **Equality and values:** the carrier must be Bool or Int. Each operand
  is translated at that sort. Literal guards and primitive signature
  checks enforce argument arity, input and output sorts independently
  of earlier dependent typing. Primitives correspond to homogeneous
  BoolNot/And/Or/Eq, IntNeg/Add/Sub/Mul/Eq/Lt/Le, with IntLe mapped to
  LtEq. IntLit(u64) cast to i64 preserves all bits; kernel wrapping
  arithmetic on u64 is the same modular arithmetic, and both use
  signed i64 order. All Nat operations, unsupported neutral eliminators,
  transports and other types fail translation.

The implication justification is local to this fragment: scalar equality
is decidable and the accepted implication antecedents are recursively
decidable. A true implication can be justified by a true consequent or
by impossibility of the premise; a false implication requires a true
premise and false consequent. Consequent quantification can likewise
be justified under each scalar instance. This is a validity argument
for the newly admitted finite proof rule, not general excluded middle,
proof irrelevance, proof-dependent quantifier flattening or a claim that
all such proofs were already definable using the prior term constructors.

### Empty Prop

`dependent/inductive.rs:12–14` tests **all four** conditions: sort 0,
zero parameters, zero indices, zero constructors. The translator looks
up the exact GlobalId in the checked families map (scalar.rs:179–187).
No name or alleged constructor list on an eliminator is consulted.
In the intended inductive semantics this fully applied empty family has
no introduction case and hence has false truth value. The recognized
empty family can later neither acquire a constructor nor be replaced by
another declaration with the same ID. The provisional arity of a
family under constructor checking is **not** in the families map.
A data-valued empty type, parameterized/indexed empty Prop, nonempty
Prop or unspecified global is not recognized by this rule. Checked
transparent aliases may reduce to an actual empty Prop.

This correctly complements the earlier empty-family elimination review:
empty elimination consumes a checked inhabitant of an impossible type;
it does not prove the type inhabited. Translating a bare empty Prop
as false cannot by itself yield a successful positive scalar certificate.
No new Prop-to-data elimination rule is introduced by the bridge.

### Typed model construction

`Translator::push` charges per node, checks MAX_NODES before issuing a
positional NodeId and appends only after recursively translating operands.
Input nodes are appended immediately when quantifiers are encountered;
references to locals reuse the same node. There are no wires for proof
locals, no fresh wire per occurrence, no reference to an unintroduced
input and no forward/cyclic node edges. Inputs remain present even if
unused; the order and bit widths are fixed before reconstruction.
MAX_INPUTS and MAX_INPUT_BITS are checked before append (and actual
input count is bounded by syntax/traversal depth as well). The final
Bool true node is included in MAX_NODES. The resulting model is
validated over *all* nodes, with equal output sorts, then additionally
checked to have Bool result. The standard circuit reconstruction
quantifies the entire input bit assignment space with a respective
one-bit or 64-bit representation. The polynomial sharing reviewed
previously preserves word equality, not a new assumption about order.

Together with the syntax induction above, scalar equivalence to literal
true establishes validity of P, conditional on the checked-typing,
normalization and scalar checker semantics. No producer-authored model
or proof of equivalence of different source declarations is trusted.

## 4. Certificate identity, substitution and conversion

`scalar_certificate::check` reconstructs the circuit from the model
generated by this invocation. It validates all BDD nodes, all roots,
exact gate count and gate relations, and requires the final disagreement
root literally false. Search is not called by the kernel. Acceptance
is a relation between specific reconstructed obligations and evidence;
it is not a certificate digest or a unique signature of proposition
syntax. A valid certificate may establish multiple true propositions,
e.g. where distinct models compact to the same circuit. That is not an
identity defect in this introduction rule. Conversely, possession of
a certificate for one proposition is no authority to prove another:
the other proposition must translate and pass checking itself.

For the actual repository-owned fixtures, the inspected loader also
bounds bytes, checks v2 and canonical encoding, and compares the
decoded exact model structurally to a freshly translated proposition.
It caches **decoded data, not verdicts**. These checks strengthen the
library artifact freshness policy; they are not a substitute for the
kernel's BDD replay or a portable project binding.

`dependent.rs:139–174,215–223,286–308,472–536,1128–1162` includes
the proposition in the expanded syntax size/depth, occurrence walk,
weakening, substitution, normalization and structural comparison. The
certificate is immutable Arc data and has no binders. Closed propositions
are invariant under weakening or removing an outer binder: in
de Bruijn terms the cutoff increases only through actual internal
Pi/Lam/Let bodies and every bound occurrence lies below that cutoff.
A valid inserted scalar evidence term therefore stays closed under
these transformations, even when placed under many ambient binders.
Generic public syntax transforms do not prove that their inputs were
closed; any resulting raw proof term must establish the rule anew
when checked.

ScalarProof is neutral at weak head. Full normalization recursively
normalizes its proposition and retains the certificate. Since the
checked translator admits only the supported normal form, typed
normalization of this proposition preserves the finite obligation;
there is no proof-to-Bool computation rule or equality reflection.
Public normalization returns syntax, not a fresh checked verdict.
Structural conversion includes exact certificate contents, not just
Arc identity, and recursively converts the propositions. Distinct
certificates for a proposition can be separately valid while the
proof terms remain nonconvertible. This conservative choice is
consistent with the existing absence of proof irrelevance. The
family occurrence check also sees the proposition, including
discarded branches before reduction, so a new hidden recursive
family occurrence is not introduced by this node.

## 5. Budget and incremental extension

Current replay reservation is 8,000,000 circuit steps + 25,000,000
certificate steps + 1,000,000 polynomial work = 34,000,000 per
invocation. This occurs after metered typing/normalization/model
translation and before replay, with additional certificate/model
length and input-width charges. All arithmetic in these additions
is bounded by the checked syntax and vector ceilings. The default
100,000-step budget intentionally cannot admit even a trivial
ScalarProof. A failed reservation zeros the remaining budget; an
invalid certificate has already paid the reservation. Distinct
occurrences, including the same Arc, replay and pay again; no
cache of accepted certificate identity bypasses this. Checked
Global proof references do not replay an already checked theorem.
That is reuse of a stable checked declaration, not reuse of
unchecked evidence.

Conversion charges both certificate vector lengths *before*
comparing their heads, irrespective of sharing or early unequal
contents. The old D1 pointer-based conversion fuel shortcut remains
removed. Generic shifts and substitution share certificate data
without traversing records, as required for a syntax-free payload.
The resource counter is not a measure of CPU instructions, bytes
allocated, stack use or wall-clock time. The reserve and additional
linear-size charges provide a conservative allowance in the
declared abstract work units; B2–B4 above still matter.

[`CheckedEnv::append`](../../compiler/mesh-verify-core/src/dependent.rs#L666)
and [`check_family`](../../compiler/mesh-verify-core/src/dependent/inductive.rs#L31)
preserve the prefix invariant:

1. The non-family case ticks the budget, computes prospective expanded
   node count on a local copy, checks the global count and duplicate
   identity, and checks the closed type/body in the immutable current
   environment. A theorem also requires sort 0. Only successful checking
   inserts the entry and writes the prospective count. There is no
   potentially failing checked computation after the insert.
2. Family append preflights the total count of family plus constructor
   IDs, telescopes, universe and fresh family ID. It checks and accounts
   the synthesized closed arity before exposing it. During constructor
   checking only this provisional arity is visible, not pending
   constructors or family metadata. Constructor IDs are checked
   against both existing globals and pending entries. Each complete
   generated constructor Pi signature is counted and checked.
3. Success commits all pending entries and checked family metadata,
   then the caller updates its cumulative node counter. On any
   returned constructor error, pending data drops and only the fresh
   provisional ID is removed; the local prospective node counter is
   discarded. Previously checked entries, families and node count
   remain unchanged. Work spent from the budget is not refunded.
   Earlier failure, before the provisional insert, needs no rollback.
   This addresses returned CheckError paths, not process abort/OOM
   or panic recovery guarantees.
4. The map length counts all identities, including constructors, and
   the expanded syntax count includes generated signatures. Saturating
   addition prevents a wrapped count from passing the cap. No fresh
   budget is constructed inside append. Whole-environment checking
   simply preflights its input declaration slice and calls append in
   order; hence for the same budget/prefix/input below that preflight
   limit, work and returned checks agree with successive appends.
   Whole-environment failure exposes no checked prefix; append failure
   intentionally retains it.
5. Exact IDs, no forward reference, immutable entries and the absence
   of replacement rules ensure an extension cannot change the meaning
   of earlier checked declarations or the empty-family classification.
   A live checked handle borrows the same environment and prevents
   mutation during its use. Its environment reference is not an
   artifact identity suitable for transport.

B4 does not contradict the cumulative expanded-syntax check. The
new payload is bounded separately per node but not cumulatively
over the lifetime of a CheckedEnv. In an isolated request the replay
reservation limits the number of actual rechecks under a fixed
policy budget; a long-lived incrementally populated environment
still requires its own retained-payload policy.

## 6. Signed order lemmas and experimental sort gate

Write L(a,b) for `Eq(Bool, Prim(IntLe,[a,b]), true)`.

- **INT_LE_TRANS:** the actual closed proposition binds a,b,c:Int,
  then L(a,b), L(b,c), then concludes L(a,c). With three scalar
  binders the premise pairs are locals (2,1) and (2,1) respectively
  (one proof slot has been added for the second premise); with
  both proof slots the conclusion pair is (4,2). The reconstructed
  formula is `not L(a,b) or (not L(b,c) or L(a,c))`. Signed i64
  order is transitive over every bit pattern, including MIN/MAX.
- **INT_LE_OF_NOT_LE:** the certified auxiliary proposition is
  `forall a b:Int. Eq(Bool,IntLe(a,b),false) -> L(b,a)`.
  The conclusion locals are (1,2) under its premise. This formula
  expresses the total-order reversal consequence. The actual
  public lemma uses the checked Not definition and dependent Bool
  elimination to convert a proof of Not(L(a,b)) into the auxiliary
  premise. In the false branch the conversion is reflexivity; in
  the true branch applying Not to reflexivity gives the checked
  empty Prop, hence the target false-comparison equality by empty
  elimination. This is an ordinary checked proof, not rewriting
  arbitrary Not-by-name or assuming the two premises definitionally
  equal.
- **BITVEC_SLE_IFF_TO_INT_LE:** both sides are the same L(a,b), and
  the checked Iff introduction supplies the two identity functions.
  It introduces no independent mathematical integer interpretation
  and no unchecked conversion from bitvectors. The elaborator must
  bind the actual source order expressions to this same machine
  predicate, never apply it to an unbounded Int theory.

Read the model portions of the checked-in fixtures as a further
source check: transitivity has three Int inputs, 17 model nodes,
actual 15, expected 16 (true); reversal has two Int inputs, 11
nodes, actual 9, expected 10 (true). Both have the exact comparison
operand order and implication structure above. Their certificate
record/root counts are respectively 38,313/1,150 and 24,514/638,
within the stated caps; these counts and model inspection are
**not** replay receipts. The fixture files inspected have SHA-256
`496588d3e57bad6e897f3fae9517ce142105acf2efdae557493c9da0d8f1b62c`
and `90b96a73f9944df1ff45eb70e90f4017df1cfafde5ef9c27cc1eae05f94d99fd`.

**Recommendation:** admit these declarations as ordinary checked
theorems in the opt-in sort proof environment, subject to fresh successful
kernel replay and focused/integration gates under an explicit shared
budget. They are mathematically valid in the exact machine-word fragment
and their inspected construction uses the new rule in its intended
scope. Require actual sort/permutation proof checking with exact
checked function and predicate identities, including negative mutations
and reference parity for the advertised slice. No blanket theorem-name
whitelist or unchecked order axiom. Do not claim independent dependent
acceptance on the basis of this review while B1 remains unqualified; do not reinterpret resource errors as a
false theorem or silently downgrade to a different assurance policy.
This approval does not establish proof completion, source/model
correspondence, artifact binding, workspace/proof gate results, M3/M5
completion, release readiness or a formal Rust assurance claim.

## 7. Regressions for the parent-managed verification lane

Existing focused test source (dependent/tests.rs:2318 onward) covers
signed transitivity/totality, Not normalization, rejection of nonempty
and unknown families, wrong certificate/proposition, unsupported Nat
and quantified antecedent, open/discarded free locals, wrong primitive
sort, proof-dependent transport, malformed unused BDD node, closed
evidence under binders, substitution/shift, shared/unshared proof
comparison and repeated replay exhaustion. Consequent quantification
tests enumerate the two Bool inputs through a proof-binder slot.
Incremental tests compare whole vs successive append across every
insufficient budget for a small family/definition/theorem sequence;
test late constructor collision, duplicate ID and failed theorem
rollback; fill cumulative global and node ceilings including a
constructor signature; and reuse a checked scalar theorem with less
fuel than a replay. The built-in tests also check signed boundary
applications, mismatched endpoints, and fixture freshness/tampering.

Recommended additions (no observed test failures asserted):

- Compare translated models with an independent small finite truth
  interpretation for **false as well as true** formulas with several
  implication slots and mixed Bool/Int inputs. Exercise all supported
  primitives and signed/wrapping extrema, exact input order and unused
  inputs. Include nested quantified antecedents under implication
  antecedents/consequents and proof-local dependencies that must fail.
- Check exact Prop rejection for a well-formed data type and a
  proposition-valued function, plus ill-typed or unknown declarations
  in a discarded lambda/Bool branch before normalization. Reject
  parameterized/indexed empty Prop, empty data, and provisional
  family arity as scalar false. Include checked transparent alias
  to empty Prop and bare empty proposition with non-establishing
  evidence.
- Recheck a normalized scalar proof after substitution beneath an
  ambient telescope, with normalized aliases/beta/let in its
  proposition; compare the reconstructed model and exact checked
  type. Check that raw syntax transformations cannot make previously
  open evidence acceptable without fresh closure/typing/replay.
- Add exact bridge reservation boundary and malformed certificate
  budget consumption checks; preserve scalar checker exhaustion
  diagnostics if B2 is fixed. Add explicit certificate-payload
  cumulative/rollback tests if that bound is introduced.
- Append a scalar theorem that fails during replay and confirm
  prior declarations, families and cumulative counters remain
  unchanged and budget is not refunded; retry the same ID with a
  valid proof and adequate fresh budget. Test the new independent-checker path on the actual extended
  environment (not just an isolated node), including positive
  signed theorems and invalid evidence/unsupported forms, so no
  assurance label is upgraded accidentally.

Only this review document was authored. No external files or resources
were created by this reviewer.
