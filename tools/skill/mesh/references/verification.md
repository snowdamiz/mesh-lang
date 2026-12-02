# Verify laws and proofs

Use `meshc verify` to check pure code. Write the requirements and proofs in
Mesh. Keep runtime tests for behavior outside the proof model and to replay
reported counterexamples on the executable.

## Choose a verification form

| Need | Form | Checker |
| --- | --- | --- |
| Compare a pure scalar function with an independently stated expected result | `.law` file with `law name(...) -> ResultType do ... end` | Native scalar checker for supported `Int` and `Bool` arguments and results |
| Prove a result law about a recursive function | Result law with a same-file `proof name do ... end` | Native proof checker |
| State a property such as idempotence or sortedness, or reuse a lemma | `.law` file starting with `logic`, with paired `theorem` and `proof` declarations | Native proof checker |
| Require proof evidence in ordinary code | `logic do ... end` in a `.mpl` file (or inline `module ... do ... end`) and `Proof<...>` annotations | Native proof checker during build and test |

<a id="opt-in-to-native-verification"></a>

## Native verification and the reference path

The native-by-default compiler checks admitted automatic scalar laws,
authored scalar and concrete list proofs, and named first-order or
dependent theorems without external checkers:

```sh
meshc verify . --json
meshc verify . --verdict --json
meshc build .
meshc test .
```

Ordinary native checking reports `native_checked`; `--verdict` requires both
native evidence checkers to accept the same obligation and evidence
(`native_second_checker` on success), for automatic scalar laws as well as
authored proofs, including when no artifact is emitted. Neither native
path invokes an external checker. If either requested checker rejects
or exhausts its budget, the obligation stays `unverified`. No fallback to
Lean or Z3 occurs. The scope is restricted, not all reference proof forms;
the second checker may reject proofs the primary checker supports.
The build/test gate checks embedded proofs only, with ordinary acceptance.

To retain the reference path explicitly during transition:

```sh
meshc verify . --backend reference --json
MESH_VERIFY_BUILD_BACKEND=reference meshc build .
MESH_VERIFY_BUILD_BACKEND=reference meshc test .
```

For reference checking, set `MESH_VERIFY_Z3` (Z3 4.15.7) or
`MESH_VERIFY_LEAN` (Lean 4.36.0) to the trusted executable, or put the
pinned checker on `PATH`. Reference `--verdict` for authored proofs runs
`lean --print-prefix` and invokes `<prefix>/bin/leanexport` and
`<prefix>/bin/con-leche --verified --jobs=1 Proof.ndjson` (never searching
`PATH` for those two tools), clears `LEAN_PATH`, `LEAN_SRC_PATH`, and
`LEAN_SYSROOT`, and pins Lean commit
`611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9` and export format `3.1.0`.
Automatic reference result laws still use Z3 even with `--verdict`.
No proof checker is needed at runtime.

Older versions keep their own defaults. For the opt-in native preview,
use `--backend native` and `MESH_VERIFY_BUILD_BACKEND=native` explicitly.
Unset the variable to restore the installed compiler's default.

The native checkers share translation and parts of the typed semantics.
Their agreement does not prove faithful compiler extraction or arbitrary
native execution. Formal checks concern abstract judgments; the Rust
implementation is not formally verified.

## State a scalar policy independently

Save this function in `policy.mpl`.

```mesh
pub fn retry(status :: Int, left :: Int) -> Bool do
  let eligible = case status do
    429 -> true
    503 -> true
    _ -> false
  end
  eligible && left > 0
end
```

Save the expected decision in `laws/retry.law`.

```text
from Policy import retry

law retry(status :: Int, left :: Int) -> Bool do
  case status do
    429 -> left > 0
    503 -> left > 0
    _ -> false
  end
end
```

Run `meshc verify . --list --json` to confirm the intended declaration is
bound. Then run `meshc verify . --json` and check that the law reports
`verified`. The project can be a library without `main.mpl`. A package allows
at most one result law per `(module, function, arity)`, and overloaded
functions with explicit result-law proofs must live in separate `.law` files.
For a private function in the same package, a result law can use
`from Policy import private retry`.

To check the boundary, append `&& left <= 8` to the implementation and
rerun verification. Expect exit 1 and `falsified`. Replay `inputs` against
the compiled function and compare `expected` with `actual`. Restore the
implementation and rerun verification.

## Bind a result law that refers to a public nominal type

A context import is distinct from a target import. Each context line selects
one public type from its declaring module in the same package or a directly
declared relative path dependency. It supplies
the checked type definition, including its public constructors, to the
expected expression:

```text
context from Policy import State
context from Policy import Decision
from Policy import assess

law assess(state :: State, bytes :: Int) -> (State, Decision) do
  if bytes > state.remaining do
    (state, Deferred(1))
  else
    (State { remaining: state.remaining - bytes }, Accepted)
  end
end
```

This example assumes that ordinary `Policy` source declares public `State`
(a struct with `remaining :: Int`), `Decision` (a sum type with `Accepted`
and `Deferred(Int)`), and the matching public function. Context imports
precede laws, use one type per line, and apply to every result law in that
file. They are not law targets. They do not expose the rest of the module's
exports, private declarations or functions.

Contextual result laws first bind the exact checked source declarations
and type-check the expected body. They accept unambiguous public,
non-generic structs and ordinary sum types in importable modules of the
target's package or an ordinary source-file module of a direct, declared
relative path dependency. For a type from another module, select its actual
declaring module, not a module that merely imports it. A dependency selection
must match its uniquely loaded manifest edge, package name and graph owner.
The target's ordinary checked
registry must contain the same layout. Fields and signatures may use
`Int`, `Bool`, `String`, `Bytes`, `Float`, tuples, explicitly selected
nominal types, and the concrete builtin applications `Option<T>`,
`Result<T, E>`, `List<T>`, `Set<T>`, `Map<K, V>`, and `Queue<T>`.
Explicitly import every nominal type in these layouts; import order does
not matter. The law signature must exactly match the checked target.
Use ordinary unqualified type and constructor spellings in the expected
expression. Duplicate/ambiguous type or constructor names, aliases as
context imports, resource types, plaintext types, schemas, indexed/generic
types, private or unauthorized dependency declarations, transitive-only,
Git or registry dependency contexts, and function imports are not supported. Trait
imports are not included. A private target still requires an explicit
private *target* import; context imports are public-only.

For a single result law without a premise, explicitly select an ordinary
public function in the target's own module with
`helper from Module import name`. This is a separate law-file-only
selection, never a target import, alias, public export, or proof dependency.
Existing explicit non-target private imports retain their restricted
meaning. A helper-bearing law must check its exact source declaration,
signature, selected context and actual/expected native call identities
before model refusal; admitting these bindings never grants proof or
replay acceptance. A bare public target import still requires its own law.

`meshc verify . --list --json` binds and checks the expected expression and
includes the resolved module, type names and checked layouts in its
requirement digest. External selections also bind the declaring package
identity and manifest edge, including its package-relative source path.
Changing a selected field or constructor changes this digest; the existing
digest for local-only contexts and laws without context is unchanged.

Semantic binding does not extend the proof model. Valid cross-module
nominal selections (including direct dependency owners), concrete queues,
and Float values can be listed, but the current contextual proof model does
not admit them. A verification
run must first
validate the declaring module's real MIR layout, the target and isolated
law's lowered signatures and layouts, and any selected checked premise.
Only after those checks can a law without an authored proof report
`V0003` (unsupported model). Malformed bindings, native correspondence
failures, rejected proofs, and replay failures are not model limitations.

A conditional result law may select one actual compiled predicate with
`premise <law> from <Module> import <predicate>`, before the law declaration.
The predicate must be a distinct public non-generic function in the target's
own package module, take exactly the target's positional argument types, and
return `Bool`. It is not imported into the expected body's scope. A scalar
conditional law needs no nominal context imports. The initial predicate
fragment is closed and call-free: scalar literals and operations, selected
record projections, named parameters, simple unannotated lexical lets, and
conditionals with both branches. Calls (including discarded initializers),
nonlocal values, recursion, effects, division/remainder, and early returns
remain unsupported.

For example:

```mesh
from Policy import select
premise select from Policy import eligible
law select(enabled :: Bool, value :: Int) -> Int do
  value
end
proof select do
  cases enabled do
    false -> premise_false
    true -> refl
  end
end
```

Here ordinary compiled `eligible` must return false when `enabled` is false;
`select` must return `value` whenever its selected predicate returns true.
The check is a closed theorem quantifying the same source arguments, followed
by the logical premise `eligible(args) = true`, implying the actual result
equals the expected result. The case split refines the entire implication.
`premise_false` is permitted only in a conditional authored proof, and the
checker must establish that the exact branch's premise gives `false = true`
before it can discharge the branch. It supplies no arbitrary assumption.
A true or unresolved predicate in that branch is not sufficient. Refl still
requires actual and expected result equality in its branch.

