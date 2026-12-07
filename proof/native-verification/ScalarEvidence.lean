import Init

/-!
Abstract soundness of ordered-BDD gate certificates. A tree stands for the
unfolding of a validated DAG root; this file does not implement DAG validation,
the Rust worklist, or the scalar-to-Boolean translation. A separate
modular polynomial model proves arithmetic key-sharing soundness without
assuming correspondence to the Rust normalizer or circuit builder.
-/

namespace ScalarEvidence

abbrev Assignment (v : Nat) := Fin v → Bool

inductive Tree (v : Nat) where
  | leaf : Bool → Tree v
  | branch : Fin v → Tree v → Tree v → Tree v

def Tree.eval (a : Assignment v) : Tree v → Bool
  | .leaf b => b
  | .branch i lo hi => if a i then hi.eval a else lo.eval a

-- Fin v bounds the variables. The lower bound increases at every edge.
inductive OrderedFrom : Nat → Tree v → Prop where
  | leaf (lower : Nat) (b : Bool) : OrderedFrom lower (.leaf b)
  | branch {lower : Nat} {i : Fin v} {lo hi : Tree v}
      (bound : lower ≤ i.val)
      (lowOrdered : OrderedFrom (i.val + 1) lo)
      (highOrdered : OrderedFrom (i.val + 1) hi) :
      OrderedFrom lower (.branch i lo hi)

def Tree.top : Tree v → Option (Fin v)
  | .leaf _ => none
  | .branch i _ _ => some i

def Tree.cofactor (i : Fin v) (b : Bool) : Tree v → Tree v
  | .leaf c => .leaf c
  | .branch j lo hi =>
      if j = i then (if b then hi else lo) else .branch j lo hi

theorem Tree.eval_cofactor (a : Assignment v) (i : Fin v) (t : Tree v) :
    (t.cofactor i (a i)).eval a = t.eval a := by
  cases t with
  | leaf b => rfl
  | branch j lo hi =>
    by_cases h : j = i
    · subst j
      cases hval : a i <;> simp [Tree.cofactor, Tree.eval, hval]
    · simp [Tree.cofactor, h]

-- If every variable is at least i, removing the top test of i (if any)
-- leaves only variables strictly greater than i.
theorem cofactor_ordered (i : Fin v) (b : Bool) {t : Tree v}
    (h : OrderedFrom i.val t) : OrderedFrom (i.val + 1) (t.cofactor i b) := by
  cases h with
  | leaf _ c => exact .leaf _ c
  | @branch _ j lo hi bound hlo hhi =>
    by_cases eq : j = i
    · subst j
      cases b <;> simp [Tree.cofactor] <;> assumption
    · simp only [Tree.cofactor, ite_eq_right eq]
      apply OrderedFrom.branch _ hlo hhi
      apply Nat.lt_of_le_of_ne bound
      intro e
      exact eq (Fin.ext e.symm)

inductive Op where
  | not
  | and
  | xor

def Op.eval : Op → Bool → Bool → Bool
  | .not, x, _ => !x
  | .and, x, y => x && y
  | .xor, x, y => Bool.xor x y

-- Finite derivations of the local synchronized Shannon judgment. In the
-- split rule the chosen index is the least root variable: all three roots
-- are ordered from that index and at least one has it at the top.
inductive Shannon (op : Op) : Tree v → Tree v → Tree v → Prop where
  | terminal (x y z : Bool) (row : z = op.eval x y) :
      Shannon op (.leaf x) (.leaf y) (.leaf z)
  | split (i : Fin v) (x y z : Tree v)
      (ox : OrderedFrom i.val x)
      (oy : OrderedFrom i.val y)
      (oz : OrderedFrom i.val z)
      (minimum : x.top = some i ∨ y.top = some i ∨ z.top = some i)
      (low : Shannon op (x.cofactor i false) (y.cofactor i false) (z.cofactor i false))
      (high : Shannon op (x.cofactor i true) (y.cofactor i true) (z.cofactor i true)) :
      Shannon op x y z

