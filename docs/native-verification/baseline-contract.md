# M0: reference acceptance and semantics contract

**Contract version:** `mesh-reference-v1` (inventory schema 1; acceptance
manifest schema 1). **Source revision:** `79e4c6e8985deb680aff63eb2e2b3d1288d77df9`.
This is a source audit of the existing implementation, not measured evidence,
a native implementation, a proof of model correctness, or a release claim.
The semantics version here is a compatibility label for M0, not a version
already emitted by the compiler.

The companion [expected-acceptance.json](expected-acceptance.json) lists every
file in the law/proof fixture directories (including SHA-256 of fixture
bytes), all 36 integration tests and their 146 acceptance variations, and the
focused parser, typing, model, rendering, solver, and package tests. Test
bodies are the executable definitions of materialization, mutations, and
precise assertions; the manifest indexes rather than replaces them.
A checked-in proof directory is not necessarily a standalone project:
in particular, the top-level `proofs/` is a collection of inputs, not one
project to verify recursively. Use the materialization in the cited test.

## 1. Reference acceptance semantics matrix (v1)

Three distinct admission layers must not be confused: parser accepts syntax;
frontend and model validate binding, typing, and an inspectable semantic
fragment; reference checkers decide obligations in that fragment. A parsed
construct is not an unconditional promise of verification support. The rows
below describe present code, not the eventual native kernel design.

| Domain | Automatic result law (Z3) | Explicit result law / project import (Lean model) | Proof-side logic (Lean elaboration) |
| --- | --- | --- | --- |
| Boolean | Bool, equality/inequality, logical and/or/not | same typed MIR operators | Bool values distinct from Prop; propositions use conjunction, disjunction, implication, equality |
| Machine Int | signed two's-complement 64-bit; literals and witnesses preserve all bits | `BitVec 64`, same bit pattern, signed native comparison | `Int` renders to `BitVec 64`; ordering instances use signed comparisons when ordering appears; do not confuse qualified Lean bridge lemmas with Mesh Int |
| Nat | not an automatic result sort | static index/type parameter, not a runtime machine scalar | mathematical `Nat`, zero, successor, literals lexed as u64, inference can determine other numeric type; native static index discipline separate |
| Arithmetic | add/sub/mul/neg modulo 2^64; signed lt/le/gt/ge | same; explicitly renders signed BitVec comparison | add/sub/mul and ordering through checked Lean types/instances (Nat subtraction truncates at zero) |
| Division/remainder, float, string, maps, arbitrary heap values | unverified | outside admitted model | no arbitrary Lean terms or runtime primitives; parsed logic limited to listed grammar and approved names |
| Unit | intermediate value only; argument/result must be Int or Bool | typed Unit supported | Unit, Empty distinct; no native payload certification |
| Product/tuple | unsupported | nested right-associated Prod with checked tuple arity, literal field positions and layout; tuple first/second/nth/size | pairs, Prod.mk/fst/snd |
| List | unsupported | typed List, including nesting; empty/cons, literals, concatenation, admitted list intrinsics | List, constructors, append/length, membership, Pairwise, Perm and allowlisted lemmas |
| Nominal data | unsupported | checked source-owned structs/sums, constructor signatures, storage and tag/field layout; reject ambiguous/missing owners, unsupported storage, mutually/polymorphically recursive nominal families | proof-side inductive declarations including indexed Type/Prop families; Lean checks positivity and typing; not arbitrary native representation |
| Generic | concrete result-law signature only | exact typed specialization (even when pointer ABI agrees); named logic imports can select concrete type or parametric source declaration | Type parameters, typed applications, functions and inductives |
| Dependent indices | unsupported | checked Nat indices, constrained constructor refinement, rigid Type/Nat parameters; reject wrong scope, conflicting indices, nested dependent refinements, unsupported constructor witnesses | indexed families, Sigma/Subtype, ascriptions, explicit/dependent constructor results, empty elimination |
| Control flow | if, lets, blocks, local values; first-match case on scalar literals, variable/wildcard with optional Bool guards and mandatory final unguarded catchall | if, let, sequencing; checked tuple/nominal/list and dependent patterns, no guarded kernel patterns; reject unsupported/non-total form | let, lambda, if, match (nonempty), patterns constructor/wildcard/Bool/Nat; empty proof cases allowed for impossible hypotheses |
| Calls | direct unique inspectable Mesh body only; arguments and both branch paths checked; no expected-side implementation calls | checked helper closure with exact signatures and ABI; all args and discarded/untaken steps admitted; expected result law modeled separately from implementation | imported checked definitions, local proof-side definitions/theorems, builtin whitelist; proof dependencies ordered |
| Recursion | any recursion/tailcall unverified | direct recursion (including supported tailcall) only on a common strictly smaller structural parameter at every call, list tail or recursive constructor field; helper cycles rejected; Lean also checks termination | Lean checks recursive proof-side definitions and inductive declarations; no general termination claim |
| Effects and escape hatches | no runtime/builtin symbols, nonlocal values, closures/indirect calls, panic, explicit return, unsupported MIR | no arbitrary runtime/native calls, closures, effects or unsupported MIR; even discarded expressions must check | no arbitrary Lean source, unsafe/native execution, unapproved axioms or accepted open goals |
| Resource bounds | 20,000 expressions, depth <96; default external deadline 5s per law | per encoder 20,000 expressions, depth <96; source type/nominal family/Nat traversal bounds 64, nominal indexed instance admission bound 256; default checker deadline 30s | result-law proof nesting limit 128; logic syntax nesting/tree-height limit 64; checker deadline per theorem group; kernel normalization not yet a separately specified native budget |

