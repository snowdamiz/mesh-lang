# Independent review: checked dependent declaration export

## Scope and disposition

Read-only source review of the in-progress changes based on `bb3999b21`,
following `2783ec6ac` (the previous canonical-byte export optimization).
The reviewed changes introduce `CheckedDeclarations` and
`DependentArtifact::new_encoded_from_checked` and connect the compiler's
dependent named-proof producer to that constructor. This review covers
the new acceptance boundary, not the concurrent first-order checker
changes, completeness of the source translation, or the validity of a
release or parity measurement. No builds or tests were executed for this
review; the coordinating agent owns those gates.

**Disposition:** no mathematical or software correctness blocker found
in the inspected checked-export path. The new constructor has the same
positive acceptance conditions as the raw constructor, subject to the
determinism and resource-accounting invariants below. It reuses actual
primary checking of the entire exact evidence-bearing sequence; it does
not assume the theorems, reuse a semantic-only digest as evidence, or
remove a requested second independent checker. The documentation of
the previous export implementation needed correction (addressed in
the concurrent documentation update): this path does not literally
replay the full batch again at export time. Qualification remains
conditional on fresh tests and the repository gates.

## 1. Exact ordered checked syntax

In [dependent.rs](../../compiler/mesh-verify-core/src/dependent.rs),
`CheckedEnv` already had private global entries, checked family metadata
and cumulative size counters. The change adds an initially empty retained
sequence and successful-work accumulator.

An invariant of each publicly reachable checked environment is that its
global entries, family metadata and cumulative size counters are the
result of exactly the successful append sequence stored in that
environment, in insertion order, with the original type, body and
evidence syntax. Induction on append calls establishes the invariant:

- `check_environment` starts empty and invokes the public append for
  every raw declaration. Ordinary definitions/theorems are added only
  after checking their type/proposition and body/evidence in the
  preceding environment. An inductive family, its constructors and its
  metadata are accepted atomically, as before.
- `append_checked` uses local prospective resource counters. On a
  failed family check the provisional fresh arity is removed
  (`dependent/inductive.rs::check_family`); no constructor or family
  metadata has been committed. Ordinary declaration failures occur
  before insertion. The outer `append` records neither a failed
  declaration nor its work. On success it retains the supplied
  declaration itself rather than reconstructing it from the lookup
  table or from an elaborator's independently maintained export list.
- Every success adds one or more distinct global IDs. The existing
  global declaration ceiling therefore also bounds the length of the
  retained sequence, including a family as one sequence item.
- `into_checked_declarations` consumes the entire environment. In
  particular, checked term/proof handles borrowing the environment
  cannot remain live across this operation. The token has private
  fields, no public constructor, no mutable slice, no append or
  merge operation, and no deserialization implementation.
  `into_parts` is crate-private and is used by the exporter to consume
  the token, not to manufacture one.

Cloning the declaration is sufficient: public declaration/family/
constructor vectors are copied; expression handles share an immutable
private `Arc<Expression>` with only immutable node access. A scalar
certificate is an `Arc<Certificate>` containing ordinary vectors of
values, not interior-mutable objects. Holding a separate original
certificate Arc does not permit changing the retained certificate in
safe Rust: unique mutable access is unavailable while it is shared,
and copy-on-write changes a different allocation. The same applies to
changing the caller's original declaration after append. Cached
expression size/depth/certificate occurrence counts remain valid.
The token retains evidence, including scalar proof certificates; it is
not merely a list of signatures or identities.

This is a process-local primary-checker witness, not a general
serializable receipt, a source ownership witness, a proof of the
kernel's soundness, or a license to insert unchecked declarations.

## 2. Work-accounting and fixed replay budget

The relevant claim is stronger than just "each declaration once
succeeded with some fuel." The entire retained sequence must be
checkable under the artifact's single 100,000,000-step budget and
`dependent::MAX_DEPTH`.

Let `d_i` be the ith successful append and `c_i` the difference
between budget remaining immediately before and after that append.
`Budget::charge` only decreases remaining fuel, and failures within
an append propagate rather than becoming successful checks. Each
`c_i` is thus the actual metered cost on the accepted prefix. The
accumulator is exactly `sum(c_i)`, even when different caller
budgets were used. The `u128` sum cannot overflow: at most
16,384 successful appends, each costing at most `u64::MAX`.
Unrelated contextual elaboration, inference, normalization, failed
attempts, and proof queries still consume their original caller fuel;
they cannot change the declaration sequence or its replay cost.
There is no refund to the caller.

