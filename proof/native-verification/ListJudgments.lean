/-
  Semantic soundness of the abstract list equality proof rules.
  See docs/native-verification/list-formal-assurance.md for scope.
  Terms are typed denotations, not Rust syntax or a normalization algorithm.
-/
set_option warningAsError true

namespace MeshList

inductive Ty where
  | bool | int | unit
  | list (element : Ty)

abbrev Ty.denote : Ty → Type
  | .bool => Bool
  | .int => Int64
  | .unit => Unit
  | .list a => List a.denote

abbrev Ctx := List Ty

abbrev Env : Ctx → Type
  | [] => Unit
  | a :: Γ => a.denote × Env Γ

abbrev Term (Γ : Ctx) (a : Ty) := Env Γ → a.denote

-- Typed selection of any slot, together with the context without that slot.
-- Newest-first ordering here is not the absolute numeric levels in Rust.
inductive Slot : Ctx → Ty → Ctx → Type where
  | here : Slot (a :: Γ) a Γ
  | there : Slot Γ a Ξ → Slot (b :: Γ) a (b :: Ξ)

def Slot.value : Slot Γ a Ξ → Env Γ → a.denote
  | .here, ρ => ρ.1
  | .there slot, ρ => slot.value ρ.2

def Slot.remove : Slot Γ a Ξ → Env Γ → Env Ξ
  | .here, ρ => ρ.2
  | .there slot, ρ => (ρ.1, slot.remove ρ.2)

def Slot.insert : Slot Γ a Ξ → Env Ξ → a.denote → Env Γ
  | .here, ρ, x => (x, ρ)
  | .there slot, ρ, x => (ρ.1, slot.insert ρ.2 x)

theorem Slot.insert_remove (slot : Slot Γ a Ξ) (ρ : Env Γ) :
    slot.insert (slot.remove ρ) (slot.value ρ) = ρ := by
  induction slot with
  | here => rfl
  | there slot ih =>
    cases ρ with
    | mk b rest => exact congrArg (fun r => (b, r)) (ih rest)

theorem Slot.value_insert (slot : Slot Γ a Ξ) (ρ : Env Ξ) (x : a.denote) :
    slot.value (slot.insert ρ x) = x := by
  induction slot with
  | here => rfl
  | there slot ih => exact ih ρ.2 x

theorem Slot.remove_insert (slot : Slot Γ a Ξ) (ρ : Env Ξ) (x : a.denote) :
    slot.remove (slot.insert ρ x) = ρ := by
  induction slot with
  | here => rfl
  | there slot ih =>
    cases ρ with
    | mk b rest => exact congrArg (fun r => (b, r)) (ih rest x)

-- Each goal carries one common result type for its two ordered endpoints.
inductive Goal (Γ : Ctx) where
  | equal {a : Ty} (left right : Term Γ a)

def Goal.eval : Goal Γ → Env Γ → Prop
  | .equal l r, ρ => l ρ = r ρ

-- Semantic substitution by a typed environment map. This does not implement
-- level shifting or capture-safe syntactic substitution of Rust annotations.
def Goal.pullback (f : Env Ξ → Env Γ) : Goal Γ → Goal Ξ
  | .equal l r => .equal (fun ρ => l (f ρ)) (fun ρ => r (f ρ))

theorem Goal.eval_pullback (p : Goal Γ) (f : Env Ξ → Env Γ) (ρ : Env Ξ) :
    (p.pullback f).eval ρ = p.eval (f ρ) := by
  cases p <;> rfl

def specialize (slot : Slot Γ a Ξ) (x : a.denote) : Env Ξ → Env Γ :=
  fun ρ => slot.insert ρ x

-- In the cons branch, two fresh slots are allocated: head then tail.
-- The original eliminated list is reconstructed from these slots, and
-- the induction hypothesis uses the tail rather than the reconstructed cons.
def consEnv (slot : Slot Γ (.list a) Ξ) : Env (.list a :: a :: Ξ) → Env Γ :=
  fun ρ => slot.insert ρ.2.2 (ρ.2.1 :: ρ.1)

def tailEnv (slot : Slot Γ (.list a) Ξ) : Env (.list a :: a :: Ξ) → Env Γ :=
  fun ρ => slot.insert ρ.2.2 ρ.1

def Holds (Δ : List (Goal Γ)) (ρ : Env Γ) : Prop :=
  ∀ p, p ∈ Δ → p.eval ρ

