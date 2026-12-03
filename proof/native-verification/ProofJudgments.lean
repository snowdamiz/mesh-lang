/-
  Abstract soundness of the M2 logical, scalar and Boolean-case proof rules.
  See docs/native-verification/proof-formal-assurance.md for the scope.
  Intrinsic syntax uses newest-first de Bruijn indices, not Rust's levels.
-/
set_option warningAsError true

namespace MeshProof

inductive Ty where
  | bool | int | nat | string

abbrev Ty.denote : Ty → Type
  | .bool => Bool
  | .int => Int64
  | .nat => Nat
  | .string => String

abbrev Ctx := List Ty

inductive Var : Ctx → Ty → Type where
  | zero : Var (s :: Γ) s
  | succ : Var Γ s → Var (t :: Γ) s

-- The indices rule out Nat operators and mixed operand sorts.
inductive Unary : Ty → Ty → Type where
  | neg : Unary .int .int
  | not : Unary .bool .bool

inductive Binary : Ty → Ty → Type where
  | add : Binary .int .int
  | sub : Binary .int .int
  | mul : Binary .int .int
  | lt : Binary .int .bool
  | gt : Binary .int .bool
  | le : Binary .int .bool
  | ge : Binary .int .bool
  | intEq : Binary .int .bool
  | intNe : Binary .int .bool
  | boolEq : Binary .bool .bool
  | boolNe : Binary .bool .bool
  | and : Binary .bool .bool
  | or : Binary .bool .bool

def Unary.eval : Unary a b → a.denote → b.denote
  | .neg, x => -(x : Int64)
  | .not, x => !x

def Binary.eval : Binary a b → a.denote → a.denote → b.denote
  | .add, x, y => (x : Int64) + y
  | .sub, x, y => (x : Int64) - y
  | .mul, x, y => (x : Int64) * y
  | .lt, x, y => decide ((x : Int64) < y)
  | .gt, x, y => decide ((y : Int64) < x)
  | .le, x, y => decide ((x : Int64) ≤ y)
  | .ge, x, y => decide ((y : Int64) ≤ x)
  | .intEq, x, y => decide ((x : Int64) = y)
  | .intNe, x, y => decide ((x : Int64) ≠ y)
  | .boolEq, x, y => decide ((x : Bool) = y)
  | .boolNe, x, y => decide ((x : Bool) ≠ y)
  | .and, x, y => x && y
  | .or, x, y => x || y

-- State the arithmetic contract independently of the fixed-width
-- operation notation: bmod is centered (signed) reduction modulo 2^64.
theorem intNeg_wrap (x : Int64) :
    (Unary.neg.eval x).toInt = (-x.toInt).bmod (2 ^ 64) :=
  Int64.toInt_neg x

theorem intAdd_wrap (x y : Int64) :
    (Binary.add.eval x y).toInt = (x.toInt + y.toInt).bmod (2 ^ 64) :=
  Int64.toInt_add x y

theorem intSub_wrap (x y : Int64) :
    (Binary.sub.eval x y).toInt = (x.toInt - y.toInt).bmod (2 ^ 64) :=
  Int64.toInt_sub x y

theorem intMul_wrap (x y : Int64) :
    (Binary.mul.eval x y).toInt = (x.toInt * y.toInt).bmod (2 ^ 64) :=
  Int64.toInt_mul x y

theorem intLt_signed (x y : Int64) :
    Binary.lt.eval x y = true ↔ x.toInt < y.toInt := by
  rw [Binary.eval, decide_eq_true_eq, Int64.lt_iff_toInt_lt]

theorem intGt_signed (x y : Int64) :
    Binary.gt.eval x y = true ↔ y.toInt < x.toInt :=
  intLt_signed y x

theorem intLe_signed (x y : Int64) :
    Binary.le.eval x y = true ↔ x.toInt ≤ y.toInt := by
  rw [Binary.eval, decide_eq_true_eq, Int64.le_iff_toInt_le]

theorem intGe_signed (x y : Int64) :
    Binary.ge.eval x y = true ↔ y.toInt ≤ x.toInt :=
  intLe_signed y x

inductive Term : Ctx → Ty → Type where
  | boolean : Bool → Term Γ .bool
  | integer : Int64 → Term Γ .int
  | natural : UInt64 → Term Γ .nat
  | stringLiteral : String → Term Γ .string
  | var : Var Γ s → Term Γ s
  | cond : Term Γ .bool → Term Γ s → Term Γ s → Term Γ s
  | unary : Unary a b → Term Γ a → Term Γ b
  | binary : Binary a b → Term Γ a → Term Γ a → Term Γ b

inductive Formula : Ctx → Type where
  | top : Formula Γ
  | bot : Formula Γ
  | equal : Term Γ s → Term Γ s → Formula Γ
  | all (s : Ty) : Formula (s :: Γ) → Formula Γ
  | ex (s : Ty) : Formula (s :: Γ) → Formula Γ
  | imp : Formula Γ → Formula Γ → Formula Γ
  | conj : Formula Γ → Formula Γ → Formula Γ
  | disj : Formula Γ → Formula Γ → Formula Γ

abbrev Env (Γ : Ctx) := ∀ {s}, Var Γ s → s.denote

