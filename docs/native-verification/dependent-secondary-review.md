# Independent review — secondary dependent proof checker

**Disposition: conditional rule-level approval for experimental opt-in
integration; independent acceptance is not yet qualified.** I found no
incorrect positive mathematical judgment in the inspected named-binder
checker, including its new finite scalar introduction rule. This addresses
the separate implementation review requested by B1 in the
[scalar bridge review](dependent-bridge-review.md), but not B1's execution
and integration prerequisites. Both checkers must accept the *same complete,
ordered declaration sequence, including evidence*, before reporting a
dual verdict. Keep the prior experimental/default/reference and formal
assurance boundaries unchanged. This is not M3 completion.

## Scope and exact snapshots

Read-only review of the complete secondary implementation and its test
source against the primary dependent typing, reduction, family, Nat and
scalar rules, the [dependent judgments](dependent-core-judgments.md),
[secondary design](dependent-independent-verdict.md), prior
[inductive](inductive-core-review.md) and [Nat](nat-elimination-review.md)
reviews, and the [primary scalar bridge](dependent-bridge-review.md) and
[secondary scalar evidence](scalar-secondary-review.md) reviews. This is a
paper correspondence argument with independent inspection of the secondary
code, not a mechanized soundness proof. The checked source is the dirty
working tree based on HEAD `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`.

| Reviewed source / boundary | SHA-256 |
| --- | --- |
| compiler/mesh-verify-core/src/dependent_independent.rs | bd08c5721a970498b1c8ab1711c94c4deb4e44f85f22e2c349cb876146f57def |
| compiler/mesh-verify-core/src/dependent.rs (syntax, typing, reduction, conversion and accounting) | 183d8f9f927094ff85ae1ad1c8ebc87548ac387b7c6af05724c8e34d725b47ec |
| compiler/mesh-verify-core/src/dependent/inductive.rs | 7f06492fa42fa187c1987d5335327c6313d1069c40dee73d85f47bf82dfcbb83 |
| compiler/mesh-verify-core/src/dependent/nat.rs | f9898c26473af49f6481a8befcf62df3d1bcf44fb4d06d8de5245634d0138a3d |
| compiler/mesh-verify-core/src/dependent/scalar.rs | 40fce2375bbf6e53b33ba4c8096d73dbd5c38dd8c6474becc9e1547ce48b88d7 |
| compiler/mesh-verify-core/src/scalar_independent.rs (replay interface and gate judgment; prior algorithm review digest unchanged) | 221ea17f735b17544f19b164dd9eb7ab063ff5c4fc2ee093aa3ff6cba13c5f80 |
| compiler/mesh-verify-core/src/lib.rs (registration boundary) | 3ac2ade284acb3e4bef9c1dd7179ed8125c2a2986ac95c1d4ba7bcd08bf11578 |
| compiler/mesh-verify-core/src/dependent_replay.rs (check and binding boundary only) | 522044aba25aac019e428840b4166e4ef237e93fbc669cc021469ae89aaf7728 |
| compiler/meshc/src/verify_native.rs (independent replay dispatch only) | 0a3b9cdaae0079f2ba2a446a121019b8e659789b3f7f927ad9de4f144b903f7a |
| docs/native-verification/dependent-core-judgments.md | 594f093fba3ee8f6b5e96514b57b02ca2e90d031cc9985992ec7df9fae8c4e0b |
| docs/native-verification/dependent-independent-verdict.md | c60f1dd74773329f6fc876d2d32680d438dbb64c73386e085276905ae2a272da |
| docs/native-verification/dependent-bridge-review.md | 49c1634ee9ba810370560698bbf4da7de2f65a4cfb86c8a4a6d90a53a5f17306 |

Shared scalar model and circuit semantics remain premises of this review,
not an independent reimplementation or a second full review of bit blasting.
For tracking that boundary, the current scalar model, primary certificate,
circuit and polynomial source digests respectively are:

- `scalar.rs`: `9aaa722c1819314e8859eb053bef3a8f98ea7d4976b7d347b172a09c8f864a06`
- `scalar_certificate.rs`: `97a9a263c16b0cbe3c7067e5a1dad09c81cdebec4c198becd7e71a353e5f3ba2`
- `scalar_circuit.rs`: `b68b97eb9d7070753501e72968cb167805f2d9c5cac1f0913b077f727a40d6b3`
- `scalar_polynomial.rs`: `2b66443ac65b0bab83232e1c1fe919cf9d1c40de54ac32a1b8125da42d4212d6`

