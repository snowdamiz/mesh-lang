# Native verification replay, integration and release design (M5–M7)

**Status:** research and proposed contract; no checker implementation, test
receipt, independent review or release qualification is supplied by this
note. Source audit at `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`.
Companion to [the native verification plan](../native-verification-plan.md),
particularly §§4.4, 5 (M5–M7), 6 and 9. M1's typed model and M2–M4's evidence
and semantics are prerequisites, not functionality delivered here.

## 1. Existing integration points and migration risks

| Path | Observed contract / gap |
| --- | --- |
| [`meshc/src/main.rs`](../../compiler/meshc/src/main.rs), `Commands::Verify`, `verify::run` | `verify [dir]` (default `.`); `--list`, `--preserve`, `--emit-proof`, `--verdict`; last three conflict with list. Global JSON reporting. No native replay command or backend selection. |
| [`verify.rs`](../../compiler/meshc/src/verify.rs), `verify_laws`, `prove` | Checks project, discovers sidecars, binds checked definitions, inventories embedded and sidecar logic, lowers checked modules; proof-bearing result laws call `verify_proof`, others call `verify_solver::check` directly. Scalar path does not receive proof export/verdict settings. Named theorems are currently checked as a batch; failure marks every theorem in that batch unverified. |
| `verify.rs`, `Target`, `InventoryEntry`, `digest`, `read_baseline`, `compare` | Schema v1 lists package/module/function/arity/signature, access, requirement digest, locations. Law digest = SHA-256 over `mesh-law-v1\0`, serialized target/access and non-trivia CST structure and tokens of the expected function. Baseline validation requires current schema, nonempty unique targets and hex digests. Preservation compares old targets/digests, allows additions, not removals/changes. It is **not** an implementation identity. |
| [`verify_logic.rs`](../../compiler/meshc/src/verify_logic.rs), `inventory`, `requirement_digest`, `verify` | Theorem inventory uses `<logic>`, theorem name, arity and `Prop`. `mesh-logic-specification-v1\0` digest includes transitive referenced specifications and concrete import requirements (not checked implementation bodies, proofs or locations). The model handles nominal declarations, import binding, generic templates and concrete specialization checks before rendering. Proof dependencies are also ordered for checking. |
| [`verify_proof.rs`](../../compiler/meshc/src/verify_proof.rs), `check_artifact`, `save_proof`, `check_kernel`, `check_export` | Successful Lean check (`--trust=0`, no axioms except `propext`) precedes emission of `Proof_<sha256 of bytes>.lean`. Verdict generates `.olean` in temp storage, checks export metadata (format 3.1.0, Lean 4.36.0, commit `611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9`) and required theorem names, invokes ConLeche `--verified --jobs=1` and emits separately content-addressed `.ndjson`. No manifest pairing outputs or tying theorem symbols to inventory entries/current program. Files use tempfile + `persist_noclobber`; identical existing regular files accepted, differing ones rejected. These are checks of generated Lean definitions, not the entire compiler or native runtime. |
| [`verify_solver.rs`](../../compiler/meshc/src/verify_solver.rs), `Verdict`, `check`; [`verify_process.rs`](../../compiler/meshc/src/verify_process.rs) | Pinned Z3 4.15.7; Bool/signed 64-bit scalar obligations; JSON statuses `verified`, `falsified` (inputs, expected, actual), `unverified` (reason). External process time/output limits. Successful scalar result has no exported native certificate. |
| `verify.rs`, `lower_for_build`; `main.rs`, `prepare_project_build`; [`test_runner.rs`](../../compiler/meshc/src/test_runner.rs), `run_tests` | Checks embedded logic on the same checked modules before native compilation (test runner calls build). Does not check standalone sidecars. Ordinary projects without proof obligations/values use ordinary lowering. Proof evidence is erased, not inferred from receipt files. Preserve this distinction for all executable and library build paths. |
| [`e2e_laws.rs`](../../compiler/meshc/tests/e2e_laws.rs) | Existing checks cover preservation, binding, scalar witnesses, explicit proof emission, re-emission/collision, independent verdict, checked generics/indexed evidence and native output. Many positive scalar cases return early without available Z3; many positive proof cases return early without `MESH_VERIFY_LEAN`. Some tests explicitly expect missing external checker errors. An apparently green run without tools is NOT evidence of parity. Split native and reference cases rather than exempting native tests. |

Current [`laws and proofs` guide](../../website/docs/docs/laws-and-proofs/index.md)
explicitly says that `--verdict` independently rechecks Mesh-authored proof
exports, while automatic laws continue using Z3. Do not retroactively claim
all obligations already receive an independent verdict. Existing detached
ConLeche replay establishes a fact about exported declarations, not that
those declarations are from the current checkout. Native replay must make
that difference visible.

## 2. M5: versioned replay contract

