/-
  Semantic rule soundness for a selected abstract dependent calculus.
  See docs/native-verification/dependent-formal-assurance.md.
  Premises are semantic typing judgments, not successful Rust checks.
-/
set_option warningAsError true

namespace MeshDependent

-- Interpret in the kernel, not via Lean executable code generation.
noncomputable section

universe u v w s

-- A context is a sort of environments; extension allows the next binder
-- to depend on the entire preceding environment, including proof binders.
abbrev Ty (Γ : Sort u) := Γ → Sort v
abbrev Term {Γ : Sort u} (A : Ty.{u,v} Γ) := (ρ : Γ) → A ρ
abbrev Extend {Γ : Sort u} (A : Ty.{u,v} Γ) := PSigma A

-- Formation at S_{v+1}; not an encoded finite universe checker.
def sortFormation (Γ : Sort u) : Term (fun _ : Γ => Sort (v + 1)) :=
  fun _ => Sort v

def pullback {Γ : Sort u} {Δ : Sort s} (A : Ty.{u,v} Γ) (f : Δ → Γ) :
    Ty.{s,v} Δ :=
  fun ρ => A (f ρ)

def substitute {Γ : Sort u} {Δ : Sort s} {A : Ty.{u,v} Γ}
    (t : Term A) (f : Δ → Γ) : Term (pullback A f) :=
  fun ρ => t (f ρ)

def newest {Γ : Sort u} (A : Ty.{u,v} Γ) :
    Term (pullback A (fun ρ : Extend A => ρ.1)) :=
  fun ρ => ρ.2

def weaken {Γ : Sort u} {A : Ty.{u,v} Γ} {B : Ty.{u,w} Γ}
    (b : Term B) : Term (pullback B (fun ρ : Extend A => ρ.1)) :=
  substitute b (fun (ρ : Extend A) => ρ.1)

def insertBinder {Γ : Sort u} {A : Ty.{u,v} Γ} (a : Term A) : Γ → Extend A :=
  fun ρ => ⟨ρ, a ρ⟩

theorem section_project {Γ : Sort u} {A : Ty.{u,v} Γ}
    (a : Term A) (ρ : Γ) : (insertBinder a ρ).1 = ρ := rfl

theorem substitution_newest {Γ : Sort u} {A : Ty.{u,v} Γ}
    (a : Term A) (ρ : Γ) :
    substitute (newest A) (insertBinder a) ρ = a ρ := rfl

theorem substitution_weaken {Γ : Sort u} {A : Ty.{u,v} Γ}
    {B : Ty.{u,w} Γ} (a : Term A) (b : Term B) (ρ : Γ) :
    substitute (weaken b (A := A)) (insertBinder a) ρ = b ρ := rfl

-- Formation is exactly imax v w: Prop when w = 0 and max v w otherwise.
def piFormation {Γ : Sort u} (A : Ty.{u,v} Γ)
    (B : (ρ : Γ) → A ρ → Sort w) : Ty.{u, imax v w} Γ :=
  fun ρ => (a : A ρ) → B ρ a

def piIntro {Γ : Sort u} {A : Ty.{u,v} Γ} {B : (ρ : Γ) → A ρ → Sort w}
    (body : Term (fun ρ : Extend A => B ρ.1 ρ.2)) : Term (piFormation A B) :=
  fun ρ a => body ⟨ρ, a⟩

def piElim {Γ : Sort u} {A : Ty.{u,v} Γ} {B : (ρ : Γ) → A ρ → Sort w}
    (f : Term (piFormation A B)) (a : Term A) : Term (fun ρ => B ρ (a ρ)) :=
  fun ρ => f ρ (a ρ)

def letIntro {Γ : Sort u} {A : Ty.{u,v} Γ} {B : (ρ : Γ) → A ρ → Sort w}
    (a : Term A) (body : Term (fun ρ : Extend A => B ρ.1 ρ.2)) :
    Term (fun ρ => B ρ (a ρ)) :=
  substitute body (insertBinder a)

theorem beta_sound {Γ : Sort u} {A : Ty.{u,v} Γ} {B : (ρ : Γ) → A ρ → Sort w}
    (body : Term (fun ρ : Extend A => B ρ.1 ρ.2)) (a : Term A) (ρ : Γ) :
    piElim (piIntro body) a ρ = substitute body (insertBinder a) ρ := rfl

theorem zeta_sound {Γ : Sort u} {A : Ty.{u,v} Γ} {B : (ρ : Γ) → A ρ → Sort w}
    (body : Term (fun ρ : Extend A => B ρ.1 ρ.2)) (a : Term A) (ρ : Γ) :
    letIntro a body ρ = body ⟨ρ, a ρ⟩ := rfl

