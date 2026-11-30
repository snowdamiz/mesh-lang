# Experimental first-order proof replay, version 2

This is a positive, same-checker replay format for the first-order
`mesh_verify_core::proof` calculus in [core-judgments.md](core-judgments.md).
It does not admit dependent/list proofs, new rules, negative verdicts, or
externally trusted theorem facts. It is separate from scalar replay.
Successful detached replay proves the **stated model** with the existing
proof checker; it is neither an independent verdict nor evidence that the
model was extracted from the current compiled project.

## Header and payload

The top-level object has these required fields in this exact order:

| Field | Version 2 value or type |
| --- | --- |
| `format` | `"mesh-native-proof-replay"` |
| `artifact_version` | `2` |
| `model_version` | `1` |
| `semantics_version` | `1` |
| `evidence_version` | `1` |
| `verifier_version` | `1` |
| `evidence_kind` | `"first-order-proof"` |
| `hash_algorithm` | `"sha256"` |
| `source_model_digest` | `null` or an array of exactly 32 unsigned byte values |
| `requirements` | Nonempty array of proof requirements |
| `declarations` | Dependency-ordered array of first-order declarations |
| `obligation_digest` | 64 lowercase hexadecimal digits |

A proof requirement is an object with `requirement` (the existing scalar
replay `Requirement` structure, in its existing field order) followed by
`theorem` (a first-order declaration ID). A declaration ID is an object
with `module` (exactly 32 unsigned byte values) followed by `ordinal`
(unsigned 32-bit integer). The ID is a model identity, not authenticated
provenance. A requirement's inventory digest is an opaque identity
produced by the existing inventory frontend.

The required (nullable) `source_model_digest` field records an opaque
source-model identity supplied by the extraction frontend. It is
`null` for a pure logic model with no executable imports. Where present,
it binds the caller's extracted model identity, not an authenticated
provenance record or proof of extraction correctness. In particular,
the [executable proof model identity](proof-model-identity.md) describes
the scope and limitations of the session-model digest; carrying it in
this artifact does not establish stable cross-project source ownership.

Requirements are sorted lexicographically by the tuple
`(package, module, function, arity, signature)`: strings compare by UTF-8
bytes and arity compares numerically. Duplicate target keys are forbidden,
including entries differing only in access or digest. Every requirement
field must be nonempty except that arity may be zero; access is
`theorem`, `public`, or `private`; the inventory digest is exactly 64
lowercase hexadecimal digits. Every requirement binds to one distinct
theorem declaration. Every theorem declaration must be bound, including
ones used by later proofs. Definitions do not get requirement bindings.
Declaration IDs are unique across both kinds.

For named theorems, arity cannot exceed the number of leading telescope
entries, following the body of `Forall` or the conclusion of `Implies`.
Source-declared parameters and connectives explicitly written in the
proposition are indistinguishable in this IR; exact source parameter
identity comes from project matching, not detached replay. For
public/private result laws, arity equals the number of leading
`Forall` entries. Requirement metadata does not itself assert the
proposition's meaning or its relationship to a source function.

The ordered declaration tree is the raw first-order AST from
`compiler/mesh-verify-core/src/proof.rs`. The JSON grammar is the external
Serde enum representation: unit variants are strings, newtype variants
are one-key objects with the variant name and its payload, tuple variants
are one-key objects with an ordered array payload, and struct variants
are one-key objects with the declared named fields in their declared
order. For instance, `"True"`, `{"Int":-9223372036854775808}`,
`{"Forall":["Bool","True"]}`, and
`{"ForallIntro":"Truth"}` are syntax fragments. A declaration variant is
`Definition` with fields `id, sort, body` or `Theorem` with fields
`id, proposition, evidence`. The enum variants, tuple lengths, enum tags,
field names and field order in the version 1 first-order source are
part of the format. No maps, omitted fields, implicit defaults, or
implicit external facts are permitted.

## Canonical wire encoding

The wire encoding is compact UTF-8 `serde_json` serialization in field
order, without whitespace outside strings, byte-order mark, or trailing
newline. Strings use standard `serde_json` escapes; identifier bytes
are preserved without Unicode normalization. Integers use exact decimal
literals, not floating point: signed i64 for machine integer terms,
unsigned u64 for Nat literals, unsigned u32 for IDs and levels, and bounded
unsigned integers for counts and arity. Unknown/missing/duplicate fields,
unknown enum tags, reordered fields, alternate encodings of equal values,
trailing input, and unsupported headers are rejected. Declaration order is
significant; no renormalization, pruning, or reindexing is performed.

