import Ultra.Semantics.Scalar

/-!
# Implicit number conversions

This guard classifies resolved values independently of their machine
representation. It is one necessary check. Width and literal range checks,
nominal equality, element types and the interpretation of explicit casts
remain separate. An unannotated numeric parameter is a number here.
Legacy raw storage is an explicit destination outside the typed guarantee.
-/
namespace Ultra.Semantics.NumberBoundary

inductive Kind where
  | number
  | scalarEnum
  | floating
  | reference (nullable : Bool)
  deriving DecidableEq

inductive Source where
  | value (kind : Kind)
  | zeroLiteral

inductive Destination where
  | typed (kind : Kind)
  | raw

def accepts : Destination → Source → Bool
  | .raw, _ => true
  | .typed .number, .value .scalarEnum => true
  | .typed .number, .zeroLiteral => true
  | .typed (.reference nullable), .zeroLiteral => nullable
  | .typed dst, .value src => decide (dst = src)
  | _, .zeroLiteral => false

theorem number_iff (s : Source) :
    accepts (.typed .number) s = true ↔
      s = .value .number ∨ s = .value .scalarEnum ∨ s = .zeroLiteral := by
  cases s with
  | zeroLiteral => simp [accepts]
  | value k => cases k <;> simp [accepts]

/-- The scalar fragment's existing enum-to-number conversion is preserved. -/
def scalarKind : Scalar.Ty → Kind
  | .i64 => .number
  | .tag _ => .scalarEnum

theorem scalar_preserved {dst src : Scalar.Ty} (ok : Scalar.accepts dst src = true) :
    accepts (.typed (scalarKind dst)) (.value (scalarKind src)) = true := by
  unfold Scalar.accepts at ok
  rw [decide_eq_true_eq] at ok
  rcases ok with rfl | rfl
  · cases dst <;> rfl
  · cases src <;> rfl

/-- Any finite sequence of typed assignments, parameters, fields, returns
    and collection slots. A variable containing zero is still a value. -/
inductive Flow (src : Kind) : Kind → Prop
  | here : Flow src src
  | next {mid dst} : Flow src mid → accepts (.typed dst) (.value mid) = true → Flow src dst

theorem reference_iff {src dst : Kind} (path : Flow src dst)
    (nullable : Bool) : src = .reference nullable ↔ dst = .reference nullable := by
  induction path with
  | here => rfl
  | @next mid dst _ ok ih =>
    rw [ih]
    cases mid <;> cases dst <;> simp [accepts] at *
    rw [ok]

theorem no_implicit_address (nullable : Bool) : ¬ Flow (.reference nullable) .number :=
  fun path => by cases (reference_iff path nullable).mp rfl

theorem no_implicit_reference (nullable : Bool) : ¬ Flow .number (.reference nullable) :=
  fun path => by cases (reference_iff path nullable).mpr rfl

theorem zero_iff (nullable : Bool) :
    accepts (.typed (.reference nullable)) .zeroLiteral = nullable := rfl

example : accepts .raw (.value (.reference false)) = true := rfl

end Ultra.Semantics.NumberBoundary
