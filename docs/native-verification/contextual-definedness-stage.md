# M17 contextual definedness foundation (source-only; HOLD)

## Identity and scope

- Parent Mesh Q2: `8e4f4f055904efd563dc79f6f57f992895781655`, tree `18830e49870cd4a68ecbfd710b95dadffc593335`.
- Isolated local branch: `qualification/m17-contextual-definedness-22798aaf` in `~/.t3/worktrees/mesh-lang/bind-m17-contextual-definedness-22798aaf`.
- Created an exclusive local clone from the existing Mesh object store without fetching or editing the other checkout; the alternate object store is read-only from this checkout.
- Read the completed root analysis `bind-dec2-m17-assess-contextual-division-root-analysis` and the coordinator's `.build/plan-coordination/pr57-q2-actual-audit/AUDIT.md` (SHA256 `a6bd63830d5d1cdf58494a0ec1d2ef0fe720b80f2f7a3e71fb46f0f7962d605d`) and `classification.tsv` (SHA256 `8de59d8840b30de4e1d4cdec6422cc6ef8272ced9e7858850666b6797745aa1d`). These are prior independently audited receipts, not a new run.
- Actual off-pin diagnostic run `46932618502`, authenticated artifact `15636292290`, SHA256 `a8552459cf065392335e455a3bc894f0bea087a02dbbf99722279b75d8af6c6b`, Bind package tree `3c7ac9a76a7d13798de93183473156b6ebdb62c1`.
- Authentic `assess` requirement `10bcdc9534f6b571f580eead5e8eff21750a8b8edcb7b84e8f1ba6a8ee662abd`: V0002 in native, reference, and independent modes, no evidence. Existing checked declaration, premise and owner binding precede the contextual model refusal at Q2 `verify_proof_model.rs:4066`: Div through assess → refill_credit → round_up. This is not a solver timeout.
- Authentic inventory audit: active 7 `aec42040fbb32fc07643e68c9911fbc8627e695ce34a5201eafd4f3993eed6b8`; pending 6 `64862d9b4418a8f9f3931ac4512f4bdc84ccc5f93e6bb0910e4ba9ebd7224f26`. All 13 requirement identities preserved in the original audit. No Bind source, law, roots, pin, requirement or inventory changed here; no new inventory run.

## Why this is a non-production increment

Q2's contextual proof calculus is total, requires an authored result proof, and lacks division, remainder and explicit returns. The source predicate gate independently refuses partial operations. Introducing partial operations directly to that calculus would be unsound without carrying definedness through eager evaluation and control flow. This stage is limited to a test-only executable model, not a new proof calculus.

1. `with_checked_contextual_law` factors the existing checked source-to-MIR binding out of the ordinary admission callback. The ordinary callback retains the same premise, model-limitation, layout-only, and admission decisions in the same order. The probe reuses the original checked callee, source declaration, premise CST, owner registry, native representation and isolated expected-body checks rather than fabricating a nominal layout or replacing special helper symbols.
2. In a fresh **test-only** `ModelSession`, Div/Mod use experimental IR tags; short-circuit And/Or lower to If. Strict Bool ordering is conservatively refused in this mode instead of normalizing away operand evaluation. The ordinary encoder still refuses Div/Mod. The probe never renders an executable definition to Lean, and the ordinary native/list/dependent adapters refuse the experimental tags in test builds. The contextual authored subset is unchanged and rejects them. Ordinary admission and canonical/project digest APIs refuse a probe session. This module is absent from non-test compiles.
3. The checked nominal adapter uses the exact admitted concrete struct and constructor, the actual project owner, and declared field names, ordinals and scalar sorts. Every declaration-order field must be a distinct source-order initializer local, and field access verifies the exact record and projection arity/type. The helper call is by checked definition ID with dependency order. Supported shapes in this stage are Int, Bool, and concrete selected structs with scalar fields; other types/terms fail closed. This is narrower than the total contextual calculus.
4. The test-only concrete interpreter validates all bodies and branches first, then evaluates the premise on a typed input. An undefined premise fails regardless of the returned Bool; a defined false premise excludes that input without evaluating either result. A true premise requires evaluating both actual and expected. An ignored call argument, unused let, discarded block statement or irrelevant struct initializer is still evaluated; only the selected conditional branch is evaluated. Arithmetic delegates to the existing Q2 `scalar::Model::evaluate` (no arithmetic identity or special casing helper names). Undefined actual or expected is not equality. It reports two concrete values, not a theorem or a verdict.
5. The probe uses a separate structural identity domain `mesh-contextual-definedness-probe-v1\0` and project-owner domain `mesh-project-contextual-definedness-probe-v1\0`. The ordinary model domains/tags and project owner encoding remain the same. The checked law's requirement digest and diagnostic model digest are retained together; evaluation rejects a stale pair. The standalone core fixtures use synthetic identities only. Neither diagnostic identity nor an observation is eligible for any proof serialization, artifact, replay or admission path.

