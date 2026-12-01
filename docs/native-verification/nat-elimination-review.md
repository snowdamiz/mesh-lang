# Independent review: primitive Nat elimination and empty Prop elimination

**Disposition: conditional scoped opt-in; not M3 acceptance.** In the
reviewed snapshot I found no incorrect positive judgment in the new Nat
case/induction rule, its computation rules, or the large-elimination
exception for checked zero-constructor Prop families. The specific
representation-dependent conversion shortcut identified in the earlier
inductive review (D1) has been removed. These conclusions are rule-level
source inspection, not a formal verification of Rust or an end-to-end
compiler verdict. Keep acceptance restricted to the explicitly admitted
experimental fragment, with all unsupported forms and checker failures
unverified. Conditions and remaining gaps are below.

## Scope and evidence

I read [AGENTS](../../AGENTS.md), the [native verification
plan](../native-verification-plan.md), [core judgments](core-judgments.md),
[dependent core judgments](dependent-core-judgments.md),
[proof migration design](proof-migration-design.md), the
[prior inductive review](inductive-core-review.md) (especially D1), and the
[dependent executable-model adapter contract](dependent-model-adapter.md).
I inspected the following working-tree sources, including the focused
test assertions and the adapter's Nat/Int boundary. I did not review the
entire source-to-model or tactic elaboration pipeline.

| Input | SHA-256 of reviewed content |
| --- | --- |
| [dependent.rs](../../compiler/mesh-verify-core/src/dependent.rs) | `d04a996d4eaa16e9597f1bf5b063557ef6d1faeb5e11da188a25f5eda925dae3` |
| [dependent/nat.rs](../../compiler/mesh-verify-core/src/dependent/nat.rs) | `f9898c26473af49f6481a8befcf62df3d1bcf44fb4d06d8de5245634d0138a3d` |
| [dependent/inductive.rs](../../compiler/mesh-verify-core/src/dependent/inductive.rs) | `090f25f4d3d6d36284d5f8260e12132b4e5dd379c31147a1ceceb494a04547d5` |
| [dependent/tests.rs](../../compiler/mesh-verify-core/src/dependent/tests.rs) | `7cb2fa121c12e71be2c36a6ff7084573222281556953fca85bc472f5ebb6021c` |
| [verify_dependent_model.rs](../../compiler/meshc/src/verify_dependent_model.rs) | `16126edab2d40b624a47a0f183c4073db12e1650193424d1030bf91388fe0418` |
| [dependent-core-judgments.md](dependent-core-judgments.md) | `e73b2e94afb7b40a7757e01b64b40bc09cb8582cb0ce22e4fb8b579756fee1eb` |

No builds, tests, external checkers, installs, commits, or worktrees were
run or created by this reviewer. The only authored file is this report.
Test names below refer to assertions in source, not observed passing
receipts. Changes to the reviewed inputs require rechecking the affected
arguments. The earlier [M2 formal assurance](proof-formal-assurance.md)
does not cover these M3 extensions.

## 1. Nat motive, branch typing and binding

The written judgments require, in the same checked ambient context Γ:

- `M : Π n:Nat. Sort(j)`, with j strictly below the maximum sort;
- `t : Nat` and `z : M(0)`;
- case: `s : Π p:Nat. M(succ(p))`;
- induction: `s : Π p:Nat. Π h:M(p). M(succ(p))`.

The synthesized type is exactly `M(t)`. In the implementation
(`dependent.rs:873–904`, `nat.rs:7–46`), the kernel forms the required
motive Pi type and checks its formation, checks M against it by conversion,
checks the subject at Nat, and checks the zero branch at the actual
motive application. The successor branch is derived by the kernel, not
provided as a purported derivation:

1. In Γ,p:Nat, the weakened motive is shift(M,1,0) and p is Local(0).
   Thus the target is that motive applied to NatSucc(Local(0)).
