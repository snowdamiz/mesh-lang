# Experimental dependent proof replay, artifact/evidence/verifier version 2

This is a positive, same-checker replay format for the mathematical
dependent calculus in [dependent-core-judgments.md](dependent-core-judgments.md).
It contains the complete typed environment and proof terms; it does not
add kernel rules, axioms, externally trusted theorem facts, or a proof
search facility. It is separate from first-order, list, and scalar replay.
Successful detached replay checks the **stated model**, not its
correspondence to a source project, and is not an independent verdict.

## Header and inventory

The top-level JSON object has these required fields, in this order.
Artifact version is 2 because source-model identity is now included in
the wire format and obligation digest. Model and semantics versions remain
1, and evidence and verifier versions remain 2 (the scalar proof rule uses
scalar circuit evidence version 2). Previous preview artifacts are rejected
and must be regenerated, even when they do not contain scalar certificates
or source-model bindings.

| Field | Current value or type |
| --- | --- |
| `format` | `"mesh-native-dependent-replay"` |
| `artifact_version` | `2` |
| `model_version` | `1` |
| `semantics_version` | `1` |
| `evidence_version` | `2` |
| `verifier_version` | `2` |
| `evidence_kind` | `"dependent-proof"` |
| `hash_algorithm` | `"sha256"` |
| `source_model_digest` | `null` or an array of exactly 32 unsigned byte values |
| `requirements` | Nonempty array of theorem bindings |
| `nodes` | Flat array of expression nodes |
| `declarations` | Dependency-ordered array of declarations |
| `obligation_digest` | 64 lowercase hexadecimal digits |

The source-model digest is opaque frontend-supplied metadata. Pure logic
artifacts can use `null`; an artifact with a binding contains the exact
32-byte identity supplied during export. The field is required even when
its value is `null`. The kernel does not interpret the digest or establish
its correspondence to checked source. For the limits of executable-model
identity, see [proof-model-identity.md](proof-model-identity.md).

A binding has fields `requirement` (the existing replay `Requirement`
structure) and `theorem` (a GlobalId), in that order. A requirement has
fields `package, module, function, arity, signature, access,
requirement_digest` in that order. Each string is nonempty; access is
`theorem`, `public`, or `private`; the inventory digest is an opaque
identity of 64 lowercase hexadecimal digits supplied by the frontend.
Bindings are sorted by the tuple (package, module, function, arity,
signature), comparing strings by UTF-8 bytes and arity numerically.
Duplicate target keys are forbidden even if access or digest differ.
Each binding refers to a distinct theorem declaration, not to a
definition, family, or constructor. At least the stated number of
leading syntactic Pi binders must exist in the theorem proposition.
Pi does not distinguish source parameters from hypotheses and
additional logical binders, so exact source arity is established by
project matching, not detached replay.

An ID has fields `owner` (exactly 32 unsigned byte values) and
`ordinal` (unsigned 32-bit integer). IDs must be globally unique,
including IDs of families and their constructors. They are model
identity coordinates, not authenticated source provenance. Checked
library theorems may be present without bindings; every such
declaration is checked exactly as a requested theorem is checked.

## Flat expression table

The wire expression array is a nonrecursive syntax. Nodes use explicit
case-sensitive tags, with no reliance on Rust discriminants or pointer
identities. A leaf unit tag is a JSON string. A single-payload tag is a
one-key object holding the payload. Multiple ordered arguments are
arrays, and named arguments are objects in the specified field order.

All expression references are zero-based unsigned 32-bit indices into
`nodes`. Each node's child reference **must be strictly earlier** than
the node itself. Declaration roots are indices into the completed
table. The table is built by walking each declaration (in declaration
order), visiting each expression root in the order listed below, then
walking its children in order, appending the parent after its children.
Every occurrence gets its own node; there is no interning, pointer-based
deduplication, or sharing compression. In particular two equal children
are emitted separately even if their in-memory Arc is identical.
This unique postorder occurrence encoding excludes unused nodes,
alternate table layouts, and repeated references. For example:
`["Nat",{"NatLit":0},{"NatLit":0},{"Eq":[0,1,2]}]` describes
equality of two Nat zero literals with root index 3.