### 2.1 Separate identities, not one overloaded digest

Keep inventory v1 unchanged through the transition. It represents the
requirement a maintainer intends to preserve across implementation and
proof refactors, not a receipt that the implementation has been verified.
Keep the trusted inventory outside the candidate's generated artifact set
and obtain it from the trusted compiler/source revision. Do not silently
update it on export, replay, or format migration.

Proposed identity layers (all digest domains distinct, versioned and
specified with golden vectors before implementation):

- **Requirement key:** structured existing v1 target + access +
  `requirement_digest`, not a display string or a theorem's short name. For
  named theorems, also bind the checked proposition identity below. Maintain
  the v1 hashing algorithms exactly; changing any requires explicit inventory
  version/migration policy. A successful preservation comparison is only a
  requirement-retention result.
- **Checked declaration key:** canonical package identity, module identity,
  declaration kind/name, checked structural parameter/result type, generic
  parameters/substitutions (including indices), constructor/type owner and
  resolved binding. Record the actual checked lowering/specialization, not a
  guessed mangled symbol, parser node offset, registry slot or module graph
  ordinal. Canonical references must distinguish equivalent-looking nominal
  types from different owners. Include resolved imported package identities
  when relevant, not untrusted aliases. Preserve the current package-name
  fallback for manifestless projects (root basename); copying to another
  basename is not the same requirement unless identity is explicitly
  equivalent. Use manifest-named projects for moved-checkout tests.
- **Definition/environment digest:** hash the exact typed admitted definitions
  (including bodies, types, constructor signatures, termination discipline,
  specialization/template relation, primitive semantics and checked import
  bindings) in the full transitive dependency closure needed by the
  obligation and evidence. Include expected and actual bodies and helpers,
  logic definitions, admitted axioms/primitives, and earlier checked theorem
  propositions and evidence when used. Resolve reference keys before hashing;
  represent recursive groups structurally, not via impossible self-referential
  hashes. Reject unresolved, ambiguous, duplicate, cyclic (outside approved
  recursion groups) or out-of-scope references. Check group membership and
  ordering as part of the calculus. Recompute from the checked project, never
  trust environment declared by the artifact alone.
- **Obligation digest:** domain-separated hash of requirement key, model and
  semantic versions, environment identity and exact canonical typed
  proposition (including universals, assumptions and typed actual/expected
  call arguments). A theorem about one specialization, a different
  definition with the same signature, or a scalar law at another bit width
  cannot substitute. A change to any admitted implementation dependency
  invalidates the affected replay even if the old requirement digest is
  unchanged and the new implementation still satisfies the law.
- **Evidence/artifact digest:** hash canonical bytes including versioned
  certificate or proof term, obligation identity, and producer information.
  Do not use a `verified` boolean or a matching digest as evidence of
  validity. Changing only a proof script can retain the same obligation;
  changing the checked proof changes the evidence hash. Fresh verification
  must check the current script (never use an old valid artifact to excuse
  an invalid current proof). Project-bound replay can validate saved evidence
  for the current obligation, but report that separately from current-script
  verification. The replay check recomputes the obligation and checks the
  supplied evidence; if freshness of the script itself is requested, compare
  regenerated evidence (or separately recorded proof-source fingerprint).

The identity is exact for admitted semantics, not a claim of byte-identical
source trees. Unrelated source changes, law-file moves, trivia and diagnostics
must not affect semantic identities when checked meanings/bindings do not
change. Different optimization output, compiler revisions, dependency
resolution or target configuration that changes admitted semantics must
produce a different model or be rejected. Record a separate release/source
provenance receipt (Git revision, archive hash, compiler hash, target) when
byte-level shipping identity matters. No hash proves model extraction sound.

### 2.2 Wire format and transaction

Recommend a new, clearly distinguished native extension such as
`.mesh-proof.json`, not `.lean` or `.ndjson`. Use a restricted canonical UTF-8
JSON profile initially (or a separately specified binary format if M1 chooses
one); do not serialize Rust memory layouts or rely on unordered-map iteration.
A concrete logical schema proposal, to be reconciled with the M1/M4 types:

| Component | Required content |
| --- | --- |
| Header | format tag `mesh-native-replay`, `artifact_version: 1`, `model_version`, `semantics_version`, `evidence_version`, evidence kind; explicit hash algorithm/profile. |
| Producer | Mesh/compiler and checker version and build revision; this is provenance, not evidence of trust. |
| Obligations | Nonempty, sorted unique requirement keys; each maps to declared typed proposition/definition references and obligation digest. Support individual scalar/result-law artifacts and batch named-theorem artifacts with explicit per-theorem mapping. |
| Environment | Canonical typed definitions and dependencies; exact declaration identities; primitive rules/assumptions by version; explicit dependency closure. No implicit trusted theorems from an external file. |
| Evidence | Exact typed proof term DAG or scalar positive certificate with checker-reviewed rule set; optional separately typed concrete disagreement witness (never a positive receipt). A witness must be evaluated independently against both sides. |
| Diagnostics | Optional relative paths/spans, never part of semantic binding. No absolute paths or implicit file loads. Keep diagnostics in a separate sidecar if byte-identical canonical replay is required. |

