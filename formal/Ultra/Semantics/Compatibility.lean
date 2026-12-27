/-!
# Evidence for type arguments

The input is a pair of resolved, canonical type expressions at a branch
join. `known` includes i64, nominal declarations and complete mutable
collection types. Applications represent immutable constructor arguments,
written left-associatively so any arity fits. Only an omitted argument can
supply `hole`. Conversion of an individual literal before construction and
the compiler's interning and representation choices are outside this proof.
-/
namespace Ultra.Semantics.Compatibility

inductive Evidence where
  | hole
  | known (key : Nat)
  | app (head argument : Evidence)
  deriving DecidableEq, Repr

open Evidence

/-- A refinement fills holes and retains all previous observations. -/
inductive Refines : Evidence → Evidence → Prop where
  | fill (e) : Refines hole e
  | fixed (id) : Refines (known id) (known id)
  | app {a b x y} : Refines a x → Refines b y → Refines (app a b) (app x y)

theorem Refines.refl (a : Evidence) : Refines a a := by
  induction a with
  | hole => exact .fill _
  | known id => exact .fixed _
  | app _ _ ih₁ ih₂ => exact .app ih₁ ih₂

/-- The two branches must supply compatible evidence at every position. -/
def merge : Evidence → Evidence → Option Evidence
  | hole, b => some b
  | a, hole => some a
  | known a, known b => if a = b then some (known a) else none
  | app a b, app x y => do
      let h ← merge a x
      let t ← merge b y
      pure (app h t)
  | _, _ => none

theorem merge_comm (a b : Evidence) : merge a b = merge b a := by
  induction a generalizing b with
  | hole => cases b <;> rfl
  | known id =>
    cases b with
    | known other =>
      by_cases h : id = other
      · rw [h]
      · simp [merge, h, Ne.symm h]
    | _ => rfl
  | app f x ih₁ ih₂ =>
    cases b with
    | app g y => simp only [merge, ih₁ g, ih₂ y]
    | _ => rfl

theorem merge_left {a b result} (ok : merge a b = some result) :
    Refines a result := by
  induction a generalizing b result with
  | hole => exact .fill _
  | known id =>
    cases b with
    | known other =>
      by_cases h : id = other
      · simp [merge, h] at ok
        rw [← ok, h]
        exact .fixed _
      · simp [merge, h] at ok
    | hole => simp [merge] at ok; rw [← ok]; exact .fixed _
    | app => simp [merge] at ok
  | app f x ih₁ ih₂ =>
    cases b with
    | hole => simp [merge] at ok; rw [← ok]; exact .refl _
    | known => simp [merge] at ok
    | app g y =>
      cases hf : merge f g <;> cases hx : merge x y <;> simp [merge, hf, hx] at ok
      rw [← ok]
      exact .app (ih₁ hf) (ih₂ hx)

theorem merge_sound {a b result} (ok : merge a b = some result) :
    Refines a result ∧ Refines b result :=
  ⟨merge_left ok, merge_left ((merge_comm b a).trans ok)⟩

/-- Any possible common type refines the computed one. In particular a
    failure to merge means there is no assignment to the missing arguments. -/
theorem merge_principal {a b common} (ha : Refines a common) (hb : Refines b common) :
    ∃ result, merge a b = some result ∧ Refines result common := by
  induction ha generalizing b with
  | fill => exact ⟨b, by simp [merge], hb⟩
  | fixed id => cases hb <;> exact ⟨known id, by simp [merge], .fixed _⟩
  | @app f x g y hf hx ih₁ ih₂ =>
    cases hb with
    | fill => exact ⟨app f x, by simp [merge], .app hf hx⟩
    | app hg hy =>
      obtain ⟨h, eh, rh⟩ := ih₁ hg
      obtain ⟨t, et, rt⟩ := ih₂ hy
      exact ⟨app h t, by simp [merge, eh, et], .app rh rt⟩

/-- No implicit narrowing of an already constructed payload (#188). -/
theorem fixed_payload {a b x y result}
    (ok : merge (app a (known x)) (app b (known y)) = some result) : x = y := by
  obtain ⟨ha, hb⟩ := merge_sound ok
  cases ha with
  | app _ hx =>
    cases hb with
    | app _ hy => cases hx; cases hy; rfl

/-- The inner type survives a join with an uninformative first arm (#187). -/
example (option text : Nat) :
    merge (app (known option) (app (known option) hole))
          (app (known option) (app (known option) (known text))) =
      some (app (known option) (app (known option) (known text))) := by
  simp [merge]

/-- The separate conversion step checks the source integer before putting
    it into a narrow field. Widths are in bits, independently of byte order. -/
def constantFits (signed : Bool) (width : Nat) (n : Int) : Bool :=
  if signed then decide (-(2 ^ (width - 1)) ≤ n ∧ n < 2 ^ (width - 1))
  else decide (0 ≤ n ∧ n < ↑(2 ^ width : Nat))

def narrow (signed : Bool) (width : Nat) (n : Int) : Int :=
  let bits := BitVec.ofInt width n
  if signed then bits.toInt else ↑bits.toNat

/-- The constant rule admits precisely the values unchanged by narrowing.
    This describes the reference conversion, independent of its spelling. -/
theorem constantFits_iff (signed : Bool) {width : Nat} (hw : 0 < width) (n : Int) :
    constantFits signed width n = true ↔ narrow signed width n = n := by
  cases signed with
  | false =>
    simp only [constantFits, narrow, Bool.false_eq_true, ↓reduceIte, decide_eq_true_eq]
    constructor
    · rintro ⟨lo, hi⟩
      rw [BitVec.toNat_ofInt, Int.emod_eq_of_lt lo hi, Int.toNat_of_nonneg lo]
    · intro ok
      have hi := Int.ofNat_lt.mpr (BitVec.isLt (BitVec.ofInt width n))
      rw [ok] at hi
      exact ⟨by omega, hi⟩
  | true =>
    simp only [constantFits, narrow, ↓reduceIte, decide_eq_true_eq]
    constructor
    · rintro ⟨lo, hi⟩
      exact BitVec.toInt_ofInt_eq_self hw lo hi
    · intro ok
      have lo := BitVec.le_toInt (BitVec.ofInt width n)
      have hi := BitVec.toInt_lt (x := BitVec.ofInt width n)
      rw [ok] at lo hi
      exact ⟨lo, hi⟩

example : constantFits false 8 300 = false := by decide
example : narrow false 8 300 = 44 := by decide

end Ultra.Semantics.Compatibility