theorem Shannon.sound {op : Op} {x y z : Tree v} (h : Shannon op x y z) :
    ∀ a : Assignment v, z.eval a = op.eval (x.eval a) (y.eval a) := by
  induction h with
  | terminal x y z row => intro a; exact row
  | split i x y z _ _ _ _ _ _ lowIH highIH =>
    intro a
    have hx := x.eval_cofactor a i
    have hy := y.eval_cofactor a i
    have hz := z.eval_cofactor a i
    cases hval : a i
    · rw [hval] at hx hy hz
      rw [← hx, ← hy, ← hz]
      exact lowIH a
    · rw [hval] at hx hy hz
      rw [← hx, ← hy, ← hz]
      exact highIH a

-- An operand can refer only to one of the n preceding gates.
inductive Gate (v n : Nat) where
  | const : Bool → Gate v n
  | input : Fin v → Gate v n
  | not : Fin n → Gate v n
  | and : Fin n → Fin n → Gate v n
  | xor : Fin n → Fin n → Gate v n

def Gate.eval (a : Assignment v) (prev : Fin n → Bool) : Gate v n → Bool
  | .const b => b
  | .input i => a i
  | .not x => Op.not.eval (prev x) false
  | .and x y => Op.and.eval (prev x) (prev y)
  | .xor x y => Op.xor.eval (prev x) (prev y)

-- A gate judgment inspects the literal constant/input shape or derives a
-- local Shannon relation against the previously certified operand roots.
def Gate.checked (prev : Fin n → Tree v) (root : Tree v) : Gate v n → Prop
  | .const b => root = .leaf b
  | .input i => root = .branch i (.leaf false) (.leaf true)
  | .not x => Shannon .not (prev x) (.leaf false) root
  | .and x y => Shannon .and (prev x) (prev y) root
  | .xor x y => Shannon .xor (prev x) (prev y) root

theorem Gate.checked_sound {g : Gate v n} {prev : Fin n → Tree v}
    {root : Tree v} (h : g.checked prev root) (a : Assignment v) :
    root.eval a = g.eval a (fun i => (prev i).eval a) := by
  cases g with
  | const b => cases h; rfl
  | input i =>
    cases h
    cases he : a i <;> simp [Tree.eval, Gate.eval, he]
  | not x => exact h.sound a
  | and x y => exact h.sound a
  | xor x y => exact h.sound a

inductive Circuit (v : Nat) : Nat → Type where
  | empty : Circuit v 0
  | snoc : Circuit v n → Gate v n → Circuit v (n + 1)

def Circuit.eval (a : Assignment v) : Circuit v n → Fin n → Bool
  | .empty => Fin.elim0
  | .snoc prior g => Fin.lastCases (g.eval a (prior.eval a)) (prior.eval a)

def Circuit.certified : Circuit v n → (Fin n → Tree v) → Prop
  | .empty, _ => True
  | .snoc prior g, roots =>
      prior.certified (fun i => roots i.castSucc) ∧
      OrderedFrom 0 (roots (Fin.last _)) ∧
      g.checked (fun i => roots i.castSucc) (roots (Fin.last _))

theorem Circuit.certified_sound {c : Circuit v n} {roots : Fin n → Tree v}
    (h : c.certified roots) (a : Assignment v) (i : Fin n) :
    (roots i).eval a = c.eval a i := by
  induction c with
  | empty => exact Fin.elim0 i
  | @snoc n prior g ih =>
    rcases h with ⟨hprior, _, hgate⟩
    refine Fin.lastCases ?_ (fun j => ?_) i
    · simp only [Circuit.eval, Fin.lastCases_last]
      rw [Gate.checked_sound hgate a]
      cases g <;> simp only [Gate.eval] <;> try rfl
      all_goals rw [ih hprior]
      all_goals try rw [ih hprior]
    · simpa only [Circuit.eval, Fin.lastCases_castSucc] using ih hprior j

-- The designated gate has a literal false root, so it is false universally.
theorem Circuit.false_root {c : Circuit v n} {roots : Fin n → Tree v}
    (h : c.certified roots) (d : Fin n) (hf : roots d = .leaf false) :
    ∀ a : Assignment v, c.eval a d = false := by
  intro a
  rw [← certified_sound h a d, hf]
  rfl

