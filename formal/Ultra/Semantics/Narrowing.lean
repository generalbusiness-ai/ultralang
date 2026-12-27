/-!
# Eliding a redundant signed return conversion

A normalized i8, i16 or i32 value occupies a signed 64-bit word. The native
lowering shifts left and then arithmetically right. At a terminal pair,
the only observable value is the result of the second shift. A certified
interval for the source can justify returning the original word directly.

The range certificate, block boundaries, operand matching and jump
relocation are hypotheses about the native pass. No type assumption is
made about raw ABI inputs or any other unnormalized word.
-/
namespace Ultra.Semantics.Narrowing

abbrev Word := BitVec 64

def fits (lo hi : Int) (shift : Nat) : Bool :=
  decide (lo ≤ hi ∧
    ((shift = 56 ∧ -128 ≤ lo ∧ hi ≤ 127) ∨
     (shift = 48 ∧ -32768 ≤ lo ∧ hi ≤ 32767) ∨
     (shift = 32 ∧ -2147483648 ≤ lo ∧ hi ≤ 2147483647)))

def extend (x : Word) (shift : Nat) : Word := (x <<< shift).sshiftRight shift

theorem return_original {x : Word} {lo hi : Int} {shift : Nat}
    (inside : lo ≤ x.toInt ∧ x.toInt ≤ hi) (checked : fits lo hi shift = true) :
    extend x shift = x := by
  rw [fits, decide_eq_true_eq] at checked
  have noWrap : (x.toInt * 2 ^ shift).bmod (2 ^ 64) = x.toInt * 2 ^ shift := by
    apply Int.bmod_eq_of_le_mul_two <;>
      rcases checked.2 with ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, _⟩ <;> omega
  apply BitVec.eq_of_toInt_eq
  rw [extend, BitVec.toInt_sshiftRight, BitVec.toInt_shiftLeft_eq_toInt_shiftLeft_bmod,
    Int.shiftLeft_eq, noWrap, Int.shiftRight_eq_div_pow, Int.natCast_pow]
  exact Int.mul_ediv_cancel _ (Int.ne_of_gt (Int.pow_pos (by decide)))

-- Without an interval proof a value at the first excluded point changes.
example : extend (128#64) 56 ≠ 128#64 := by decide
example : fits (-128) 128 56 = false := by decide

end Ultra.Semantics.Narrowing