No modification to `verify_solver.rs` (including `erases_evaluation`), `verify_proof_contextual.rs`, `scalar.rs`, or the detached adjacent-divmod checkpoint. No detached proof use, proof-format version change, limit change, solver change, promotion/demotion, or new active/pending law.

## Executed local, low-cost checks

Toolchain: already installed Rust 1.100.0 arm64; Cargo offline and locked in this clone. No download/install.

| Command | Result |
| --- | --- |
| `cargo test --offline --locked -p mesh-verify-core --test contextual_definedness` | PASS, 5/5 |
| `cargo test --offline --locked -p mesh-verify-core --lib scalar::tests` | PASS, 15/15; 235 filtered |
| `rustfmt --check --edition 2021` on touched Rust files | PASS |
| `git diff --cached --check` | PASS |

Core executed tests: signed quotient/remainder edges (including MIN/-1), eager ignored argument/let/block versus selected and unselected branches, undefined expected, premise definedness even if an eager predicate would return false, changed guard and denominator, typed record owner and field order, eager struct fields, stale identity, invalid unselected subtree. The core interpreter is the same test-support file imported by the compiler probe, but these tests do not claim checked Mesh-source extraction or universal verification.

Log hashes (retained in this clone under `target/m17-contextual-definedness-receipt/`):
- `core-final.log`: `00cd60ec096296c53d026477e9d3cfe5c0bb26a14a2728bade2263067afe8de3`.
- `scalar.log`: `bffac9b896a32f048c04fdc917bef128c1c7c9f77f3084af40734ca28ce092e2`.

Source-only compiler tests in `verify::contextual_admission_tests` (not built or executed here):
- `guarded_probe_checked_nominal_partial_model_keeps_production_refusal`: real typed nominal inputs, MIN/-1, guard and selected branch; original native/reference/verdict paths still refuse.
- `guarded_probe_checked_eager_evaluation_and_short_circuit`: real checked private helper, unused let, discarded expression, reversed named initializer order, field projection, and both Bool short-circuit forms.
- `guarded_probe_checked_guard_denominator_and_stale_binding`: implementation-only denominator change, premise CST mutation and stale identity.
- `guarded_probe_checked_field_and_helper_identity`: same-name helper body change and reversed nominal declaration field order.
- `guarded_probe_does_not_change_ordinary_proof_or_replay_admission`: ordinary total fixture still verifies/replays; experimental domain distinct; adding eager division to the implementation refuses ordinary verification and replay of the old proof.
- `guarded_probe_does_not_admit_a_partial_source_premise`: the real premise source gate remains intact even though the test-only core model can represent partial predicates.

## Limitations and handoff

**HOLD.** The checked compiler adapter and source-level regressions are staged only; no heavyweight compiler build, full Mesh suite, source-level native/reference execution, or independent replay was run. They require fresh independent review and compiler qualification, including the existing identity golden tests and preservation gates, before any consideration of publishing. No claim that the actual authentic `assess` can be extracted by this restricted model: tuples, sum tags/payloads, returns, recursion, cross-module nominal admission, and a checked compositional result proof are outside this increment. The original predicate source gate remains total. Concrete tests are not universal definedness/equality proofs and the probe cannot check an authored or automatic proof. Actual `round_up` remains V0002/V0203/V0002; no dependency on a detached round_up theorem or checkpoint, and no change to its production resources.

No PR, push, dispatch, real pin movement, remote or production action. No queue slot consumed; retain the nine ordinary slots and reserved D19 slot. This is a local source review handoff only.

## SHA256 manifest of staged source/tests

- `55a7f163277a762b610b1fc354baf4907b025804651e474465ca9e39f223cc15`  `compiler/mesh-verify-core/tests/contextual_definedness.rs`
- `d02d8f9e9803eb7185598551c6bd61c498a94270d0b12c4e80376436df2a188b`  `compiler/mesh-verify-core/tests/support/contextual_definedness.rs`
- `3bd033a1c5bb2057207d3577d9202c6e6f757d448c71c75b9ca16172b0d8f0c1`  `compiler/meshc/src/verify.rs`
- `62aa641687a6ce4643fda59c312c5af9c66be650756a604236dbdefd308c681f`  `compiler/meshc/src/verify_dependent_model.rs`
- `f28baddd1b41ba02059c52c71bebc4433f2c040af78c08c81b54826c0a154143`  `compiler/meshc/src/verify_proof_guarded_probe.rs`
- `9370c7750cb925e47d63fd58d634222af18a581ee6053d58c394d2fc08d14008`  `compiler/meshc/src/verify_proof_ir.rs`
- `61653b001ccfbe6ce5c3d00161fe7dc4243f622a0efe24366f3f79ac720c6546`  `compiler/meshc/src/verify_proof_list.rs`
- `fb443cd8006b3903f4a5c9aaf01cd452fc820111ac63666c2d777ae32db2e2e8`  `compiler/meshc/src/verify_proof_model.rs`
- `c4b3dfffb5f1e032f833ea37b4058b448a460f4c22f656304237ba296f2b2180`  `compiler/meshc/src/verify_proof_native.rs`
