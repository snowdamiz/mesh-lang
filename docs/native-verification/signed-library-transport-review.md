# Independent source review: signed scalar library fixture transport

**Disposition: PASS (source and committed-data review; no blocking
findings).** The binary fixtures preserve the exact finite models and
ordered certificate values, bind the transport to the current evidence
and model versions, and retain both primary and independent proof
checking. The private representation does not become a public artifact
format or a trusted proof verdict.

## Scope and evidence

Reviewed commit `f408a857d3906ffb5bc4da5d12882734e187bf7e` against its
parent `6943e36006111881a84f856a97c93b518f3077d7`, specifically
`compiler/meshc/src/verify_dependent_builtins.rs` and the replacement of
its two embedded JSON fixtures. Inspected committed Git objects, not
unrelated dirty working-tree modifications. Cross-checked the core
scalar model, certificate, primary and second dependent checkers, public
replay representation and accompanying documentation.

The same commit also changes the public JSON writer. That separate
optimization has its own source review in
[fast-dependent-writer-review.md](fast-dependent-writer-review.md);
this report addresses its interaction with the library transport, not
a new full review of the writer.

No tests, builds, regeneration, installations, staging or commits were
performed for this assignment. The parent owns focused build and
regeneration verification. The only written deliverable is this report.
No performance measurement, executed proof receipt, or release
qualification is claimed.

## Exact committed evidence

I independently read the original JSON and new binary Git blobs, using
Python's JSON parser and explicitly little-endian fixed-width unpacking
(`<8s5I` for the header, `<III` for node records, `<I` for roots).
This was a read-only comparison of committed data, not execution of the
implementation's decoder, proof search or test suite.

Both headers contain the eight bytes `MESHSB01`, evidence version 2
and model version 1. Both old JSON objects contain evidence version 2.

| Fixture | Old JSON bytes | New binary bytes | Model bytes | BDD nodes | Gate roots |
| --- | ---: | ---: | ---: | ---: | ---: |
| `verify_dependent_int_le_trans` | 1,364,403 | 464,957 | 573 | 38,313 | 1,150 |
| `verify_dependent_int_le_reversal` | 858,490 | 297,124 | 376 | 24,514 | 638 |

For transitivity the exact expected length is
28 + 573 + 12 × 38,313 + 4 × 1,150 = 464,957 bytes.
For reversal it is
28 + 376 + 12 × 24,514 + 4 × 638 = 297,124 bytes.
The actual lengths equal these expressions.

For **each** fixture, the extracted model bytes equal compact JSON
serialization of the original model with its original field order.
Every decoded `(var, low, high)` record equals the corresponding old
JSON record, in order; every gate root equals its corresponding old
value, in order. This is full sequence equality, not just agreement in
counts, hashes, final roots or mathematical truth. No node renumbering,
compaction, gate omission, or change to any certificate value occurred
in this conversion.

SHA-256 fingerprints of the inspected committed blobs:

| Fixture | Representation | SHA-256 |
| --- | --- | --- |
| transitivity | old JSON | `496588d3e57bad6e897f3fae9517ce142105acf2efdae557493c9da0d8f1b62c` |
| transitivity | new binary | `124a781bdf49f06176c336372761c2951dfaaf43ed3aea71c78c7c46f2501814` |
| reversal | old JSON | `90b96a73f9944df1ff45eb70e90f4017df1cfafde5ef9c27cc1eae05f94d99fd` |
| reversal | new binary | `9aa4658f73a5f9b0bcad72abdef093804b901caabb9f622fcdf7b8346405d1a9` |

These fingerprints identify review inputs; they are not new runtime
authentication requirements.

## Mathematical obligation and version binding

The proposition constructors (`int_le_trans_proposition` and
`int_le_reversal_proposition`), signed comparison primitive, theorem
IDs, and theorem bodies outside the transport conversion are unchanged.

* In transitivity, the three scalar binders are a, b, c. The first
  premise's indices (2, 1) select (a, b); the second premise's
  indices (2, 1), after introducing one proof binder, select (b, c).
  The conclusion's (4, 2), after introducing both proof binders,
  selects (a, c). The decoded model contains three Int inputs,
  exactly those three ordered LtEq comparisons, equality to true
  for each, nested implications represented by Not and Or, and a
  true expected result (actual node 15, expected node 16).