The last two differ from the scalar bridge review; any substantive changes
to shared reconstruction/semantics need their own review. No builds, test
executions, proof runs, installs, commits or additional worktrees were
performed. Test descriptions below are inspection of source assertions,
not observed receipts. The earlier focused harness mentioned in the
secondary design is not an authoritative receipt for these inputs.

## Findings and confidence

| ID | Severity | Confidence | Finding / disposition |
| --- | --- | --- | --- |
| DS1 | High (qualification gate) | High | At the inspected integration boundary, lib.rs does not register dependent_independent, the compiler's dependent independent-replay arm explicitly returns unsupported, and dependent replay checks only the primary environment. The standalone checker is not yet a dual verdict. Wire it on the exact evidence-bearing sequence after primary success; require fresh tests of both paths. This is missing functionality, not a false positive from the current dispatch. |
| DS2 | Medium (evidence coverage) | High | The tests compare exact regenerated scalar models in parity_model, then produce a certificate and test the secondary verdict; they do not check that the primary and secondary accept the full same evidence-bearing environment. Non-scalar tests also assert only secondary verdicts. Add explicit shared-sequence dual acceptance and rejection, including the actual stored signed library evidence in the full compiler environment. |
| DS3 | Medium (resource diagnostics) | High | check_scalar_proof:1005 maps all secondary scalar replay errors to InvalidScalarCertificate, including budget/size/allocation/circuit resource failures. Fail-closed, but this loses distinctions needed for a resource verdict. The currently inspected primary bridge now maps resource failures separately. |
| DS4 | Medium (maintenance) | High | SCALAR_CHECK_COST:24–25 still embeds the polynomial work ceiling as 1,000,000, rather than using scalar_circuit::MAX_POLYNOMIAL_WORK, which is now exposed and used by the primary. Today equal; use the shared ceiling. |
| DS5 | Medium (operational limits) | High | Two scalar inference requests per invocation is a deliberate, restrictive budget, not a count of distinct theorems. Inference can revisit proof terms in synthesized or rechecked types (e.g. telescope formation and the constructed signature). A legitimate environment may exhaust even with two distinct certificates. Arena/recursion costs likewise differ from primary; no unconditional operational equivalence. Confirm sufficiency for the exact admitted corpus and propagate exhaustion as unverified, never fall back. |
| DS6 | Low (resource specification) | High | The secondary imports bounded Arc references without copying evidence, but has no separate cumulative certificate-element counter on imports or constructed signatures; primary Expr and environment now enforce such bounds. The secondary's two-request cap and arena/fuel bounds are local checker limits, not a standalone total memory guarantee on caller-provided data. Vec/map allocation is not universally recoverable; bound transport and keep unsuccessful process results unverified. |

No logical accepting counterexample was identified; confidence is high in
the local correspondence below and in the distinct scalar lowering
traversal, moderate in the whole calculus conditional on the previously
reviewed typing, reduction and inductive semantics. Neither code diversity
nor this review proves strong normalization, confluence, inductive
admissibility for a general calculus, or machine-level soundness.

## 1. Named binding and conversion

All line references in this report are to the secondary file unless
otherwise specified.

Import (195–324) assigns fresh names at each Pi/Lam/Let occurrence and
resolves relative local indices against the current scope. The domain and
let value are outside their binder, only the final child is inside.
Eliminators have explicit motive/branch syntax, not implicit scopes.
Even a shared Expr imported twice gets its own binder names; names cannot
overflow under the fresh-name fuel cap. For a well-formed context, a
stored named domain continues to refer to exactly the earlier local names
as context grows, hence lookup needs no lifting. The use of a fresh name
when opening a type/body prevents accidental collision with reused
signature binders.

