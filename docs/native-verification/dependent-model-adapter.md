# Experimental dependent executable-model adapter

`verify_dependent_model.rs` consumes the admitted M1 `ModelSession` directly;
no reference-backend source is parsed. The caller must have successfully
completed checked source binding and native ABI/specialization admission. A
failed or partly extracted session is not an input contract. The adapter is not
an authority for admission or a replacement for those compiler checks.

## Identity and declarations

The adapter uses the canonical session-model digest as the owner coordinate,
with monotonically allocated ordinals in family/constructor order followed by
definition order. The builtin owner is reserved and collisions are rejected.
Family lookup uses the checked bare name and indexed origin, constructor
lookup uses that family and its ordinal, and calls use `DefinitionId` rather
than displayed names. The output exposes the ordered declarations and these
mappings. These are **session-local** coordinates, not independently stable
source owner keys or a replay identity (see
[proof-model-identity.md](proof-model-identity.md)).

Every output declaration, including builtins, is checked by
`dependent::check_environment` under the caller's budget before the adapter
returns. The raw declarations still need to be checked by consumers in the
actual proof environment. There are no opaque axioms or self-referencing
recursive constants. Canonical encoding bounds and validates the shape of
the input before translation; adapter expansion is bounded independently.

## Translation rules and limitations

- `Bool` and `Int` are core primitive types. Signed comparison and arithmetic
  use the core's exact signed-word and wrapping-word primitives. Unit, lists
  and right-nested products use the shared checked builtin declarations.
  Tuple projection consumes exactly the original tuple arity; nested final
  components are not flattened. Record types retain nominal identity.
- Nominal family declarations bind Type parameters first, then Nat indices,
  as in the admitted model. Constructor implicit Nat witnesses are explicit
  fields before runtime fields; the result is the exact checked nominal type.
  Constructor and function applications infer explicit type/index operands
  by first-order structural matching of the declared types against the
  admitted argument and result types. Ground successors are folded, and
  unresolved or conflicting arguments are rejected, not defaulted.
- Lets, blocks, constructor arguments, struct initializer evaluation-order
  lets, conditionals, scalar operations, calls and fields produce core terms.
  Ordinary data and scalar patterns use an ordered pattern matrix. A pattern
  variable denotes the subject or corresponding constructor field. Literal
  tests use Bool elimination or exact word equality. Each constructor branch
  specializes the original ordered rows, preserving first-match behavior.
  Missing branches fail closed.
- Structural definitions require an outer match on their designated
  decreasing parameter (possibly a single-expression block wrapper).
  Induction records a hypothesis for each direct recursive field. The
  decreasing parameter and its pattern aliases are rebound to the current
  constructor inside each branch. A recursive call must use exactly one of
  those field values; source structural-origin metadata is not sufficient.
  Other value arguments must remain the same parameters and Type arguments
  remain fixed. Changing them would require a function-valued motive, which
  this adapter does not implement. No general fixpoint or unchecked
  recursive call is emitted.
- The fully dependent match path needs one bare rigid Nat index, exactly
  one explicit branch for each constructor, and a result type expressible by
  abstracting that index. Branch refinement uses the exact constructor result; implicit
  index patterns must match it. Index-dependent induction fixes all other
  value arguments and rejects fixed parameter types that vary with the
  abstracted index. Nested dependent cases in recursive bodies are
  unsupported.
- For ordinary checked MIR cases at a concrete Nat index or a syntactic
  successor of a rigid index, the adapter also supports one-index,
  Vec-shaped families whose constructors return either zero (no Nat
  witnesses) or the successor of their single implicit Nat witness. It
  builds a restricted motive `M i _ = (i = actual) -> R`, where `R`
  is the checked result type in the original scope. The elimination
  contains every constructor in declaration order and is applied to
  reflexivity at the actual index. For zero/successor disjointness, a
  checked Nat case defines a proposition-valued discriminator that is
  True at the constructor's index and False at the actual index;
  transport of True.intro along the branch's equality produces False.
  The kernel's empty Prop eliminator then produces the required result.
  No dummy runtime value, assumption, or axiom fills an omitted branch.
  For matching successors, another checked Nat case defines predecessor;
  transport of reflexivity along the successor equality yields equality
  of the constructor witness and the actual predecessor. Each dependent
  runtime field is transported along that equality to its refined type
  before the ordered pattern matrix binds it. Consequently returning a
  dependent field (e.g. `rest`) already has the original checked result
  type. Extracted field types must agree with these refinements, even when
  a field is ignored. Whole-subject aliases retain the original subject.
  Missing feasible branches, explicit impossible constructor arms and
  inconsistent field types fail closed. This path does not generalize
  arbitrary indexed constructor equations, multiple indices/witnesses,
  or structural induction at a fixed index; unsupported shapes are
  rejected rather than approximated.

Other operations/patterns outside this translation, changing accumulators,
non-direct subfield recursion, unresolved arguments and budget exhaustion
are unsupported or rejected, not evidence of verification. This is an
experimental partial M3 bridge; neither a successful kernel check nor the
focused computation tests establish complete source correspondence, full
fixture parity, formal verification, independent replay, or a default
backend switch.
