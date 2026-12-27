import Ultra.Semantics.CheckedCoreWire

/-!
# From mutable word slots to immutable checked bindings

The accepted instruction shapes in lib/compiler/checked_bridge.ultra use
opcodes 1 (constant), 2 (copy), 3 (add), 4 (subtract) and a final 30
(return). This model starts after shape, frame and signature checks. The
source evaluator reads and overwrites word slots. The independent projection
uses only indices, with no knowledge of the actual words. A successful
projection gives a checked two-function program returning the same word.

The theorem concerns these resolved instructions and core terms. Relating
production instruction decoding, serialized words and native execution to
them remains a conformance check.
-/
namespace Ultra.Semantics.CheckedBridge

open CheckedCore

/-- A zero timestamp means the native slot is uninitialized. Each write
    pushes a binding at index zero in the core and records the new depth. -/
def readSlot (locals : Locals) (birth : Nat → Nat) (slot : Nat) : Option Val :=
  if birth slot = 0 ∨ birth slot > locals.length then none
  else locals[locals.length - birth slot]?

/-- The stack translation implements destructive assignment. Reading the
    overwritten slot returns the new value. Every other read, including
    an uninitialized slot or an earlier copy, gives exactly the old answer. -/
theorem write_slot (locals : Locals) (birth : Nat → Nat) (dst src : Nat) (v : Val)
    (bounded : ∀ slot, birth slot ≤ locals.length) :
    readSlot (v :: locals) (fun i => if i = dst then locals.length + 1 else birth i) src =
      if src = dst then some v else readSlot locals birth src := by
  by_cases hit : src = dst
  · simp [readSlot, hit]
  · have old := bounded src
    have shift : locals.length + 1 - birth src = locals.length - birth src + 1 := by omega
    have fresh : birth src ≤ locals.length + 1 := by omega
    simp [readSlot, hit, shift, Nat.not_lt_of_ge old, Nat.not_lt_of_ge fresh]

inductive Rhs where
  | const (value : Word)
  | copy (src : Nat)
  | add (left right : Nat)
  | sub (left right : Nat)
  deriving Repr

inductive Code where
  | ret (src : Nat)
  | assign (dst : Nat) (rhs : Rhs) (next : Code)
  deriving Repr

abbrev Store := Nat → Option Word
abbrev Births := Nat → Nat

def write (s : Nat → α) (dst : Nat) (value : α) := fun i => if i = dst then value else s i

def Rhs.eval (s : Store) : Rhs → Option Word
  | .const v => some v
  | .copy i => s i
  | .add x y => do return (← s x) + (← s y)
  | .sub x y => do return (← s x) - (← s y)

def eval (s : Store) : Code → Option Word
  | .ret i => s i
  | .assign dst rhs next => do
    let v ← rhs.eval s
    eval (write s dst (some v)) next

def read (depth : Nat) (b : Births) (i : Nat) : Option Arg :=
  if b i = 0 ∨ b i > depth then none else some (.slot (depth - b i))

def Rhs.lower (d : Nat) (b : Births) : Rhs → Option Op
  | .const v => some (.copy (.lit v))
  | .copy i => do return .copy (← read d b i)
  | .add x y => do return .add (← read d b x) (← read d b y)
  | .sub x y => do return .sub (← read d b x) (← read d b y)

def lower (d : Nat) (b : Births) : Code → Option Term
  | .ret i => do return .ret (← read d b i)
  | .assign dst rhs next => do
    let op ← rhs.lower d b
    let rest ← lower (d + 1) (write b dst (d + 1)) next
    return .bind op rest

/-- A slot is either uninitialized on both sides or denotes the same word.
    A stale binding below the newest write may remain on the core stack. -/
structure Agrees (s : Store) (b : Births) (ρ : Locals) : Prop where
  bounded : ∀ i, b i ≤ ρ.length
  lookup : ∀ i, readSlot ρ b i = (s i).map Val.word

variable {s : Store} {b : Births} {ρ : Locals}

theorem Agrees.push (h : Agrees s b ρ) (dst : Nat) (v : Word) :
    Agrees (write s dst (some v)) (write b dst (ρ.length + 1)) (.word v :: ρ) := by
  constructor
  · intro i
    have := h.bounded i
    simp only [write, List.length_cons]
    split <;> omega
  · intro i
    unfold write
    rw [write_slot ρ b dst i _ h.bounded]
    split <;> simp [h.lookup]

abbrev context (n : Nat) := List.replicate n Ty.i64