| Tag | Payload (expression references unless noted) |
| --- | --- |
| Sort | u8 sort level |
| Local | u32 relative de Bruijn index |
| Global | GlobalId |
| Pi | [domain, codomain] |
| Lam | [domain, body] |
| App | [function, argument] |
| Let | [type, value, body] |
| Bool, Int, Nat | No payload |
| BoolLit | JSON boolean |
| BoolEliminate | object: motive_sort (u8), motive, subject, on_false, on_true |
| IntLit | u64 bit pattern of signed machine integer |
| NatLit | u64 |
| NatEliminate | object: kind (u8), motive_sort (u8), motive, subject, zero, succ |
| Prim | [primitive_id (u8), array of arguments] |
| Eq | [carrier, left, right] |
| ScalarProof | object: proposition, certificate (scalar BDD certificate object) |
| Refl | [carrier, value] |
| Transport | [carrier, left, right, family, equality, evidence_or_value_at_left] |
| Eliminate | object: family (GlobalId), kind (u8), motive_sort (u8), motive, subject, branches (array) |

Primitive IDs are fixed: 0 BoolNot, 1 BoolAnd, 2 BoolOr, 3 BoolEq,
4 IntNeg, 5 IntAdd, 6 IntSub, 7 IntMul, 8 IntEq, 9 IntLt, 10 IntLe,
11 NatSucc, 12 NatAdd, 13 NatSub, 14 NatMul, 15 NatEq, 16 NatLt,
17 NatLe. Elimination kinds are 0 Case and 1 Induction. Unknown tags
or operation IDs are rejected. The kernel checks scopes, sorts, primitive
arities, typed eliminator motives, branch types and counts, and all other
typing judgments; decoding is not a typing judgment.

`NatEliminate` is a primitive Nat eliminator, distinct from the
family-based `Eliminate`. Its four child references are visited in the
order motive, subject, zero, succ, all in the ambient scope. The kernel
checks the zero branch at the motive applied to zero, and the successor
branch as a function of the predecessor (and, for Induction, its
induction hypothesis). Each child counts toward the same unfolded size,
depth, and occurrence limits as all other expressions. Both kind and
motive_sort, and all four children, participate in semantic identity
when this node occurs in a semantic root.

Empty Prop elimination uses the existing `Eliminate` tag and an empty
branches array. The kernel permits a data-valued motive for a checked
empty Prop family, still checking the motive and subject; merely supplying
an empty branches array for a nonempty family does not permit this rule.

The Nat eliminator and empty-family rule are experimental extensions
that did not change existing tag encodings or introduce their own digest
algorithm.

`ScalarProof` has one expression child, the proposition. Its certificate
is a flat object with fields `nodes` and `gate_roots` in that order,
using the scalar certificate schema: each BDD node has unsigned u32
fields `var, low, high`, in that order; gate roots are unsigned u32
IDs. BDD IDs 0 and 1 denote false and true; the first array entry
has ID 2 and successive entries have consecutive IDs. These IDs are
not expression references. The certificate arrays retain their exact
order and contents, without reduction, reordering or deduplication.
They have their own scalar size bounds and also count toward the
artifact byte and JSON token limits. Every occurrence writes the
complete certificate, even when expressions share the same in-memory
certificate.

The dependent kernel checks the supplied proposition in an empty
context before normalization, translates the supported closed finite
scalar proposition into its exact Boolean obligation, and checks the
certificate against the rebuilt scalar circuit. Neither a separate
claimed scalar model nor a solver verdict is accepted as evidence.
The proposition must be within the core's supported fragment (including
Bool and signed machine Int quantifiers, scalar equality, implication
and supported scalar primitives); non-finite or unsupported
propositions are rejected. The reconstructed result must establish
the expected proposition through ordinary dependent typing.

## Declarations

The declaration tags are single-key JSON objects, with the following
ordered payload fields. Each type, body, proposition, evidence and
telescope entry is an expression root index.

| Tag | Fields, in order |
| --- | --- |
| Definition | id, ty, body |
| Inductive | id, parameters (array), indices (array), sort (u8), constructors (array) |
| Theorem | id, proposition, evidence |

Each constructor object has fields `id, fields` (array), `result`,
in that order. For expression traversal, visit definition type then
body, family parameter types then index types then each constructor's
field types and result, and theorem proposition then evidence.
Declaration, telescope and constructor order are significant.
The semantic meaning and scoping of each of these fields is exactly
that in the dependent core.

## Canonical encoding and identity