Define canonical ordering (UTF-8 byte order for keys, stable declaration keys
for sets, significant ordered arguments/binders preserved), canonical local
binder IDs, explicit discriminants, and a lossless fixed-width encoding for
machine integers (e.g. exactly 16 lower-case hexadecimal digits for 64-bit
patterns; signed interpretation in the semantics). Nat remains distinct;
large naturals use a canonical bounded representation. Avoid binary floats,
locale, wall clock, host paths, native endianness and platform-dependent
integer sizes. Specify string escaping and no Unicode normalization of
language identifiers unless language binding itself requires it. Hash canonical
bytes with domain tags and unambiguous length framing. Keep canonical semantic
payload byte-identical across compatible platforms; if producer metadata is
different, compare semantic/obligation and evidence bytes separately from
whole-file hashes. Reject unknown required fields/tags, duplicates,
noncanonical values, trailing input, version mismatches, and missing fields;
optional extensions may not affect semantics. Size/depth/node/step limits
apply before and during decoding/checking; validation of DAG references and
normalization consume bounded deterministic fuel. Timeout, unsupported version,
resource exhaustion or I/O error all yield unverified, never cached success.

Export only after validation by the requested checker(s). Preserve the
legacy content-addressed no-clobber behavior. Use one canonical artifact per
batch and an optional versioned export index, mapping each discovered required
entry to artifact digest and checked declaration key; do not publish the index
as complete until every requested obligation is checked, preservation passes,
and all writes have succeeded. Index coverage must exactly match the current
inventory, independently of filesystem contents. Failed/mixed runs may leave
already checked individual files, as today, but cannot produce a fresh complete
project receipt. Prefer a fresh directory for each release run; never select
an arbitrary `Proof_*` from a previous export. Old content-addressed artifacts
are not automatically deleted or trusted. Keep legacy `.lean` / `.ndjson`
exports available through explicit reference selection; optional pairing in an
index should include format, exact obligation correspondence and both hashes.
An NDJSON hash alone does not bind it to a specific Lean file or Mesh project.

### 2.3 Replay API and CLI design (proposed, not current syntax)

Use one minimal checker library with no LLVM/project/runtime dependencies
for detached replay; place it behind a small `meshc replay` entry point for
installed users, with optional standalone checker binary for reviewers. The
standalone tool should depend only on the typed model decoder and checking
rules, not compiler extraction or search. Linking it into `meshc` avoids
requiring an extra shipped executable unless independent assurance requires
one. Preserve ordinary `verify` grammar and list conflicts.

```sh
# Proposed, during the opt-in preview:
meshc verify . --backend native --json --emit-proof .proof-artifacts
meshc verify . --backend reference --verdict --emit-proof .reference-artifacts
meshc replay .proof-artifacts/Proof_<hash>.mesh-proof.json --json
meshc replay .proof-artifacts/index.mesh-proof.json --project . --json
meshc replay .proof-artifacts/index.mesh-proof.json --project . --preserve /trusted/base-laws.json --json
```

(The `<hash>` is a placeholder, not literal shell syntax.) Detached replay
checks the stated obligation in the artifact's environment. It reports
`project_match: not_checked`, even on success. A project-bound replay invokes
the same discovery, frontend, binding, lowering and typed extraction as
verification, then compares regenerated canonical identities before checking
supplied evidence. A single-artifact replay may report only its explicitly
requested subset; project completeness requires the indexed exact set (no
missing, duplicate, unrelated or extra claims), and preservation when
requested. `--preserve` without a project is an argument error. Never feed a
replay receipt into the embedded build gate as trusted evidence. No replay
mode silently re-runs proof search to repair an invalid artifact or silently
falls back to another backend. In a fresh `verify`, always actually check
current evidence, even if files with matching names exist.

Extend the JSON verification report additively (inventory schema stays 1):
keep existing target/access/digest/location, `proof_location`, status,
`unsupported_at`, `reason`, witness fields and `preservation` semantics. List
must still have no verdict/status and run no solver/checker. Add explicit
per-obligation backend, checker version, obligation digest, artifact reference
and assurance result to non-list verification; use a separate versioned replay
report schema (not accepted as an inventory). Diagnostics go to stderr and
machine-readable report to stdout. Parse and validation failures may precede a
report as today; all requested failed or missing checks and preservation
failures return nonzero. Reserve existing V0302 for replay mismatch and V0301
for rejected proof where applicable, V0002 for unverified and V0203 for
exhaustion (repairs updated for chosen backend). Do not disguise new failures
as accepted statuses.