theorem Agrees.read_ok (h : Agrees s b ρ) {i : Nat} {a : Arg}
    (ok : read ρ.length b i = some a) :
    ∃ v, s i = some v ∧ a.infer (context ρ.length) = some .i64 ∧ a.eval ρ = some (.word v) := by
  unfold read at ok
  split at ok
  · contradiction
  next valid =>
    cases ok
    have index : ρ.length - b i < ρ.length := by omega
    have lookup := h.lookup i
    simp only [readSlot, ite_eq_right valid] at lookup
    cases word : s i with
    | none => simp [word, index] at lookup
    | some v =>
      refine ⟨v, rfl, by simp [Arg.infer, context, index], ?_⟩
      simpa [Arg.eval, word] using lookup

theorem Agrees.operation (h : Agrees s b ρ) {rhs : Rhs} {op : Op}
    (ok : rhs.lower ρ.length b = some op) :
    ∃ v, rhs.eval s = some v ∧ op.infer (context ρ.length) = some .i64 ∧
      ∀ heap, op.exec ρ heap = some (.ok (heap, .word v)) := by
  cases rhs with
  | const v =>
    simp [Rhs.lower] at ok
    subst op
    exact ⟨v, rfl, rfl, fun _ => rfl⟩
  | copy i =>
    simp [Rhs.lower, Option.bind_eq_some_iff] at ok
    obtain ⟨a, ha, rfl⟩ := ok
    obtain ⟨v, hv, ht, he⟩ := h.read_ok ha
    exact ⟨v, hv, ht, by simp [Op.exec, he]⟩
  | add x y | sub x y =>
    simp [Rhs.lower, Option.bind_eq_some_iff] at ok
    obtain ⟨a, ha, c, hc, rfl⟩ := ok
    obtain ⟨u, hu, ta, ea⟩ := h.read_ok ha
    obtain ⟨v, hv, tc, ec⟩ := h.read_ok hc
    simp [Rhs.eval, hu, hv, Op.infer, accepts, ta, tc, Op.exec, Arg.word, ea, ec]

def Code.writes : Code → Nat
  | .ret _ => 0
  | .assign _ _ next => next.writes + 1

/-- The entry function returns the callee's result, pushed at index zero. -/
def resumeCaller : Term := .ret (.slot 0)

/-- One transition per assignment, followed by the callee and caller
    returns. Both operands are read before the overwrite, even for x = x + x. -/
theorem simulate (p : Program) (code : Code) (h : Agrees s b ρ) {body : Term}
    (ok : lower ρ.length b code = some body) :
    ∃ v, eval s code = some v ∧ infer p (context ρ.length) body = some .i64 ∧
      ∀ heap fuel, drive p ⟨body, ρ, heap, [⟨[], resumeCaller⟩]⟩
        (fuel + code.writes + 2) = .done (.word v) := by
  induction code generalizing s b ρ body with
  | ret i =>
    simp [lower, Option.bind_eq_some_iff] at ok
    obtain ⟨a, ha, rfl⟩ := ok
    obtain ⟨v, hv, ht, he⟩ := h.read_ok ha
    refine ⟨v, hv, ht, ?_⟩
    intro heap fuel
    rw [drive]
    simp [step, he]
    rfl
  | assign dst rhs next ih =>
    simp [lower, Option.bind_eq_some_iff] at ok
    obtain ⟨op, ho, rest, hr, rfl⟩ := ok
    obtain ⟨v, hv, ht, he⟩ := h.operation ho
    obtain ⟨w, hw, checked, done⟩ := ih (h.push dst v) hr
    refine ⟨w, by simp [eval, hv, hw], ?_, ?_⟩
    · simp only [infer, ht]
      simpa [context, List.replicate_succ] using checked
    · intro heap fuel
      rw [drive]
      simp [step, he, Code.writes]
      exact done heap fuel

/-- Initial argument i is at core index i, hence its birth is depth - i.
    Truncated subtraction leaves all other slots uninitialized. -/
theorem inputs (args : List Word) :
    Agrees (fun i => args[i]?) (fun i => args.length - i) (args.map Val.word) := by
  constructor
  · intro i
    simp
  · intro i
    by_cases present : i < args.length
    · have eq : args.length - (args.length - i) = i := by omega
      simp [readSlot, eq, Nat.ne_of_gt (Nat.sub_pos_of_lt present), Nat.not_lt_of_ge (Nat.sub_le args.length i)]
    · have absent : args.length ≤ i := Nat.le_of_not_gt present
      simp [readSlot, absent]

