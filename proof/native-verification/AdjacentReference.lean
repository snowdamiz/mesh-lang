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

-- Multiplication monotonicity is proved, not imported from the Z3
-- request or assumed as a hypothesis of the final theorem.
theorem scaled_le (a b d : Int) (h : a ≤ b) (hd : 0 ≤ d) :
    a * d ≤ b * d := by
  have hdiff : 0 ≤ b - a := by omega
  have hm : 0 ≤ (b - a) * d := Int.mul_nonneg hdiff hd
  rw [Int.sub_mul] at hm
  omega

theorem adjacent_products (n d q r p s : Int)
    (hn : 0 < n) (hd : 0 < d)
    (hq : q * d + r = n) (hp : p * d + s = n - 1)
    (hr0 : 0 ≤ r) (hrd : r < d) (hs0 : 0 ≤ s) (hsd : s < d) :
    0 ≤ q ∧ q ≤ n - r ∧ 0 ≤ p ∧ p ≤ n - 1 ∧
      p = if r = 0 then q - 1 else q := by
  have hd0 : 0 ≤ d := by omega
  have hd1 : 1 ≤ d := by omega
  have hneg : (-1 : Int) * d = -d := by simp
  have hq0 : 0 ≤ q := by
    by_cases h : 0 ≤ q
    · exact h
    · have step : q ≤ -1 := by omega
      have hm := scaled_le q (-1) d step hd0
      rw [hneg] at hm
      omega
  have hp0 : 0 ≤ p := by
    by_cases h : 0 ≤ p
    · exact h
    · have step : p ≤ -1 := by omega
      have hm := scaled_le p (-1) d step hd0
      rw [hneg] at hm
      omega
  have hqprod := scaled_le 1 d q hd1 hq0
  rw [Int.one_mul, Int.mul_comm d q] at hqprod
  have hpprod := scaled_le 1 d p hd1 hp0
  rw [Int.one_mul, Int.mul_comm d p] at hpprod
  have hqb : q ≤ n - r := by omega
  have hpb : p ≤ n - 1 := by omega
  refine ⟨hq0, hqb, hp0, hpb, ?_⟩
  have ple : p ≤ q := by
    by_cases h : p ≤ q
    · exact h
    · have step : q + 1 ≤ p := by omega
      have hm := scaled_le (q + 1) p d step hd0
      rw [Int.add_mul, Int.one_mul] at hm
      omega
  by_cases zero : r = 0
  · have plt : p < q := by
      by_cases h : p < q
      · exact h
      · have step : q ≤ p := by omega
        have hm := scaled_le q p d step hd0
        omega
    have lower : q - 1 ≤ p := by
      by_cases h : q - 1 ≤ p
      · exact h
      · have step : p + 1 + 1 ≤ q := by omega
        have hm := scaled_le (p + 1 + 1) q d step hd0
        simp only [Int.add_mul, Int.one_mul] at hm
        omega
    rw [if_pos zero]
    omega
  · have lower : q ≤ p := by
      by_cases h : q ≤ p
      · exact h
      · have step : p + 1 ≤ q := by omega
        have hm := scaled_le (p + 1) q d step hd0
        rw [Int.add_mul, Int.one_mul] at hm
        omega
    rw [if_neg zero]
    omega