### 2.4 Verdict and independence policy

A checked native certificate is necessary for normal scalar acceptance; a
native proof elaborator must likewise submit proof terms for kernel checking.
These checks can be separate from search/elaboration without constituting a
second checker. Recommend the following distinction in CLI help and JSON:

| Assurance evidence | Claim allowed |
| --- | --- |
| Native accepted | Native checker accepted this exact modeled obligation. |
| Native replayed | Same checker accepted the exported evidence again. No independent verdict, even if invoked by a different CLI, binary, process or machine. |
| Independent accepted | A separately implemented checker checked the same modeled proposition and definitions (or a faithful independently specified translation), with evidence of exact identity mapping and acceptance. Identify implementation, version, assumptions, scope and result. |
| Formal assurance | Cite the proven calculus theorem and reviewed executable/model-translation correspondence, proof-assistant/version and revision; state what remains trusted. Neither reference parity nor proof of a calculus alone establishes correctness of the shipping Rust implementation. |

`--verdict` must retain the existing stronger proof-recheck contract; do not
repurpose it to mean native self-replay. While independent native support is
unqualified, require the existing pinned Lean/ConLeche path for an explicit
native proof verdict (native acceptance **and** independent reference
acceptance of the exact obligation), or reject with a clearly actionable
unverified result if the requested independent coverage is unavailable.
Production reference-only selection retains today's behavior, including
scalar Z3 scope. For native scalar-only/mixed projects, normal checked
certificate validation and Z3 differential results must be labeled as such;
Z3 deciding the same law is independent semantic comparison, not checking
native certificate correctness. Specify which obligations received which
assurance; do not mark a project-wide independent verdict when any requested
obligation lacks it. At final self-contained rollout, require a bundled
independent mechanism for documented `--verdict` coverage (e.g. an independent
checker of versioned evidence, or the portable independently justified
kernel described in the parent plan, with explicit coverage/correspondence).
Do not claim an offline independent verdict until qualified. Keep independent
comparisons over exact identities rather than comparing display names or counts
of exported declarations; include rejection, disagreement and missing-tool
paths. No fallback from stronger to weaker assurance on failure.

## 3. Required integration checks (M5/M6)

Extend the existing e2e suite and add focused decoder/kernel integration
checks. These are proposed tests, not results. Record expected exit status,
per-obligation status/digests, diagnostic code/location and whether the
requested assurance was actually exercised in a machine-readable manifest.

| Case | Required assertion |
| --- | --- |
| Canonical vectors | Golden bytes/hashes for each rule/term and model version; integer min/max, `-1`, `0`, overflow, Nat vs Int; repeated process invocations/insertion order, independent builds and OS/architecture produce identical semantic bytes. Canonical identities insensitive to registry/allocation order. |
| Round trip | Emit on successful scalar law, explicit equality/induction proof and multi-theorem logic program. Detached replay checks evidence without project, explicitly not project-bound. Bound replay checks regenerated model and all indexed obligations. Regenerate and compare semantic bytes in a second clone. |
| Definition freshness | Keep law fixed but mutate actual body, helper, transitive import, type owner, checked generic/index specialization or termination-relevant definition. Preserve can remain true; old bound replay fails even when old detached replay succeeds or the new implementation remains equivalent. Reverify new implementation and emit new identity. |
| Requirement freshness | Modify expected expression, named theorem statement or transitive logic spec; remove/rename/hide law, switch access, redirect imported target. Existing baseline must reject. A freshly generated valid artifact for the different requirement remains insufficient to satisfy the old baseline. |
| Stable refactors | Move sidecar files, change comments/whitespace, relocate a manifest-named checkout, reorder unrelated modules; list requirement keys stable. Obligation identity stable only where extracted model is unchanged. Test manifestless rename separately. New laws require fresh checking and full index coverage. |
| Evidence freshness | Change a proof script to an invalid script without changing proposition; fresh verify/build/test fail despite an old valid receipt nearby. A different valid proof can preserve law and obligation while changing evidence. |
| Artifact validation | Truncated or malformed document, duplicate fields/IDs/targets, unknown version/model/semantics/rule, missing theorem/dependency or incorrect typed operand/reference, extra unrelated entries, inconsistent digest, wrong proposition, wrong constructor owner, incomplete proof/certificate, inadmissible primitive assumption. Use deliberately incorrect evidence whose outer hash is recomputed: rejection must come from semantic checking, not only checksum validation. |
| Index and output | Mixed valid/invalid requirements (including named-theorem batches), empty discovery, failed preservation, write failure, stale index, partial emission, duplicate or wrong member mapping. No success for incomplete project coverage. Repeated identical export preserves existing file; differing contents at expected filename fail without clobber. Replaying missing members fails regardless of earlier successful receipts. |
| Resource accounting | Zero/small deterministic fuel and bounded oversized/deep input, independent-checker timeout, output/write failure. Nonzero/unverified, with no silently skipped obligation. Record measured default budgets against M0 baseline; no search during native replay. |
| JSON and diagnostics | Existing `--list --json`, preservation reports, witness Int/Bool fields, missing/unsupported source ranges, parser/binding/lowering failures and CLI-conflict errors remain usable. List exits nonzero when inventory empty. Test no stdout contamination by logs and no solver activity in list. |
| Assurance distinction | Check reference `.lean` and `.ndjson` emissions continue; compare typed proposition-to-export correspondence, including multiple theorem symbols with similar names. Assert native and same-checker replay never report independent acceptance. Missing/unsupported independent checker, independent rejection or disagreement makes an independent request fail. Check mixed scalar/proof reporting and per-backend provenance. |

