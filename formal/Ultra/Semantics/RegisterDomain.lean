/-! Checkpoint register admission (#198). Bounds suffice for intervals.
A named enumeration additionally requires membership in its own case list.
The parser supplies the bounds and case lists to this model. -/
namespace Ultra.Semantics.RegisterDomain

structure Domain where
  lo : Int
  hi : Int
  tags : Option (List Int)

def admits (d : Domain) (v : Int) : Bool :=
  decide (d.lo ≤ v ∧ v ≤ d.hi) &&
    match d.tags with
    | none => true
    | some tags => tags.contains v

def accepts : List Domain → List Int → Bool
  | [], [] => true
  | d :: ds, x :: xs => admits d x && accepts ds xs
  | _, _ => false

theorem accepts_iff (ds : List Domain) (xs : List Int) :
    accepts ds xs = true ↔
      ds.length = xs.length ∧ ∀ p ∈ ds.zip xs, admits p.1 p.2 = true := by
  induction ds generalizing xs with
  | nil => cases xs <;> simp [accepts]
  | cons d ds ih =>
    cases xs <;> simp [accepts, ih, and_left_comm]

theorem declared_case {ds : List Domain} {xs : List Int} {d : Domain} {x : Int}
    {tags : List Int} (valid : accepts ds xs = true) (field : (d, x) ∈ ds.zip xs)
    (typed : d.tags = some tags) : (d.lo ≤ x ∧ x ≤ d.hi) ∧ x ∈ tags := by
  have ok := ((accepts_iff ds xs).mp valid).2 (d, x) field
  simpa [admits, typed] using ok

example : accepts [⟨1, 4, some [1, 4]⟩] [2] = false := by decide
example : accepts [⟨1, 4, some [1, 4]⟩, ⟨1, 4, none⟩] [4, 2] = true := by decide

end Ultra.Semantics.RegisterDomain
