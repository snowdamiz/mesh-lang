# M17 diagnostic scanner: choose grammar from actual syntax (source-only)

## Identity and root finding

Parent `66dcbf16974a8d9c860566e2fe915d17f9011ac0`, tree `0dd1e8b8452d0ea207c2be6b52d5503c382ab5c4`; separate local branch `qualification/m17-contextual-scanner-context-66dcbf16`. Reviewed upstream contextual source `6d464ea86a11bceea796ba44ddd3c528085e2966` and preservation-plan ref `4730b3c7662b97d1f5b6450a9b23602b77ac8260` remain unchanged, as does the failed parent's ref and receipt.

Fresh independent parent review FAIL (coordinator-supplied): valid declared generic field `#[cfg(test)] only: Pair<u8, [u8; Code::Test as usize]>, after: [u8; Code::Live as usize]` in both struct and named enum variant. Locked Syn 2.0.114 FieldValue parses a prefix as a comparison expression ending at the generic comma; the old alternative ordering labels the remaining Code::Test as production. Swapping ambiguous parser priority is not a grammar fix.

The correction records the enclosing syntactic node kind of each relevant attribute (named/unnamed Field, FieldValue, Arm, Variant) by the exact source pound-token span, from a Syn File AST. The existing token walk selects only that node's grammar to split the attributed prefix. The member-boundary check is now a validation of the chosen grammar's complete prefix, not a heuristic for choosing type versus expression. Unindexed contexts retain Item/Stmt and explicit fat-arrow Arm recognition; no guessing an ambiguous field/variant grammar in opaque macro fragments. Unknown contexts fail closed; no source file, attribute block or unparsed macro is silently dropped. The raw token walk still visits opaque macro tokens and all production/test references, retaining the existing cfg-test predicate, module discovery, print/emitter/witness recognition and assertions. Parse the AST context index only for files containing an actual recognized outer test-only attribute (exact token predicate); reuse that index in both module discovery and final walk. Every file is still scanned.

Only diagnostic test code and the already locked Syn dev dependency's `visit` feature change, no new package or Cargo.lock delta. No changes to production compiler, evaluator, proof/admission/refusal paths, law, workflow or policy. All prior grammar regression test bodies, code_variant/print_site recognition and cfg predicate bytes retained; original gate callbacks only receive/reuse the parsed context and are formatted, assertions unchanged.

Prior authoritative run 46940207284 now terminal FAIL only workspace by coordinator metadata; complete independent audit pending. Do not interpret prior named compiler/core controls or these local tests as a new hosted qualification. Wait for independent terminal audit and fresh exact source review; no rerun authorized. Existing preservation plan remains tied to its prior exact reviewed source and consumer HOLD while shared nested relay work proceeds.

## Exact actual local tests

Installed Rust/Cargo 1.100.0 arm64 with locked Syn 2.0.114, offline. The finalized tests first parse each syntactically valid Rust fixture with Syn and call the actual token scanner, checking exact test vs production Code variant sets.

- `cfg_test_generic_struct_field_owns_entire_declared_type`: actual review counterexample, generic type comma and nested array with test marker; before/adjacent live markers retained.
- `cfg_test_generic_enum_field_owns_entire_declared_type`: same counterexample in a named variant, with neighboring live field and variant.
- `cfg_test_comparison_initializer_uses_expression_grammar`: actual less-than comparison field initializer and adjacent live greater-than comparison/last field.
- `cfg_test_opaque_macro_tokens_remain_visible`: ordinary test-only item inside opaque macro body while adjacent production tokens remain visible.

Exact before run: prior scanner and prior Cargo manifest plus the finalized new regression block, restored exact final source afterward. Both generic-field controls fail in the intended way (extra Test in production set), not parser panic; other six filtered controls pass. The final actual full scanner gate and diagnostics package pass.

| Command | Observed |
| --- | --- |
| `cargo test --offline --locked -p mesh-diagnostics --test emitters cfg_test_`, exact old scanner + final controls | exit 101, 6 passed / **2 failed** / 4 filtered; extra Test in production for both generic declarations |
| `cargo test --offline --locked -p mesh-diagnostics`, corrected scanner + dev feature | exit 0; **65 passed**, zero failed/ignored (26 unit, 1 artifacts, 9 catalog, 12 emitters, 17 render, 0 doc tests) |
| Corrected emitter suite within package run | **12/12**, real emitter/witness, library print, original out-of-line and all eight grammar/opaque controls; actual source scanner |
| `cargo fmt --all -- --check` | exit 0 full workspace formatting |
| `git diff --check` | passed |

Exact retained source/actual receipt hashes under `target/m17-contextual-scanner-context-receipt/`:

- emitters-before.rs: `eae06462c993b9fd5a3681fb1fbe019f9cc4158d08eb7959b40a26ad482847f4`
- emitters-final.rs / committed scanner: `ecc2c8e090b99fdd10eedbd41665b8637d7f9520c2e5ace4617943c29a4fa22a`
- Cargo-before.toml: `77c7641f3878e538448f83f4f901b4d6ab1c2ae0958ed4105f31fe9db4a3a8fb`
- Cargo-final.toml / committed manifest: `91d6c3acaeb4355fca77ce84b70196efc4eae239ff12fcedd1956d27140dc0c7`
- failure-before-exact.log: `ef126171b818d830aa5561afe428c47ea8690aabd11cfba59cd6f9ba1be1bcb4`, exit file 101
- diagnostics-full.log: `6f84733ce7fee7539adb0c32951922d839f6161754c2fddfce7910f35ec7a055`, exit file 0
- format.log: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` (empty output), exit file 0

No heavyweight compiler build/install, actual hosted run, push, dispatch, PR, Bind changes, production/admission changes or queue slot consumed. Fresh independent review required; the complete authority terminal audit and requalification remain HOLD.
