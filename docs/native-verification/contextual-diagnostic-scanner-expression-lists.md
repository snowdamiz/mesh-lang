# M17 diagnostic scanner: enclosing expression and closure lists (source-only)

Parent `f3661c8e87bd8957d290c2a9959e2f9ad127c59c`, tree `1f71b74d49ed65aeb2787bd591492f54527f3e01`; local branch `qualification/m17-contextual-scanner-expressions-f3661c8e`. Independent review `m17-scanner-extent-f3661c8e-independent-review` confirmed the original generic field correction and all earlier extent fixes, but found call/array/tuple expression-list entries and untyped closure parameters classified correctly by `66dcbf16` and rejected by the later scanners. The parent review receipts and all earlier refs remain unchanged.

The correction indexes the actual entries of call, method-call, array and tuple expression lists and closure parameter lists. At a test attribute, the walker locates the start of its contiguous outer attribute sequence in the original token group, then uses the complete enclosing list entry's AST extent. This matters because Syn can attach the leading attribute of a comparison to its left child; indexing only that child's span erases the wrong extent. A direct node extent and list extent must agree if both are present. The end remains checked against an original token boundary in the same group; the existing raw walk handles every token in the selected entry and each subsequent sibling. No new prefix parsers, ambiguous fallback, macro expansion or file/attribute skip. This is a scanner test-code correction only; no dependencies, prior tests, cfg predicate, detection/gate assertions, production/admission, workflows, proof/law/pin, or Bind changes.

## Actual local evidence

Existing Rust/Cargo 1.100.0 arm64, locked Syn 2.0.114/proc-macro2 1.0.106. Two added tests with complete Syn-valid fixtures and exact test/production code-set checks:

- `cfg_test_expression_list_entries_preserve_adjacent_expressions`: reviewed call, array and tuple shapes; method comparison with stacked attributes and distinguishable operands; turbofish with a generic comma and nested array; adjacent live expressions.
- `cfg_test_untyped_closure_parameters_preserve_adjacent_patterns`: reviewed tuple-pattern closure parameter, struct pattern with a diagnostic path, plus preserved typed parameter control and adjacent live bodies.

| Actual command | Observed |
| --- | --- |
| `cargo test --offline --locked -p mesh-diagnostics --test emitters cfg_test_` with exact parent scanner and final tests | exit 101, **2 failed**, 12 passed, 4 filtered; expected scanner-context errors for both |
| `cargo test --offline --locked -p mesh-diagnostics` corrected scanner | exit 0, **71 passed**, 0 failed/ignored (26+1+9+18+17) |
| Emitter suite within full package run | **18/18**, including both actual emitter/witness assertions, library print, out-of-line modules, all 14 grammar tests |
| `cargo fmt --all -- --check` | exit 0 full workspace |
| `git diff --check` | pass |

Exact retained sources and logs under `target/m17-contextual-scanner-expressions-receipt/`:

- `emitters-before.rs` (exact parent scanner plus new tests): `48f5fc24fc654a68582b98607b5898ca2a2ae8bf35a1fb2e0816445e3977fabf`
- `emitters-final.rs` (candidate source): `d5648bd10f393e57611e77d64fea3a30f5dbbfed6035256a3b49fb353673d031`
- `failure-before.log`: `8f0ceb116e0dc22bb07b475fc1a2883eff0cebb77ee59c1fb53314cd2a100aa8`, exit 101
- `diagnostics-full.log`: `7e6708030ea59d1f73ffed08198070c1c68bcf954bcd413d6b46123b5c3a9086`, exit 0
- `format.log`: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`, empty, exit 0

Previous exact `6d464ea86a11bceea796ba44ddd3c528085e2966`, `4730b3c7662b97d1f5b6450a9b23602b77ac8260`, `66dcbf16974a8d9c860566e2fe915d17f9011ac0`, `20ad45067eb6f8180e4ec45c89cc69a15a4368de`, and `f3661c8e87bd8957d290c2a9959e2f9ad127c59c` refs and receipts preserved. Fresh independent review of exact successor required. Run 46940207284 terminal FAIL by metadata; complete independent terminal audit pending. Hosted requalification, supplemental consumer and D19 remain HOLD. No heavyweight compiler build, installation, push, dispatch or PR performed.
