prelude
import Init
set_option autoImplicit false
set_option warningAsError true

-- The independently checked mathematical slice of the exact adjacent
-- quotient source shape. Signed inputs are represented by their bounded
-- mathematical Int values. The selected operations are proved in range;
-- this is not yet the compiler's full machine-division correspondence.
namespace MeshAdjacentReference

def signed (x : Int) : Prop :=
  -9223372036854775808 ≤ x ∧ x ≤ 9223372036854775807

abbrev inactive (n d : Int) : Prop := n ≤ 0 ∨ d ≤ 0

def actual (n d : Int) : Int :=
  if inactive n d then 0 else 1 + (n - 1) / d

def expected (n d : Int) : Int :=
  if inactive n d then 0
  else if n % d = 0 then n / d else n / d + 1

-- Stronger than mere result equality: every reached arithmetic operation
-- is defined and representable. No unselected division is demanded.
def actualDefined (n d : Int) : Prop :=
  inactive n d ∨
    (0 < d ∧ 0 ≤ n - 1 ∧ signed (n - 1) ∧
      0 ≤ (n - 1) / d ∧ signed ((n - 1) / d) ∧
      signed (1 + (n - 1) / d))

def expectedDefined (n d : Int) : Prop :=
  inactive n d ∨
    (0 < n ∧ 0 < d ∧ 0 ≤ n / d ∧ signed (n / d) ∧
      signed (n % d) ∧ (n % d = 0 ∨ signed (n / d + 1)))

def Statement (n d : Int) : Prop :=
  actualDefined n d ∧ expectedDefined n d ∧
    signed (actual n d) ∧ signed (expected n d) ∧
    actual n d = expected n d ∧
    (¬ inactive n d →
      (n - 1) / d = if n % d = 0 then n / d - 1 else n / d)

theorem nat_adjacent (a d : Nat) (hd : 0 < d) :
    1 + a / d = if (a + 1) % d = 0 then (a + 1) / d
      else (a + 1) / d + 1 := by
  have hdecomp := Nat.div_add_mod' (a + 1) d
  by_cases hr : (a + 1) % d = 0
  · rw [hr, Nat.add_zero] at hdecomp
    have hp_lt : a / d < (a + 1) / d :=
      (Nat.div_lt_iff_lt_mul hd).2 (by
        rw [hdecomp]
        exact Nat.lt_succ_self a)
    cases hq : (a + 1) / d with
    | zero =>
      rw [hq] at hp_lt
      exact False.elim (Nat.not_lt_zero _ hp_lt)
    | succ k =>
      have hkd : k * d ≤ a := by
        apply Nat.le_of_lt_succ
        have hlt : k * d < k * d + d := Nat.lt_add_of_pos_right hd
        rw [hq] at hdecomp
        rw [← Nat.succ_mul] at hlt
        change k * d < (k + 1) * d at hlt
        rw [hdecomp] at hlt
        exact hlt
      have hkp : k ≤ a / d := (Nat.le_div_iff_mul_le hd).2 hkd
      rw [hq] at hp_lt
      have hpk : a / d ≤ k := Nat.le_of_lt_succ hp_lt
      rw [ite_eq_left hr, Nat.le_antisymm hpk hkp,
        Nat.add_comm 1 k]
  · rw [ite_eq_right hr]
    have hpos : 0 < (a + 1) % d := Nat.pos_of_ne_zero hr
    have hqd : (a + 1) / d * d ≤ a := by
      apply Nat.le_of_lt_succ
      have hlt : (a + 1) / d * d < (a + 1) / d * d + (a + 1) % d :=
        Nat.lt_add_of_pos_right hpos
      rw [hdecomp] at hlt
      exact hlt
    have hqp : (a + 1) / d ≤ a / d := (Nat.le_div_iff_mul_le hd).2 hqd
    have hpq : a / d ≤ (a + 1) / d :=
      (Nat.le_div_iff_mul_le hd).2
        (Nat.le_trans ((Nat.le_div_iff_mul_le hd).1 (Nat.le_refl (a / d))) (Nat.le_succ a))
    rw [Nat.le_antisymm hpq hqp, Nat.add_comm 1 _]


