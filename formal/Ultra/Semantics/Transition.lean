/-!
Guarded, atomic register transactions, after evaluating the transaction body.
A rejected guard has no successor in the search graph. At the call site it
leaves the state unchanged. A successful return value of zero is distinct
from rejection. We erase return values here and keep the commit decision.
-/
namespace Ultra.Semantics

structure Machine (State Action : Type) where
  step : State → Action → Option State
  invariant : State → Prop
  edge : State → State → Prop

namespace Machine

variable {S A : Type} (m : Machine S A)

/-- Finite executions of arbitrary length from the *given* starting state. -/
inductive Reach (start : S) : S → Prop
  | init : Reach start start
  | next {s t : S} {a : A} : Reach start s → m.step s a = some t → Reach start t

def run (s : S) : List A → S
  | [] => s
  | a :: rest => run ((m.step s a).getD s) rest

theorem run_reachable (s : S) (actions : List A) : m.Reach s (m.run s actions) := by
  have go (as : List A) : ∀ t, m.Reach s t → m.Reach s (m.run t as) := by
    induction as with
    | nil => exact fun _ h => h
    | cons a tail ih =>
      intro t ht
      rw [run]
      apply ih
      cases h : m.step t a with
      | none => exact ht
      | some t' => exact .next ht h
  exact go actions s .init

/-- State invariants hold at every visit. Step invariants refer to the old
and new state of each successful transaction, including self-loops. -/
def SafeFrom (start : S) : Prop :=
  ∀ s, m.Reach start s → m.invariant s ∧
    ∀ a t, m.step s a = some t → m.edge s t

structure Closed (region : S → Prop) : Prop where
  valid : ∀ s, region s → m.invariant s
  stable : ∀ s, region s → ∀ a t, m.step s a = some t → region t ∧ m.edge s t

/-- One certificate suffices for every initial or migrated state it covers. -/
theorem resume {region : S → Prop} (proof : m.Closed region) {start : S}
    (inside : region start) : m.SafeFrom start := by
  intro s reach
  have hs : region s := by
    induction reach with
    | init => exact inside
    | next _ h ih => exact (proof.stable _ ih _ _ h).1
  exact ⟨proof.valid s hs, fun a t h => (proof.stable s hs a t h).2⟩

theorem safe_run {s : S} (h : m.SafeFrom s) (actions : List A) :
    m.invariant (m.run s actions) :=
  (h _ (m.run_reachable s actions)).1

/-- The visited region of a safe graph is itself a reusable certificate. -/
theorem reachable_closed {start : S} (h : m.SafeFrom start) :
    m.Closed (m.Reach start) :=
  ⟨fun _ hs => (h _ hs).1,
   fun _ hs a t ht => ⟨.next hs ht, (h _ hs).2 a t ht⟩⟩

section Finite
variable [DecidableEq S] [DecidablePred m.invariant] [DecidableRel m.edge]

/-- An independent verifier for a proposed finite region. No trust in a
particular search order, visited-state hash or exploration depth is needed. -/
def verify (states : List S) (actions : List A) : Bool :=
  states.all fun s => decide (m.invariant s) && actions.all fun a =>
    match m.step s a with
    | none => true
    | some t => decide (t ∈ states) && decide (m.edge s t)

/-- Every enumerated commit has an edge obligation, including one whose
target has already been visited. A rejected guard has no such obligation. -/
theorem verify_iff {states : List S} {actions : List A} :
    m.verify states actions = true ↔
    ∀ s ∈ states, m.invariant s ∧
      ∀ a ∈ actions, ∀ t, m.step s a = some t → t ∈ states ∧ m.edge s t := by
  simp only [verify, List.all_eq_true, Bool.and_eq_true, decide_eq_true_eq]
  constructor
  · intro h s hs
    refine ⟨(h s hs).1, ?_⟩
    intro a ha t commit
    simpa [commit] using (h s hs).2 a ha
  · intro h s hs
    refine ⟨(h s hs).1, ?_⟩
    intro a ha
    cases commit : m.step s a with
    | none => rfl
    | some t => simpa using (h s hs).2 a ha t commit

/-- Issue #193. A strict progress rule fails both on a self-loop (observe is
the identity) and on a transaction writing only unobserved fields. -/
theorem reject_unchanged {V : Type} (observe : S → V)
    (strict : ∀ s t, m.edge s t → observe s ≠ observe t)
    {states : List S} {actions : List A} {s t : S} {a : A}
    (member : s ∈ states) (listed : a ∈ actions)
    (commit : m.step s a = some t) (same : observe s = observe t) :
    m.verify states actions = false := by
  cases passed : m.verify states actions with
  | false => rfl
  | true =>
    have checked := ((m.verify_iff.mp passed) s member).2 a listed t commit
    exact False.elim (strict s t checked.2 same)

/-- A success becomes a usable proof only after accounting for every
action that can commit, including every in-range transaction parameter. -/
theorem verified {states : List S} {actions : List A}
    (covers : ∀ s, s ∈ states → ∀ a t, m.step s a = some t → a ∈ actions)
    (ok : m.verify states actions = true) :
    m.Closed (· ∈ states) := by
  have checked := m.verify_iff.mp ok
  exact ⟨fun s hs => (checked s hs).1,
    fun s hs a t h => (checked s hs).2 a (covers s hs a t h) t h⟩

end Finite
end Machine

/-! Issue #176. The new initializer and migrated registers can both pass
their checks while the graph reachable from the latter contains a bad state. -/
namespace Migration

def next (s : Nat) (_ : Unit) : Option Nat :=
  if s = 7 then some 8 else none

def rules : Machine Nat Unit := ⟨next, (· ≤ 7), fun _ _ => True⟩

instance : DecidablePred rules.invariant := fun s => inferInstanceAs (Decidable (s ≤ 7))
instance : DecidableRel rules.edge := fun _ _ => inferInstanceAs (Decidable True)

theorem default_safe : rules.SafeFrom 0 := by
  have cert := rules.verified (states := [0]) (actions := [()])
    (by simp) (by decide)
  exact rules.resume cert (by simp)

theorem migration_gap :
    rules.SafeFrom 0 ∧ rules.invariant 7 ∧ ¬ rules.SafeFrom 7 := by
  refine ⟨default_safe, by decide, fun h => ?_⟩
  have bad := rules.safe_run h [()]
  exact (by decide : ¬ rules.invariant (rules.run 7 [()])) bad

end Migration
end Ultra.Semantics
