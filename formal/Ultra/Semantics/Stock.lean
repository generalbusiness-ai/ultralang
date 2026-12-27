import Ultra.Semantics.Transition

/-!
# FILL and SELL from section 8 of `ultra spec`

The two registers are nonnegative. The input to FILL is an arbitrary integer.
Only after the range check can it contribute to the sum, which is then small
enough that machine arithmetic and natural arithmetic agree.
-/

namespace Ultra.Semantics.Stock

structure State where
  stock : Nat
  sold : Nat
  deriving DecidableEq, Repr

inductive Action where
  | fill (n : Int)
  | sell
  deriving DecidableEq, Repr

def initial : State := ⟨0, 0⟩

def step (s : State) : Action → Option State
  | .fill n =>
    if 1 ≤ n ∧ n ≤ 3 ∧ s.stock + s.sold + n.toNat ≤ 5 then
      some { s with stock := s.stock + n.toNat }
    else none
  | .sell =>
    if s.stock > 0 then some ⟨s.stock - 1, s.sold + 1⟩ else none

def rules : Machine State Action :=
  ⟨step, fun s => s.stock + s.sold ≤ 5, fun _ _ => True⟩

instance : DecidablePred rules.invariant :=
  fun s => inferInstanceAs (Decidable (s.stock + s.sold ≤ 5))
instance : DecidableRel rules.edge := fun _ _ => inferInstanceAs (Decidable True)

def states : List State :=
  (List.range 6).flatMap fun sold =>
    (List.range (6 - sold)).map fun stock => ⟨stock, sold⟩

def actions : List Action := [.fill 1, .fill 2, .fill 3, .sell]

theorem state_count : states.length = 21 ∧ states.Nodup := by decide

/-- The finite certificate loses no enabled action, despite the infinite input type. -/
theorem covers (s : State) (_ : s ∈ states) (a : Action) (t : State)
    (h : rules.step s a = some t) : a ∈ actions := by
  cases a with
  | sell => simp [actions]
  | fill n =>
    change step s (.fill n) = some t at h
    simp only [step] at h
    split at h
    · simp [actions]
      omega
    · contradiction

theorem closed : rules.Closed (· ∈ states) :=
  rules.verified covers (by decide)

theorem safe : rules.SafeFrom initial :=
  rules.resume closed (by decide)

theorem never_oversold (inputs : List Action) :
    (rules.run initial inputs).stock + (rules.run initial inputs).sold ≤ 5 :=
  rules.safe_run safe inputs

theorem rejected_stutters {s : State} {a : Action} (h : step s a = none)
    (rest : List Action) : rules.run s (a :: rest) = rules.run s rest := by
  rw [Machine.run, show rules.step s a = none from h]
  rfl

/-- Fill one unit at a time, then sell the requested number of units. -/
def witness (s : State) : List Action :=
  List.replicate (s.stock + s.sold) (.fill 1) ++ List.replicate s.sold .sell

theorem reachable_iff (s : State) : rules.Reach initial s ↔ s ∈ states := by
  constructor
  · intro reach
    induction reach with
    | init => decide
    | next _ h ih => exact (closed.stable _ ih _ _ h).1
  · intro member
    have witnesses : states.all (fun t => decide (rules.run initial (witness t) = t)) = true :=
      by decide
    have replay := of_decide_eq_true (List.all_eq_true.mp witnesses s member)
    exact replay ▸ rules.run_reachable initial (witness s)

example : rules.run initial [.fill 3, .fill 3] = ⟨3, 0⟩ := by decide
example : rules.run initial [.fill (-1), .sell, .fill 4] = initial := by decide

end Ultra.Semantics.Stock