Substitution (326–373) is simultaneous, with one reverse-searched map
entry per lexical renaming. At a variable it returns the mapped range
as-is, not recursively substituting into the range. At nonbinders it
visits all children. At binders it substitutes domains (and let values)
with the old map and shadows the original binder name with a newly
allocated atom *only* in the body. The newly allocated atom cannot appear
in any pre-existing range. By structural induction this implements
capture-avoiding substitution, including shadowing and preservation of
free variables. Delta expansion introduces only closed global bodies;
their binder names may be reused syntactically but the lexical scope
rule and fresh opening keep them distinct from ambient free names.
This is the named counterpart of primary weakening/instantiation, not
an assumption that names in different arena terms imply alpha equality.

Conversion (1008–1047) weak-head reduces both terms, compares Pi/Lam
domains in the outer scope, then compares the two bodies opened with the
same fresh atom. Neutral variables compare by name, opaque global IDs by
exact identity, and other rigid heads (including elimination family,
kind and sort) by head, child count and pairwise recursive conversion.
Lets reduce first. There is no arena identity shortcut, assumed
proof irrelevance, eta, cumulativity, or equality reflection. For
ScalarProof, both certificate lengths are charged before exact content
equality, and propositions must also convert. Storage indices are not
proof identities. A repeated Arc is not a proof cache.

Reduction (833–950) implements beta, zeta, delta, typed Refl
transport, primitive and constructor iota. Full normalization traverses
remaining children after weak-head reduction; it relies on these same
typed rules. Conditional on subject reduction, opening and substitution
preserve typing; comparison is a conservative test of definitional
equality, not arbitrary equality of denotations. In particular, no
reduction is a substitute for checking the erased subterms first.
Finite limits mean failure to convert does not establish inequality.

## 2. Formation, declarations, equality and primitive elimination

| Rule | Secondary lines | Review |
| --- | --- | --- |
| Universes, Pi, lambda | 393–440 | Sort(i) synthesizes Sort(i+1) only for i < 8. For Pi, Prop codomain stays Prop; all other codomains use max of domain and codomain sort. Lambda checks domain, body and formation of inferred body type. No universe coercion. |
| Application, let, local/global | 401–445, 558–594 | Actual argument/value checked against actual domain before instantiation; let body checked under assumption. Global depends only on checked earlier entries. Both theorem signature and evidence imported closed, signature formed, theorem constrained to Prop, body checked before publishing. Whole call aborts on error. |
| Equality and transport | 458–491, 858–865 | Eq and Refl check carrier formation and endpoints; transport inspects actual motive type and requires convertible domain and a sort codomain under a fresh binding. Checks ordered equality at exact carrier, value at M(left); returns M(right). Only a reduced reflexivity proof enables transport computation. |
| Primitive scalar and Nat values | 447–457, 867–875, 1202–1240 | Exact arity, homogeneous input sorts, output sort, no Boolean short-circuit typing. Same Boolean truth tables, wrapping u64 signed-word arithmetic, signed i64 order, exact-or-error Nat add/mul/succ, truncated Nat subtraction and unsigned comparison. |
| Bool elimination | 507–555, 877–883 | Exact motive Pi Bool.Sort(j), Bool subject, both branches checked at literal motive applications. Result M(subject); only true or false selects a branch. |
| Nat elimination | 507–555, 885–905 | Exact motive Pi Nat.Sort(j), Nat subject, zero branch M(0). Fresh predecessor p and optional fresh hypothesis h:M(p) reconstruct Pi p:Nat.[Pi h:M(p).]M(succ(p)). Case receives only p; induction receives immediate predecessor and its recursive result. |

The motive universe bound is checked before all primitive elimination.
The Nat computation recognizes zero, positive compact literals (subtract
one only after excluding zero), and symbolic NatSucc(p). It constructs
the recursive eliminator as syntax, not a derivation at the successor
or an arbitrary smaller term. Nothing forces an ignored IH. For Nat
overflow, attempting reduction fails; there is no modular Nat equation.
These are the same judgment premises as primary, independently
represented using named atoms. Equality reflection is absent even when
a context has an assumed equality of unequal values.

## 3. Single-family introduction and elimination

Family admission (596–742) checks parameter and index telescopes in
outer-to-inner order and forms the closed arity before adding the family
ID. Only that opaque arity is provisionally available; no constructor
or own elimination metadata is available during checking. Exact ID
duplicate checks include the provisional ID, all prior entries and
pending constructor IDs. Failure aborts the fresh checker rather than
publishing partial state.