def pullbackAssumptions (Δ : List (Goal Γ)) (f : Env Ξ → Env Γ) : List (Goal Ξ) :=
  Δ.map (Goal.pullback f)

theorem Holds.pullback {Δ : List (Goal Γ)} (f : Env Ξ → Env Γ) (ρ : Env Ξ)
    (h : Holds Δ (f ρ)) : Holds (pullbackAssumptions Δ f) ρ := by
  intro p hp
  rcases List.mem_map.mp hp with ⟨q, hq, he⟩
  cases he
  rw [Goal.eval_pullback]
  exact h q hq

theorem Holds.append {Δ : List (Goal Γ)} {ρ : Env Γ} {p : Goal Γ}
    (h : Holds Δ ρ) (hp : p.eval ρ) : Holds (Δ ++ [p]) ρ := by
  intro q hq
  rcases List.mem_append.mp hq with hm | hm
  · exact h q hm
  · cases List.mem_singleton.mp hm
    exact hp

theorem Holds.empty (ρ : Env Γ) : Holds [] ρ := by
  intro p hp
  exact False.elim (List.not_mem_nil hp)

-- Semantic independence of each existing equality's truth from the
-- selected variable. Syntactic absence of a free level should imply this;
-- that implication for the Rust representation is not proved here.
def Independent (Δ : List (Goal Γ)) (slot : Slot Γ a Ξ) : Prop :=
  ∀ p, p ∈ Δ → ∀ ρ x y, p.eval (slot.insert ρ x) ↔ p.eval (slot.insert ρ y)

theorem Holds.changeSlot {Δ : List (Goal Γ)} {slot : Slot Γ a Ξ}
    (ind : Independent Δ slot) (ρ : Env Ξ) (x y : a.denote)
    (h : Holds Δ (slot.insert ρ x)) : Holds Δ (slot.insert ρ y) :=
  fun p hp => (ind p hp ρ x y).1 (h p hp)

-- Derivation witnesses for the five proof rules, interpreted directly
-- on typed denotations. The equality comparisons here are exact on the
-- abstract terms; there is no executable conversion oracle.
inductive Derives : {Γ : Ctx} → List (Goal Γ) → Goal Γ → Prop where
  | refl (t : Term Γ a) : Derives Δ (.equal t t)
  | assumption : p ∈ Δ → Derives Δ p
  | consCongruence (head : Term Γ a) {l r : Term Γ (.list a)} :
      Goal.equal l r ∈ Δ →
      Derives Δ (.equal (a := .list a) (fun ρ => head ρ :: l ρ) (fun ρ => head ρ :: r ρ))
  | casesBool (slot : Slot Γ .bool Ξ) :
      Derives (pullbackAssumptions Δ (specialize slot false))
        (p.pullback (specialize slot false)) →
      Derives (pullbackAssumptions Δ (specialize slot true))
        (p.pullback (specialize slot true)) → Derives Δ p
  | inductionList (slot : Slot Γ (.list a) Ξ) :
      Independent Δ slot →
      Derives (pullbackAssumptions Δ (specialize slot []))
        (p.pullback (specialize slot [])) →
      Derives (pullbackAssumptions Δ (consEnv slot) ++ [p.pullback (tailEnv slot)])
        (p.pullback (consEnv slot)) → Derives Δ p

theorem Derives.sound {p : Goal Γ} {Δ : List (Goal Γ)}
    (d : Derives Δ p) : ∀ ρ : Env Γ, Holds Δ ρ → p.eval ρ := by
  induction d with
  | refl _ => exact fun _ _ => rfl
  | assumption hp => exact fun _ h => h _ hp
  | consCongruence head hp =>
    intro ρ h
    exact congrArg (List.cons (head ρ)) (h _ hp)
  | casesBool slot _ _ ifalse itrue =>
    intro ρ h
    rw [← slot.insert_remove ρ] at h ⊢
    cases hb : slot.value ρ with
    | false =>
      rw [hb] at h
      exact ifalse (slot.remove ρ) (h.pullback _ _)
    | true =>
      rw [hb] at h
      exact itrue (slot.remove ρ) (h.pullback _ _)
  | @inductionList Γ a Ξ Δ p slot ind _ _ inild icons =>
    intro ρ h
    have hs : ∀ xs, Holds Δ (slot.insert (slot.remove ρ) xs) := by
      intro xs
      apply Holds.changeSlot ind _ (slot.value ρ) xs
      rw [slot.insert_remove]
      exact h
    have all : ∀ xs, p.eval (slot.insert (slot.remove ρ) xs) := by
      intro xs
      induction xs with
      | nil => exact inild (slot.remove ρ) (Holds.pullback _ _ (hs []))
      | cons head tail ih =>
        exact icons (tail, head, slot.remove ρ)
          (Holds.append (Holds.pullback _ _ (hs (head :: tail))) ih)
    rw [← slot.insert_remove ρ]
    exact all (slot.value ρ)

