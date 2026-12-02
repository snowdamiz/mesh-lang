# Guarded adjacent-numerator scalar divmod checkpoint

**Source-only preparation.** No Rust build, model certificate, replay execution,
compiled Mesh test, compiler extraction, or authoritative CI was run for this
increment. The disk-constrained local authoring run used only source editing,
rustfmt parsing/format checks, fixture hashes, and Git diff checks.

## Scope and rule

`scalar_divmod_checkpoint` is a version-1 detached model checkpoint, not a
new automatic result-law backend or a native project replay wire format.
The existing v2 and v3 evidence modes, model encoding, law requirement
identity, binding checks and production admission remain unchanged.

The original validated scalar DAG must contain exactly three distinct
division/remainder expressions (structural sharing is allowed):

- signed quotient `q = n / d`;
- signed remainder `r = n % d`;
- signed predecessor quotient `p = (n - 1) / d`, with exact original
  subtraction and literal one, not a candidate-supplied rewrite.

The operands must be the same exact total original terms, using complete
structural keys rather than hash-only equivalence. Both original roots must
be selects with the same total guard. Exactly one common guard side may
contain division; the other is total, but its equality is still checked.
Every division node, including unused ones, must belong to the three
admitted structural classes. Unsupported shapes are refused, not promoted.

On `n > 0` and `d > 0`, signed truncation agrees with Euclidean division:
`n = q*d + r`, `0 <= r < d`. If `r > 0`, then
`n-1 = q*d + (r-1)`; otherwise `q >= 1` and
`n-1 = (q-1)*d + (d-1)`. The remainder is in range in both cases,
so quotient uniqueness gives `p = if r == 0 then q-1 else q`.
The signed predecessor cannot wrap under these premises. The checkpoint
checks both positivity and the exact predecessor's signed range/order.
This is the small trusted semantic rule; no arithmetic axiom or premise
can be supplied by an evidence producer.

## Aggregate checked obligation

Derive a total Bool model from the unchanged original roots, with three
fresh arbitrary Int values for the exact quotient, remainder and
unrewritten predecessor quotient. Compute actual and expected definedness
separately from the unrewritten abstraction; do not use the rewrite to
establish reachability or nonzero divisors. Proving totality for arbitrary
division values is stronger than proving it only for the actual values.

The checker derives six separate violation predicates and checks their
disjunction against false with one scalar BDD certificate:

1. actual root undefined;
2. expected root undefined;
3. original guard disagreement;
4. active branch without positive operands and nonwrapping predecessor;
5. inactive branch result disagreement;
6. active branch residual disagreement after the exact predecessor rewrite.

This covers both original branches and establishes residual equality for
arbitrary symbolic quotient/remainder values, hence for their real
machine values when the guarded rule applies. A candidate counterexample
in this stronger abstraction is NOT an original-program counterexample:
the checkpoint only generates positive evidence, or refuses.

The explicit version/format, original canonical model digest and original
operand/guard/branch positions are checked on replay. Both the primary and
independent BDD checkers reconstruct the full derived obligation from
the supplied original model and check the certificate. They share the
deterministic semantic rule/translation, as existing scalar checkers
share circuit reconstruction; the Boolean certificate algorithms are
independent. An independent source review of the new rule remains required.

The original plus derived model node count is bounded by the existing
model node limit, and aggregate input bits include all fresh variables.
Derivation spends existing construction fuel before building the one
aggregate circuit; both checkers reconstruct with that remaining fuel.
There is no per-subproof budget replenishment or increase in gate,
BDD-node, search, certificate, or replay ceilings.

## Exact Bind fixture identity

The existing source, law and compiled regression fixture under
`compiler/meshc/tests/fixtures/laws/bind-quota-arithmetic/` are unchanged
and match the retained exact-source handoff byte-for-byte:

| Fixture | SHA-256 |
| --- | --- |
| round_up.mpl | d653af6ba1de738f7bb4214a88371aa9f365e4f6268a78f4c6e20800598552f1 |
| round_up.law | 382fab92444062c329da7bfb5bd8ce0320be5931f6c9e64858c041eaca0d3e98 |
| round_up.test.mpl | 27a97326fb4009556aeebc88a5c5070bef7f9fe4d45f10fb1898b3cf4f6eeade |

The historical isolated-package requirement digest is
`8caa4e07e57b2a1b38a2d92f62f0b82011d76910a44a2ba9a7102cfd6dd42622`;
the historical run log SHA-256 is
`24a693625c5532271b2b24343e17f868820c4721e26774bfbdbdc957709312b7`.
These identify old receipts only, not a fresh compiler verification.

The new positive model regression uses the same exact compact expression
DAG as the reviewed signed arithmetic stage, with fixture hash assertions.
It is not a compiler-generated model. The negative regressions cover
wrong divisor/decrement/numerator, mismatched or partial guards, both
branches partial, unmodeled and malformed divisions, zero/negative
operands and MIN/-1, separate actual and expected undefinedness, a false
active/inactive result, forged residual-only certificates omitting
definedness/premises/branch coverage, stale structural model identity,
forged plan/header/digest/BDD roots/nodes, noncanonical or unknown wire
fields and aggregate resource exhaustion. **All are unrun.**

## Remaining qualification and composition

Local parent is reviewed factoring commit
`90f469e09a17db28170926c86e3df18fccf2195a`. The reviewed signed-division
stage is `cca8cbe98881fb25c8da02bb63f2f7480db538ab`. Neither is modified
by this branch. The coordinator's current upstream `749...` revision was
not present in the local object database during source-only work; no
fetch, composition or restack was made.

When authorized on a host with adequate disk, obtain the coordinator's
exact full upstream commit and verify its ancestry/patch identity against
both reviewed stages. Apply only missing stages in dependency order
(signed division, factoring, checkpoint); if the prior stages landed
under different commit identities, verify equivalent patch content before
restacking rather than duplicating it. Review the exact composed head
independently with Sol. Historical receipts do not qualify the composition.

First qualify the source-only checkpoint with a source-built locked core:

```sh
# Create an empty retained receipt directory before the run.
MESH_DIVMOD_CHECKPOINT_RECEIPT_DIR=/path/to/receipt \
  cargo test --locked -p mesh-verify-core scalar_divmod_checkpoint::tests -- --nocapture
cargo test --locked -p mesh-verify-core
MESH_VERIFY_Z3=/path/to/pinned-z3 \
  cargo test --locked -p mesh-verify-core --test scalar_reference -- --ignored --nocapture
```

Retain the exact original model/checkpoint JSON, raw stdout/stderr, source
and tool hashes, test binary hashes and the composed commit/tree. The
checkpoint bytes must fail production v2/v3 artifact decoding. On Linux
also run the existing parity metadata tests and authoritative parity and
proof gates without weakening limits.

A later separately reviewed integration is still needed for automatic
source-law admission: extract the actual unchanged law and implementation
with the current source-binding path; reconstruct this rule from that
exact original model; introduce explicit versioned project-bound evidence
and both replay dispatches, with requirement/model/binding identity,
full aggregate limits, false/undefined/stale/malformed controls and
unchanged v2/v3 compatibility. Do not emit a normal native law artifact
for the derived model, or replace the original requirement with it.
Until then, the existing compiler regression for the actual round_up law
retains its prior fail-closed behavior. Run the authoritative source-built
compiler, native/reference/preservation/project replay, compiled Mesh
behavior and full workspace/CI gates at the actual integration head.

Do not promote round_up or change any Bind law based on this checkpoint.
The actual assess transition and structural M17 obligations are separate.