`ProofArtifact::new` sets the source-model digest to `None` (JSON `null`).
`ProofArtifact::new_bound(requirements, declarations, digest)` sets it
to `Some(digest)`. Both sort the requirements and check all payloads
before returning. `decode` accepts only bounded bytes that reserialize exactly
byte for byte and pass all model and evidence checks. `encode` and
`check` revalidate even after payload mutation. The public AST Serde
traits are syntax-only; callers must not directly deserialize recursive
nodes from untrusted input. Input from outside the trust boundary must
go through `ProofArtifact::decode`.

## Obligation identity

Compute SHA-256 over the following concatenated bytes:

1. ASCII `mesh-first-order-obligation-v2` and a NUL byte.
2. Model version and semantics version, each unsigned u32 little-endian.
3. Unsigned u32 little-endian byte length of the following canonical JSON.
4. Compact canonical JSON three-element array
   `[source_model_digest,requirements,declarations]`. The source-model
   digest uses its exact wire encoding (including `null` when absent).
   The requirements include every metadata field and its theorem ID. The
   declarations are projected to semantic declarations: definitions keep
   exactly `id, sort, body`; theorems keep exactly `id, proposition`.
   The enclosing enum tags and field order remain unchanged. The theorem
   `evidence` field is **absent** from this projection.

The hash is written as lowercase hexadecimal. It binds the full ordered
semantic environment and nullable source-model identity, not a normalized
equivalence class or just a reachable subset. Even unused definitions
are included. Changing the source-model identity, including its presence
or absence, changes the obligation digest. Proof script
changes that leave the projected model unchanged leave this digest
unchanged, but change artifact bytes and must still supply valid evidence
to construct a new artifact. The hash is not an acceptance certificate.

Golden example: one requirement with package `example`, module
`<logic>`, function `truth`, arity `0`, signature `Prop`, access
`theorem`, and inventory digest of 64 `a` characters maps to declaration
ID `([0;32],0)`. This declaration's proposition is `"True"` and evidence
is `"Truth"`. With `source_model_digest: null`, its obligation digest is
`ab3a1aefd2699884d4b95900ae2eee9d9d0f0ffa0c425fda8927d82a75299022`.
With a source-model digest of 32 copies of the byte 42, its obligation
digest is
`9d1188eafcdf7d4142684c7215007b28cd15320119323ee819a703e6fc82b84f`.
The core test fixes both artifacts' canonical bytes. Version 2 rejects
version 1 artifacts rather than inferring a missing source-model binding;
the model, semantics, evidence and verifier versions remain unchanged.

## Limits and acceptance

Version 2 retains the deliberately conservative limits (unsupported/exhausted
means no positive replay):

| Resource | Limit |
| --- | ---: |
| Artifact bytes | 16 MiB |
| JSON nested arrays/objects | 96 |
| JSON lexical tokens (keys, scalar values, container openers) | 1,000,000 |
| AST depth (root term, proposition, or evidence is 1) | 44 |
| Combined AST nodes (including evidence annotations) | 100,000 |
| Declarations | 4,096 |
| Requirements | 4,096 |
| Each requirement string | 256 KiB UTF-8 |
| Aggregate requirement string bytes | 16 MiB |
| Arity | 44 (and telescope check above) |

An iterative byte preflight bounds raw JSON bytes, container depth and
lexical token count **before** recursive syntax decoding. Serde validates
JSON grammar and types, keeping its own default recursion limit. An
iterative typed traversal bounds AST nodes/depth before recursive
serialization or proof checking, including in-memory constructed or
modified artifacts. Serialization uses a byte-limited writer, followed by
the same JSON preflight. The checker uses its existing default depth and
shared step budget for the complete declaration sequence
(`proof::Limits::default()`). All artifact creation, decoding, encoding
and checks require successful `CheckedEnvironment::check_declarations`.
There is no unchecked insertion of theorem facts.

`check_project(requirements, declarations)` is semantic-only project
matching for an unbound named logic model with no executable imports.
The caller must enforce that source restriction; the API rejects artifacts
carrying a source-model digest. For a model with executable imports, use
`check_project_bound(requirements, declarations, digest)` with a freshly
regenerated digest, which requires the stored digest to be present and
exactly equal to the provided value.

Both methods check the saved artifact and compare the exact complete
regenerated inventory (order independent) and ordered semantic declaration
sequence structurally, not by a reported digest alone. Definition types
and bodies, theorem propositions and all IDs are compared; evidence is
intentionally excluded from project matching, but saved evidence must
still check. Neither method establishes that a current source proof script
itself checks; fresh script verification must separately establish that.
The caller is responsible for extracting the complete current obligation,
using deterministic checked declaration identities and all source
dependencies, without admitting unsupported constructs or silently
omitting requirements. Detached replay checks proof evidence and the
artifact's internal identity consistency, but cannot independently
establish the claimed source-model digest's correctness or freshness.

This experimental format is not a release gate, an independently checked
kernel, a substitute for preservation, or proof of frontend-to-runtime
faithfulness. No backwards compatibility or automatic translation from
legacy or scalar evidence is implied.
