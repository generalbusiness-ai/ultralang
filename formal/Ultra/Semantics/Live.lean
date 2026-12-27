/-!
# Scalar checkpoint migration

This models the decision and in-memory commit in `lib/std/live.ultra` and
`lib/cli/live_migration.ultra`. The caller has already decoded a checkpoint,
checked the candidate program and resolved its scalar declarations. Names
are source identifiers. Digests are opaque labels. File I/O, allocation,
concurrency and expression evaluation are outside these rules.
-/

namespace Ultra.Semantics.Live

structure Decl where
  lo : Int64
  hi : Int64
  initial : Int64
  deriving Repr, DecidableEq

structure Cell where
  decl : Decl
  value : Int64
  deriving Repr, DecidableEq

abbrev Schema := List (String × Decl)
abbrev Store := List (String × Cell)

def Decl.fits (d : Decl) (v : Int64) : Bool :=
  decide (d.lo ≤ v ∧ v ≤ d.hi)

def valid (s : Schema) : Bool :=
  decide (s.map Prod.fst).Nodup && s.all fun (n, d) =>
    decide (0 < n.utf8ByteSize ∧ n.utf8ByteSize ≤ 1024) && d.fits d.initial

/-- Strict mode additionally preserves the entire old interval. The CLI
uses the ordinary mode, which permits narrowing around the current value. -/
def admits (strict : Bool) (next : Schema) (entry : String × Cell) : Bool :=
  match next.lookup entry.1 with
  | none => false
  | some d =>
    d.fits entry.2.value &&
      (!strict || decide (d.lo ≤ entry.2.decl.lo ∧ entry.2.decl.hi ≤ d.hi))

def compatible (strict : Bool) (old : Store) (next : Schema) : Bool :=
  valid next && old.all (admits strict next)

/-- Migration follows the new declaration order and consults the old store by name. -/
def fill (old : Store) (n : String) (d : Decl) : Cell :=
  ⟨d, ((old.lookup n).map Cell.value).getD d.initial⟩

def migrate (old : Store) (next : Schema) : Store :=
  next.map fun (n, d) => (n, fill old n d)

variable {old : Store} {next : Schema} {strict : Bool} {n : String} {c : Cell}

theorem lookup_migrate (old : Store) (next : Schema) (n : String) :
    (migrate old next).lookup n = (next.lookup n).map (fill old n) := by
  induction next with
  | nil => rfl
  | cons p ps ih =>
    rcases p with ⟨k, d⟩
    by_cases h : n = k
    · subst k
      simp [migrate]
    · simp [migrate, List.lookup_cons, beq_eq_false_iff_ne.mpr h] at ih ⊢
      exact ih

private theorem lookup_mem {α : Type} {l : List (String × α)} {a : α}
    (h : l.lookup n = some a) : (n, a) ∈ l := by
  obtain ⟨_, _, rfl, _⟩ := List.lookup_eq_some_iff.mp h
  simp

theorem retained (ok : compatible strict old next = true)
    (found : old.lookup n = some c) :
    ∃ d, next.lookup n = some d ∧ d.fits c.value = true ∧
      (migrate old next).lookup n = some ⟨d, c.value⟩ := by
  have allowed := List.all_eq_true.mp (Bool.and_eq_true _ _ |>.mp ok).2 _ (lookup_mem found)
  cases hd : next.lookup n with
  | none => simp [admits, hd] at allowed
  | some d =>
    refine ⟨d, rfl, ?_, ?_⟩
    · simp [admits, hd] at allowed
      exact allowed.1
    · simp [lookup_migrate, hd, fill, found]

theorem initialized {d : Decl} (fresh : old.lookup n = none)
    (target : next.lookup n = some d) :
    (migrate old next).lookup n = some ⟨d, d.initial⟩ := by
  simp [lookup_migrate, target, fill, fresh]

