import Ultra.Semantics.Effects

/-!
Executable check for the native builtin descriptions. A memory operation
permitted on a loan must be covered by the closed primitive effect mask.
This does not assume that every primitive is safe on a loan. Zero access
means that the loan checker refuses it, even when its effects are known.
-/
namespace Ultra.Semantics.Primitive
open Effects

def effects (w : Nat) : Mask := BitVec.ofNat 64 (w % 64)

def access (w i : Nat) : Nat :=
  if w.testBit 15 then 1 else if i < 3 then (w >>> (6 + 2*i)) % 4 else 0

def required (right : Nat) : Mask :=
  match right with
  | 1 => 1
  | 2 => 3
  | 3 => 7
  | _ => 0

def covers (w i : Nat) : Bool :=
  let need := required (access w i)
  (need &&& close (effects w)) == need

def valid (w : Nat) : Bool :=
  w < 65536 && covers w 0 && covers w 1 && covers w 2 && covers w 3 &&
    (!w.testBit 12 || access w 0 == 1) && !(w.testBit 13 && w.testBit 14)

/-- All argument positions above 2 have the same conservative classification. -/
theorem access_allowed {w : Nat} (ok : valid w) (i : Nat) :
    Allowed (required (access w i)) (close (effects w)) := by
  simp only [valid, Bool.and_eq_true] at ok
  obtain ⟨⟨⟨⟨⟨⟨_, a⟩, b⟩, c⟩, d⟩, _⟩, _⟩ := ok
  have h : covers w i = true := by
    match i with
    | 0 => exact a
    | 1 => exact b
    | 2 => exact c
    | k + 3 =>
      have eq : access w (k + 3) = access w 3 := by simp [access, show ¬ k + 3 < 3 by omega]
      simpa only [covers, eq] using d
  exact (mask_iff _ _).mp (eq_of_beq h)

/-- Compose the local classifier check with the caller's declared bound. -/
theorem caller_access {w : Nat} {bound : Mask} (ok : valid w)
    (call : Allowed (close (effects w)) bound) (i : Nat) :
    Allowed (required (access w i)) bound :=
  (access_allowed ok i).trans call

theorem alias_reads_owner {w : Nat} (ok : valid w) (alias : w.testBit 12 = true) :
    access w 0 = 1 := by
  simp [valid, alias] at ok
  exact ok.1.2

end Ultra.Semantics.Primitive