The conditional requirement identity includes the canonical checked predicate
declaration and its selected layout and source identity; adding, removing,
changing or redirecting the premise is a preservation change. The project
model includes all three distinct executable roots. Native and independent
checks and current-project replay use the closed theorem and exact current
model and authored proof; detached replay does not check a project.
Unconditional result laws retain their existing requirement and pair-root
identity. This total-result fragment does not establish an application's
reachability invariant, nor prove equality or successful return for partial
computations.

**A listed or admitted contextual law is not verified.** During verification,
the compiler attempts to lower the expected body in a standalone namespace
and validate the checked owner and selected declarations against both
checked registries and concrete MIR. Every selected layout must agree in
the defining module, all emitted copies and the isolated law, including
constructor counts, tags, payload storage and concrete builtin sum
fallbacks. The independently checked actual and expected signatures
must agree with their native parameter and result representations.
The proof model remains
restricted to `Int`, `Bool`, tuples and selected concrete nominal families
with scalar/tuple fields. Only after successful source binding and concrete
representation validation can a law without an authored proof receive
V0003 for a newly bound signature or field type outside that model.
A selected premise must also pass actual lowered predicate admission in
the existing total subset, including its parameter types and needed
families, before that refusal is possible. A malformed native layout,
representation mismatch or unadmitted predicate is V0002, never V0003.
Invalid source declarations, body type errors, generic nominal imports,
and unbound references are binding/type errors, not V0003.
An authored proof that cannot be checked, failed model extraction, and
failed project-bound replay remain unverified (V0002 or the specific
proof/replay diagnostic). No evidence is emitted for these refusals.
Admission alone still never satisfies the requirement.

The restricted authored-result route requires a proof:

```text
proof choose do
  cases allow do
    false -> refl
    true -> refl
  end
end
```

For a law named `choose`, `allow` must be a Bool parameter of that law.
Use `refl` only when the two admitted bodies really are definitionally
equal. The initial route accepts `refl` and cases of
available Bool parameters, including nested splits on distinct parameters.
The entire retained executable model must be total, division-free and
nonrecursive: Int/Bool values, selected concrete nominal values, tuples
with at least two fields, supported wrapping Int/scalar operations, lexical
bindings, projections, constructors, conditionals and dependency-ordered
concrete calls. Matches must have one irrefutable pattern, or cover each
Bool/tag once with irrefutable fields; other pattern matrices are out of
scope. Discarded initializers, helpers and every branch are checked as well.
Lists, Unit intermediates, rigid or indexed forms, division, remainder,
early returns, effectful calls and other proof forms are not supported.

The reference route renders the admitted model, then checks the actual
versus expected equality with Lean (and ConLeche for `--verdict`). The
native route translates that very same typed model into the dependent
core, checks the universally quantified equality of the two distinct
root applications with the authored evidence, and checks the independent
dependent checker for `--verdict`. Neither backend falls back to another.
Missing proof, unsupported model or unsupported proof forms remain
`LawUnverified` (V0002); a rejected authored proof is not a verified law.

Native emission uses the existing dependent proof artifact with one
public/private requirement and the checked project-model digest. Replay
with `--project` repeats binding, type checking, admission, translation
and checking the current authored proof before matching the saved
requirement and complete ordered declaration model. Detached replay
checks saved evidence only, not current project applicability. Existing
laws without context retain their verification forms.

This source candidate requires hosted qualification with both backends,
independent verdicts, compiled regressions and project-bound replay before
it can be treated as supported. It adds neither reachable-input implication
nor signed division/remainder or early-return semantics, and cannot yet
establish a quota transition that requires those features.

## Prove a named property

Save these theorems in `laws/retry-properties.law` beside the result law.

```text
logic
from Policy import retry

theorem accepts_429() do retry(429, 1) == true end
proof accepts_429 do refl end

theorem some_429_may_retry() do
  exists left :: Int do retry(429, left) == true end
end
proof some_429_may_retry do
  witness 1 do exact accepts_429() end
end
```

Run `meshc verify . --verdict` to have both native checkers check the
evidence for this project's result law and authored proofs.
`refl` proves equality by reduction, and `exact` applies a term with the
required type. `witness` supplies the value in an existential. Proofs can
apply theorems from other discovered `logic` files in the package.

The existential still holds at budget `1` if you cap the implementation at
`8`. The result law catches the regression outside that witness. Both native
checkers support the scalar equality and Boolean expressions in this policy.