def Env.extend (ρ : Env Γ) (x : s.denote) : Env (s :: Γ)
  | _, .zero => x
  | _, .succ v => ρ v

def Env.tail (ρ : Env (t :: Γ)) : Env Γ := fun v => ρ (.succ v)

def Env.empty : Env [] := fun v => nomatch v

def Term.eval (ρ : Env Γ) : Term Γ s → s.denote
  | .boolean b => b
  | .integer i => i
  | .natural n => n.toNat
  | .stringLiteral s => s
  | .var v => ρ v
  | .cond c a b => bif c.eval ρ then a.eval ρ else b.eval ρ
  | .unary op a => op.eval (a.eval ρ)
  | .binary op a b => op.eval (a.eval ρ) (b.eval ρ)

def Formula.eval (ρ : Env Γ) : Formula Γ → Prop
  | .top => True
  | .bot => False
  | .equal a b => a.eval ρ = b.eval ρ
  | .all _ p => ∀ x, p.eval (ρ.extend x)
  | .ex _ p => ∃ x, p.eval (ρ.extend x)
  | .imp p q => p.eval ρ → q.eval ρ
  | .conj p q => p.eval ρ ∧ q.eval ρ
  | .disj p q => p.eval ρ ∨ q.eval ρ

-- A type-preserving renaming, lifted under an additional binder.
abbrev Ren (Γ Ξ : Ctx) := ∀ {s}, Var Γ s → Var Ξ s

def Ren.lift (r : Ren Γ Ξ) : Ren (t :: Γ) (t :: Ξ)
  | _, .zero => .zero
  | _, .succ v => .succ (r v)

def Term.rename (r : Ren Γ Ξ) : Term Γ s → Term Ξ s
  | .boolean b => .boolean b
  | .integer i => .integer i
  | .natural n => .natural n
  | .stringLiteral s => .stringLiteral s
  | .var v => .var (r v)
  | .cond c a b => .cond (c.rename r) (a.rename r) (b.rename r)
  | .unary op a => .unary op (a.rename r)
  | .binary op a b => .binary op (a.rename r) (b.rename r)

def Formula.rename (r : Ren Γ Ξ) : Formula Γ → Formula Ξ
  | .top => .top
  | .bot => .bot
  | .equal a b => .equal (a.rename r) (b.rename r)
  | .all s p => .all s (p.rename r.lift)
  | .ex s p => .ex s (p.rename r.lift)
  | .imp p q => .imp (p.rename r) (q.rename r)
  | .conj p q => .conj (p.rename r) (q.rename r)
  | .disj p q => .disj (p.rename r) (q.rename r)

theorem Term.eval_rename (p : Term Γ s) (r : Ren Γ Ξ)
    (ρ : Env Γ) (η : Env Ξ) (h : ∀ {t} (v : Var Γ t), η (r v) = ρ v) :
    (p.rename r).eval η = p.eval ρ := by
  induction p with
  | boolean | integer | natural | stringLiteral => rfl
  | var v => exact h v
  | cond c a b ic ia ib =>
    change (bif (c.rename r).eval η then (a.rename r).eval η else (b.rename r).eval η) =
      (bif c.eval ρ then a.eval ρ else b.eval ρ)
    rw [ic r ρ h, ia r ρ h, ib r ρ h]
  | unary op a ia =>
    change op.eval ((a.rename r).eval η) = op.eval (a.eval ρ)
    rw [ia r ρ h]
  | binary op a b ia ib =>
    change op.eval ((a.rename r).eval η) ((b.rename r).eval η) = op.eval (a.eval ρ) (b.eval ρ)
    rw [ia r ρ h, ib r ρ h]

theorem Ren.lift_preserves (r : Ren Γ Ξ) (ρ : Env Γ) (η : Env Ξ)
    (h : ∀ {s} (v : Var Γ s), η (r v) = ρ v) (x : t.denote) :
    ∀ {s} (v : Var (t :: Γ) s),
      (η.extend x) (r.lift v) = (ρ.extend x) v := by
  intro s v
  cases v with
  | zero => rfl
  | succ v => exact h v

theorem Formula.eval_rename (p : Formula Γ) (r : Ren Γ Ξ)
    (ρ : Env Γ) (η : Env Ξ) (h : ∀ {t} (v : Var Γ t), η (r v) = ρ v) :
    (p.rename r).eval η ↔ p.eval ρ := by
  induction p generalizing Ξ with
  | top | bot => rfl
  | equal a b =>
    simp only [Formula.rename, Formula.eval, a.eval_rename r ρ η h,
      b.eval_rename r ρ η h]
  | all s p ih =>
    change (∀ x, (p.rename r.lift).eval (η.extend x)) ↔
      (∀ x, p.eval (ρ.extend x))
    exact forall_congr' fun x => ih r.lift (ρ.extend x) (η.extend x)
      (r.lift_preserves ρ η h x)
  | ex s p ih =>
    change (∃ x, (p.rename r.lift).eval (η.extend x)) ↔
      (∃ x, p.eval (ρ.extend x))
    exact exists_congr fun x => ih r.lift (ρ.extend x) (η.extend x)
      (r.lift_preserves ρ η h x)
  | imp p q ip iq =>
    exact imp_congr (ip r ρ η h) (iq r ρ η h)
  | conj p q ip iq =>
    exact and_congr (ip r ρ η h) (iq r ρ η h)
  | disj p q ip iq =>
    exact or_congr (ip r ρ η h) (iq r ρ η h)

