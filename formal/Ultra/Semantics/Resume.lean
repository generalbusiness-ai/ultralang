import Ultra.Semantics.Continuation

/-!
# Checking a checkpoint by exploring from its decoded registers

The ordinary initializer need not reach the migrated tuple. Here a finite worklist starts
at that exact tuple. Every processed state has passed its invariant, and every successful
outgoing action has passed the edge check, even a self-loop. The worklist retains the
successors still awaiting expansion.

The theorem assumes a faithful transition function and coverage of committing actions.
It does not verify parsing, native tuple packing, or correspondence to optimized code.
The fuel counts expansions, not a particular implementation's storage limit.
-/
namespace Ultra.Semantics.Resume

inductive Verdict where
  | verified
  | counterexample
  | incomplete
  | invalid
  deriving DecidableEq, Repr

/-- The legacy checker has one sticky parse failure (-1). Status 2
also presents an error to legacy clients but allows a fresh attempt.
Search exhaustion may instead present a bounded success (1). -/
def runStatus (previous : Int) (bounded : Bool) (outcome : Verdict) : Int :=
  if previous = -1 then -1 else
    match outcome with
    | .verified => 1
    | .counterexample => 0
    | .invalid => 2
    | .incomplete => if bounded then 1 else 2

theorem retry_status (previous : Int) (runs : List (Bool × Verdict)) :
    runs.foldl (fun s r => runStatus s r.1 r.2) previous = -1 ↔ previous = -1 := by
  induction runs generalizing previous with
  | nil => rfl
  | cons head tail ih =>
    rw [List.foldl_cons, ih]
    rcases head with ⟨b, v⟩
    by_cases e : previous = -1
    · simp [runStatus, e]
    · cases v <;> cases b <;> simp [runStatus, e]

variable {S A : Type} (m : Machine S A) (actions : List A)

/-- Every action that can commit must have a representative in the enumeration. -/
def Covers : Prop := ∀ s a t, m.step s a = some t → a ∈ actions

def successors (s : S) : List S := actions.filterMap (m.step s)

/-- Absence of a successor is a deadlock witness at a nonterminal state
only if all actions that can commit were considered. -/
theorem no_commit_iff (covers : Covers m actions) (s : S) :
    successors m actions s = [] ↔ ∀ a, m.step s a = none := by
  constructor
  · intro empty a
    cases h : m.step s a with
    | none => rfl
    | some t =>
      have edge : t ∈ successors m actions s :=
        List.mem_filterMap.mpr ⟨a, covers s a t h, h⟩
      simp [empty] at edge
  · intro disabled
    simp [successors, disabled]

/-- A collection operation that needs a new slot. The program can
observe success or a full collection. Only the checker sees exhaustion. -/
def grow (size capacity budget : Nat) : Option Bool :=
  if capacity ≤ size then some false
  else if budget ≤ size then none
  else some true

theorem observed_growth {size cap budget : Nat} {result : Bool}
    (seen : grow size cap budget = some result) :
    result = decide (size < cap) := by
  unfold grow at seen
  split at seen
  · rename_i full
    simp [Nat.not_lt.mpr full] at seen ⊢
    exact seen
  · rename_i free
    split at seen
    · contradiction
    · simp [Nat.lt_of_not_ge free] at seen ⊢
      exact seen

theorem budget_exhausted (size cap budget : Nat) :
    grow size cap budget = none ↔ budget ≤ size ∧ size < cap := by
  unfold grow
  split <;> simp_all <;> omega

/-- A size limit can hide a result but cannot reverse it. -/
theorem more_space {size cap small large : Nat} {v : Bool}
    (le : small ≤ large) (saw : grow size cap small = some v) :
    grow size cap large = some v := by
  unfold grow at *
  split at saw <;> rename_i h
  · simp [h, saw.symm]
  · split at saw
    · contradiction
    · have enough : ¬ large ≤ size := by omega
      simp [h, enough, saw.symm]


/-- Unlike a complete certificate, a search prefix can lead into its pending queue. -/
structure Prefix (done pending : List S) : Prop where
  valid : ∀ s ∈ done, m.invariant s
  outgoing : ∀ s ∈ done, ∀ a t, m.step s a = some t →
    (t ∈ done ∨ t ∈ pending) ∧ m.edge s t

variable [DecidableEq S]

def enqueue (s : S) (done pending : List S) : List S :=
  pending ++ ((successors m actions s).filter fun t =>
    decide (t ∉ s :: done ∧ t ∉ pending)).eraseDups

private theorem queued (s t : S) (done pending : List S)
    (next : t ∈ successors m actions s) :
    t ∈ s :: done ∨ t ∈ enqueue m actions s done pending := by
  by_cases hd : t ∈ s :: done
  · exact .inl hd
  by_cases hp : t ∈ pending
  · exact .inr (List.mem_append_left _ hp)
  exact .inr (List.mem_append_right _ (List.mem_eraseDups.mpr
    (List.mem_filter.mpr ⟨next, decide_eq_true ⟨hd, hp⟩⟩)))