theorem unconditional_sound {p : Goal Γ} (d : Derives [] p) :
    ∀ ρ : Env Γ, p.eval ρ := fun ρ => d.sound ρ (Holds.empty ρ)

-- Semantic conversion is conditional on preservation of denotations.
-- No claim that the Rust normalizer satisfies this premise is made.
theorem equality_of_converted {l r nl nr : Term Γ a}
    (hl : ∀ ρ, l ρ = nl ρ) (hr : ∀ ρ, r ρ = nr ρ)
    (h : ∀ ρ, nl ρ = nr ρ) : ∀ ρ, l ρ = r ρ :=
  fun ρ => (hl ρ).trans ((h ρ).trans (hr ρ).symm)

-- The two authored examples use the same abstract rule trees as the
-- result-law fixtures. Lean computation supplies their endpoint equations;
-- this is not a test of Mesh extraction or Rust normalization.
def appendLeft : List Int64 → List Int64 → List Int64
  | [], ys => ys
  | head :: tail, ys => [head] ++ appendLeft tail ys

def appendGoal : Goal [.list .int, .list .int] :=
  .equal (a := .list .int) (fun ρ => appendLeft ρ.2.1 ρ.1)
    (fun ρ => ρ.2.1 ++ ρ.1)

theorem append_derives : Derives [] appendGoal := by
  apply Derives.inductionList (.there .here)
  · intro p hp
    exact False.elim (List.not_mem_nil hp)
  · exact .refl _
  · exact .consCongruence (fun (ρ : Env [.list .int, .int, .list .int]) => ρ.2.1) (List.Mem.head _)

theorem appendLeft_eq_append (xs ys : List Int64) : appendLeft xs ys = xs ++ ys :=
  unconditional_sound append_derives (ys, xs, ())

def dropFalseA : List Bool → List Bool
  | [] => []
  | b :: tail => if b then b :: tail else dropFalseA tail

def dropFalseB : List Bool → List Bool
  | [] => []
  | b :: tail => if !b then dropFalseB tail else b :: tail

def dropFalseGoal : Goal [.list .bool] :=
  .equal (a := .list .bool) (fun ρ => dropFalseA ρ.1) (fun ρ => dropFalseB ρ.1)

theorem dropFalse_derives : Derives [] dropFalseGoal := by
  apply Derives.inductionList .here
  · intro p hp
    exact False.elim (List.not_mem_nil hp)
  · exact .refl _
  · exact .casesBool (.there .here) (.assumption (List.Mem.head _)) (.refl _)

theorem dropFalse_eq (xs : List Bool) : dropFalseA xs = dropFalseB xs :=
  unconditional_sound dropFalse_derives (xs, ())

-- The Bool split also specializes an existing premise that depends on
-- the selected Bool, even when there is a newer, unrelated parameter.
def boolPremise : Goal [.int, .bool] :=
  .equal (a := .bool) (fun ρ => ρ.2.1) (fun _ => false)

def boolGoal : Goal [.int, .bool] :=
  .equal (a := .bool) (fun ρ => if ρ.2.1 then true else false) (fun _ => false)

theorem dependentBoolPremise_derives : Derives [boolPremise] boolGoal :=
  .casesBool (.there .here) (.refl _) (.assumption (List.Mem.head _))

-- A premise asserting the selected list is empty is not independent.
-- It cannot justify an unconditional induction hypothesis on a new value.
def emptyPremise : Goal [.list .unit] :=
  .equal (a := .list .unit) (fun ρ => ρ.1) (fun _ => [])

theorem emptyPremise_not_independent : ¬ Independent [emptyPremise] Slot.here := by
  intro h
  have hbad := (h emptyPremise (List.Mem.head _) () [] [()]).1 rfl
  cases hbad

-- The abstract provenance property sufficient for decreasing list length.
inductive Suffix {α : Type} : List α → List α → Prop where
  | refl (xs) : Suffix xs xs
  | skip (head : α) : Suffix tail root → Suffix tail (head :: root)