The raw occurrence traversal checks all argument trees (including scalar
propositions) and Elim family IDs, not just reduced syntax. Any
self-containing field must have literal saturated head F. The parameter
operands must literally be the corresponding named parameters;
index operands must contain no F; complete field formation checks
their dependent types. Constructor result checks the identical literal
spine rule and sort, and the closed signature is re-formed. Data
field sorts may not exceed the family sort. This matches the primary's
restricted direct uniform recursive fragment, not general positivity
modulo reduction. The incrementally checked environment excludes
forward references and mutual blocks.

Elimination (744–829) reconstructs parameters and indices from the
inferred, weak-head subject type, not from claimed metadata on the term.
Instantiate the checked family signature by actual parameters;
unpack each dependent index domain by opening at a fresh variable,
maintaining the earlier variables in each later domain. Construct

    M : Pi I[p/P]. Pi z:F p I. Sort(j).

For each constructor, specialize its checked signature at the same
parameters, open the field telescope, and obtain the result indices from
the instantiated constructor result. The target is M(result_indices,
C p fields). For induction, each recorded recursive field j contributes
M(field_indices, field_j) after all field binders, in recorded field order.
Because terms refer to names, appending another binder does not shift
a prior field index or change a dependency. Checking the whole
constructed branch type and its evidence includes even unreachable
branches; there is no index-incompatibility shortcut. The final type
is M(actual subject indices, subject).

Nonempty Prop families eliminate only into Prop; the exception for
large elimination depends on zero constructors in checked metadata,
not on branch syntax or an alleged impossible index. Even for an empty
family the motive and subject are checked and no case reduces.
For constructor iota (907–935), the selected exact constructor ID
must have the complete parameter/field spine; apply the corresponding
branch to fields, excluding parameters, then to recursive eliminations
on exactly the recorded fields. This matches the primary iota rule
under the checked-typing invariant. This induction reconstruction is
independent code, not a call to the primary's telescope shifting,
peeling or motive construction.

## 4. Separate finite scalar certificate reconstruction

The relevant path is import:257–274, infer:468–471, normalize:942–950,
scalar_obligation:952–982, check_scalar_proof:989–1006 and
ScalarLowering:1054–1200. It neither invokes primary dependent
judgments nor accepts a producer-supplied model.

1. Import the exact Arc certificate after length checks; import the
   proposition in a freshly empty scope even if evidence occurs inside
   an ambient lambda. Infer the original proposition in an empty named
   context and require sort 0 before normalization for scalar translation.
   Therefore discarded arguments, motives and branches are still
   checked. Return the original proposition as the evidence type after
   replay, not the lowered Bool formula.
2. Normalize using the named checker. In the supported normal fragment
   a Pi over the exact primitive Bool/Int domain introduces one input
   as an outer-to-inner ordered binder, with distinct node identity.
   Name lookup uses the innermost matching binder entry and exact sort.
   A proof binder has a None slot, not an input. Thus references can
   cross intervening proof binders without changing the scalar they
   denote, and proof-valued or proof-dependent value occurrences are
   not silently interpreted as scalar inputs.
3. For a non-scalar Pi domain, translate it as a proposition with
   quantification forbidden everywhere under that domain. Append the
   proof slot after translating the premise and lower the body at the
   inherited permission. Produce NOT premise OR conclusion. Consequent
   quantifiers can be lifted since the freshly bound scalar is absent
   from the premise and the translated formula has no dependence on
   proof values. Unlike this case, quantifiers within an antecedent
   cannot be flattened into universal scalar inputs; the implementation
   correctly rejects them even inside nested antecedent implications.
   Decidability of the accepted antecedents is by syntax induction.
4. Eq requires exact Bool/Int carrier and both values lowered at that
   sort. Primitive lowering independently checks arity, input and
   output sorts. Int bit patterns cast to i64 preserve all bits, signed
   comparisons and wrapping arithmetic use the intended typed model
   operations, including IntLe to LtEq. No Nat input/value/carrier,
   unsupported neutral eliminator or transport, arbitrary opaque global,
   proof-to-Bool coercion, or arbitrary proposition conversion is
   translated. A bare global is false only if its checked family has
   zero parameters, zero indices, sort 0 and zero constructors. This
   rule doesn't consult provisional arities or display names.