-- This semantic conversion rule has a premise of type equality at every
-- environment. It is NOT a proof that any executable conversion succeeds
-- only on equal types, nor an equality reflection rule.
def convert {Γ : Sort u} {A B : Ty.{u,v} Γ}
    (h : (ρ : Γ) → A ρ = B ρ) (t : Term A) : Term B :=
  fun ρ => Eq.mp (h ρ) (t ρ)

def eqFormation {Γ : Sort u} {A : Ty.{u,v} Γ} (x y : Term A) : Ty.{u,0} Γ :=
  fun ρ => x ρ = y ρ

theorem refl_sound {Γ : Sort u} {A : Ty.{u,v} Γ} (x : Term A) :
    Term (eqFormation x x) :=
  fun _ => rfl

-- Endpoints have the same carrier, and the transported argument inhabits
-- exactly the motive at the ordered left endpoint.
def transport {Γ : Sort u} {A : Ty.{u,v} Γ} (D : (ρ : Γ) → A ρ → Sort w)
    (x y : Term A) (q : Term (eqFormation x y))
    (b : Term (fun ρ => D ρ (x ρ))) : Term (fun ρ => D ρ (y ρ)) :=
  fun ρ => Eq.ndrec (motive := D ρ) (b ρ) (q ρ)

theorem transport_refl {Γ : Sort u} {A : Ty.{u,v} Γ} (D : (ρ : Γ) → A ρ → Sort w)
    (x : Term A) (b : Term (fun ρ => D ρ (x ρ))) (ρ : Γ) :
    transport D x x (refl_sound x) b ρ = b ρ := rfl

-- Both primitive Bool branches are premises even for a constant subject.
def boolElim {Γ : Sort u} (M : Γ → Bool → Sort w)
    (t : Term (fun _ : Γ => Bool))
    (f : Term (fun ρ => M ρ false)) (g : Term (fun ρ => M ρ true)) :
    Term (fun ρ => M ρ (t ρ)) :=
  fun ρ => Bool.rec (motive := M ρ) (f ρ) (g ρ) (t ρ)

theorem bool_false {Γ : Sort u} (M : Γ → Bool → Sort w)
    (f : Term (fun ρ => M ρ false)) (g : Term (fun ρ => M ρ true)) (ρ : Γ) :
    boolElim M (fun _ => false) f g ρ = f ρ := rfl

theorem bool_true {Γ : Sort u} (M : Γ → Bool → Sort w)
    (f : Term (fun ρ => M ρ false)) (g : Term (fun ρ => M ρ true)) (ρ : Γ) :
    boolElim M (fun _ => true) f g ρ = g ρ := rfl

-- Mathematical Nat, with no 64-bit overflow semantics.
def natCase {Γ : Sort u} (M : Γ → Nat → Sort w)
    (t : Term (fun _ : Γ => Nat))
    (z : Term (fun ρ => M ρ 0))
    (step : (ρ : Γ) → (n : Nat) → M ρ (n.succ)) : Term (fun ρ => M ρ (t ρ)) :=
  fun ρ => Nat.casesOn (motive := M ρ) (t ρ) (z ρ) (step ρ)

def natInduction {Γ : Sort u} (M : Γ → Nat → Sort w)
    (t : Term (fun _ : Γ => Nat))
    (z : Term (fun ρ => M ρ 0))
    (step : (ρ : Γ) → (n : Nat) → M ρ n → M ρ (n.succ)) :
    Term (fun ρ => M ρ (t ρ)) :=
  fun ρ => Nat.rec (motive := M ρ) (z ρ) (step ρ) (t ρ)

theorem natCase_zero {Γ : Sort u} (M : Γ → Nat → Sort w)
    (z : Term (fun ρ => M ρ 0)) (step : (ρ : Γ) → (n : Nat) → M ρ n.succ) (ρ : Γ) :
    natCase M (fun _ => 0) z step ρ = z ρ := rfl

theorem natCase_succ {Γ : Sort u} (M : Γ → Nat → Sort w)
    (z : Term (fun ρ => M ρ 0)) (step : (ρ : Γ) → (n : Nat) → M ρ n.succ)
    (n : Term (fun _ : Γ => Nat)) (ρ : Γ) :
    natCase M (fun e => (n e).succ) z step ρ = step ρ (n ρ) := rfl

