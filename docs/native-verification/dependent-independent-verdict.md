# Experimental independent dependent declaration verdict

**Status:** experimental second checker, integrated for opt-in dependent
replay. The [secondary review](dependent-secondary-review.md) conditionally
approves the inspected rule correspondence; qualification requires fresh
tests of the integrated candidate. This is not a migration gate, a proof of
soundness, a source/model correspondence result, or a default compiler
verdict.

The implementation is
[dependent_independent.rs](../../compiler/mesh-verify-core/src/dependent_independent.rs).
Its sole acceptance API is
`check_declarations(&[dependent::Declaration]) -> Result<(), IndependentDependentError>`.
It consumes the same public, untrusted syntax as the
[dependent core](dependent-core-judgments.md), but not any checked environment,
type cache, derivation, conversion answer, or other acceptance result from
that core. It does not produce checked handles for downstream inference.
The integration must run both checkers on the exact same ordered declaration
sequence, including evidence. The secondary API itself makes no primary
acceptance or source/model binding judgment and does not change the default
compiler path.

## Representation and conversion

The checker independently imports each expression from relative de Bruijn
indices to fresh named atoms. It stores terms in a bounded append-only arena
with nonrecursive handles; source DAG sharing is expanded during import.
A local telescope maps a named atom to a type whose free variables refer to
earlier named atoms. A local lookup therefore needs no index adjustment.
The importer rejects escaping indices, and only the body position of
Pi, Lam and Let is under the respective binder.

Substitution traverses the independent arena syntax with a simultaneous
name-to-term environment. Each traversed binder is freshly renamed in its
body but not in its domain (or Let value); substitution ranges are returned
directly, not recursively rewritten by that environment. Opening a binder
when checking a type or reconstructing a telescope also uses a fresh atom.
The freshness counter is shared across the entire declaration check,
including repeated instantiations of closed global bodies. This is important:
unique names at import alone would not prevent capture during repeated
instantiation of the same definition.

Conversion exposes a term's head using independent beta, zeta, delta,
primitive, transport and eliminator reductions, then compares remaining
syntax recursively. The Pi and Lam comparisons check the two domains and
open the bodies at a *common* fresh atom. This does not use primary index
shifting/substitution, node comparison, primitive signatures or reduction,
or family/eliminator construction code. Unlike an equality of raw syntax,
this comparison is used in the context of typing premises. An equality
assumption is not an instruction to rewrite a term. No eta, proof
irrelevance, cumulativity, extensionality, or equality reflection is added.

## Checked fragment

The implementation covers the following rules, subject to its own resource
limits:

- Stratified sorts below level 8, with impredicative proposition Pi formation
  and predicative data Pi formation; lambda domain and inferred result type
  formation; explicit application; typed Let with the local checked as an
  assumption. No implicit binder or application synthesis.
- All fixed primitive Bool, Int and Nat operations with exact operand types
  and arities. Int arithmetic operates modulo 2^64 and comparison uses
  signed ordering. Nat literals and computation use checked u64 arithmetic
  except truncated subtraction; overflow during conversion is an error.
- Homogeneous equality, explicit reflexivity, and transport. Both endpoints
  and the carrier are checked, the motive has an appropriate function type
  with a sort codomain, the equality is checked at the ordered endpoints,
  and the transported term checks at the left motive application. Only
  reflexivity permits computational transport reduction.
- Bool case and Nat case/induction: check motive, subject and *every* branch.
  The Nat successor branch has a predecessor binder and, for induction
  only, the hypothesis at that exact predecessor. Literal and symbolic
  successor computation is supported.
- Ordered definitions and theorems; all signatures must be well formed and
  all bodies must check at their exact signatures. A theorem signature must
  be a proposition. No unchecked opaque definition or theorem is admitted,
  and no self- or forward-reference to an ordinary declaration is admitted.
- Single inductive families with dependent parameter and index telescopes.
  An arity is checked before its own family ID is provisionally visible.
  All constructors have unique IDs, checked field domains, checked result
  applications, and uniform literal parameter references. Direct recursive
  fields must be exactly saturated applications of that family with the
  same parameters and no syntactic self-reference in index arguments.
  All other self-occurrences (including in eliminator IDs, annotations and
  discarded terms) are forbidden. Data families cannot contain fields of
  a higher sort. No constructor or eliminator for the family is available
  while its constructors are being checked.