* In reversal, the two scalar binders are a, b. The premise's (1, 0)
  selects (a, b), compared for equality to false. Under that proof
  binder the conclusion's (1, 2) selects (b, a), compared for
  equality to true. The decoded model contains two Int inputs,
  these two comparisons in that order, the implication and a true
  expected result (actual node 9, expected node 10). The public
  theorem still uses the ordinary checked Not-to-false Bool
  eliminator before applying this closed scalar lemma. It does not
  install a new negation axiom.

These are valid statements of total signed 64-bit order:
(a ≤ b ∧ b ≤ c) implies a ≤ c; if a ≤ b is false then b < a and
hence b ≤ a. The argument covers equality and both signed endpoints
without needing any arithmetic or a non-overflow assumption.
The unchanged primary circuit builder implements LtEq as
not(lt(b, a)); its lt routine flips the sign bit and compares the
unsigned words from low to high, so the most significant differing
bit determines the result. This is signed, not unsigned, comparison.

The new loader (`verify_dependent_builtins.rs:1743–1839`) requires
the full transport magic and exact current `replay::EVIDENCE_VERSION`
and `scalar::MODEL_VERSION` constants, not merely values chosen in the
fixture generator. The core model version is 1, and the scalar
evidence version is 2. A stale or unknown value in any of the three
version fields fails closed. No public version constant changed.

The existing `scalar_evidence` function still reconstructs the model
from the requested proposition in an empty checked environment on
**every** invocation. Model equality is structural (ordered inputs,
all nodes, actual and expected references), not a heuristic, a
certificate equivalence claim, or a hash-only comparison. This binds
the data to the exact reconstructed finite obligation; it does not
claim to distinguish every different proposition syntax that lowers
to the same model. The returned proof node carries the actual
requested proposition and the exact decoded certificate, not a
producer-supplied model or verdict.

## Bounds and canonical representation

For input length L, model length m, node count n and root count r,
the decoder requires:

- L ≤ 4,194,304; L ≥ 28 before inspecting the header;
- m ≤ 4,096, n ≤ 500,000, r ≤ 250,000
  (the last two are the current core certificate/gate limits);
- L = 28 + m + 12n + 4r.

The maximum intermediate/final length expression allowed by the
individual count caps is 7,004,124, safely within 32-bit usize.
The independent 4 MiB cap and exact-length equality further restrict
accepted combinations. No vector allocation or model decoding occurs
until these checks pass. All subsequent slices are within the checked
total length. Each call of `scalar_word` receives exactly four bytes,
either from a fixed header slice or from an exact-size chunk;
the internal expect therefore cannot fail due to malformed lengths.
There is no platform-native struct cast, alignment requirement,
endianness dependence, compression, offset table or variable-width
integer decoding.

The model still uses `Model`'s bounded Serde arrays and rejects unknown
fields. Exact reserialization of the at-most-4-KiB model rejects
noncanonical field order, whitespace, alternative numeric syntax and
other accepted-but-noncanonical spellings. Certificate arrays are
allocated with `try_reserve_exact` after count and size validation;
allocation failure maps to `CheckError::Allocation`. Exact chunks
yield precisely n BddNode values and r u32 roots in their stored
order. Each word is a bijection between four bytes and one u32:
there is exactly one encoding for a given ordered certificate.
No padding, trailing bytes or partial records can be accepted.

Canonical here means a unique byte encoding of the stored data,
not that the decoder establishes the unique reduced BDD, that all
nodes are valid, or that there is only one possible correct
certificate for a model. Those semantic questions are separate.
Constructing the vectors directly rather than via their bounded JSON
deserializers does not evade their count limits or subsequent proof
validation.

The bounds remain inclusive; shorter legitimate records need no
special treatment. A hypothetical zero-node or zero-root certificate
may be structurally decodable, but only the kernel can accept it
for its reconstructed circuit.

## Preserved primary and independent replay