def Term.weaken (p : Term Γ s) : Term (t :: Γ) s := p.rename Var.succ

def Formula.weaken (p : Formula Γ) : Formula (t :: Γ) := p.rename Var.succ

theorem Term.eval_weaken (p : Term Γ s) (ρ : Env Γ) (x : t.denote) :
    (p.weaken (t := t)).eval (ρ.extend x) = p.eval ρ :=
  p.eval_rename Var.succ ρ (ρ.extend x) (fun _ => rfl)

theorem Formula.eval_weaken (p : Formula Γ) (ρ : Env Γ) (x : t.denote) :
    (p.weaken (t := t)).eval (ρ.extend x) ↔ p.eval ρ :=
  p.eval_rename Var.succ ρ (ρ.extend x) (fun _ => rfl)

-- Simultaneous typed substitution. Lifting weakens every replacement
-- under the new binder and leaves that binder itself untouched.
abbrev Sub (Γ Ξ : Ctx) := ∀ {s}, Var Γ s → Term Ξ s

def Sub.lift (σ : Sub Γ Ξ) : Sub (t :: Γ) (t :: Ξ)
  | _, .zero => .var .zero
  | _, .succ v => (σ v).weaken

def Term.subst (σ : Sub Γ Ξ) : Term Γ s → Term Ξ s
  | .boolean b => .boolean b
  | .integer i => .integer i
  | .natural n => .natural n
  | .stringLiteral s => .stringLiteral s
  | .var v => σ v
  | .cond c a b => .cond (c.subst σ) (a.subst σ) (b.subst σ)
  | .unary op a => .unary op (a.subst σ)
  | .binary op a b => .binary op (a.subst σ) (b.subst σ)

def Formula.subst (σ : Sub Γ Ξ) : Formula Γ → Formula Ξ
  | .top => .top
  | .bot => .bot
  | .equal a b => .equal (a.subst σ) (b.subst σ)
  | .all s p => .all s (p.subst σ.lift)
  | .ex s p => .ex s (p.subst σ.lift)
  | .imp p q => .imp (p.subst σ) (q.subst σ)
  | .conj p q => .conj (p.subst σ) (q.subst σ)
  | .disj p q => .disj (p.subst σ) (q.subst σ)

theorem Term.eval_subst (p : Term Γ s) (σ : Sub Γ Ξ)
    (ρ : Env Γ) (η : Env Ξ) (h : ∀ {t} (v : Var Γ t), (σ v).eval η = ρ v) :
    (p.subst σ).eval η = p.eval ρ := by
  induction p with
  | boolean | integer | natural | stringLiteral => rfl
  | var v => exact h v
  | cond c a b ic ia ib =>
    change (bif (c.subst σ).eval η then (a.subst σ).eval η else (b.subst σ).eval η) =
      (bif c.eval ρ then a.eval ρ else b.eval ρ)
    rw [ic σ ρ h, ia σ ρ h, ib σ ρ h]
  | unary op a ia =>
    change op.eval ((a.subst σ).eval η) = op.eval (a.eval ρ)
    rw [ia σ ρ h]
  | binary op a b ia ib =>
    change op.eval ((a.subst σ).eval η) ((b.subst σ).eval η) = op.eval (a.eval ρ) (b.eval ρ)
    rw [ia σ ρ h, ib σ ρ h]

theorem Sub.lift_preserves (σ : Sub Γ Ξ) (ρ : Env Γ) (η : Env Ξ)
    (h : ∀ {s} (v : Var Γ s), (σ v).eval η = ρ v) (x : t.denote) :
    ∀ {s} (v : Var (t :: Γ) s),
      (σ.lift v).eval (η.extend x) = (ρ.extend x) v := by
  intro s v
  cases v with
  | zero => rfl
  | succ v => exact ((σ v).eval_weaken η x).trans (h v)

theorem Formula.eval_subst (p : Formula Γ) (σ : Sub Γ Ξ)
    (ρ : Env Γ) (η : Env Ξ) (h : ∀ {t} (v : Var Γ t), (σ v).eval η = ρ v) :
    (p.subst σ).eval η ↔ p.eval ρ := by
  induction p generalizing Ξ with
  | top | bot => rfl
  | equal a b =>
    simp only [Formula.subst, Formula.eval, a.eval_subst σ ρ η h,
      b.eval_subst σ ρ η h]
  | all s p ih =>
    change (∀ x, (p.subst σ.lift).eval (η.extend x)) ↔
      (∀ x, p.eval (ρ.extend x))
    exact forall_congr' fun x => ih σ.lift (ρ.extend x) (η.extend x)
      (σ.lift_preserves ρ η h x)
  | ex s p ih =>
    change (∃ x, (p.subst σ.lift).eval (η.extend x)) ↔
      (∃ x, p.eval (ρ.extend x))
    exact exists_congr fun x => ih σ.lift (ρ.extend x) (η.extend x)
      (σ.lift_preserves ρ η h x)
  | imp p q ip iq =>
    exact imp_congr (ip σ ρ η h) (iq σ ρ η h)
  | conj p q ip iq =>
    exact and_congr (ip σ ρ η h) (iq σ ρ η h)
  | disj p q ip iq =>
    exact or_congr (ip σ ρ η h) (iq σ ρ η h)

