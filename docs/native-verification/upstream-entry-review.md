# Independent source review — upstream entry proofs and native named batches

**Disposition: conditional approval of the experimental native composition
boundary.** I found no incorrect positive mathematical judgment in the
reviewed remapping, shared-family check, or named-batch selection. This is
not a claim of full reference parity, executable-model correspondence for
arbitrary Mesh programs, independent-checker qualification, or release
readiness. The inherited capture scope and the additional fail-closed
coverage limitations below should remain explicit.

## Scope and provenance

Read-only inspection of the merged worktree based on
`9acb786777fc44fa94d57aa3ca4f4aae5d755764`, compared with upstream
`0a688e88d` (Merge Mesh policy law and proof audit into main).
Primary files under `compiler/meshc/src/`:

- `verify_entry_logic.rs`: original-entry capture, ownership, composition,
  restoration.
- `verify_dependent_model.rs`: the executable adapter's family-owner table,
  global remapping, exact family comparison, and final model checking.
- `verify_logic_dependent.rs`: session-local import resolution and complete
  environment/current proof admission.
- `verify_logic.rs`: package programs, binding and specialization requests,
  theorem inventory, and native calculus selection.
- `verify.rs`: original/build check ordering, group theorem mapping, and
  project-bound replay.

Also inspected the relevant call sites in `test_runner.rs`, source
discovery in `mesh-pkg/src/project.rs`, model ownership and import
preparation, the dependent kernel append contract, replay validation,
and associated unit/E2E test source. The concurrent dependent
proof-rejection diagnostic and fixture edits are outside this review's
verdict: in particular, a correctly rejected judgment reported with the
wrong diagnostic is not a mathematical acceptance.

No builds, tests, installations, commits, worktrees, or temporary
external files were created for this review. Test descriptions below
refer to **source coverage**, not executed results. The reviewed logic
inherits the premises of
[dependent core judgments](dependent-core-judgments.md),
[model adapter](dependent-model-adapter.md), and
[dependent replay binding](dependent-replay-format.md); this document
does not independently prove those premises.

## 1. Upstream contract and preservation

Upstream captured the checked original application before replacing the
entry with the test harness. It retained declarations from the displaced
paths, and imports either authored in or targeting those paths.
Imports targeting the displaced modules were modeled from the original
lowering; their rendered executable definitions were placed in
`MeshApplicationEntry`. Shared nominal declarations were compared by
owner and rendered family declaration. Matching staged re-imports of
captured aliases were accepted against the original checked signature,
not bound a second time against the harness.

The native path preserves the same design without using reference text
as proof evidence:

1. `lower_for_build` checks every original package program before
   `EntryLogic::capture` can succeed. A false original assertion cannot
   be bypassed by the staged harness having a convenient body.
2. `DependentEntryModel::capture` prepares just the imports targeting
   displaced modules using the original checked project, MIR, complete
   checked callee table, and source signatures. It translates the
   recursively admitted executable dependencies and resolves each
   import to its core identity while those inputs still exist.
   The snapshot owns its model, resolved import expressions, family
   ownership metadata, and model digest. It does not retain executable
   pointers into the dropped original frontend.
3. `EntryLogic::add_to` restores the declarations and proof syntax and
   the captured aliases. Non-displaced imports originating in an entry
   block are rebound against the staged checked project, as upstream did.
   `Program::add_parsed` checks for a captured alias **before** ordinary
   staged binding. Equivalent re-imports continue to use the captured
   import; conflicting ones fail rather than replacing it.
   `prepare_imports` and `request_specializations` both exclude captured
   aliases. Consequently the old module ordinal in a retained Import is
   never used to index the staged MIR for that import.
4. The new staged session admits its own functions and nominal imports.
   Original and staged executable environments are composed before
   elaborating the combined authored logic. The original theorem is
   checked again, not treated as an axiom, and staged theorem references
   resolve to that freshly checked theorem within the same program.