-- For any two earlier Boolean outputs, certify their appended XOR as false.
-- This yields equality on every assignment, not just sampled assignments.
theorem Circuit.equivalent {c : Circuit v n} (x y : Fin n)
    {roots : Fin (n + 1) → Tree v}
    (h : (c.snoc (.xor x y)).certified roots)
    (hf : roots (Fin.last n) = .leaf false) :
    ∀ a : Assignment v, c.eval a x = c.eval a y := by
  intro a
  have hd := Circuit.false_root h (Fin.last n) hf a
  simp only [Circuit.eval, Fin.lastCases_last, Gate.eval, Op.eval] at hd
  cases hx : c.eval a x <;> cases hy : c.eval a y <;> simp_all

-- Separate Boolean word semantics, independent of the scalar translator.
-- 'wordDisagreement' is an OR of corresponding XORs, with empty OR false.
def wordDisagreement : {w : Nat} → (Fin w → Bool) → (Fin w → Bool) → Bool
  | 0, _, _ => false
  | w + 1, x, y =>
    (wordDisagreement (fun i : Fin w => x i.castSucc) (fun i => y i.castSucc)) ||
      Bool.xor (x (Fin.last w)) (y (Fin.last w))

theorem wordDisagreement_false {w : Nat} (x y : Fin w → Bool) :
    wordDisagreement x y = false ↔ ∀ i, x i = y i := by
  induction w with
  | zero =>
    constructor
    · intro _ i; exact Fin.elim0 i
    · intro _; rfl
  | succ w ih =>
    have hx : Bool.xor (x (Fin.last w)) (y (Fin.last w)) = false ↔
        x (Fin.last w) = y (Fin.last w) := by
      cases x (Fin.last w) <;> cases y (Fin.last w) <;> decide
    simp only [wordDisagreement, Bool.or_eq_false_iff, ih, hx]
    constructor
    · intro ⟨hprior, hlast⟩ i
      exact Fin.lastCases hlast hprior i
    · intro h
      exact ⟨fun i => h i.castSucc, h (Fin.last w)⟩

-- Conditional connection: if the circuit's designated disagreement really
-- denotes the OR of bitwise XORs, positive evidence proves bit equality.
-- The hypothesis here is NOT derived from the scalar circuit builder.
theorem Circuit.word_equivalent {c : Circuit v n} {roots : Fin n → Tree v}
    (h : c.certified roots) (d : Fin n) (hf : roots d = .leaf false)
    {w : Nat} (actual expected : Assignment v → Fin w → Bool)
    (denotes : ∀ a, c.eval a d = wordDisagreement (actual a) (expected a)) :
    ∀ a i, actual a i = expected a i := by
  intro a
  apply (wordDisagreement_false (actual a) (expected a)).mp
  rw [← denotes a]
  exact c.false_root h d hf a

-- Exact arithmetic identity for the primitive full-adder truth function.
-- This proves one binary digit relation, not a word-level adder or a
-- correspondence to gates emitted by the Rust circuit builder.
theorem fullAdder_digit (a b carry : Bool) :
    a.toNat + b.toNat + carry.toNat =
      (Bool.xor (Bool.xor a b) carry).toNat +
        2 * (Bool.xor (a && b) (Bool.xor a b && carry)).toNat := by
  cases a <;> cases b <;> cases carry <;> decide

-- Abstract ring-normalization semantics: atom IDs have a shared interpretation,
-- including opaque Int nodes. BitVec w arithmetic is modulo 2^w.
namespace ModularPolynomial

abbrev Monomial := List Nat
abbrev Polynomial (w : Nat) := List (Monomial × BitVec w)

def monomialEval (a : Nat → BitVec w) : Monomial → BitVec w
  | [] => 1#w
  | i :: rest => a i * monomialEval a rest

def eval (a : Nat → BitVec w) : Polynomial w → BitVec w
  | [] => 0#w
  | (m, c) :: rest => c * monomialEval a m + eval a rest

theorem monomialEval_append (a : Nat → BitVec w) (x y : Monomial) :
    monomialEval a (x ++ y) = monomialEval a x * monomialEval a y := by
  induction x with
  | nil => simp [monomialEval]
  | cons i rest ih => simp [monomialEval, ih, BitVec.mul_assoc]

theorem monomialEval_perm (a : Nat → BitVec w) {x y : Monomial}
    (h : List.Perm x y) : monomialEval a x = monomialEval a y := by
  induction h with
  | nil => rfl
  | cons _ _ ih => simp [monomialEval, ih]
  | swap i j rest =>
    simp only [monomialEval, ← BitVec.mul_assoc]
    rw [BitVec.mul_comm (a i) (a j)]
  | trans _ _ ih₁ ih₂ => exact ih₁.trans ih₂