theorem Suffix.length_le (h : Suffix xs root) : xs.length ≤ root.length := by
  induction h with
  | refl => exact Nat.le_refl _
  | skip _ _ ih => exact Nat.le_succ_of_le ih

def StrictSuffix {α : Type} (xs root : List α) : Prop :=
  ∃ h tail, Suffix xs tail ∧ root = h :: tail

theorem StrictSuffix.length_lt (h : StrictSuffix xs root) : xs.length < root.length := by
  rcases h with ⟨head, tail, hs, hr⟩
  cases hr
  exact Nat.lt_succ_of_le hs.length_le

theorem Suffix.tail_strict {α : Type} {head : α} {tail root : List α} (h : Suffix (head :: tail) root) :
    StrictSuffix tail root := by
  induction h with
  | refl => exact ⟨head, tail, Suffix.refl _, rfl⟩
  | skip h _ ih =>
    rcases ih with ⟨a, t, hs, hr⟩
    exact ⟨h, _, hr ▸ Suffix.skip a hs, rfl⟩

theorem StrictSuffix.suffix {α : Type} {xs root : List α}
    (h : StrictSuffix xs root) : Suffix xs root := by
  rcases h with ⟨head, tail, hs, hr⟩
  cases hr
  exact Suffix.skip head hs

-- Semantic counterpart of the three provenance labels. The transfer
-- properties below concern list values, not inference on raw syntax.
inductive Origin where
  | unknown | root | strict

def Origin.Valid {α : Type} (o : Origin) (xs root : List α) : Prop :=
  match o with
  | .unknown => True
  | .root => Suffix xs root
  | .strict => StrictSuffix xs root

def Origin.join : Origin → Origin → Origin
  | .strict, .strict => .strict
  | .unknown, _ | _, .unknown => .unknown
  | _, _ => .root

def Origin.tail : Origin → Origin
  | .unknown => .unknown
  | _ => .strict

theorem Origin.join_left {α : Type} {xs root : List α} (a b : Origin)
    (h : a.Valid xs root) : (a.join b).Valid xs root := by
  cases a <;> cases b <;> first | exact h | exact True.intro | exact StrictSuffix.suffix h

theorem Origin.join_right {α : Type} {xs root : List α} (a b : Origin)
    (h : b.Valid xs root) : (a.join b).Valid xs root := by
  cases a <;> cases b <;> first | exact h | exact True.intro | exact StrictSuffix.suffix h

theorem Origin.tail_valid {α : Type} {head : α} {tail root : List α} (o : Origin)
    (h : o.Valid (head :: tail) root) : o.tail.Valid tail root := by
  cases o with
  | unknown => exact True.intro
  | root => exact Suffix.tail_strict h
  | strict => exact Suffix.tail_strict (StrictSuffix.suffix h)

-- Well-founded recursive computations may change any other parameters.
-- The only required decrease is on the designated list argument.
def tailRec {α σ β : Type}
    (step : (x : List α × σ) → ((y : List α × σ) → StrictSuffix y.1 x.1 → β) → β) :
    List α × σ → β :=
  (measure (fun x : List α × σ => x.1.length)).wf.fix
    (fun x rec => step x (fun y hy => rec y hy.length_lt))

theorem tailRec_eq {α σ β : Type}
    (step : (x : List α × σ) → ((y : List α × σ) → StrictSuffix y.1 x.1 → β) → β)
    (x : List α × σ) :
    tailRec step x = step x (fun y _ => tailRec step y) := by
  unfold tailRec
  rw [WellFounded.fix_eq]

#print axioms Slot.insert_remove
#print axioms Slot.value_insert
#print axioms Slot.remove_insert
#print axioms Goal.eval_pullback
#print axioms Holds.pullback
#print axioms Holds.changeSlot
#print axioms Derives.sound
#print axioms unconditional_sound
#print axioms equality_of_converted
#print axioms append_derives
#print axioms dropFalse_derives
#print axioms appendLeft_eq_append
#print axioms dropFalse_eq
#print axioms dependentBoolPremise_derives
#print axioms emptyPremise_not_independent
#print axioms Suffix.length_le
#print axioms StrictSuffix.length_lt
#print axioms Suffix.tail_strict
#print axioms StrictSuffix.suffix
#print axioms Origin.join_left
#print axioms Origin.join_right
#print axioms Origin.tail_valid
#print axioms tailRec_eq

end MeshList