In a test with no staged root logic blocks, upstream and native both
permit the already checked original proof to stand without replaying it
into an unused harness logic environment. This is not an omission in
combined admission.

The reference implementation remains separate and the reference backend
remains the default. A rejected native proof is not retried in Lean.
Neither the generated harness nor its executable test result is a proof
of the original application's law.

## 2. Mathematical composition argument

Let O and S be the independently generated checked executable
environments, with distinct *session identity* even if their raw
`GlobalId` values coincide. We require a mapping R from S globals into
the composed environment, and the identity embedding for O.

### Identity allocation and nominal sharing

In `checked_family_owners`, each model family is paired with its
originating admitted family definition. The owner is recovered from the
unique actual declaring module's checked registry, not an imported copy
of that registry or a source label alone. The key is package, module,
package-relative source path, and nominal name. Displacement is determined
by the actual original source path, including inline modules carried in
that path. A displaced family is never eligible for coalescing.

This relies on current admission: project discovery rejects duplicate
module names, and model-family ownership must be unique by admitted
nominal name within a checked project. The same bare type name in two
independently valid sessions does not establish identity. This is not a
general qualified-name solution for every Mesh nominal declaration.

`compose_entry_models` establishes the mapping before it copies any
staged declarations:

- The fixed builtin IDs are shared. This is justified only because both
  production translations generate the same builtin declarations, in the
  same version of the compiler, and check the complete builtin/model
  environment. It is not a rule admitting arbitrary caller-supplied
  declarations under a builtin owner.
- For two eligible nominal families, the code first matches the checked
  owner key and the nominal metadata (origin, kind, constructor names in
  order, field names in order, index positions). It maps the family ID
  and the corresponding constructor IDs together. It then compares
  sort, parameter and index telescopes, ordered constructor field
  telescopes and result expressions under the **complete** R.
- The comparison is structural, not definitional equality or comparison
  of rendered aliases. `same` compares exact locals, globals, sorts,
  admitted primitive types/literals, application structure and primitive
  operator/argument structure. An unrecognized signature form returns
  false. Thus two shared outer families that refer to different private
  or otherwise nonshared inner families cannot pass merely because the
  outer syntax looks the same.
- Every other staged declaration, including every executable definition,
  acquires its own ordinal in a fresh owner distinct from all original
  IDs and the builtin owner. Definitions remain distinct even if their
  source names, model digest, raw ID, or meaning happens to agree.

On the admitted inputs, R is total over staged declarations and
constructors and injective within S; its only overlap with O is the
builtin library and the explicitly structurally checked nominal
families. A conflicting same-owner nominal is rejected rather than
silently unified or given an accidental second meaning.

### Substitution of global references

`remap_expr` recursively applies R to global references and to
inductive-elimination family metadata. It traverses application,
lambda/Pi, let, primitive operands, all case branches, motives and
subjects; it preserves local indices and literals. Since no local
binder is inserted or removed, this global renaming does not perform
de Bruijn substitution and cannot capture a local variable. Unknown
global IDs or unexpected proof forms fail closed.

`remap_family` uses the same transformation on family and constructor
IDs, parameters, indices, fields and results. The original environment
is copied without renaming; the independently ordered staged
declarations are appended (except the checked shared declarations).
No original global can begin referring to a staged executable body.

In schematic form, for admitted S syntax e and its type T, the desired
correspondence is

```text
S; Gamma |- e : T
-----------------------------------
O + R(S); R(Gamma) |- R(e) : R(T)
```

This follows from uniform renaming of references and exact agreement of
each shared family signature, subject to the admitted syntax and the
kernel rules. In the implementation it is **not** used as an unchecked
admission shortcut: the whole new declaration list is checked again.
The kernel remains responsible for positivity, index typing, family
formation, elimination, and definition type judgments.

### Imported names and authored evidence