Use existing test names as review anchors rather than building a second
parallel corpus:

- `list_binds_the_same_requirement_under_default_custom_and_overlapping_roots`,
  `rejects_malformed_roots_and_does_not_follow_symlinks`,
  `preserve_accepts_moves_and_detects_mutation_deletion_redirection_and_hidden_laws`,
  `authorized_429_requirement_change_fails_old_policy_then_verifies_the_update`:
  run list without external tools, trusted baseline from an earlier compiler,
  then matrix of preserve, export, replay and mutated targets.
- `proves_retry_and_replays_the_capped_counterexample_on_the_native_program`,
  `proves_an_integer_result_and_replays_its_signed_counterexample`: native
  scalar positive certificates plus checked falsified inputs, compare with
  native output and Z3 in reference CI; a falsified run remains nonzero and
  does not emit a positive proof. Include Bool branch and signed-limit cases.
- `checks_a_mesh_induction_proof_against_the_compiled_recursive_list_function`,
  `checks_generic_induction_quantified_propositions_and_reuses_a_lemma_across_files`,
  `replays_indexed_data_dependent_pairs_and_impossible_propositions`,
  `verifies_native_generic_trees_at_distinct_types_and_parametrically`:
  emit/replay each supported proof shape; compare exact checked binding,
  including dependency ordering and source diagnostics. Keep legacy artifact
  collision and Lean/ConLeche checks in the reference lane.
- `ordinary_builds_check_proofs_declared_in_mesh_source`,
  `imported_theorem_evidence_is_checked_before_native_execution`,
  `applies_a_checked_theorem_to_static_indices_and_native_proof_arguments`,
  `proves_compiled_vector_head_and_copy_for_all_element_types_and_lengths`:
  clean installed build/test, proof erased, accepted executable runs and
  prints expected output; rejected embedded proof prevents both build and
  test execution. Test each build artifact variant that admits proofs and
  verify ordinary no-proof projects still compile/run without proof search.
  Sidecar-only false law should fail `verify` but not introduce an implicit
  sidecar gate in build/test. Neither `--list` nor ordinary `check` is proof
  acceptance.
- `proves_that_compiled_sort_returns_an_ordered_permutation`: ten named
  requirements verified, including `sort_ordered_permutation`, preserve against
  trusted baseline, native output byte-for-byte matches fixture
  `native.expected`; reversing `value <= head` must fail despite preserved
  requirements. Replay must fail if even one theorem is missing from batch.
- `unverified_cases_report_unsupported_operations_and_solver_failures`,
  `unverified_ranges_use_the_helper_and_law_source_files`: preserve V-code and
  precise location behavior; assert missing external binary failures only for
  explicit reference paths, not native normal verification. Native budget
  exhaustion tested without a clock-sensitive external process.

### M6 routing / CI transition

1. Opt-in native backend while legacy acceptance remains default; explicit
   reference selector for reproducible differential tools. `--list` is
   backend-independent; build/test must select backend consistently with
   verify when previewing embedded evidence. Prefer explicit documented
   selector on all proof-checking CLI paths over a hidden default change.
   Thread checked settings through `prepare_project_build` / `lower_for_build`
   and `test_runner` without changing ordinary lowering. Audit
   `plaintext-report`, which also calls `prepare_project_build`.
2. Compare the existing pinned checker corpus, witness/model vs compiled
   semantics, acceptance and expected rejections, diagnostics and measured
   performance against M0. Never silently fall back, even for unsupported or
   budget-limited native obligations; instead report unverified. All expected
   cases must run (counts and outcomes, not just aggregate green).
3. Flip normal verification and embedded build/test only after M2–M5 gates
   and independent review are met; enable default native replay, keep an
   explicit reference path. Clarify whether native `--verdict` is available
   for each obligation kind until the offline independent mechanism is ready.
