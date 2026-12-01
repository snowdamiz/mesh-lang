# Independent source review: fast dependent replay writer

**Disposition: PASS (source-level review; no blocking findings).** The
direct numeric certificate encoder preserves the previous compact derived
Serde representation, output bounds, obligation digest inputs, and
checked acceptance path. The new byte oracle compares whole wire artifacts,
not merely individual certificate rows.

## Scope and evidence

Reviewed the dirty `compiler/mesh-verify-core/src/dependent_replay.rs`
against HEAD `3e5b1e51f54954cbe0e384ad34cae2b9c553ec38` (old file blob
`c7a213da5`, reviewed dirty blob
`ea8c3dd56efd82988851afbeb37a79fed1529e94`). Cross-checked the unchanged
wire definitions, dependent expression construction, scalar certificate
schema/checks, and the accompanying replay-format documentation.
Other dirty implementation changes are outside this review.

The parent reports **233 core tests passed, including both new writer
tests**. That is supplied execution evidence, not an independently
executed or freshness-verified receipt. This assignment was read-only
apart from this report: no tests/builds, installations, staging, commits,
or worktrees were performed. No performance or release qualification
claim is made here.

## Exact representation

The relevant new functions are `decimal_u32`, `BoundedWriter::certificate`,
`wire_nodes`, and `wire_artifact` (dependent_replay.rs:431–528). The
previous `bounded_json` serialized the entire derived wire value with
Serde's compact formatter. The new writer has the following correspondence:

| Component | Comparison with the previous derived encoding |
| --- | --- |
| Artifact | All 13 members appear in the original declaration order: format, artifact_version, model_version, semantics_version, evidence_version, verifier_version, evidence_kind, hash_algorithm, source_model_digest, requirements, nodes, declarations, obligation_digest. The final member has no trailing comma. |
| Expression table | Same ordered array, with commas only between entries. Every non-ScalarProof node is still serialized by its derived Serde implementation. |
| ScalarProof | Same externally tagged object, with proposition followed by certificate. Proposition is still serialized with Serde. The old Arc adapter serialized the referenced certificate directly; the new path borrows that same value. |
| Certificate and BDD rows | Same nodes then gate_roots order; each row is an object containing var, low, high in that order (scalar_certificate.rs:22–37). Neither deserialize-only custom hook changes serialization. Empty arrays, multiple rows, and roots use the same compact separator rules. |
| Ordinary values | Header values, requirement fields, global IDs, declarations, option values, ordinary literals and digest strings still use compact Serde. In particular, user strings are never interpolated into raw JSON by the new path. |

For a u32 value, the decimal loop emits the remainder modulo ten and
divides by ten until the quotient is zero, filling the buffer from the
end. The returned suffix contains exactly the unsigned decimal digits
in order, including one zero digit for zero. A u32 has at most ten
digits, so the ten-byte buffer suffices even at 4,294,967,295, and the
index cannot underflow. There are no signs, leading zeros, exponents,
locale-dependent characters or intermediate string allocations.
Each numeric field and root is the same u32 as in the derived serializer.

All manually emitted property names and tags are fixed ASCII identifiers
with no escaping requirements, and punctuation has no added whitespace.
Serde continues to provide exactly the previous escaping and encoding
for dynamic values. Combining these local equalities proves equality of
the complete byte sequence, conditional on successful serialization,
rather than only equivalence of parsed JSON.

The same encoder still expands expressions in postorder, charges each
occurrence before descending, and clones only the Arc handle for a
certificate (lines 601–758). The new serializer iterates each occurrence
in full, with no sorting, normalization, deduplication, or omitted
shared references. The wire versions and all derived wire definitions
remain unchanged.

## Resource limits and failure paths

* At lines 197–234, all output appends, including Serde's `write` and
  `write_all` calls, use one byte-bound check before extending the vector.
  Starting from an empty writer, length remains at most 16 MiB, so the
  subtraction of current length from the limit is safe. The byte cap
  is inclusive and counts UTF-8/escaped output bytes, not characters.
  No temporary full certificate serialization or copied certificate
  array is introduced.
* Direct append failure returns the same
  `LimitExceeded { resource: "artifact bytes", limit: MAX_ARTIFACT_BYTES }`
  as the old writer's IO-error mapping. Ordinary Serde serialization
  retains that mapping and the separate non-IO JSON error. A partially
  written buffer on error is private and never returned as checked
  bytes. The limit describes output length, not an exact process heap
  allocation ceiling.
* Both production output paths call `finish`, which runs the unchanged
  preflight on all completed bytes before returning them. The 16 MiB,
  16-level depth, and 1,000,000-token limits are therefore retained,
  including all enclosing containers, keys, scalar values, and
  repeated certificate occurrences (separators are not tokens). Raw input preflight also
  remains before Serde decoding.
* Typed array deserializers, expression reference checks and unfolding
  limits are unchanged. The 100,000-expression occurrence cap,
  declaration/requirement/telescope limits, and certificate-specific
  node/root bounds remain in their existing locations. In-memory
  ScalarProof construction is still constrained by `Expr::new`
  (dependent.rs:138–175), including aggregate certificate elements.
  The kernel still charges scalar proof replay per invocation and
  calls the existing scalar certificate checker. The fast writer is
  an encoding helper, not an independent certificate validator.

