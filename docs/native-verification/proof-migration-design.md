# Native proof migration: M1–M3 engineering design

**Status:** design proposal, source audit only. No implementation, test receipt,
formal soundness result, or completed milestone is claimed. Audited checkout:
`79e4c6e8985deb680aff63eb2e2b3d1288d77df9`. Parent plan:
[Native Mesh laws and proof verification](../native-verification-plan.md).
Scope is compiler correctness for the admitted pure fragment; M4 scalar search,
M5 independent assurance/replay, and the later default switch remain separate.

## 1. What exists and what must be preserved

Paths below are relative to the repository root. The current "typed model"
is not a serialized typed term language: it uses types while constructing
backend strings. Extract before replacing; do not parse generated Lean or
SMT-LIB back into an intermediate representation (IR).

| Existing seam | Actual implementation and migration concern |
| --- | --- |
| `compiler/meshc/src/verify_proof_model.rs` | `ModelSession` accumulates string preludes/helper definitions; `KernelModel` contains definition text and parameter type strings. `ModelType` distinguishes Bool, Int, Unit, rigid type parameters, List, Tuple and Nominal. Private `Term { lean, ty, origin }` already provides a useful extraction seam. `TypeScope`, `CheckedNominal`, `IndexedConstructor::bindings`, `NominalDef`, and `Encoder` carry more checked information than the final text. Retain it, including source-vs-MIR ABI and feasible constructor fields. |
| `verify_proof.rs` | Collects owner-local registries, exact `CheckedCallee`/lowered signatures, rejects ambiguous implementation and shadowed runtime symbols. `render` closes `mesh_actual(args) = mesh_expected(args)` over expected-law parameters. Separate small `ProofRenderer` for result-law scripts. `check_artifact` requires nonempty theorem set, Lean 4.36.0, trust=0, only no axioms or propext; verdict additionally checks pinned export metadata, inclusion of all theorems and ConLeche acceptance. Emits content-addressed .lean and optionally .ndjson; conflicting existing content fails. Preserve reference behavior. |
| `verify_logic.rs` | `Program` combines sidecars and embedded blocks; imports resolve module ID, checked signature, specialization or rigid template. `ordered_declarations` includes dependencies on proof bodies, rejects cycles except self references in definitions/inductives. `requirement_digest` hashes transitive specifications/import requirements, excludes proof bodies and locations. `verify` presently assembles aliases, helpers, templates and logic text. Separate resolved environment construction from rendering without changing inventory. |
| `verify_logic_render.rs` | `NativeImports` contains generated strings; `Renderer` freshens locals, resolves local/global/constructor/builtin names, distinguishes constructor pattern from specialized term alias; unqualified ambiguous constructors fail. Types, implicit arguments, literal overloading, totality, positivity, tactic goals and conversion ultimately checked by Lean. Signed BitVec order supplied via local instances; Bool-to-Prop conversion occurs in Lean. Native elaboration must implement these explicitly. |
| `verify_parametric.rs` | `check_specializations` compares rigid and concrete lowered bodies, expression types, field/index substitutions and representation; returns checked recursive aliases. Keep this correspondence and `validate_indexed_native_layouts` (including nonindexed instances in indexed signatures) before claiming any generic body reflects compiled code. Never infer semantic equality from pointer ABI. |
| `verify_solver.rs` | Independent scalar `Sort`, `Term { smt, sort }`, Unit intermediate, `Query::encode`, direct call expansion and first-match guarded cases ending in an unguarded catchall. Z3 4.15.7; disagreement query, typed signed witness. Does not admit structural recursion. Share IR/operator semantics but retain distinct admission profiles; do not widen either. |
| `verify.rs`, `main.rs`, `mesh-typeck/src/proof_values.rs` | `prove` selects explicit result proof vs automatic solver; named logic checked as a batch; `lower_for_build` lowers the same checked project then verifies embedded obligations before executable output. Typechecker tracks proof predicates, direct Nat equality, static Nat theorem arguments and erased proof arguments. Checker acceptance must correspond to exact propositions used by these types; a typechecking success is not proof acceptance. Preserve ordinary build fast path, access/visibility, report statuses, diagnostic source locations and preservation. |

Unless indicated otherwise, verifier files in this table are under
`compiler/meshc/src/`. Parser inputs are
`compiler/mesh-parser/src/{law,logic}.rs`; neither is a checked proof AST.
Both cap parser nesting; the kernel needs its own limits independent of parsing.

### Admission profiles (not new language features)

- **Scalar:** Bool, signed 64-bit Int, Unit only as an intermediate; arithmetic
  add/sub/mul/neg, boolean and/or/not, equality/inequality, signed comparisons.
  Local lets/blocks, if, literal/variable/wildcard matches with guards and final
  unguarded catchall, uniquely resolved terminating direct calls. Standalone
  expectation cannot import another implementation body as its own meaning.
  Reject recursive calls, division, foreign/effectful calls, unsupported values,
  panic, explicit return, indirect call/closures, including unused subterms.
- **Executable proof model:** same scalar operators; Unit, typed lists,
  concatenation, tuples with exact nesting and intrinsic access, nominal
  records/sums, generic and indexed types, constructors, fields, checked
  matches and strictly decreasing self recursion. Current `Encoder` rejects
  guarded patterns, unsupported intrinsics, nested dependent Nat refinements,
  and dependent cases other than one bare rigid Nat index. Indexed constructor
  results use ground or rigid successor forms with exact, impossible or
  refinement-required classification. Preserve restrictions rather than
  interpreting unsupported terms. List length/head/tail runtime names in
  `TRUSTED_BUILTINS` are a shadowing fence, not blanket call support.
- **Logic:** Type, Prop, Nat, Int (= BitVec64, **not** mathematical Int),
  Bool, Unit, Empty; functions and predicates, quantification, dependent
  pairs/subtypes and ordinary products; inductive data/propositions and
  total definitions. The exact current acceptance beyond the corpus depends on
  Lean elaboration of the renderer's finite builtin vocabulary. M0 must
  inventory accepted and rejected edge cases (e.g. open conversion, implicit
  arguments, proof irrelevance, propext, indexed elimination, recursion).
  Missing support is an explicit native unverified result, not grounds for a
  narrower parity claim.

## 2. M1 contract: backend-neutral typed model

### 2.1 Representation

Propose new dependency-light workspace library `compiler/mesh-verify-core`
(Cargo member now for the data model, checker modules in M2/M3); no dependency
on meshc, LLVM, codegen, package loading, runtime, or process launching.
Keep compiler extraction in meshc. One vocabulary, separate policy at
admission; no sharing of source-level unification with native kernel checking.