/-- Every value in the resulting name map lies within its new bounds. -/
theorem migration_safe (ok : compatible strict old next = true)
    (found : (migrate old next).lookup n = some c) : c.decl.fits c.value = true := by
  cases prior : old.lookup n with
  | some prev =>
    obtain ⟨_, _, bounds, migrated⟩ := retained ok prior
    rw [migrated] at found
    cases found
    exact bounds
  | none =>
    cases hd : next.lookup n with
    | none => simp [lookup_migrate, hd] at found
    | some d =>
      rw [initialized prior hd] at found
      cases found
      have wf := (Bool.and_eq_true _ _ |>.mp ok).1
      have legal := List.all_eq_true.mp (Bool.and_eq_true _ _ |>.mp wf).2 _ (lookup_mem hd)
      exact (Bool.and_eq_true _ _ |>.mp legal).2

theorem strict_implies_ordinary (ok : compatible true old next = true) :
    compatible false old next = true := by
  obtain ⟨wf, every⟩ := (Bool.and_eq_true _ _ |>.mp ok)
  refine (Bool.and_eq_true _ _ |>.mpr ⟨wf, List.all_eq_true.mpr ?_⟩)
  intro p hp
  have allowed := List.all_eq_true.mp every _ hp
  cases hd : next.lookup p.1 <;> simp [admits, hd] at allowed ⊢
  exact allowed.1

structure Snapshot where
  epoch : Int64
  digest : String
  regs : Store
  deriving Repr, DecidableEq

structure Host where
  active : Snapshot
  /-- Newest first. The implementation pops from the other end of a vector. -/
  history : List Snapshot := []
  capacity : Nat := 16
  deriving Repr, DecidableEq

structure Candidate where
  digest : String
  schema : Schema
  /-- All invariant checks on the migrated values. An incomplete evaluation
  produces `none`. Success requires an explicit `some true`. -/
  check : Store → Option Bool

def ready (h : Host) (p : Candidate) (strict : Bool) : Bool :=
  compatible strict h.active.regs p.schema &&
    p.check (migrate h.active.regs p.schema) == some true

private def commit (h : Host) (p : Candidate) : Host :=
  { active := ⟨h.active.epoch + 1, p.digest, migrate h.active.regs p.schema⟩
    history := (h.active :: h.history).take h.capacity
    capacity := h.capacity }

def swap (h : Host) (p : Candidate) (strict : Bool := false) : Bool × Host :=
  if ready h p strict then (true, commit h p) else (false, h)

def rollback (h : Host) : Bool × Host :=
  match h.history with
  | [] => (false, h)
  | snap :: rest => (true, {h with active := snap, history := rest})

variable {h out : Host} {p : Candidate}

/-- Rejection is observable and leaves the entire host unchanged. -/
theorem rejected_iff :
    swap h p strict = (false, h) ↔
      compatible strict h.active.regs p.schema = false ∨
      p.check (migrate h.active.regs p.schema) ≠ some true := by
  cases hc : compatible strict h.active.regs p.schema <;> simp [swap, ready, hc]

private theorem accepted (ok : swap h p strict = (true, out)) :
    compatible strict h.active.regs p.schema = true ∧
    p.check (migrate h.active.regs p.schema) = some true ∧ out = commit h p := by
  unfold swap at ok
  split at ok
  next r =>
    simp only [ready, Bool.and_eq_true, beq_iff_eq] at r
    exact ⟨r.1, r.2, (Prod.mk.inj ok).2.symm⟩
  next => simp at ok

theorem swap_safe (ok : swap h p strict = (true, out)) :
    out.active.epoch = h.active.epoch + 1 ∧
    out.active.digest = p.digest ∧
    out.history.length ≤ out.capacity ∧
    p.check out.active.regs = some true ∧
    ∀ name cell, out.active.regs.lookup name = some cell →
      cell.decl.fits cell.value = true := by
  obtain ⟨compatible', checked, rfl⟩ := accepted ok
  exact ⟨rfl, rfl, List.length_take_le _ _, checked, fun _ _ => migration_safe compatible'⟩

/-- The two rejection paths cannot publish a partial result. -/
theorem rejected_unchanged (reject : swap h p strict = (false, out)) : out = h := by
  unfold swap at reject
  split at reject
  · simp at reject
  · exact (Prod.mk.inj reject).2.symm

