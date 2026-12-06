# Scalar replay definition binding (artifact v2)

The scalar replay format distinguishes a detached proof of the stated scalar
model from replay against a freshly checked project. This is an M5 identity
contract, not a claim of source-to-model correctness or release qualification.
Requirement inventory v1, scalar model v1, scalar semantics v1, and the v2
certificate and verifier remain unchanged. The reference backend is unaffected.

## Binding trace

A bound artifact contains `bindings: {"frames":[...]}`; a detached artifact
contains the explicit value `"bindings":null`. The trace is a flat list in
extraction preorder. Every invocation has a frame, even repeated calls to the
same function, calls returning a parameter unchanged, and calls emitting no
scalar nodes (including Unit-returning helpers). The first frame describes
the actual implementation, followed by its helper invocations, and the last
frame describes the standalone expected function. Argument expressions are
extracted in caller order before entering the callee.

A frame has these fields in wire declaration order:

| Field | Meaning |
| --- | --- |
| `role` | `"Actual"`, `"Helper"`, or `"Expected"` |
| `parent` | Earlier frame index for a helper; `null` for roots |
| `symbol` | Exact uniquely resolved MIR symbol, not a guessed source spelling |
| `source_name` | Source owner/name of that resolved binding, not a location |
| `parameters` | Ordered concrete sorts: `"Int"`, `"Bool"`, or `"Unit"` |
| `result` | Concrete result sort |
| `arguments` | Ordered earlier scalar node IDs or `null` for Unit |
| `result_node` | Scalar node ID or `null` for Unit |
| `start`, `end` | Half-open node interval `[start,end)` including nested emissions |

Node IDs and frame indices are unsigned 32-bit integers. Names preserve their
exact spelling and contain no filesystem paths, source offsets, or host-specific
locations. The name validation permits a numeric `/arity` overload suffix.
Neither source-name display alone nor an inventory digest is proof of which
MIR declaration was selected. The extractor must resolve the declaration
uniquely and regenerate the exact trace from the checked project.

## Structural validation

The core validates the scalar model first, then checks the trace:

- There are exactly two roots, in actual/expected order, with helpers in
  preorder below the actual root. Each helper's parent is an open ancestor,
  not merely an earlier index. The expected root cannot call a project helper.
- The initial scalar nodes are one input per parameter, in positional order.
  Actual and expected call ranges partition the remaining nodes, without gaps
  or overlap. Both roots receive those exact positional inputs and return the
  corresponding model result, with the correct sorts.
- The child ranges are contained in the parent and successive sibling ranges
  are disjoint and ordered. Empty ranges and equal ancestor/descendant ranges
  are permitted. Argument values must precede the range and agree with their
  declared sorts. A scalar return is an argument or a node in the frame's
  own interval; Unit has no scalar node. Nodes emitted inside each call and
  nested call arguments cannot capture nodes from before the frame except via
  its explicit arguments. No additional input nodes can occur in the body.
- The artifact remains limited to 64 MiB. At most 20,002 frames, 20,000
  parameters and arguments per frame, 256 KiB per name, 8 MiB total name bytes,
  and 1,000,000 total parameter slots are admitted. Vectors are bounded during
  deserialization as well as validation. Frame nesting is checked with an
  iterative stack, not recursive decoding or repeated traversal of the model.

This validates only the shape and typed closure of the metadata. It does not
re-resolve names, independently reconstruct the admitted MIR bodies, or prove
that the metadata correctly describes a particular compilation. In particular,
changing source bodies while preserving the exact admitted model and binding
trace need not change the obligation identity; this is not a source-tree hash.

## Wire format and identity

`mesh-native-replay` scalar artifacts now use `artifact_version: 2`; version 1
preview artifacts must be regenerated. Evidence/verifier pair (3, 3) is used
for new standalone scalar issuance, and (2, 2) retains the historical
circuit for replay. Other pairs are unsupported. Canonical UTF-8 JSON is the compact
Serde representation in struct declaration order, without a trailing newline,
whitespace outside strings, or Unicode normalization. All fields are present,
including `null` for absent bindings, root parents, and Unit references. Unknown
fields, duplicate fields, missing fields, noncanonical forms, version mismatches
and malformed traces are rejected on checked decoding. The `bindings` field is
between `model` and `obligation_digest` in the artifact.

SHA-256 obligation identity uses the domain `mesh-scalar-obligation-v2\0`
(with a literal terminating NUL), then:

1. Little-endian u32 model and semantics versions.
2. Requirement fields in declaration order: package, module, function, arity,
   signature, access, and requirement digest. Strings are prefixed by their
   little-endian u32 UTF-8 byte lengths; arity is a little-endian u32.
3. Length-prefixed canonical binary scalar model bytes.
4. Length-prefixed compact canonical JSON binding bytes (`null` or the trace).

The canonical full artifact includes both this digest and the complete
certificate. Neither a recomputed digest nor structurally plausible metadata
can supply evidence: the scalar certificate checker must still accept.

## API and trust boundary

- `Artifact::new(requirement, model, certificate)` creates a detached artifact.
- `Artifact::new_bound(requirement, model, certificate, bindings)` validates
  the binding trace and certificate before creating a bound artifact.
- `Artifact::check` and `Artifact::decode` check the artifact's stated model,
  validating any supplied binding metadata. They make no checked-project
  identity claim.
- `Artifact::check_project` is retained as a semantic-only requirement/model
  comparison. It must **not** be used for definition-bound project replay.
- `Artifact::check_project_bound(requirement, model, bindings)` compares all
  three regenerated structures exactly, rejects missing or mismatching
  metadata, and validates the trace, digest and evidence. The trusted caller
  must provide structures freshly extracted from the checked project, not
  values copied from the untrusted artifact.

A binding mismatch rejects stale evidence even if another definition would
produce precisely the same scalar DAG. A detached artifact can still establish
scalar equivalence for its stated model, but cannot pass the project-bound
API. The independent scalar verdict concerns evidence for the stated model;
this binding metadata does not enlarge that verdict's scope.
