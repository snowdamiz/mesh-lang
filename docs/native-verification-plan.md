# Native Mesh laws and proof verification

**Status:** implemented native-by-default verification, qualified on the
recorded exact integrated candidate. Both the opt-in preview and the
native-default candidate passed their applicable authoritative and
six-target installer gates. See the [native verification guide](native-verification/preview.md),
[recorded baseline](native-verification/baseline-measurement.md), and
[qualification ledger](native-verification/qualification.md) for
revision-specific evidence and subsequent CI-routing changes. No release or
formal verification of the Rust implementation is claimed.

## 1. Objective

Make laws and proofs a self-contained feature of Mesh. A developer who installs
Mesh should be able to write a law, prove a theorem, verify a project, and build
a program containing checked proof evidence without installing Z3, Lean, or
another language toolchain. Retain the existing concise Mesh syntax, automatic
result laws, and independent replay guarantees.

The target developer experience is:

```sh
meshc verify .
meshc verify . --list --json
meshc verify . --verdict --emit-proof .proof-artifacts
meshc build .
meshc test .
```

These commands should work on a normal supported Mesh installation without
network access or an external checker. The executables they produce should
continue to have no proof-checker runtime dependency.

There are three separate deliverables:

1. A native checker for explicitly supplied Mesh proofs.
2. An automatic, sound decision procedure for the existing scalar result-law
   fragment, so developers do not lose the convenience of Z3.
3. A small independently justified verification core and replay format, so
   removing dependencies does not simply replace a mature trusted checker
   with an unreviewed implementation.

No weakening of verification is acceptable as a way to deliver independence.
Unsupported input, rejection, an expired budget, and internal errors must
remain **unverified**, never verified.

## 2. Inspiration and architectural decisions

