# Guarded signed scalar division and remainder

This is a restricted automatic scalar result-law stage, not a general
partial-function or contextual dependent-proof calculus.

The scalar DAG has a separate Int division node with quotient and remainder
operators. Its interpreter propagates undefined division through strict
operands and only the selected arm of a conditional. A law requires both
roots to be defined on every input and to agree. The native circuit checks
the disjunction of undefinedness and value disagreement; certificate and
independent replay reconstruct that circuit. The reference adapter checks
the same obligation using SMT bitvector division and remainder, not the
solver's totalized value at zero, and re-evaluates partial counterexamples.

For a nonzero divisor the native circuit uses unsigned magnitudes and
restoring division with sign correction. This matches codegen's signed
truncation toward zero, signed remainder, and `Int.MIN / -1 == Int.MIN`
and `Int.MIN % -1 == 0`. A zero divisor is undefined rather than a
returned value. Existing total-model canonical tags and digest identity
are unchanged; division has a new tag. Normalization is disabled for
partial models.

Source admission is intentionally narrower than the model. It accepts
signed literal denominators, including a nullary helper returning a
literal, and division within lazy branches. A branch is not itself proof
of a nonzero divisor. Partial short-circuit operands lower to selects.
An obligation containing division is refused if extraction would erase
eager evaluation (lets, non-nullary call arguments, match or discarded
block statements). Unguarded variable denominators, authored scalar
proof terms and contextual dependent arithmetic remain outside this
stage. No BDD, gate or replay resource limits have been raised.

## Bind regression targets

The reduced fixtures in
`compiler/meshc/tests/fixtures/laws/bind-quota-arithmetic/` retain the
actual `utc_day` and `round_up` implementation and law bodies from Bind
commit `0a6ce1adac589dfdf3cbbb8e2575d8ebce5e0471`. The `round_up`
source, law and behavior regression are copied byte-for-byte from the
parent's exact-source handoff. The smaller `utc_day` fixture also retains
its actual nullary constant helper. Isolated fixture package identities
do not substitute for the production package's law inventory.

At upstream base `26acb0a048f590ed79d419cdee3caa04f71e621c` plus this
stage, the focused native core and pinned Z3 4.15.7 model tests agree on
the real `utc_day` expression pair, guarded signed arithmetic, false
laws and undefinedness. The exact `round_up` scalar model agrees on
boundary samples, but the universal native decision still refuses at
the 500,000 BDD node ceiling. It is **unverified**, not a pending
unsupported source surrogate. `reserve_budget` is unchanged.

Local qualification (2026-12-02, macOS arm64):

- `cargo test --locked -p mesh-verify-core`: 238 unit tests, 1 integration
  test and 1 doctest passed.
- With pinned `MESH_VERIFY_Z3`:
  `cargo test --locked -p mesh-verify-core --test scalar_reference -- --ignored`:
  2 reference tests passed.
- A disposable focused Rust harness included the production reference
  adapter and process runner, linked the actual verification core and
  diagnostics, and checked guarded, false and undefined quotient/remainder
  obligations against Z3 4.15.7. It passed; it did not build the compiler.

The full compiler and source qualification tests were not built or run
locally because the host is low on disk. Run these against a source-built
candidate compiler before accepting any production law:

```sh
cargo test --locked -p meshc --bin meshc partial_scalar_extraction_preserves_short_circuit_and_rejects_eager_erasure
cargo test --locked -p meshc --bin meshc authored_scalar_proof_term_does_not_totalize_partial_division
cargo test --locked -p meshc --test e2e_native_verification native_bind_
cargo test --locked -p meshc --test e2e_laws reference_bind_utc_day_and_guarded_undefinedness
```

Run the authoritative native/reference, preservation and project replay
gates as well. This stage does not qualify the actual Bind `assess`
transition or discharge the remaining pending quota law requirements.
