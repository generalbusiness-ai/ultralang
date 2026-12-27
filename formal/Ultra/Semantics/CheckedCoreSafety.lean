import Ultra.Semantics.CheckedCore

/-!
# Safety of the executable checker

A reference is valid only if its address is allocated. The invariant reaches
all the way down the saved call stack. The proof of preservation consequently
has to weaken every suspended environment across heap growth, check argument
arity and types, and put the callee's result into the correct continuation.
-/
namespace Ultra.Semantics.CheckedCore

inductive Fits (size : Nat) : Ty → Val → Prop where
  | word (w : Word) : Fits size .i64 (.word w)
  | ptr {i : Nat} (live : i < size) : Fits size .ref (.ptr i)

abbrev Env (size : Nat) := GenericADT.Fields (Fits size)

variable {m n : Nat} {t r : Ty} {v : Val} {Γ : List Ty} {ρ : Locals}
  {p : Program} {h : Heap} {a : Arg}

theorem Fits.grow (fits : Fits m t v) (more : m ≤ n) : Fits n t v := by
  cases fits with
  | word w => exact .word w
  | ptr live => exact .ptr (Nat.lt_of_lt_of_le live more)

theorem Fits.isRef {i : Nat} (valid : Fits n t (.ptr i)) : t = .ref ∧ i < n := by
  cases valid with
  | ptr live => exact ⟨rfl, live⟩

theorem growEnv (env : Env m Γ ρ) (more : m ≤ n) : Env n Γ ρ := by
  induction env with
  | empty => exact .empty
  | cons valid _ ih => exact .cons (valid.grow more) ih

theorem lookup {i : Nat} (env : Env n Γ ρ) (known : Γ[i]? = some t) :
    ∃ v, ρ[i]? = some v ∧ Fits n t v := by
  induction env generalizing i with
  | empty => simp at known
  | @cons u w rest values fit _ ih =>
    cases i with
    | zero =>
      simp only [List.getElem?_cons_zero, Option.some.injEq] at known
      exact ⟨w, rfl, known ▸ fit⟩
    | succ j => exact ih (by simpa using known : rest[j]? = some t)

theorem arg_sound (env : Env n Γ ρ) (ok : a.infer Γ = some t) :
    ∃ v, a.eval ρ = some v ∧ Fits n t v := by
  cases a with
  | lit w =>
    simp [Arg.infer] at ok
    exact ⟨.word w, rfl, ok ▸ Fits.word w⟩
  | slot i => exact lookup env ok

theorem args_sound {args : List Arg} {ts : List Ty}
    (env : Env n Γ ρ) (ok : GenericADT.check (accepts Γ) ts args) :
    ∃ vs, args.mapM (Arg.eval ρ) = some vs ∧ Env n ts vs := by
  apply GenericADT.constructor_sound _ ok
  intro ty arg valid
  exact arg_sound env (of_decide_eq_true valid)

theorem word_sound (env : Env n Γ ρ) (ok : a.infer Γ = some .i64) :
    ∃ w, a.word ρ = some w := by
  obtain ⟨v, ev, fits⟩ := arg_sound env ok
  cases fits with
  | word w => exact ⟨w, by simp [Arg.word, ev]⟩

theorem ptr_sound (env : Env n Γ ρ) (ok : a.infer Γ = some .ref) :
    ∃ i, a.ptr ρ = some i ∧ i < n := by
  obtain ⟨v, ev, fits⟩ := arg_sound env ok
  cases fits with
  | @ptr i live => exact ⟨i, by simp [Arg.ptr, ev], live⟩

def ZeroDivisor (ρ : Locals) (op : Op) : Prop :=
  ∃ a b x, op = .div a b ∧ a.word ρ = some x ∧ b.word ρ = some 0