- Family case and induction: use the inferred subject type to recover its
  parameters and indices; instantiate the checked arity and constructor
  signatures using the named representation. Reconstruct the motive over
  the actual indices and subject, each branch over its constructor fields,
  and every induction hypothesis at its corresponding direct recursive
  field, after all fields and in field declaration order. Each reconstructed
  branch type must be well formed and its supplied term must check. All
  constructors have branches, even for allegedly incompatible indices.
  Prop families with constructors can eliminate only into Prop. An empty
  family permits large elimination, still requiring checked subject evidence
  and the exact motive. A constructor-headed subject reduces to the
  corresponding branch and, for induction, recursive calls on the actual
  recursive fields.

- Closed finite `Node::ScalarProof` evidence. The importer stores an immutable
  certificate Arc separately from its named proposition; that proposition
  has its own empty import scope. Inference independently checks the original
  proposition at sort 0 in an empty context *before* normalization, including
  erased subterms. It fully normalizes in the named arena and reconstructs
  a typed scalar `Model`: Bool/Int binders introduce inputs in binder order
  only through positive/consequent positions; implications lower their premise
  first and conclusion second, then emit Not and Or; homogeneous Bool/Int
  equality lowers its operands left to right; and only an already checked,
  parameterless, indexless, constructorless Prop family lowers to false.
  Scalar literals and fixed scalar primitives lower in operand order. Proof
  hypotheses do not introduce scalar inputs. Quantifiers within a premise,
  neutral proof-dependent values, other unsupported normalized forms and free
  locals are rejected. The expected output is an explicitly appended true.
  This ordering is compatible with the primary scalar model, without using
  its model construction. Conversion of proof terms compares certificate
  **contents** (not storage indices or Arc identity) and recursively compares
  their propositions; it does not add proof irrelevance.

The reconstructed model is validated and supplied with the original certificate
to `scalar_independent::check`. The latter shares the deterministic scalar
circuit construction, polynomial normalization and certificate format, but
has its own BDD validation and gate-function checking. The dependent verdict
does not call the primary dependent or primary scalar-certificate checker,
nor invoke evidence production, nor accept a supplied model, solver status
or arbitrary global as a theorem. There is no fallback.

Excluded are mutual/general recursion, arbitrary axioms, nested or nonuniform
inductive occurrences, and unchecked impossible branch omission; there are no
additional untrusted syntax constructors or evidence rules implemented here.

## Resource and trust boundary

Each call starts with an empty global environment and a deterministic budget
of 2,000,000 fuel units, with at most 300,000 arena entries, 128 expression
depth and recursive algorithm depth, 16,384 globals, 64 combined family
parameter/index or parameter/field telescope entries, and 256 constructors
per family. Arena creation charges both an entry and its child edges;
recursion visits, fresh names and constructor search are also metered.
Other per-visit scans are bounded by the syntax, telescope and constructor
limits. Reductions create bounded syntax, not trusted facts. Resource
exhaustion fails closed and need not agree with the primary checker's
resource exhaustion point. The independent checker may reject derivations
which fit the primary checker budget.

Scalar replay has a separate, deterministic allowance. At most **two**
scalar proof inference requests are permitted per complete declaration
sequence, not two distinct certificates or two distinct theorems.
Every request reserves 8,000,000 circuit builder
units, 1,000,000 polynomial normalizer units and 25,000,000 secondary
certificate checker units (34,000,000 fixed units), before even checking
its proposition; nothing is refunded. A further charge accounts for
certificate nodes and gate roots, model nodes and 64 times the input count.
At the respective ceilings (500,000 BDD nodes, 250,000 gate roots, 60,000
model nodes, 20,000 model inputs), this linear charge is at most 2,090,000
units per request; the separate total allowance is therefore 72,180,000
units. The fixed and linear costs derive from the corresponding shared
scalar circuit, polynomial, replay and model ceilings, not independently
maintained numeric copies. The actual model input bits are capped at 4,096.
These are conservative work-accounting units, not wall-clock time.