In a standalone `logic` file, `logic` must stand alone on the first
non-comment line, and imports must precede declarations. Every logic file or
`logic do` block needs at least one declaration, the combined package logic
program needs at least one `theorem`, and theorem names must be unique
package-wide. Declarations also include `inductive Name(params) -> Kind do ... end`
and proof-side `fn name(params) -> Ret do ... end`; terms include `forall`,
`exists`, `=>`, lambdas (`fn x :: T -> ... end`), `let`, and `(val : Ty)`.

Tactic blocks use `do ... end` wrappers: `intro`, `witness`, `rewrite`,
`change`, `unfold`, `left`, `right`, `split do p1, p2 end` (comma-separated),
`branch` (`yes(h) -> ...` before `no(h) -> ...`), `cases` (empty `cases h do end`
for uninhabited elimination), and `induction` (at least one arm). Write `goal`
to inspect an open obligation; it leaves the theorem `unverified`. Legacy
result-law `proof` blocks support only `refl`, `exact <ident>`,
`congr List.cons(<head>), <hyp>`, `induction <var> do [] -> ... head :: tail, ih -> ... end`
(`[]` first), and `cases <var> do false -> ... true -> ... end` (`false` first).

Import the actual compiled declaration in the law. Standalone `logic` files
cannot import `private` or overloaded functions. Use typed imports such as
`from Trees import mirror(Tree<Int>) -> Tree<Int> as mirror_int` or
`from M import T<Concrete> as Alias` to select a specialization. The verifier
requests concrete specializations for unconstrained generic functions
automatically, whereas trait-constrained generic functions must already have a
matching checked instantiation in the project. Import an unconstrained generic
without a signature to check its supported parametric body. The proof passes
the type and Nat indices explicitly, as in `copy(T, n, values)`. Use
`Type.Variant(...)` for sum constructors and `Type.mk(...)` for struct
construction in logic.

