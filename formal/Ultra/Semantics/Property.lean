/-!
# Bounded checking of total integer predicates

An inclusive interval enumerates integers in increasing order. Cartesian products
visit the second axis fastest. A predicate result must be 0 or 1. Only exhaustion
of the domain verifies the property. A counterexample carries its one-based
evaluation number and the first falsifying input.

The mathematical enumeration uses lists. The native loop streams the points to
avoid storing the product or representing its cardinality in a machine word.
The proof assumes a total predicate. Purity alone does not establish termination.
-/
namespace Ultra.Semantics.Property

structure Interval where
  lo : Int
  hi : Int

def axis (r : Interval) : List Int :=
  (List.range (r.hi - r.lo + 1).toNat).map fun i : Nat => r.lo + i

theorem mem_axis {r : Interval} {x : Int} :
    x ∈ axis r ↔ r.lo ≤ x ∧ x ≤ r.hi := by
  simp only [axis, List.mem_map, List.mem_range]
  constructor
  · rintro ⟨i, h, rfl⟩
    omega
  · intro h
    exact ⟨(x - r.lo).toNat, by omega, by omega⟩

def pairs (xs ys : Interval) : List (Int × Int) :=
  (axis xs).flatMap fun x => (axis ys).map fun y => (x, y)

theorem mem_pairs {xs ys : Interval} {x y : Int} :
    (x, y) ∈ pairs xs ys ↔ (xs.lo ≤ x ∧ x ≤ xs.hi) ∧ (ys.lo ≤ y ∧ y ≤ ys.hi) := by
  simp [pairs, mem_axis]

inductive Verdict (A : Type) where
  | verified (count : Nat)
  | counterexample (count : Nat) (input : A)
  | incomplete (count : Nat)
  | invalid
  deriving Repr, DecidableEq

variable {A : Type} (p : A → Int)

/-- Exhaustion takes precedence when the budget exactly matches the input count. -/
def scan : List A → Nat → Nat → Verdict A
  | [], _, count => .verified count
  | _ :: _, 0, count => .incomplete count
  | x :: xs, fuel + 1, count =>
    if p x = 0 then .counterexample (count + 1) x
    else if p x = 1 then scan xs fuel (count + 1)
    else .invalid

theorem verified_iff (inputs : List A) (budget done count : Nat) :
    scan p inputs budget done = .verified count ↔
      count = done + inputs.length ∧ inputs.length ≤ budget ∧ ∀ x ∈ inputs, p x = 1 := by
  induction inputs generalizing budget done with
  | nil => simp [scan, eq_comm]
  | cons x rest ih =>
    cases budget with
    | zero => simp [scan]
    | succ fuel =>
      by_cases good : p x = 1
      · simp [scan, good, ih, Nat.add_comm, Nat.add_left_comm]
      · by_cases bad : p x = 0 <;> simp [scan, bad, good]

/-- All earlier inputs passed, even if the first bad point used the last unit of fuel. -/
theorem first_failure {inputs : List A} {budget done count : Nat} {witness : A}
    (h : scan p inputs budget done = .counterexample count witness) :
    ∃ before after, inputs = before ++ witness :: after ∧
      count = done + before.length + 1 ∧ before.length < budget ∧
      (∀ x ∈ before, p x = 1) ∧ p witness = 0 := by
  induction inputs generalizing budget done with
  | nil => simp [scan] at h
  | cons x rest ih =>
    cases budget with
    | zero => simp [scan] at h
    | succ fuel =>
      rw [scan] at h
      split at h
      next bad =>
        cases h
        exact ⟨[], rest, rfl, rfl, Nat.succ_pos _, by simp, bad⟩
      split at h
      next good =>
        obtain ⟨pref, tail, rfl, pos, limit, ok, bad⟩ := ih h
        refine ⟨x :: pref, tail, rfl, ?_, ?_, ?_, bad⟩
        · simp only [List.length_cons]; omega
        · simpa using limit
        · simpa [good] using ok
      next => contradiction

theorem incomplete_bound {inputs : List A} {budget done count : Nat}
    (h : scan p inputs budget done = .incomplete count) :
    count = done + budget ∧ budget < inputs.length := by
  induction inputs generalizing budget done with
  | nil => simp [scan] at h
  | cons x rest ih =>
    cases budget with
    | zero => simp [scan] at h; simp [h]
    | succ fuel =>
      rw [scan] at h
      split at h
      · contradiction
      split at h
      · obtain ⟨pos, limit⟩ := ih h
        simp only [List.length_cons]; omega
      · contradiction

def checkPairs (predicate : Int × Int → Int) (xs ys : Interval) (budget : Int) :=
  if xs.lo ≤ xs.hi ∧ ys.lo ≤ ys.hi ∧ 0 ≤ budget then
    scan predicate (pairs xs ys) budget.toNat 0
  else .invalid

theorem verified_all {predicate : Int × Int → Int} {xs ys : Interval} {budget : Int} {n : Nat}
    (ok : checkPairs predicate xs ys budget = .verified n) :
    n = (pairs xs ys).length ∧ n ≤ budget.toNat ∧
    ∀ x y, (xs.lo ≤ x ∧ x ≤ xs.hi) → (ys.lo ≤ y ∧ y ≤ ys.hi) → predicate (x, y) = 1 := by
  unfold checkPairs at ok
  split at ok
  next =>
    obtain ⟨count, limit, every⟩ := (verified_iff _ _ _ _ _).mp ok
    rw [Nat.zero_add] at count
    exact ⟨count, count ▸ limit, fun x y hx hy => every (x, y) (mem_pairs.mpr ⟨hx, hy⟩)⟩
  next => contradiction

/-- Both axis increments and evaluation counts fit signed i64 under the loop guards. -/
theorem increment_fits {x bound : Int}
    (lo : -(2^63) ≤ x) (hi : bound < 2^63) (advance : x < bound) :
    -(2^63) ≤ x + 1 ∧ x + 1 < 2^63 := by omega

example : checkPairs (fun p => if p.1 < p.2 then 1 else 0)
    ⟨-2, 2⟩ ⟨0, 4⟩ 11 = .counterexample 11 (0, 0) := by decide
example : checkPairs (fun _ => 1) ⟨-2, 2⟩ ⟨0, 4⟩ 10 = .incomplete 10 := by decide
example : checkPairs (fun _ => 1) ⟨0, 2⟩ ⟨3, 4⟩ 6 = .verified 6 := by decide
example : checkPairs (fun _ => 2) ⟨0, 0⟩ ⟨0, 0⟩ 1 = .invalid := by decide

end Ultra.Semantics.Property