theorem swap_preserves (ok : swap h p strict = (true, out))
    (found : h.active.regs.lookup n = some c) :
    ∃ d, p.schema.lookup n = some d ∧
      out.active.regs.lookup n = some ⟨d, c.value⟩ := by
  obtain ⟨compat, _, rfl⟩ := accepted ok
  obtain ⟨d, target, _, keep⟩ := retained compat found
  exact ⟨d, target, keep⟩

/-- A successful update can evict the oldest snapshot. Rolling back restores
the exact active epoch but cannot recover an eviction. A positive capacity
is guaranteed by both `live_new` and the checkpoint decoder. -/
theorem rollback_after_swap (ok : swap h p strict = (true, out))
    (positive : 0 < h.capacity) :
    rollback out = (true, { h with history := h.history.take (h.capacity - 1) }) := by
  obtain ⟨_, _, rfl⟩ := accepted ok
  unfold rollback commit
  cases cap : h.capacity with
  | zero => simp [cap] at positive
  | succ _ => rfl

theorem rollback_exact (ok : swap h p strict = (true, out))
    (room : h.history.length < h.capacity) : rollback out = (true, h) := by
  rw [rollback_after_swap ok (by omega),
      List.take_of_length_le (by omega : h.history.length ≤ h.capacity - 1)]

/-! ## Executable witnesses -/
namespace Examples

def original : Host :=
  { active := ⟨0, "before", [("score", ⟨⟨0, 10, 7⟩, 7⟩)]⟩ }

def score (s : Store) : Option Int64 :=
  (s.lookup "score").map Cell.value

def proposal (bound : Int64) : Candidate :=
  { digest := "after"
    schema := [("bonus", ⟨0, 5, 3⟩), ("score", ⟨0, 9, 0⟩)]
    check := fun s => (score s).map fun v => decide (v ≤ bound) }

def migrated : Host :=
  { active := ⟨1, "after", [("bonus", ⟨⟨0, 5, 3⟩, 3⟩), ("score", ⟨⟨0, 9, 0⟩, 7⟩)]⟩
    history := [original.active] }

theorem keeps_score : swap original (proposal 7) = (true, migrated) := by decide

example : rollback migrated = (true, original) := rollback_exact keeps_score (by decide)

example : swap original (proposal 7) true = (false, original) := by decide

example : swap original {proposal 7 with schema := []} = (false, original) := by decide

example : swap original {proposal 7 with check := fun _ => none} = (false, original) := by decide

/-- The new initial state passes. The migrated state fails the same check. -/
theorem checked_on_migration :
    (proposal 6).check (migrate [] (proposal 6).schema) = some true ∧
    swap original (proposal 6) = (false, original) := by decide

/-- A guarded candidate transaction that can only move 7 to 8. -/
def step (x : Int64) : Int64 := if x = 7 then 8 else x

def stepStore (s : Store) : Store :=
  s.map fun (name, cell) =>
    if name = "score" then (name, {cell with value := step cell.value}) else (name, cell)

def runSteps (s : Store) : Nat → Store
  | 0 => s
  | k+1 => stepStore (runSteps s k)

/-- Starting at the declared defaults, any number of these steps is safe. -/
theorem initial_safe (k : Nat) :
    (proposal 7).check (runSteps (migrate [] (proposal 7).schema) k) = some true := by
  let start := migrate [] (proposal 7).schema
  have h : runSteps start k = start := by
    induction k with
    | zero => rfl
    | succ _ ih =>
      rw [runSteps, ih]
      unfold start
      decide
  rw [h]
  decide

/-- Checking an invariant at commit and checking all paths from the initial
state alone do not imply that paths from the migrated state preserve it. -/
theorem migrated_counterexample :
    swap original (proposal 7) = (true, migrated) ∧
    score migrated.active.regs = some 7 ∧
    (proposal 7).check migrated.active.regs = some true ∧
    score (runSteps migrated.active.regs 1) = some 8 ∧
    (proposal 7).check (runSteps migrated.active.regs 1) = some false := by decide

end Examples

end Ultra.Semantics.Live