`resolve_imports` maps a function alias through its originating
`DefinitionId` into a real definition in that session, rather than
through a display symbol or a same-numbered ID in another session.
Nominal aliases resolve to the admitted type/family, and constructor
aliases must identify the correct family head and original constructor
ordinal. Concrete indexed aliases retain their carrier type.
`NamedImports::merge` preserves O's terms and constructors and applies R
to S's terms, constructor/family IDs, and carriers. Duplicate alias or
constructor keys fail.

The binding-plan labels generated for this combined import table encode
core family membership. Actual elaboration consumes the corresponding
structural term and constructor tables; the labels are not theorems or
executable identities. Both alias-set equality checks and the binding
plan's declaration/import conflict checks prevent accidental shadowing.

`elaborate_plan` starts by kernel-checking the entire combined executable
prefix, including builtins and any selected library extension, infers
every imported term in an empty local context, and checks constructor
membership against the seeded family declarations. It allocates a fresh
owner for authored definitions, inductives, constructors and theorems.
For every dependency-ordered authored declaration it elaborates a core
declaration and calls `env.append`, which checks the actual body/evidence
against the checked prefix. A theorem association is inserted only
after successful append. Failure produces no successful evidence batch.
All authored declarations are therefore checked; a proof of one
selected theorem is not a substitute for checking the rest of the group.

This establishes the intended core trust boundary conditional on the
checked MIR-to-model and source-to-core translations being faithful.
Kernel typing alone would not detect a hypothetically mis-modeled
executable definition of the same type.

## 3. Scope, fidelity and assurance observations

| ID | Classification | Observation and recommended disposition |
| --- | --- | --- |
| E1 | Inherited scope limit | Capture is of existing **original** root logic imports, not a general API to import every displaced executable function from new test logic. `TestBuild::proofs` only triggers a lazy original check on a staged root logic reference to an entry module whose named export is absent in the staged project. The original capture still has to contain the relevant alias. If the staged program already exports that name and no original context was captured, this trigger does not displace the staged binding. A new alias is also not made a captured alias by the module/function spelling alone. This preserves upstream's mechanism; do not advertise arbitrary test-only imports of original executable bodies or general entry-name reservation. |
| E2 | Conservative fidelity/availability | Exact signature comparison admits the current first-order nominal signature grammar, not arbitrary dependent signature syntax or signatures merely convertible in the core. A future extension to the executable signature grammar must extend both the remapper and equality check, with tests; failure in the current comparator is preferable to guessing. Current owner lookup also rejects ambiguous same-name nominal ownership within an individual session. |
| E3 | Inherited distinction | Only the imports **targeting** displaced source modules are frozen. Rebound imports from surviving modules, even when authored originally in the application entry, can acquire staged executable model definitions. The original proof has already checked in the original environment and is re-elaborated in the combined one; this is not a claim that all of its original dependency expressions keep identical global IDs. Original captured functions' transitive dependencies, however, remain in O. Keep these two cases distinct when documenting original-entry fidelity. |
| E4 | Resource/availability | The composed executable prefix is checked with the ordinary authored-batch budget (1,000,000 steps, or the extension budget), while individual executable translations use 2,000,000 steps. Two legitimate translated prefixes can exceed the combined limits. The shared remapper builds syntax before final prefix checking. This is a fail-closed availability boundary, not evidence that the compositions are invalid. Exercise exact combined size/fuel boundaries and avoid making a completeness or hard wall-clock guarantee from the outer deadline checks alone. |
| E5 | Defense in depth / interface premise | The composer assumes same-version generated builtins, complete owner tables and session-local validated IDs from its private caller. It deliberately skips staged declarations carrying builtin owner IDs rather than comparing their bodies. This is correct for the inspected production call graph, which translates both sessions internally. Do not expose this helper as an arbitrary prechecked artifact merger; if that boundary changes, explicitly authenticate/equate builtin declarations and verify complete/injective owner and ID tables. |
| E6 | Replay scope | The composition digest is domain-separated and ordered over the original and staged project-model digests. Each subdigest binds checked model semantics and ordered executable roots; the final declaration comparison and theorem requirements provide additional binding. The digest alone is not an authenticity claim about arbitrary source trees or a commitment to every unreferenced source byte. The current CLI has ordinary project verification/export/replay, not a staged-harness artifact replay operation. Do not claim composed artifact replay qualification from ordinary build/test or non-staged replay coverage. |
| E7 | Assurance boundary | Primary native build checking is not independent verification. On named replay with an independent verdict, the independent checker checks the **saved** complete environment; current authored proofs are separately checked by the primary elaborator/kernel before comparing project identity. The checked proposition/model correspondence justifies the saved theorem verdict, but does not independently qualify the fresh source translation or fresh proof elaboration. |