theorem natInduction_zero {Γ : Sort u} (M : Γ → Nat → Sort w)
    (z : Term (fun ρ => M ρ 0))
    (step : (ρ : Γ) → (n : Nat) → M ρ n → M ρ n.succ) (ρ : Γ) :
    natInduction M (fun _ => 0) z step ρ = z ρ := rfl

theorem natInduction_succ {Γ : Sort u} (M : Γ → Nat → Sort w)
    (z : Term (fun ρ => M ρ 0)) (step : (ρ : Γ) → (n : Nat) → M ρ n → M ρ n.succ)
    (n : Term (fun _ : Γ => Nat)) (ρ : Γ) :
    natInduction M (fun e => (n e).succ) z step ρ =
      step ρ (n ρ) (natInduction M n z step ρ) := rfl

-- Strictly positive, single indexed family schema with zero, one and two
-- direct recursive fields. I and the three dependent label families are
-- uniform parameters. Arbitrary index transitions are supplied by labels.
inductive Indexed {I : Type u} (L : I → Type v) (U : I → I → Type v)
    (B : I → I → I → Type v) : I → Type (max u v) where
  | leaf (i : I) (label : L i) : Indexed L U B i
  | unary (i j : I) (label : U i j) (child : Indexed L U B i) : Indexed L U B j
  | binary (i j k : I) (label : B i j k)
      (left : Indexed L U B i) (right : Indexed L U B j) : Indexed L U B k

section IndexedRules

variable {I : Type u} {L : I → Type v} {U : I → I → Type v} {B : I → I → I → Type v}
variable (M : (i : I) → Indexed L U B i → Sort w)

-- Motive depends on both the index and the actual constructor value.
-- All fields precede every IH, and IHs use each direct child's index/value.
def indexedInduction
    (leaf : (i : I) → (a : L i) → M i (.leaf i a))
    (unary : (i j : I) → (a : U i j) → (x : Indexed L U B i) →
      M i x → M j (.unary i j a x))
    (binary : (i j k : I) → (a : B i j k) →
      (x : Indexed L U B i) → (y : Indexed L U B j) →
      M i x → M j y → M k (.binary i j k a x y))
    (i : I) (t : Indexed L U B i) : M i t :=
  Indexed.rec (motive := M) leaf unary binary t

def indexedCase
    (leaf : (i : I) → (a : L i) → M i (.leaf i a))
    (unary : (i j : I) → (a : U i j) → (x : Indexed L U B i) →
      M j (.unary i j a x))
    (binary : (i j k : I) → (a : B i j k) →
      (x : Indexed L U B i) → (y : Indexed L U B j) → M k (.binary i j k a x y))
    (i : I) (t : Indexed L U B i) : M i t :=
  Indexed.casesOn (motive := M) t leaf unary binary

variable (leaf : (i : I) → (a : L i) → M i (.leaf i a))
variable (unary : (i j : I) → (a : U i j) → (x : Indexed L U B i) →
  M i x → M j (.unary i j a x))
variable (binary : (i j k : I) → (a : B i j k) →
  (x : Indexed L U B i) → (y : Indexed L U B j) →
  M i x → M j y → M k (.binary i j k a x y))

theorem indexedInduction_leaf (i : I) (a : L i) :
    indexedInduction M leaf unary binary i (.leaf i a) = leaf i a := rfl

theorem indexedInduction_unary (i j : I) (a : U i j) (x : Indexed L U B i) :
    indexedInduction M leaf unary binary j (.unary i j a x) =
      unary i j a x (indexedInduction M leaf unary binary i x) := rfl

theorem indexedInduction_binary (i j k : I) (a : B i j k)
    (x : Indexed L U B i) (y : Indexed L U B j) :
    indexedInduction M leaf unary binary k (.binary i j k a x y) =
      binary i j k a x y (indexedInduction M leaf unary binary i x)
        (indexedInduction M leaf unary binary j y) := rfl

end IndexedRules

section CaseEquations

variable {I : Type u} {L : I → Type v} {U : I → I → Type v} {B : I → I → I → Type v}
variable (M : (i : I) → Indexed L U B i → Sort w)

variable (leafCase : (i : I) → (a : L i) → M i (.leaf i a))
variable (unaryCase : (i j : I) → (a : U i j) → (x : Indexed L U B i) →
  M j (.unary i j a x))
variable (binaryCase : (i j k : I) → (a : B i j k) →
  (x : Indexed L U B i) → (y : Indexed L U B j) → M k (.binary i j k a x y))

theorem indexedCase_leaf (i : I) (a : L i) :
    indexedCase M leafCase unaryCase binaryCase i (.leaf i a) = leafCase i a := rfl