2. In induction, the hypothesis domain is the weakened motive applied
   to p, still in the predecessor context. Weakening the target by one
   puts it in Γ,p,h:M(p), where p has index 1. The target is independent of the new hypothesis; its outer
   local references and predecessor are preserved by this weakening.
3. Wrap that inner Pi (induction only) in the predecessor Pi. Check
   formation of the entire successor type and check the supplied branch
   term against it. There is no shortcut for a zero subject, nor an
   independently asserted index equality, implicit branch variable,
   arbitrary induction hypothesis, or hypothesis at the whole subject.
4. Return the unshifted M applied to the original t in Γ.

This matches the documented rule, including the distinction between
Prop-valued motives and data/universe-valued motives. For example, a
motive producing propositions has type `Π n:Nat. Sort(0)`; that Pi
itself is not a proof of each proposition. Branches must separately
inhabit their motive applications. Exact sort conversion and the finite
universe bound are retained. Ordinary Pi into Prop remains impredicative.
There is no new cumulativity or coercion rule.

**Verdict:** premises and binder placement match the intended
dependent Nat judgment, assuming the existing weakening/substitution
and conversion invariants.

## 2. Nat computation and numeric limits

`nat.rs:49–85` and `dependent.rs:1003–1028,1049–1082` implement the
following iota rules on previously typed expressions:

| Subject after weak-head reduction | Case | Induction |
| --- | --- | --- |
| NatLit(0) | z | z |
| NatLit(n), n>0 | s(NatLit(n-1)) | s(NatLit(n-1), same induction at NatLit(n-1)) |
| Remaining NatSucc(p), exact unary arity | s(p) | s(p, same induction at p) |
| Other neutral Nat | Neutral eliminator | Neutral eliminator |

The positive literal is a compact representation of a mathematical
successor; it is safe to decrement only after the separate zero
match. A remaining symbolic successor can be eliminated without
knowing p's value. The primitive's own weak-head rule reduces operands
first, so a reducible subject or predecessor is not confused with an
arbitrary neutral arithmetic expression. No branch is selected by an
assumed equality, a signed comparison, or an approximate literal value.

For the successor rule, the checked branch at p has result M(succ(p))
for case and awaits exactly a value/proof of M(p) for induction. The
recursive eliminator (same motive, kind, sort, zero, and successor
branch, subject p only) supplies that IH type. After application the
result is M(succ(p)), convertible to the original M(t) by the checked
subject reduction and, for a positive compact literal, representable
NatSucc folding. The zero rule gives M(0) directly. These are the local
typing-preservation obligations for the new iota rules. The only
recursively generated eliminator is on the immediate mathematical
predecessor; the branch is ordinary checked syntax, not a recursive
global body or an unrestricted fixpoint.

`Prim` still checks all operands and exact arity before evaluation.
`Primitive::reduce` (dependent.rs:1094–1138) distinguishes Int and Nat:
Int is a signed 64-bit word for ordering and wraps for arithmetic;
NatLit is a nonnegative magnitude. NatSucc/Add/Mul use checked arithmetic,
NatSub truncates at zero, and comparisons use unsigned magnitude order.
There is no coercion from a word or Bool into a Nat proof; the maximum
word bit pattern is not a last element of the mathematical Nat domain.

The u64 ceiling bounds **literal representation and attempted
computation**, not quantification or mathematical Nat. In particular
NatSucc(NatLit(u64::MAX)) may typecheck at Nat, but attempting to
weak-head reduce it returns NaturalLimit before Nat elimination can
select a successor branch. Lazy beta/iota may discard a well-typed
subterm without attempting its arithmetic; acceptance of typing does not
certify that every subterm can normalize within the numeric or step bound.
This is a conservative partial computation algorithm for mathematical
naturals, not a finite cyclic or saturating-successor model. No error is
caught and converted to a positive equality by the new rule.

