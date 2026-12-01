# Experimental list result-law replay, version 2

This is a positive replay format for the concrete list calculus in
[list-proof-judgments.md](list-proof-judgments.md). It is distinct from
[scalar replay](replay-release-design.md) and
[first-order proof replay](proof-replay-format.md). It adds no proof rules,
proof search, external assumptions or independent verdict. Detached replay
checks the supplied model and evidence; it cannot establish that the model
was extracted from the claimed executable program.

## Header and payload

The top-level object has these required fields in this exact order:

| Field | Version 2 value or type |
| --- | --- |
| `format` | `"mesh-native-list-replay"` |
| `artifact_version` | `2` |
| `model_version` | `1` |
| `semantics_version` | `1` |
| `evidence_version` | `1` |
| `verifier_version` | `1` |
| `evidence_kind` | `"list-proof"` |
| `hash_algorithm` | `"sha256"` |
| `requirement` | One existing replay `Requirement` object |
| `definitions` | Dependency-ordered array of list definitions |
| `goal` | Typed list-calculus equality goal |
| `source_model_digest` | JSON `null` or an array of exactly 32 unsigned byte values (0–255) |
| `evidence` | Explicit list-calculus evidence |
| `obligation_digest` | 64 lowercase hexadecimal digits |

The requirement object has fields `package, module, function, arity,
signature, access, requirement_digest` in that order. String fields must be
nonempty; `arity` is a bounded unsigned integer; `access` is either
`public` or `private`. The requirement's inventory digest is an opaque
frontend identity of exactly 64 lowercase hexadecimal digits. Neither it
nor the signature authenticates source provenance.

The source-model digest carries the identity of the admitted executable
model before translation to the list calculus. The compiler must compute
it from checked extraction using the
[executable proof model identity](proof-model-identity.md) encoder. A
standalone semantic artifact uses an explicit JSON `null`; omission is
not canonical. A non-null digest alone says nothing about whether the
source model was actually extracted, translated correctly, or checked
against a particular project.

Definitions use the ordered array indices as their exact reference
identities. Each definition is an object with fields
`params, result, body, decreasing`, in that order. `params` is an ordered
array of types, `result` a type, `body` a term, and `decreasing` either
an unsigned 32-bit parameter index or JSON `null`. Missing fields are
not canonical, even when they would decode to `None`. The goal is an
object with fields `params, actual, expected`, in that order. The latter
two are terms. Evidence is a single proof for this equality.

This experimental profile admits only the compiler's list **result-law** goal
shape: two direct calls to distinct definitions in the environment
(implementation index smaller than expectation index). Each call has
exactly one argument for each goal parameter, in ascending order
`Var(0), Var(1), ...`. The requirement arity equals the length of the
goal telescope; both roots have that exact parameter telescope and the
same result type. The requirement signature must match the checked Mesh
display grammar `(T1, T2, ...) -> R` for these types, with `Bool`,
`Int`, `Unit` or `()` (both represent core Unit), and recursively
`List<T>`. The exact signature string remains part of the requirement
identity even where spellings denote the same type. Other equalities may
be valid list-calculus judgments, but are not result-law artifacts in
this version. The checker validates all definitions and terms, not only
the two roots.

The definition bodies, goal terms, types and evidence are the raw syntax
in [list_proof.rs](../../compiler/mesh-verify-core/src/list_proof.rs),
using the external Serde enum representation. A unit variant is a string,
a newtype variant is a one-key object with its payload, a tuple variant
is a one-key object with an ordered array payload, and a struct variant
is a one-key object with the declared named fields in their declared
order. Examples:

- `"Int"`, `{"List":"Bool"}` and `{"List":{"List":"Unit"}}` are types.
- `{"Int":-9223372036854775808}`, `{"Var":0}`, `{"Nil":"Int"}`
  and `{"Cons":[{"Int":1},{"Nil":"Int"}]}` are terms.
- `{"Call":{"definition":0,"args":[{"Var":0}]}}` is a call.
- `"Refl"`, `{"Assumption":0}`, and
  `{"ConsCongruence":{"head":{"Var":2},"hypothesis":0}}` are evidence.
- The other evidence struct variants are `CasesBool` with fields
  `variable,on_false,on_true` and `InductionList` with fields
  `variable,nil,cons`; both branches contain evidence.

The source's variant names, field names, field order, tuple lengths and
operator tags are unchanged from version 1 and part of the version 2
wire format. There are no maps, implicit defaults, external declarations,
or independent evidence kinds.

## Canonical encoding and limits

The encoding is compact UTF-8 JSON as produced by `serde_json`
serialization, preserving the above field order, with no whitespace
outside strings, byte-order mark or trailing newline. Strings use
standard serializer escapes; identifier bytes are preserved without
Unicode normalization. Integers are exact decimal values: signed i64 for
machine integers and unsigned u32 for levels, references and version
numbers. Arity and vector counts are bounded; there are no floating-point
values or platform-dependent numeric encodings. The source-model digest
uses unsigned byte values. Alternate encodings of
equal values, reordered fields, duplicate or unknown fields, unknown
variants, trailing input, unsupported headers and incomplete payloads
are rejected. There is no pruning, normalization or reindexing of the
definition environment or goal.

Version 1 artifacts are rejected as unsupported; they did not carry a
source-model digest. Regenerate artifacts with the version 2 format.
The model, semantics, evidence and checker versions remain 1: there is
no change to the list calculus or proof rules.