The two production OnceLocks cache model data and immutable
`Arc<Certificate>` values (or a decoding error), not a checked
environment or a successful proof check. Their callers pair each
cache with its own static embedded bytes. The binding comparison
runs even on cache hits. There is no production search fallback or
special-case trusted theorem path.

The extended builtin declarations still contain raw theorem evidence,
and `verify_logic_dependent.rs::elaborate_plan` extends the declaration
prefix then invokes `check_environment`. The proof node constructed
by the loader also passes through `Expr::new` with its per-certificate
and aggregate size bounds. On inference of a ScalarProof the primary
kernel calls `check_scalar_proof`
(`dependent.rs`, `dependent/scalar.rs`): it checks/normalizes the
closed proposition, rebuilds and validates its model, charges scalar
replay and linear-size costs per invocation, then calls
`scalar_certificate::check`. That checker rebuilds the scalar circuit,
checks every node's variable bounds, earlier child references and
strict variable ordering, checks root count and references, proves
every gate relation by bounded Shannon decomposition, and requires
the disagreement root to be FALSE. Neither the decoded model nor a
cache hit replaces any of these steps.

The independent path is also unchanged. `verify_native::check_independent`
dispatches dependent artifacts through
`check_independent_dependent` to
`dependent_independent::check_declarations`. Named-proof verdict checking
likewise passes the declarations to this checker. Its separate
normalization and scalar lowering reconstruct the obligation from the
proposition; its independent scalar-check request and fuel limits are
charged rather than memoized by certificate identity, and it invokes
`scalar_independent::check`. It consumes the full expression and
certificate values, not the embedded binary header, stored model,
compiler cache or primary checker's assertion of success. Neither
scalar checker, dependent checker nor this dispatch changed in the
reviewed commit.

## Public artifacts

The file magic and binary parser are confined to the compiler's
private fixture loading path. Public dependent wire ScalarProof
nodes still carry the proposition reference and full
`Certificate { nodes, gate_roots }` JSON representation. No fixture
path, version header, stored-model blob or certificate handle is
substituted into a public artifact. The public scalar/dependent
version constants, binding fields and digest domains are unchanged.

Since the old and new embedded data reconstruct identical expression
and certificate values, the transport change alone cannot alter
the public wire model or semantic projection for the same selected
declarations and bindings. With the companion writer's
byte-equivalence property (see its separate review), the canonical
artifact bytes and obligation digest inputs are unchanged as well.
The public decode path still reconstructs and canonically checks the
artifact and replays its proof; independent verdict mode remains an
additional check, not a property of the fixture loader. This is a
source-level conclusion about equivalent inputs and encoders, not
an executed before/after public artifact comparison.

## Regression coverage and recommendation

The existing fixture oracle now decodes, binds and checks both
embedded proofs, round-trips each through the private encoder, then
requires exact equality with a fresh deterministic search/compaction
result. The maintainer-only regeneration function generates and
checks both obligations before writing either fixture. The
producer-side compaction algorithm (retain gate roots and their
transitive children in original topological order) is unchanged.

The loader regression covers wrong transport, evidence and model
versions; truncated, shifted and trailing inputs; all three
oversized header counts; oversized total payload; and noncanonical
model JSON with adjusted length. It checks rejection of a different
obligation and checks a canonically encoded, model-matching but
corrupted certificate twice through the kernel using the same
cache. The existing reversed-conclusion regression also bypasses the
loader and requires theorem checking to reject misapplied evidence.
These are complementary checks for transport, current-obligation
binding and proof validity. They have been inspected, not executed.

Nonblocking maintenance notes:

- The arithmetic safety argument depends on the current core bounds.
  If they are significantly increased, re-evaluate the length
  calculation and u32 conversions, or use checked arithmetic.
- The private cache helper assumes a stable association between its
  byte slice and OnceLock. The production callers satisfy that
  invariant; future generalized callers should not reuse a cache
  across different fixture identities.
- Exact committed-data equality is not a replacement for successful
  current kernel replay and fresh regeneration. The parent should
  record the focused build, fixture and checking results separately.

**Recommendation:** accept the transport change for parent-owned
verification. No corrective source change is requested. The
repository's authoritative verification and proof gates remain
necessary before any release claim.