Bounds are also retained for syntax and structural work: every new
predecessor literal, branch application, and recursive elimination goes
through the metered builder; weak-head loop iterations and subject
reduction are charged; term depth and expanded node count are capped.
The recursive elimination is a syntax node rather than an eager
host-language iteration through the literal magnitude. A branch requiring
its IH repeatedly can still exhaust the budget, whereas a branch
ignoring its IH may reduce in constant work with respect to the literal
magnitude. Neither behavior grants an extra theorem.

**Verdict:** the equations are mathematically appropriate and their
restriction on successful computation is conservative. This does not
establish global subject reduction, confluence, or normalization of the
combined dependent calculus, or CPU/space limits for the entire compiler.

## 3. Empty Prop large elimination

`inductive.rs:25–133,298–388,390–441` checks the family arity and all
constructors before the family's metadata becomes available for
elimination. The checked environment is returned only on complete
success. The zero-constructor case is therefore about the actual
admitted declaration, not the caller's branch count or an assertion of
index impossibility.

For a subject with type F p i (derived by inference and weak-head
reduction), the motive remains
`Π I[p/P]. Π z:F p I. Sort(j)`. The exact typed index telescope and
parameters come from the checked family signature and subject type,
not untrusted result annotations. The implementation still checks
formation and motive typing. It requires a branch list of exactly the
number of checked constructors. The change merely removes the
Prop-only target restriction when that number is zero. Nonempty Prop
families must still eliminate into Prop, even if they have only one
constructor, or no constructor whose result index matches a particular
index. This holds for both Case and Induction.

The ordinary empty inductive elimination principle has no constructor
branch premises. Given evidence of an empty family, eliminating into
any permitted universe is valid (including dependent motives), but
does not produce evidence of that empty family in the first place.
There is no iota rule for it: with no constructor metadata to match,
reduction remains neutral. Equality transport is a separate checked
rule. In particular the new Nat discrimination regression constructs
a proposition-valued function D with D(0) inhabited by reflexivity
and D(succ(p)) empty; transport along an **assumed** equality
0 = succ(p) derives empty evidence. Only then can it eliminate the
contradiction into data. This is not a closed proof of the assumed
equality or an unchecked index-refinement shortcut.

**Verdict:** this is the explicitly stated empty-family exception in
the migration design §4 and dependent judgments §2. No general
large elimination of inhabited propositions or arbitrary omitted indexed
branches is justified by it.

## 4. Syntax traversal and D1

In dependent.rs:124–315, every NatEliminate node has exactly four
expression children in the same ambient scope: motive, subject, zero
and successor. The node's kind and motive sort are preserved in
map_children and compared in same_head. In particular:

- Expanded size and depth calculation visits all four children, even if
  the subject determines a branch. Sharing counts at each semantic
  occurrence, not once per allocation.
- Weakening and substitution (436–499) use the same cutoff for every
  one of the four children. Only explicit Lam/Pi bodies and Let bodies
  increment cutoff. Checked index/cutoff arithmetic and the usual
  de Bruijn substitution cases prevent misbinding here.
- Structural conversion examines all corresponding children of neutral
  eliminators and distinguishes Case from Induction and the exact
  motive sort. Normalization uses the same child mapper.
- The inductive positivity walk (inductive.rs:186–225) follows the
  same children, so a family occurrence in a discarded Nat branch or
  a motive/annotation is not missed.

The executable adapter's restricted first-order map_locals (lines
60–113) does not pretend to traverse arbitrary binder-containing terms:
unsupported forms return errors, not identity or successful structural
matching. The ordinary core weakening/substitution APIs must be used
for general dependent syntax. As an incidental scope check, the current
logic elaborator's map_scoped also explicitly traverses all four Nat
children at the unchanged cutoff; this is not a review of that
elaborator's admission behavior.