/-- Every operation succeeds with a well-typed value on a heap at least
as large, or faults precisely at a division with a zero right operand. -/
theorem operation {op : Op} (env : Env h.length Γ ρ) (ok : op.infer Γ = some t) :
    (∃ h' v, op.exec ρ h = some (.ok (h', v)) ∧ h.length ≤ h'.length ∧ Fits h'.length t v) ∨
    (op.exec ρ h = some (.error .divideByZero) ∧ ZeroDivisor ρ op) := by
  cases op <;> simp [Op.infer, accepts] at ok
  case copy a =>
    obtain ⟨v, ev, fits⟩ := arg_sound env ok
    exact .inl ⟨h, v, by simp [Op.exec, ev], Nat.le_refl _, fits⟩
  case add a b =>
    obtain ⟨⟨left, right⟩, rfl⟩ := ok
    obtain ⟨x, ex⟩ := word_sound env left
    obtain ⟨y, ey⟩ := word_sound env right
    exact .inl ⟨h, .word (x + y), by simp [Op.exec, ex, ey], Nat.le_refl _, .word _⟩
  case sub a b =>
    obtain ⟨⟨left, right⟩, rfl⟩ := ok
    obtain ⟨x, ex⟩ := word_sound env left
    obtain ⟨y, ey⟩ := word_sound env right
    exact .inl ⟨h, .word (x - y), by simp [Op.exec, ex, ey], Nat.le_refl _, .word _⟩
  case div a b =>
    obtain ⟨⟨left, right⟩, rfl⟩ := ok
    obtain ⟨x, ex⟩ := word_sound env left
    obtain ⟨y, ey⟩ := word_sound env right
    by_cases zero : y = 0#64
    · subst y
      exact .inr ⟨by simp [Op.exec, ex, ey], a, b, x, rfl, ex, ey⟩
    · exact .inl ⟨h, .word (x.sdiv y), by simp [Op.exec, ex, ey, zero], Nat.le_refl _, .word _⟩
  case alloc a =>
    obtain ⟨valid, rfl⟩ := ok
    obtain ⟨w, ev⟩ := word_sound env valid
    exact .inl ⟨h ++ [w], .ptr h.length, by simp [Op.exec, ev], by simp, .ptr (by simp)⟩
  case load a =>
    obtain ⟨valid, rfl⟩ := ok
    obtain ⟨i, ev, live⟩ := ptr_sound env valid
    exact .inl ⟨h, .word h[i], by simp [Op.exec, ev, live], Nat.le_refl _, .word _⟩
  case store a b =>
    obtain ⟨⟨cell, value⟩, rfl⟩ := ok
    obtain ⟨i, ev, live⟩ := ptr_sound env cell
    obtain ⟨w, ew⟩ := word_sound env value
    exact .inl ⟨h.set i w, .word w, by simp [Op.exec, ev, ew, live], by simp, .word _⟩

theorem checked_body {i : Nat} {f : Func} (well : check p)
    (atIndex : p[i]? = some f) : infer p f.params f.body = some f.result := by
  unfold check at well
  split at well
  · contradiction
  · have bodies := (Bool.and_eq_true _ _).mp well |>.2
    exact of_decide_eq_true (List.all_eq_true.mp bodies f (List.mem_of_getElem? atIndex))

/-- Stack input is the return type of the running frame. Stack output
is the result promised by the original entry point. -/
inductive Stack (p : Program) (size : Nat) : List Frame → Ty → Ty → Prop where
  | halt {t : Ty} : Stack p size [] t t
  | save {Γ : List Ty} {ρ : Locals} {r : Ty} {next : Term} {ks : List Frame} {input output : Ty}
      (env : Env size Γ ρ)
      (body : infer p (input :: Γ) next = some output)
      (rest : Stack p size ks output r) :
      Stack p size (⟨ρ, next⟩ :: ks) input r

theorem Stack.grow {ks : List Frame} (stack : Stack p m ks t r) (more : m ≤ n) :
    Stack p n ks t r := by
  induction stack with
  | halt => exact .halt
  | save env body _ ih => exact .save (growEnv env more) body ih

def Typed (p : Program) (r : Ty) (s : State) : Prop :=
  ∃ Γ t, infer p Γ s.body = some t ∧ Env s.heap.length Γ s.locals ∧
    Stack p s.heap.length s.stack t r

