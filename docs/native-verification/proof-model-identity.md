# Executable proof model identity (version 1)

Status: implementation-level **session model identity** (v1), extended by
a checked **project model digest** (v2) for native evidence freshness. Neither
digest is an acceptance/checking API. These identities do not change reference
rendering, verification defaults, or v1 law preservation digests.

## Encoding

`verify_proof_ir.rs` exposes `canonical_model_bytes` and
`canonical_model_digest`; `ModelSession::canonical_digest` delegates to that
encoder. Pass the complete successfully admitted environment and the requested
definition IDs in obligation order. The encoding is binary, with an explicit
`mesh-executable-proof-model-v1\0` domain prefix followed by:

1. Count and ordered nominal family declarations.
2. Count and ordered executable definition declarations.
3. Count and ordered root definition IDs.

SHA-256 of these exact bytes is the model digest. Variant discriminants and
booleans are explicit single bytes, sequence lengths, positions and
references are unsigned 64-bit little-endian, machine integer constants are
signed 64-bit little-endian (two's complement), and Nat magnitudes and
successor counts are unsigned 128-bit little-endian. Strings are UTF-8 bytes
with a 64-bit length; options have a presence byte. There is no textual
formatting, host-size binary structure encoding, hash-map iteration order,
or implicit normalization of Unicode identifiers. The exhaustive tag
assignments and field order in the version 1 encoder are the encoding
definition; changing their meaning requires a new version.

Families have session-resolved name and indexed origin, nominal kind,
parameter arity and original index positions, ordered constructor names,
implicit Nat parameter arity, ordered named/unnamed field types and exact
indexed constructor result types. Nominal applications use the resolved
family ordinal and structural type/index arguments (type-first order, with
the source permutation encoded in the family). Constructor references use
family ordinal and constructor ordinal. Family self references and earlier
families are allowed; missing, ambiguous or later families are rejected.

Each definition records its scope, partial checked declaration binding
(native symbol and checked source declaration name when available, except
synthetic law bodies), normalized structural checked source signature,
rigid parameter kinds, sorted checked recursive alias symbols, chosen
structural decreasing parameter, typed parameter telescope and result,
and typed body. All term and pattern variants, their structural types,
ordered operations/arguments/branches/bindings and recursion metadata
are encoded. Calls reference earlier definition positions and self
recursion is explicit, with exact rigid arguments. Parameter positions
and generated lexical binders are structural; generated locals are encoded
by distance to their binding site (including distinct Nat arm binder
roles). A dependent match records its exact structural index and ordered
index patterns. Native field selection includes constructor ordinal,
field position and arity; its synthetic local name is not semantic.

Rendered Lean text, generated Lean display names, rigid binder spellings,
type display prefixes, extraction cache keys, source file slots/ranges
and expression locations are excluded. Raw nominal ABI names, raw
substitution trees in individual model types and rigid ABI names are
extraction metadata; the canonical model argument trees and checked
signature capture the admitted semantic types. Structural-origin
annotations used by admission for decreasing calls are retained, not
treated as source-location provenance. The native symbol is included
as a conservative *within-session binding coordinate*; it is not a
stable owner key. Native specialization/alias spelling changes can
therefore change the digest even when the admitted body is alpha-equivalent.

This is a canonical **structural** encoding, not equivalence modulo
conversion, inlining, declaration permutations or dead definitions.
Family/definition order and requested root order are significant.
Whole-session encoding deliberately includes every admitted declaration,
even ones not reachable from a requested root. It avoids silently
dropping dependencies; it can also invalidate when an unrelated
admitted definition changes. For a minimal obligation closure, a future
adapter must explicitly construct and reindex that closure.

## Scope and guarantees

The serializer checks reference scope/order, constructor ordinal range,
family kind and argument shape, rigid binder kinds and local scope,
recursive argument shape and decreasing-parameter range. It is bounded
to 16 MiB of output, structural depth below 128, 200,000 combined
node/sequence-item charges, and 1,024 simultaneous local or rigid
binders. Exceeding any bound returns an encoding error, not a partial
digest. These bounds are not calibrated replay or proof-search budgets.
Term encoding uses an explicit stack of borrowed continuations, so the
structural depth limit does not depend on recursive term-encoder stack frames.
The encoding API borrows its inputs; it does not own or dismantle arbitrary
malformed trees supplied by callers.

Only use this API after successful extraction. It is not a decoder,
type checker, positivity/termination checker or verifier of native ABI
correspondence. For example, the serializer records cached node types
and structural-origin annotations but does not prove they are valid;
the caller and future checker must establish that separately.

## Project owner extension (version 2)

`ModelSession::project_model_digest` hashes the following additional binding
metadata using SHA-256, with the same length-prefixed strings and unsigned
64-bit little-endian sequence lengths:

1. Domain prefix `mesh-project-proof-model-v2\0`, then the 32-byte session
   model digest.
2. Count and ordered package name, module name and declaration name for every
   admitted nominal family.
3. Count and ordered definition bindings. A single scope byte distinguishes
   synthetic standalone-law (0), checked project body (1) and parametric
   template (2). A project body then records package/module owner, exact
   checked source declaration name (including overload suffix when present),
   and native symbol. A parametric template records the same fields and
   two counted groups of checked variants: rigid recursive aliases and
   native specializations, each sorted by native symbol and containing the
   symbol and structural checked signature of each variant.

The family owner is the unique parsed declaration in the checked
`ProjectData` graph, not the imported copy of its registry entry. Concrete
body owners come from the checked callee's exact MIR body in compilation
order and its checked lowering signature, not symbol spelling or span
ordinals. Parametric template owners come from the exact resolved logic import
module; variant signatures are recorded only after correspondence checking
has established that every variant belongs to that declaration and is
a specialization of its rigid template. The template and specialization
signatures together determine the checked substitutions. The additional
signature encoder tags constructor, function, application, tuple, Never,
and Nat forms; rigid parameters use their telescope positions and erased Nat
inference variables use first-occurrence positions, preserving variable
equality without internal inference IDs. A concrete nominal constructor in
a variant signature also records its checked package/module owner when
present, including variant-only nominal types. The specialization encoding
has a separate 200,000 type-node and 64-level depth limit.

For project-local modules, the package component is the selected inventory
package name. For dependencies, it is the manifest package name at the
source package boundary: source discovery stops at nested manifests.
Inline modules retain their own graph module name. Module IDs, paths,
source slots and byte ranges are not encoded. The digest requires a checked
project owner for every included body and family; ambiguous or missing
ownership is an encoding error. The structural digest remains available
for synthetic test sessions with no checked project and does not change.

The project digest still includes conservative native symbol coordinates
from the session encoder, so changes to compiler specialization/alias
spelling can invalidate it even when the admitted model is alpha-equivalent.
It is not a package revision or content-lock identity. It binds the
admitted executable environment rather than independently certifying the
template-to-specialization correspondence. Logic import alias maps,
logic declarations, obligation/evidence identities and independent
checking remain distinct replay-layer responsibilities.