theorem int_adjacent (n d : Int) (hn : 0 < n) (hd : 0 < d) :
    1 + (n - 1) / d = if n % d = 0 then n / d else n / d + 1 := by
  have hpre : 0 ≤ n - 1 := Int.le_sub_one_of_lt hn
  have hc : ((n - 1).toNat : Int) = n - 1 := Int.toNat_of_nonneg hpre
  have hdcast : (d.toNat : Int) = d := Int.toNat_of_nonneg (Int.le_of_lt hd)
  have hdpos : 0 < d.toNat := Int.ofNat_lt.mp (by rw [hdcast]; exact hd)
  have hncast : (((n - 1).toNat + 1 : Nat) : Int) = n := by
    rw [Int.natCast_add, hc]
    exact Int.sub_add_cancel n 1
  have he := congrArg (fun k : Nat => (k : Int)) (nat_adjacent (n - 1).toNat d.toNat hdpos)
  by_cases hmod : ((n - 1).toNat + 1) % d.toNat = 0
  · have hi : n % d = 0 := by
      rw [← hncast, ← hdcast, Int.ofNat_mod_ofNat, hmod]
      rfl
    rw [ite_eq_left hmod] at he
    rw [Int.natCast_add] at he
    rw [← Int.ofNat_ediv_ofNat, hc, hdcast, ← Int.ofNat_ediv_ofNat, hncast, hdcast] at he
    rw [ite_eq_left hi]
    exact he
  · have hi : n % d ≠ 0 := by
      intro h
      apply hmod
      have hh : (((n - 1).toNat + 1) % d.toNat : Nat) = 0 := by
        apply Int.ofNat.inj
        change ((((n - 1).toNat + 1) % d.toNat : Nat) : Int) = 0
        rw [← Int.ofNat_mod_ofNat, hncast, hdcast, h]
      exact hh
    rw [ite_eq_right hmod] at he
    rw [Int.natCast_add, Int.natCast_add] at he
    rw [← Int.ofNat_ediv_ofNat, hc, hdcast, ← Int.ofNat_ediv_ofNat, hncast, hdcast] at he
    rw [ite_eq_right hi]
    exact he


theorem signed_of_nonneg_le (x y : Int) (hx : 0 ≤ x) (hxy : x ≤ y) (hy : signed y) : signed x :=
  ⟨Int.le_trans (by decide : -9223372036854775808 ≤ (0 : Int)) hx,
   Int.le_trans hxy hy.2⟩

theorem guarded (n d : Int) (hn : signed n) (hd : signed d) :
    Statement n d := by
  by_cases h : inactive n d
  · have zero : signed 0 := ⟨by decide, by decide⟩
    simp [Statement, actualDefined, expectedDefined, actual, expected, h, zero]
  · have hnpos : 0 < n := Int.lt_of_not_ge (fun hle => h (Or.inl hle))
    have hdpos : 0 < d := Int.lt_of_not_ge (fun hle => h (Or.inr hle))
    have hn0 : 0 ≤ n := Int.le_of_lt hnpos
    have hd0 : 0 ≤ d := Int.le_of_lt hdpos
    have hpre0 : 0 ≤ n - 1 := Int.le_sub_one_of_lt hnpos
    have hpreN : n - 1 ≤ n := Int.sub_le_self n (by decide)
    have hp0 : 0 ≤ (n - 1) / d := Int.ediv_nonneg hpre0 hd0
    have hpBound : (n - 1) / d ≤ n - 1 := Int.ediv_le_self d hpre0
    have hq0 : 0 ≤ n / d := Int.ediv_nonneg hn0 hd0
    have hqBound : n / d ≤ n := Int.ediv_le_self d hn0
    have hr0 : 0 ≤ n % d := Int.emod_nonneg n (Int.ne_of_gt hdpos)
    have hrBound : n % d ≤ d := Int.le_of_lt (Int.emod_lt_of_pos n hdpos)
    have hsub : signed (n - 1) := signed_of_nonneg_le _ _ hpre0 hpreN hn
    have hpRange : signed ((n - 1) / d) := signed_of_nonneg_le _ _ hp0 hpBound hsub
    have hqRange : signed (n / d) := signed_of_nonneg_le _ _ hq0 hqBound hn
    have hrRange : signed (n % d) := signed_of_nonneg_le _ _ hr0 hrBound hd
    have hAdd0 : 0 ≤ 1 + (n - 1) / d := Int.add_nonneg (by decide) hp0
    have hAddBound : 1 + (n - 1) / d ≤ n := by
      have haux := Int.add_le_add_left hpBound 1
      rw [Int.add_comm 1 (n - 1), Int.sub_add_cancel] at haux
      exact haux
    have hAdd : signed (1 + (n - 1) / d) :=
      signed_of_nonneg_le _ _ hAdd0 hAddBound hn
    have hresult := int_adjacent n d hnpos hdpos
    have haDef : actualDefined n d :=
      Or.inr ⟨hdpos, hpre0, hsub, hp0, hpRange, hAdd⟩
    have heDef : expectedDefined n d := by
      apply Or.inr
      refine ⟨hnpos, hdpos, hq0, hqRange, hrRange, ?_⟩
      by_cases hz : n % d = 0
      · exact Or.inl hz
      · apply Or.inr
        rw [ite_eq_right hz] at hresult
        rw [← hresult]
        exact hAdd
    have heq : actual n d = expected n d := by
      simpa only [actual, expected, ite_eq_right h] using hresult
    have ha : signed (actual n d) := by
      simpa only [actual, ite_eq_right h] using hAdd
    have he : signed (expected n d) := by
      rw [← heq]
      exact ha
    have hrel : (n - 1) / d = if n % d = 0 then n / d - 1 else n / d := by
      by_cases hz : n % d = 0
      · rw [ite_eq_left hz] at hresult ⊢
        have heq' := congrArg (fun x : Int => x - 1) hresult
        rw [Int.add_comm 1 ((n - 1) / d), Int.add_sub_cancel] at heq'
        exact heq'
      · rw [ite_eq_right hz] at hresult ⊢
        rw [Int.add_comm 1 ((n - 1) / d)] at hresult
        have heq' := congrArg (fun x : Int => x - 1) hresult
        simpa only [Int.add_sub_cancel] using heq'
    exact ⟨haDef, heDef, ha, he, heq, fun _ => hrel⟩