For the current checker, on a successful computation, increasing the
depth/fuel allowance cannot select a cheaper or more expensive
derivation: budget depth use in tick, build, infer, the public
substitution helpers and telescope validation is a rejection guard;
remaining fuel is not a search strategy or a successful-path
branching input. All public budgets have depth at most the replay
maximum. The kernel checks against the exact preceding prefix and
has no cross-request mutable inference/normalization cache.
Conversion explicitly takes the same metered traversal path for
shared and separately allocated expressions. Scalar replay charges
the fixed full circuit/certificate/normalizer reservation and size
cost per invocation, even if certificates are shared. In particular,
the token does not count distinct certificate pointers or only
requested theorem roots.

Consequently, given the same ordered syntax, the replay check follows
the same successful charge trace by induction on the prefix. Starting
with `R = CHECK_STEPS`, immediately before declaration i it has
`R - sum(c_j for j < i)` remaining. If the total is at most R,
every nonnegative prefix of the charge sequence fits, and the replay
depth is at least each successful original depth allowance. Conversely,
if the total exceeds R, that sequence cannot finish within a single
R-step allowance even if individual appends each fit fresh budgets.
Equality with R is permitted; the budget's checked subtraction
allows zero remaining after the final charge.

This is an equivalence of logical acceptance and metered resource
limits, not of wall-clock time, allocator success, or exact failure
diagnostics. In an over-budget token the new API returns a direct
`Evidence(StepLimit)`; a raw recheck may first report this inside
`InDeclaration`. Both reject without returning checked bytes.
The invariant must be maintained if a future kernel adds
fuel-sensitive fast paths, contextual mutable caches, pointer-based
charge shortcuts, partial-success recovery, or alternate
budget-dependent checking algorithms. This review does not claim
equivalence for such implementations.

## 3. Canonical export, identity and raw APIs

In [dependent_replay.rs](../../compiler/mesh-verify-core/src/dependent_replay.rs),
both raw `new_encoded` and checked `new_encoded_from_checked` use
`new_model` and `serialize_canonical`. They validate fields and
requirements, sort requirements (not declarations), check unique
global/constructor IDs and theorem associations, reject missing or
duplicate theorem bindings and invalid binder arity, and compute the
same versioned obligation digest from the semantic projection and
optional frontend digest. The semantic projection deliberately excludes
theorem evidence roots; the full canonical wire includes them. The
token does not weaken either computation.

The shared encoder visits every expression occurrence, not just
distinct Arc handles. It emits ordered flat postorder records with
exact literal values, binder indices, primitive/elimination tags,
global IDs, constructor and branch order, motives, and complete
scalar certificates. Decoding reconstructs equivalent syntax through
the checked expression constructor, retaining deterministic cached
counts. Wire sharing need not equal original pointer sharing; it
does not change the primary charge trace. Both semantic and full
encodings are bounded, including the stricter artifact declaration
and unfolded AST limits, telescope/constructor bounds, bounded JSON
writer, bytes/depth/token preflight and field limits. The checked
core's looser size limits are therefore not permission to emit a
larger artifact.

The raw constructor checks the entire supplied, mutable-origin
sequence with a fresh fixed replay budget before wrapping canonical
bytes. The checked constructor consumes the opaque exact sequence,
performs those same identity and wire operations and rejects if its
successful-work sum exceeds the same budget. `CheckedDependentBytes`
still exposes only immutable bytes. For an exact legal batch both
constructors serialize the same bytes; the token, work total and
original budget parameters are not serialized and do not affect
artifact versions or hashes.

No untrusted path receives the optimization: raw `new`, `new_bound`,
`new_encoded`, mutable `encode`/`check` and external `decode` still
perform primary evidence checking. Decode still checks headers,
canonical byte equality, digest and complete evidence. Project replay
still checks saved evidence and compares the full regenerated
requirement inventory and ordered structural semantic projection,
plus the freshly regenerated frontend digest when bound. This is
not a promise that arbitrary evidence for the same proposition has
identical full bytes, or that saved proof evidence is identical to
the current source proof.

Requirement arity checking in the format is only a sufficient
explicit-Pi-prefix check; exact source arity and completeness of the
user inventory remain frontend responsibilities. Checked syntax
does not authenticate arbitrary requirement metadata or a supplied
source-model digest. These scope limitations are unchanged.

## 4. Compiler adapter and prior assurance requirement