The following is Rust-like schema, not an implementation prescription for
allocation. Nodes can be arena handles with checked, bounded decoding.
One recursive term language covers types, predicates, values and evidence
because indices and dependent function results contain terms. Types must
themselves be well-formed terms; a Rust tag is not a typing proof.

```text
DeclKey = Native(package, logical_module, declaration, kind, specialization)
        | Logic(package, global_logic_name, kind)
        | LawBody(target_key, Actual | Expected)
        | Builtin(versioned_id)
CtorKey = (FamilyKey, constructor_ordinal)
GlobalRef = (DeclKey, explicit universe instantiation where admitted)
Binder = { domain: Expr, visibility: Explicit | Implicit }
Sort = Prop | Type(level)
Expr =
    Sort(Sort) | Local(deBruijnIndex) | Global(GlobalRef)
  | Pi(Binder, body) | Lam(Binder, body) | App(fun, arg)
  | Let(Binder, value, body)
  | BoolLit(bool) | Word64Lit(u64) | NatLit(canonical_magnitude) | UnitLit
  | Prim(PrimId, args)
  | Family(FamilyKey, parameters, indices)
  | Ctor(CtorKey, parameters, implicit_indices, fields)
  | Product(types) | Tuple(fields) | Project(position, value)
  | Sigma(domain, family) | Pair(annotation, first, second)
  | Fst(pair) | Snd(pair) | Subtype(domain, predicate)
  | SubtypeIntro(annotation, value, proof) | SubtypeVal(value) | SubtypeProof(value)
  | IfBool(condition, yes, no) | IfDecidable(prop, decision, yes, no)
  | Case(family, params, indices, subject, motive, arms)
  | Induction(family, params, indices, subject, motive, arms)
  | Eq(type, left, right) | Refl(type, value)
  | Transport(type, left, right, family, equality, at_left)
  | True | False | And(P,Q) | Or(P,Q) | Exists(domain, predicate)
  | TrueIntro | AndIntro(p,q) | AndElim(side,p)
  | OrIntro(side, otherProp, proof) | OrElim(subject, branches, result)
  | ExistsIntro(annotation, witness, proof) | ExistsElim(subject, branch, result)
  | FalseElim(result, proof)
  | NoConfusion(family, equality, result, checked_discrimination_or_injection)
  | Decidable(P) | IsTrue(proof) | IsFalse(proof_of_not_P)
Decl =
    Definition(key, telescope, result, body, NonRecursive | Structural(param))
  | Family(key, param_telescope, index_telescope, sort, ordered_constructors)
  | Theorem(key, telescope, proposition, evidence)
CtorSig = { field_telescope, result_indices } // includes implicit index binders
CheckedModel = { semantic_version, declarations, requested_obligations }
Obligation = { target, requirement_digest_v1, closed_proposition,
               dependency_roots }
ProvenanceSidecar = { node/decl/goal -> checked source identity, span,
                       raw MIR symbol, lowering and ABI evidence }
```

Use explicit applications in checked IR even when surface syntax or Lean
inserts type parameters, indices, dictionaries or coercions. The initial
universe discipline below determines which signatures are actually admitted.
Builtins may be encoded as checked declarations instead of dedicated Expr
variants (prefer this where it shrinks the kernel). `Iff(P,Q)` can be
definitionally a checked product of implications in the **proposition**
universe; not a pair in data Type. Bool proposition coercion always
`Eq(Bool, b, true)`. `Not(P) = Pi(P, False)`. Separate scalar primitive
tags for signed vs unsigned comparisons, Bool equality vs Proposition
equality, and Nat operations. No arbitrary backend operator/name strings.

Use `Product` with explicit source tuple arity and nesting; adapter to Lean
right-associated products supplies the corresponding projections. Avoid
flattening a nested tuple or treating a record as a structural tuple. Family
keys keep declaration identity even if two declarations have the same fields.
Source parameter order and internal parameter/index order need an explicit
permutation (e.g. native family `Indexed_Vec<n,T>`, Lean reorders).
Specialized constructor aliases are elaboration wrappers over the same
constructor key and explicit arguments, not fresh constructors. Preserve
rigid type/index parameters even if erased by native execution. Concrete
signatures must include structural checked type identity, never just a
mangled symbol or formatted type. Conservatively retain today's ambiguity
rejections rather than allowing new cases based on improved IDs.

During construction use separate unresolved/bound surface AST with stable
local identities and optional metavariables; **never serialize or check
unresolved metavariables**. Check scope with de Bruijn indices, including
weakening, substitution and motives under binders. Every arena edge must
be valid, all indices in range, and definition references dependency-ordered
apart from checked self recursion. Cached types, origins and reduction hints
are untrusted inputs; the checker must reconstruct/validate them.

### 2.2 Identity and encoding

- Compute declaration IDs from resolved logical owner and normalized checked
  signature (including instantiated type and Nat arguments); transient module
  indices, allocation order, generated Lean/SMT names, filesystem paths and
  native mangling are not semantic identities. Reject duplicate keys or
  conflicting definitions. Native body digest is separate from declaration
  identity; a code edit changes model digest even when requirement is preserved.
- Canonical v1 encoding: explicit version and stable node/op discriminants,
  length-delimited fields, fixed endian word64, minimal unsigned Nat magnitude
  (one encoding for zero), ordered telescopes and constructor positions,
  dependency-topological declaration ordering with key tie-break, de Bruijn
  binders, deterministic tree traversal or canonical DAG numbering. Reject
  unknown versions/tags, duplicates, noncanonical integers, dangling IDs,
  excessive sizes and trailing data. ABI provenance is validated by the compiler
  extraction layer, not trusted by the standalone proof checker. Do not
  serialize hash-map iteration order or Rust enum layout. SHA-256 over
  domain-separated canonical semantic bytes; exclude diagnostic sidecar.
- Keep existing requirement digest v1 and target JSON byte/field compatibility.
  Distinguish requirement digest (what was requested), model digest (admitted
  definitions), obligation digest (exact target, requirement, model and closed
  proposition), evidence digest (proof contents). Include transitive helper
  bodies and constructor signatures in model hash. No proof-body or source
  location changes to preserved requirement identity.
- Tests: alpha-renamed internal binders, file relocation preserving logical
  identity, insertion order, same spelling/different owner, equal ABI/different
  type, changed recursive call or imported helper, reordered tuple slots,
  ground versus rigid indices, proof swap between obligations, malformed decode.
  Do not promise existing source-level requirement digests are alpha invariant.

### 2.3 Interfaces and trust ownership