theorem indexedCase_unary (i j : I) (a : U i j) (x : Indexed L U B i) :
    indexedCase M leafCase unaryCase binaryCase j (.unary i j a x) =
      unaryCase i j a x := rfl

theorem indexedCase_binary (i j k : I) (a : B i j k)
    (x : Indexed L U B i) (y : Indexed L U B j) :
    indexedCase M leafCase unaryCase binaryCase k (.binary i j k a x y) =
      binaryCase i j k a x y := rfl

end CaseEquations

-- Pointwise lifting of the recursor to an arbitrary open context. The
-- selected parameter values (including the index type) may vary with ρ.
def indexedInductionOpen {Γ : Sort s} (I : Γ → Type u)
    (L : (ρ : Γ) → I ρ → Type v)
    (U : (ρ : Γ) → I ρ → I ρ → Type v)
    (B : (ρ : Γ) → I ρ → I ρ → I ρ → Type v)
    (M : (ρ : Γ) → (i : I ρ) → Indexed (L ρ) (U ρ) (B ρ) i → Sort w)
    (i : Term I) (t : Term (fun ρ => Indexed (L ρ) (U ρ) (B ρ) (i ρ)))
    (leaf : (ρ : Γ) → (i : I ρ) → (a : L ρ i) → M ρ i (.leaf i a))
    (unary : (ρ : Γ) → (i j : I ρ) → (a : U ρ i j) →
      (x : Indexed (L ρ) (U ρ) (B ρ) i) → M ρ i x → M ρ j (.unary i j a x))
    (binary : (ρ : Γ) → (i j k : I ρ) → (a : B ρ i j k) →
      (x : Indexed (L ρ) (U ρ) (B ρ) i) → (y : Indexed (L ρ) (U ρ) (B ρ) j) →
      M ρ i x → M ρ j y → M ρ k (.binary i j k a x y)) :
    Term (fun ρ => M ρ (i ρ) (t ρ)) :=
  fun ρ => indexedInduction (M ρ) (leaf ρ) (unary ρ) (binary ρ) (i ρ) (t ρ)

-- A substantive indexed example: the label encodes the result index,
-- and the two IHs establish the count at the two distinct child indices.
abbrev Sized := Indexed (fun i : Nat => PLift (1 = i))
  (fun i j => PLift (i + 1 = j)) (fun i j k => PLift (i + j + 1 = k))

def countNodes (i : Nat) (t : Sized i) : Nat :=
  indexedInduction (fun _ _ => Nat) (fun _ _ => 1)
    (fun _ _ _ _ hx => hx + 1)
    (fun _ _ _ _ _ _ hx hy => hx + hy + 1) i t

theorem countNodes_index (i : Nat) (t : Sized i) : countNodes i t = i :=
  indexedInduction (fun j x => countNodes j x = j)
    (fun _ a => a.down)
    (fun j k a x ih => by
      change countNodes j x + 1 = k
      rw [ih]
      exact a.down)
    (fun j k l a x y ihx ihy => by
      change countNodes j x + countNodes k y + 1 = l
      rw [ihx, ihy]
      exact a.down) i t

-- A nonempty indexed Prop family. The rule deliberately restricts the
-- result to Prop, unlike the data family and the zero-constructor family.
inductive Reach {I : Type u} (Seed : I → Prop) (Edge : I → I → Prop) : I → Prop where
  | base (i : I) (seed : Seed i) : Reach Seed Edge i
  | step (i j : I) (edge : Edge i j) (child : Reach Seed Edge i) : Reach Seed Edge j

theorem reachInduction {I : Type u} {Seed : I → Prop} {Edge : I → I → Prop}
    (M : (i : I) → Reach Seed Edge i → Prop)
    (base : (i : I) → (a : Seed i) → M i (.base i a))
    (step : (i j : I) → (e : Edge i j) → (x : Reach Seed Edge i) →
      M i x → M j (.step i j e x))
    (i : I) (t : Reach Seed Edge i) : M i t := by
  induction t with
  | base j a => exact base j a
  | step j k e x ih => exact step j k e x ih


theorem reachCase {I : Type u} {Seed : I → Prop} {Edge : I → I → Prop}
    (M : (i : I) → Reach Seed Edge i → Prop)
    (base : (i : I) → (a : Seed i) → M i (.base i a))
    (step : (i j : I) → (e : Edge i j) → (x : Reach Seed Edge i) →
      M j (.step i j e x))
    (i : I) (t : Reach Seed Edge i) : M i t :=
  reachInduction M base (fun j k e x _ => step j k e x) i t

-- An empty family in Prop: no constructor introduction, hence no branch
-- premises. The subject must already inhabit exactly this empty fiber.
inductive EmptyAt (I : Sort u) : I → Prop