[Bend 2's guide](https://github.com/bendlang/bend/blob/main/guide/GUIDE.md#laws-and-proofs)
describes proofs as definitions of proposition types, checked by the language's
own type checker. Its `--verdict` path independently checks translated terms
using BendTT, a kernel whose correctness is established in Lean. Thus normal
proof development does not require a separate Lean installation. The
[Bend repository](https://github.com/bendlang/bend) also explicitly distinguishes
the checker from the independently justified kernel and its translation.

Mesh should adopt that **product architecture**, not Bend's syntax or internal
representation. Mesh already has an established typed native programming
language, an explicit proof language, and indexed data and evidence. Replacing
all of those with a new dependently typed language would be an unnecessary
rewrite. Keep `logic`, `law`, `theorem`, `proof` and the existing tactics;
elaborate them into a small typed proof calculus. Make this calculus the
authority for acceptance.

An important difference: Mesh's current automatic scalar laws do not require
the author to write a proof. Preserve this as a first-class feature rather
than demanding explicit proofs for all scalar obligations. The native
proof checker and the automatic decision engine have distinct jobs.

### Options considered

| Option | Decision |
| --- | --- |
| Bundle Lean and Z3 | Useful temporary convenience, not the destination; still two external semantic engines. |
| Call library versions of both tools | Removes executable discovery, not the fundamental reliance or portability cost. |
| Rewrite Mesh as a fully dependent language | Reject for this project; unnecessary disruption to ordinary Mesh and native lowering. |
| Implement an independent general-purpose SMT solver and theorem prover | Reject as initial scope; too broad to review and unnecessary for current law support. |
| Native proof kernel plus bounded, certificate-producing scalar decision engine | Adopt. Keep the proof boundary small and retain automatic laws for their supported domain. |

Use Rust and the existing Cargo workspace. Avoid a new runtime, language,
build generator, system library, or downloadable verification service.

## 3. Current implementation and invariants

The following is an inventory at the time of this proposal. Re-audit it at
the beginning of implementation rather than treating this document as an
exhaustive specification.

| Current component | Responsibility today | Migration destination |
| --- | --- | --- |
| [Law parser](../compiler/mesh-parser/src/law.rs) and [logic parser](../compiler/mesh-parser/src/logic.rs) | Parse sidecar result laws, named propositions, proof scripts and embedded logic | Retain syntax and diagnostics; elaborate checked ASTs to native terms |
| [Verifier entry points](../compiler/meshc/src/verify.rs) | Discovery, binding, target identity, inventories, preservation, reports and embedded build gate | Retain public orchestration; select native backend |
| [Scalar verifier](../compiler/meshc/src/verify_solver.rs) | Encode terminating typed MIR to SMT-LIB over Bool and signed 64-bit bitvectors; invoke pinned Z3 4.15.7 | Shared typed scalar model, native decision procedure and checked evidence |
| [Proof model](../compiler/meshc/src/verify_proof_model.rs) and [parametric lowering](../compiler/meshc/src/verify_parametric.rs) | Convert checked native declarations and supported MIR to Lean-oriented definitions | Backend-neutral typed model using exact checked declaration identities |
| [Logic binding](../compiler/meshc/src/verify_logic.rs) and [rendering](../compiler/meshc/src/verify_logic_render.rs) | Bind imports and proof-side declarations, translate named proofs | Elaborate native core declarations and proof terms |
| [Proof backend](../compiler/meshc/src/verify_proof.rs) | Render and invoke Lean 4.36.0; optional export and independent ConLeche check | Native verifier and versioned replay; retained optional reference exporter during transition |
| [Process limits](../compiler/meshc/src/verify_process.rs) | Bound external checker process time and output | In-process resource accounting plus optional reference-process limits |

Existing semantic and product contracts must be preserved, including:

- Verification relies on the actual checked implementation and its admitted
  definitions, not a separately maintained informal model of the source.
- Machine `Int` has signed 64-bit semantics; proof-side `Nat` is a distinct
  mathematical type. Do not substitute arbitrary-precision algebra for machine
  arithmetic without proving its applicability.
- Generic and indexed declarations must be bound to the correct checked
  type and implementation. Preserve the existing restrictions on recursion,
  unsupported operations, native calls and effects.
- Standalone laws are checked by `meshc verify`. Embedded proof evidence is
  guarded during compile and test; no native payload is needed for erased
  evidence. Ordinary code remains independent of proof execution.
- `--list`, `--preserve`, JSON statuses, requirement digests, and the rule
  that an empty discovery is not a successful verification must continue
  to work. Do not silently replace a trusted baseline or accept unchecked
  requirements.
- A proof is about admitted semantics. It does not certify scheduling,
  effects, foreign code, runtime resource exhaustion or arbitrary native
  execution. Keep those boundaries explicit.

See the [existing verification guide](../website/docs/docs/laws-and-proofs/index.md),
[agent guide](../tools/skill/mesh/references/verification.md), and earlier
[AI readiness plan](../mesh-ai-readiness-plan.md#mesh-authored-proofs-toward-bend-class-verification).

## 4. Proposed architecture

```text
  Mesh source / .law files / embedded logic
                 |
     parser, type checker, import binding
                 |
          checked program + typed MIR
                 |
       admitted typed verification model
          /             |              \
 explicit proofs    scalar laws     optional reference export
          |             |              |
   elaboration      decision search   Lean / Z3 (development only)
          |             |
   proof objects    checked certificates / witnesses
          \             /
          native verification authority
                    |
       verdict + diagnostics + replay artifact
                    |
      CLI, build/test, preservation and CI
```

Keep the trusted verification authority deliberately narrower than the parser,
elaborator, optimization, user interface, or proof-search engine. Elaborators
and decision engines propose evidence; the checker decides whether it
establishes the exact requested proposition. The model translation remains
part of the trust story and needs its own specification and validation.

### 4.1 Backend-neutral verification model

Introduce a workspace-owned verification model with typed definitions,
proposition types, term identities, constructor signatures, checked imports,
and explicit semantics for admitted operations. Include provenance from
checked definitions and source spans for diagnostics. The representation must
be usable without interpreting Lean source strings or SMT-LIB.

Start by isolating the current typed scalar and proof model translation from
their renderers. Retain reference renderers while developing native support.
Use structural identity and stable serialization rather than display names
as the authority for binding. Separate source diagnostics and pretty printing
from semantic identity.

Define and document the accepted fragment independently of implementation:
primitive values, product/list data, nominal constructors, recursive
definitions with justified termination, generics, dependent indices and
propositions. Audit the current fixture corpus before deciding exact coverage.
Keep outside-fragment behavior explicit.

### 4.2 Native proof checker

Use a small verification-only typed core, not a second compiler for ordinary
Mesh. The core should cover the propositions and proof forms already
supported in Mesh: definitional equality, equality transport, implications,
quantifiers, conjunction/disjunction, constructor elimination, existential
witnesses, and structural induction. Represent parameterized and indexed
data in the same core, with a documented type universe discipline.

The implementation proposal should specify the formal typing and conversion
judgments, accepted inductive definitions and recursion discipline, and the
relationship between these rules and admitted Mesh terms. Treat each new
rule as a separately reviewed change to the trusted core. Make the initial
supported calculus as small as the compatibility corpus permits, rather than
aiming for general Lean or Bend compatibility.

Use the existing proof scripts as the elaborator input. A script's induction,
case split, rewrite, congruence, witness, or theorem application resolves to
typed evidence checked against the proposition. The elaborator may produce
helpful goals and diagnostics but must not be able to declare success itself.

Establish clear boundaries:

- The proof core alone validates theorem bodies and applications.
- The declaration environment contains only checked definitions and explicitly
  specified primitive principles. No implicit assumptions from user text,
  unresolved goals or arbitrary native calls.
- The checker verifies the declared proposition, all relevant references,
  typing, conversion, and recursion obligations. A successful parse or
  successful elaboration alone is insufficient.
- Term normalization and proof checking have accountable, deterministic
  budgets and return a diagnostic on exhaustion.
- Preserve direct proof evidence in types without allowing unchecked evidence
  to enter executable code.

Put the core in a small dedicated library, tentatively
`compiler/mesh-verify-core`. Keep compiler-dependent extraction and
elaboration in a separate layer. The kernel should not require LLVM,
networking, a package loader, user-defined I/O, or the runtime.

### 4.3 Native automatic scalar laws

The supported scalar fragment is intentionally finite: Bool and fixed-width
64-bit integers, admitted comparisons and arithmetic, branches, local
bindings and inspectable terminating calls. See the exact operator and
rejection lists in `verify_solver.rs`. The existing Z3 path establishes
equivalence by asking whether the implementation and expectation can disagree.

Keep that semantics. Develop a native scalar decision component specialized
to the accepted fragment rather than implementing a general SMT language.
Use typed finite-domain models and a certificate-producing Boolean decision
engine for obligations requiring search. Reuse a suitable auditable pure-Rust
implementation if it meets licensing, portability, determinism, and
certificate requirements; choose it only after a focused evaluation. Otherwise
implement a narrow workspace-owned engine. An internal library dependency
is acceptable; an external installed executable or unreviewable trust
dependency is not.

The engine is not the authority for a verified result. A successful
equivalence decision must have checkable evidence for the exact obligation.
A disagreement must have a typed concrete input for which the independently
evaluated actual and expected results differ. Fast simplifications and
shortcuts must preserve exact machine-integer semantics and be justified by
the checker; merely testing many inputs cannot establish equivalence.

Evaluate coverage and performance against the existing pinned Z3 corpus,
especially comparisons at signed limits, overflow-sensitive expressions,
multiplication, branching and repeated calls. Resource-limit results are
allowed, but a materially weaker supported fragment or common-case
performance regression must block the default switch until investigated.

The initial release need not support floating point, arbitrary strings,
heap models, unsafe/foreign calls, effects, arbitrary induction search or
the full SMT-LIB language. New operation support requires its own semantic
specification, proof/evaluation oracle and acceptance cases.

### 4.4 Independent assurance and replay

Distinguish three claims:

1. The native checker accepted the supplied proof for a particular modeled
   Mesh program.
2. Another implementation independently accepted the exported obligation
   and evidence.
3. The native calculus/checker is itself mathematically justified.

These are not interchangeable. Initially keep Lean and ConLeche as optional
development-time reference paths, not end-user prerequisites. Keep Z3 as a
differential oracle for the scalar engine. Never label a second invocation
of the same checker as an independent verdict.

Specify a versioned native replay artifact containing the admitted typed
definitions, proposition, canonical declaration/requirement identity,
evidence, semantic/model format version and verifier version. Include
enough information to regenerate and compare the obligation from the
actual checked project. Preserve source locations for diagnostics without
including unnecessary machine-specific paths. Keep the existing export
behavior during migration; distinguish new formats explicitly.

Provide a standalone replay path with a minimal dependency footprint.
Reject incomplete, malformed, unsupported, stale or mismatched artifacts.
Do not accept an exported artifact in place of checking that it corresponds
to the current compiled target and preserved law.

In parallel, commission a formal specification and independent review of
the native checker and scalar evidence validation. A mechanically checked
soundness argument for the supported calculus is the target for strong
kernel claims. It may be developed using a proof assistant in maintainer
CI without imposing that toolchain on Mesh users. Document exactly what is
proven, which executable and model translation are covered, and what
remains part of the trusted base. Do not describe a Rust implementation
as formally verified before that correspondence exists.

## 5. Migration milestones and acceptance gates

Checked items below identify implemented deliverables, not an assertion that
every corresponding gate passes on a shipping revision. The qualification
ledger records observed results, including unresolved gates.

Each milestone is a separate reviewable change. Existing external backends
remain available as reference or production verification until their
replacement passes its gate. Avoid a single large PR or a default flip
before evidence supports it.

### M0 — Baseline and contract

- [x] Inventory every accepted and rejected law/proof fixture, capability,
  diagnostic, CLI flag, compiler gate, artifact and packaging dependency.
- [x] Produce a versioned semantics matrix for the current fragment and an
  acceptance manifest containing expected outcomes and timings.
- [x] Run the current pinned checkers on the exact baseline revision.
- [x] Choose initial performance budgets from measured baseline data (median
  and tail latency, peak memory, artifact size, and cold start).
- [x] Document the formal trust boundary and commission independent compiler
  correctness review.

**Gate:** a reproducible baseline with outcomes, explicit supported scope,
reference checker versions and benchmark environment. No source behavior
changes.

The retained M0 receipt is historical and pinned to `79e4c6e89`.
The upstream policy/proof audit merged at `0a688e88d` expanded the
authoritative law/proof integration suite from 36 to 81 cases, adding package
ownership, source-type, Boolean ordering, and staged-entry contracts. Those
new gates apply to the integrated candidate; they do not silently replace
M0's recorded fixture identities or performance budgets.

### M1 — Separate model and backends

- [x] Introduce typed verification model and backend interface.
- [x] Extract scalar and explicit-proof renderers as reference adapters.
- [x] Map all admitted definitions and diagnostics to the shared model.
- [x] Establish canonical serialization and model identity tests.
- [x] Keep current production checker paths and CLI behavior unchanged.

**Gate:** old and refactored reference paths agree on the full existing
corpus, requirement inventories and diagnostics. Check generated model
semantics against native execution for supported concrete inputs.

### M2 — Native proof kernel foundation

- [x] Land the small typed core with a written specification, reviewable
  invariants, limits and focused tests.
- [x] Support basic equality, closed propositions, assumptions and theorem
  applications; elaborate existing simple Mesh proofs into those terms.
- [x] Build dependency-ordered checked declaration environments and report
  source-located diagnostics.
- [x] Exercise the native path side by side with Lean; do not change default
  acceptance yet.

**Gate:** accepted simple theorems and expected rejections agree with the
reference core; independent review of each admitted rule and normalization
behavior. Any disagreement is investigated and retained as a regression.

### M3 — Parity for recursive, generic and dependent proofs

- [x] Extend the reviewed core and elaborator to admitted inductive data,
  structural recursion, generic imports, dependent indices, cases,
  induction and proof evidence.
- [x] Migrate result-law proofs and named/embedded theorems through the
  shared model; preserve all existing declaration binding and source
  diagnostic behavior.
- [x] Verify compiled list processing, parametric vectors, records,
  indexed native data and the integer sort fixture.

**Gate:** native and reference backends agree across the existing proof
corpus, including expected failing variations. Check the compiled
evidence-bearing examples and sort output. No silent omissions or weaker
assumptions.

### M4 — Native scalar decision engine

- [x] Establish a faithful native scalar model and independent evaluation
  of values at the supported machine width.
- [x] Select and evaluate a bounded decision engine with replayable
  certificates; validate all positive results through the evidence checker.
- [x] Retain existing counterexample diagnostics and confirm reported inputs
  against the admitted implementation and expectation.
- [x] Compare with Z3 on the full current law corpus and deterministically
  generated supported expressions and boundary cases.

**Gate:** no unexplained differences in accepted/rejected obligations or
concrete witnesses. All current required scalar laws verified within the
agreed budgets; any remaining resource-bound cases explicitly tracked.
Neither a timeout nor a sampled pass counts as evidence.

### M5 — Native replay and assurance

- [x] Implement versioned export and replay, including requirement and
  definition identity validation.
- [x] Retain reference export for independent comparison and optional
  maintainer review. Specify precisely what `--verdict` means for the
  native backend.
- [x] Complete independent review and formal specification; publish
  evidence supporting the kernel's stated guarantees.
- [x] Verify reproducibility on clean checkouts and supported platforms.

**Gate:** checked native replay is reproducible, rejects mismatched
obligations, and preserves requirement inventories. An independent
verification mechanism is available for the stronger verdict claim;
otherwise retain the existing independent checker for that option and
do not claim the final self-contained goal is complete.

### M6 — Opt-in preview and default rollout

- [x] Introduce an explicitly selected experimental native backend if needed
  while parity work is in progress. Keep legacy acceptance semantics and
  public flags stable until the native path is qualified.
- [x] Publish side-by-side results and solicit real users' proof and law
  workloads; record acceptance, counterexamples, latency and resource use.
- [x] Switch normal `meshc verify`, embedded build/test checks and native
  replay to the new checker only after all applicable gates pass.
- [x] Retain a clearly labeled optional reference-backend escape hatch for
  a documented transition period. Do not silently fall back or report
  a reference result as a native result.
- [x] Remove mandatory external process invocation and checker version
  requirements from ordinary installs, examples, guides and verification CI.

**Gate:** users can run every documented verification form offline on a
clean installed toolchain with no external checker on PATH. Current
`--list`/preservation/JSON behaviors and diagnostics remain compatible.
Build/test gates fail on unaccepted embedded evidence, and executables
remain independent of verifier libraries.

### M7 — Release and ongoing maintenance

- [x] Qualify normal verification and native replay on the repo's actual
  release targets and staged installers; measure binary-size and toolchain
  impact.
- [x] Split normal workspace verification from optional pinned reference
  and formal-assurance CI lanes. Keep the reference lanes exercised.
- [x] Publish API/model format versions, checker version and compatibility
  policy. Address old artifact replay and external-checker environment
  variables transparently; provide a deprecation window if removed.
- [x] Update docs, offline guides, skills, examples, diagnostics catalog,
  release notes and CLI help. Do not promise unsupported proof forms.

**Gate:** authoritative workspace, staged release, and proof gates pass
on the exact shipping revision. Demonstrate documented laws, embedded
proofs, independent replay, preservation, and native execution on clean
installs. Publish only evidence-backed claims.

## 6. Test and proof strategy

Tests do not establish soundness by themselves. They establish compatibility,
implementation fidelity and regression evidence alongside the formal argument.

| Layer | Required verification |
| --- | --- |
| Core calculus | Unit tests for each supported rule, accepted and rejected evidence, normalization limits, declaration identity and type consistency. Review against its written judgments. |
| Model translation | Differential comparison of model results and compiled native results for admitted concrete inputs, across machine arithmetic bounds, constructor patterns, generic specialization and recursion. |
| Elaborator | Existing tactics and source spans; accepted proofs and readable diagnostics for unfinished or rejected goals. |
| Automatic scalar engine | Differential reference results; exhaustive small-domain tests; deterministic generated supported obligations; checked certificates and concrete counterexample replay. |
| End-to-end language | Existing law/proof fixtures and compiled examples, including the vector evidence and insertion sort demonstrations; preservation and build/test gates. |
| Artifact and compatibility | Canonical serialization, version handling, replay, exact requirement/target correspondence, and unchanged JSON contract. |
| Resource limits | Deterministic bounded checks on deep/large valid inputs; report exhaustion as unverified without affecting ordinary builds. |
| Cross-platform | All supported installer/release targets, clean offline environment without external verifier binaries, reproducible evidence and no new runtime dependency. |

Use the existing [e2e_laws suite](../compiler/meshc/tests/e2e_laws.rs),
[scalar law fixtures](../compiler/meshc/tests/fixtures/laws), and
[proof fixtures](../compiler/meshc/tests/fixtures/proofs) as the first
compatibility corpus. The [authoritative verification workflow](../.github/workflows/authoritative-verification.yml)
already installs pinned reference tools and checks preservation against a
trusted baseline; extend it rather than introducing an unrelated gate.

Focused existing checks during migration include:

```sh
cargo test --locked -p meshc --bin meshc --test e2e_laws --test e2e_test_entry_proofs \
  --test e2e_law_inventory_audit --test e2e_proof_evidence_audit --test e2e_proof_model_audit \
  --test e2e_scalar_audit --test e2e_test_proof_packages -- --test-threads=2
cargo test --locked -p meshc --bin meshc verify_solver::tests::pinned_z3 -- --ignored
```

Use the reference executables configured by the existing workflow for those
reference tests. Add native-only checks and explicit dual-backend comparisons
as the new components are introduced. Run the authoritative workspace and
release-proof gates for each scope before claiming the corresponding
milestone complete. Store revision, commands, versions, and results in
repository-owned evidence. Do not reuse stale receipts.

## 7. Proposed ownership and deliverables

| Workstream | Owner role | Deliverable |
| --- | --- | --- |
| Language and proof semantics | Compiler/proof-system engineer | Written admitted semantics, type judgments and compatibility matrix |
| Model extraction and CLI | Mesh compiler engineer | Backend-neutral model, exact binding, unchanged developer workflow |
| Native proof core | Proof-system engineer | Minimal checked core, reviewed rules and kernel tests |
| Scalar decision engine | Decision-procedure engineer | Bounded engine and independently checked evidence |
| Assurance and review | Independent reviewer/formal methods engineer | Independent correctness review, formal argument and replay verification |
| Packaging and developer experience | Tooling/release engineer | Offline clean-install demonstration, supported-platform gates, docs |

Workstreams can proceed in parallel after M1, but M3 and M4 depend on the
typed-model contract. Independent review must not be authored only by the
same team implementing the trusted core. No schedule estimate should be
represented as evidence; measure M0 before assigning dates and capacity.

## 8. Risks and open decisions

- **Proof soundness:** the central risk. A type-correct implementation is
  not automatically a sound proof checker. Delay default acceptance until
  the semantics, implementation and review evidence support it.
- **Model fidelity:** independent replay of a correctly proved but
  incorrectly translated program is not enough. Validate the model
  against checked Mesh and native semantics.
- **Scalar performance:** fixed-width multiplication and general Boolean
  combinations can be expensive. Set resource budgets and retain a reference
  oracle rather than widening the trusted engine for speculative speed.
- **Language growth:** unsupported recursive forms and runtime effects must
  remain explicit; prioritize current scope over speculative dependent
  programming features.
- **Artifact evolution:** choose canonical format and versioning before
  external tooling depends on it. Keep trusted inventories separate from
  generated proof artifacts.
- **Independent verification:** choose between a mechanically justified
  native replay checker or a packaged independently justified kernel.
  The independent path must not require the author to install Lean.
- **Maintenance:** introducing proof rules or machine operations is a
  meaningful correctness change, even if runtime behavior does not change.
  Require review and compatibility evidence.

## 9. Definition of done

A clean supported Mesh install, with Z3, Lean, leanexport and ConLeche absent
and networking disabled, can:

1. Discover and automatically verify the existing supported scalar laws.
2. Verify existing Mesh-authored proofs, including the compiled sort and
   parametric indexed examples.
3. Reject the existing failing examples and unsupported operations with
   actionable diagnostics.
4. Compile and run a program using embedded checked proof evidence and
   reject a failed embedded proof before execution.
5. Export and independently replay the exact verified obligation, and
   preserve trusted law inventories across implementation refactors.
6. Complete authoritative verification and supported release install gates
   on the shipped revision, with honest documentation of the trust boundary.

External checkers may remain optional maintainer tools for differential and
formal assurance work. They must no longer be installed, invoked, or
downloaded as a prerequisite of the normal Mesh verification experience.