def Sub.single (w : Term Γ t) : Sub (t :: Γ) Γ
  | _, .zero => w
  | _, .succ v => .var v

def Formula.instantiate (p : Formula (t :: Γ)) (w : Term Γ t) : Formula Γ :=
  p.subst (Sub.single w)

theorem Formula.eval_instantiate (p : Formula (t :: Γ)) (w : Term Γ t)
    (ρ : Env Γ) :
    (p.instantiate w).eval ρ ↔ p.eval (ρ.extend (w.eval ρ)) := by
  apply p.eval_subst (Sub.single w) (ρ.extend (w.eval ρ)) ρ
  intro s v
  cases v <;> rfl

-- Conversion is syntactic after recursively folding literal conditions and scalar operations.
-- It is not an arbitrary logical or semantic equivalence rule.
def Term.foldCond (c : Term Γ .bool) (a b : Term Γ s) : Term Γ s :=
  match c with
  | .boolean true => a
  | .boolean false => b
  | c => .cond c a b

theorem Term.eval_foldCond (c : Term Γ .bool) (a b : Term Γ s) (ρ : Env Γ) :
    (foldCond c a b).eval ρ = (.cond c a b : Term Γ s).eval ρ := by
  cases c with
  | boolean v => cases v <;> rfl
  | var | cond | unary | binary => rfl

-- Only literal nodes are candidates for scalar reduction.
def Term.literalValue : Term Γ s → Option s.denote
  | .boolean b => some b
  | .integer i => some i
  | .natural n => some n.toNat
  | .stringLiteral s => some s
  | _ => none

theorem Term.eval_of_literalValue (t : Term Γ s) (ρ : Env Γ)
    {x : s.denote} (h : t.literalValue = some x) : t.eval ρ = x := by
  cases t <;> simp_all [literalValue, eval] <;> exact Option.some.inj h

-- These quotation functions are total because every scalar operator
-- has a Bool or Int result, never an unbounded Nat result.
def Unary.quote (op : Unary a b) : b.denote → Term Γ b :=
  match op with
  | .neg => .integer
  | .not => .boolean

def Binary.quote (op : Binary a b) : b.denote → Term Γ b :=
  match op with
  | .add | .sub | .mul => .integer
  | .lt | .gt | .le | .ge | .intEq | .intNe | .boolEq | .boolNe | .and | .or => .boolean

theorem Unary.eval_quote (op : Unary a b) (x : b.denote) (ρ : Env Γ) :
    (op.quote x).eval ρ = x := by
  cases op <;> rfl

theorem Binary.eval_quote (op : Binary a b) (x : b.denote) (ρ : Env Γ) :
    (op.quote x).eval ρ = x := by
  cases op <;> rfl

def Term.foldUnary (op : Unary a b) (t : Term Γ a) : Term Γ b :=
  match t.literalValue with
  | some x => op.quote (op.eval x)
  | none => .unary op t

def Term.foldBinary (op : Binary a b) (t u : Term Γ a) : Term Γ b :=
  match t.literalValue, u.literalValue with
  | some x, some y => op.quote (op.eval x y)
  | _, _ => .binary op t u

theorem Term.eval_foldUnary (op : Unary a b) (t : Term Γ a) (ρ : Env Γ) :
    (foldUnary op t).eval ρ = (.unary op t : Term Γ b).eval ρ := by
  cases h : t.literalValue with
  | none => simp [foldUnary, h]
  | some x => simp [foldUnary, h, Unary.eval_quote, eval, t.eval_of_literalValue ρ h]

theorem Term.eval_foldBinary (op : Binary a b) (t u : Term Γ a) (ρ : Env Γ) :
    (foldBinary op t u).eval ρ = (.binary op t u : Term Γ b).eval ρ := by
  cases ht : t.literalValue <;> cases hu : u.literalValue <;>
    simp [foldBinary, Binary.eval_quote, eval, eval_of_literalValue, *]

def Term.normalize : Term Γ s → Term Γ s
  | .cond c a b => foldCond c.normalize a.normalize b.normalize
  | .unary op a => foldUnary op a.normalize
  | .binary op a b => foldBinary op a.normalize b.normalize
  | t => t

theorem Term.eval_normalize (p : Term Γ s) (ρ : Env Γ) :
    p.normalize.eval ρ = p.eval ρ := by
  induction p with
  | boolean | integer | natural | stringLiteral | var => rfl
  | cond c a b ic ia ib =>
    simp only [Term.normalize, eval_foldCond, Term.eval, ic, ia, ib]
  | unary op a ia =>
    simp only [Term.normalize, eval_foldUnary, Term.eval, ia]
  | binary op a b ia ib =>
    simp only [Term.normalize, eval_foldBinary, Term.eval, ia, ib]

def Formula.normalize : Formula Γ → Formula Γ
  | .top => .top
  | .bot => .bot
  | .equal a b => .equal a.normalize b.normalize
  | .all s p => .all s p.normalize
  | .ex s p => .ex s p.normalize
  | .imp p q => .imp p.normalize q.normalize
  | .conj p q => .conj p.normalize q.normalize
  | .disj p q => .disj p.normalize q.normalize