Suggested internal API; names are provisional and no implementation is implied:

```rust
// meshc: extraction owns checked project and MIR; pass no compiler objects
// across the core boundary.
fn extract_result_law(input: BoundLaw, profile: AdmissionProfile)
    -> Result<BoundObligation, ModelError>;
fn extract_logic_native_imports(input: BoundLogic, checked: CheckedLowering)
    -> Result<(Model, ResolvedImports, Provenance), ModelError>;

// Core: immutable, opaque checked handles; all identifiers scoped by env.
fn check_environment(model: &Model, limits: &mut Budget)
    -> Result<CheckedEnv, CheckError>;
fn check_obligation(env: &CheckedEnv, expected: &ClosedProposition,
                    evidence: &Expr, limits: &mut Budget)
    -> Result<CheckedProof, CheckError>;
fn evaluate(env: &CheckedEnv, closed: &Expr, limits: &mut Budget)
    -> Result<CheckedValue, CheckError>;

// meshc: backend adapters; result includes identity, never just bool.
trait ProofBackend {
    fn check(&self, request: &ProofRequest, limits: &Limits)
        -> Result<BackendAcceptance, VerificationFailure>;
}
// Mesh elaborator produces closed model/proposition and proposed evidence;
// a checked theorem handle is issued only by the selected checker.
```

`ProofRequest` contains bound model, exact requested roots, resolved syntax,
diagnostic mapping and explicit backend settings. Lean adapter renders model
plus original tactics in M1, not native proof IR. Native adapter uses checked
environment and elaborated proof objects in M2/M3. `BackendAcceptance`
is backend-tagged, binds model/obligation digests and entire requested theorem
set; native acceptance only from private checker-issued handles. A rejected
or partially checked batch cannot register any public successes; internal
checked theorem handles may be used for that batch's later proofs.

`ScalarBackend` takes the same value IR subset and a separately labeled
universally quantified equation / disagreement query. M1 returns the existing
Z3 verdict; M4 adds checked equivalence certificates and independently evaluated
counterexamples. Don't use proof elaboration as scalar search.

Native checker returns structured failure (unsupported, ill-typed evidence,
missing theorem, open goal, nontermination/positivity, exhausted budget,
malformed environment, identity mismatch, internal error). Outer layer maps
to existing `EncodingError`/`ProofFailure`, `Verdict`, diagnostic codes
and locations: preserve LawUnsupported for out-of-fragment MIR, ProofRejected
for failed proof (including open goal with goal and context), SolverTimeout for
budget, ProofReplayMismatch for replay mismatch, binding failures before model
construction. Only automatic solver witnessed disagreement uses falsified;
a failed explicit proof remains unverified. `--list` must stay free of
checker invocation. No fallback from native rejection to native success based
on Lean. Reference output remains authoritative until separately authorized
default switch. M2/M3 comparison is an internal test/development path, not a
change to existing CLI or a native independent-verdict claim.

## 3. M2 calculus specification (foundation)

This is a proposed small dependently typed calculus; the implementation must
be reviewed rule by rule, not simply named "a kernel." Use bidirectional
checking, deterministic weak-head reduction and structural conversion. Below,
E is the completed declaration environment, Γ an ordered local telescope.
`Γ ⊢ t : A`, `Γ ⊢ A : s`, and `Γ ⊢ t ≡ u : A` denote typing,
formation and definitional equality. All rules require well-formed E and Γ;
substitution is capture-avoiding, with dependent suffixes substituted too.

### 3.1 Formation, functions, proof typing and conversion

- Universe convention: `Prop : Type(0)`, `Type(i) : Type(i+1)`.
  Surface Type is Type(0); Type(1)+ allowed internally for forming
  signatures, not arbitrary surface universe polymorphism. Bound levels in
  v1 and reject unsupported polymorphism rather than collapsing Type : Type.
  If A : s and Γ,x:A ⊢ B : Prop, then Pi(x:A,B) : Prop (impredicative
  propositions). Otherwise B : Type(j) yields Type(max(rank(s),j)),
  rank(Prop)=0, rank(Type(i))=i. Any needed cumulativity is explicit
  Type(i) into Type(j) for i<=j; no downward coercion, no conversion of
  distinct sorts, no general Pi subtyping. Builtin List/Prod/Sigma/eq/congr
  signatures instantiated explicitly at admitted levels, initially Type(0)
  and Prop where applicable; higher cases require a reviewed extension.
- Context: empty is valid; extend by fresh binder only if domain has a sort.
  Variable type is its domain weakened to the current context. Global lookup
  only by exact checked ID and validated explicit instantiation; no opaque
  theorem with no evidence.
- Pi introduction: from Γ,x:A ⊢ b:B, infer Lam(x:A,b):Pi(x:A,B).
  Elimination: f:Pi(x:A,B) and a:A give App(f,a):B[a/x].
  Arrow and forall use Pi, implication is a nondependent Pi over Prop.
  A theorem with value, type, or proof parameters checks as its closed Pi type.
- Let: require A well formed, v:A, Γ,x:A ⊢ body:B. Result B[v/x].
  An ascription checks against its annotation, never casts.
- Conversion: from t:A, B:s and A ≡ B at a common sort obtain t:B.
  Equality is typed; compare neutral heads, exact IDs and corresponding
  typed arguments, constructor fields, binders under extended Γ, and kinds.
  Compare alpha structurally. If function eta needed by baseline, compare
  at Pi by applying well-typed f and g to a fresh local (fuel-accounted).
  Proof irrelevance, if admitted for Lean compatibility: p and q convertible
  only after separately checking p:P and q:P for the same convertible
  proposition P:Prop. It never equates P and Q themselves.
- Definitional reduction: beta, let substitution, transparent checked
  nonrecursive delta, primitive value computation, iota for known constructors,
  tuple/pair projections, transport on reflexivity, if on a known Bool or
  checked decision constructor. Recursive delta only on constructor-headed
  decreasing argument, otherwise neutral (M3). No reflection from a local
  equality hypothesis into conversion; use transport instead. No generic
  arithmetic normalization of symbolic expressions, no arbitrary extensionality
  or rewriting by unproved equations.
- Eq: A:s, t:A, u:A gives Eq(A,t,u):Prop. Refl(A,t) proves Eq(A,t,t)
  and by conversion Eq(A,t,u) when t≡u. Transport: q:Eq(A,x,y),
  D:Pi(a:A,Sort) with checked target sort, v:D(x) gives
  Transport(A,x,y,D,q,v):D(y). This dependent equality eliminator handles
  equality symm/trans/congr by checked lambda/transport definitions. No
  unsafe cast, even when erasure matches. Congruence f:A->B and q:x=y
  gives f(x)=f(y), not arbitrary dependent heterogeneous equality.