4. Move `MESH_VERIFY_Z3` and `MESH_VERIFY_LEAN` to reference-only settings.
   Normal native verification must not probe them even if set to missing
   paths. Document the change/deprecation period; native timeout semantics
   should have a clearly defined portable deterministic work budget, with
   `MESH_VERIFY_TIMEOUT_MS` either a documented outer deadline or retained
   reference-only (do not silently reinterpret milliseconds as fuel). Test
   invalid settings and zero budget for each applicable mode.
5. Update [`authoritative-verification.yml`](../../.github/workflows/authoritative-verification.yml):
   current Linux core job installs pinned checksum-checked Z3 and Lean,
   including `leanexport`/`con-leche`, before running tests. Split normal
   core/native e2e gates from separately named reference/formal-assurance
   gates with these pinned tools. Native tests must not depend on optional
   tool availability; reference lane must fail if a required tool is absent,
   not return early as present tests can do. Keep reference evaluation in
   maintainer CI and require relevant assurance on release revisions.
6. Strengthen its `Preserve trusted policy laws` step, currently on PRs with
   changes under the laws and sort fixture trees: archives `BASE_SHA`, builds
   trusted base compiler, lists old inventory and uses **base compiler for
   candidate verification too** (verdict for sort). Retain that trusted
   compatibility check when applicable, and add the *shipping candidate*
   compiler verifying/replaying candidate with the same base inventory.
   Include verifier/model/replay/packaging changes in trigger scope even if
   fixture files are unchanged; do not substitute candidate-generated
   inventories or drop the existing baseline constraint. For releases, bind
   a trusted inventory revision explicitly.
7. Keep full authoritative workspace checks (the workflow's crate tests,
   runtime tests, workspace build, e2e binaries, docs/tooling checks, etc.)
   in addition to focused verification tests. Illustrative local commands
   once implemented, on this chat's cloud setup:

   ```sh
   t3 fork-exec -- cargo test --locked -p meshc --bin meshc --test e2e_laws -- --test-threads=2
   t3 fork-exec -- cargo test --locked -p meshc --bin meshc verify_solver::tests::pinned_z3 -- --ignored
   t3 fork-exec -- cargo build --workspace --locked
   ```

   Second command belongs in a configured reference lane; add new native
   core/decoder/e2e targets to the existing authoritative gate. These are
   not a substitute for that workflow or its non-verifier checks. Check
   [`scripts/ci-changed-areas.sh`](../../scripts/ci-changed-areas.sh) to ensure
   new crates, replay files, installer smoke and proof inputs trigger required
   lanes; a path classification that skips verifier changes is not a pass.

## 4. M7: release and installer audit / expansion

### Current distribution

[`release.yml`](../../.github/workflows/release.yml) builds `meshc` and both
runtime static archives separately (terminal diagnostic dependencies stay out
of runtime), strips Unix compiler, packages `.tar.gz` (Unix) or `.zip`
(Windows). Each contains only `meshc` and `libmesh_rt.a` / `libmesh_test_rt.a`
(or `.exe`, `mesh_rt.lib`, `mesh_test_rt.lib`). `meshpkg` is separate.
`scripts/verify-meshc-source-version.sh` checks the binary's short version
against Cargo and long version against Git HEAD before packaging. Release
source identity is not derivable from a semver alone. Normal archive builds
currently omit `--locked` in these invocations; use the shipping lockfile
explicitly and record its digest in verification receipts.

Canonical public shell/PowerShell installers are in
[`website/docs/public`](../../website/docs/public); repo-local copies in
[`tools/install`](../../tools/install) must match. They stage meshc/meshpkg,
validate archive checksums (strict proof mode in smoke), and install runtime
archives under `~/.mesh/lib`. They do not currently install Z3/Lean. Prefer
including native checker/replay in `meshc` without changing archive layout.
If a separate independently justified executable or immutable rule data is
required, explicitly add it to both archive formats, checksums, extraction,
installed-location resolution, installer success/failure/upgrade/uninstall
contract, and smoke tests (no download on first use). Keep proof libraries
out of runtime/test runtime archives. Validate dependency tree and actual
linked libraries/imports, not just that the program runs on the build host.

[`verify-m034-s03.sh`](../../scripts/verify-m034-s03.sh) and
[`verify-m034-s03.ps1`](../../scripts/verify-m034-s03.ps1) already compare
canonical and local scripts, serve staged release metadata/assets locally,
check tamper/failure paths, install to fresh home, check versions/skills and
build/run hello with installed compiler/runtime. `M034_S03_PREBUILT_RELEASE_DIR`
selects archived assets rather than local debug builds;
`M034_S03_REQUIRE_SKILLS=1` covers installed skill behavior. Windows release
uses [`verify-m034-s03-windows-console.py`](../../scripts/tests/verify-m034-s03-windows-console.py)
with the PowerShell smoke and interactive skills. Add native verification as
phases of these scripts (and companion runner tests), using installed binaries
and installed runtimes, not `target/debug/meshc` or a dev dependency fallback.