5. Nodes are emitted in the same left-to-right postorder as the primary
   translator. Each input is emitted immediately at quantification,
   repeated references reuse its node, implication Not is emitted
   after the consequent, and expected is a newly appended Bool(true).
   Input and bit bounds precede input insertion; node bounds precede
   positional NodeId creation. Model validation checks the completed DAG
   and Bool output. Induction over the supported syntax gives equal
   input list, node sequence, actual and expected IDs to the primary's
   de Bruijn lowering for alpha-equivalent normal forms, excluding
   resource failures. This is stronger than merely equivalent truth
   tables.
6. The implementation calls scalar_independent::check on that model and
   the exact imported certificate. The secondary scalar algorithm's
   public checker rebuilds the typed circuit, validates every raw BDD
   record and root, checks literal constant/input shapes, computes
   canonical operation results independently of claimed gate roots,
   and requires the designated disagreement root literally FALSE.
   This is the earlier separately reviewed canonical-function/pair
   recurrence, not primary triple traversal or scalar search. Both
   implementations share the scalar model, circuit builder (including
   polynomial sharing), evidence representation and their semantic
   assumptions. They do not independently bit-blast the theorem.

For a well-typed assignment, scalar value translation preserves the
finite denotation (all bit patterns, not samples); equality and
decidable implication preserve proposition validity, and checked empty
Prop has no inhabitants. Universal validity of the exact reconstructed
formula therefore establishes the original proposition by the finite
introduction rule, conditional on typed reduction and the common
scalar circuit semantics. ScalarProof remains neutral and conversion
compares evidence content, not mere truth of the proposition. Closed
proof propositions stay closed under named substitution; certificate
vectors contain no binders and are retained unchanged. No theorem
recognition, solver verdict, axiom or general reflection is used.
This supplies the separate scalar path inspection missing in B1.

## 5. Exact-evidence gate and resource boundary

The production secondary entry point consumes a complete ordered
slice of raw Declaration, starts with an empty environment, and returns
Ok only if every declaration is established. It is not itself a proof
of a required inventory, and even an empty slice succeeds vacuously.
The caller must determine required coverage and binding. Run the
primary and secondary checkers on the **identical immutable slice**,
including all definition bodies, theorem propositions and proof terms,
and every nested certificate. Neither checker should regenerate a proof
or select a replacement certificate after the other succeeds. For a
saved artifact, primary check/digest validation and secondary checking
must both consume that artifact's complete evidence-bearing sequence.
For current-project checking, obtain required source identity and
inventory from freshly checked source. The replay check_project
comparison intentionally omits theorem evidence from model identity;
matching that projection is not sufficient to establish that both
algorithms checked the same evidence. Check both on the saved sequence
when replaying, and separately check the live sequence if making a claim
about current source proof acceptance. Detached replay remains detached.

The scalar model equality argument is conditional on successful
normalization and reconstruction; do not use a certificate's ability
to prove multiple true obligations as an identity guarantee. Test
structural model equality at the independent reconstruction boundary,
and replay both certificate algorithms on the exact model/certificate
pair. A successful secondary check alone is not primary acceptance,
and primary acceptance alone is not secondary acceptance. Report the
actual opt-in assurance and coverage, not an external/reference or
mechanically verified executable verdict. DS1 remains open in the
inspected snapshot.

The arena, name, expression-depth and traversal limits, global and
telescope bounds constrain the secondary algorithm. Each add charges
one unit plus child edges, each visitation and fresh name is charged;
child indices always refer to previously created terms, so cannot be
cyclic. Constructor search is metered. Allocation, context and map
scans and cloning are not exact CPU-time accounting. Separate scalar
fuel reserves the complete internal circuit, polynomial and BDD replay
ceilings before proposition checking, then charges linear payload/model
length and conservative input-width counts. At most two inference
requests, not two unique certificates, are allowed. Conversion charges
certificate contents against ordinary fuel. Shared syntactic ceilings
plus individual certificate limits bound many local operations; they
do not guarantee process memory and wall clock. The primary's inspected
current source already adds certificate-element limits on Expr and
retained environment; these are improvements over bridge review B4,
not evidence of an end-to-end memory proof. Distinct scalar replay
failures and resource errors remain DS3 in secondary. Both ordinary
and scalar exhaustion must prevent an independent verdict; rejection
never proves a proposition false.