The authoritative sources are
[`verify_solver.rs`](../../compiler/meshc/src/verify_solver.rs),
[`verify_proof_model.rs`](../../compiler/meshc/src/verify_proof_model.rs),
[`verify_parametric.rs`](../../compiler/meshc/src/verify_parametric.rs),
[`verify_logic.rs`](../../compiler/meshc/src/verify_logic.rs),
[`verify_logic_render.rs`](../../compiler/meshc/src/verify_logic_render.rs)
and [law](../../compiler/mesh-parser/src/law.rs) /
[logic](../../compiler/mesh-parser/src/logic.rs) grammars.
Runtime arithmetic boundary examples include min/max signed values, overflow
at max + 1, signed negative witnesses, multiplication, Boolean composition,
case ordering and direct imported helpers. Preserve the full bit-vector
domain, not merely the finite input sweep used as a differential smoke test.

### Proof and model capabilities

- Result-law grammar: `from Module import [private] name`, then one or more
  typed `law` declarations, optional same-file corresponding `proof`.
  Proof terms: `refl`, `exact` hypothesis, `congr List.cons(head), ih`,
  list induction with nil and cons arms, Bool cases with false/true arms.
  Concrete signature must match the existing checked target exactly; expected
  body checked separately, with named distinct parameters and no ownership
  modifier; no generic result-law target.
- Logic grammar: standalone first significant `logic` marker or embedded
  `logic do ... end`; imports with alias, nominal specialization or callable
  signature, inductive, typed function, theorem and proof declarations.
  Terms include names, Nat/Bool literals, application, typed binders, equality
  and inequality, logical and/or/implication, arrows, add/sub/mul, comparisons,
  forall, exists, lambda, ascription, let, pair, if and match.
  All proof forms: refl, goal (explicit failure), exact, intro, split, witness,
  cases, induction, rewrite, branch, change, unfold, left, right. Proof terms
  may refer to typed theorem applications and congruence. Preserve source
  locations for resolution/elaboration failure.