Canonical wire bytes are compact UTF-8 JSON in declared field order
using standard serde_json string escapes, no whitespace outside
strings, no byte-order mark or trailing newline. Strings are not
Unicode-normalized. Integers are exact decimal unsigned literals,
never floating point. Missing, duplicate, unknown or reordered fields,
unknown tags, alternate JSON spellings, trailing input and unsupported
version headers are rejected. All expressions are reconstructed with
`Expr::new` before re-encoding; canonical bytes must match the original
input exactly.

Compute SHA-256 over the concatenation of:

1. ASCII `mesh-dependent-obligation-v2` and one NUL byte.
2. Model version and semantics version, each u32 little-endian.
3. Byte length of the following compact JSON, as u32 little-endian.
4. Compact JSON four-element array
   `[source_model_digest,requirements,nodes,declarations]`, using the
   exact source-model digest representation from the header, with a **fresh** occurrence
   table built using only semantic roots: all definition types and
   bodies, all inductive declarations and constructor fields/results,
   and all theorem propositions. The theorem `evidence` field is
   absent, and evidence nodes are not visited at all.

The digest includes the presence or absence and exact bytes of the source-model
digest, every requirement binding and metadata field, all
declaration IDs and every semantic field, including unused declarations
and library theorem propositions. A `ScalarProof` in a semantic root
includes its exact proposition and complete certificate; a `ScalarProof`
solely in theorem evidence is omitted with that evidence. No
normalization or definitional equality is used for identity. The fresh semantic table avoids shifts
in root numbering due to proof-term changes. Its SHA-256 is written
as lowercase hexadecimal. Proof-only changes preserve the digest but
must independently pass the kernel when constructing a new artifact.
The digest is identity, not an acceptance certificate. Evidence
exclusion is an explicit model-projection convention, not a theorem of
proof irrelevance: the dependent checker can unfold theorem bodies.
Replay checks the saved model with its own complete evidence, not
conversion in an environment with substituted project proof terms.

Golden example: a requirement with package `example`, module
`<logic>`, function `truth`, arity 0, signature `Prop`, access
`theorem`, and inventory digest consisting of 64 `a` characters
maps to ID ([0;32], 0). The lone theorem's proposition is Nat equality
of 0 and 0; evidence is reflexivity at Nat 0. The semantic table
given above and the semantic declaration (proposition root 3) produce
these digests:

| Source-model digest | Obligation digest |
| --- | --- |
| `null` | `5a26b7fc4ef27d9125b9601537338cad65450f2b05802eb95dabe64ef8b6917f` |
| Array of 32 copies of byte 7 | `a427a27289526585b547ca5a38079fe84026ebc1c65cab85b88e984216423507` |

The unit test fixes the complete version 2 wire bytes for both cases.

## Limits and acceptance

| Resource | Current bound |
| --- | ---: |
| Artifact bytes | 16 MiB |
| JSON nesting | 16 |
| JSON lexical tokens (keys, scalar values, container openers) | 1,000,000 |
| Expression nodes, summed over all unfolded declaration roots (including evidence) | 100,000 |
| Expression depth (root = 1) | 128 |
| Top-level declarations / requested bindings (each) | 4,096 |
| All global declarations including constructors | 16,384 |
| Each requirement string | 256 KiB UTF-8 |
| Aggregate requirement string bytes | 16 MiB |
| Arity | 128, also limited by syntactic Pi telescope |
| Family parameter + index entries / parameter + constructor field entries | 64 |
| Constructors per family / branches per eliminator | 256 |
| Primitive argument entries | 2 |
| BDD nodes per scalar certificate | 500,000 |
| Gate roots per scalar certificate | 250,000 |
| Shared checker steps | 100,000,000 |
| Shared checker depth | 128 |

An allocation-free iterative byte preflight checks the raw JSON byte,
container-depth and token bounds before Serde parses. Variable-size
typed wire arrays have bounded deserializers. Wire reconstruction is
iterative, accepts only earlier-child references, and enforces the
core's per-expression unfolded size (262,144 nodes) and depth bounds
with `Expr::new`. Before serializing or checking any reconstructed or
in-memory payload, occurrence traversal charges the aggregate
expression bound before descending, including repeated subtrees.
Serialization uses a byte-limited writer and the same JSON preflight.
The large scalar certificate arrays use a direct compact JSON writer for
their fixed field names and unsigned decimal values, while ordinary wire
values (including escaped strings) use Serde. This applies to both full
artifacts and the semantic projection: every certificate occurrence is
written in full, with no extra copy of its arrays or change to the
canonical representation. Tests compare both outputs byte-for-byte with
the derived Serde encoders, including decimal boundaries and shared
certificates, and exercise the byte and token limits.
The dependent kernel additionally enforces its environment node,
universe, and other resource limits. Exhaustion is rejection, not a
partial positive verdict.

