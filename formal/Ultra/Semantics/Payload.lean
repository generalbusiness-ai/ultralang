import Ultra.Semantics.Scalar
import Ultra.Semantics.GenericADT

/-!
# Constructor payloads with scalar fields

Specialize the generic ADT transfer rule to resolved scalar expressions.
The expected field types come from the declaration after substitution.
An exhaustive list of flat arms supplies an enabled body for every case.
This proof does not model layout, allocations or source name resolution.
-/

namespace Ultra.Semantics.Payload

open Scalar GenericADT

def acceptsField (Γ : List Ty) (dst : Ty) (payload : Expr) : Bool :=
  match infer Γ payload with
  | some src => accepts dst src
  | none => false

theorem enum_iff {Γ payload d} :
    acceptsField Γ (.tag d) payload = true ↔ infer Γ payload = some (.tag d) := by
  unfold acceptsField
  cases infer Γ payload <;> simp [accepts_tag_iff]

private theorem field_sound {Γ ρ} (env : EnvFits Γ ρ) :
    ∀ t e, acceptsField Γ t e = true → ∃ v, eval ρ e = some v ∧ Fits t v := by
  intro t e ok
  unfold acceptsField at ok
  split at ok
  next src h =>
    obtain ⟨v, ev, hv⟩ := Scalar.sound h env
    exact ⟨v, ev, coerce_fits ok hv⟩
  next => contradiction

private theorem extend_fields {Γ ρ ts vs} (env : EnvFits Γ ρ) (fields : Fields Fits ts vs) :
    EnvFits (ts ++ Γ) (vs ++ ρ) := by
  induction fields with
  | empty => exact env
  | cons hv _ ih => exact ih.extend hv

/-- Constructor checking and pattern coverage suffice to run the selected
    body under its declared bindings, including ignored and empty fields. -/
theorem bind_sound {Γ ρ decl arms operands t} {c : Signature Ty}
    (env : EnvFits Γ ρ) (member : c ∈ decl)
    (checked : check (acceptsField Γ) c.fields operands = true)
    (covers : exhaustive decl arms = true) (test : Nat → Bool) (body : Arm → Expr)
    (typed : ∀ a, a ∈ arms → a.pattern.matches c = true →
      infer (a.pattern.bind c.fields ++ Γ) (body a) = some t) :
    ∃ a vs w, select c test arms = some a ∧ operands.mapM (eval ρ) = some vs ∧
      EnvFits (a.pattern.bind c.fields ++ Γ) (a.pattern.bind vs ++ ρ) ∧
      eval (a.pattern.bind vs ++ ρ) (body a) = some w ∧ Fits t w := by
  obtain ⟨vs, ev, fields⟩ := constructor_sound (field_sound env) checked
  obtain ⟨a, selected, matchesCase, bound, _⟩ := select_sound member fields covers test
  have extended := extend_fields env bound
  have mem : a ∈ arms := List.mem_of_find?_eq_some selected
  obtain ⟨w, hw, valid⟩ := Scalar.sound (typed a mem matchesCase) extended
  exact ⟨a, vs, w, selected, ev, extended, hw, valid⟩

namespace Packet

-- enum Packet<T> { Idle = 9, Data(i64, T) = 43 }
private def dataCase : Signature Ty :=
  (Signature.mk 43 [false, true]).specialize (fun payload => if payload then .tag ⟨"Color", [0, 1]⟩ else .i64)
private def idle : Signature Ty := ⟨9, []⟩
private def positive : Arm := ⟨.ctor 43 [true, true], some 0⟩
private def fallback : Arm := ⟨.ctor 43 [false, true], none⟩
private def empty : Arm := ⟨.ctor 9 [], none⟩
private def arms := [positive, fallback, empty]

example : exhaustive [idle, dataCase] arms = true := by decide
example : exhaustive [idle, dataCase] [positive, empty] = false := by decide
example : exhaustive [idle, dataCase] [⟨.ctor 43 [true], none⟩, empty] = false := by decide
example : select dataCase (fun _ => true) arms = some positive := by rfl
example : select dataCase (fun _ => false) arms = some fallback := by rfl
example : fallback.pattern.bind [(-1 : Int), 1] = [1] := by decide

end Packet

namespace Issue177

private def color : Decl := ⟨"Color", [0, 1]⟩
private def showColor : Expr :=
  .cases color (.slot 0) .i64 2 (fun i => if i.val = 0 then .num 10 else .num 20)

-- Option<T> and both Result<T,E> cases use ordinary signatures.
private def option : Signature Ty :=
  (Signature.mk 0 [()]).specialize (fun _ => .tag color)
private def result (tag : BitVec 64) (ok err : Ty) : Signature Ty :=
  (Signature.mk tag [tag]).specialize (fun i => if i = 0 then ok else err)

example : check (acceptsField []) option.fields [.num 42] = false := by decide
example : check (acceptsField []) (result 0 (.tag color) .i64).fields [.num 42] = false := by decide
example : check (acceptsField []) (result 1 .i64 (.tag color)).fields [.num 42] = false := by decide
example : check (acceptsField []) option.fields [.ctor color 1] = true := by decide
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
