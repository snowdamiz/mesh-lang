# M17 diagnostic scanner: complete literal macro syntax (source-only)

Parent `ca3fc0cf063de63a999bf2b3d762814c6ac90a29`, tree `9d42fddb05c4c87ff60e03e8e40a3fe33b140600`, local branch `qualification/m17-contextual-scanner-literal-syntax-ca3fc0cf`. Independent review `m17-scanner-expression-lists-ca3fc0cf-independent-review` confirmed all ordinary expression/closure controls and earlier corrections but demonstrated a remaining baseline regression for complete literal macro array, tuple, call and block expressions. The prior literal macro index only parsed whole item sequences.

The existing literal syntax index now accepts a full-input Syn File, Expr or Block::parse_within statement sequence in a macro group. These are complete grammar parses, not expression-first prefix guesses at a comma. They feed the exact same context/extent visitors and original token walk. If none parses, inspect nested complete groups; the existing raw fallback remains, with unresolved ambiguous partial template grammar failing closed. This is not a macro expander, and does not infer a grammar for arbitrary opaque macro input fragments. No source, attribute or macro token group is silently suppressed.

Only test scanner + receipt change. No dependency, compiler production/admission, proof/law/pin, Bind or workflow delta. All existing cfg predicates, detector and emitter/witness assertions, old/new tests and prior refs/receipts remain unchanged (6d464ea8, 4730b3c7, 66dcbf16, 20ad4506, f3661c8e, ca3fc0cf).

## Actual local evidence

Existing Rust/Cargo 1.100.0 arm64, locked Syn 2.0.114/proc-macro2 1.0.106. New tests:

- `cfg_test_literal_macro_expressions_preserve_adjacent_entries`: complete literal array, tuple, call, nested block and statement-sequence macro bodies, exact test/production code set and adjacent live controls. This is the actual failure reviewed on `ca3fc0cf`.
- `cfg_test_partial_macro_field_template_is_not_guessed`: incomplete metavariable-containing field fragment must keep an explicit scanner context error rather than guess a grammar or silently skip it.

| Actual command | Observed result |
| --- | --- |
| `cargo test --offline --locked -p mesh-diagnostics --test emitters cfg_test_` with exact parent scanner + final tests | exit 101, **1 failed**, 15 passed, 4 filtered; complete literal macro regression emits expected scanner-context error, partial-template control passes |
| `cargo test --offline --locked -p mesh-diagnostics` corrected scanner | exit 0, **73 passed**, no failed/ignored (26+1+9+20+17) |
| Emitter suite in actual package | **20/20**, real emitter/witness gates, library print, out-of-line modules and all 16 grammar controls |
| `cargo fmt --all -- --check` | exit 0, full workspace |
| `git diff --check` | pass |

Exact retained sources and logs under `target/m17-contextual-scanner-literal-syntax-receipt/`:

- `emitters-before.rs`: `c7cfb6b07e1d357e6397156d2efdde318d2df3b8456dc8c522ef1b58ce4ae3b6` (verified exact parent scanner + final new tests)
- `emitters-final.rs`: `9a0067ffb72c8edb92737943adc68ceed3e0e724c195a71bd43a5594a22d46d2` (candidate scanner)
- `failure-before.log`: `9f98db95f65c11e983cdb67bbf041166875ece47af30105a4117eb0291907964`, exit 101
- `diagnostics-full.log`: `c004a12273cdf7612d00db0068b8a4e3be7cabf495c1a23401fcff4f79a51e5b`, exit 0
- `format.log`: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` (empty), exit 0

Fresh independent review of exact successor required. Run 46940207284 was terminal FAIL by coordinator metadata; complete independent terminal audit remains pending. Hosted requalification, supplemental consumer, broad assess and D19 remain HOLD. No heavyweight compiler build/install, push, dispatch, PR or production actions performed.