-- Ordered insertion, combining coefficients for identical factor lists.
-- Drop zero coefficients, including those that wrap to zero.
def nonzeroCons (m : Monomial) (c : BitVec w) (p : Polynomial w) : Polynomial w :=
  if c = 0#w then p else (m, c) :: p

theorem eval_nonzeroCons (a : Nat → BitVec w) (m : Monomial) (c : BitVec w)
    (p : Polynomial w) :
    eval a (nonzeroCons m c p) = c * monomialEval a m + eval a p := by
  by_cases h : c = 0#w <;> simp [nonzeroCons, h, eval]

def insertTerm (m : Monomial) (c : BitVec w) : Polynomial w → Polynomial w
  | [] => nonzeroCons m c []
  | (n, d) :: rest =>
    if m = n then nonzeroCons n (c + d) rest
    else if m < n then nonzeroCons m c ((n, d) :: rest)
    else (n, d) :: insertTerm m c rest

theorem eval_insertTerm (a : Nat → BitVec w) (m : Monomial) (c : BitVec w)
    (p : Polynomial w) :
    eval a (insertTerm m c p) = c * monomialEval a m + eval a p := by
  induction p with
  | nil => exact eval_nonzeroCons a m c []
  | cons t rest ih =>
    rcases t with ⟨n, d⟩
    by_cases h : m = n
    · subst n
      simp [insertTerm, eval_nonzeroCons, eval, BitVec.add_mul, BitVec.add_assoc]
    · by_cases lt : m < n
      · simp [insertTerm, h, lt, eval_nonzeroCons]
      · simp only [insertTerm, ite_eq_right h, ite_eq_right lt, eval, ih, ← BitVec.add_assoc]
        rw [BitVec.add_comm (d * monomialEval a n) (c * monomialEval a m)]

def collect : Polynomial w → Polynomial w
  | [] => []
  | (m, c) :: rest => insertTerm m c (collect rest)

theorem eval_collect (a : Nat → BitVec w) (p : Polynomial w) :
    eval a (collect p) = eval a p := by
  induction p with
  | nil => rfl
  | cons t rest ih =>
    rcases t with ⟨m, c⟩
    simp [collect, eval_insertTerm, ih, eval]

theorem eval_append (a : Nat → BitVec w) (p q : Polynomial w) :
    eval a (p ++ q) = eval a p + eval a q := by
  induction p with
  | nil => simp [eval]
  | cons t rest ih =>
    rcases t with ⟨m, c⟩
    simp [eval, ih, BitVec.add_assoc]

def add (p q : Polynomial w) : Polynomial w := collect (p ++ q)

theorem eval_add (a : Nat → BitVec w) (p q : Polynomial w) :
    eval a (add p q) = eval a p + eval a q := by
  rw [add, eval_collect, eval_append]

-- Sorting concatenated factors preserves all multiplicities.
def row (m : Monomial) (c : BitVec w) : Polynomial w → Polynomial w
  | [] => []
  | (n, d) :: rest =>
    ((m ++ n).mergeSort (fun i j => i ≤ j), c * d) :: row m c rest

theorem eval_row (a : Nat → BitVec w) (m : Monomial) (c : BitVec w)
    (p : Polynomial w) :
    eval a (row m c p) = (c * monomialEval a m) * eval a p := by
  induction p with
  | nil => simp [row, eval]
  | cons t rest ih =>
    rcases t with ⟨n, d⟩
    simp only [row, eval, ih, BitVec.mul_add]
    rw [monomialEval_perm a (List.mergeSort_perm _ _), monomialEval_append]
    simp only [← BitVec.mul_assoc]
    rw [BitVec.mul_assoc c d (monomialEval a m),
      BitVec.mul_comm d (monomialEval a m), ← BitVec.mul_assoc]

def mul (p q : Polynomial w) : Polynomial w :=
  match p with
  | [] => []
  | (m, c) :: rest => add (row m c q) (mul rest q)