-- Instantiate the preceding theorem at actual Lean Euclidean operations.
-- Decomposition and remainder bounds are the pinned Int library theorems,
-- not assumptions in the final result proposition.
theorem selected (n d : Int) (hn : 0 < n) (hd : 0 < d) :
    0 ≤ n / d ∧ n / d ≤ n - n % d ∧
    0 ≤ (n - 1) / d ∧ (n - 1) / d ≤ n - 1 ∧
    0 ≤ n % d ∧ n % d < d ∧
    (n - 1) / d = if n % d = 0 then n / d - 1 else n / d := by
  have hdne : d ≠ 0 := by omega
  have hq : n / d * d + n % d = n := by
    have identity := Int.ediv_add_emod n d
    first
    | omega
    | rw [Int.mul_comm d (n / d)] at identity
      omega
  have hp : (n - 1) / d * d + (n - 1) % d = n - 1 := by
    have identity := Int.ediv_add_emod (n - 1) d
    first
    | omega
    | rw [Int.mul_comm d ((n - 1) / d)] at identity
      omega
  have hr0 : 0 ≤ n % d := Int.emod_nonneg n hdne
  have hrd : n % d < d := Int.emod_lt_of_pos n hd
  have hs0 : 0 ≤ (n - 1) % d := Int.emod_nonneg (n - 1) hdne
  have hsd : (n - 1) % d < d := Int.emod_lt_of_pos (n - 1) hd
  obtain ⟨hq0, hqb, hp0, hpb, heq⟩ :=
    adjacent_products n d (n / d) (n % d) ((n - 1) / d) ((n - 1) % d)
      hn hd hq hp hr0 hrd hs0 hsd
  exact ⟨hq0, hqb, hp0, hpb, hr0, hrd, heq⟩

theorem guarded (n d : Int) (hn : signed n) (hd : signed d) :
    Statement n d := by
  by_cases h : inactive n d
  · have zero : signed 0 := by
      unfold signed
      omega
    simp [Statement, actualDefined, expectedDefined, actual, expected, h, zero]
  · have hnpos : 0 < n := by
      unfold inactive at h
      omega
    have hdpos : 0 < d := by
      unfold inactive at h
      omega
    unfold signed at hn hd
    obtain ⟨hq0, hqb, hp0, hpb, hr0, hrd, hrel⟩ :=
      selected n d hnpos hdpos
    have hsub : signed (n - 1) := by
      unfold signed
      omega
    have hpRange : signed ((n - 1) / d) := by
      unfold signed
      omega
    have hqRange : signed (n / d) := by
      unfold signed
      omega
    have hrRange : signed (n % d) := by
      unfold signed
      omega
    have hAdd : signed (1 + (n - 1) / d) := by
      unfold signed
      omega
    have hqAdd : n % d ≠ 0 → signed (n / d + 1) := by
      intro nonzero
      unfold signed
      omega
    have haDef : actualDefined n d :=
      Or.inr ⟨hdpos, by omega, hsub, hp0, hpRange, hAdd⟩
    have heDef : expectedDefined n d := by
      apply Or.inr
      refine ⟨hnpos, hdpos, hq0, hqRange, hrRange, ?_⟩
      by_cases zero : n % d = 0
      · exact Or.inl zero
      · exact Or.inr (hqAdd zero)
    have hresult : 1 + (n - 1) / d =
        (if n % d = 0 then n / d else n / d + 1) := by
      by_cases zero : n % d = 0
      · rw [if_pos zero] at hrel ⊢
        omega
      · rw [if_neg zero] at hrel ⊢
        omega
    have heq : actual n d = expected n d := by
      simpa only [actual, expected, if_neg h] using hresult
    have ha : signed (actual n d) := by
      simpa only [actual, if_neg h] using hAdd
    have he : signed (expected n d) := by
      rw [← heq]
      exact ha
    exact ⟨haDef, heDef, ha, he, heq, fun _ => hrel⟩

end MeshAdjacentReference

-- Keep the actual intrinsic representation contract in the same checked
-- unit. These are the existing signed-Int64 comparison/wrapping facts.
-- Establishing the full positive machine div/rem-to-Int bridge remains
-- a separate prerequisite for admitting a generated compiler theorem.
theorem mesh_adjacent_intrinsic (x y : Int64) :
    (decide (x ≤ y) = true ↔ x.toInt ≤ y.toInt) ∧
    (x + y).toInt = (x.toInt + y.toInt).bmod (2 ^ 64) ∧
    (x - y).toInt = (x.toInt - y.toInt).bmod (2 ^ 64) := by
  refine ⟨?_, Int64.toInt_add x y, Int64.toInt_sub x y⟩
  rw [decide_eq_true_eq, Int64.le_iff_toInt_le]
