# Verify laws and proofs

Use `meshc verify` to check pure code. Write the requirements and proofs in
Mesh. Keep runtime tests for behavior outside the proof model and to replay
reported counterexamples on the executable.

## Choose a verification form

| Need | Form | Checker |
| --- | --- | --- |
| Compare a pure scalar function with an independently stated expected result | `.law` file with `law name(...) -> ResultType do ... end` | Z3 4.15.7 for supported `Int` and `Bool` arguments and results |
| Prove a result law about a recursive function | Result law with a same-file `proof name do ... end` | Lean 4.36.0 |
| State a property such as idempotence or sortedness, or reuse a lemma | `.law` file starting with `logic`, with paired `theorem` and `proof` declarations | Lean 4.36.0 |
| Require proof evidence in ordinary code | `logic do ... end` in a `.mpl` file (or inline `module ... do ... end`) and `Proof<...>` annotations | Lean 4.36.0 during build and test |

Set `MESH_VERIFY_Z3` or `MESH_VERIFY_LEAN` to the trusted executable, or
put the pinned checker on `PATH`. Independent proof replay with `--verdict`
runs `lean --print-prefix` and invokes `<prefix>/bin/leanexport` and
`<prefix>/bin/con-leche --verified --jobs=1 Proof.ndjson` (never searching
`PATH`), clears `LEAN_PATH`, `LEAN_SRC_PATH`, and `LEAN_SYSROOT`, and pins
Lean commit `611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9` and export format
`3.1.0`.

## Opt in to native verification

The default reference backend above is unchanged. For admitted automatic
scalar laws, authored scalar and concrete list proofs, and named first-order
or dependent theorems, the experimental native backend works without
external checkers:

```sh
meshc verify . --backend native --json
meshc verify . --backend native --verdict --json
MESH_VERIFY_BUILD_BACKEND=native meshc build .
MESH_VERIFY_BUILD_BACKEND=native meshc test .
```

Ordinary native checking reports `native_checked`; `--verdict` requires both
native evidence checkers to accept the same evidence (`native_second_checker`),
including when no artifact is emitted. If either requested checker rejects
or exhausts its budget, the obligation stays `unverified`. No fallback to
Lean or Z3 occurs. The scope is restricted, not all reference proof forms.
The build/test gate checks embedded proofs only; unset the variable or set
it to `reference` to restore the default.

The checkers share translation and parts of the typed semantics. Their
agreement does not prove faithful compiler extraction or arbitrary native
execution, and the Rust implementation is not formally verified. The native
preview is still being qualified for a default and release rollout.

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

Run `meshc verify . --verdict` with both checkers available for this project.
`--verdict` rechecks Mesh-authored proofs with ConLeche while automatic result
laws still use Z3. `refl` proves equality by reduction, and `exact` applies a
term with the required type. `witness` supplies the value in an existential.
Proofs can apply theorems from other discovered `logic` files in the package.

The existential still holds at budget `1` if you cap the implementation at
`8`. The result law catches the regression outside that witness. Both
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
- Run `meshc verify . --verdict --emit-proof .proof-artifacts` to check
  required theorem exports with ConLeche. `--emit-proof` creates the directory
  if absent, writes SHA-256-named files (`Proof_<sha256>.lean` and, with
  `--verdict`, `Proof_<sha256>.ndjson`), and fails rather than overwriting an
  existing file with different content. Replay each export with
  `con-leche --verified path/to/artifact.ndjson`. Regenerate the receipt
  after changing the implementation, law, or proof.
- Explicitly run `meshc verify` for standalone `.law` files. `meshc check`
  skips Lean proof verification entirely. `meshc build` and `meshc test` check
  embedded `.mpl` proofs (including application-entry proofs and entry lemmas
  for test support) with Lean only (`verdict: false`), so run `meshc verify --verdict`
  for ConLeche replay.

For native artifacts, opt in to export and independent replay:

```sh
meshc verify . --backend native --verdict --emit-proof .proof-artifacts
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
```

Use the actual SHA-256-named artifact filename. Named theorems form a complete
batch per package program; result laws have individual artifacts. Detached
replay checks the recorded evidence, not the current source. Project-bound
replay checks the current model and exact requirement identities, including
current authored evidence. Add `--preserve <inventory.json>` with `--project`
to compare the whole project inventory. Replay checks one selected law or
batch, not all laws. Version 2 artifacts bind admitted models; regenerate
older experimental artifacts. The repository also has the standalone
`mesh-proof-replay` binary for detached replay without LLVM.

`verified` means the checker accepted the property over the supported
model. `falsified` returns a concrete disagreement for automatic result
checking. `unverified` gives the rejected proof, unsupported operation,
missing checker, or exhausted budget. `unsupported_at` in JSON locates
unsupported expressions, falls back to the explicit `proof` location when one
exists, and is omitted for automatic result laws without an explicit `proof`
when the error carries no expression location. `MESH_VERIFY_TIMEOUT_MS`
(unsigned 32-bit integer) overrides defaults of `5000` ms for Z3 and `30000` ms
for Lean. Verification succeeds when it checks at least one law and every
discovered law verifies. See [diagnostics](diagnostics.md) for `V*`,
`P02*`/`P03*`, and `E0095` through `E0100`.

Model only supported pure, total operations. Integer `/` and `%` fail
verification in both Z3 and Lean, and effects fail even on dead branches.
An effect or foreign call in a transitive dependency can prevent verification.
Lean rejects `case` guards and `resource`/`Plaintext<T>` types. The compiled
proof model supports dependent cases with one Nat index and explicit, unguarded
constructor arms. Mesh `Int` uses wrapping 64-bit arithmetic and signed
comparisons. Proof-side `Nat` represents natural numbers. The proof check
permits Lean's `propext` axiom. A report naming other axiom dependencies
is `unverified`. A verified proof applies to the translated checked code,
with native behavior depending on the runtime and lowering. Keep the
[verification limits and CI workflow](https://meshlang.dev/docs/laws-and-proofs/#preserve-requirements-in-ci)
at hand when deciding what a result proves.