theorem eval_mul (a : Nat → BitVec w) (p q : Polynomial w) :
    eval a (mul p q) = eval a p * eval a q := by
  induction p with
  | nil => simp [mul, eval]
  | cons t rest ih =>
    rcases t with ⟨m, c⟩
    simp [mul, eval_add, eval_row, ih, eval, BitVec.add_mul]

def neg (p : Polynomial w) : Polynomial w := mul [([], -1#w)] p

theorem eval_neg (a : Nat → BitVec w) (p : Polynomial w) :
    eval a (neg p) = -eval a p := by
  simp [neg, eval_mul, eval, monomialEval]

def sub (p q : Polynomial w) : Polynomial w := add p (neg q)

theorem eval_sub (a : Nat → BitVec w) (p q : Polynomial w) :
    eval a (sub p q) = eval a p - eval a q := by
  rw [sub, eval_add, eval_neg, BitVec.sub_eq_add_neg]

-- An independent arithmetic expression semantics. Distinct opaque nodes
-- and inputs must use the same collision-free atom namespace on both sides.
inductive Expr (w : Nat) where
  | literal : BitVec w → Expr w
  | atom : Nat → Expr w
  | add : Expr w → Expr w → Expr w
  | sub : Expr w → Expr w → Expr w
  | mul : Expr w → Expr w → Expr w

def Expr.eval (a : Nat → BitVec w) : Expr w → BitVec w
  | .literal c => c
  | .atom i => a i
  | .add x y => x.eval a + y.eval a
  | .sub x y => x.eval a - y.eval a
  | .mul x y => x.eval a * y.eval a

-- This guard bounds accepted candidates, not the cost of constructing them.
-- The external allow flag can also decline any normalization attempt.
def bounded (allow : Bool) (terms degree : Nat) (p : Polynomial w) :
    Option (Polynomial w) :=
  if allow && decide (p.length ≤ terms) &&
      p.all (fun t => decide (t.1.length ≤ degree)) then some p else none

theorem bounded_sound (allow : Bool) (terms degree : Nat) {p k : Polynomial w}
    (h : bounded allow terms degree p = some k) : p = k := by
  unfold bounded at h
  split at h
  · exact Option.some.inj h
  · contradiction

-- Successful child keys are required; a refusal propagates, never becoming
-- a zero polynomial. The flag abstracts additional budget refusals.
def Expr.key (allow : Expr w → Bool) (terms degree : Nat) (e : Expr w) :
    Option (Polynomial w) :=
  let accept := bounded (allow e) terms degree
  match e with
  | .literal c => accept (nonzeroCons [] c [])
  | .atom i => accept (nonzeroCons [i] 1#w [])
  | .add x y => do
    let p ← x.key allow terms degree
    let q ← y.key allow terms degree
    accept (ModularPolynomial.add p q)
  | .sub x y => do
    let p ← x.key allow terms degree
    let q ← y.key allow terms degree
    accept (ModularPolynomial.sub p q)
  | .mul x y => do
    let p ← x.key allow terms degree
    let q ← y.key allow terms degree
    accept (ModularPolynomial.mul p q)

theorem Expr.key_sound (allow : Expr w → Bool) (terms degree : Nat)
    (a : Nat → BitVec w) (e : Expr w) (k : Polynomial w)
    (h : e.key allow terms degree = some k) : ModularPolynomial.eval a k = e.eval a := by
  induction e generalizing k with
  | literal c =>
    have hk := bounded_sound _ _ _ h
    rw [← hk]
    simp [Expr.eval, eval_nonzeroCons, ModularPolynomial.eval, monomialEval]
  | atom i =>
    have hk := bounded_sound _ _ _ h
    rw [← hk]
    simp [Expr.eval, eval_nonzeroCons, ModularPolynomial.eval, monomialEval]
  | add x y ihx ihy =>
    cases hx : x.key allow terms degree with
    | none => simp [Expr.key, hx] at h
    | some p =>
      cases hy : y.key allow terms degree with
      | none => simp [Expr.key, hx, hy] at h
      | some q =>
        simp [Expr.key, hx, hy] at h
        rw [← bounded_sound _ _ _ h, eval_add, ihx p hx, ihy q hy]
        rfl
  | sub x y ihx ihy =>
    cases hx : x.key allow terms degree with
    | none => simp [Expr.key, hx] at h
    | some p =>
      cases hy : y.key allow terms degree with
      | none => simp [Expr.key, hx, hy] at h
      | some q =>
        simp [Expr.key, hx, hy] at h
        rw [← bounded_sound _ _ _ h, eval_sub, ihx p hx, ihy q hy]
        rfl
  | mul x y ihx ihy =>
    cases hx : x.key allow terms degree with
    | none => simp [Expr.key, hx] at h
    | some p =>
      cases hy : y.key allow terms degree with
      | none => simp [Expr.key, hx, hy] at h
      | some q =>
        simp [Expr.key, hx, hy] at h
        rw [← bounded_sound _ _ _ h, eval_mul, ihx p hx, ihy q hy]
        rfl

-- Sharing requires two successful, exactly equal keys, not two refusals.
-- The choices of budget refusal can even differ between attempts.
theorem Expr.share_sound {x y : Expr w} {k : Polynomial w}
    {allowX allowY : Expr w → Bool} {terms degree : Nat}
    (hx : x.key allowX terms degree = some k)
    (hy : y.key allowY terms degree = some k) :
    ∀ a : Nat → BitVec w, x.eval a = y.eval a := by
  intro a
  exact (x.key_sound allowX terms degree a k hx).symm.trans
    (y.key_sound allowY terms degree a k hy)

-- When there is no key, interpret the ordinary expression instead. This is
-- an abstract fallback, not a proof that an actual circuit is that expression.
def Expr.evalWithKey (allow : Expr w → Bool) (terms degree : Nat)
    (a : Nat → BitVec w) (e : Expr w) : BitVec w :=
  match e.key allow terms degree with
  | none => e.eval a
  | some k => ModularPolynomial.eval a k

theorem Expr.fallback_sound (allow : Expr w → Bool) (terms degree : Nat)
    (a : Nat → BitVec w) (e : Expr w) :
    e.evalWithKey allow terms degree a = e.eval a := by
  unfold Expr.evalWithKey
  split
  · rfl
  · rename_i k h
    exact e.key_sound allow terms degree a k h

end ModularPolynomial

-- Scalar profile V3: the low two wires are zero, and higher wires copy
-- source bit i-2. This proves the word identity for every width, including 64.
theorem negativeThree_shift_bits (x : BitVec w) (i : Nat) (h : i < w) :
    (x <<< (2 : Nat)).getLsbD i = (!decide (i < 2) && x.getLsbD (i - 2)) := by
  rw [BitVec.getLsbD_shiftLeft]
  simp only [h, decide_true, Bool.true_and]

theorem negativeThree_mul (x : BitVec w) :
    x - (x <<< (2 : Nat)) = x * -(3#w) := by
  have hfour : (4#w : BitVec w) = 3#w + 1#w :=
    (BitVec.ofNat_add_ofNat 3 1).symm
  have hneg : (1#w : BitVec w) - 4#w = -(3#w) := by
    have hsub : (4#w : BitVec w) - 1#w = 3#w := by
      rw [hfour, BitVec.add_sub_cancel]
    rw [← hsub, BitVec.neg_sub, BitVec.add_comm, ← BitVec.sub_eq_add_neg]
  rw [BitVec.shiftLeft_eq_mul_twoPow]
  have hpow : BitVec.twoPow w 2 = 4#w := by
    apply BitVec.eq_of_toNat_eq
    simp [BitVec.toNat_twoPow]
  rw [hpow, ← hneg, BitVec.mul_sub, BitVec.mul_one]


#print axioms cofactor_ordered
#print axioms Shannon.sound
#print axioms Gate.checked_sound
#print axioms Circuit.certified_sound
#print axioms Circuit.false_root
#print axioms Circuit.equivalent
#print axioms wordDisagreement_false
#print axioms Circuit.word_equivalent
#print axioms fullAdder_digit
#print axioms negativeThree_shift_bits
#print axioms negativeThree_mul
#print axioms ModularPolynomial.eval_insertTerm
#print axioms ModularPolynomial.eval_add
#print axioms ModularPolynomial.eval_mul
#print axioms ModularPolynomial.eval_sub
#print axioms ModularPolynomial.Expr.key_sound
#print axioms ModularPolynomial.Expr.share_sound
#print axioms ModularPolynomial.Expr.fallback_sound

end ScalarEvidence