Hence the optimization changes neither the admitted serialized output
nor the external limit errors; as before, lexical preflight follows
bounded serialization. No new bound relaxation or unchecked success
path was identified.

## Digest and acceptance path

`obligation_digest` (lines 1033–1066) still invokes
`wire_model(declarations, false)`. The new `semantic_payload` writes
the same four-element compact JSON tuple in order:
source_model_digest, requirements, nodes, declarations. Its only
special handling is the byte-equivalent node writer. The projection
still excludes theorem evidence through `Encoder::declaration`, with
Serde omitting the None evidence member; certificates that occur in
semantic roots (for example, definition bodies) are still represented
in full. Hash domain, little-endian model and semantics versions,
little-endian payload length, payload bytes, SHA-256, and lowercase
hex formatting are unchanged. The preflight cap also keeps the length
cast to u32 exact. Equal projection bytes thus imply identical obligation
digests without a format/version change.

The unchanged caller structure at lines 1100–1328 is important:

* Fresh construction validates/sorts bindings, computes the digest,
  serializes the complete evidence-bearing model, and checks the
  environment before returning the artifact or CheckedDependentBytes.
* Checked export consumes the existing CheckedDeclarations capability,
  computes model identity, applies the same output checks, and enforces
  the existing cumulative CHECK_STEPS ceiling before returning bytes.
* Mutable encode/check still validate binding and digest syntax,
  serialize, recompute/compare digest, and replay all evidence.
* Decode still preflights raw bytes, performs typed Serde parsing, checks
  headers, reconstructs nodes/declarations, regenerates canonical bytes,
  compares those bytes exactly to the input, and only then checks
  digest and evidence. The new writer does not replace any of those
  checks with parsed-value equality or trust in a certificate.
* Project replay still checks the artifact and compares regenerated
  requirements and semantic wire model structurally; bound replay
  separately requires the expected source model digest.

No changes to proof rules, checker fuel, checked capability creation,
project binding, or canonical rejection criteria were found in this
diff.

## Oracle and regression coverage

1. **fast_scalar_certificate_serialization_matches_serde**
   (lines 1971–2047): builds a complete WireArtifact from the ordinary
   fixture, modifies a requirement signature to include Unicode,
   newline, tab, NUL, quote and backslash, and inserts multiple
   ScalarProof occurrences alongside ordinary BoolLit and maximal
   u64 NatLit nodes. The certificate arrays include zero, one, every
   decimal width transition (both sides), u32::MAX, an empty
   certificate, and repeated occurrences sharing the same Arc.
   The first assertion compares the complete finished fast artifact
   against `bounded_json(&wire)`: it includes headers, all
   requirements, all node entries, declarations and the final digest
   member. The second compares the complete semantic tuple from the
   new writer against the derived tuple serializer. These are direct
   byte comparisons, not just a fast-writer round trip or parsed JSON
   comparison. The oracle shares the byte-limited IO sink but does not
   use the new manual schema or decimal formatter, so is independent
   with respect to the encoding under review.
2. **fast_scalar_certificate_serialization_retains_output_bounds**
   (lines 2051–2113): preloads the writer to near its byte limit and
   calls the actual fast certificate routine. Exactly enough space
   succeeds with the derived reference suffix; the selected smaller
   capacities fail with the exact byte-limit error without crossing
   the cap. For lexical preflight, a certificate with empty roots
   contributes five fixed tokens plus seven per row. The two row
   counts are 142,856 and 142,857, yielding 999,997 and 1,000,004
   tokens, respectively. The short decimal rows keep both cases
   below the byte cap, so the latter failure specifically exercises
   the token limit rather than an unrelated resource limit.

Existing complementary coverage remains useful:
`golden_semantic_digest_and_wire` pins public output and old digest
values for both absent and present source metadata;
`scalar_signed_proof_round_trip_and_tampering` exercises actual
checked scalar proofs, fresh and checked export, canonical field-order
rejection, and invalid certificate rejection after digest checks;
`scalar_proof_wire_identity_and_bounds` tests typed limits and
semantic-root certificate identity; and `malformed_wire_and_limits`
checks noncanonical syntax, bad references, and other bounds.

### Nonblocking follow-up

The new oracle intentionally uses synthetic wire syntax, with appended
nodes not necessarily reachable and an unchanged digest after mutation.
It proves full wire serialization equivalence, **not** validity of
those synthetic proofs. Its tuple assertion uses the same wire
declarations (including evidence), rather than independently building
the true evidence-elided projection. The production projection is
unchanged apart from encoding, and existing golden and checked-proof
tests complement this. For stronger future regression coverage, compare
actual public checked scalar-proof bytes to the complete derived
WireArtifact serialization and compare a true `wire_model(..., false)`
projection containing a semantic-root certificate to the old tuple
serializer (including omitted evidence and present source metadata).
A mixed direct/Serde byte-bound test for an entire artifact would also
complement the isolated certificate boundary test. These are coverage
improvements, not current correctness defects.

The format documentation accurately describes the reviewed behavior.
Keep the derived byte oracle synchronized with future schema changes;
the fixed field order is now an explicit implementation invariant.

**Recommendation:** accept this optimization for parent-owned
verification. No code change requested by this review. The reported
233-test pass is consistent with the inspected coverage, but is not a
substitute for the repository's authoritative verification/proof gates
on the final candidate.