def emptyElim {Γ : Sort s} {I : Sort u} (M : (ρ : Γ) → (i : I) → EmptyAt I i → Sort w)
    (i : Term (fun _ : Γ => I)) (t : Term (fun ρ => EmptyAt I (i ρ))) :
    Term (fun ρ => M ρ (i ρ) (t ρ)) :=
  fun ρ => nomatch t ρ

-- A closed proof requires a witness at the exact proposition, not merely
-- its formation as a sort-valued family.
theorem closed_sound (P : Prop) (evidence : Term (fun _ : Unit => P)) : P :=
  evidence ()

-- A concrete data-valued motive really changes with its subject.
def boolDataMotive (_ : Unit) (b : Bool) : Type :=
  Bool.rec Nat Bool b

theorem boolData_false :
    boolElim boolDataMotive (fun _ => false) (fun _ => (3 : Nat)) (fun _ => true) () = (3 : Nat) := rfl

theorem boolData_true :
    boolElim boolDataMotive (fun _ => true) (fun _ => (3 : Nat)) (fun _ => true) () = true := rfl

-- Structural recursion returning a different bounded natural type at
-- each successor, using the actual predecessor's induction hypothesis.
def natData (n : Nat) : Fin (n + 1) :=
  natInduction (fun (_ : Unit) k => Fin (k + 1)) (fun _ => n)
    (fun _ => ⟨0, Nat.zero_lt_succ 0⟩) (fun _ _ ih => ih.succ) ()

theorem natData_two : (natData 2).val = 2 := rfl

-- The body is typed under an extended telescope and then applied to the
-- very value used to instantiate the dependent result.
theorem dependentRefl {Γ : Sort u} (A : Ty.{u,v} Γ) :
    Term (piFormation A (fun _ a => a = a)) :=
  piIntro (fun _ => rfl)

theorem dependentRefl_at {Γ : Sort u} {A : Ty.{u,v} Γ} (a : Term A) :
    Term (eqFormation a a) :=
  piElim (dependentRefl A) a

-- A dependent eliminator with a Prop motive derives the empty proposition
-- from an assumed equality between zero and successor. It is not a
-- synthesized proof of that equality and does not omit a branch.
def zeroMotive (_ : Unit) (n : Nat) : Prop :=
  natCase (fun (_ : Unit) _ => Prop) (fun _ => n)
    (fun _ => 0 = (0 : Nat)) (fun _ k => EmptyAt Nat k) ()

theorem zero_succ_contradiction (n : Nat) (h : 0 = n.succ) : EmptyAt Nat n :=
  transport zeroMotive (fun _ => 0) (fun _ => n.succ) (fun _ => h) (fun _ => rfl) ()

def impossible_zero_succ (n : Nat) (h : 0 = n.succ) (T : Sort w) : T :=
  emptyElim (fun (_ : Unit) _ _ => T) (fun _ => n) (fun _ => zero_succ_contradiction n h) ()

#print axioms sortFormation
#print axioms pullback
#print axioms substitute
#print axioms newest
#print axioms weaken
#print axioms insertBinder
#print axioms section_project
#print axioms substitution_newest
#print axioms substitution_weaken
#print axioms piFormation
#print axioms piIntro
#print axioms piElim
#print axioms letIntro
#print axioms beta_sound
#print axioms zeta_sound
#print axioms convert
#print axioms eqFormation
#print axioms refl_sound
#print axioms transport
#print axioms transport_refl
#print axioms boolElim
#print axioms bool_false
#print axioms bool_true
#print axioms natCase
#print axioms natInduction
#print axioms natCase_zero
#print axioms natCase_succ
#print axioms natInduction_zero
#print axioms natInduction_succ
#print axioms indexedCase
#print axioms indexedInduction
#print axioms indexedInduction_leaf
#print axioms indexedInduction_unary
#print axioms indexedInduction_binary
#print axioms indexedCase_leaf
#print axioms indexedCase_unary
#print axioms indexedCase_binary
#print axioms indexedInductionOpen
#print axioms countNodes
#print axioms countNodes_index
#print axioms reachInduction
#print axioms reachCase
#print axioms emptyElim
#print axioms closed_sound
#print axioms boolDataMotive
#print axioms boolData_false
#print axioms boolData_true
#print axioms natData
#print axioms natData_two
#print axioms dependentRefl
#print axioms dependentRefl_at
#print axioms zeroMotive
#print axioms zero_succ_contradiction
#print axioms impossible_zero_succ

end

end MeshDependent