theorem Formula.eval_normalize (p : Formula Γ) (ρ : Env Γ) :
    p.normalize.eval ρ ↔ p.eval ρ := by
  induction p with
  | top | bot => rfl
  | equal a b =>
    simp only [Formula.normalize, Formula.eval, a.eval_normalize, b.eval_normalize]
  | all s p ih => exact forall_congr' fun x => ih (ρ.extend x)
  | ex s p ih => exact exists_congr fun x => ih (ρ.extend x)
  | imp p q ip iq => exact imp_congr (ip ρ) (iq ρ)
  | conj p q ip iq => exact and_congr (ip ρ) (iq ρ)
  | disj p q ip iq => exact or_congr (ip ρ) (iq ρ)

theorem Formula.eval_conversion {p q : Formula Γ} (ρ : Env Γ)
    (h : p.normalize = q.normalize) : p.eval ρ ↔ q.eval ρ :=
  (p.eval_normalize ρ).symm.trans (h ▸ q.eval_normalize ρ)

-- A witness identifies an arbitrary Bool binder AND the context obtained
-- by deleting it. "there" retains a newer binder of any sort.
inductive BoolSlot : Ctx → Ctx → Type where
  | here : BoolSlot (.bool :: Γ) Γ
  | there : BoolSlot Γ Ξ → BoolSlot (t :: Γ) (t :: Ξ)

def BoolSlot.value : BoolSlot Γ Ξ → Env Γ → Bool
  | .here, ρ => ρ .zero
  | .there slot, ρ => slot.value ρ.tail

def BoolSlot.restrict : BoolSlot Γ Ξ → Env Γ → Env Ξ
  | .here, ρ => ρ.tail
  | .there slot, ρ => Env.extend (slot.restrict ρ.tail) (ρ .zero)

-- Remove the chosen binder, replace it by the branch literal, and
-- retain the other variables with their adjusted typed indices.
def BoolSlot.sub : BoolSlot Γ Ξ → Bool → Sub Γ Ξ
  | .here, b => Sub.single (.boolean b)
  | .there slot, b => Sub.lift (slot.sub b)

theorem BoolSlot.sub_preserves (slot : BoolSlot Γ Ξ) (ρ : Env Γ) :
    ∀ {s} (v : Var Γ s),
      (slot.sub (slot.value ρ) v).eval (slot.restrict ρ) = ρ v := by
  induction slot with
  | here =>
    intro s v
    cases v <;> rfl
  | there slot ih =>
    intro s v
    cases v with
    | zero => rfl
    | succ v =>
      exact ((slot.sub (slot.value ρ.tail) v).eval_weaken
        (slot.restrict ρ.tail) (ρ .zero)).trans (ih ρ.tail v)

def Formula.specialize (p : Formula Γ) (slot : BoolSlot Γ Ξ) (b : Bool) :
    Formula Ξ := (p.subst (slot.sub b)).normalize

theorem Formula.eval_specialize (p : Formula Γ) (slot : BoolSlot Γ Ξ)
    (ρ : Env Γ) :
    (p.specialize slot (slot.value ρ)).eval (slot.restrict ρ) ↔ p.eval ρ :=
  (Formula.eval_normalize _ _).trans
    (p.eval_subst (slot.sub (slot.value ρ)) ρ (slot.restrict ρ) (slot.sub_preserves ρ))

-- A premise formed before the new Bool binder does not acquire a
-- dependency on it by weakening. Even its own quantified variables
-- remain protected when that Bool is removed again.
theorem Formula.eval_specialize_weaken (p : Formula Γ) (ρ : Env Γ) (b : Bool) :
    ((p.weaken (t := .bool)).specialize .here b).eval ρ ↔ p.eval ρ :=
  (Formula.eval_specialize (p.weaken (t := .bool)) .here (ρ.extend (s := .bool) b)).trans
    (p.eval_weaken (t := .bool) ρ b)

-- A closed proposition may be renamed into any context, without capturing
-- the recipient's variables. References in the Rust environment are
-- represented abstractly by a closed derivation, not by an unchecked fact.
def Ren.closed : Ren [] Γ := fun v => nomatch v

-- Definitions are already unfolded in the syntax. Inlining a closed
-- typed body is semantically independent of the recipient's environment.
def Term.inContext (t : Term [] s) : Term Γ s := t.rename Ren.closed

theorem Term.eval_inContext (t : Term [] s) (ρ : Env Γ) :
    (t.inContext (Γ := Γ)).eval ρ = t.eval Env.empty :=
  t.eval_rename Ren.closed Env.empty ρ (fun v => nomatch v)

def Formula.inContext (p : Formula []) : Formula Γ := p.rename Ren.closed

theorem Formula.eval_inContext (p : Formula []) (ρ : Env Γ) :
    (p.inContext (Γ := Γ)).eval ρ ↔ p.eval Env.empty :=
  p.eval_rename Ren.closed Env.empty ρ (fun v => nomatch v)

def weakenAssumptions (Δ : List (Formula Γ)) : List (Formula (s :: Γ)) :=
  Δ.map Formula.weaken

def Holds (Δ : List (Formula Γ)) (ρ : Env Γ) : Prop :=
  ∀ p, p ∈ Δ → p.eval ρ

