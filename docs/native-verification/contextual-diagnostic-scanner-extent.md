# M17 diagnostic scanner: retain exact attributed syntax extents (source-only)

## Source and review binding

Parent `20ad45067eb6f8180e4ec45c89cc69a15a4368de`, tree `689779fa3d46a8bb7d8074c5eb884dc6e1c50b0e`. Local branch `qualification/m17-contextual-scanner-extent-20ad4506`. Fresh independent review of that parent confirmed the generic declared field fix, retained gate assertions, and actual receipts, but failed for concrete function/method parameters and struct-pattern fields that the AST index did not cover. Literal macro-generated struct/enum fields were also noted as a fail-closed limitation. Parent review task `m17-scanner-context-20ad4506-independent-review`.

This successor uses the *extent* of an actual attributed syntax node, rather than parsing a second prefix from the attribute onward. The locked Syn AST supplies the end location of its complete list entry; the original token walker requires an exact matching original token boundary in the same group and recursively visits that entry as test-only. This retains every following sibling, including those after generic commas or the final generic parameter before `>`. Missing boundaries and conflicting extents error. Function parameters, struct-pattern fields, and related concrete signature/generic list entries now use the same rule as arms, variants, declared fields and expression initializer fields. Complete literal item sequences inside macro groups can supply concrete AST context too (no macro expansion); incomplete/opaque templates remain on the existing ordinary-item/statement/explicit-arm fallback, without ambiguous field grammar or silent suppression. No claim of full macro expansion support.

Scanner test source only, with no further dependency changes. Existing tests, diagnostic detection, module discovery, cfg predicate, production code and emitter/witness gate assertions are preserved. No workflow/policy, compiler production/admission, law, proof or pin change. Prior refs `6d464ea86a11bceea796ba44ddd3c528085e2966`, `4730b3c7662b97d1f5b6450a9b23602b77ac8260`, `66dcbf16974a8d9c860566e2fe915d17f9011ac0` and `20ad45067eb6f8180e4ec45c89cc69a15a4368de` and their receipts are retained.

## Actual local evidence

Existing Rust/Cargo 1.100.0 arm64; locked Syn 2.0.114 and proc-macro2 1.0.106. Four new tests parse valid fixture syntax with Syn and assert exact test/production code sets from the real scanner:

- `cfg_test_function_parameters_preserve_adjacent_parameters` (free and method parameters, generic type comma and arrays).
- `cfg_test_struct_pattern_fields_preserve_adjacent_patterns` (alternative pattern, shorthand field and neighboring arm body).
- `cfg_test_type_parameters_and_bare_function_parameters` (generic defaults, outer angle boundary and bare function signature).
- `cfg_test_literal_macro_item_fields_preserve_adjacent_fields` (complete literal struct/enum in a macro body, including a generic type).

| Actual command | Observed result |
| --- | --- |
| `cargo test --offline --locked -p mesh-diagnostics --test emitters cfg_test_` with exact parent scanner plus final new controls | exit 101; **4 failed**, 8 passed, 4 filtered; all four fail with the expected syntactic-context scanner error |
| `cargo test --offline --locked -p mesh-diagnostics` corrected scanner | exit 0; **69 passed**, 0 failed/ignored (26 unit, 1 artifacts, 9 catalog, 16 emitters, 17 render) |
| Emitter suite in the actual full package | 16/16, including both real emitter/witness gates, library print, out-of-line test module and all 12 grammar controls |
| `cargo fmt --all -- --check` | exit 0, full workspace |
| `git diff --check` | passes |

Exact retained source and actual logs in `target/m17-contextual-scanner-extent-receipt/`:

- `emitters-before.rs` (verified exact parent scanner concatenated with final controls): `2933c544ddc1f6dae60ff38c823096a8c3de8605fc4453bea00195091d158be5`
- `emitters-final.rs` (candidate source): `a35ce2a7252b66bc0b3acd8ca7825848bc33ca5f515b2f07c772ce9f64d02ed2`
- `failure-before.log`: `6517792c883b35bcb84793a6f7d68961731caa409d59ac08f8ae6af7da39171e`, exit 101
- `diagnostics-full.log`: `0323628332204792068062b6fd668e8e1802b46a0a5203abc83ec82c80f6b3bf`, exit 0
- `format.log`: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` (empty output), exit 0

Fresh independent review of exact successor required. Authoritative run 46940207284 terminal FAIL by coordinator metadata; complete independent terminal audit pending. No rerun, heavyweight compiler build, installation, push, dispatch, PR or Bind changes. Preservation supplement/consumer and D19 remain HOLD.
