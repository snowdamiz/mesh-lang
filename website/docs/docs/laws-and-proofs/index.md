---
title: Laws and Proofs
description: Write Mesh laws and mathematical proofs, verify pure functions with Mesh's native checkers, require proof evidence in types, and preserve requirements in CI.
socialImage: /og-laws-and-proofs-v1.png
socialImageAlt: "Mesh social card reading ‘Laws and proofs. Beyond tests.’ State what pure code must do. Prove that the implementation satisfies it."
---

# Laws and Proofs

Use `meshc verify` to check pure functions against laws and proofs written in Mesh.

## How laws differ from tests

A [test](/docs/testing/) checks the inputs you run.

A **law** states what an implementation must do. A **proof** establishes that property for every input in the supported model. For example, the [sorting proof](#prove-a-compiled-sort) shows that the output is ordered and contains each integer as many times as the input.

As the implementation and proof change, [require CI to preserve the original laws](#preserve-requirements-in-ci). Use tests for native execution, effects, and integration behavior outside the proof model.

## Choose a verification form

| What to check | Form | Checker |
| --- | --- | --- |
| A pure scalar function agrees with an independent expected result | [Result law](#run-the-retry-law) in a `.law` file | Native scalar checker for supported `Int` and `Bool` laws |
| A recursive function agrees with its law | [Result law with a proof](#prove-a-recursive-list-function) | Native proof checker |
| A named property, such as sortedness, or a reusable theorem | [Theorems and proofs](#state-a-theorem-and-reuse-its-proof) in a `.law` file starting with `logic` | Native proof checker |
| A function requires checked evidence before it can be called | [Indexed types and proof-bearing functions](#use-proofs-in-a-mesh-program) in `.mpl` files | Native proof checker during build and test |

### Do I need Z3 or Lean?

No external checker is needed for admitted laws and proofs with the native-by-default compiler. Use the normal commands:

```sh
meshc verify . --json
meshc verify . --verdict --json
meshc build .
meshc test .
```

Run `meshc verify` explicitly for standalone `.law` files. The build and test proof gate checks embedded proofs only; a failed embedded check stops the build or test. Libraries need no executable entrypoint, and `--list` needs no checker. If overloaded functions have explicit result proofs, put each overload's law and proof in its own `.law` file.

For transition or proof forms supported only by the reference backend, select it explicitly:

```sh
meshc verify . --backend reference --json
MESH_VERIFY_BUILD_BACKEND=reference meshc build .
MESH_VERIFY_BUILD_BACKEND=reference meshc test .
```

For that path, install the checker you need:

- Z3 4.15.7 searches supported scalar result laws for counterexamples.
- Lean 4.36.0 checks result proofs, named theorems, and embedded proofs.

Neither external checker comes with Mesh. Add the trusted executable to `PATH` or set `MESH_VERIFY_Z3` or `MESH_VERIFY_LEAN`. Reference [`--verdict`](#recheck-and-export-proofs) for Mesh-authored proofs also needs `leanexport` and `con-leche`. A missing or wrong-version required checker yields `unverified`. Compiled executables need neither checker at runtime.

For offline help, run `meshc guide verification`. See [environment variables](/docs/environment-variables/#compiler-and-tools) for backend selection, checker paths and timeouts.

### Native verification {#try-the-native-verification-preview}

The native backend supports automatic `Bool` and signed 64-bit `Int` laws, admitted authored scalar and concrete list proofs, and named first-order and dependent proofs, including generic trees, indexed vectors, and the compiled sort example. Unsupported obligations remain `unverified` without fallback. Not every reference proof form is admitted, and the second checker can reject otherwise accepted proofs.

Ordinary native acceptance reports `native_checked`; `--verdict` requires both native evidence checkers for the same obligation and evidence and reports `native_second_checker` on success. The second check is required even without export. Neither command invokes an external checker. The build/test gate requires ordinary acceptance, not an independent verdict.

Older compiler versions retain their original defaults. On versions with the opt-in native preview, use `--backend native` for verification and `MESH_VERIFY_BUILD_BACKEND=native` for build/test. Unset the variable to restore the installed compiler's default. Earlier versions without native support require reference tools for law and proof checking.

The checkers share model extraction and parts of the typed semantics. Their agreement does not establish faithful compiler translation or all native behavior. Four maintainer formal developments justify abstract judgments; the Rust implementation is not formally verified. See [native replay](#replay-native-scalar-evidence).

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

For a private function in the same package, use `from Policy import private retry`. The function remains private in application imports.

A single result law can also explicitly select a concrete private helper in its target's own package module with `from Policy import private helper`. When no law has the helper's name, that import binds direct calls in the expected body to the checked declaration, without making it an application export. Inventory records the selected helper's source identity. A single law may combine these helper imports with explicit public nominal context imports; helper signatures must be closed over the selected context. Mixed helper and premise selections, and helper selections in multiple-target files, are rejected. This binding does not add a helper proof calculus: verification reports unsupported only after all selected declarations and native representations agree and the checked types are outside the model. An incomplete proof remains unverified.

Use `helper from Policy import eligible` to select an ordinary public function as a law-local helper in the target's own module. This selection is distinct from `from Policy import eligible`, which still requires a law for that target. Selecting a helper does not satisfy or remove its own separate law obligation. Public helper selections have a separate access-bound requirement identity and use the same check-only admission as private helpers; they do not enable proof or replay acceptance.


List the resolved target without a solver.

```sh
meshc verify . --list
```

Run `meshc verify .` and expect `verified`. Set `MESH_VERIFY_TIMEOUT_MS` to change the default of 5,000 ms per law.

Append `&& left <= 8` to the implementation and run `meshc verify . --json`. Expect exit code 1 and `falsified`. Call the compiled function with the report's `inputs` and compare its output with `expected` and `actual`. For status 429 and budget 9, the law expects `true` but the revised function returns `false`. Restore the original and rerun `meshc verify .`.

## Prove a recursive list function

Save this function, which drops leading `false` values, as `flags.mpl`.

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

Put the matching `law` and `proof` in the same file, `laws/flags.law`.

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

`induction xs` names the law's list parameter and gives the nonempty branch its head, tail, and induction hypothesis. `cases head` splits on the Boolean. `refl` checks equality by reduction, and `exact ih` applies the induction hypothesis after reduction. For recursive append, `congr List.cons(head), ih` proves equality after prepending the same head to both sides.

Run `meshc verify .` and expect `verified`. Change the implementation's `true` branch to return `[]`. The proof fails because that branch must preserve the nonempty list. Restore the original before continuing.

The kernel checks result proofs against the modeled implementation and law. It supports scalars, nested lists, tuples, and direct recursion on a list's tail. See [verdicts](#read-the-verdict) for failure reports.

## State a theorem and reuse its proof

Start a `.law` file with `logic` for named propositions. Theorems can refer to compiled functions, proof-side functions and inductive types, and other theorems in the package. Statements support equality, implication, conjunction, disjunction, and universal and existential quantification.

The following law file proves a property of `drop_false_prefix` and gives a witness for a dependent predicate.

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

Pair each `theorem` with a `proof` of the same name. Apply proved theorems to arguments in `exact` or `rewrite`. The checker orders declarations by dependencies across discovered `logic` files. Theorem names must be unique within a package. Dependencies have their own names and logic imports.

Define proof-side datatypes with `inductive`. They support type parameters and value indices. Each constructor of an indexed family specifies its result type.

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

Use these proof steps:

- `induction` proves by structure.
- `cases` analyzes a value or hypothesis. An empty block eliminates a hypothesis with no possible constructors.
- `branch` splits a decidable proposition into `yes(h)` and `no(h)`, with proofs of the proposition and its negation.
- `unfold` expands a named definition in the goal.
- `change` states a computationally equivalent goal. `rewrite` uses a proved equality.
- `goal` prints the current obligation in an unfinished proof, which remains `unverified`.

`Int` uses signed comparisons and wrapping 64-bit arithmetic. `Nat` represents mathematical natural numbers. Annotate a term with `(value : Type)`, or bind a value for the following expression with `let name :: Type = value`.

A three-element tuple has type `Prod<A, Prod<B, C>>` and value `(a, (b, c))`. In a dependent pair (for example with expected type `Sigma(fn x :: T -> Family(x) end)`), the second component's type depends on the first.

## Bind compiled types and generic functions

Import each function and public nominal type on a separate `from Module import name` line. Use `Type.Variant(...)` for sum constructors and `Type.mk(...)` for struct fields in declaration order. The checker uses compiled types, layouts, and function bodies. It follows supported direct calls to pure helpers, including private ones.

For one specialization, give the concrete type arguments or function signature, optionally with an alias.

```law
logic
from Trees import Tree<List<Int>> as IntTree
from Trees import mirror(Tree<List<Int>>) -> Tree<List<Int>> as mirror_int
```

The proof distinguishes types such as `Tree<List<Int>>` and `Tree<List<Bool>>` even if they share a native layout.

To prove a theorem for every type argument, import the generic type and function without arguments. Pass the type explicitly in theorem calls.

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

Universal native imports require unconstrained generic functions in the supported pure fragment. The verifier compares generic lowering with every concrete specialization in the project. Use a concrete signature if type constraints determine which code runs.

Compiled indexed functions can quantify over Nat indices and types. This law proves that recursive `copy` preserves the contents of a compiled `Vec<T, n>` at every length.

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

Declare indexed sums and proof-bearing functions in `.mpl` files. `Vec<Int, 1>` and `Vec<Int, 2>` share a native representation but differ in type. The index in `Vec<T, Succ<n>>` rules out `Empty`.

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

Run `meshc build .`. The compiler checks embedded proofs before emitting the executable. Run `./output` and expect `42`. Replacing `double` with `single` fails type checking because `allowed_two` proves `FitsTwo(2)`. Nat indices and proof values carry no native payload.

Declare `logic do` at file scope or inside an inline module. `meshc test .` checks proofs from the application entry before running tests. Other modules and test support fragments can use its lemmas. Use `meshc verify . --verdict` for an independent recheck.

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

Import `confirm` from `Vector` and call `deliver(double, confirm(2, allowed_two))`. Static Nat arguments accept literals, declared indices, `Succ(...)`, and arithmetic the checker can evaluate. Mesh checks proofs at those indices. Expressions that produce proof arguments still run.

Pass or return Nat equality evidence as `Proof<NatEq<Left, Right>>`. Operands may use literals, Nat indices, `Succ`, `NatAdd`, `NatSub`, or `NatMul`.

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

Run the native independent verdict and export evidence without installing external checkers:

```sh
meshc verify . --verdict --emit-proof .proof-artifacts
```

Both native evidence checkers must accept the same current obligation and evidence. See [replay native evidence](#replay-native-scalar-evidence) for checking these artifacts again.

For the reference proof path, install the full Lean 4.36.0 toolchain as described [above](#do-i-need-z3-or-lean) and use a separate output directory:

```sh
meshc verify . --backend reference --verdict --emit-proof .reference-proof-artifacts
```

Lean checks the generated theorem and proof. The only permitted axiom is propositional extensionality (`propext`), used by some dependent pattern matches. Reference `--verdict` checks the export contains every required theorem and rechecks it with ConLeche in mechanically verified mode. Automatic result laws on this backend still use Z3, without a native evidence export.

Reference `--emit-proof` writes SHA-256-named `.lean` files and, with `--verdict`, corresponding `.ndjson` exports. Replay with `con-leche --verified <artifact.ndjson>`. Existing reference exports retain these replay instructions. Regenerate artifacts after changing the implementation, law, or proof.

ConLeche's consistency result covers its verified declaration checker, not native execution. Both verification paths depend on faithful lowering, runtime implementations of admitted operations, and normal completion. For example, a recursive list proof does not bound the native stack. Effects, native bindings, and unsupported or nonterminating recursion fail verification.

### Replay native evidence {#replay-native-scalar-evidence}

Export freshly checked native evidence, optionally with the independent verdict:

```sh
meshc verify . --backend native --verdict --emit-proof .proof-artifacts
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
```

Replace the example filename with an actual emitted SHA-256-named artifact. A result law has its own artifact; named theorems form one complete batch per package program. A failed run may leave previously checked artifacts, so use a fresh directory. Ordinary replay checks the saved typed model and evidence; `--verdict` additionally requires the second checker. These commands work without external tools for admitted artifacts.

Detached replay does not match a current project. With `--project`, Mesh checks the exact current model and requirement identities, including current authored evidence in the selected scope. Add `--preserve path/to/base-laws.json` to check the whole project's requirement inventory. Replay checks a selected law or theorem batch, not every obligation; use fresh verification for a whole project. The repository's standalone `mesh-proof-replay` binary supports detached replay without LLVM. Current native artifacts use artifact version 2, with model and semantics version 1. Evidence and verifier versions are 2 for automatic scalar and dependent artifacts and 1 for first-order and list artifacts. Version 1 preview artifacts and unsupported version combinations are rejected; regenerate them rather than treating them as current evidence. The requirement inventory remains version 1. Native replay does not consume reference exports.

## Prove a compiled sort

The insertion sort example proves signed ascending order and preservation of each element's multiplicity for every `List<Int>`. It checks compiled `sort` and `insert` against separate [requirements](https://github.com/snowdamiz/mesh-lang/blob/main/compiler/meshc/tests/fixtures/proofs/sort/requirements.law) and [Mesh proofs](https://github.com/snowdamiz/mesh-lang/blob/main/compiler/meshc/tests/fixtures/proofs/sort/proofs.law).

From the repository root, run the example with both native evidence checkers.

```sh
meshc verify compiler/meshc/tests/fixtures/proofs/sort --verdict
```

Change `value <= head` to `value >= head` in `sort.mpl` and rerun. The requirements remain unchanged, but the proof fails. Restore the comparator and verify all ten theorems again.

## Choose which laws to check

Mesh scans recursively for visible `.law` files, skipping build output, hidden dependency directories, and nested packages. It also checks embedded theorems in `.mpl` files. Replace the default law scan with existing package-relative directories in `mesh.toml`. Overlapping roots count each file once.

```toml
[verify]
law_roots = ["laws"]
```

## Read the verdict

The automatic result model covers signed 64-bit arithmetic, Boolean expressions, conditionals, and direct calls to supported helpers. Boolean ordering is `false < true`. A Boolean case is exhaustive when unguarded arms cover both values.

- `verified`: the modeled function agrees with the law for every input, or the checker accepts the theorem's proof.
- `falsified`: the report includes counterexample inputs and both values.
- `unverified`: the report gives the reason, such as solver timeout, rejected proof, unsupported operation, or missing checker.

Unsupported expressions report file, line, and column. JSON also includes byte offsets under `unsupported_at`. Verification succeeds only when at least one law exists, all verify, and any requested preservation passes. `--list --json` lists each target, its source location, and its requirement digest.

## Preserve requirements in CI

In CI, generate the baseline with the same trusted compiler. Store it outside the candidate's writable checkout.

```sh
meshc verify "$BASE_CHECKOUT" --list --json > "$TRUSTED_ARTIFACTS/base-laws.json"
meshc verify "$CANDIDATE_CHECKOUT" --preserve "$TRUSTED_ARTIFACTS/base-laws.json" --json
```

The check rejects missing baseline targets and changed requirement digests, and requires new laws to verify. Moving law files or editing whitespace or comments preserves the digest. Changes to the owning package, module, name, or signature change target identity.

For named theorems, the digest covers the resolved requirement, including referenced specification definitions and checked import types. Proof scripts and implementations can change if the preserved requirement still verifies.

Use the [retry regression test](/docs/testing/#test-a-change-to-a-retry-policy)
to exercise the executable alongside the law.

## Next Steps

- [Testing](/docs/testing/) -- exercise executable behavior alongside laws
- [Type System](/docs/type-system/) -- learn the types used in Mesh programs
- [Developer Tools](/docs/tooling/#verify-a-pure-policy) -- command reference for verification