- True/False: TrueIntro:True; False has no constructor;
  FalseElim(A,p:False):A for well-formed A. And/Or introduction and
  elimination at Prop use their declared propositions and checked branches;
  no data-producing elimination from Or. Exists(A,P):Prop for a well-formed
  domain and P:A->Prop; intro w:A, q:P(w); elim into a proposition Q
  via branch x:A,h:P(x) ⊢ proof:Q (local witness/hypothesis cannot escape).
  Iff intro/elims reduce to implications; Not is implication to False.
- Bool literal typing and decision bridge: computation of Bool predicates
  cannot be confused with inhabitance of arbitrary propositions. In particular
  the fixture's `refl` for a closed signed comparison checks by conversion
  of sle/slt result to true, not by granting Refl at any Prop.

### 3.2 Primitive computation and decidable conditionals

- Word64 constants represent all 64-bit words; interpret signed view
  S(w)=w when w<2^63 else w-2^64. Add/sub/mul/neg modulo 2^64;
  equality on words, comparisons S(a)<S(b), S(a)<=S(b), greater
  comparisons by operand reversal. Bool operations are truth-table
  functions. No div/rem/shift/Float until separately specified. Nat literals
  are nonnegative mathematical magnitudes; succ/add/mul exact, subtraction
  truncated at zero. Use bounded big-Nat computation or reject on budget;
  never silently wrap a Nat. Surface overloaded numeral resolved by expected
  type or deterministic Lean-compatible Nat default. Test word literals above
  signed maximum, negation minimum, signed reversal, and contextual zero.
- For Bool-valued condition use IfBool. To reflect a proposition condition
  elaborate a checked decision term d:Decidable(P) (either carries proof of P
  or P->False); IfDecidable checks both branches at the same type, reduces
  on d. Decidable instances in scope must be checked, not assumed. Provide
  constructive decisions for admitted finite scalar comparisons/equality and
  Nat order/equality; do not infer decision for arbitrary quantified P.
  `branch` elaborates by eliminating a decision into the requested Prop,
  with fresh positive/negative hypotheses. No unrestricted excluded middle,
  classical choice or oracle deciding P. Rewriting conditional by a proof
  of P or ¬P is a checked lemma over decision elimination and contradiction.
- Current reference permits exactly propext as an optional axiom. Do not
  silently add it, nor declare parity for accepted propext-dependent proofs
  without measuring them. M0/M2 compare axiom reports; prefer checked
  constructive lemmas and transport. If genuinely required, specify an
  explicit versioned propext rule (Iff(P,Q) -> Eq(Prop,P,Q)), with review
  and axiom accounting, before M3 parity. No additional arbitrary axioms.

### 3.3 Environment and resource safety

Check declarations in dependency order. Check a theorem's closed type and
proof before inserting its GlobalRef; its own/the following theorem's ID
is forbidden. Duplicate names/IDs, unresolved imports, recursive theorem
cycles and unprovided definitions are failures. A consistency invariant:
each global with a proposition type has a checked inhabitant or is a
specifically documented reviewed primitive principle. Only locals in Γ
can be assumptions; every assumption discharged by binding in exported
theorem. Definitions check bodies including branches not selected at runtime.

Budget per request, shared by decoding, checking, conversion, substitution,
normalization, totality, and elaboration/search; cap nodes/edges, depth,
universe levels, literal bits, context width, result expansion, allocations,
and total steps. Charge work even on failed comparisons, cache misses,
implicit search branches and intermediate Nat products; bounded caches keyed
by environment and context, no reusing success under another substitution.
No unchecked deep Rust recursion, cyclic arena, panic-to-success or fuel
reset per theorem of an unbounded batch. Distinguish budget exhaustion
from definite inequality: either can prevent acceptance but only inequality
is a completed conversion judgment. Deterministic step/space caps plus outer
time limit, no network/process required. Benchmark thresholds fixed from M0.

## 4. M3 calculus extension (inductives and dependent computation)

### 4.1 Inductive families, positivity, recursion

A family F has fixed parameters P, dependent index telescope I (initial
native indices Nat ground/rigid successor; logic indices required by corpus
include List and relation arguments for Mem/Perm/Pairwise), and sort s.
Each constructor has a checked field telescope Δ and result F(P,j(Δ)).
Formation verifies field types in parameter/preceding-field scope, result
indices at exact index types, and constructor result has same F and fixed
parameters, not an arbitrary type. Constructors are generative, distinguished
by (F, ordinal). No inhabitant fabricated for Empty or False.

For v1 user/native inductives allow strictly positive direct recursive
fields F(P,k) at the same parameters, earlier independent types, and
nonrecursive fields. Reject F occurring negatively, in a function domain,
in its own indices/parameters, behind opaque type computation, or via
unreviewed nested/mutual inductives. Check through transparent aliases,
not just raw surface AST. The direct List and Tree/Chain/Vec recursion
used by fixtures fits this restriction. Nested list *values* and tuples
of previously admitted types are fine; a new family recursively nested
inside another type is a separate positivity rule. Nat indices and
Type-level sizes are not runtime Int.

Data Case/Induction typing:
- Given t:F(p,i) and motive M : Pi(j:I(p), Pi(x:F(p,j), s)),
  check each constructor C : Δ -> F(p,j) in its fresh field context.
  Case branch result M(j,C(p,fields)). Induction additionally gets an IH
  M(k,r) for each directly recursive field r:F(p,k), in constructor field
  order; no IH for arbitrary values or the whole subject.
  Conclude M(i,t). Iota on C substitutes its real fields, then for induction
  substitutes recursive eliminations on the actual recursive fields.
- Check full coverage against constructor signatures, not supplied arms.
  For fixed indices, either use the general motive plus typed equality
  transports/discrimination or validate a specialized eliminator that
  accounts for every constructor. A constructor is impossible only by checked
  index incompatibility (e.g. zero versus succ, iterated succ injectivity with
  mismatching closed numerals). Unresolved rigid-variable constraints mean
  refinement/generalization, not impossible. No empty case for arbitrary
  data or Prop; Empty, False, Even(1), and Mem(x,nil) need actual emptiness
  derivation. NoConfusion checks concrete family and equality endpoints:
  distinct constructors yield False; equal constructor tags allow field
  equality only after dependent transport along preceding equalities.