- Logic builtin values (exact whitelist from `builtin_value`): Type, Prop,
  Nat, Int, Bool, List, Unit, Empty, Prod, Sigma, Sigma.fst, Sigma.snd, Subtype,
  Subtype.val, Subtype.property, True, False, And, Or, Eq, Not, congr, Eq.symm,
  Eq.trans, And.left, And.right, False.elim, Empty.elim, List.append,
  List.length, List.Pairwise, List.Pairwise.of_cons, List.rel_of_pairwise_cons,
  List.Perm, List.Perm.refl, List.Perm.mem_iff, List.Mem,
  List.eq_or_mem_of_mem_cons, Iff.mp, Iff.mpr, mt, ite_eq_left, ite_eq_right,
  BitVec.sle, BitVec.sle_iff_toInt_le, Int.le_trans, Int.le_of_not_le,
  Prod.fst, Prod.snd.
- Logic builtin constructors (including spelling aliases): List.nil/List.Nil/
  nil/Nil, List.cons/List.Cons/cons/Cons, Nat.zero/Nat.Zero/Zero,
  Nat.succ/Nat.Succ/Succ, Bool.false, Bool.true, And.intro, Or.inl, Or.inr,
  Exists.intro, Eq.refl, True.intro, Unit.unit, Prod.mk, Sigma.mk, Subtype.mk,
  List.Pairwise.nil, List.Pairwise.cons, List.Perm.cons, List.Perm.swap,
  List.Perm.trans. Unqualified constructor resolution must retain owner.
- Model native runtime/ABI assumptions are limited to the specifically admitted
  operations and checked layout, not all runtime behavior. Checked symbol
  lookup rejects ambiguous and native-alias collisions. Trusted builtin names
  checked against shadowing: mesh_gc_alloc_actor, mesh_list_new,
  mesh_list_from_array, mesh_list_concat, mesh_list_length, mesh_list_head,
  mesh_list_tail, __mesh_make_tuple, mesh_tuple_first, mesh_tuple_second,
  mesh_tuple_nth, mesh_tuple_size. Generic parametric correspondence inspects
  emitted specialization bodies including otherwise discarded branches and
  arguments; no assumption of semantic equivalence from a shared ABI.
- Ordinary native evidence: `Proof<...>` values, closed public imported
  theorems as values, parameterized theorems directly applied with static
  Nat expressions and typed proof arguments. Index mismatch, nonstatic index,
  missing proof, collisions, invalid propositions, ordinary/native manufacture
  of evidence and bare unapplied parameterized theorem are rejected.
  Proof payloads erased without erasing evaluation of effectful arguments.

## 2. Inventory, CLI, and gating

| Operation | Current compatibility expectation |
| --- | --- |
| `meshc verify [dir]` | defaults to '.', checked project without requiring executable entrypoint; discovers sidecars and embedded logic; verifies all discovered obligations; exit success only if all verify and preservation succeeds |
| `--list` | checked discovery/binding without lowering/checker invocation; status absent, not verified; cannot combine with preserve, emit-proof, verdict |
| `--json` | global option usable before/after command; JSON report on stdout; diagnostics NDJSON on stderr; pre-report failures may have no report |
| `--no-color`, `--help`, `--version` | global no-color switch; help/version stdout exit 0; invalid command line X0001 exit 2, normal verification failure exit 1 |
| `--preserve PATH` | load independently trusted schema-1 nonempty baseline, verify candidate and compare every baseline target/digest; additions allowed, missing/changed fail; does not substitute for verification |
| `--emit-proof DIR` | exports checked explicit proof sources; no scalar certificates today; combined with verdict also saves export; export error fails verification |
| `--verdict` | adds independent ConLeche checking for explicit proofs; automatic scalar law still uses Z3 unchanged; no separate native replay subcommand at baseline |
| `meshc check` | frontend syntax/type checks indexed types and evidence; not a proof acceptance claim |
| `meshc build` / `meshc test` | shared project build preparation calls `verify::lower_for_build`; embedded logic model and proof check before native execution, including library modes; plaintext-report also uses shared preparation; standalone .law does not gate ordinary build/test; normal source with neither embedded obligations nor proof types/values uses ordinary lowering |
| `meshc explain` | diagnostic catalog, including bad/fixed examples; checks of fixed source establish frontend acceptance only |