The production path in
[verify_logic_dependent.rs](../../compiler/meshc/src/verify_logic_dependent.rs)
uses the same `elaborate_plan` for closed, imported, and composed-entry
dependent evidence. It checks the whole seeded library/import model
(including the optional extension), validates imported terms and
constructor associations, selects a disjoint source declaration
owner, then elaborates and appends each source declaration to that
very environment. The source theorem map is updated only after a
successful append. Moving the already checked source family or
definition into the elaborator's auxiliary maps cannot alter syntax
retained by the environment. The previous separate declaration export
buffer is dropped after seeding; the final sequence is obtained from
the environment, not assembled separately. The 1M/100M batch limits
on primary elaboration and checking are unchanged. In fact the
successful append work for this compiler path is bounded by the
same batch fuel, including its initial prefix; the artifact explicitly
enforces its own ceiling anyway for other callers.

[verify.rs](../../compiler/meshc/src/verify.rs) still uses
`named_dependent_requirements` to enforce the one-to-one user theorem
mapping, a single source owner and complete theorem coverage in that
owner; dependency/library theorems remain checked but need not be
named user requirements. The independent verdict branch borrows
`declarations.as_slice()` and invokes the actual
`dependent_independent::check_declarations` through
[verify_native.rs](../../compiler/meshc/src/verify_native.rs), before
optional export. It checks the entire same evidence-bearing sequence,
including library theorems, regardless of whether output is requested.
It does not independently manufacture export evidence or treat the
primary token as a second checker. The emitting branch computes
requirements from the same token, consumes it into checked canonical
bytes, and saves only those bytes via the existing content-addressed
no-clobber path. Failure of either requested checker, binding, wire
limits, export or deadline checks continues to propagate unverified.
Ordinary native build/admission still checks the declarations without
requiring an export.

Named project replay regenerates the current token and borrows its
exact sequence for project comparison; it does not replace the
saved artifact's primary or requested secondary checks. Source-model
digest generation and the distinction between an absent digest for
closed proofs and a required bound digest for executable imports
remain unchanged. Composed entry evidence also reaches the same
checked elaborator after composition; this is not a new public
staged replay feature.

The earlier [offline verdict review](offline-verdict-review.md)
required retaining primary checking, exact evidence, named coverage
and the independent check of the very payload exported. This is
preserved. A redundant fresh primary pass over the identical
immutable sequence is not independent assurance; the process-local
token is sufficient to establish prior primary acceptance under the
same replay conditions. An independent verdict still requires the
distinct checker to accept; detached and project-bound replay still
perform actual saved-artifact rechecking. This optimization supplies
neither formal implementation assurance nor new source/executable
translation assurance.

## 5. Corrections and qualification

**Documentation correction identified and addressed.** At the start
of review, [dependent-replay-format.md](dependent-replay-format.md)
described the compiler as calling the raw `new_encoded` path and
running the dependent kernel anew on the entire evidence environment
at emission. It also said all checked APIs call
`check_environment` under one fixed shared budget. The concurrent
update inspected before completion now correctly distinguishes the
raw and untrusted paths from the new consuming API: the compiler
exports its exact already checked declarations, retaining only
successful append work, and validates unchanged wire/binding limits
and equivalent replay fuel/depth conditions. It does not claim
that the newly emitted bytes were freshly decoded or replayed.
The evidence guarantee, not the number of primary invocations,
is unchanged. The concurrent update to
[dependent-core-judgments.md](dependent-core-judgments.md) also
describes the opaque consuming token and its successful-work
invariant. No further documentation correction is required for
this distinction.

The added focused tests inspected in the checkout address the main
regression risks (including a compile-fail documentation example for
private token construction):

- Whole versus incremental charging, failed-family rollback,
  retained syntax after caller mutation, fresh budgets and excluded
  failed/query work.
- Byte-for-byte equality to raw export, stricter initial depth,
  changed original theorem evidence, detached and bound replay,
  missing/duplicate/empty inventory bindings and arity rejection.
- A core-valid batch exceeding the unfolded wire node ceiling.
- Two successful scalar reservations plus earlier unrelated or
  failed scalar checks accepted and decoded; three successful
  reservations under fresh budgets rejected by both export APIs
  under the fixed replay ceiling, despite only one requested theorem.
- Elaborator test helpers recheck the exact returned slice and
  assert source theorem association membership.

A useful further regression pin is exact sufficient fuel versus one
step less on a nontrivial batch under different initial budget/depth
choices and after independent wire reconstruction; an existing
incremental checker test already exercises the analogous small
exact-charge boundary. Preserve canonical golden bytes and the
compiler's real export, standalone and project-bound replay, verdict
with/without export, imported/composed models and failure cases in
the fresh qualification gates. The retained syntax adds bounded
declaration/vector bookkeeping to all checked environments, so any
performance or memory claim must likewise use fresh measurements.

No release, test-passing or measured-performance claim follows from
this inspection alone.