theorem Holds.extend {Δ : List (Formula Γ)} {ρ : Env Γ} {p : Formula Γ}
    (h : Holds Δ ρ) (hp : p.eval ρ) : Holds (p :: Δ) ρ := by
  intro q hq
  rcases List.mem_cons.mp hq with he | hm
  · cases he
    exact hp
  · exact h q hm

theorem Holds.weaken {Δ : List (Formula Γ)} {ρ : Env Γ}
    (h : Holds Δ ρ) (x : s.denote) :
    Holds (weakenAssumptions (s := s) Δ) (ρ.extend x) := by
  intro q hq
  rcases List.mem_map.mp hq with ⟨p, hp, he⟩
  cases he
  exact (p.eval_weaken ρ x).2 (h p hp)

-- Assumptions are already weakened into the active context, so every
-- premise is specialized at the same slot, even premises introduced
-- before the binder existed. Substitution lifting protects their binders.
def specializeAssumptions (Δ : List (Formula Γ)) (slot : BoolSlot Γ Ξ)
    (b : Bool) : List (Formula Ξ) :=
  Δ.map (fun p => p.specialize slot b)

theorem Holds.specialize {Δ : List (Formula Γ)} {ρ : Env Γ}
    (h : Holds Δ ρ) (slot : BoolSlot Γ Ξ) :
    Holds (specializeAssumptions Δ slot (slot.value ρ)) (slot.restrict ρ) := by
  intro q hq
  rcases List.mem_map.mp hq with ⟨p, hp, he⟩
  cases he
  exact (p.eval_specialize slot ρ).2 (h p hp)

theorem Holds.empty (ρ : Env Γ) : Holds [] ρ := by
  intro p hp
  exact False.elim (List.not_mem_nil hp)

-- Derivation witnesses for the logical rules, indexed by well-formed
-- term context, assumption list and requested goal. No unchecked premises,
-- holes, or unrestricted conversion. Assumption membership abstracts the
-- numeric lookup; closed theorem reuse abstracts the checked reference.
inductive Derives : {Γ : Ctx} → List (Formula Γ) → Formula Γ → Prop where
  | truth : Derives Δ .top
  | refl {a b : Term Γ s} :
      a.normalize = b.normalize → Derives Δ (.equal a b)
  | assumption : p ∈ Δ → Derives Δ p
  | theoremRef {p : Formula []} :
      Derives [] p → Derives (Γ := Γ) Δ p.inContext
  | forallIntro {p : Formula (s :: Γ)} :
      Derives (weakenAssumptions Δ) p → Derives Δ (.all s p)
  | impliesIntro : Derives (p :: Δ) q → Derives Δ (.imp p q)
  | andIntro : Derives Δ p → Derives Δ q → Derives Δ (.conj p q)
  | orLeft : Derives Δ p → Derives Δ (.disj p q)
  | orRight : Derives Δ q → Derives Δ (.disj p q)
  | existsIntro {p : Formula (s :: Γ)} (w : Term Γ s) :
      Derives Δ (p.instantiate w) → Derives Δ (.ex s p)
  | apply : Derives Δ (.imp p q) → Derives Δ p → Derives Δ q
  | instantiate {p : Formula (s :: Γ)} (w : Term Γ s) :
      Derives Δ (.all s p) → Derives Δ (p.instantiate w)
  | andLeft : Derives Δ (.conj p q) → Derives Δ p
  | andRight : Derives Δ (.conj p q) → Derives Δ q
  | orElim : Derives Δ (.disj p q) → Derives (p :: Δ) r →
      Derives (q :: Δ) r → Derives Δ r
  | falseElim : Derives Δ .bot → Derives Δ p
  | transport {p : Formula (s :: Γ)} {a b : Term Γ s} :
      Derives Δ (.equal a b) → Derives Δ (p.instantiate a) →
      Derives Δ (p.instantiate b)
  | boolCases (slot : BoolSlot Γ Ξ) :
      Derives (specializeAssumptions Δ slot false) (p.specialize slot false) →
      Derives (specializeAssumptions Δ slot true) (p.specialize slot true) →
      Derives Δ p
  | convert : Derives Δ p → p.normalize = q.normalize → Derives Δ q

