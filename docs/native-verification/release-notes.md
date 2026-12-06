# Native verification by default — proposed release notes

**Draft, not a release announcement.** The default transition follows the
successfully qualified opt-in preview. The native-by-default source
candidate passed authoritative and six-target installer qualification;
this note does not claim release publication or qualify future revisions. See the [qualification ledger](qualification.md)
for revision-specific evidence and the [verification guide](preview.md) for
the full contract.

## What changes

Mesh's native verification backend becomes the default for `meshc verify`
and embedded proof checking during `meshc build` and `meshc test`.
Admitted laws and proofs need neither Z3 nor Lean, and can be checked offline
without installing external proof tools:

```sh
meshc verify . --json
meshc verify . --verdict --emit-proof .proof-artifacts
meshc build .
meshc test .
```

The existing Mesh law and proof syntax, discovery, binding and requirement
preservation workflow continue to apply. The build/test gate checks
embedded proofs with ordinary acceptance; it does not verify standalone
`.law` files. Run `meshc verify` explicitly for them. Executables have no
proof-checker runtime dependency.

The admitted fragment includes automatic Boolean and signed 64-bit
integer laws, authored scalar and concrete list result proofs, and named
first-order and dependent theorems (including supported generic trees,
indexed vectors and the compiled insertion sort example). Native `Int`
arithmetic wraps; comparisons are signed. Proof-side `Nat` denotes
mathematical natural numbers.

## Transition option

The pinned reference backend remains available; it is not an automatic
fallback. To keep existing reference workflows or use a proof form not
admitted by the native backend:

```sh
meshc verify . --backend reference --json
MESH_VERIFY_BUILD_BACKEND=reference meshc build .
MESH_VERIFY_BUILD_BACKEND=reference meshc test .
```

Reference automatic result laws need Z3 4.15.7; reference authored proofs
need Lean 4.36.0. Select trusted executables via `PATH`, `MESH_VERIFY_Z3`
or `MESH_VERIFY_LEAN`. Reference authored-proof `--verdict` additionally
requires `leanexport` and `con-leche`. Unset `MESH_VERIFY_BUILD_BACKEND`
to restore the installed compiler's default.

Older compiler versions are unchanged. Versions with the opt-in preview
require `--backend native` and `MESH_VERIFY_BUILD_BACKEND=native` to
select native checks explicitly; versions predating the preview do not
support native verification. Pin the compiler and select a backend
explicitly in CI when comparing versions.

## Evidence and compatibility

Ordinary native verification reports `native_checked` on success.
Native `--verdict` requires both evidence checkers to accept the current
obligation and evidence, even without export, and reports
`native_second_checker` on success. Rejection, resource exhaustion,
unsupported input or checker failure remains `unverified`; a concrete
automatic scalar disagreement is `falsified`. Overall acceptance requires
at least one verified obligation, all discovered obligations verified, and
any requested preservation to pass.

Native `--emit-proof` writes SHA-256-named `.mesh-proof.json` artifacts,
individually for result laws and in complete theorem batches per checked
package program. Use a fresh output directory; failed runs can leave
previously checked artifacts. Check each artifact with the actual filename:

```sh
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --verdict --json
meshc replay .proof-artifacts/Proof_HASH.mesh-proof.json --project . --verdict --json
```

Detached replay checks the recorded obligation and evidence, not the
current project. Project-bound replay checks the exact admitted model and
requirement identities and requires the current authored proof in scope
to pass primary checking. The independent verdict checks saved evidence,
not a different replacement proof script. Add `--preserve <inventory.json>`
with `--project` for whole-project requirement preservation; replay itself
does not prove all obligations in that project.

Native artifacts use artifact version 2 and model and semantics version 1.
New standalone automatic scalar artifacts use evidence and verifier
versions 3. Readers also replay historical scalar artifacts with the exact
pair (2, 2), using their original circuit. Dependent artifacts (including
embedded scalar certificates) remain at evidence and verifier versions 2;
first-order and list artifacts remain at 1. Version 1 preview artifacts
and unsupported version combinations are rejected. Regenerate unsupported
artifacts with compatible tools; do not reuse a previous positive status.
Requirement inventories remain version 1.

Existing reference `.lean` and `.ndjson` exports remain separate from native
replay. Continue to use the pinned Lean and ConLeche toolchain for them.
For example:

```sh
meshc verify . --backend reference --verdict --emit-proof .reference-proof-artifacts
con-leche --verified <artifact.ndjson>
```

Replace the placeholder with the actual reference export. Automatic result
laws with the reference backend continue to use Z3 and do not emit native
evidence. Update any CI consumers that assume reference export extensions
or assurance meanings; do not interpret native independent acceptance as
a ConLeche check.

## Limits and assurance

Native admission is deliberately restricted, not unrestricted reference
proof-language parity. Independent acceptance can be more restrictive
than primary acceptance (for example, certain list recursions through
aliased or deeper tails). No requested independent check is silently
downgraded. Effects, foreign calls, unsupported or nonterminating recursion,
resource exhaustion, and failures to check evidence are not verified.
A proof does not establish native stack bounds, runtime behavior outside
the model, or correctness of arbitrary compiler lowering.

The second native checkers are independently implemented but share
compiler extraction and parts of the syntax and typed semantic
infrastructure. For scalar evidence they also share circuit construction
and the certificate representation. Four formal Lean developments
justify properties of abstract judgments; they do not establish
correspondence of the executable Rust checkers or faithful compiler
translation. Dual acceptance is not a proof of equivalence to the
reference tools or formal verification of the compiler and runtime.
Keep executable tests and trusted requirement inventories in CI.

Maintainer reference, formal, workspace, installer, offline and
cross-platform exchange checks remain separate qualification gates.
Consult the recorded evidence for the exact revision and platform;
do not infer shipping verification or future format compatibility
from these proposed notes.
