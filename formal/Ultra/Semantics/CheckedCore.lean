import Ultra.Semantics.GenericADT

/-!
# Executable checking and evaluation of a resolved core

This IR admits ill-formed input. Function numbers and local slots are naturals,
source annotations are claims, and a function can call any index including its
own. The checker synthesizes a type for each operand, binding and continuation.
It checks both branches and every function body against the same signature table.
There is no proof argument or elaborator-produced certificate in the evaluator.

Locals are immutable. A call enters a fresh environment with arguments in
declaration order. A binding or return into a caller pushes its result at slot
zero, shifting older slots by one. References name mutable heap cells containing
one 64-bit word. The only way to introduce a reference is allocation. A reference
can be shared, passed to another function or returned to its caller.

The fragment has wrapping arithmetic and signed division with a zero-divisor
fault. The heap grows monotonically and never runs out. Pointer arithmetic,
deallocation, effects, native resource limits and source lowering are outside
this model. Program safety does not imply termination.
-/
namespace Ultra.Semantics.CheckedCore

abbrev Word := BitVec 64

inductive Ty where
  | i64
  | ref
  deriving Repr, DecidableEq

inductive Arg where
  | lit (v : Word)
  | slot (index : Nat)
  deriving Repr

inductive Op where
  | copy (src : Arg)
  | add (left right : Arg)
  | sub (left right : Arg)
  | div (left right : Arg)
  | alloc (initial : Arg)
  | load (cell : Arg)
  | store (cell value : Arg)
  deriving Repr

inductive Term where
  | ret (src : Arg)
  | bind (op : Op) (next : Term)
  | branch (condition : Arg) (yes no : Term)
  | call (function : Nat) (args : List Arg) (next : Term)
  deriving Repr

structure Func where
  params : List Ty
  result : Ty
  body : Term
  deriving Repr

abbrev Program := List Func

def Arg.infer (Γ : List Ty) : Arg → Option Ty
  | .lit _ => some .i64
  | .slot i => Γ[i]?

def accepts (Γ : List Ty) (t : Ty) (a : Arg) : Bool :=
  decide (a.infer Γ = some t)

def Op.infer (Γ : List Ty) : Op → Option Ty
  | .copy a => a.infer Γ
  | .add a b | .sub a b | .div a b =>
    if accepts Γ .i64 a && accepts Γ .i64 b then some .i64 else none
  | .alloc a => if accepts Γ .i64 a then some .ref else none
  | .load a => if accepts Γ .ref a then some .i64 else none
  | .store a b => if accepts Γ .ref a && accepts Γ .i64 b then some .i64 else none

/-- Calls use the callee's declaration, never recursive expansion of its body. -/
def infer (p : Program) (Γ : List Ty) : Term → Option Ty
  | .ret a => a.infer Γ
  | .bind op k => do
    let t ← op.infer Γ
    infer p (t :: Γ) k
  | .branch c y n => do
    let t ← infer p Γ y
    if accepts Γ .i64 c && decide (infer p Γ n = some t) then some t else none
  | .call i args k => do
    let f ← p[i]?
    if GenericADT.check (accepts Γ) f.params args then infer p (f.result :: Γ) k else none

def checksBody (p : Program) (f : Func) : Bool :=
  decide (infer p f.params f.body = some f.result)

/-- The first function is the entry point. Even unreachable bodies are checked. -/
def check (p : Program) : Bool :=
  match p[0]? with
  | none => false
  | some f => f.params.isEmpty && p.all (checksBody p)

inductive Val where
  | word (v : Word)
  | ptr (address : Nat)
  deriving Repr, DecidableEq

abbrev Heap := List Word
abbrev Locals := List Val

inductive Fault where
  | divideByZero
  deriving Repr, DecidableEq

def Arg.eval (ρ : Locals) : Arg → Option Val
  | .lit w => some (.word w)
  | .slot i => ρ[i]?

def Arg.word (ρ : Locals) (a : Arg) : Option Word := do
  let .word w ← a.eval ρ | none
  return w

def Arg.ptr (ρ : Locals) (a : Arg) : Option Nat := do
  let .ptr i ← a.eval ρ | none
  return i

/-- Missing locals, malformed operands and dangling references get stuck.
A valid division instruction may instead produce a defined language fault. -/
def Op.exec (ρ : Locals) (h : Heap) : Op → Option (Except Fault (Heap × Val))
  | .copy a => do return .ok (h, ← a.eval ρ)
  | .add a b => do return .ok (h, .word ((← a.word ρ) + (← b.word ρ)))
  | .sub a b => do return .ok (h, .word ((← a.word ρ) - (← b.word ρ)))
  | .div a b => do
    let x ← a.word ρ
    let y ← b.word ρ
    if y = 0 then return .error .divideByZero
    return .ok (h, .word (x.sdiv y))
  | .alloc a => do return .ok (h ++ [← a.word ρ], .ptr h.length)
  | .load a => do
    let i ← a.ptr ρ
    return .ok (h, .word (← h[i]?))
  | .store a b => do
    let i ← a.ptr ρ
    let w ← b.word ρ
    if i < h.length then return .ok (h.set i w, .word w)
    none

structure Frame where
  locals : Locals
  next : Term
  deriving Repr

structure State where
  body : Term
  locals : Locals
  heap : Heap
  stack : List Frame
  deriving Repr

inductive Event where
  | next (s : State)
  | done (v : Val)
  | fault (f : Fault)
  deriving Repr

/-- One machine step. No inspection of annotations or static typing results. -/
def step (p : Program) (s : State) : Option Event :=
  match s.body with
  | .ret a => do
    let v ← a.eval s.locals
    match s.stack with
    | [] => return .done v
    | fr :: ks => return .next ⟨fr.next, v :: fr.locals, s.heap, ks⟩
  | .bind op k => do
    match ← op.exec s.locals s.heap with
    | .error fault => return .fault fault
    | .ok (h, v) => return .next ⟨k, v :: s.locals, h, s.stack⟩
  | .branch c y n => do
    let w ← c.word s.locals
    return .next {s with body := if w = 0 then n else y}
  | .call i args k => do
    let f ← p[i]?
    let vs ← args.mapM (Arg.eval s.locals)
    return .next ⟨f.body, vs, s.heap, ⟨s.locals, k⟩ :: s.stack⟩

inductive Outcome where
  | done (v : Val)
  | fault (f : Fault)
  | stuck
  | timeout
  | invalid
  deriving Repr, DecidableEq

def drive (p : Program) (s : State) : Nat → Outcome
  | 0 => .timeout
  | fuel + 1 =>
    match step p s with
    | none => .stuck
    | some (.next s') => drive p s' fuel
    | some (.fault f) => .fault f
    | some (.done v) => .done v

def start (f : Func) : State := ⟨f.body, [], [], []⟩

def run (p : Program) (fuel : Nat) : Outcome :=
  match p[0]? with
  | none => .invalid
  | some f => if check p then drive p (start f) fuel else .invalid

end Ultra.Semantics.CheckedCore