### Platform matrix (actual release target names)

| Target | Build / staged proof today | Additional native proof requirement |
| --- | --- | --- |
| `x86_64-apple-darwin` | macos-15-intel, brew LLVM, tar, staged Unix | Run on Intel macOS; source identity, portable replay, installed native proof execution. |
| `aarch64-apple-darwin` | macos-15, brew LLVM, tar, staged Unix | Same on arm64; exchange replay bytes with Intel/Linux. |
| `x86_64-unknown-linux-gnu` | ubuntu-24.04, LLVM tarball, tar, staged Unix | Offline isolated normal suite, canonical golden artifact producer. |
| `aarch64-unknown-linux-gnu` | ubuntu-24.04-arm, LLVM tarball, tar, staged Unix | Run actual arm64 binaries; cross-replay with x86_64. |
| `x86_64-unknown-linux-musl` | Alpine 3.23 Docker build, tar; **not** in `verify-release-assets` matrix | Must run the released archive in an Alpine guest/container with normal supported linker tools, not just cross-build. Current Unix installer and smoke target detection map Linux to `unknown-linux-gnu`; no musl `meshpkg` archive is built. Qualify compiler archive extraction/use separately, or add actual musl installer/meshpkg support in an explicit change if claiming a normal musl installer. Do not count GNU installer results as musl proof. |
| `x86_64-pc-windows-msvc` | windows-latest, LLVM tarball, ZIP, staged PowerShell/console | Native .exe, runtime `.lib` from installed home, PowerShell `$LASTEXITCODE`, paths with spaces/non-ASCII, CRLF handling (compare semantic identities, not byte offsets), LF canonical artifacts, independent cross-replay. |

[`compatibility-matrix.yml`](../../.github/workflows/compatibility-matrix.yml)
already covers these six build targets; compile-only coverage or a
compatibility job using local source builds does not prove staged archives.
Use release runner-native tools for ELF/Mach-O/PE link inspection, record
binary and compressed archive size/time, peak memory and replay throughput
against M0 measurements, and set reviewed regression budgets before rollout.
Normal build/test continues to require the existing native linker/system
libraries; the offline claim removes *proof-tool* prerequisites, not the
native compilation toolchain.

### Staged smoke recipe (execute on every applicable target)

- Download and checksum exact candidate archives and merged `SHA256SUMS`.
  Use local staged installer as today with strict verification. Install in a
  disposable home (Windows profile and tool directories isolated too), record
  full `meshc --version`, archive/binary hashes, target and runtime resolution.
  Test paths with spaces and checkout relocation; exercise actual package
  resolution with already available local inputs (no remote package fetching).
- After installer/provisioning completes, isolate the proof stage from network
  (OS/runner-appropriate network isolation, with an explicit assertion that
  external network is unavailable). Remove Z3/Lean/leanexport/ConLeche from
  effective PATH, unset their configuration variables and remove ambient
  Lean paths; avoid inherited Cargo target/runtime overrides and source-tree
  fallback. Keep only tools needed for native compilation and runner duties.
  Run another normal native check with invalid external-checker paths to show
  they are unused. Record actual environment/preflight and use process traces
  or asserting no legacy checker process invoked where supported. Merely
  having no checker installed on a dev host is not proof of offline operation.
- Copy the existing laws and indexed/generic/proof/sort fixtures to a clean
  work area, with stable explicit manifest identities. Verify nonempty exact
  inventories and export/replay each positive case; preserve against trusted
  inventory supplied from the trusted revision, not generated here. Check the
  final documented `--verdict` form with external tools absent only when
  independently qualified. Assert backend/assurance fields and receipt
  coverage; a missing independent mechanism is an incomplete milestone.
- Build/run indexed and evidence-bearing fixtures and sort, compare expected
  outputs; run a Mesh test using checked embedded evidence, and require a
  failing implementation mutation to reject at build/test before execution
  (use fresh output paths, no stale binary). Run ordinary no-proof build/test;
  scalar sidecar false witnesses replayed against compiled functions; test
  rejected proof, malformed evidence, mismatched project identity and missing
  requirement (nonzero status and expected diagnostic). No optional skip
  guards in this smoke; assert the number of exercised cases.
- Exchange canonical artifacts from GNU x86_64 producer with all platform
  consumers; each bound-replays against the exact same checked fixture and
  regenerates identity. Each target produces artifacts for at least one
  other target (or a central consumer) to check both read and write portability.
  Compare semantic digests and deterministic canonical payloads, report
  producer differences separately, and run same mutation/rejection matrix.