For checked examples of typed data, induction, dependent pairs, and user
inductives, follow the [proof tutorial](https://meshlang.dev/docs/laws-and-proofs/#state-a-theorem-and-reuse-its-proof).
The [recursive result-law example](https://meshlang.dev/docs/laws-and-proofs/#prove-a-recursive-list-function)
shows legacy `law` and `proof` syntax for structural list recursion. The
[compiled sort example](https://meshlang.dev/docs/laws-and-proofs/#prove-a-compiled-sort)
proves signed order and preservation of element multiplicity.

## Use checked proof evidence in ordinary Mesh

Save this as `main.mpl` in a separate project.

```mesh
logic do
  pub theorem add_zero(n :: Nat) do n + 0 == n end
  proof add_zero do
    induction n do
      Nat.zero -> refl
      Nat.succ(previous, ih) -> refl
    end
  end
end

fn accept_two(evidence :: Proof<NatEq<2, 2>>) -> Int = 2

fn main() do
  println("#{accept_two(add_zero(2))}")
end
```

Run `meshc build . --output example`, then `./example`. Expect `2`.
Changing the theorem call to `add_zero(3)` fails type checking. An invalid
embedded proof fails the build before it emits a new executable.

Import a closed `pub theorem` as a value. Call a parameterized theorem
with static Nat arguments and any required proof premises (parameterized
theorems are not first-class values, `E0100`). Use `Proof<Predicate<Index>>`
or `Proof<Module.Pred<Index>>` for supported named propositions, or
`Proof<NatEq<Left, Right>>` for direct Nat equality (`NatAdd`, `NatSub`, and
`NatMul` are valid inside `Proof<NatEq<...>>` and rejected in indexed data
arguments such as `Vec<T, ...>`). `Proof` is reserved (`E0097`). Indexed data
declares `n :: Nat` on sum types, sum variants, and non-`impl` functions, and
every constructor index parameter must appear in its result type. The Nat
index and proof evidence carry no native payload; expressions that compute an
evidence argument still run. See the [indexed vector and evidence tutorial](https://meshlang.dev/docs/laws-and-proofs/#use-proofs-in-a-mesh-program).

## Discover, preserve, and replay requirements

- Run `meshc verify . --list --json` before editing. Mesh discovers visible
  `.law` files recursively and includes embedded theorems. Set
  `[verify].law_roots` in `mesh.toml` to select sidecar directories (rejects
  empty lists, symlinks, `..`, absolute paths, and root `build`/`dist`/`target`).
  Hidden directories, build output, and nested packages are excluded by default.
  Top-level `--json` keys are `schema_version`, `law_roots`, `laws`, and `preservation`.
- Exit codes are `0` (all laws verified, or non-empty `--list`), `1` (any
  verification, preservation, binding, or empty-inventory `V0002` failure), and
  `2` (invalid CLI arguments such as combining `--list` with `--preserve`,
  `--emit-proof`, or `--verdict`).
- To protect a baseline in CI, use the same trusted compiler to inventory
  the trusted checkout with `meshc verify . --list --json`, then verify
  the candidate with `meshc verify . --preserve <inventory.json>`. `--preserve`
  rejects empty baselines and expects `schema_version: 1`. Store the inventory
  outside the candidate's writable checkout. A moved file can retain the same
  requirement. Dropping the law, rebinding its target, or changing its
  requirement digest fails preservation.
- For reference proof exports, run
  `meshc verify . --backend reference --verdict --emit-proof .reference-proof-artifacts`
  to check required theorem exports with ConLeche. Reference `--emit-proof`
  creates the directory if absent, writes SHA-256-named files
  (`Proof_<sha256>.lean` and, with `--verdict`, `Proof_<sha256>.ndjson`),
  and fails rather than overwriting an existing file with different content.
  Replay existing reference exports with
  `con-leche --verified path/to/artifact.ndjson` using the pinned reference
  toolchain. Automatic reference result laws still use Z3. Regenerate
  evidence after changing the implementation, law, or proof.
- Explicitly run `meshc verify` for standalone `.law` files. `meshc check`
  skips proof verification entirely. `meshc build` and `meshc test` check
  embedded `.mpl` proofs (including application-entry proofs and entry lemmas
  for test support) with ordinary acceptance (`verdict: false`), so run
  `meshc verify . --verdict` for independent native acceptance, or
  `meshc verify . --backend reference --verdict` for ConLeche rechecking
  of reference proofs.

Export native evidence and replay it independently without external tools:

```sh
meshc verify . --verdict --emit-proof .proof-artifacts
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
```

Use a fresh export directory; even a failed run can leave checked artifacts.
Use the actual SHA-256-named artifact filename. Named theorems form a complete
batch per package program; result laws have individual artifacts. Detached
replay checks the recorded evidence, not the current source. Project-bound
replay checks the current model and exact requirement identities, including
current authored evidence. Add `--preserve <inventory.json>` with `--project`
to compare the whole project inventory. Replay checks one selected law or
batch, not all laws. Artifact version 2 binds admitted models; version 1
preview artifacts and unsupported version combinations are rejected.
Regenerate them with compatible tools. Model and semantics versions are 1;
evidence and verifier versions are 2 for automatic scalar and dependent
artifacts and 1 for first-order and list artifacts. The requirement
inventory remains version 1. Native replay does not consume reference
exports. The repository also has the standalone
`mesh-proof-replay` binary for detached replay without LLVM.

`verified` means the checker accepted the property over the supported
model. `falsified` returns a concrete disagreement for automatic result
checking. `unverified` gives the rejected proof, unsupported operation,
missing checker, or exhausted budget. `unsupported_at` in JSON locates
unsupported expressions, falls back to the explicit `proof` location when one
exists, and is omitted for automatic result laws without an explicit `proof`
when the error carries no expression location. `MESH_VERIFY_TIMEOUT_MS`
(unsigned 32-bit integer) overrides defaults of `5000` ms for automatic
result laws and `30000` ms for authored proofs (Z3 and Lean, respectively,
on the reference path). Verification succeeds when at least one law exists,
all discovered laws verify, and any requested preservation passes. See [diagnostics](diagnostics.md) for `V*`,
`P02*`/`P03*`, and `E0095` through `E0100`.

Model only supported pure, total operations. Integer `/` and `%` fail
verification in the reference Z3 and Lean paths, and effects fail even on
dead branches.
An effect or foreign call in a transitive dependency can prevent verification.
Reference Lean checking rejects `case` guards and `resource`/`Plaintext<T>` types. The compiled
proof model supports dependent cases with one Nat index and explicit, unguarded
constructor arms. Mesh `Int` uses wrapping 64-bit arithmetic and signed
comparisons. Proof-side `Nat` represents natural numbers. The reference proof check
permits Lean's `propext` axiom. A reference report naming other axiom
dependencies is `unverified`. A verified proof applies to the translated checked code,
with native behavior depending on the runtime and lowering. Keep the
[verification limits and CI workflow](https://meshlang.dev/docs/laws-and-proofs/#preserve-requirements-in-ci)
at hand when deciding what a result proves.