- Proposition inductives eliminate into Prop, not arbitrary data. Empty
  elimination and Eq's singleton elimination allowed explicitly; any other
  Lean-compatible singleton exception requires review. Subtype is data with
  proof field; projections yield checked value and proof; Sigma second
  projection type is family applied to first projection. Pair constructor
  checks second field at family(first). Universe for dependent Sigma takes
  max data universe ranks; subset predicates remain Prop.
- Generalize dependent local suffix when splitting/inducting a local:
  abstract subject, varying indices, and all locals depending on them from
  goal into motive in dependency order, elaborate branch under refined
  field telescope and IHs, then reapply remaining arguments. Not textual
  substitution of the goal alone. For Vec induction index n becomes
  0 or succ(k), IH at k; the implicit k is present even when source arm
  lists only head, tail, ih. For fixed index first/head, nil is impossible
  by Nat no-confusion. For Tree.Branch generate *two* IHs in field order.
- Wildcards/defaults expand only into actually uncovered constructors;
  duplicate/overlapping/unreachable arms and guarded cases follow existing
  reference admission policy. Match first-match semantics needs explicit
  decision tree for literal/wildcard patterns where admitted, not unordered
  branch lookup. Preserve tuple column and nested constructor layout checks
  at extraction, separate from typed branch checking.

For structural definition recursion, prefer transform elaborated cases to
a checked structural recursor with explicit motive, or implement a small
validated fixpoint rule. If fixpoint: a self reference only at saturated call
of same declaration (checked alias mapped to it), type parameters invariant,
Nat index arguments determined by subterm type and constructor refinement.
Choose a common decreasing **value parameter position** before admitting
all recursive call sites. Root = that parameter; entering a case on Root
or Descendant marks only directly recursive fields Descendant; local
aliases may preserve origin, reconstructed values and other expressions
do not inherit it. Every self call must take a strict Descendant of same
root at that position and pass type checking at all other arguments.
Permit multiple recursive calls in one arm, extra arguments varying where
typed, and list/record helpers in earlier dependency order only if admitted
by existing profile. No mutual cycles, arbitrary measure supplied by user,
hidden partial application of self, or unrestricted fixpoint. Independently
recompute origin and termination at kernel intake even if extractor
`StructuralOrigin` and Lean also check them. Delta/iota rules preserve
typing; no unbounded unfolding of stuck recursion. Keep concrete layout
and rigid-template/specialization correspondence a separate extraction
obligation. For logic definitions currently accepted by Lean using broader
termination/positivity, record exact discrepancies and review extensions
rather than accepting unvalidated recursion or dropping fixtures.

### 4.2 Required library, especially sort

Port a finite, versioned prelude table. A name allowlist is not a table of
axioms; each entry has a checked signature and either a checked definition,
proof built from reviewed rules, or a narrowly specified primitive with
explicit trust justification. Prefer checked library lemmas over kernel
rules. Reference renderer's `builtin_constructor` and `builtin_value`
lists are the audit checklist, including aliases, not a demand to reproduce
arbitrary Lean stdlib. Handle all existing names before claiming parity.

| Library cluster | Required meaning and proof obligation |
| --- | --- |
| Nat, Bool, Unit, Empty, Eq, True, False, And, Or, Exists, Not, Iff, congr, mt | Core rules/derived definitions above. Eq.symm/trans and congr via transport, Iff.mp/mpr via projection/application, mt via lambda and application. |
| List, Prod, Sigma, Subtype | Constructors and projections; List.append recurses on left list (nil -> right, cons -> cons(head,append(tail,right))); List.length as mathematical Nat; dependent pair and subtype as above. Confirm all constructor implicit argument positions with corpus. |
| List.Mem(x,l) | Inductive membership at head or tail, no nil constructor; derive eq-or-mem-of-mem-cons with equality in the direction requested by sort. |
| List.Pairwise(R,l) | nil; cons requires forall z, Mem(z,tail) -> R(head,z), Pairwise(R,tail). Derived of_cons and rel_of_pairwise_cons by checked elimination; not merely adjacent sortedness. |
| List.Perm(l,r) | nil; cons preserving same head; swap adjacent elements in a common tail; trans combining matching middle list. Derive refl by induction and mem_iff by induction on permutation evidence in both directions, including swap and trans. This preserves multiplicities, not just sets or lengths. |
| BitVec.sle, BitVec.sle_iff_toInt_le, Int.le_trans, Int.le_of_not_le | Surface Mesh Int is word64. Lean's builtin lemma names refer to an internal mathematical signed view; do not bind them to Mesh Int addition or unsigned order. Introduce private SignedMathInt/view and order (or an equivalently checked bounded order representation with the same proposition signatures). Bridge signed Bool comparison=true iff order on S(w); trans and not-le reversal over signed order. Provide checked library derivations using order on sign/magnitude, or separately reviewed finite-word order primitives with precisely these signatures and mathematical justification. Closed-word evaluation or sampling alone cannot establish the universally quantified lemmas. Partial Iff.mpr application with inferred word endpoints required by sort. |
| ite_eq_left / ite_eq_right | Same typed decidable condition and branches as definition being unfolded, proof of condition or negation; derive equality by decision elimination, never rewrite based on goal spelling. |

The sort fixture has ten theorems, not one. It exercises signed-order bridges,
permutation equality through recursion, membership transport, implication,
lambda evidence, branch with Bool-coerced proposition, empty elimination,
Pairwise and conjunction. Build a reusable checked library first; do not
hard-code sort or particular source theorem names. Semantics of compatibility
aliases must be documented and tested against actual pinned Lean signatures;
changes to primitive trust are separately reviewed and counted in M5.

## 5. Elaboration contract for both proof ASTs

Keep parsers and grammar in M1–M3. Build a bidirectional term elaborator
in meshc (`verify_elaborate.rs`, split into terms, declarations, tactics,
and implicit arguments as needed). It gets resolved globals from
`verify_logic.rs`, local telescope and expected type; returns explicit
core terms or a reason and source location. Smaller `law::ProofTerm`
lowers to the same tactic implementation, but preserve its restricted
syntax/admission. Use declaration spans initially: tactics/terms in
`logic.rs` are not individually spanned, so finer source ranges are a
separate parser metadata improvement, not invented byte offsets.

Resolve local before global, global before builtin as current renderer
does; constructor lookup includes exact owner and ordinal, rejects
ambiguity; term vs pattern aliases used differently. Infer/check App,
Lambda, Forall, Exists, Annotate, Let, Pair, If, Match, and every
Binary operator in the parser enum. Arrow and implication are typed
Pi, not interchangeable with Boolean operations. Logic == produces
Eq in Prop, != its negation, &&/|| And/Or; executable MIR operators
instead produce Bool. Resolve order/arithmetic by operand type with
expected-type propagation; reject unsolved ambiguity, no unchecked
typeclass fallback. For partial application and implicit constructor
indices, insert scoped metas, unify only well-typed constraints modulo
reviewed conversion; occurs-check and scope-check; solve from argument
types and expected result, recheck every instantiation, reject leftovers.
Normalizing an ill-typed candidate is not a way to make it well typed.
Treat any search for implicit arguments/rewrite sites/motives as proposal
generation only.