Import checks individual certificate vector lengths and stores only bounded
arena-indexed Arc references; it does not copy the certificate vectors. In
addition, independently computed counts use the primary public certificate
occurrence ceilings: at most 1,000,000 total BDD records plus gate roots per
arena term (including imported and constructed expressions), at most
4,000,000 across all raw imports in one call, and separately at most
4,000,000 across all retained declaration signatures and bodies. Counts are
for expanded occurrences: each child edge contributes the full child count,
and each constructed constructor signature counts its parameter domains
again, even when it shares an arena index with the family arity or another
constructor signature. Neither source DAG sharing nor shared Arc pointers
discount these counts. Transient constructed terms are bounded individually,
not summed as if they were additional retained declarations; the arena and
ordinary fuel bound their creation. These are logical occurrence ceilings,
not an exact bound on process memory or all allocations. Transport must
also be bounded and unsuccessful process results must remain unverified.

Typechecking, normalization, model lowering, validation and linear
certificate-content comparisons during conversion still consume the ordinary
named-arena fuel. Repeated proof inference, including reusing the same
proposition and certificate or re-forming a dependent type containing proof
evidence, consumes another request; the third fails closed. References to
already checked declarations use their checked signatures and are not
additional scalar replay requests, although subsequent type formation may
inspect embedded evidence in a signature. The two signed library obligations
fit the two-request allowance when each requires one inference; this is an
operational restriction, not a theorem of equivalence with the primary
budget. The exact admitted library and downstream environments must be
rechecked after changes. A limit failure (including replay, model and circuit
size/work limits) is reported as `Limit`; reported replay/circuit allocation
failures are `Allocation`, distinct from `InvalidScalarCertificate` for
malformed or unsuccessful evidence replay. Not all allocations are
recoverable. Neither checker may fall back to an unchecked verdict.

A failed declaration aborts the entire call; provisional family arities and
pending signatures never escape the call. A successful result means only that
this implementation checked the supplied ordered declaration sequence. It
does not establish the correctness of compiler extraction, declaration or
requirement inventories, global IDs' correspondence to compiled Mesh,
replay encoding or freshness, executable semantics, the primary checker, or
this checker's mathematical soundness. Those require separate evidence,
including the model binding and proof/replay gates specified in the native
verification plan. Sharing the public syntax representation and intended
calculus is part of the trust boundary; code diversity is not itself a
formal assurance proof.

## Focused tests

In-file tests cover universe stratification, polymorphic identity, open
capture avoidance and alpha comparison, beta/zeta/delta, ordered global
lookup, explicit equality/transport (including rejection of equality
reflection), absent proof irrelevance and unrestricted axioms, primitive
signed/wrapping/saturating semantics and Nat overflow, malformed discarded
branches, Nat induction, dependent indexed vector induction, rejection of
wrong indexed hypotheses, dependent parameter and index telescopes,
ordering of multiple recursive hypotheses, strict positivity including
discarded self-occurrences, field universe restrictions, constructor ID
conflicts, the Prop/empty-family elimination boundary, a symbolic Nat
contradiction derived by transport, scalar-proof validation and deterministic
resource rejection. Scalar tests check signed transitivity, signed totality,
the signed equality-to-false
reversal obligation, normalized checked negation and mixed Bool/Int
consequent quantification, exact model parity with the primary translator,
wrong-certificate reuse, malformed certificates, unsupported/ill-typed or
open propositions, proof-dependent values, structural certificate conversion
and the two-request cap.

The DS2–DS6 follow-up adds direct dual acceptance/rejection on the same
ordered, evidence-bearing declaration slices, alongside model parity.
Positive signed scalar and normalized implication fixtures replay the same
certificate Arc in both public checkers, including downstream references
that do not replay already checked theorems. Semantic negative fixtures
include wrong-certificate use, malformed roots and BDD records, unsupported
or open propositions, wrong types of branches, and invalid declaration
order; a primary resource error does not count as a matching semantic
rejection. A separate test uses an explicitly larger, test-only primary
budget for three scalar requests, expecting primary acceptance and secondary
exhaustion. Further tests exercise re-forming a type containing scalar
evidence, per-term and cumulative occurrence boundaries with shared
certificate payloads, and distinction of scalar replay resource failures
from invalid evidence.

The compiler's integrated native sort proof preservation/replay end-to-end
test is the full-environment complement to these core tests: it uses the
actual stored signed library evidence and downstream theorem/model
declarations, including detached and project-bound independent replay.
Generated test certificates in this module do not substitute for that
full-environment check. Require fresh core tests and compiler replay
results against the final candidate, plus the authoritative workspace/proof
gates, before qualifying independent dependent acceptance. Historical
focused-harness or pre-follow-up results are not receipts for these changes.
