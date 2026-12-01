# Independent compiler correctness review — native verification baseline

**Review status:** source inspection, 2026-11-30. Baseline Git HEAD:
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. The checkout was clean at
the beginning of the review. This is an independent review of the existing
compiler and [proposed migration](../native-verification-plan.md), not a
mechanically checked proof, test receipt, or release qualification. No compiler
changes, test executions, external checker installations, or new worktrees were
made. Findings below distinguish directly observed implementation behavior
from obligations that still need evidence.

## 1. Assessment

The proposed architecture is appropriate: retain the checked source/MIR
interface, replace backend-specific rendering with a typed model, separate
evidence production from checking, and keep the current reference engines until
the applicable gates pass. Do not equate replacing a dependency with reducing
the trusted computing base. A native checker can be substantially smaller than
a general-purpose theorem prover while still proving the wrong proposition if
the compiler-to-model correspondence is wrong.

I recommend proceeding with M0 contract work and M1 model extraction. This is
**not approval to switch the production backend or remove the independent
verdict path**. In particular:

- Establish an exact semantic contract and declaration identity before
  extracting two currently rather different translators into a common model.
- Make the link between a checked theorem and an erased native proof type a
  first-class invariant, not an incidental property of proof rendering.
- Require independent evidence validation for scalar equivalence and
  counterexamples. Currently the Z3 result itself is trusted.
- Keep requirement preservation, proof checking, artifact replay, and native
  execution correspondence distinct in both implementation and reporting.

The review is limited to benign language/compiler semantics. It does not
evaluate unrelated runtime services, operational systems, or attack scenarios.

## 2. Formal trust boundary

### 2.1 What the current implementation establishes

| Current path | Observed acceptance condition | Necessary assumptions / limit |
| --- | --- | --- |
| Scalar result law | The checked target and separately checked expectation are lowered to raw MIR; the encoder asserts distinct results over Bool and 64-bit bitvectors. Pinned Z3 returns an accepted UNSAT response. | The formula denotes the selected executable functions, all admitted computations are total and pure, and Z3 is sound. No certificate is checked by Mesh. |
| Explicit result proof | The model renders the actual and expected definitions and a theorem universally quantifying the corresponding parameters. Lean accepts the generated theorem and permitted axiom report. | Source binding, typed MIR, translation, generated Lean definitions, imported primitives, Lean implementation and trusted toolchain are correct. |
| Named and embedded logic | Logic imports are resolved against checked declarations, definitions and proofs are ordered, and the generated theorem batch is checked with Lean. | All checked declarations correspond to the intended propositions, including public theorem values and their premise/result types. |
| Independent explicit-proof verdict | In addition to Lean checking, the exported declarations are checked by ConLeche in its verified mode; required theorem names and pinned export metadata are checked. | The export corresponds to the generated obligation. This is independent declaration checking, not independent validation of Mesh translation or LLVM/runtime behavior. |
| Native build/test with embedded evidence | The build path calls verification-aware lowering and checks embedded theorem obligations before returning MIR for code generation. The test runner builds a test project through the build path. | The checked evidence in the frontend, verification environment, generated test project and erased native program have matching identities and semantics. |
| Requirement preservation | The candidate inventory is compared against a supplied nonempty version-1 baseline by target and requirement digest. | The baseline is independently trusted and the digest represents exactly the requirement intended to be preserved. Preservation is not proof of validity or of unchanged implementation. |

