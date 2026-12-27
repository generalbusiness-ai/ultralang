import Ultra.Semantics.Scalar

/-!
# Scalar payloads of Option and Result

This is the **reference obligation** from RFD 0067. Issue #177 records a
violation in the native compiler at ffc7bcd9. The abstraction starts with a
resolved constructor and the enclosing type. It covers the word transferred
from that constructor into the corresponding pattern binder. `None` transfers
no word. Allocation, layout, type inference for omitted parts, and dispatch
on the outer constructor are outside this boundary.
-/

namespace Ultra.Semantics.Payload

open Scalar

/-- The constructor and its expected enclosing type select one destination. -/
inductive Slot where
  | someOf (item : Ty)
  | okOf (ok error : Ty)
  | errOf (ok error : Ty)

def target : Slot → Ty
  | .someOf t | .okOf t _ | .errOf _ t => t

/-- Check directionally, even though both the number and the enum fit a word. -/
def check (Γ : List Ty) (slot : Slot) (payload : Expr) : Bool :=
  match infer Γ payload with
  | some src => accepts (target slot) src
  | none => false

theorem enum_iff {Γ slot payload d} (destination : target slot = .tag d) :
    check Γ slot payload = true ↔ infer Γ payload = some (.tag d) := by
  unfold check
  rw [destination]
  cases infer Γ payload <;> simp [accepts_tag_iff]

/-- Checking a constructor establishes exactly the extra premise that the
    scalar soundness theorem needs for a pattern arm with a fresh slot. -/
theorem bind_sound {Γ ρ slot payload body t}
    (env : EnvFits Γ ρ) (ok : check Γ slot payload = true)
    (arm : infer (target slot :: Γ) body = some t) :
    ∃ v w, eval ρ payload = some v ∧ EnvFits (target slot :: Γ) (v :: ρ) ∧
      eval (v :: ρ) body = some w ∧ Fits t w := by
  unfold check at ok
  split at ok
  next src h =>
    obtain ⟨v, hv, valid⟩ := Scalar.sound h env
    have extended := env.extend (coerce_fits ok valid)
    obtain ⟨w, hw, result⟩ := Scalar.sound arm extended
    exact ⟨v, w, hv, extended, hw, result⟩
  next => contradiction

namespace Issue177

private def color : Decl := ⟨"Color", [0, 1]⟩
private def showColor : Expr :=
  .cases color (.slot 0) .i64 2 (fun i => if i.val = 0 then .num 10 else .num 20)

-- The three constructor positions from the native reproducer.
example : check [] (.someOf (.tag color)) (.num 42) = false := by decide
example : check [] (.okOf (.tag color) .i64) (.num 42) = false := by decide
example : check [] (.errOf .i64 (.tag color)) (.num 42) = false := by decide
example : check [] (.someOf (.tag color)) (.ctor color 1) = true := by decide
example : eval [1] showColor = some 20 := by decide

/-- Bypassing the check lets 42 reach a well-typed exhaustive match with no
    applicable arm. The model reports stuck evaluation (`none`). The native
    reproducer printed 0, which is neither branch's value. -/
theorem missing_arm :
    eval [] (.num 42) = some 42 ∧
    infer [.tag color] showColor = some .i64 ∧
    ¬ EnvFits [.tag color] [42] ∧ eval [42] showColor = none := by
  refine ⟨by decide, by decide, ?_, by decide⟩
  intro env
  obtain ⟨v, hv, valid⟩ := env 0 (.tag color) rfl
  simp only [List.getElem?_cons_zero, Option.some.injEq] at hv
  subst v
  exact (by decide : (42 : Word) ∉ color.tags) valid

end Issue177
end Ultra.Semantics.Payload