A goal is (Γ, well-formed proposition G, source origin), and each tactic
constructs a proof context with explicit child obligations. Completing the
tree substitutes actual checked evidence for every hole. Reject extra
branches, escaping locals, unfinished proof, missing/ambiguous bindings.

| Surface tactic (logic::Proof) | Goal transformation / checked evidence | Stage |
| --- | --- | --- |
| Refl | Require G reduces to Eq(A,l,r) with convertible endpoints (including Bool-comparison=true); construct Refl(A,l). | M2 |
| Goal | Render local telescope and desired G, return unverified; no evidence. | M2 |
| Exact(t) | Elaborate t against G; may use a preceding theorem, proof variable, constructor, explicit lambda or partially applied term with solved implicits. | M2, extend M3 |
| Intro(name,rest) | G convertible to Pi(x:A,B); extend Γ and check rest at B; produce Lam. | M2 |
| Split(l,r) | G=And(P,Q); check both independently under same Γ, AndIntro. | M2 |
| Witness(w,rest) | G=Exists(A,P); check w:A, then rest:P(w); ExistsIntro. | M2 |
| Left / Right | G=Or(P,Q); check selected disjunct, insert other proposition explicitly. | M2 |
| Change(new,rest) | Check new:Prop, convert old G to new, elaborate at new and kernel checks original G. | M2 |
| Unfold(name,rest) | Resolve a transparent admitted definition ID; expose the requested delta/iota equations under context, leave stuck recursions neutral; use definitional conversion or checked defining equation evidence. No arbitrary theorem unfolding. | M2 nonrecursive, M3 recursive |
| Rewrite(eq,rest) | Elaborate eq:Eq(A,l,r), match subterms of current goal by typed unification/definitional equality, abstract exact occurrences into motive D:A->Prop; rest proves D(r); transport along symm(eq) back to D(l). Recheck D(l)≡G. No text replacement; choose Lean-compatible occurrence order and instantiation scope, reject no match unless verified reference requires otherwise. | M2 simple, M3 dependent sites |
| Branch(cond,yes_name,yes,no_name,no) | Resolve cond:Prop (or explicit Bool coercion); check constructive Decidable(cond); positive child Γ,h:cond and negative Γ,h:cond->False; eliminate decision at G. | M3 (can land M2 for finite closed Bool) |
| Cases(local,arms) | Resolve actual local, derive coverage/motive and refined dependent suffix as §4; constructor/literal/wildcard patterns match fields and proof constructors; empty arm list only with checked impossibility. Prop Or/Exists use logical eliminators. No induction hypotheses. | M3 (Or/Bool can land M2) |
| Induction(local,arms) | As Cases but derive IH per direct recursive field and exact constructor order; explicit index binders versus hidden index fields above. Nat positive literal not constructor arm for induction, use Nat.succ. | M3 |

Old `law::ProofTerm` maps as follows: Refl and Exact(name) use same
rules (Exact must be local); Congruence(head,hypothesis) applies checked
congr to partial List.cons(head) and equality hypothesis; Induction only
list nil and cons(head,tail,ih) with distinct binding names; Cases only
Bool false/true. First build closed result proposition from both typed
definitions, checking identical checked signature and parameter order,
then elaborate in its parameter telescope. In expected-law recursion,
self ID is Expected, never Actual. Example: flags induction has motive
`drop_false_prefix_actual(xs) == drop_false_prefix_expected(xs)`;
under cons(h,t), both sides may unfold, cases h=false convert to
IH(t), h=true reflexivity. Neither branch may assume whole xs equal.

Two source/reference compatibility hazards:
- `rewrite` with a polymorphic lemma such as ite_eq_left(chosen) may
  need goal-driven solving of both branches, and `exact` on partial
  Iff.mpr must infer endpoint words from other arguments. Do not replace
  them with syntactic simplification shortcuts. Native output proof is
  explicitly instantiated.
- Lean's definitional equality of Nat and recursive equations includes
  symbolic constructor reduction: specify Nat.zero/succ, add(n,0)=n,
  add(n,succ(m))=succ(add(n,m)), sub(n,0)=n, sub(0,succ(m))=0,
  sub(succ(n),succ(m))=sub(n,m), mul(n,0)=0,
  mul(n,succ(m))=add(mul(n,m),n), and Nat comparison via zero/succ.
  Canonical Nat magnitudes may be viewed as constructor heads without
  allocating unary chains. Check orientation against pinned reference;
  closed folding alone does not establish open Nat conversion.
  A delta blocked on a variable remains stuck; rewrite or induction may
  unblock it. For recursive equation unfold/change behavior that Lean
  derives propositionally rather than by conversion, port an explicitly
  checked equation lemma, not a conversion shortcut.

## 6. Implementation order and ownership boundaries

Each row below is a small integration unit with named intended files.
Use existing module tests while iterating and run the full applicable
parent milestone gates before claiming it complete. No default changes
through M3. Keep the old reference path testable until parity is measured.

