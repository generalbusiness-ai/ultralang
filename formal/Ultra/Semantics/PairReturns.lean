/-!
Scalar replacement of a nonescaping two-word enum in the shared IR.

The producer has already evaluated once, the result dominates its uses,
and a fresh pair of locals is available. Renumber them 0 and 1. Old slots
are shifted by two. The field offsets in the source are byte offsets.
Compare the caller's observations, including branches, traps and timeouts.
This does not verify dominance analysis, producer inlining, instruction
decoding, resource exhaustion or the machine code emitted by a backend.
-/
namespace Ultra.Semantics.PairReturns

abbrev Word := BitVec 64
abbrev Frame := Nat → Word

structure Pair where
  tag : Word
  payload : Word

def extend (p : Pair) (r : Frame) : Frame
  | 0 => p.tag
  | 1 => p.payload
  | n + 2 => r n

def put (r : Frame) (dst : Nat) (v : Word) : Frame :=
  fun i => if i = dst then v else r i

theorem write_fresh (p : Pair) (r : Frame) (dst : Nat) (v : Word) :
    put (extend p r) (dst+2) v = extend p (put r dst v) := by
  funext i
  match i with
  | 0 | 1 => rfl
  | n+2 => simp [extend, put]

inductive Op where
  | load (dst offset : Nat)
  | move (dst src : Nat)
  | add (dst x y : Nat)
  | zero (src target : Nat)
  | done (src : Nat)
  | escape
  | trap

/-- Refuse observations of the address and non-field offsets. -/
def lower : Op → Option Op
  | .load d 0 => some (.move (d+2) 0)
  | .load d 8 => some (.move (d+2) 1)
  | .move d s => some (.move (d+2) (s+2))
  | .add d x y => some (.add (d+2) (x+2) (y+2))
  | .zero s t => some (.zero (s+2) t)
  | .done s => some (.done (s+2))
  | .trap => some .trap
  | _ => none

inductive Observation where
  | value (v : Word)
  | timeout | fault | escaped
  deriving DecidableEq

abbrev Program := Nat → Op

def run (code : Program) (object : Option Pair) : Nat → Nat → Frame → Observation
  | 0, _, _ => .timeout
  | fuel+1, pc, r =>
    match code pc with
    | .load d off =>
      match object, off with
      | some pair, 0 => run code object fuel (pc+1) (put r d pair.tag)
      | some pair, 8 => run code object fuel (pc+1) (put r d pair.payload)
      | _, _ => .fault
    | .move d s => run code object fuel (pc+1) (put r d (r s))
    | .add d x y => run code object fuel (pc+1) (put r d (r x + r y))
    | .zero s t => run code object fuel (if r s = 0 then t else pc+1) r
    | .done s => .value (r s)
    | .trap => .fault
    | .escape => .escaped

/-- For every step budget and every initial frame, the transformed caller
makes the same observation without a result object, even around a loop. -/
theorem preserves {src dst : Program} (ok : ∀ i, lower (src i) = some (dst i))
    (p : Pair) (fuel pc : Nat) (r : Frame) :
    run dst none fuel pc (extend p r) = run src (some p) fuel pc r := by
  induction fuel generalizing pc r with
  | zero => rfl
  | succ n ih =>
    have h := ok pc
    unfold lower at h
    split at h <;> simp only [Option.some.injEq, reduceCtorEq] at h <;>
      first | contradiction | skip
    all_goals
      rename_i heq
      simp only [run, heq, ← h, write_fresh, extend, ih] <;> rfl

theorem address_visible {src dst : Program} (ok : ∀ i, lower (src i) = some (dst i)) :
    ∀ pc, src pc ≠ .escape := by
  intro pc h
  have e := ok pc
  simp [h, lower] at e

end Ultra.Semantics.PairReturns