## 6. Focused regression recommendations (parent qualification)

There are 17 focused secondary tests in the inspected file covering
universes/order, capture and conversion, equality and transport,
primitives and overflow, Bool/Nat branches and induction, indexed
vector induction, positivity, Prop/empty elimination, dependent
telescopes, ordered recursive hypotheses and symbolic discrimination,
plus scalar transitivity/totality/reversal, normalization and mixed
quantifiers, malformed/unsupported evidence, certificate conversion
and the two-request cap. The following additions are recommended before
qualifying independent dependent acceptance:

1. **Dual exact evidence:** run both public checkers on each positive
   and negative fixture with independently adequate budgets; pass the
   very same Declaration slice, not parallel producers. Assert both
   successes on the complete repository signed transitivity/reversal
   built-ins and the actual downstream theorem/executable-model
   environment containing them, including replay round-trip. Check
   both failures for malformed certificate roots/records, unsupported
   or open propositions, wrong-certificate use, wrong branch/motive
   types and invalid declaration order. Distinguish a resource failure
   from a semantic rejection. Record actual hashes and verdicts.
2. **Binding and conversion:** exercise dependent domains and shadowing
   through repeated reuse of a closed global inside nested Pi/Lam/Let
   terms, comparing a free outer reference versus an inner binder;
   alpha renamed positives and unequal negatives. Exercise beta/zeta
   substitution across a proof binder in a normalized scalar
   proposition and a scalar proof nested under unrelated ambient
   binders. Add equality transport with dependent data motive and
   differing endpoints, neutral equality and mismatched carrier;
   include a discarded malformed branch/argument. Check both engines.
3. **Inductive shape:** cover dependent parameter/index/field telescopes
   combining two recursive fields with *different* dependent indices,
   IH order and actual index reconstruction, including a motive
   referring to an ambient binder. Mutate each IH domain and branch
   order independently. Include constructor/family ID conflicts,
   nonuniform parameter, annotations with raw family occurrences,
   empty indexed Prop elimination with valid subject and nonempty
   Prop large elimination (even at allegedly impossible index).
   Check both engines and their actual computations under equality.
4. **Primitive eliminators:** test dependent Bool motive with different
   branch types, Nat case versus induction (both concrete and symbolic
   successor), predecessor-specific IH and an unused IH when subject
   is very large. Check malformed unselected branches before reduction,
   exact boundary Nat overflow and signed Int extrema. Compare
   normalized judgments against expected mathematical results, not
   merely agreement between implementations.
5. **Scalar reconstruction:** extend parity_model to compare exact
   models at all accepted scalar fixtures and require actual dual
   evidence replay. Exercise all supported primitive mappings
   including nontrivial symbolic wrapping add/sub/mul/neg and signed
   order, mixed Bool/Int input order, repeated scalar references across
   nested proof binders, unused universally quantified inputs,
   normalized aliases and reducible Bool/Nat cases in scalar
   subexpressions. Use bounded numerical cases and independent concrete
   expectations/reference comparison as appropriate. Reject genuinely
   quantified antecedents (including nested) and proof-dependent
   neutral values. Test data, indexed/parameterized empty and nonempty
   Prop classification; empty Prop itself has no positive evidence.
6. **Budgets and failure:** check exact two-request success, third
   failure, repeated identical certificate inference and references to
   checked scalar theorems (no replay). Exercise revisiting a proof in
   type formation, depth/arena/fuel boundaries and distinguish typed
   secondary scalar limit errors from invalid certificate. Verify
   combined time/memory bounds and caller failure propagation without
   forcing actual host OOM.
7. **Integration:** register the module and qualify compiler/native
   and standalone replay dispatch. Verify by tests that the requested
   independent flag actually checks the same evidence after primary
   success, not just the same evidence-erased identity. Test failure
   of secondary after primary success (e.g. secondary request limit),
   stale identity, omitted/reordered declarations, changed theorem
   evidence, missing coverage, detached versus bound replay, and
   no positive independent receipt on partial success. Preserve all
   default/reference and formal assurance requirements.

These recommendations are for parent-managed focused tests and the
authoritative workspace/proof gates on the final candidate. No new
release or verification claim is justified by this source review.

Only this review document was created. No files outside the checkout,
temporary data, build outputs, installations or worktrees were created.