E1 and E3 are present in the original-entry contract at
`0a688e88d`; they are not newly discovered invalid native accepting
paths. E2 and E4 are limitations on the admitted domain or on available
resources. E5–E7 clarify the trust contract rather than alleging a
kernel counterexample. In particular, I found no route in the reviewed
production path for a **captured** alias to select the staged executable
body, or for a theorem to be admitted solely on the basis of matching
names.

## 4. Group-scoped theorem identity and replay

`PackagePrograms` partitions declarations by checked dependency root,
with one root program and one program per dependency. Theorem names
only have program-local meaning. Binding ordinary logic imports still
requires that the named module belongs to the same package root.
Executable transitive dependencies may be admitted by the checked model
extraction; this is different from importing another package's theorem
into the local logic scope.

Inventory assigns the upstream target (package, module, function,
arity, signature); dependency logic uses its checked module, not the
carrier filename. The global inventory rejects duplicate full targets.
Two different groups may have the same manifest package name and local
theorem spelling while remaining distinct by module. No native
selection may rely just on manifest package name.

For emission/verdict, `named_proof_requirements` requires a bijection
from the group inventory to all first-order theorem declarations.
`named_dependent_requirements` requires distinct IDs with exactly one
authored owner and full coverage of its theorem declarations, allowing
independently checked library theorems with other owners. Looking up a
theorem ID by function name is safe here because it occurs within the
selected program after uniqueness and coverage checks, not across the
whole inventory. The primary build path does not export these
associations; it checks the entire program directly.

For replay:

1. Artifact decoding checks canonical encoding, digest, valid unique
   requirement targets and theorem bindings, and actual saved evidence.
   A named artifact requires all requirements to have theorem access.
2. `verify_laws` selects a group by equal cardinality and membership of
   every saved target in the current group. With the artifact and
   inventory uniqueness invariants this is exact set equality, not a
   subset match. Zero or multiple matching groups are rejected.
3. It regenerates current authored evidence **before** checking project
   binding. It recomputes the exact requirement/ID associations, checks
   the selected calculus, then compares the full requirements (including
   access and obligation digest) and complete declaration model, not just
   the selected target strings. For executable dependent models it also
   requires the exact fresh source-model digest; closed authored batches
   reject an unexpected executable digest.
4. `check_project` deliberately excludes evidence expressions from
   structural project identity, allowing two valid proofs of the same
   unchanged proposition/model. This is safe here because current
   authored evidence is checked in step 3 and saved evidence in step 1.
   An invalid replacement proof cannot be repaired by replaying an old
   artifact with the same proposition.
5. Only the selected group gets replay verdict reports; preservation
   comparison uses the **entire** current inventory before selection.
   Thus replay of an unchanged group need not check other groups'
   authored evidence, but does not claim they were verified or omit them
   from `--preserve`.

This is the right division between target discovery, mathematical
evidence validation and project binding. A valid artifact alone does
not establish a match to a current project.

## 5. Regression recommendations

Existing source coverage is useful: upstream's entry tests exercise
default/custom displacement, original false proofs, survivor imports,
staged support and test-only helper visibility; the native additions in
`e2e_test_entry_proofs.rs` cover both original/staged function meanings
and shared versus independent private families. The unit
`entry_composition_remaps_same_session_ids_and_reuses_only_shared_nominals`
forces identical raw IDs and checks both sharing and nonsharing.
`e2e_native_verification_upstream.rs` includes package isolation and
exact batch selection (same manifest names/local theorem names, carrier
move, added theorem, unchanged other group, global preservation).
These tests are not a substitute for the following focused additions:

| Priority | Regression | Required observation |
| --- | --- | --- |
| P0 | Captured body transitively calls helper; staged support adds a same-spelled helper and a separately bound alias. Use distinct scalar results, and test both polarities. | Original lemma and staged lemma each have their own meaning; exchanging either value fails. Original global references remain unchanged even when model session ordinal allocation overlaps. |
| P0 | Two actual checked sessions with a common nominal owner: keep all constructor names, field names and counts fixed but change a field type, constructor result index, or nested nominal identity. | Composition rejects the structural mismatch (not merely a changed display name). Existing synthetic owner-metadata mutation is not enough to exercise this branch. |
| P0 | Same family and constructor spellings under different checked source owners, including a displaced original and staged synthetic carrier with the same module/path/name where the frontend admits it. | Distinct family/constructor IDs; each local theorem checks, a cross-family equality or wrong-constructor case fails. Source owner equality alone is insufficient for a displaced family. |
| P0 | Remap a staged executable case/structural induction with constructor-bearing fields and a nested inductive carrier. Force original/staged raw ID overlap. | Correct eliminated family, motive, subject, and branches after remap; evaluate known cases and reject the opposite result. Inspect all global references and confirm no missing/stale ID. |
| P0 | Current authored proof invalidated without touching statement/model, after emitting a valid named artifact, for both first-order and dependent groups. | Project-bound replay rejects; detached replay of the old proof still checks. A replacement valid proof of the identical proposition may match. |
| P0 | Extend the same-manifest-name group replay test with imported/dependent theorems, multiple named IDs per group, and the same local theorem spellings in each group. | Distinct artifacts; complete exact requirement association, isolated group selection, and unchanged-other-group replay. Mutating/reordering theorem association, source digest, or proposition must be rejected as appropriate, including a valid but different imported body. |
| P1 | One nominal family imported under multiple aliases (generic and concrete indexed carriers), used in staged and captured logic, with feasible constructors and an infeasible index. | Shared family identity but preserved per-alias carrier/constructor subset; wrong index or mixed private-family constructor rejected. |
| P1 | Re-import a captured alias with an equivalent explicit checked signature; then with an incompatible signature, different source name, or colliding authored declaration. Include default and custom entry and surviving-module imports. | Equivalent re-import retains original meaning; conflicts fail binding; staged runtime helper still executes only in the harness. |
| P1 | Pin E1 explicitly with a proof-free original and a staged-only alias to a displaced function, both absent and present as a staged export. | Record upstream/native admitted behavior; no silent claim that a noncaptured alias is an original-entry binding. |
| P1 | Combined prefix budget/size limits, malformed prefix, and deliberately invalid late authored theorem (including unreferenced one). | Fail closed without returning a partial successful theorem map; resource/unsupported failures remain distinct from proof rejection where diagnostics support it. |

For any future staged artifact feature, additionally test that swapping
original and staged source-model digests or changing a captured body
while keeping the current theorem true cannot match the previous
artifact. Until such a feature exists, that composition identity can be
tested at the internal model boundary, not claimed as a supported
staged CLI replay workflow.

## Conclusion

The merged native path has the intended separate-session semantics:
original executable declarations are retained structurally, staged
globals are renamed, sharing is restricted to exact checked non-displaced
nominal definitions (and the fixed generated builtin library), captured
aliases are not rebound to staged bodies, and a complete fresh
environment plus current authored evidence must pass the kernel.
Group-local theorem IDs and exact full-target batch selection avoid
cross-package theorem-name confusion in replay.

The remaining recommendations concern sharper regression coverage,
explicit inherited capture limits, resources and scope of assurance.
No new mathematical acceptance defect was established by this review.
Fresh focused tests and authoritative repository proof gates remain
necessary before upgrading the experimental verdict.
