import Ultra.Semantics.Live
import Ultra.Semantics.Transition

/-!
# Safe resumption across a checkpoint boundary

A candidate validator can certify membership in an inductive region. This
extra obligation is sufficient for continued safety. The default point check
does not establish it in general (Migration.migration_gap, issue #176).
-/
namespace Ultra.Semantics.Live

/-- Abstract away the representation of the application's registers. The
decoder must succeed for every store accepted by this candidate. -/
def Certifies {S A : Type} (p : Candidate) (decode : Store → Option S)
    (m : Machine S A) : Prop :=
  ∃ region, m.Closed region ∧
    ∀ regs, p.check regs = some true → ∃ s, decode regs = some s ∧ region s

/-- Successful migration plus a closed-region validator permits an arbitrary
number of subsequent calls. The proof includes the new step invariants. -/
theorem continue_after_swap {S A : Type} {p : Candidate} {decode : Store → Option S}
    {m : Machine S A} {before after : Host} {strict : Bool}
    (cert : Certifies p decode m)
    (ok : swap before p strict = (true, after)) :
    ∃ s, decode after.active.regs = some s ∧ m.SafeFrom s := by
  obtain ⟨_, closed, accepts⟩ := cert
  obtain ⟨s, read, inside⟩ := accepts _ (swap_safe ok).2.2.2.1
  exact ⟨s, read, m.resume closed inside⟩

/-- A stronger, optional policy for finite models. Requiring membership
is sound even when the proposed region is a conservative approximation. -/
def restrictTo {S : Type} [DecidableEq S] (p : Candidate)
    (decode : Store → Option S) (region : List S) : Candidate :=
  { p with check := fun regs =>
      match p.check regs with
      | some true => (decode regs).map fun s => decide (s ∈ region)
      | failed => failed }

theorem restrictTo_certifies {S A : Type} [DecidableEq S]
    {m : Machine S A} {region : List S}
    (p : Candidate) (decode : Store → Option S)
    (closed : m.Closed (· ∈ region)) :
    Certifies (restrictTo p decode region) decode m := by
  refine ⟨_, closed, ?_⟩
  intro regs ok
  cases h : p.check regs with
  | none => simp [restrictTo, h] at ok
  | some b =>
    cases b with
    | false => simp [restrictTo, h] at ok
    | true =>
      cases read : decode regs with
      | none => simp [restrictTo, h, read] at ok
      | some s => exact ⟨s, rfl, by simpa [restrictTo, h, read] using ok⟩

namespace Examples

def decodeScore (regs : Store) : Option Nat := do
  let v ← score regs
  if v < 0 then none else some v.toNatClampNeg

/-- The original region {0} can be extended to cover 6. Neither point
enables STEP, so no finite prefix of execution can violate the bound. -/
theorem safe_region : Migration.rules.Closed (· ∈ [0, 6]) :=
  Migration.rules.verified (actions := [()]) (by simp) (by decide)

def certified := restrictTo (proposal 7) decodeScore [0, 6]

theorem rejects_seven : swap original certified = (false, original) := by decide

example : (swap {original with active := {original.active with regs :=
    [("score", ⟨⟨0, 10, 7⟩, 6⟩)]}} certified).1 = true := by decide

theorem accepted_safe {before after : Host}
    (ok : swap before certified = (true, after)) :
    ∃ s, decodeScore after.active.regs = some s ∧ Migration.rules.SafeFrom s :=
  continue_after_swap (restrictTo_certifies _ _ safe_region) ok

end Examples
end Ultra.Semantics.Live