| Slice | Work and files | Focused exit criterion |
| --- | --- | --- |
| M1a: schema + identity | Root Cargo workspace/lockfile, new mesh-verify-core model/encoding/identity modules; meshc extraction provenance/errors. | Canonical identity/decode unit tests, no checker acceptance API yet. Confirm model and requirement digests distinct. |
| M1b: executable proof extraction | Refactor ModelSession/TypeScope/Encoder in verify_proof_model.rs to store typed definitions, constructor telescopes, patterns and expression nodes instead of strings. Move Lean formatting to proposed verify_model_lean.rs; keep reference adapter able to emit same aliases, motive, argument order and typed numerals. Preserve verify_parametric.rs and all ABI/ownership checks. | Old-v-new Lean output snapshots or justified alpha-only changes; all model tests including recursive/helpers/indexed/specialization rejection; compiled concrete differential. |
| M1c: scalar extraction | Separate verify_solver.rs Query/Encoder admission from proposed verify_model_smt.rs SMT-LIB rendering, preserve restricted scalar profile and query/counterexample output. | Existing pinned Z3 tests, exact witness typing, supported operator parity, no mutation in scalar acceptance. |
| M1d: logic binding + orchestration | verify_logic.rs emits resolved declarations/imports and dependency order rather than constructing text; verify_logic_render.rs consumes bound vocabulary with reference naming. verify_proof.rs exposes reference adapter; verify.rs retains production backend selection and diagnostics. | Full list/preserve/status/report comparisons, both sidecar formats, embedded build and reference replay; generated sources accepted with same theorem set. |
| M2a: checked environment + conversion | mesh-verify-core check/{context,types,convert,budget}, primitives and immutable checked handles; closed nonrecursive definitions, basic sort/Prop/Pi/equality. | Per-rule positive/negative tests, malformed IDs/context/dependency and budget tests, signed overflow; independent review. |
| M2b: frontend/adapter | meshc verify_elaborate.rs (term checker + goal elaboration), verify_native.rs, shared resolved naming with logic renderer; M2 simple tactics and proof backend for explicit result laws and named declarations. | Both checker results for declared M2 subset; no native success on Goal, wrong type, missing proof, earlier unchecked theorem or mutated implementation. |
| M3a: core data + recursion | mesh-verify-core check/{families,eliminate,termination}; native extraction feeds structural constructors and patterns; richer conversion/index handling. | flags and list append plus nominal recursion, tuple nesting, wrong owner, bad decreasing parameter and negative positivity tests. |
| M3b: generic/dependent integration | verify_elaborate family/match/induction elaboration and implicit argument solving; integrate rigid lowerings/checked aliases/indexed layout checks through verify_logic.rs, verify_parametric.rs, verify_proof_model.rs. | Concrete specializations and rigid Tree/Vec, indices in motives, Sigma/Subtype, impossible Prop cases, all mutations. |
| M3c: prelude + sort | New core checked standard library module(s), prelude signature resolution in verify_elaborate, signed bridge, checked branch/rewrite/partial application. | All ten sort obligations, signed-order edge tests, missing membership/malformed permutation rejection, reversed comparison mutation; native output identical. |
| M3d: complete parity | verify_native.rs batch acceptance and verify.rs lower_for_build integration for test-only native mode; tests in e2e_laws.rs, model and typechecker suites; migrate proof evidence mapping without altering runtime erasure. | Entire admitted proof corpus including rejected variations, embedded build/test gates, proof argument evaluation and preserved inventories. Reference production still unchanged. |

M1 deliberately extracts *typed executable* IR and *bound surface* logic
syntax independently: logic declarations in M1 reference adapter still
delegate type elaboration to Lean. They carry signatures/annotations and
resolved name IDs, not fabricated checked core types. The fully elaborated
logic core is M2/M3 work; if the parent M1 gate is interpreted as requiring
fully checked logic terms at M1, split out the term elaboration portion of
M2 into M1 before marking it complete. Do not disguise a string or
unresolved surface AST as a checked term. All MIR definitions, model
identities and reference obligations must be independently represented
without reading Lean text at M1.

These slices can parallelize scalar renderer extraction with proof
extraction after schema agreement, and library lemma authoring with
dependent front-end work after recursor contract agreement. Kernel changes
must land in reviewed order; no dual uncoordinated term schemas. Retain
test-only reference comparison as a seam until M6. No installer,
distribution, scalar SAT engine, runtime or proof artifact default change
belongs in these slices.

## 7. Corpus and incremental acceptance strategy

This is an audit of assertions in source, not a run result. M0 should
record exact fixtures, mutation, expected statuses and codes, reference
versions/axioms, measured timing and actual commands. The test harness
must record skipped comparisons separately: many existing proof tests
return early unless MESH_VERIFY_LEAN is configured, so a green test
summary alone cannot establish parity.

| Required cohort | Existing source cases and expected behavior | Native parity slice |
| --- | --- | --- |
| Simple closed and equality | e2e_laws: named propositions about native implementation and overflow (max+1 wraps, signed <0, Nat <1; max+2 rejected); embedded expected=42 (41 rejected); open goal rejected with context. Renderer unit tests for split, witness, right, rewrite, quantified intro and dependent cases. | M2 for nondependent fragment, M3 for dependent cases |
| Scalar reference | fixtures/laws/{policy.mpl,retry.law,budget.test.mpl}; e2e_laws retry and signed witness replay; verify_solver pinned_z3 wrapping, typed imported helpers, recursion/division and ignored effect rejection. | M1 reference parity only; M4 native decision |
| Result-law proofs | fixtures/proofs/flags.{mpl,law}: inductive drop_false_prefix, Bool cases, expected native lengths 0/0/2; changed base/result, nondecreasing recursion, discarded effect, wrong IH, runtime shadow, conflicting symbol, missing checker and corrupt artifact. Inline append fixture proves List.cons congruence; native output -42/0/1, mutation drops head. | M3a |
| Logic declarations | propositions.law: generic Chain copy, quantified predicate witness, equality rewrite; cross-file Eq.trans lemma, spec mutation/preservation, file move, unqualified constructor owner digest. Renderer unit Tree with two IHs and partial constructor application. | M2 witness/rewrite; M3a/b recursive |
| Nominal and tuple native | packets.mpl and e2e_laws tuple and recursive sum/record properties; verify_proof_model tests for nested lists/tuple columns, record/sum discriminants, shared pointer ABI, wrong family/owner/shadowing, byte-overlay payload restrictions. | M3a |
| Generic native | concrete/parametric.law and trees.mpl under native_generics: mirror twice IntTree and BoolTree with two rewrites, wraps payload, rigid mirror(T,...). Inline concrete List specialization mismatch -> V0102. verify_parametric tests compare emitted variants, reject altered discarded branches, recursion and effects. | M3b |
| Indexed native | indexed_native/{first,parametric,copy}.law and vector.mpl: concrete zero/one aliases, rigid first at succ(n), copy for every element type/index. Wrong body and misapplied constructor rejected; same-spelling indexed families rejected by frontend. | M3b |
| Logic-dependent | Inline e2e_laws Vector Sigma packing (1 vs invalid 2), Even<1> empty elimination. Renderer unit Vec explicit k, Positive<0> impossible and Positive<1> not, induction on proof, Empty.elim. | M3b |
| Embedded evidence | evidence_native/vector.mpl and main.mpl: allowed_two, FitsTwo, deliver; wrong index before build, wrong proof rejects build, native output 42 and effectful proof argument still evaluated. Inline static Nat/evidence theorem calls, direct NatEq + Eq.symm, rejections on wrong index/non-static arguments/unchecked theorem reference, both build/test reject bad proof. mesh-typeck/tests/proof_values.rs covers import and misuse. | M2 proposition checking, M3d end-to-end |
| Sort | sort/{requirements.law,proofs.law,sort.mpl,main.mpl,native.expected}: 10 verified obligations, preservation true, exact native.expected bytes; reversed signed comparison rejects proof with V0301 while preservation stays true. | M3c/d |
| Orchestration | e2e_laws list roots, visibility, custom entrypoint, no executable needed, dotted imports, syntax diagnostics and source offsets, binding ambiguity, preserve moves/mutation/deletion/redirection/hidden laws, no proofs/checker bypass. | M1 then every slice regression |