private theorem extend (covers : Covers m actions) {s : S} {done pending : List S}
    (prior : Prefix m done (s :: pending)) (valid : m.invariant s)
    (checked : ∀ t ∈ successors m actions s, m.edge s t) :
    Prefix m (s :: done) (enqueue m actions s done pending) := by
  constructor
  · intro v hv
    rcases List.mem_cons.mp hv with rfl | old
    · exact valid
    · exact prior.valid _ old
  intro v hv a t step
  rcases List.mem_cons.mp hv with rfl | old
  · have next : t ∈ successors m actions v :=
      List.mem_filterMap.mpr ⟨a, covers v a t step, step⟩
    exact ⟨queued m actions v t done pending next, checked t next⟩
  obtain ⟨whereabouts, edge⟩ := prior.outgoing v old a t step
  refine ⟨?_, edge⟩
  rcases whereabouts with known | later
  · exact .inl (List.mem_cons_of_mem _ known)
  rcases List.mem_cons.mp later with rfl | tail
  · exact .inl List.mem_cons_self
  · exact .inr (List.mem_append_left _ tail)

variable [DecidablePred m.invariant] [DecidableRel m.edge]

/-- Only exhausting the frontier counts as success. Check edges before deduplication. -/
def explore : Nat → List S → List S → Verdict
  | _, _, [] => .verified
  | 0, _, _ :: _ => .incomplete
  | fuel + 1, done, s :: pending =>
    if m.invariant s ∧ ∀ t ∈ successors m actions s, m.edge s t then
      explore fuel (s :: done) (enqueue m actions s done pending)
    else .counterexample

private theorem explore_safe (covers : Covers m actions) (fuel : Nat)
    {start : S} {done pending : List S} (prior : Prefix m done pending)
    (root : start ∈ done ∨ start ∈ pending)
    (ok : explore m actions fuel done pending = .verified) :
    m.SafeFrom start := by
  have finished : ∀ visited, Prefix m visited [] → start ∈ visited → m.SafeFrom start := by
    intro visited checked inside
    have closed : m.Closed (· ∈ visited) := ⟨checked.valid, by simpa using checked.outgoing⟩
    exact m.resume closed inside
  induction fuel generalizing done pending <;> cases pending
  · exact finished done prior (by simpa using root)
  · simp [explore] at ok
  · exact finished done prior (by simpa using root)
  rename_i n ih s tail
  rw [explore] at ok
  split at ok
  next h =>
    refine ih (extend m actions covers prior h.1 h.2) ?_ ok
    rcases root with known | later
    · exact .inl (List.mem_cons_of_mem _ known)
    rcases List.mem_cons.mp later with rfl | rest
    · exact .inl List.mem_cons_self
    · exact .inr (List.mem_append_left _ rest)
  next => contradiction

/-- The caller distinguishes a failed decode from an incomplete enumeration. -/
def checkFrom (fuel : Nat) (complete : Bool) (start : Option S) : Verdict :=
  match start with
  | none => .invalid
  | some s => if complete then explore m actions fuel [] [s] else .incomplete

theorem verified_safe (covers : Covers m actions) {fuel : Nat} {complete : Bool} {root : Option S}
    (ok : checkFrom m actions fuel complete root = .verified) :
    ∃ s, root = some s ∧ m.SafeFrom s := by
  cases root with
  | none => simp [checkFrom] at ok
  | some s =>
    cases complete with
    | false => simp [checkFrom] at ok
    | true =>
      exact ⟨s, rfl, explore_safe m actions covers fuel
        (done := []) (pending := [s]) ⟨by simp, by simp⟩ (by simp) ok⟩

open Live

def resumeCandidate (p : Candidate) (decode : Store → Option S) (fuel : Nat) (complete : Bool) : Candidate :=
  { p with
    check := fun regs =>
      some (decide (checkFrom m actions fuel complete (decode regs) = .verified)) }

/-- Commit implies state and transition safety for every finite resumption. -/
theorem accepted_safe (covers : Covers m actions)
    {p : Candidate} {decode : Store → Option S} {fuel : Nat} {complete strict : Bool}
    {h after : Host}
    (ok : swap h (resumeCandidate m actions p decode fuel complete) strict = (true, after)) :
    ∃ s, decode after.active.regs = some s ∧ m.SafeFrom s := by
  apply verified_safe m actions covers (fuel := fuel) (complete := complete)
  simpa [resumeCandidate] using (swap_safe ok).2.2.2.1

/-- Missing action coverage cannot advance the epoch or change history. -/
theorem incomplete_unchanged (p : Candidate) (decode : Store → Option S)
    (fuel : Nat) (strict : Bool) (h : Host) :
    swap h (resumeCandidate m actions p decode fuel false) strict = (false, h) := by
  apply rejected_iff.mpr
  right
  simp [resumeCandidate, checkFrom]
  split <;> simp

namespace Examples
open Live.Examples

def resuming := resumeCandidate Migration.rules [()] (proposal 7) decodeScore 2 true

theorem rejects_seven : swap original resuming = (false, original) := by decide

example : (swap {original with active := {original.active with regs :=
    [("score", ⟨⟨0, 10, 7⟩, 6⟩)]}} resuming).1 = true := by decide

example : checkFrom Migration.rules [()] 1 true (some 7) = .incomplete := by decide
example : checkFrom Migration.rules [()] 2 true (some 7) = .counterexample := by decide
example : checkFrom Migration.rules [()] 2 true none = .invalid := by decide

def hold : Machine Nat Unit := ⟨fun s _ => some s, fun _ => True, (· ≠ ·)⟩
instance : DecidablePred hold.invariant := fun _ => inferInstanceAs (Decidable True)
instance : DecidableRel hold.edge := fun s t => inferInstanceAs (Decidable (s ≠ t))

example : checkFrom hold [()] 1 true (some 7) = .counterexample := by decide

end Examples
end Ultra.Semantics.Resume