def wrap (args : List Word) (body : Term) : Program :=
  [⟨[], .i64, .call 1 (args.map Arg.lit) resumeCaller⟩, ⟨context args.length, .i64, body⟩]

private theorem literals (args : List Word) :
    GenericADT.check (accepts []) (context args.length) (args.map Arg.lit) = true ∧
    (args.map Arg.lit).mapM (Arg.eval []) = some (args.map Val.word) := by
  induction args with
  | nil => exact ⟨rfl, rfl⟩
  | cons v vs ih =>
    simp only [context] at *
    simp [List.replicate_succ, GenericADT.check, accepts, Arg.infer,
      List.mapM_cons, Arg.eval, ih.1, ih.2]

/-- Successful projection alone suffices for the checked machine to
    accept and return the mutable evaluator's result on any list of words.
    One extra step enters the projected function. -/
theorem run_lowered (args : List Word) (code : Code) {body : Term}
    (ok : lower args.length (fun i => args.length - i) code = some body) :
    ∃ v, eval (fun i => args[i]?) code = some v ∧ check (wrap args body) = true ∧
      ∀ fuel, run (wrap args body) (fuel + code.writes + 3) = .done (.word v) := by
  obtain ⟨v, hv, checked, done⟩ :=
    simulate (wrap args body) code (inputs args) (body := body) (by simpa using ok)
  obtain ⟨valid, values⟩ := literals args
  have accepted : check (wrap args body) = true := by
    simp only [List.length_map] at checked
    simp [wrap, check, checksBody, infer, valid, resumeCaller, Arg.infer] at checked ⊢
    exact checked
  refine ⟨v, hv, accepted, ?_⟩
  intro fuel
  rw [run, accepted]
  simp only [wrap, List.getElem?_cons_zero, ↓reduceIte, start]
  rw [drive]
  simp [step, values]
  exact done [] fuel

/-- Reading an uninitialized slot at any point forces projection to fail. -/
theorem uninitialized_rejected (args : List Word) (code : Code)
    (bad : eval (fun i => args[i]?) code = none) :
    lower args.length (fun i => args.length - i) code = none := by
  cases projected : lower args.length (fun i => args.length - i) code with
  | none => rfl
  | some body =>
    obtain ⟨_, result, _⟩ := run_lowered args code projected
    rw [bad] at result
    contradiction

open CheckedCore.Wire

private theorem body_length (code : Code) {n : Nat} {body : Term}
    (ok : lower n b code = some body) :
    code.writes + 3 ≤ (putTerm body).length := by
  induction code generalizing n b body with
  | ret i =>
    simp [lower, Option.bind_eq_some_iff] at ok
    obtain ⟨a, _, rfl⟩ := ok
    cases a <;> simp [Code.writes, putTerm, putArg]
  | assign dst rhs next ih =>
    simp [lower, Option.bind_eq_some_iff] at ok
    obtain ⟨op, _, rest, hr, rfl⟩ := ok
    have enough := ih hr
    have nonempty : 0 < (putOp op).length := by cases op <;> simp [putOp]
    simp only [Code.writes, putTerm, List.length_append]
    omega

/-- The conformance harness uses the word count as fuel. Even the
    projected body by itself provides enough words to cover both returns
    and the entry call. Lengths and indices must fit in signed wire words. -/
theorem wire_run (args : List Word) (code : Code) {body : Term} {ws : Words}
    (ok : lower args.length (fun i => args.length - i) code = some body)
    (range : representable ws) (encoded : encode (wrap args body) = ws) :
    decode ws = some (wrap args body) ∧ verify ws ∧
    ∃ v, eval (fun i => args[i]?) code = some v ∧
      run (wrap args body) ws.length = .done (.word v) := by
  obtain ⟨v, hv, checked, done⟩ := run_lowered args code ok
  refine ⟨decode_iff.mpr ⟨range, encoded⟩,
    verify_iff.mpr ⟨range, _, encoded, checked⟩, v, hv, ?_⟩
  have enough : code.writes + 3 ≤ ws.length := by
    have := body_length code ok
    rw [← encoded]
    simp only [encode, wrap, List.flatMap_cons, List.flatMap_nil, putFunc,
      List.length_cons, List.length_append]
    omega
  have budget : ws.length - (code.writes + 3) + code.writes + 3 = ws.length := by omega
  simpa only [budget] using done (ws.length - (code.writes + 3))

end Ultra.Semantics.CheckedBridge