**D1 status: addressed in the inspected core.** The old Arc identity
early-success branch in conversion is gone. convert now charges a visit,
weak-head reduces both sides, checks their heads, then compares children
recursively (1067–1082), even for identical handles. Construction,
traversal and weak-head decisions depend on expanded syntax, exact
environment and the supplied limits, not allocation identity.
The remaining environment-pointer equality is an intended public API
authority check (582–593), not an optimization within conversion.
The documented step/depth invariance for equal syntax is consistent
with this change. The new test `conversion_budget_is_independent_of_sharing`
compares self, independently allocated literals, a new root with shared
children, and wholly separate compound syntax; it compares outcomes
and remaining steps across tight budgets and different depth limits.
This fixes the specific D1 concern by source inspection, subject to
actual regression execution. It does not certify deterministic decoder,
elaborator, process or replay resource usage.

## 5. Executable-model boundary and remaining gaps

The adapter's checked executable model still has distinct paths:
ModelType::Int and Int literals/operations go to Int/IntLit and signed
or wrapping primitives (279–307,542–586); ModelIndex::Ground and
rigid successor chains go to NatLit and NatSucc (54–58,198–229);
implicit Nat constructor witnesses and index arguments remain Nat
(377–407,480–488,770–798). The conversion of u128 ground magnitudes
to u64 is checked; the ground successor helper computes in u128 and
rejects an out-of-bound result. Successor chains are also bounded.
Unification of a successor against a representable positive literal
uses a guarded predecessor, or unwraps an exact unary successor
(1792–1829). It does not identify separate rigid variables or silently
wrap indices. Generated declaration signatures and bodies are submitted
to check_environment before the adapter returns (425–457).

**Concurrent adapter update.** During review the adapter advanced from
SHA-256 `b96a96ac257b84780eaddd113996597989681b760b63fc87e2a9075cf0e16b52`
to the snapshot in the table. The Nat/Int representation and environment
check above are unchanged. The newer adapter introduces
restricted_indexed_matrix (1171–1392) and Nat helper terms (1709–1774).
At the level of their intended mathematical rules, its motive
`M i _ = (i = actual) → R` supplies the missing index equality as an
ordinary branch argument and is discharged with reflexivity at the
original index. For the zero/successor mismatch, nat_discriminate
transports True.intro into False using the appropriate Nat case
predicate; elimination of the resulting checked False evidence supplies
the branch result. For two successors, nat_injective transports
reflexivity along the equality in the motive `i ↦ witness = pred(i)`,
with pred defined by the checked Nat case rule. The corresponding
dependent field casts use this derived equality, not conversion
reflection. The core's requirement for all constructor branches is
unchanged. These constructions are valid in their stated restricted
shape when the generated terms check; this is not a complete review
of the matrix's source correspondence or coverage. In that snapshot
the adapter docs and the old first-function expected-rejection assertion
(test at 2029–2033) still reflect the earlier restriction; reconcile
them with the actual supported fragment and fresh results before
qualifying it. A subsequent shared-checkout snapshot (SHA-256
`ca5dfe074c63208a12e33335f504e6d4ef96e86d4db081bd1b64c53d981bdbdc`)
replaces the old rejection assertion with positive first/rest/zero
coverage in test source; no execution result was inspected. The general
dependent-match/induction restrictions
remain, and a broader indexed adapter review is needed.
The new syntax itself supplies
no evidence about source binding, native ABI, exact obligation identity,
reference parity, or erased proof admission.

| Remaining gap | Disposition |
| --- | --- |
| Symbolic Nat arithmetic equations | The migration design §5 requires more reference-compatible open equations for add, sub, mul and comparison. Literal folding plus Nat successor iota does not make NatAdd(n,0) convertible to n, for example. Treat this as a coverage limitation, not permission to add unchecked rewrites. Use reviewed computation rules or explicitly checked lemmas. |
| Impossible indexed branches and dependent context generalization | The new restricted adapter constructs explicit contradiction/transport terms; its source-model correspondence, generalized motives, coverage evidence, and fixture parity still need separate review. No omitted branch may be accepted solely on syntactic index mismatch. |
| Full calculus and resource assurance | This is a local mathematical argument relying on existing typing, scope, declaration and structural conversion invariants. It is not a mechanized soundness proof of the dependent calculus or Rust, a proof of global reduction properties, an independently validated replay artifact, or a compiler-wide limit guarantee. Earlier M2 assurance and D1 resolution do not discharge these obligations. |

