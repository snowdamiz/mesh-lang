# M17 contextual authority diagnostic scanner correction — source-only

## Exact scope and observed root

Parent: `6d464ea86a11bceea796ba44ddd3c528085e2966`, tree `0db0061d5c8270adf0765a091e1dc1b8abec90f1`. This is a separate descendant on local branch `qualification/m17-contextual-scanner-correction-6d464ea8`. The reviewed parent branch and the distinct preservation-plan commit `4730b3c7662b97d1f5b6450a9b23602b77ac8260`, tree `1cf25e5481895c25de1e565d7190d4699e3fd2e6`, remain unchanged.

Coordinator-reported independent root audit of actual authoritative run 46940207284, workspace job 143672574174: compilation succeeded; the diagnostics scanner for every_active_code_has_an_emitter and every_active_code_has_a_witness failed on valid cfg(test) match arm syntax in verify_proof_native.rs:214–217, expected semicolon. Other introduced attributed arms, variants, and fields have the same unsupported grammar. Historical Q2 scanner gates passed. The coordinator reports actual 8 native + 8 reference compiler controls and 6 contextual core controls on each of three platforms (34 named) passed, separately from this scanner issue. No overall authoritative verdict is established here: other PG/E2E work was live at the report. Wait for independent full terminal audit before any requalification.

Only the diagnostic **test scanner** in `compiler/mesh-diagnostics/tests/emitters.rs` changes. Its original token walk used Syn Item or Stmt to decide the extent of a cfg(test)-attributed construct; valid list entries and arms are neither. The correction uses locked Syn's exact Arm, Item, Stmt, Variant, FieldValue, named Field and unnamed Field parsers on speculative forks. Commit only a successful complete construct prefix; variant/field alternatives must end at comma or enclosing-group end, so e.g. a variant parser accepting only a named field's identifier cannot consume that partial prefix. Parse the complete fat-arrow arm before a statement, which might stop at an expression-shaped pattern. No fallback to skipping attributes or source files. Unrecognized constructs fail closed.

The existing cfg predicate policy (including all/any/not semantics), traversal, module classification, production Code/Diagnostic and print recognition, all active emitter/witness assertions, UNWITNESSED list and original out-of-line module regression are unchanged. Verified byte equality of the parent section from diagnostic_crates through the original tests. No change to compiler production or probe code, proof/refusal paths, laws, evidence identities, dependencies, policy, workflow or pin. The original reviewed source, including all eight compiler controls and six contextual core controls, is unchanged.

## Actual cheap local checks

Installed Rust/Cargo 1.100.0 arm64; locked Syn 2.0.114; offline local diagnostics package only. No compiler build, install/download or remote operation. The new controls call the real `walk` and `code_variant`; each fixture is first checked by Syn parse_file as valid Rust grammar. They assert exact production and test-only classifications, not just absence of panic:

- `cfg_test_match_arms_stop_at_adjacent_production_arms`: guarded block and expression arms, optional block comma, cfg(all...), adjacent cfg(not(test)) and cfg(any(test, feature...)) production arms.
- `cfg_test_enum_variants_stop_at_adjacent_production_variants`: unit, tuple, named and discriminant variants, adjacent live variant references.
- `cfg_test_declared_fields_stop_at_adjacent_production_fields`: named and tuple field grammar, visibility, non-test-only cfg(any...) and adjacent live fields.
- `cfg_test_initializer_fields_stop_at_adjacent_production_fields`: named struct initializer with conditional expression and the literal false form, adjacent cfg(not(test)) and unindexed production fields.

The exact failure-before source is reconstructed from the parent scanner plus the finalized regression block (same test bytes used after the correction); retained in the local receipt folder. It was temporarily used in the isolated checkout for an actual locked offline emitter test invocation, then the exact final scanner source was restored and rerun.

| Command | Actual result |
| --- | --- |
| `cargo test --offline --locked -p mesh-diagnostics --test emitters`, exact parent scanner + new tests | exit 101; **2 passed, 6 failed**: all four new tests and both full emitter/witness scans fail on unsupported attributed grammar (local first real file verify_dependent_model.rs, expected semicolon; file iteration order differs from hosted root) |
| Same command, final scanner | exit 0; **8/8 passed**, zero failures/ignored; both full real-source emitter/witness gates, all four regression controls, library print gate and original out-of-line module control |
| `cargo test --offline --locked -p mesh-diagnostics`, final scanner | exit 0; **61 passed**, zero failures/ignored (26 unit, 1 artifacts, 9 catalog, 8 emitters, 17 render; 0 doc tests) |
| `cargo fmt --all -- --check` | exit 0; full workspace Rust formatting |
| `git diff --check` | passed |

Exact retained source/actual receipt hashes under `target/m17-contextual-scanner-correction-receipt/`:

- emitters-before.rs: `0d9ab58d7294756980313d58d6f8a8c8c8a95c21a7cbd70a1414b0d17249360b`
- emitters-final.rs / committed scanner: `838320748749127425544ef98c3dff52779a4a5a6a68b3fda5babc05af46b570`
- failure-before-exact.log: `543f31d22ec4b8feb1085af1dc3e639995e5e5e193c954a1c700d269dd9177ab`, exit file 101
- emitter-after-exact.log: `4b4e675e84be52d7e2841d3f20bdb0653dd438d2339b607b85c52b2955b288ce`, exit file 0
- diagnostics-full.log: `88a75a48cc43820665a66e24fbbea00e71949e29c2571f123e84c5a54bb544ff`, exit file 0
- format-final.log: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` (empty stdout/stderr), exit file 0

Fresh independent source review of this new exact descendant is required. Do not infer complete hosted qualification from these local diagnostics tests or the prior actual named compiler controls. No push, dispatch, PR, Bind source change, heavy compiler build, integration, or queue slot consumed. The distinct preservation-plan consumer remains HOLD, awaiting shared nested relay and actual consumer qualification; no rebind or change of its exact source reference by this task.