theorem toInt_bmod64 (x : BitVec 64) : x.toInt = Int.bmod x.toNat (2^64) := by
  have hmod : (x.toNat : Int) % ((2^64 : Nat) : Int) = (x.toNat : Int) :=
    Int.emod_eq_of_lt (Int.natCast_nonneg _) (Int.ofNat_lt.mpr x.isLt)
  have hpow : (2:Nat)^64 = 2 * 2^63 := by decide
  have hhalf : (((2^64 : Nat) : Int) + 1) / 2 = ((2^63 : Nat) : Int) := by decide
  have hguard : 2 * x.toNat < 2^64 ↔ x.toNat < 2^63 := by
    constructor
    · intro h
      by_cases hlt : x.toNat < 2^63
      · exact hlt
      · have hle := Nat.mul_le_mul_left 2 (Nat.le_of_not_gt hlt)
        rw [← hpow] at hle
        exact False.elim (Nat.not_le_of_gt h hle)
    · intro h
      rw [hpow]
      exact Nat.mul_lt_mul_of_pos_left h (by decide)
  rw [BitVec.toInt_eq_toNat_cond]
  unfold Int.bmod
  rw [hmod]
  have hguard2 : (x.toNat : Int) < ((((2^64 : Nat) : Int) + 1) / 2) ↔ x.toNat < 2^63 := by
    rw [hhalf]
    exact Int.ofNat_lt
  simp only [hguard, hguard2]

theorem add64 (x y : BitVec 64) :
    (x+y).toInt = (x.toInt+y.toInt).bmod (2^64) := by
  rw [toInt_bmod64, BitVec.toNat_add, Int.natCast_emod, Int.natCast_add,
    Int.emod_bmod, toInt_bmod64 x, toInt_bmod64 y, Int.add_bmod]

theorem sub64 (x y : BitVec 64) :
    (x-y).toInt = (x.toInt-y.toInt).bmod (2^64) := by
  rw [toInt_bmod64, BitVec.toNat_sub, Int.natCast_emod, Int.natCast_add,
    Int.ofNat_sub (Nat.le_of_lt y.isLt), Int.emod_bmod,
    toInt_bmod64 x, toInt_bmod64 y, ← Int.sub_bmod]
  rw [Int.add_comm ((2^64 : Nat) - (y.toNat : Int)) (x.toNat : Int),
    ← Int.add_sub_assoc, Int.add_comm (x.toNat : Int) ((2^64 : Nat) : Int),
    Int.add_sub_assoc, Int.add_bmod_left]

end MeshAdjacentReference
theorem mesh_adjacent_intrinsic (x y : Int64) :
    (decide (x ≤ y) = true ↔ x.toInt ≤ y.toInt) ∧
    (x + y).toInt = (x.toInt + y.toInt).bmod (2 ^ 64) ∧
    (x - y).toInt = (x.toInt - y.toInt).bmod (2 ^ 64) := by
  refine ⟨?_, ?_, ?_⟩
  · rw [decide_eq_true_eq, Int64.le_iff_toInt_le]
  · exact MeshAdjacentReference.add64 x.toBitVec y.toBitVec
  · exact MeshAdjacentReference.sub64 x.toBitVec y.toBitVec
