import Ultra.Semantics.Transition

/-!
# UltraRedis lifecycle

The five registers, nine transactions, ten invariants and three step invariants
of `examples/ultraredis/schema.ultra`. Naturals suffice here. Every increment
starts below 256 and every decrement starts above zero. The result concerns
the server's lifecycle model. It does not assume anything about the contents
of the append-only file or prove that the socket loop calls the right actions.
-/

namespace Ultra.Semantics.Redis

structure State where
  phase : Nat
  enabled : Nat
  loaded : Nat
  conns : Nat
  error : Nat
  deriving DecidableEq, Repr

def initial : State := ⟨0, 0, 0, 0, 0⟩

inductive Action where
  | beginLoad | loadOk | loadError
  | startServing | initError
  | connOpen | connClose
  | stopClean | stopError
  deriving DecidableEq, Repr

def step (s : State) : Action → Option State
  | .beginLoad => if s.phase = 0 then some { s with phase := 1, enabled := 1 } else none
  | .loadOk => if s.phase = 1 then some { s with phase := 2, loaded := 1 } else none
  | .loadError => if s.phase = 1 then some { s with phase := 3, error := 1 } else none
  | .startServing => if s.phase = 0 then some { s with phase := 2 } else none
  | .initError => if s.phase = 0 then some { s with phase := 3, error := 1 } else none
  | .connOpen =>
    if s.phase = 2 ∧ s.conns < 256 then some { s with conns := s.conns + 1 } else none
  | .connClose =>
    if s.phase = 2 ∧ s.conns ≥ 1 then some { s with conns := s.conns - 1 } else none
  | .stopClean => if s.phase = 2 ∧ s.conns = 0 then some { s with phase := 3 } else none
  | .stopError =>
    if s.phase = 2 then some { s with phase := 3, conns := 0, error := 1 } else none

/-- The three flag domains followed by all state invariants in declaration order. -/
def invariant (s : State) : Prop :=
  s.enabled ≤ 1 ∧ s.loaded ≤ 1 ∧ s.error ≤ 1 ∧
  s.phase ≤ 3 ∧
  s.conns ≤ 256 ∧
  (s.phase = 0 → s.enabled = 0 ∧ s.loaded = 0 ∧ s.conns = 0 ∧ s.error = 0) ∧
  (s.phase = 1 → s.enabled = 1 ∧ s.loaded = 0 ∧ s.conns = 0 ∧ s.error = 0) ∧
  (s.phase = 2 → s.enabled = 0 ∨ s.loaded = 1) ∧
  (s.conns = 0 ∨ s.phase = 2) ∧
  (s.loaded = 0 ∨ s.enabled = 1) ∧
  (s.error = 0 ∨ s.phase = 3) ∧
  (s.phase = 3 → s.conns = 0) ∧
  (s.phase = 3 → s.error = 1 ∨ s.enabled = 0 ∨ s.loaded = 1)

def edge (s t : State) : Prop :=
  (s.phase = 2 → t.phase = 3 → t.error = 1 ∨ s.conns = 0) ∧
  (s.phase = 2 → t.enabled = s.enabled ∧ t.loaded = s.loaded) ∧
  (s.phase = 3 → t.phase = 3)

def rules : Machine State Action := ⟨step, invariant, edge⟩

instance : DecidablePred rules.invariant := fun s => by
  change Decidable (invariant s)
  unfold invariant
  infer_instance

instance : DecidableRel rules.edge := fun s t => by
  change Decidable (edge s t)
  unfold edge
  infer_instance

/-- The invariant itself is inductive. No additional reachability condition
on a migrated register file is necessary for this particular schema. -/
theorem closed : rules.Closed invariant := by
  refine ⟨fun _ h => h, ?_⟩
  intro s hs a t commit
  change step s a = some t at commit
  change invariant t ∧ edge s t
  cases a <;> simp only [step] at commit
  all_goals
    split at commit
    · cases commit
      simp [invariant, edge] at *
      omega
    · contradiction

theorem resume_safe {s : State} (h : invariant s) : rules.SafeFrom s :=
  rules.resume closed h

theorem safe : rules.SafeFrom initial :=
  resume_safe (by simp [initial, invariant])

private theorem serving (mode count : Nat) (hm : mode ≤ 1) (hc : count ≤ 256) :
    rules.Reach initial ⟨2, mode, mode, count, 0⟩ := by
  induction count with
  | zero =>
    rcases (show mode = 0 ∨ mode = 1 by omega) with rfl | rfl
    · exact rules.run_reachable initial [.startServing]
    · exact rules.run_reachable initial [.beginLoad, .loadOk]
  | succ n ih =>
    apply Machine.Reach.next (a := .connOpen) (ih (by omega))
    simp [rules, step, show n < 256 by omega]

/-- The invariant is exact. Every admissible register tuple has a witness
from a fresh start, including failures at each stage of startup. -/
theorem reachable_iff (s : State) : rules.Reach initial s ↔ invariant s := by
  refine ⟨fun reach => (safe s reach).1, ?_⟩
  intro h
  rcases s with ⟨phase, enabled, loaded, conns, error⟩
  simp [invariant] at h
  rcases (show phase = 0 ∨ phase = 1 ∨ phase = 2 ∨ phase = 3 by omega) with
    rfl | rfl | rfl | rfl
  · have : enabled = 0 ∧ loaded = 0 ∧ conns = 0 ∧ error = 0 := by omega
    rcases this with ⟨rfl, rfl, rfl, rfl⟩
    exact .init
  · have : enabled = 1 ∧ loaded = 0 ∧ conns = 0 ∧ error = 0 := by omega
    rcases this with ⟨rfl, rfl, rfl, rfl⟩
    exact rules.run_reachable initial [.beginLoad]
  · have matchesMode : loaded = enabled := by omega
    have clean : error = 0 := by omega
    subst loaded error
    exact serving enabled conns (by omega) (by omega)
  · have empty : conns = 0 := by omega
    subst conns
    by_cases failed : error = 1
    · subst error
      by_cases persisted : enabled = 1
      · subst enabled
        rcases (show loaded = 0 ∨ loaded = 1 by omega) with rfl | rfl
        · exact rules.run_reachable initial [.beginLoad, .loadError]
        · exact rules.run_reachable initial [.beginLoad, .loadOk, .stopError]
      · have : enabled = 0 ∧ loaded = 0 := by omega
        rcases this with ⟨rfl, rfl⟩
        exact rules.run_reachable initial [.initError]
    · have clean : error = 0 := by omega
      have matchesMode : loaded = enabled := by omega
      subst loaded error
      rcases (show enabled = 0 ∨ enabled = 1 by omega) with rfl | rfl
      · exact rules.run_reachable initial [.startServing, .stopClean]
      · exact rules.run_reachable initial [.beginLoad, .loadOk, .stopClean]

example : rules.run initial [.beginLoad, .loadOk, .connOpen, .stopClean] =
    ⟨2, 1, 1, 1, 0⟩ := by decide

example : rules.run initial [.beginLoad, .loadOk, .connOpen, .connClose, .stopClean] =
    ⟨3, 1, 1, 0, 0⟩ := by decide

example : step ⟨2, 0, 0, 256, 0⟩ .connOpen = none := by decide

end Ultra.Semantics.Redis