- Inspect `cargo tree --locked -p mesh-rt -p mesh-test-rt -e normal,build`
  in the build lane for native verify core/checker/search dependencies (extend
  existing Ariadne gate, do not conflate features across Cargo invocations).
  Ensure generated executables/library exports do not link verifier libraries
  or rely on proof runtime files by executing outside installed compiler home
  with proof tools absent; examine platform dynamic dependencies and runtime
  archive composition. Keep current archive/installer tamper, version and
  skills tests; do not drop them to make new proof smoke pass.
- Preserve stdout/stderr, exit codes, test matrix outcomes and byte hashes as
  proof evidence while deleting disposable homes and work directories when no
  longer needed. Make receipts small; transfer larger artifacts to the repo's
  release evidence storage. No claims from stale outputs or logs from a
  different installer/source/binary.

### Release workflow / documentation gates

`release.yml` assembles a shared checksum manifest, verifies five staged
installer targets, then `verify-merged-release-assets` recomputes the merged
archive checksums and compares them to the smoke-tested manifest. Publication
requires that merge plus existing authoritative-live and cryptographic
prerequisites. Extend the dependency graph so staged native verification
(including musl archive qualification), cross-platform artifact exchange and
required independent assurance are prerequisites of verified publication
assets and tag release. Keep existing prerequisites intact. Manual
`installer_verification_only` dispatch qualifies archives only; do not treat
it as authority for publication or unrelated proofs. If uploading native
smoke receipts, keep them separately named from public archive assets (the
merge job currently downloads all artifacts; explicitly select publication
assets or isolate receipts so unrelated logs do not enter published bundles).
Require exact shipping revision and matching installed binary/archive
hashes, including checksum match on merged assets. An artifact from a
previous green revision cannot stand in for these gates.

For each M5–M7 receipt record: clean source revision, Cargo.lock hash,
compiler binary/version/target, checker and model/evidence/semantics versions,
reference/formal checker version and assurance scope, platform and linker
versions, fixture manifest + trusted inventory revision/digest, commands,
exit codes/case counts/statuses, per-obligation and artifact identities,
performance/budget measurements, offline/environment proof, runtime link
checks, and locations of review/proof evidence. Distinguish formal proof
statement, checker implementation correspondence, model translation and
native-runtime trust assumptions. Keep review findings and unresolved
rejections visible.

M7 documentation sweep: CLI help (`main.rs`), README, embedded guide
(`compiler/meshc/src/guide.rs` and `tools/skill/mesh/references/verification.md`),
website laws/proofs, tooling, environment-variables and errors guides,
examples and skills/testing instructions, release notes and compatibility
policy. Diagnostic source is
[`catalog.rs`](../../compiler/mesh-diagnostics/src/catalog.rs), with generated
`website/docs/public/diagnostics.json` and skill diagnostic references; update
through the repo's normal catalog generation/testing path. Keep reference
installation instructions opt-in, state the precise admitted fragment,
unsupported outcomes and separate runtime semantics, and publish supported
format/semantics versions and checker version. For old artifacts: retain the
explicit legacy replay instructions and pinned tools during a declared
transition; native reader accepts only qualified versions, fails clearly for
unknown versions, and never automatically translates old artifacts or
conflates version conversion with verification. Prefer regenerating from a
checked project with the compatible toolchain; optional migration must
validate both original and new evidence and preserve obligation identity.

## 5. Decision gates and remaining owners

| Milestone | Evidence required before closing |
| --- | --- |
| M5 | M1 canonical model contract, serializer/decoder and exact typed identity checks; complete positive/negative round-trips and unchanged inventories; independent verdict mechanism qualified for claimed scope (or explicit retained legacy independent path, no final offline claim); independent reviews/formal specification with stated trusted base. |
| M6 | Native default accepted only after M2–M5 parity and performance gates; all documented ordinary verification forms and embedded build/test pass offline on clean installed toolchain; no silent fallback, independent `--verdict` not downgraded; reference CI still exercised. If independent offline verdict is unavailable, keep it an explicit incomplete rollout condition. |
| M7 | Authoritative workspace plus staged install/archive and cross-platform replay gates on exact shipping revision and SHA256SUMS; all actual release targets accounted for; clean native execution, preservation and independent replay verified; documented compatibility/deprecation and review evidence, no checker runtime dependency. |

Open decisions for implementation owners: freeze canonical model and
certificate version profile with golden fixtures; choose and independently
qualify verdict implementation (including exact translation mapping and
scalar coverage); measure budgets before threshold selection; decide
whether separate replay distribution or musl installer expansion is needed;
and agree the old format/inventory compatibility window. No decision may
weaken required evidence or label same-checker replay independent.

This document is a read-only design audit of compiler and release paths.
No builds, checker tests, installer runs, performance measurements or
independent assurance gates were executed for it; those are outstanding
implementation/release work, not implied by the source inspection.