Discovery is shared with source packaging: default root '.', explicit
`[verify].law_roots` nonempty list of package-relative directories, portable
slash syntax; deduplicated sorted roots and regular .law files, overlapping
roots visited once. Hidden paths, top-level build/dist/target directories
and nested packages excluded; visible symlinks rejected; no escaping parent,
absolute, drive/colon/backslash, non-directory or missing root. Law files
are not imported as Mesh modules; .law.mpl is ordinary .mpl. No laws with
no preserve baseline is nonzero (V0002); a completely absent candidate with
a valid trusted baseline is nonzero with missing requirements.

Schema 1 report fields:

- `schema_version: 1`, `law_roots: [string]`, `laws: [entry]`,
  `preservation: null | {preserved: bool, changes: [...]}`.
- An entry has `target: {package,module,function,arity,signature}`,
  `access: public|private|theorem`, `requirement_digest`,
  `location`, `declaration`, optional `proof_location`, optional
  `unsupported_at`. Locations have path, line, column, start, end;
  package-relative paths use '/' and start/end are source byte offsets.
- List omits verdict fields. Verification status is verified, falsified
  (adds `inputs` keyed by law parameter name, `expected`, `actual` with
  signed JSON Int or Bool), or unverified (adds `reason`). No numeric
  diagnostic code is serialized into the report verdict; codes are on stderr.
- Changes contain target, change ("missing" or "changed"), old_location and
  new_location (null if missing). Bound laws ordered by module/function/arity;
  theorem entries follow in alphabetical name order, module "<logic>",
  signature "Prop", access "theorem". Listing may include a theorem without
  a proof (not a checked proposition); actual verification requires the proof.
- Result-law digest: SHA-256 domain `mesh-law-v1\0`, serde JSON of (target,
  access), plus expected function CST structural kinds and nontrivia token
  kinds/lengths/text. Ignores path, comments/whitespace that do not alter CST,
  actual implementation body and proof body. Named theorem digest uses
  `mesh-logic-specification-v1\0`, sorted transitive specification
  declarations and checked import requirement identities; excludes proof
  bodies and source locations. Import type/constructor signature changes
  affect requirements; ordinary implementation-body changes need not.
  Preservation success can coexist with verification failure (sort mutant).
- Baseline validation requires schema 1, nonempty laws, unique target and
  64 ASCII hexadecimal digest per entry; malformed or absent baseline
  rejected. Do not generate a trusted inventory from the candidate under test.

Verification does not require all code in a project to be in the pure model;
only admitted definitions and dependencies must translate. However, project
frontend failures prevent discovery/binding and project lowering failure leaves
all obligations unverified, emitting its original diagnostic once.
Named theorems are checked as one group; if the shared group check fails,
each theorem report is unverified with the shared failure, not independently
falsified or accepted. Do not mistake a failure in one proof for independent
knowledge of which remaining theorems are true.

## 3. Diagnostics inventory (catalog and contextual failures)