def SafeEvent (p : Program) (r : Ty) (s : State) : Event → Prop
  | .next next => Typed p r next ∧ s.heap.length ≤ next.heap.length
  | .done v => Fits s.heap.length r v
  | .fault .divideByZero => ∃ op k, s.body = .bind op k ∧ ZeroDivisor s.locals op

/-- One step is defined and preserves the invariant, completes with the
promised result, or reports a division fault justified by actual operands. -/
theorem step_sound {s : State} (well : check p) (typed : Typed p r s) :
    ∃ event, step p s = some event ∧ SafeEvent p r s event := by
  obtain ⟨body, ρ, h, stack⟩ := s
  obtain ⟨Γ, t, bodyOK, env, stackOK⟩ := typed
  cases body <;> simp only [infer] at bodyOK
  case ret a =>
    obtain ⟨v, ev, fits⟩ := arg_sound env bodyOK
    cases stackOK with
    | halt => exact ⟨.done v, by simp [step, ev], fits⟩
    | @save ctx vals result next ks input output frame rest more =>
      exact ⟨.next ⟨next, v :: vals, h, ks⟩, by simp [step, ev],
        ⟨t :: ctx, output, rest, .cons fits frame, more⟩, Nat.le_refl _⟩
  case bind op k =>
    simp [Option.bind_eq_some_iff] at bodyOK
    obtain ⟨u, ok, next⟩ := bodyOK
    rcases operation env ok with ⟨h', v, ev, more, fits⟩ | ⟨ev, zero⟩
    · exact ⟨.next ⟨k, v :: ρ, h', stack⟩, by simp [step, ev],
        ⟨u :: Γ, t, next, .cons fits (growEnv env more), stackOK.grow more⟩, more⟩
    · exact ⟨.fault .divideByZero, by simp [step, ev], op, k, rfl, zero⟩
  case branch c y n =>
    simp [accepts, Option.bind_eq_some_iff] at bodyOK
    obtain ⟨yes, cond, no⟩ := bodyOK
    obtain ⟨w, ev⟩ := word_sound env cond
    exact ⟨.next ⟨if w = 0 then n else y, ρ, h, stack⟩, by simp [step, ev],
      ⟨Γ, t, by split <;> assumption, env, stackOK⟩, Nat.le_refl _⟩
  case call i args k =>
    simp [Option.bind_eq_some_iff] at bodyOK
    obtain ⟨f, found, params, next⟩ := bodyOK
    obtain ⟨vs, ev, fits⟩ := args_sound env params
    exact ⟨.next ⟨f.body, vs, h, ⟨ρ, k⟩ :: stack⟩, by simp [step, found, ev],
      ⟨f.params, f.result, checked_body well found, fits, .save env next stackOK⟩, Nat.le_refl _⟩