theorem Derives.sound {p : Formula Γ} {Δ : List (Formula Γ)}
    (d : Derives Δ p) : ∀ ρ : Env Γ, Holds Δ ρ → p.eval ρ := by
  induction d with
  | truth => exact fun _ _ => True.intro
  | refl h =>
    intro ρ _
    exact (Term.eval_normalize _ ρ).symm.trans
      ((congrArg (Term.eval ρ) h).trans (Term.eval_normalize _ ρ))
  | assumption hp =>
    exact fun ρ h => h _ hp
  | theoremRef _ ih =>
    intro ρ _
    exact (Formula.eval_inContext _ ρ).2 (ih Env.empty (Holds.empty _))
  | forallIntro _ ih =>
    intro ρ h x
    exact ih (ρ.extend x) (h.weaken x)
  | impliesIntro _ ih =>
    intro ρ h hp
    exact ih ρ (h.extend hp)
  | andIntro _ _ ip iq =>
    exact fun ρ h => ⟨ip ρ h, iq ρ h⟩
  | orLeft _ ih =>
    exact fun ρ h => Or.inl (ih ρ h)
  | orRight _ ih =>
    exact fun ρ h => Or.inr (ih ρ h)
  | existsIntro w _ ih =>
    intro ρ h
    exact ⟨w.eval ρ, (Formula.eval_instantiate _ w ρ).1 (ih ρ h)⟩
  | apply _ _ ip iq =>
    exact fun ρ h => ip ρ h (iq ρ h)
  | instantiate w _ ih =>
    intro ρ h
    exact (Formula.eval_instantiate _ w ρ).2 (ih ρ h (w.eval ρ))
  | andLeft _ ih =>
    exact fun ρ h => (ih ρ h).1
  | andRight _ ih =>
    exact fun ρ h => (ih ρ h).2
  | orElim _ _ _ id il ir =>
    intro ρ h
    rcases id ρ h with hp | hq
    · exact il ρ (h.extend hp)
    · exact ir ρ (h.extend hq)
  | falseElim _ ih =>
    exact fun ρ h => False.elim (ih ρ h)
  | @transport Γ Δ s p a b _ _ ie ip =>
    intro ρ h
    have he : a.eval ρ = b.eval ρ := ie ρ h
    have hs := (p.eval_instantiate a ρ).1 (ip ρ h)
    exact (p.eval_instantiate b ρ).2 (he ▸ hs)
  | @boolCases Γ Ξ Δ p slot _ _ ifalse itrue =>
    intro ρ h
    have hs := h.specialize slot
    have hp := Formula.eval_specialize p slot ρ
    cases hb : slot.value ρ
    · rw [hb] at hs hp
      exact hp.1 (ifalse (slot.restrict ρ) hs)
    · rw [hb] at hs hp
      exact hp.1 (itrue (slot.restrict ρ) hs)
  | convert _ he ih =>
    exact fun ρ h => (Formula.eval_conversion ρ he).1 (ih ρ h)

-- A closed derivation has no assumptions and therefore entails truth.
theorem closed_sound {p : Formula []} (d : Derives [] p) : p.eval Env.empty :=
  d.sound Env.empty (Holds.empty _)

theorem no_closed_false : ¬ Derives (Γ := []) [] .bot :=
  fun d => closed_sound d

-- The symbolic String carrier is exact Lean String, not a scalar word or
-- list surrogate. No Unary/Binary index admits String. The existing
-- quantified, substitution and equality rules apply unchanged.
def stringRefl : Formula [] :=
  .all .string (.equal (.var .zero) (.var .zero))

theorem stringRefl_derives : Derives [] stringRefl :=
  .forallIntro (.refl rfl)

theorem stringRefl_semantics : ∀ x : String, x = x :=
  closed_sound stringRefl_derives

-- Same exact scalar construction used by the closed String reference
-- renderer; the intrinsic term stores the String value, not its spelling.
def stringWitnessValue : String :=
  String.ofList [Char.ofNat 233, Char.ofNat 0]

def stringWitness : Formula [] :=
  .ex .string (.equal (.var .zero) (.stringLiteral stringWitnessValue))

theorem stringWitness_derives : Derives [] stringWitness :=
  .existsIntro (.stringLiteral stringWitnessValue) (.refl rfl)

def stringOuterWitness : Formula [] :=
  .all .string (.ex .string (.equal (.var .zero) (.var (.succ .zero))))

theorem stringOuterWitness_derives : Derives [] stringOuterWitness :=
  .forallIntro (.existsIntro (.var .zero) (.refl rfl))

def stringSymmetry : Formula [] :=
  .all .string (.all .string
    (.imp (.equal (.var (.succ .zero)) (.var .zero))
      (.equal (.var .zero) (.var (.succ .zero)))))

theorem stringSymmetry_derives : Derives [] stringSymmetry :=
  .forallIntro (.forallIntro (.impliesIntro
    (.transport
      (p := .equal (.var .zero) (.var (.succ (.succ .zero))))
      (a := .var (.succ .zero)) (b := .var .zero)
      (.assumption (List.Mem.head _)) (.refl rfl))))

theorem stringSymmetry_semantics : ∀ x y : String, x = y → y = x :=
  closed_sound stringSymmetry_derives

-- Explicit derivations exercise witness substitution and assumption
-- weakening under further binders (including binders inside assumptions).
def outerRefl : Formula [] :=
  .all .nat (.all .bool (.equal (.var (.succ .zero)) (.var (.succ .zero))))

theorem outerRefl_derives : Derives [] outerRefl :=
  .forallIntro (.forallIntro (.refl rfl))

def existsWitness : Formula [] :=
  .all .nat (.ex .nat (.equal (.var .zero) (.var (.succ .zero))))

theorem existsWitness_derives : Derives [] existsWitness :=
  .forallIntro (.existsIntro (.var .zero) (.refl rfl))

def nestedAssumption : Formula [] :=
  .all .nat
    (.imp (.all .bool (.equal (.var (.succ .zero)) (.var (.succ .zero))))
      (.all .int (.all .bool
        (.equal (.var (.succ (.succ .zero))) (.var (.succ (.succ .zero)))))))

theorem nestedAssumption_derives : Derives [] nestedAssumption :=
  .forallIntro (.impliesIntro (.forallIntro (.assumption (List.Mem.head _))))