| Code | Meaning and expected stage |
| --- | --- |
| P0201 | law syntax/ordinary parser error mapped to law syntax, original related location and repair retained |
| P0202 | law nesting/resource syntax bound |
| P0301 | standalone or embedded logic syntax, expected token and related block labels |
| P0302 | logic nesting/tree-height bound |
| E0095 | invalid Nat index |
| E0096 | invalid indexed type |
| E0097 | reserved proof name |
| E0098 | missing embedded proof |
| E0099 | duplicate proof value |
| E0100 | invalid proposition |
| V0001 | falsified law, counterexample note at law |
| V0002 | no laws, preservation failure, solver unknown/non-timeout errors, malformed/failed solver response or witness, generic unverified |
| V0003 | unsupported admitted model or logic-rendering/binding-stage failure; primary law or same-file expression and cross-file unsupported-here label; exact implementation/helper/law spans |
| V0101 | unresolved, duplicate, ambiguous law/logic binding, invalid visibility or proof association |
| V0102 | mismatched concrete target signature, missing typed parameters, invalid generic specialization |
| V0201 | Z3 missing/start failure/wrong version |
| V0202 | Lean or replay executable missing/start failure, wrong Lean version/toolchain prefix |
| V0203 | deadline exhausted, including budget zero and Z3 unknown timeout |
| V0301 | proof rejected by checker, not permitted axioms, incomplete/open goal, invalid proof term (some earlier logic rendering errors remain V0003) |
| V0302 | replay export mismatch or independent checker failure |
| X0001 | invalid CLI arguments, malformed trusted inventory or non-u32 timeout |
| X0002 | missing path, invalid discovery roots, artifact filesystem failure |
| E0031/E0035/P0001 | ordinary module import error/private access/invalid ordinary private-import syntax in integration cases |
| E0106 | tested original program lowering error, once, with original file and line |
| P0401 | malformed test setup ordering (adjacent check test) |

Frontend errors in expected law bodies retain the type checker's own code;
ordinary compiler diagnostics are not all remapped into V-codes. The
[diagnostic catalog](../../compiler/mesh-diagnostics/src/catalog.rs) owns
exact summaries/repairs; [expected-acceptance.json](expected-acceptance.json)
records the tested code, message and byte-range constraints. Reasons can
vary with backend internals; compatibility requires preserving actionable
category and source location, not inventing solver-specific witness values
where multiple disagreeing inputs are valid.

## 4. Reference artifacts, limits and trust

| Component | Baseline contract |
| --- | --- |
| Z3 | exact reported version 4.15.7, executable from MESH_VERIFY_Z3 or PATH; QF_BV distinct(actual,expected); unsat with empty reason-unknown establishes equivalence, sat must reproduce before extracting typed witness |
| Lean | exact reported version 4.36.0; MESH_VERIFY_LEAN or PATH; temporary generated Proof.lean with prelude/import Init and autoImplicit false; `--trust=0`, no stderr, successful exit, exact ordered axiom report per theorem allowing none or [propext] only |
| Independent verdict | Lean writes temporary Proof.olean; locate absolute toolchain prefix via --print-prefix; run sibling leanexport then con-leche --verified --jobs=1; PATH restricted to prefix/bin for replay and LEAN_PATH to temp dir |
| Export metadata | NDJSON meta format version 3.1.0, Lean version 4.36.0 and githash 611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9; require all requested theorem name/declaration records exactly once; independent checker must report accepted count >= requested count |
| Artifact filenames | Proof_<lowercase SHA256 of file bytes>.lean and, with verdict, Proof_<separately hashed bytes>.ndjson; emit only after respective check; atomic non-clobber persistence; same regular-file bytes idempotent; differing or symlink artifact fails; no .olean published |
| Replay | lean --trust=0 artifact.lean is same-engine source recheck; con-leche --verified artifact.ndjson is independent declaration checking; neither alone binds an arbitrary old file to today's native program |
| Budget | MESH_VERIFY_TIMEOUT_MS parses unsigned u32, default 5000 scalar / 30000 proof; shared external-process deadline includes version check and witness/replay, excludes earlier source/model translation; zero unverified without new process |
| Output | capture via temporary files, read cap 64 KiB diagnostics/stdout except leanexport 32 MiB; kill/reap child on deadline; reject nonzero status/diagnostic stderr; these are read limits, not a guaranteed bound on file size during execution |

