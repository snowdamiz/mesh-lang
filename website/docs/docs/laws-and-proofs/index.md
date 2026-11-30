---
title: Laws and Proofs
description: Write Mesh laws and mathematical proofs, verify pure functions with Z3 and Lean, require proof evidence in types, and preserve requirements in CI.
socialImage: /og-laws-and-proofs-v1.png
socialImageAlt: "Mesh social card reading ‘Laws and proofs. Beyond tests.’ State what pure code must do. Prove that the implementation satisfies it."
---

# Laws and Proofs

Mesh lets you state what pure code must do, then check the implementation
against that requirement. Write laws and proofs in Mesh and run
`meshc verify` to verify them.

## How laws differ from tests

A [test](/docs/testing/) runs the implementation with concrete inputs and
checks what happens. A passing test suite gives evidence about the cases
it exercised. Even a suite that generates thousands of inputs may miss a
case that violates the requirement.

A **law** states an expected result or a property independently of how
the implementation computes it. A **proof** establishes the stated
property for the modeled code, rather than checking a sample of inputs.
For example, instead of testing that a sort works on a few lists, you can
[prove](#prove-a-compiled-sort) that it returns a sorted list with the
same elements and the same number of occurrences of each element, for
every input list of integers.

This is useful when an AI writes or changes an implementation: retain
the laws as the specification, let the implementation and proof change,
and [check that CI preserves and verifies the requirements](#preserve-requirements-in-ci).

A proof is only about the requirement you actually state and the supported
model of the code. Keep tests for native execution, effects, integration
behavior, and requirements outside that model.

## Choose a verification form

| What to check | Form | Default checker |
| --- | --- | --- |
| A pure scalar function agrees with an independent expected result | [Result law](#run-the-retry-law) in a `.law` file | Z3 for supported `Int` and `Bool` laws |
| A recursive function agrees with its law | [Result law with a proof](#prove-a-recursive-list-function) | Lean |
| A named property, such as sortedness, or a reusable theorem | [Theorems and proofs](#state-a-theorem-and-reuse-its-proof) in a `.law` file starting with `logic` | Lean |
| A function requires checked evidence before it can be called | [Indexed types and proof-bearing functions](#use-proofs-in-a-mesh-program) in `.mpl` files | Lean during build and test |

### Do I need Z3 or Lean?

Write the laws and proofs in Mesh, not in Z3 or Lean. Mesh translates the
checked code and requirements into a model and, by default, invokes an
external checker to establish the result:

- **Z3 4.15.7** automatically checks supported scalar result laws. It looks
  for an input where the implementation and law disagree; if none exists
  in the model, the law verifies. Otherwise it can report a counterexample.
- **Lean 4.36.0** checks the proof of a theorem or a result law when you
  supply a Mesh proof. It is also required during build and test when
  compiling embedded proofs.

For the default reference backend, install only the checker your project
needs. Neither is bundled with the standard Mesh installer, and ordinary
builds and tests without embedded proofs do not need either tool. Standalone
`.law` files must be verified explicitly with `meshc verify`; `--list` can
discover them without a checker.
If a required checker is missing or has the wrong version, verification
reports `unverified`, not `verified`. A failed embedded proof check stops
the build or test. Compiled executables do not need the checkers at runtime.

Put the appropriate executable on `PATH`, or use `MESH_VERIFY_Z3` or
`MESH_VERIFY_LEAN` to select it. For the optional independent
[`--verdict` recheck](#recheck-and-export-proofs) on the reference backend
(default or explicit `--backend reference`), you also need `leanexport`
and `con-leche` for Mesh-authored proofs.

Start with the retry example below for automatic result-law verification.
For proofs written in Mesh, continue with the recursive examples and
named theorems. Libraries can verify laws without an executable entrypoint.
When overloaded functions need explicit result proofs, put each overload's
law and its proof together in a separate `.law` file.

Run `meshc verify` explicitly for standalone `.law` files: an ordinary
build or test checks embedded proofs, but does not by itself verify
sidecar laws. For the offline guide, run `meshc guide verification`.
See [environment variables](/docs/environment-variables/#compiler-and-tools)
for checker paths and timeouts.

### Try the native verification preview

`meshc verify . --backend native` explicitly selects the experimental native
backend instead of the default reference backend (`--backend reference`).
The integrated candidate admits supported automatic `Bool` and signed 64-bit
`Int` result laws, authored scalar result-law proofs (nonrecursive definitions
with `refl` and Bool `cases`), concrete list result-law proofs with restricted
structural induction, and named first-order and dependent logic. Its admitted
examples include checked imports, generic `Tree` proofs, indexed vectors,
`Nat` cases and induction, and the compiled insertion sort fixture below. This is a
restricted fragment, not all Mesh proof syntax or arbitrary compiled code.
Ordinary native verification does not need Z3 or Lean for admitted
obligations. Unsupported constructs and failed checks remain unverified;
the native backend does not silently fall back to the reference backend. Named
theorems are checked and exported as separate complete package batches;
project-bound replay matches the selected package's full theorem target set.
Preservation still compares the whole project inventory.
The examples in this guide use the default reference checks unless
explicitly opting in.

To request an independent native verdict, explicitly select:

```sh
meshc verify . --backend native --verdict --json
```

For all admitted automatic scalar, authored scalar/first-order, concrete
list and dependent obligations, the intended preview contract requires the
primary and the corresponding independently implemented second native
checker to accept the same current obligation and evidence, even without
export. Success reports `native_second_checker` assurance rather than
ordinary native verification's `native_checked`. Neither Lean nor Z3
(nor `leanexport` or `con-leche`) is required. Rejection or exhaustion of
either checker leaves the obligation unverified, not verified with reduced
assurance. [Native artifact replay](#replay-native-scalar-evidence) with
`--verdict` uses both checkers on the recorded evidence instead.

The checkers share compiler extraction and parts of the syntax and semantic
infrastructure, including the scalar typed model, circuit construction and
certificate representation. Neither path independently establishes the
correctness of compiler translation or all native execution, or claims
general equivalence to the reference checkers.

Embedded proofs still use Lean by default. To opt in to the native
embedded proof gate, use:

```sh
MESH_VERIFY_BUILD_BACKEND=native meshc build .
MESH_VERIFY_BUILD_BACKEND=native meshc test .
```

Unset the variable or set it to `reference` to use the default again.
Build and test check embedded proofs, not standalone `.law` files; run
`meshc verify` separately. This gate does not request `--verdict`.

Focused qualification of the offline fresh native verdict is still pending,
including full end-to-end validation of the dependent second checker. This
preview is not a complete offline proof implementation, a formally verified
Rust checker, or a qualified release, and the default remains unchanged.
The repository's four formal checks cover abstract scalar evidence,
first-order proof, list proof and dependent proof judgments, not the
executable Rust implementations or compiler extraction.

## Run the retry law

In an empty project directory, save the implementation as `policy.mpl`.

```mesh
pub fn retry(status :: Int, left :: Int) -> Bool do
  (status == 429 || status == 503) && left > 0
end
```

Create `laws/http/eligibility.law` with the expected result.

```law
from Policy import retry

law retry(status :: Int, left :: Int) -> Bool do
  case status do
    429 -> left > 0
    503 -> left > 0
    _ -> false
  end
end
```

For a private function in the same package, write
`from Policy import private retry` in the law. The function retains its
visibility in application imports.

List the resolved target without a solver.

```sh
meshc verify . --list
```

Put Z3 4.15.7 on `PATH` or set `MESH_VERIFY_Z3` to your trusted Z3 executable.
Then run `meshc verify .`. The result is `verified`. Builds and tests run
without Z3. Set `MESH_VERIFY_TIMEOUT_MS` to change the default solver budget of
5,000 milliseconds per law.

Append `&& left <= 8` to the implementation's expression and run
`meshc verify . --json` again. The command exits with code 1 and reports
`falsified`. The report's `inputs`, `expected`, and `actual` fields show a
counterexample. Call the compiled function with the reported inputs to replay
it. For instance, at status 429 with a budget of 9, the law expects `true` and
the capped function returns `false`. Restore the original implementation and
run `meshc verify .` again.

## Prove a recursive list function

Include a `proof` block in the same `.law` file as its matching `law`. Write
both in Mesh. Set `MESH_VERIFY_LEAN` to a trusted Lean 4.36.0 executable or
put it on `PATH`, then run `meshc verify .`.

Save this function as `flags.mpl`. It drops `false` values until the first
`true`.

```mesh
pub fn drop_false_prefix(xs :: List<Bool>) -> List<Bool> do
  case xs do
    [] -> []
    head :: tail ->
      if head do
        xs
      else
        drop_false_prefix(tail)
      end
  end
end
```

Save the law and its proof as `laws/flags.law`.

```law
from Flags import drop_false_prefix

law drop_false_prefix(xs :: List<Bool>) -> List<Bool> do
  case xs do
    [] -> []
    head :: tail ->
      if !head do
        drop_false_prefix(tail)
      else
        xs
      end
  end
end

proof drop_false_prefix do
  induction xs do
    [] -> refl
    head :: tail, ih ->
      cases head do
        false -> exact ih
        true -> refl
      end
  end
end
```

`xs` names the list parameter in the law. `induction` gives the nonempty
branch the element, tail, and induction hypothesis. `cases` splits a
Boolean value into its two possible values. `refl` checks equality by
reduction. `exact ih` applies the induction hypothesis after reduction.
Run `meshc verify .` and expect `verified`. Change the implementation's
`true` branch to return `[]`. The proof will fail because that branch
must preserve the nonempty list.

For a recursive append, `congr List.cons(head), ih` uses an equality from
`ih` to prove that prepending the same `head` to each side preserves equality.

The kernel checks the proof against the modeled implementation and the law.
Result proofs support scalars, nested lists, and tuples. They accept direct
recursion that decreases a list argument to its tail. An unsupported
operation, missing checker, or rejected proof returns `unverified`. Use
`meshc verify . --list` to see proof locations without running a checker.

## State a theorem and reuse its proof

Start a `.law` file with `logic` to use named propositions. A theorem can
refer to checked functions, define proof-side functions and inductive types,
or apply a theorem proved elsewhere in the same package. The theorem name
identifies the requirement. Its statement can use equality, implication,
conjunction, disjunction, and universal or existential quantification.

The following file proves a property of the native function from the
preceding example. It also gives a witness for a dependent predicate.

```law
logic
from Flags import drop_false_prefix

theorem keeps_true_prefix(tail :: List<Bool>) do
  drop_false_prefix(List.cons(true, tail)) == List.cons(true, tail)
end

proof keeps_true_prefix do refl end

theorem predicate_has_witness(P :: Nat -> Prop, at_seven :: P(7)) do
  exists value :: Nat do P(value) end
end

proof predicate_has_witness do
  witness 7 do exact at_seven end
end
```

Add paired `theorem` and `proof` declarations with the same name. Refer to a
proved theorem by applying it to its arguments in an `exact` or `rewrite`
step. The checker infers declaration order from dependencies across the
package's discovered `logic` files. Give each theorem a unique name within
its package. Each dependency package has its own theorem names and logic imports.

Use `inductive` to define a proof-side datatype with type parameters or
value indices. The constructors of an indexed family specify their result
types.

```law
logic

inductive Vector(T :: Type) -> Nat -> Type do
  Empty() -> Vector(T, 0)
  Push(n :: Nat, head :: T, tail :: Vector<T, n>) -> Vector(T, Nat.succ(n))
end

theorem empty_is_reflexive(T :: Type, empty :: Vector<T, 0>) do
  empty == empty
end

proof empty_is_reflexive do refl end
```

Use `induction` for a structural proof and `cases` to analyze a value or a
hypothesis. An empty `cases` block eliminates a hypothesis with no possible
constructors. Use `branch` to prove the goal from each outcome of a
decidable proposition. The `yes(h)` and `no(h)` arms receive proofs of the
proposition and its negation. `unfold` expands the named definition in the
goal. `change` states an equivalent goal by computation, and `rewrite`
uses a proved equality. Use `goal` in an unfinished proof to print the
current obligation. The law still reports `unverified`.

Mesh `Int` uses signed comparisons and wrapping 64-bit arithmetic. Use
`Nat` for mathematical natural numbers. Write `(value : Type)` to fix a
term's type when inference needs it. A typed `let name :: Type = value`
binds a value for the following expression. Write `Prod<A, Prod<B, C>>` for
the type of a three-element tuple and `(a, (b, c))` for its value. With an
expected type such as `Sigma(fn x :: T -> Family(x) end)`, the type of a
pair's second component depends on the first.

## Bind compiled types and generic functions

Use separate `from Module import name` lines for a function and any
public nominal types in its theorem. Use `Type.Variant(...)` for sum
constructors and `Type.mk(...)` for struct fields in declaration order.
The checker uses the compiler's checked field types, layouts, and emitted
function bodies. It follows supported direct calls to pure helpers,
including private helpers.

To check one specialization, give the concrete type arguments or function
signature. An alias gives the theorem a short name for that specialization.

```law
logic
from Trees import Tree<List<Int>> as IntTree
from Trees import mirror(Tree<List<Int>>) -> Tree<List<Int>> as mirror_int
```

The verifier uses the exact checked types. For example, `Tree<List<Int>>`
and `Tree<List<Bool>>` can share a native layout while remaining distinct
types in the proof.

To prove a theorem for all type arguments, import the generic type and
function without arguments. Pass the type explicitly when you call the
function in a theorem.

```law
logic
from Trees import Tree
from Trees import mirror

theorem mirror_twice(T :: Type, tree :: Tree<T>) do
  mirror(T, mirror(T, tree)) == tree
end

proof mirror_twice do
  induction tree do
    Tree.Leaf(value) -> refl
    Tree.Branch(left, right, ih_left, ih_right) ->
      change Tree.Branch(mirror(T, mirror(T, left)), mirror(T, mirror(T, right))) == Tree.Branch(left, right) do
        rewrite ih_left do rewrite ih_right do refl end end
      end
  end
end
```

A universal native import requires an unconstrained generic function in
the supported pure fragment. The verifier compares its generic lowering
with every concrete specialization in the checked project. Use a concrete
signature when type constraints determine which code runs.

Native indexed functions can quantify over Nat indices as well as types.
For example, this `.law` file proves that a recursive `copy` preserves the
contents of a compiled `Vec<T, n>` at every length.

```law
logic
from Vector import Vec
from Vector import copy

theorem copy_preserves_contents(T :: Type, n :: Nat, values :: Vec<T, n>) do
  copy(T, n, values) == values
end

proof copy_preserves_contents do
  induction values do
    Vec.Empty -> refl
    Vec.Push(head, tail, ih) -> exact congr(Vec.Push(head), ih)
  end
end
```

The compiled proof model supports a dependent case over one Nat index
with explicit, unguarded constructor arms.

## Use proofs in a Mesh program

Declare indexed sums and proof-bearing functions in ordinary `.mpl` files.
`Vec<Int, 1>` and `Vec<Int, 2>` have the same native representation, but the
type checker distinguishes their lengths. In `Vec<T, Succ<n>>`, the index
tells the checker that only `Push` can occur.

```mesh
pub type Vec<T, n :: Nat> do
  Empty -> Vec<T, 0>
  Push<k :: Nat>(T, Vec<T, k>) -> Vec<T, Succ<k>>
end

logic do
  fn FitsTwo(size :: Nat) -> Prop do size == 2 end
  pub theorem allowed_two() do FitsTwo(2) end
  proof allowed_two do refl end
end

pub fn deliver<T, n :: Nat>(values :: Vec<T, Succ<n>>, witness :: Proof<FitsTwo<Succ<n>>>) -> T do
  case values do
    Push(head, _) -> head
  end
end
```

Save the module as `vector.mpl`. Import the checked theorem as a value in
`main.mpl`.

```mesh
from Vector import Vec, deliver, allowed_two

fn main() do
  let single :: Vec<Int, 1> = Push(7, Empty)
  let double :: Vec<Int, 2> = Push(42, single)
  println("${deliver(double, allowed_two)}")
end
```

You can declare a `logic do` block at file scope or inside an inline module.
`meshc build .` checks embedded proofs before producing the executable.
`meshc test .` checks proofs from the application entry before running the
generated test program. Proofs in other modules and test support fragments
can use lemmas declared in the original entry.
The executable prints `42`. Replacing `double` with `single` fails type
checking because `allowed_two` proves `FitsTwo(2)`. Nat indices and proof
values carry no native payload. `meshc verify . --verdict` independently
rechecks the embedded proofs.

To apply a reusable theorem from normal code, add this `logic` block to
`vector.mpl`.

```mesh
logic do
  pub theorem confirm(size :: Nat, known :: FitsTwo(size)) do
    FitsTwo(size)
  end
  proof confirm do exact known end
end
```

Import `confirm` from `Vector`, then call
`deliver(double, confirm(2, allowed_two))`. Static Nat arguments accept
natural-number literals, declared indices, `Succ(...)`, and arithmetic
that the type checker can evaluate. Mesh checks proof arguments at those
indices. Expressions that produce proof arguments still run.

A theorem can also return a direct Nat equality. Write its evidence type
as `Proof<NatEq<Left, Right>>` when you pass or return it in ordinary code.
The operands can use literals, Nat indices, `Succ`, `NatAdd`, `NatSub`, or
`NatMul`.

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

fn zero_at_two() -> Proof<NatEq<2, 2>> do
  add_zero(2)
end
```

## Recheck and export proofs

For the default reference backend, run the independent checker with the full
Lean 4.36.0 toolchain installed.

```sh
meshc verify . --verdict --emit-proof .proof-artifacts
```

Mesh checks the generated theorem and its proof with Lean. The only
permitted axiom is Lean's propositional extensionality (`propext`), which
some dependent pattern matches use. `--verdict` also checks that every
required theorem appears in the proof export and rechecks the export with
ConLeche in its mechanically verified mode. Automatic result laws continue
to use Z3. `--emit-proof` writes SHA-256-named `.lean` files and, with
`--verdict`, the corresponding `.ndjson` exports. Replay the exports with
`con-leche --verified <artifact.ndjson>`. Regenerate the artifacts after
changing the implementation, law, or proof.

The proof is about the definitions generated from the checked program.
ConLeche's consistency result covers its verified declaration checker.
Native execution also depends on faithful lowering, the runtime
implementation of admitted operations, and normal completion. For example,
the proof of a recursive list result gives no bound on the native stack
required to compute it. Effects, native bindings, and unsupported or
nonterminating recursion fail verification.

### Replay native evidence {#replay-native-scalar-evidence}

For a project containing supported automatic scalar laws or authored proofs,
opt in to the native preview and export checked positive evidence:

```sh
meshc verify . --backend native --emit-proof .proof-artifacts
```

Use ordinary verification to export offline, including for authored proofs.
Add `--verdict` to require both native checkers to accept the current
evidence. Under the preview contract, this is also an offline command for
all admitted automatic and authored proofs, including mixed projects:

```sh
meshc verify . --backend native --emit-proof .proof-artifacts --verdict
```

The exporter writes canonical, SHA-256-named
`Proof_HASH.mesh-proof.json` artifacts for verified result laws (automatic
scalar, authored scalar and concrete list) and a batch artifact for named
first-order or dependent theorems. Use the actual exported filename in the
replay commands below. A failed run can leave already-checked artifacts;
use a fresh output directory and do not interpret one artifact as a
whole-project receipt.

```sh
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
```

Detached replay checks evidence against the model recorded in the file,
not against a current project (`project_match: not_checked`). With
`--project .`, Mesh regenerates the obligation from checked project code
and compares it with the artifact, checking current authored proofs in the
selected scope as well. A named-theorem batch must match the project's
current named-theorem coverage. Add `--preserve path/to/base-laws.json`
with `--project` to also check the current project's complete requirement
inventory against a trusted baseline. This replays a selected result law
or theorem batch, not every law in the project.

Ordinary replay reuses the primary native checker; `--verdict` requests
the corresponding second native checker for automatic scalar, first-order
(including authored scalar), list and dependent evidence. Both checks can
run offline. Independent project-bound replay checks the saved evidence
with both checkers and matches it to the freshly primary-checked obligation;
it does not independently recheck a different replacement proof script.
The standalone `mesh-proof-replay` binary in the repository's
`mesh-verify-core` crate supports the same detached replay, including
optional `--verdict`, without the compiler or LLVM. Its acceptance does not
establish a current project match or check preservation.

Native artifacts use format version 2, which binds the admitted executable
source-model digest for compiled authored proofs and the resolved compiled
call trace for automatic scalar laws. These bindings do not authenticate
the entire checkout. Regenerate version 1 preview artifacts; unsupported
versions are rejected, not automatically converted. Requirement inventory
version 1 is unchanged. Continue to use the pinned reference toolchain
for the reference `.lean` and `.ndjson` exports above. Native format
stability and cross-platform compatibility remain preview gates.

## Prove a compiled sort

The repository's insertion sort example proves that every `List<Int>`
sorts into signed ascending order and that the output preserves each
input element's multiplicity. It checks the compiled `sort` and `insert`
functions against separate Mesh requirements and proofs. [Requirements](https://github.com/snowdamiz/mesh-lang/blob/main/compiler/meshc/tests/fixtures/proofs/sort/requirements.law) · [Mesh proofs](https://github.com/snowdamiz/mesh-lang/blob/main/compiler/meshc/tests/fixtures/proofs/sort/proofs.law)

From the repository root, run the example with the independent checker.

```sh
meshc verify compiler/meshc/tests/fixtures/proofs/sort --verdict
```

To try the integrated native candidate on the same fixture, run:

```sh
meshc verify compiler/meshc/tests/fixtures/proofs/sort --backend native
```

Change `value <= head` to `value >= head` in the example's `sort.mpl`.
The requirement inventory stays the same and the proof fails. Restore
the comparator and rerun verification to check all ten theorems again.

## Choose which laws to check

By default, Mesh scans the project recursively for visible `.law` files. It
skips build output, hidden dependency directories, and nested packages. The
verifier also includes embedded theorems in `.mpl` files. A
`[verify]` table in `mesh.toml` replaces the default scan with the listed
directories. Use existing package-relative directories. Overlapping roots
count each file once.

```toml
[verify]
law_roots = ["laws"]
```

## Read the verdict

The verifier reports `verified` when the modeled function agrees with the
result law for every input, or when the checker accepts a named theorem's
proof. The automatic result model handles signed 64-bit arithmetic,
Boolean expressions, conditionals, and direct calls to supported helpers.
Boolean ordering uses `false < true`. A Boolean case is exhaustive when
unguarded arms cover both values.
A `falsified` result includes inputs and both values. An `unverified`
result gives the reason, such as an exhausted solver budget, rejected proof,
unsupported operation, or missing checker. For unsupported source expressions,
the text report shows the file, line, and column. JSON includes these fields and byte
offsets under `unsupported_at`. Verification succeeds when it proves at
least one law and every discovered law verifies. `--list --json` emits an
inventory with each target, its source location, and its requirement digest.

## Preserve requirements in CI

For an implementation change in CI, generate the baseline with the same
trusted compiler and keep the inventory outside the candidate's writable
checkout.

```sh
meshc verify "$BASE_CHECKOUT" --list --json > "$TRUSTED_ARTIFACTS/base-laws.json"
meshc verify "$CANDIDATE_CHECKOUT" --preserve "$TRUSTED_ARTIFACTS/base-laws.json" --json
```

The preservation check allows law-file moves and requires new laws to verify.
It fails if the candidate drops a baseline target or changes its requirement
digest. The digest covers the resolved requirement. Moving a law or changing
its whitespace or comments keeps the digest. A change to the owning package,
module, name, or signature changes the target identity.

For named theorems, the digest includes referenced specification
definitions and checked import types. Proof scripts and implementation
bodies can change when the new proof still checks against the preserved
requirement.

Use the [retry regression test](/docs/testing/#test-a-change-to-a-retry-policy)
to exercise the executable alongside the law.

## Next Steps

- [Testing](/docs/testing/) -- exercise executable behavior alongside laws
- [Type System](/docs/type-system/) -- learn the types used in Mesh programs
- [Developer Tools](/docs/tooling/#verify-a-pure-policy) -- command reference for verification