-- Instantiate a closed theorem inside an open context with an open witness;
-- the witness is inserted underneath the theorem's remaining Bool binder.
theorem nestedInstantiation_derives : Derives [] outerRefl :=
  .forallIntro
    (.instantiate
      (p := .all .bool (.equal (.var (.succ .zero)) (.var (.succ .zero))))
      (.var .zero)
      (.theoremRef outerRefl_derives))

-- Transport x = y through the predicate z ↦ ∀ b : Bool, z = x.
def transportExample : Formula [] :=
  .all .nat (.all .nat
    (.imp (.equal (.var (.succ .zero)) (.var .zero))
      (.imp (.all .bool (.equal (.var (.succ (.succ .zero))) (.var (.succ (.succ .zero)))))
        (.all .bool (.equal (.var (.succ .zero)) (.var (.succ (.succ .zero))))))))

theorem transportExample_derives : Derives [] transportExample :=
  .forallIntro (.forallIntro (.impliesIntro (.impliesIntro
    (.transport
      (p := .all .bool
        (.equal (.var (.succ .zero)) (.var (.succ (.succ (.succ .zero))))))
      (a := .var (.succ .zero)) (b := .var .zero)
      (.assumption (List.Mem.tail _ (List.Mem.head _)))
      (.assumption (List.Mem.head _))))))

-- Split an older Bool while retaining the later Int parameter and
-- protecting the Nat binder nested inside the goal. The branches need
-- scalar normalization, then conditional normalization.
def boolSplitExample : Formula [] :=
  .all .bool (.all .int (.all .nat
    (.equal (.cond (.unary .not (.var (.succ (.succ .zero))))
      (.integer 0) (.var (.succ .zero)))
      (.cond (.var (.succ (.succ .zero))) (.var (.succ .zero)) (.integer 0)))))

theorem boolSplitExample_derives : Derives [] boolSplitExample :=
  .forallIntro (.forallIntro (.boolCases (.there .here)
    (.forallIntro (.refl rfl)) (.forallIntro (.refl rfl))))

-- The first premise predates the eliminated Bool binder and contains
-- its own nested Bool quantifier. The second premise depends on the
-- eliminated binder. Both remain usable, including after introducing a
-- new quantified binder inside the specialized branch.
def boolAssumptionExample : Formula [] :=
  .all .nat
    (.imp (.all .bool (.conj (.equal (.var (.succ .zero)) (.var (.succ .zero)))
      (.equal (.var .zero) (.var .zero))))
      (.all .bool (.all .int
        (.imp (.equal (.unary .not (.var (.succ .zero))) (.boolean true))
          (.conj
            (.all .bool (.conj (.equal (.var (.succ (.succ (.succ .zero))))
              (.var (.succ (.succ (.succ .zero)))))
              (.equal (.var .zero) (.var .zero))))
            (.all .bool (.equal (.unary .not (.var (.succ (.succ .zero))))
              (.boolean true))))))))

theorem boolAssumptionExample_derives : Derives [] boolAssumptionExample :=
  .forallIntro (.impliesIntro (.forallIntro (.forallIntro (.impliesIntro
    (.boolCases (.there .here)
      (.andIntro (.assumption (List.Mem.tail _ (List.Mem.head _)))
        (.forallIntro (.assumption (List.Mem.head _))))
      (.andIntro (.assumption (List.Mem.tail _ (List.Mem.head _)))
        (.forallIntro (.assumption (List.Mem.head _)))))))))

-- Concrete regression for folding across the signed overflow boundary.
def wrapExample : Formula [] :=
  .equal (.binary .lt
    (.binary .add (.integer Int64.maxValue) (.integer 1)) (.integer 0))
    (.boolean true)

theorem wrapExample_derives : Derives [] wrapExample := .refl rfl

#print axioms intNeg_wrap
#print axioms intAdd_wrap
#print axioms intSub_wrap
#print axioms intMul_wrap
#print axioms intLt_signed
#print axioms intGt_signed
#print axioms intLe_signed
#print axioms intGe_signed
#print axioms Term.eval_of_literalValue
#print axioms Unary.eval_quote
#print axioms Binary.eval_quote
#print axioms Term.eval_foldCond
#print axioms Term.eval_foldUnary
#print axioms Term.eval_foldBinary
#print axioms BoolSlot.sub_preserves
#print axioms Formula.eval_specialize
#print axioms Formula.eval_specialize_weaken
#print axioms Holds.specialize
#print axioms Holds.weaken
#print axioms boolSplitExample_derives
#print axioms boolAssumptionExample_derives
#print axioms wrapExample_derives
#print axioms Term.eval_rename
#print axioms Formula.eval_rename
#print axioms Ren.lift_preserves
#print axioms Term.eval_weaken
#print axioms Formula.eval_weaken
#print axioms Term.eval_subst
#print axioms Formula.eval_subst
#print axioms Sub.lift_preserves
#print axioms Formula.eval_instantiate
#print axioms Term.eval_normalize
#print axioms Formula.eval_normalize
#print axioms Formula.eval_conversion
#print axioms Term.eval_inContext
#print axioms Formula.eval_inContext
#print axioms Derives.sound
#print axioms closed_sound
#print axioms no_closed_false
#print axioms outerRefl_derives
#print axioms existsWitness_derives
#print axioms nestedAssumption_derives
#print axioms nestedInstantiation_derives
#print axioms transportExample_derives

end MeshProof