The reference trust boundary includes the compiler parser/typechecker,
module and declaration binding, MIR generation, model extraction and
translation, allowed native ABI/runtime semantics and trusted configured
executables; Lean additionally trusts its checked proposition/definition
environment and permitted primitive principles. Z3 provides a solver
verdict, not a checked certificate in Mesh. The witness parser checks
shape, types, completeness and disagreement; the integration tests replay
selected witnesses in the real native program, not every reported witness.
Lean checks generated definitions, not LLVM or arbitrary native effects.
ConLeche's verified declaration checker is independent of Lean's checking
path, but does not prove Mesh-to-Lean correspondence or the executable
compiler correct. No ordinary checker needs to be linked into a compiled
program. Tests are compatibility evidence, not mathematical soundness.

All timeout, unsupported, rejected or internal failure outcomes are
unverified/nonzero. The independent-review and formal-assurance work is
separate from this source inventory; do not infer those gates from this file.

## 5. Corpus and packaging dependencies

The [integration suite](../../compiler/meshc/tests/e2e_laws.rs) materializes
fresh projects, usually package "law-fixture"; variants use literal
replacement, additional source files, root changes, environment overrides,
replay and actual native execution. Summary of on-disk cases (the full
mutation index is in the machine manifest):

| Corpus input(s) | Expected baseline | Companion variations |
| --- | --- | --- |
| laws/{policy.mpl,retry.law,budget.test.mpl} | retry verified, budget tests pass | cap remaining at 8 yields typed witness with 429/503 and left>8; budget tests still pass; 503-only old policy; authorized 429 update; library/private/dotted binding; unsupported/effect/recursive/division and source-range failures |
| proofs/{flags.mpl,flags.law} | drop_false_prefix induction verified | wrong body, nondecreasing recursion, effect, wrong hypothesis, shadowed runtime/ambiguous symbol; missing Lean; artifact idempotence/non-clobber; preservation |
| proofs/propositions.law | 3 base theorems; cross-file copying_twice gives 4 | renamed file preserves, incorrect copy changes digest and unverified group |
| proofs/packets.mpl | 2 generated named laws about chain copy and meter | drop links unverified; added constructor changes dependent digest only |
| proofs/native_generics | 3 concrete + 1 parametric theorem | native 2 3 4; duplicated mirror branch unverified all 4 |
| proofs/indexed_native | ground first; parametric head + copy | native 7 42 true 0; bad index or return type rejected; wrong ground first and constructor application unverified |
| proofs/evidence_native | 2 embedded theorems; native 42 | wrong index, evidence evaluation effect, invalid proof, parameterized theorem applications with static Nat, build/test rejection |
| proofs/sort | all 10 theorems, independent verdict, preservation true | native stdout exactly native.expected; reversed comparison unverified with unchanged requirements |
| Generated-only projects | scalar Int charge; list append; named overflow and tuple propositions; specialization; Sigma/Even indexed proofs; embedded closed/direct equality evidence | typed signed witness; native equality outputs; incorrect implementations, witness index, open goal, import/type errors; diagnostics and preservation changes |

Packaging and distribution:

- `compiler/mesh-pkg/src/project/laws.rs` is the shared discovery authority.
  `compiler/meshpkg/src/publish.rs` includes selected law files plus explicit
  roots (even empty), excludes unselected/hidden/nested law files, and checks
  unique archive members. Round-trip test checks roots, paths, exact bytes;
  when MESH_LAW_TEST_MESHC is set it also compares complete list JSON.
- `tools/install/install.sh`, `tools/install/install.ps1` and website public
  installer copies install meshc, meshpkg and compiler-adjacent runtime/test
  static libraries, not reference checkers. Release workflow compiler archive
  targets are x86_64/aarch64 macOS, x86_64/aarch64 GNU Linux,
  x86_64 musl Linux and x86_64 MSVC Windows; tar.gz Unix archives include
  meshc/libmesh_rt.a/libmesh_test_rt.a, Windows zip includes meshc.exe/
  mesh_rt.lib/mesh_test_rt.lib. The present verifier dependency is an external
  executable at verification time, not a bundled solver library.