Compare three layers, not merely aggregate booleans:

1. **M1 baseline:** old extraction/reference renderer vs new extraction/same
   reference checker. Compare inventory JSON (including v1 digest, target,
   proof location), theorem symbol coverage, normalized generated semantics,
   status/code, relevant source span and diagnostic text. For deterministic
   artifacts compare content, except reviewed formatting changes. Existing
   public messages and options remain reference output.
2. **M2/M3 proof differential:** for each bound obligation+mutation, run
   reference Lean and native checker with exact same admitted model inputs,
   check reference verdict where configured. Record acceptance/rejection/
   unsupported/timeout/error separately per theorem and per batch. Native
   acceptance vs reference rejection is a blocking discrepancy (review
   obligation binding, then model semantics, then evidence); reference
   acceptance vs native unsupported is incomplete coverage, not success.
   A reference timeout or missing checker is not an oracle verdict. Require
   explicit expected-subset manifest through M2; shrink remaining unsupported
   list to zero for the audited M3 scope; do not make parity by deleting
   rows or modifying original source fixtures to fit the implementation.
3. **Native execution differential:** independently evaluate typed closed
   instances from compiler extraction, use actual built Mesh binary outputs,
   compare signed Int bits, Bool, list order, tuple nesting and field tags,
   generic instantiations, recursive outputs and ground/successor indices.
   Test empty/single/multi-element, duplicate and negative Int values,
   min/max and wrapping values, both Bool branches; bounded concrete
   sampling catches translation bugs but is not universal proof. Include
   mutations of native MIR branches not used by selected input; all admitted
   bodies must be total/pure.

Add targeted kernel negatives before broad acceptance: proof of wrong Eq
at same storage type, argument of wrong universe or binder scope,
transparent definition cycle, missing theorem body, false reflexivity,
hypothesis out of scope after case, missing index or constructor branch,
fake impossible index, negative recursive field, recursion on reconstructed
value or inconsistent decreasing position, unchecked application of
constructor from another owner, noncanonical evidence truncation,
changed model body under same requirement, insufficient fuel or overly deep
term, and failure after one theorem of a multi-theorem batch. Core tests
must construct IR directly without requiring Lean or the surface parser.

Suggested commands after the corresponding implementation (not executed
as part of this document-only assignment):

```sh
# focused while iterating
cargo test --locked -p mesh-verify-core
cargo test --locked -p meshc --bin meshc verify_proof::model::tests
cargo test --locked -p meshc --bin meshc verify_parametric::tests
cargo test --locked -p meshc --bin meshc verify::logic::render::tests
cargo test --locked -p mesh-typeck --test proof_values

# pinned environment from .github/workflows/authoritative-verification.yml
t3 fork-exec -- cargo test --locked -p meshc --test e2e_laws -- --test-threads=2
t3 fork-exec -- cargo test --locked -p meshc --bin meshc verify_solver::tests::pinned_z3 -- --ignored
```

Use whole-workspace tests/builds and authoritative proof/release gates
through `t3 fork-exec -- <command>` in this assignment environment,
with configured pinned reference tools and fresh receipts. Select the
actual authoritative commands from the workflow/repo at implementation
time; do not substitute the focused list above for them. M1 gate includes
old/new model+reference agreement and concrete execution fidelity; M2 gate
includes independent calculus review and tracked discrepancies; M3 gate
requires full positive **and negative** proof corpus agreement, compiled
evidence and sort execution. Independent replay and formal assurance
remain M5; checking evidence twice with the same Rust kernel does not
justify `--verdict`. Keep current reference replay intact during migration.

## 8. Prioritized failure modes and review questions

| Failure mode | Prevention / detection |
| --- | --- |
| Correct proof of wrong implementation | Exact checked owner, source signature, raw body and specialization correspondence; compare concrete native execution; bind whole dependency closure to obligation digest. |
| Truncated or reordered argument list | Explicit telescopes, typed saturation/partial application, constructor parameter permutation, expected-law source parameter ordering; compare native first/last, tuple field and indexed constructor cases. |
| Silent change in rejection surface | Separate admission profiles, validate every branch/arg/unused expression including native effects; maintain unsupported locations and prior ambiguity rules. |
| Conflating Bool, Prop, Nat, signed words | Explicit coercions plus primitive tags; closed and open arithmetic tests; no symbolic unbounded integer substitution for word arithmetic. |
| Invalid generalization/transport | Well-typed dependent motives and suffix abstraction; kernel reconstructs branch types, uses equality transport rather than treating hypotheses as conversion. |
| Unchecked induction or recursive definitions | Positivity and common strict-decrease check independently recomputed, recursors generated from declared constructor signatures, no arbitrary fixed point. |
| Trust in opaque builtin lemmas | Closed checked library proof or reviewed primitive semantics with versioned assumptions; track propext and signed bridge separately; no extra Lean axioms carried silently. |
| Acceptance via stale evidence or partial batch | Separate semantic/requirement/evidence identities, compare regenerated obligation, publish checked handle only on exact proof, no public partial successes. |
| Proof erasure accidentally removes ordinary work | Preserve native argument evaluation semantics, test effectful proof arguments and rejection before codegen/execution; no runtime verifier link. |
| Resource exhaustion treated as equality | Check budgets before expansion/decode/normalization, typed error paths, bounded caches, no fallback that returns native verified. |

Review decisions to resolve with parent/kernel implementer before coding:
exact universe/cumulativity coverage measured against the baseline; whether
Lean-compatible general positivity/termination needs extensions beyond the
initial direct fragment; propext dependency accounting; constructive
derivation vs narrowly justified primitive of signed order lemmas; exact
Lean-compatible implicit patterns, equation orientation and term reduction;
canonical byte encoding of the shared executable model. Any widening of
trust or omission from admitted scope blocks the corresponding parity gate
until separately reviewed.

The design does not establish formal soundness of the proposed Rust
implementation or validate the current pinned checker execution. The
trusted boundary remains model extraction (including native correspondence),
the checked calculus, primitive semantics, and the eventual correspondence
between that calculus and the executable checker. Each milestone must keep
those claims separate.