## 6. Regression coverage and requested follow-up

Existing focused test source provides substantial coverage:

- `nat_case_and_induction_reduce_literals_and_symbolic_successors`:
  zero and positive literal case, u64::MAX predecessor, symbolic and
  beta-exposed successors, neutral subject, multi-step induction.
- `nat_dependent_motives_and_predecessor_hypothesis`:
  Prop-valued induction with a genuinely used predecessor hypothesis
  and transport, normalization/rechecking of evidence, different data
  result types for zero and successor.
- `nat_elimination_rejects_malformed_motives_and_both_branches`:
  wrong carrier/sort, wrong or unbound discarded branch, incorrect
  equality endpoints, missing/mistyped/extraneous IH.
- `nat_elimination_neutral_conversion_and_capture_avoidance`:
  shifts and substitution across explicit motive and branch binders,
  distinct branches and elimination kinds in neutral conversion.
- `nat_elimination_obeys_arithmetic_and_resource_limits` and
  `positivity_check_traverses_discarded_nat_branches`:
  demanded IH at a huge literal, overflow, expanded sharing bound
  and occurrence detection in a discarded branch.
- `empty_indexed_prop_large_elimination_checks_actual_subject_and_motive`,
  `impossible_index_does_not_make_a_nonempty_prop_family_empty`,
  the nonindexed empty-family checks, and
  `nat_discrimination_and_empty_elimination_derive_an_impossible_branch`:
  the admitted zero-constructor exception, checked indexed motives,
  neutral elimination, wrong subjects/branch counts, and derived
  contradiction via actual equality evidence.

Additional combined regressions recommended before wider exposure
(these are testing gaps rather than observed incorrect positive judgments):

1. In an outer telescope, use a motive depending on both an ambient
   local and the predecessor, with a step that uses the IH and the
   ambient local under nested explicit binders. Substitute a nontrivial
   open argument, reduce a symbolic successor, and recheck the result
   at the original instantiated type; include a negative branch with
   a deliberately wrong outer binding.
2. Exercise empty large elimination of a parameterized, dependently
   indexed Prop with a motive whose result depends on both the
   indices and a neutral subject. Check the inferred type in the same
   telescope and reject an altered parameter/index motive or evidence
   from a different family of the same arity.
3. Check same syntax with shared/unshared NatEliminate children at
   tight step and depth limits; add independent comparisons with neutral
   subject, nested symbolic successors and exact arithmetic boundaries.
   Assert overflow during a demanded conversion/normalization is a
   NaturalLimit error, never equality with a wrapped value. At the
   adapter boundary check the maximum representable ground index and
   rejection of the first unrepresentable magnitude/successor.

## Conditional recommendation to the parent

From the reviewed rules, it is reasonable to include these specific
extensions in a **clearly selected experimental dependent-core opt-in**
provided the parent obtains fresh focused and authoritative workspace
and proof gate results, and any exposed compiler path independently
establishes exact source/model/proposition binding and checks the
elaborated evidence in the actual checked environment. Positive cases
and negative mutations must agree with the reference for the advertised
subset; report unsupported cases rather than implying wider parity.
Treat type, motive, branch, unknown declaration, universe, step, depth,
size and NaturalLimit failures as unverified; no silent fallback,
partial success, or acceptance solely from an elaborator or normalized
syntax. Keep current authoritative/default acceptance and independent
verdict guarantees unchanged. This review alone does not qualify M3,
release, independent replay, formal Rust correctness, or a default
backend switch.