- Authoritative workflow installs hash-pinned Z3
  `z3-4.15.7-x64-glibc-2.39.zip`
  (SHA-256 4436ab6381f0b9c68075a267ab13a5f3ad25f7c25f7626dec959c76805c9f2cb)
  and Lean `lean-4.36.0-linux.tar.zst`
  (SHA-256 2b7ab1ed8b92d2e6abfaf41344823b510064dbc9c0260cac73eb496ab2dea6eb),
  sets explicit checker paths, tests leanexport/con-leche present. LLVM 21.1.8
  and Rust are compiler build dependencies; not proof-side language semantics.
- Trusted-base preservation in CI: if laws or proofs/sort fixtures change in
  PR, build meshc from base revision archive; use that binary to list base
  and verify changed candidate with --preserve, adding --verdict for sort.
  Keep this independent base path.
- External tool guidance and migration surfaces: website law/proof guide and
  environment-variables page, tools/skill/mesh/references/verification.md,
  diagnostic generated JSON/website/skill docs, CLI help, compiler modules,
  package-source archive behavior and authoritative CI. No mandatory checker
  download in ordinary release archives today; native rollout must
  demonstrate installed verification works without those executables, not
  merely that ordinary builds still install.

## 6. Measurement contract and outstanding M0 gate

Measure on the exact revision, with the explicit pinned checker paths so
conditional tests cannot silently skip. The integration test helper considers
explicit Z3 selection sufficient to run its checks; Lean-positive branches
skip if MESH_VERIFY_LEAN is unset. Include ignored pinned Z3 tests explicitly.
Run focused suites through the repository-authorized runner. Record compiler
configuration, toolchain versions and hashes, OS/arch, CPU, memory, build
profile and repetitions. A test harness that returns success after a skipped
reference branch is not evidence of parity.

The expectation manifest is immutable expected data, not a receipt. Join
runner results by stable case IDs (Rust test name) and variant IDs where
individually instrumented. Direct fixture CLI measurements can have their own
fixture/action identifiers. The companion runner `scripts/native-verification-baseline.py` currently
reports 32 explicit end-to-end CLI workloads, joined by
`benchmark_cases[].fixture_id` to `receipt.fixtures[].fixture_id`. The manifest
contains a crosswalk to related tests and variations; direct CLI timings do
not include their native execution or all of their preservation assertions.
Sample fields: wall_ms, peak_rss_kib, artifacts (per-file bytes/hash), phase,
exit_code, harness_timeout; summary fields: first_wall_ms, repeat_median_ms,
repeat_p95_ms, repeat_min_ms, repeat_max_ms, peak_rss_kib, max_artifact_bytes.
Linux wait4 RSS represents maximum single-process RSS, not peak simultaneous
process-tree memory. First means fresh project/process, not flushed OS caches;
a distinct OS-cold-start or aggregate process-tree metric remains unmeasured. Aggregate test wall time includes
fixture setup/build/native execution and is not verifier-only latency.
Missing measurements are null/unmeasured, not zeros; skip/failure must be
explicit. Only select budgets after actual measurements. The default
5s/30s checker deadlines are existing timeouts, not selected performance
regression budgets.

Authoritative focused commands from the workflow:

```sh
cargo test --locked -p meshc --bin meshc --test e2e_laws -- --test-threads=2
cargo test --locked -p meshc --bin meshc verify_solver::tests::pinned_z3 -- --ignored
```

Also run the verification-related meshc unit tests with Lean configured,
parser and typechecker tests, package round-trip test with matching meshc,
and applicable workspace/release-proof gates from the authoritative workflow.
The `t3 fork-exec --` execution wrapper is required for whole-repo builds and
test runs in this workspace. This inventory does not run or claim those
gates; runner receipts, actual performance budgets and independent
correctness review remain separately required.