`ListArtifact::decode` preflights bytes without allocation or recursion
before deserializing. It then bounds the typed syntax, requires exact
byte-for-byte canonical reserialization, recomputes the digest and checks
the evidence. The raw AST Serde traits are syntax-only; never deserialize
untrusted recursive syntax directly through those traits. Only the
checked artifact interface supplies the replay bounds and validation.

| Resource | Limit |
| --- | ---: |
| Artifact bytes | 16 MiB |
| JSON container nesting | 96 |
| JSON lexical tokens (keys, containers and scalar values) | 1,000,000 |
| AST depth (one-based, including types in terms and evidence annotations) | 44 |
| AST node count across signatures, definitions, goal and evidence | 100,000 |
| Definitions | 4,096 |
| Parameter or argument vector length | 4,096 |
| Any requirement string (UTF-8 bytes) | 256 KiB |
| Checker steps | 100,000 |
| Checker traversal depth (core convention) | 128 |

The JSON byte, nesting and token checks apply to raw syntax, even
unknown fields or duplicate fields subsequently rejected by the parser.
An iterative typed-AST shape traversal also runs before recursive
serialization and model comparison for mutable in-memory artifacts.
Serialization uses an output writer capped at the byte limit. These are
deliberately conservative replay bounds, not a wall-clock performance
guarantee, and the calculus may fail its own independent context, depth
or step budget on otherwise well-formed syntax. All such failures mean
unverified. A borrowed in-memory caller is responsible for safely
constructing and destroying arbitrary input ASTs.

## Obligation identity

Compute SHA-256 over these concatenated bytes:

1. ASCII `mesh-list-obligation-v2` and a NUL byte.
2. Model version and semantics version, each unsigned u32 little-endian.
3. Unsigned u32 little-endian byte length of the following canonical JSON.
4. Compact canonical JSON four-element array
   `[requirement,definitions,goal,source_model_digest]` in the field
   orders above.

Encode the digest as exactly 64 lowercase hexadecimal digits. All
requirement metadata, definition signatures, decreasing annotations,
bodies, reference positions, goal terms and the exact optional
source-model digest are included. Evidence, checker version and
evidence version are excluded from *obligation*
identity; the latter two are independently checked header fields. A
different valid proof may establish the same obligation. A changed
implementation, expectation, helper or goal changes the identity even
if the requirement digest is unchanged and the new proof still checks.
A different source-model digest or a change between `null` and an
array also changes the obligation identity, even if the translated
list definitions and goal are identical.
The digest is not a signature or an independent checker.

A golden version 2 vector uses requirement package `example`, module
`Main`, function `empty`, arity 0, signature `() -> List<Int>`,
access `public` and requirement digest 64 copies of `a`. It has two
identical definitions with empty parameter vectors, result
`{"List":"Int"}`, body `{"Nil":"Int"}`, and decreasing `null`.
The goal has no parameters, actual `{"Call":{"definition":0,"args":[]}}`
and expected `{"Call":{"definition":1,"args":[]}}`; evidence is
`"Refl"`. With a `null` source-model digest, the obligation digest is
`8b36604912bb4c07c7f3e4e2044040abc6ef3c85f2b7a661cdf3ba75bf092e1b`.
With a source-model digest containing the bytes 0 through 31 in order,
the obligation digest is
`40b301d049747f795f13f0d0e0143d7421b48a1a47afe994f6f9df065efab24c`.
The unit test fixes the exact complete canonical wire bytes of both
vectors.

## Checked interface and claim boundary

- `ListArtifact::new(requirement, definitions, goal, evidence)` returns
  a standalone semantic artifact only if its metadata, syntax, identity
  and evidence check. Its source-model digest is absent (`null`).
- `ListArtifact::new_bound(requirement, definitions, goal, evidence, digest)`
  checks the same invariants and includes the supplied 32-byte
  source-model digest in the obligation identity. The caller is
  responsible for obtaining it from checked extraction.
- `encode` and `check` revalidate the payload, including any mutations.
- `decode` checks the same invariants and rejects noncanonical wire bytes.
- `check_project(&requirement, &definitions, &goal)` additionally
  compares the regenerated semantic obligation structurally, not merely
  its reported digests. This legacy interface is semantic-only: it
  does not compare the source-model digest to fresh extraction, and
  must not be used for source-model-bound project replay.
- `check_project_bound(&requirement, &definitions, &goal, digest)`
  additionally requires that the artifact carry exactly the supplied
  digest (rejecting standalone artifacts and mismatches) and compares
  the entire regenerated semantic obligation structurally. The caller
  must regenerate both the semantic obligation and the source-model
  digest from the checked current project.

All evidence validation delegates to `list_proof::check` with default
limits. There is no search, compiler invocation or file I/O in the core
replay API. The inventory digest itself is not recomputed by this core;
the frontend's trusted requirement and model extraction are essential
for project-bound replay. The executable proof model identity is a
session-structural identity, not a complete stable qualified declaration
or environment identity across projects. Its documented ownership and
specialization-binding limitations still apply. A saved proof may
establish the current obligation even if the current source proof
script is invalid; replay is not fresh script verification. Detached
replay has no way of authenticating the stated source or implementation
names. This is an
experimental same-checker replay, not an independent verdict, formal
verification of the Rust checker, parity result, or release claim.