Each invocation of the scalar proof rule reserves 34,000,000 steps
from the same shared budget before certificate replay, in addition to
translation and size accounting. This fixed charge covers bounded
circuit construction (8,000,000), certificate checking (25,000,000),
and polynomial normalization (1,000,000) work. The artifact's
100,000,000-step allowance covers two certified signed-order lemmas
(68,000,000 reserved steps), leaving 32,000,000 for ordinary dependent
checking, translation and accounting. There is no separate unbounded
allowance, and sharing a certificate does not discount replay.

`DependentArtifact::new` constructs an artifact with no source-model
binding. `DependentArtifact::new_bound(requirements, declarations, digest)`
includes the supplied digest. Both sort requirements and check the entire
artifact.
`DependentArtifact::new_encoded(requirements, declarations, source_model_digest)`
uses the same checked construction with an optional source-model binding,
but returns immutable canonical bytes rather than mutable artifact syntax.
It checks the complete declaration environment under the fixed replay limits.

`DependentArtifact::new_encoded_from_checked(requirements, checked, source_model_digest)`
instead consumes the opaque `CheckedDeclarations` token produced by the
core when consuming a checked environment. The token contains the exact
ordered declarations including all evidence, not just the semantic projection
or an obligation digest. It is not possible to supply replacement declarations
or evidence to this constructor. Requirements are sorted and validated against
that sequence; the source-model digest remains opaque metadata whose
correspondence to checked source the frontend must establish.
The same semantic digest, full canonical serialization and all wire limits
apply. The token's cumulative charges for successful declaration checks must
fit the fixed 100,000,000-step allowance, even if the original checks used
larger or separate budgets. Each original check used a depth limit no greater
than the replay limit of 128. The checker takes the same deterministic
metered path on identical syntax and prefix, independent of sharing and of
the initial allowance on successful checks; unrelated queries and failed
appends do not count toward replaying the retained sequence.
Thus previously checked declarations need not be checked a second time in
ordinary compiler export.
The semantic model projection and full evidence wire still require separate
traversals and serializations, and saving still hashes the complete canonical
bytes for the artifact's content-addressed filename. The format, versions,
digest, resource limits, primary evidence checking and verifier defaults
are unchanged. This optimization does not reuse unchecked proof terms or
cache acceptance for later mutable or external data.

`decode` requires canonical bytes, matching obligation digest, valid
bindings and valid evidence. `encode` and `check` revalidate even
after payload mutation. The raw and mutable artifact APIs require successful
`dependent::check_environment` over the whole ordered sequence under
one fixed shared budget, including unrequested library theorems. The token
constructor is only an alternative for an already checked exact sequence.
No declaration is inserted as a trusted fact.

`check_project(requirements, declarations)` is a semantic-only comparison:
it first checks the saved
artifact, then compares the full regenerated inventory (independent of
inventory order) and ordered semantic model structurally using the
canonical semantic projection, not just a reported digest. The current
proof expressions are not part of this comparison; it establishes
replay of saved evidence for the exact regenerated model, not
correctness of the current proof script. The caller must regenerate
every required target and the full semantic environment from the
checked source, preserving exact identity, rejecting unsupported
constructs, and never silently omitting obligations. It does not compare
the source-model binding, even if one is present in the artifact.

`check_project_bound(requirements, declarations, digest)` additionally
requires that the artifact carry exactly the supplied source-model digest.
Missing and mismatching bindings are rejected, even when the requirements
and dependent semantic model are identical. It performs all the same
structural and evidence checks as `check_project`. The caller must freshly
regenerate the digest from the checked project, never copy it from the
untrusted artifact, and use this API when a source-model binding is
required. A matching opaque digest is not standalone evidence of source
ownership, extraction fidelity, or completeness; these remain frontend
responsibilities.

This experimental artifact does not establish independent checking,
formal soundness, source-model fidelity or preservation, full parity,
release qualification, or backward compatibility with other artifact
formats.