variable {s s' initial : State} {f : Func} {fuel elapsed : Nat}

/-- Every well-typed configuration has a step, return, or defined fault. -/
theorem progress (well : check p) (typed : Typed p r s) : step p s ≠ none := by
  obtain ⟨event, took, _⟩ := step_sound well typed
  simp [took]

/-- The same global result is promised after a step, even if the active
function now has a different return type. No address has disappeared. -/
theorem preservation (well : check p) (typed : Typed p r s)
    (took : step p s = some (.next s')) :
    Typed p r s' ∧ s.heap.length ≤ s'.heap.length := by
  obtain ⟨event, actual, good⟩ := step_sound well typed
  rw [took] at actual
  cases actual
  exact good

theorem entry (well : check p) : ∃ f, p[0]? = some f ∧ Typed p f.result (start f) := by
  have verified := well
  unfold check at verified
  split at verified
  · contradiction
  next main found =>
    have body := checked_body well found
    have empty : main.params = [] := by simpa using ((Bool.and_eq_true _ _).mp verified).1
    rw [empty] at body
    exact ⟨main, found, [], main.result, body, .empty, .halt⟩

/-- A trace of exactly n continuing steps. A return or fault consumes a
separate step in the interpreter. -/
inductive Steps (p : Program) (initial : State) : Nat → State → Prop where
  | zero : Steps p initial 0 initial
  | more {k : Nat} {before after : State} (history : Steps p initial k before)
      (took : step p before = some (.next after)) : Steps p initial (k + 1) after

theorem reachable (well : check p) (typed : Typed p r initial)
    (history : Steps p initial elapsed s) :
    Typed p r s ∧ initial.heap.length ≤ s.heap.length := by
  induction history with
  | zero => exact ⟨typed, Nat.le_refl _⟩
  | more _ took ih =>
    have safe := preservation well ih.1 took
    exact ⟨safe.1, Nat.le_trans ih.2 safe.2⟩

/-- The result includes a realizable trace. A timeout requires *all* supplied
steps to have run and the next step to exist, even for infinite recursion. -/
def Accounted (p : Program) (initial : State) (r : Ty) (budget : Nat) : Outcome → Prop
  | .stuck | .invalid => False
  | .timeout => ∃ s, Steps p initial budget s ∧ Typed p r s ∧ step p s ≠ none
  | .done v => ∃ k s, k < budget ∧ Steps p initial k s ∧
      step p s = some (.done v) ∧ Fits s.heap.length r v
  | .fault fault => ∃ k s op next, k < budget ∧ Steps p initial k s ∧
      step p s = some (.fault fault) ∧ s.body = .bind op next ∧ ZeroDivisor s.locals op

theorem drive_sound (well : check p) (typed : Typed p r s)
    (history : Steps p initial elapsed s) (budget : Nat) :
    Accounted p initial r (elapsed + budget) (drive p s budget) := by
  induction budget generalizing elapsed s with
  | zero => exact ⟨s, history, typed, progress well typed⟩
  | succ n ih =>
    obtain ⟨event, took, good⟩ := step_sound well typed
    rw [drive, took]
    cases event with
    | next next =>
      have ok := ih good.1 (history.more took)
      rw [show elapsed + 1 + n = elapsed + (n + 1) by omega] at ok
      exact ok
    | done value => exact ⟨elapsed, s, by omega, history, took, good⟩
    | fault fault =>
      cases fault
      obtain ⟨op, next, body, zero⟩ := good
      exact ⟨elapsed, s, op, next, by omega, history, took, body, zero⟩

/-- End-to-end theorem for the executable algorithm on raw syntax. No
well-typed initial stack or body is supplied by the caller. -/
theorem run_sound (well : check p) :
    ∃ main, p[0]? = some main ∧ ∀ fuel,
      Accounted p (start main) main.result fuel (run p fuel) := by
  obtain ⟨main, found, typed⟩ := entry well
  refine ⟨main, found, fun n => ?_⟩
  have safe := drive_sound well typed .zero n
  simpa [run, found, well] using safe

theorem never_stuck (well : check p) (budget : Nat) :
    run p budget ≠ .stuck ∧ run p budget ≠ .invalid := by
  obtain ⟨_, _, sound⟩ := run_sound well
  have safe := sound budget
  constructor <;> intro bad <;> rw [bad] at safe <;> exact safe

/-- An integer result can never stand in for a reference. When evaluation
returns a pointer, the final memory actually contains a cell at that index. -/
theorem reference_result {i : Nat} (well : check p) (main : p[0]? = some f)
    (ret : run p fuel = .done (.ptr i)) :
    f.result = .ref ∧ ∃ k s, k < fuel ∧ Steps p (start f) k s ∧
      step p s = some (.done (.ptr i)) ∧ i < s.heap.length := by
  obtain ⟨entryFn, found, all⟩ := run_sound well
  rw [main] at found
  cases found
  have sound := all fuel
  rw [ret] at sound
  obtain ⟨k, s, bound, history, result, fits⟩ := sound
  exact ⟨fits.isRef.1, k, s, bound, history, result, fits.isRef.2⟩

namespace Witness

/-- The caller's saved reference survives a recursive call. Each recursive
level increases its cell by one. The base case allocates a *different* cell
and passes its reference back through every frame. -/
def bump : Func :=
  ⟨[.i64, .ref], .ref,
    .branch (.slot 0)
      (.bind (.sub (.slot 0) (.lit 1)) <|
       .bind (.load (.slot 2)) <|
       .bind (.add (.slot 0) (.lit 1)) <|
       .bind (.store (.slot 4) (.slot 0)) <|
       .call 1 [.slot 3, .slot 5] (.ret (.slot 0)))
      (.bind (.alloc (.lit 99)) (.ret (.slot 0)))⟩

def counters : Program :=
  [⟨[], .i64, .bind (.alloc (.lit 40)) <|
    .call 1 [.lit 2, .slot 0] <|
    .bind (.load (.slot 1)) (.ret (.slot 0))⟩, bump]

example : check counters = true := by decide
example : run counters 20 = .timeout := by decide
example : run counters 21 = .done (.word 42) := by decide

/-- Mutual recursion terminates even though neither index precedes all callers. -/
def parity (n : Word) : Program :=
  [⟨[], .i64, .call 1 [.lit n] (.ret (.slot 0))⟩,
   ⟨[.i64], .i64, .branch (.slot 0)
     (.bind (.sub (.slot 0) (.lit 1)) (.call 2 [.slot 0] (.ret (.slot 0))))
     (.ret (.lit 1))⟩,
   ⟨[.i64], .i64, .branch (.slot 0)
     (.bind (.sub (.slot 0) (.lit 1)) (.call 1 [.slot 0] (.ret (.slot 0))))
     (.ret (.lit 0))⟩]

example : run (parity 3) 32 = .done (.word 0) := by decide
example : run (parity 4) 32 = .done (.word 1) := by decide

def forever : Func := ⟨[], .i64, .call 0 [] (.ret (.slot 0))⟩

/-- Recursion is admitted without any claim that all calls terminate. -/
theorem infinite (budget : Nat) : run [forever] budget = .timeout := by
  have loop (stack : List Frame) :
      drive [forever] ⟨forever.body, [], [], stack⟩ budget = .timeout := by
    induction budget generalizing stack with
    | zero => rfl
    | succ n ih => exact ih (⟨[], .ret (.slot 0)⟩ :: stack)
  exact loop []

def quotient (x y : Word) : Program :=
  [⟨[], .i64, .call 1 [.lit x, .lit y] (.ret (.slot 0))⟩,
   ⟨[.i64, .i64], .i64, .bind (.div (.slot 0) (.slot 1)) (.ret (.slot 0))⟩]

example : run (quotient 7 0) 8 = .fault .divideByZero := by decide
example : run (quotient (-7) 2) 8 = .done (.word (-3)) := by decide

/-- An unchecked program can genuinely get stuck. The same raw term is
rejected by the executable checker before it can touch the heap. -/
def forged : Func := ⟨[], .i64, .bind (.load (.lit 0)) (.ret (.slot 0))⟩

example : drive [forged] (start forged) 8 = .stuck := by decide
example : run [forged] 8 = .invalid := by decide
example : check [⟨[], .i64, .ret (.lit 0)⟩, forged] = false := by decide
example : check [⟨[], .ref, .ret (.lit 0)⟩] = false := by decide
example : check [⟨[], .i64, .branch (.lit 1) (.ret (.lit 0)) (.ret (.slot 3))⟩] = false := by decide
example : check [⟨[], .i64, .bind (.alloc (.lit 0)) <|
  .branch (.lit 1) (.ret (.lit 1)) (.ret (.slot 0))⟩] = false := by decide
example : check [⟨[], .i64, .call 2 [] (.ret (.slot 0))⟩] = false := by decide
example : check [⟨[], .ref, .call 1 [.lit 5] (.ret (.slot 0))⟩, bump] = false := by decide
example : check [⟨[], .ref, .call 1 [.lit 0, .lit 0] (.ret (.slot 0))⟩, bump] = false := by decide
example : check [⟨[], .i64, .bind (.alloc (.lit 0)) <|
  .bind (.add (.slot 0) (.lit 1)) (.ret (.slot 0))⟩] = false := by decide
example : check [⟨[], .i64, .bind (.alloc (.lit 0)) <|
  .bind (.store (.slot 0) (.slot 0)) (.ret (.slot 0))⟩] = false := by decide

end Witness
end Ultra.Semantics.CheckedCore