Source anchors: [verify.rs](../../compiler/meshc/src/verify.rs)
(`lower_for_build`, `verify_laws`, `bind_law`, `prove`, `compare`);
[verify_solver.rs](../../compiler/meshc/src/verify_solver.rs)
(`Query::encode`, `Solver::solve`);
[verify_proof.rs](../../compiler/meshc/src/verify_proof.rs)
(`check_artifact`, `check_kernel`, `check_export`);
[verify_logic.rs](../../compiler/meshc/src/verify_logic.rs)
(`Program::inventory`, `Program::verify`).
The documented [replay contract](../../website/docs/docs/laws-and-proofs/index.md#recheck-and-export-proofs)
also explicitly limits the claim to generated definitions and admitted semantics.

Observed code is evidence of intended enforcement, not proof that every
execution path satisfies it. In particular, parsing version strings, checking
tool output and inspecting artifact metadata are not a proof of checker
provenance or mathematical correctness. The configured executables and their
libraries are part of the present trust assumptions.

### 2.2 Proposed precise statements

Let C be the checked project, including dependency identities and its lowering
configuration; M the admitted typed model extracted from C; R the requirement
resolved in that model; E the proposed evidence; and rho a well-typed
environment of values. Let the representation relation relate a native value
to a mathematical model value, rather than identifying heap addresses with
proof terms.

Require three different theorems or assurance arguments:

1. **Core soundness:** if the environment is well-formed, R is a proposition,
   and the checker validates E against R, then R is derivable in the specified
   calculus with only its documented primitive principles. A further semantic
   interpretation should establish validity relative to those principles.
2. **Translation fidelity:** for each admitted definition f in C and each
   related well-typed input rho, a normally completed native evaluation of f
   agrees, under the representation relation, with model evaluation of f.
   Specify separately what establishes semantic totality and effect freedom
   of the admitted language fragment. Normal machine completion (memory,
   stack, resource availability) is not established by this statement.
3. **Obligation correspondence:** R is the exact proposition requested by this
   checked project, resolved requirement and declaration instance. Checked
   evidence is returned to the same target and configuration; it cannot be
   substituted merely because a different obligation has the same display
   name or erased representation.

For a scalar law, R means for every well-typed input, actual equals expected
using the exact machine operations. Equivalently, there is no assignment
satisfying the typed difference formula. The evidence for absence of such an
assignment must establish that exact claim, including the correctness of any
lowering to Boolean constraints. A concrete assignment with independently
evaluated unequal results establishes a falsified result, not equivalence.

These are **proposed correctness obligations**. Neither this review nor
successful testing alone establishes them. Even if (1) is formally proved,
(2) and (3) remain in the trust boundary until verified or independently
validated. The formal proof should identify the specification revision, the
implemented checker and any extraction/refinement relationship. The native
compiler, admitted runtime operations, backend lowering/optimization, target
ABI, and execution environment remain relevant to the end-to-end claim.

## 3. Model fidelity review

### 3.1 Scalar model

The current encoder is deliberately restrictive
([verify_solver.rs](../../compiler/meshc/src/verify_solver.rs),
`Sort::from_mir`, `Encoder::encode_expression`, `binary`, `match_arms`):

- Int is a 64-bit bitvector; Bool is a separate sort. Unit is an internal
  sequencing value rather than an admitted public scalar argument/result.
  Integer literals preserve the signed value's bit pattern. Addition,
  subtraction, multiplication and negation have modular semantics; comparison
  uses signed bitvector predicates.
- Equality/inequality, Boolean connectives, if, let, block, scalar patterns
  and guards are translated with type checks. A final unguarded catchall is
  required in scalar cases; translation preserves first-match order.
- Inspectable uniquely resolved direct calls are expanded with checked MIR
  argument/result types. Recursion, closures, nonlocal values, explicit
  returns, panic, division/remainder and unsupported operations are rejected.
  Expected-law bodies cannot use implementation helpers: the function map
  is cleared before encoding the expectation.
- Both operands and both branches are visited, as are discarded block steps
  and shadowed case arms. This is important even though native code short
  circuits: translating an expression to a total logical function requires
  purity and totality for the admitted computation, not just agreement on
  observed samples.

The integer translation agrees in shape with ordinary native integer
addition/subtraction/multiplication and signed comparisons
([codegen/expr.rs](../../compiler/mesh-codegen/src/codegen/expr.rs),
`codegen_binop`, integer binop handling and comparison predicates). That
source-level agreement is not a proof across every optimizer and target.

**M1/M4 obligation:** specify the exact sort and opcode signatures and
semantics, scoping rules, first-match ordering, evaluation and rejection rules
in the typed representation before porting simplifications. A Boolean
identity should not silently erase an unsupported computation. Model
admission and normalization are different stages. Preserve the distinction
between modulo-2^64 Int and mathematical Nat, including comparisons, literal
representation and overflow. Do not widen support for a partial operation
merely because a solver has a total interpretation of it.

### 3.2 Rich data, recursion and parametric imports

[verify_proof_model.rs](../../compiler/meshc/src/verify_proof_model.rs)
(`ModelSession`, `TypeScope`, `Encoder`) constructs Lean-oriented definitions
rather than a backend-neutral typed AST. It handles nominal families,
constructors, products, lists, refinements of supported Nat indices, and
inspectable helpers. The model checks native type slots against checked source
types, uses checked expression-type metadata where available, validates
nominal layouts, and checks runtime symbol ambiguity. It recognizes certain
list/tuple operations and nominal constructor representations. These are
good foundations, not independently justified semantic axioms.

Notable existing invariants worth preserving:

- `checked_callees` and `require_unambiguous_definition` in
  [verify_proof.rs](../../compiler/meshc/src/verify_proof.rs) constrain selected
  symbols and runtime collisions. `ModelSession::helper` resolves a unique
  checked callee and rejects cyclic helper dependencies.
- The model distinguishes project, standalone-law and parametric definition
  scopes, tracks structural origins, and requires a common decreasing
  parameter at recursive calls. Lean independently checks the emitted
  structural termination declaration.
- Ordinary model matching rejects guarded patterns; dependent matching has
  additional restrictions on index refinement and expected type. Scalar
  support for guards does not imply rich-model support.
- [verify_parametric.rs](../../compiler/meshc/src/verify_parametric.rs)
  (`check_specializations`, `collect_variants`, `check_pair`) validates
  declaration ownership, rigid substitutions, checked expression types,
  ABI, recursive targets and structural correspondence of rigid/concrete
  lowerings. The logic binder checks runtime specializations available in
  the lowered project, including indexed layouts, before emitting a
  parametric theorem model.

**M1/M3 obligations:** Use owner-qualified structural IDs for declaration,
family, constructor ordinal, field, and specialization. Keep checked
signature, ABI type, type arguments and Nat indices separately represented;
a shared pointer layout is not a semantic type equality. Specify the
representation relation for lists, tuples (including inline match columns),
records and sums, including constructor tag and field order. State why
structural descent through a model constructor denotes the corresponding
native subvalue and why recursive groups cover the actual lowered bodies.
A theorem for a rigid template is a theorem about runtime instantiations only
under a valid correspondence argument; checking enumerated current instances
is not itself a proof for every possible future compiler specialization.

Keep the current restricted admission policy until each additional construct
has a specified semantics and regression evidence. A successful rendering by
Lean is not sufficient admission of an arbitrary native operation. Where
checked expression metadata is unavailable, document exactly how an inferred
model type is validated, rather than treating missing metadata as evidence
of type consistency.

## 4. Typed and erased evidence

[proof_values.rs](../../compiler/mesh-typeck/src/proof_values.rs) uses
compiler-owned proof type heads, origin-qualified predicate constructors and
callable theorem schemas. It distinguishes static Nat parameters from proof
premises; theorem application substitutes checked Nat arguments into premise
and result types. The frontend collects eligible public embedded theorems and
requires an associated proof. These are source/typechecking invariants, not
proof-checker verdicts.

The ordinary compiler deliberately erases evidence. See
[mir/lower.rs](../../compiler/mesh-codegen/src/mir/lower.rs) (proof expression
lowering and `lower_module_with_diagnostics`), which rejects evidence in a
lowering mode that does not collect verifier signatures, and
[verify.rs](../../compiler/meshc/src/verify.rs) (`lower_for_build`), which
returns lowered modules only after checking nonempty embedded theorem
inventories. The frontend and logic verifier have separate representations
and binding logic. They must agree, especially across imports, static
substitutions and dependent indices.

For the native design, specify:

- The core judgment for a theorem reference supplies the full proposition
  and checks its premises under capture-avoiding substitution. A theorem
  identifier is not itself a proof of an arbitrary similarly named type.
- Assumptions are scoped local variables, never ambient unchecked axioms;
  global theorem references are to previously checked bodies.
- Every proof-typed native expression is justified by a checked theorem,
  correctly typed premise, or another documented evidence introduction rule.
  Type equality, conversion and proof erasure must agree with the core.
- The gate covers all evidence reaching executable code, including evidence
  imported from dependencies or used in generated test projects, and checks
  the same checked/lowered snapshot that is passed to code generation.
  Require an explicit checked disposition for evidence-bearing compilation,
  including cases with an empty local theorem inventory.
- Erasure is a separate compiler correctness obligation: native control flow,
  data layout, evaluation behavior and ordinary return values are unchanged
  by the removal of static evidence. Proof execution is not a runtime
  dependency.

Nat arithmetic needs a written representation contract. The frontend's
`NatOperation::apply` folds representable constants, uses saturating
subtraction, and keeps some results symbolic when a checked u64 arithmetic
operation does not produce a value. The logical domain is unbounded Nat,
not native Int. Review successor representation limits, symbolic terms and
substitution/normalization equivalence across the two layers. Conservative
rejection of an out-of-fragment term is acceptable; incorrectly changing its
mathematical meaning is not.

## 5. Replay, inventory and evidence identity

### Present behavior

`check_kernel` pins Lean 4.36.0, invokes it with `--trust=0`, and accepts
only the specified axiom report (no axioms or `propext`). In verdict mode it
uses the Lean toolchain's exporter, checks format 3.1.0, the Lean version and
commit metadata, and required theorem inclusion, then invokes ConLeche with
`--verified`. `save_proof` writes separate content-hashed Lean and NDJSON
files and checks existing identical contents. This is useful independent
checking of the exported declarations. The exported file is not itself a
typed receipt binding the current compiled project, model, requirement and
verdict. Current automatic scalar laws continue to use Z3, including when
`--verdict` is requested; they have no analogous emitted proof certificate.

Requirement inventories serve a different purpose.
`verify.rs::digest` hashes the target/access identity and nontrivia
expectation syntax (including CST structure).
`verify_logic.rs::requirement_digest` walks statement dependencies including
import requirements, omitting proof bodies and source locations; it uses
formatted AST data for specification text. These are versioned policy
identities, not canonical serialized typed models. For example, implementation
refactoring is intentionally allowed by preservation if the requirement stays
unchanged and the new implementation verifies. A list-only result is an
inventory, not a verified judgment. Empty discovery ordinarily fails and a
preservation baseline must be nonempty. The authoritative workflow additionally
builds a verifier from the trusted base for its protected fixture comparison;
do not replace that with a candidate-generated trusted baseline.

### Recommended native artifact contract

Separate these identities explicitly, domain-separate their encodings and
include semantic version information:

| Identity | Include |
| --- | --- |
| Requirement | Exact resolved statement/expected definition and relevant specification dependencies; preserve existing v1 inventory behavior or document an explicit migration. |
| Program/model | Canonical typed environment and admitted definition closure, checked declaration owners and instances, relevant target/lowering semantic configuration, model schema and primitive semantics version. |
| Obligation | Requirement and model identities, input sorts/binders, target declaration ID, exact proposition or typed difference formula. |
| Evidence/receipt | Obligation identity, evidence kind and bytes, checker and format version, explicit verdict and assurance mode. |

Specify canonical encoding independently of pretty printing, build-machine
paths, incidental hash-map iteration and generated diagnostic names. Source
maps may accompany an artifact without participating in semantic identity.
Versioned readers should validate the schema and type the environment and
evidence anew, with explicit bounds. A checksum identifies bytes; it does not
establish correctness or the relation of those bytes to the checked project.

Provide two clearly different outcomes:

- **Standalone replay:** validates the artifact's environment, statement and
  evidence with the specified checker. It states a claim about that contained
  model.
- **Project-correspondent replay:** regenerates or independently checks the
  admitted model and exact obligation from the current checked project and
  compares the required identities before accepting evidence. Preservation
  compares separately against the trusted requirement inventory.

Neither outcome implies independently justified checking if both invocations
run the same unproved implementation. Keep the current independent explicit
proof option until the M5 gate has a replacement with an honest assurance
argument. The native verdict contract must also specify scalar laws and mixed
projects; an explicit-proof independent result should not imply an independent
scalar result. Report the assurance mode and backend for each obligation.

## 6. Baseline gaps and open correctness obligations

The following are review observations or validation gaps, **not demonstrated
counterexamples to soundness**. Priority refers to the migration milestone that
should resolve or explicitly disposition them, not severity of a security issue.

| ID / priority | Observation and evidence | Review disposition |
| --- | --- | --- |
| C1 / M1 | The scalar and rich translators separately specify similar arithmetic and scoping semantics as textual backend expressions. There is no shared typed primitive specification. | Freeze the current operator matrix and validate a shared typed AST using both reference renderers and native concrete evaluation. |
| C2 / M4 | `verify_solver.rs::parse_witness` checks shape, input completeness, value sorts and unequal reported outputs; it does not independently evaluate those inputs through the encoded computation. UNSAT likewise relies on Z3. | Add a separate scalar evaluator and certificate validation for the exact typed query. Validate every falsified result with the evaluator. |
| C3 / M1–M3 | Rich model fidelity depends on manual type/ABI reconstruction, recognized runtime operations, expression types and specialization correspondence. No formal translation or native representation proof was found in the reviewed path. | Document primitive/runtime meanings, representation and instantiation invariants, including bounds of native data representations. Require per-construct and specialization parity evidence. |
| C4 / M3 | Native proof schemas and the verified logic environment are constructed by different layers; the build gate and erasure rely on their relation. | Review a precise correspondence judgment and check theorem ID, premises and substituted conclusion at exported/native interfaces; audit coverage of build/test entry points. |
| C5 / M5 | Current replay verifies named generated declarations and export metadata, not a structured receipt for a checked project. Scalar verdicts are not independently replayed. | Define the artifact contract and explicit per-obligation assurance scope; compare regenerated typed obligations, not just rendered names or content hashes. |
| C6 / M1/M5 | Existing requirement digests are based on CST or formatted specification data. They are not full semantic model identities, and their behavior is a public preservation contract. | Preserve the existing format's observable behavior; specify canonical serialization and model identity separately, with versioned cross-platform tests. |
| C7 / M2–M5 | Current resource checks use expression/depth limits and external process deadlines/output read limits ([verify_process.rs](../../compiler/meshc/src/verify_process.rs)); they are not a specification of bounded in-process checking of an entire artifact. | Account for decoding, graph/type validation, conversion, substitution, reduction, search, evidence checking, intermediate allocation and serialization. Fail closed and deterministically on exhaustion. |
| C8 / M0–M7 | Some e2e paths are conditional on pinned tools being present; the pinned solver tests are invoked separately with `--ignored`. A normal passing test invocation is therefore not enough to establish backend parity. | Record actual non-skipped fixtures, checker versions, commands, timings and exact revision. Keep the authoritative pinned reference and preservation lane until replacement qualification. |

C1–C8 are not reasons to invent extra release criteria beyond the plan:
they explain what evidence its existing gates should require. In particular,
M1 parity between old and new renderers is necessary but not sufficient; a
shared original translation error could give equal results on both paths.
Independent native/model evaluation and an independently specified semantic
contract are needed alongside differential checker results.

## 7. Native rule acceptance checklist

For each new trusted core rule, require a focused independent review with the
following information before broadening admission. This checklist applies to
rules that validate evidence, not merely new tactic syntax.

- [ ] A mathematical grammar and inference judgment (e.g.
  environment validity, typing, proposition formation, definitional
  equality, evidence checking), with all premises and their computational
  interpretation explicit.
- [ ] Binding and scope rules: stable global identities, fresh or
  alpha-equivalent binders, capture-avoiding substitution and well-typed
  contexts; no reliance on pretty-printed names.
- [ ] Exact conversion rules, including congruence, symmetry/transitivity,
  reduction and equality transport; define which reductions are permitted
  and distinguish definitional equality from propositional equality.
- [ ] Universe/sort discipline; state whether and where Prop,
  Type, impredicativity, proof irrelevance and elimination into data are
  supported. No unreviewed generalization from the reference language.
- [ ] For constructors/eliminators: well-formed family, strictly positive
  recursive positions, constructor result/indices, exhaustive admissible
  cases, motive and branch/hypothesis types; justify equality transport.
- [ ] For definitions/recursion: dependency ordering, termination evidence,
  reduction behavior, consistent recursive targets and correspondence to
  native subvalues. State the supported forms and reject other forms.
- [ ] For scalar primitives: exact width, signedness, result sort, edge
  conditions and independently specified evaluator. Any rewrite or
  Boolean encoding must have a semantic preservation argument; an
  untrusted decision engine supplies evidence rather than acceptance.
- [ ] A soundness argument relative to existing judgments and primitive
  principles, and explicit list of assumptions. Specify how executable
  code implements the judgment, including failure states.
- [ ] Finite resource accounting for the rule, including conversion and
  proof size, with exhaustion distinguished from rejection and success.
- [ ] Small positive and rejection tests for the rule and composition with
  existing rules, independent oracle comparisons where meaningful, and
  unchanged public admission/diagnostic behavior unless explicitly migrated.
- [ ] Canonical representation and replay support for each new rule or
  operation; version semantics when interpretation changes. Ensure that
  artifact checking validates all declarations and the exact requested
  proposition.
- [ ] No tactic, search heuristic, frontend shortcut, generated assumption,
  incomplete goal, or successful parsing step can itself authorize a
  verified verdict.

Record the mechanical proof, reviewed specification and implementation
correspondence separately. The checklist does not substitute for any of them.

## 8. Proposed focused regressions

These are prospective correctness tests, not tests run for this review.
Use small, ordinary compiler examples; verify both result and semantic
identity where appropriate. Keep all current fixtures and rejection tests.

| Scope | Regression and expected property |
| --- | --- |
| Scalar arithmetic | Compare typed evaluator, compiled native results, Lean model (where applicable) and Z3 on the Int boundary set {MIN, MIN+1, -1, 0, 1, MAX-1, MAX}. Cover modular add/sub/mul/neg, signed comparisons, equality and Bool results. Include Int and Nat identity tests separately. |
| Scalar control flow | Nested if/let with shadowed locals, repeated pure calls, blocks with discarded pure expressions, and overlapping scalar cases with guards and final catchall. Check first-match order and exact result on both Boolean branches. Retain existing unsupported-operation rejection cases. |
| Scalar evidence | Exhaustively compare a width-parametric toy evaluator and certificate checker at small widths against all assignments; separately test actual 64-bit semantics. Check accepted valid certificates, differently typed evidence, incomplete evidence, and resource exhaustion. For a non-equivalent arithmetic result law, replay a genuine solver assignment using both independent evaluator and native execution. |
| Declaration identity | Ordinary same-spelling functions in separate modules; distinct generic instances with the same erased layout; alpha-renamed local binders and stable semantic serialization under irrelevant source relocation. Check the selected owner and exact types, not just generated text. |
| Rich data | Compiled list copy/append, tuples with mixed and nested fields, struct field order, constructor matches across sum variants; compare native and model values via an explicit representation relation, including empty/singleton lists and product arities in scope. |
| Generic and indexed | Reuse the tree and vector fixtures with multiple admitted element types and lengths (including zero where well-typed). Check template-to-specialization correspondence, Nat substitution, constructor feasibility and recursion on direct recursive fields. Reject ordinary ill-typed vector constructions. |
| Core typing | Simple closed equality, quantified identity, implication application, conjunction, disjunction, existential witness and dependent equality transport. Reject a proof of the wrong proposition, a normal type mismatch, or an unfinished proof. Test binder renaming and nested substitution. |
| Core induction | Prove list identity and a structural constructor property with correctly typed induction hypotheses; ordinary incomplete case coverage or inconsistent branch type must be rejected. Check deterministic exhaustion of normalization on a deep valid term. |
| Native typed evidence | Exercise public embedded Nat equalities, theorem calls with static Nat arguments and proof premises, symbolic arithmetic and imported predicate identities. Compare typechecker-inferred conclusion with the rendered/model proposition and observe identical ordinary native result after erasure. Check that missing/unfinished embedded proofs and wrong-index evidence remain rejected by build and test. |
| Replay | Export a valid artifact, replay it independently where available, compare current regenerated model and requirement IDs, and verify stable bytes across equivalent serialization orders. A stale artifact for an ordinary changed definition, incompatible schema version or incomplete artifact must not establish the current obligation. |
| Inventory | Preserve unchanged requirements across source moves and implementation refactors with new accepted evidence; detect legitimate changes to requirement text, imported specification signature or deletion. Retain empty-discovery failure and the distinction between listed and verified status. |
| Gate integration | Run mixed scalar/explicit and embedded proof fixtures with configured reference and native backends; check actual per-obligation status, diagnostic location, backend/assurance reporting, and build/test dependency coverage. An unsupported or exhausted obligation must remain unverified. |

Existing starting points:
[e2e_laws.rs](../../compiler/meshc/tests/e2e_laws.rs) includes
`proves_an_integer_result_and_replays_its_signed_counterexample`,
`checks_named_propositions_about_the_native_implementation_and_integer_overflow`,
`checks_tuple_propositions_against_the_native_layout`,
`proves_compiled_vector_head_and_copy_for_all_element_types_and_lengths`,
`applies_a_checked_theorem_to_static_indices_and_native_proof_arguments`,
`applies_a_direct_equality_theorem_from_ordinary_mesh`,
`verifies_native_generic_trees_at_distinct_types_and_parametrically`,
`proves_that_compiled_sort_returns_an_ordered_permutation`,
`ordinary_builds_check_proofs_declared_in_mesh_source`,
and preservation and unsupported-operation tests. Existing model, parametric,
scalar and proof-type unit tests add finer-grained coverage. Their existence
was inspected; their results were not measured in this review.

## 9. Milestone disposition and evidence required

| Milestone | Independent review disposition |
| --- | --- |
| M0 | This document supplies source-inspection trust boundaries and independent correctness review. Baseline inventory, executed pinned checker results, timings and agreed budgets are separate outstanding deliverables, not established here. |
| M1 | Require typed-model semantics/identity contract, old/new reference parity and native/model value correspondence tests. No production behavior change. |
| M2 | Require written core judgments and per-rule review, valid and rejected evidence, bounded behavior and reference comparison. Distinguish specification proof from implementation proof. |
| M3 | Require declaration/constructor/instantiation and erasure correspondence arguments, rich proof fixture parity and native evidence examples. |
| M4 | Require exact typed query and checked scalar certificate, independent counterexample evaluation, reference parity and measured budgets. |
| M5 | Require the artifact/identity/replay contract, independently justified or independent checking with precise scope, versioned reproducibility and formal-assurance disclosure. |
| M6–M7 | Keep the current reference backend and gate until the applicable migration requirements pass. Require offline installation and gate receipts on the exact shipping revision before claiming self-contained verification or release readiness. |

The [authoritative workflow](../../.github/workflows/authoritative-verification.yml)
is the reference for pinned tools, protected requirement preservation and
workspace/proof gates. Local focused tests should be followed by the relevant
authoritative checks when implementation or release work is ready.
Environment verification was not configured for this review, and no proof or
workspace gate was executed. No such gate, formal theorem, native default
switch or release qualification is claimed.
