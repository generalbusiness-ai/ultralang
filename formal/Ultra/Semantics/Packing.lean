/-!
# Register widths in the model checker

Both the visited key and the BFS queue use this field rule. Singleton
registers retain their declared value. A narrow field holds the offset
from the lower endpoint, reduced modulo 2^width. If
signed subtraction would overflow, the checker stores the original word.

We reason about one decoded field with mathematical integer bounds. The
placement of fields in words and the map implementation are separate.
-/
namespace Ultra.Semantics.Packing

def minI64 : Int := -9223372036854775808
def maxI64 : Int := 9223372036854775807

structure Interval where
  lo : Int
  hi : Int
  lower : minI64 ≤ lo
  ordered : lo ≤ hi
  upper : hi ≤ maxI64

variable (r : Interval)

def span : Nat := (r.hi - r.lo).toNat

/-- The signed subtraction overflow test used before computing hi - lo. -/
def whole : Bool :=
  decide ((r.lo < 0 ∧ r.hi > maxI64 + r.lo) ∨ (r.lo > 0 ∧ r.hi < minI64 + r.lo))

theorem whole_iff : whole r = true ↔ 2 ^ 63 ≤ span r := by
  have := r.ordered
  have := r.upper
  rw [whole, decide_eq_true_eq]
  unfold span
  simp only [maxI64, minI64] at *
  omega

def width : Nat :=
  if r.lo = r.hi then 0 else if whole r then 64 else (span r).log2 + 1

theorem narrow_width (small : whole r = false) : width r ≤ 63 := by
  have bound : span r < 2 ^ 63 := by
    have h := whole_iff r
    rw [small] at h
    simp only [Bool.false_eq_true, false_iff] at h
    omega
  unfold width
  split
  · decide
  · have pos : span r ≠ 0 := by
      have := r.ordered
      unfold span
      omega
    simp only [small, Bool.false_eq_true, ↓reduceIte]
    exact (Nat.log2_lt pos).mpr bound

theorem width_64_iff : width r = 64 ↔ 2 ^ 63 ≤ span r := by
  rw [← whole_iff]
  cases h : whole r with
  | false =>
    have := narrow_width r h
    simp
    omega
  | true =>
    have wide := (whole_iff r).mp h
    have ne : r.lo ≠ r.hi := by unfold span at wide; omega
    simp [width, ne, h]

def encode (x : Int) : Int :=
  if whole r then x else ((x - r.lo).toNat % (2 ^ width r) : Nat)

def decode (field : Int) : Int :=
  if whole r then field else r.lo + field

theorem roundtrip {x : Int} (lower : r.lo ≤ x) (upper : x ≤ r.hi) :
    decode r (encode r x) = x := by
  cases h : whole r with
  | true => simp [encode, decode, h]
  | false =>
    have fit : (x - r.lo).toNat < 2 ^ width r := by
      have off : (x - r.lo).toNat ≤ span r := by unfold span; omega
      unfold width
      split
      · simp only [Nat.pow_zero]
        omega
      · simp only [h, Bool.false_eq_true, ↓reduceIte]
        exact Nat.lt_of_le_of_lt off Nat.lt_log2_self
    simp only [encode, decode, h, Bool.false_eq_true, ↓reduceIte, Nat.mod_eq_of_lt fit]
    omega

theorem distinct {x y : Int} (lx : r.lo ≤ x) (hx : x ≤ r.hi)
    (ly : r.lo ≤ y) (hy : y ≤ r.hi) (different : x ≠ y) :
    encode r x ≠ encode r y := by
  intro same
  apply different
  rw [← roundtrip r lx hx, ← roundtrip r ly hy, same]

/-- Parameter combinations are capped at 256. This guard prevents the
    cardinality subtraction from being evaluated on wide intervals. -/
def exceedsCap : Bool := decide (r.lo ≤ maxI64 - 256 ∧ r.hi ≥ r.lo + 256)

theorem exceedsCap_iff : exceedsCap r = true ↔ 256 < span r + 1 := by
  have := r.upper
  rw [exceedsCap, decide_eq_true_eq]
  unfold span
  simp only [maxI64] at *
  omega

/-- Only this branch multiplies the current combination count by a domain
    size. Neither the count nor this intermediate product can overflow. -/
theorem product_bounded {count : Nat} (bounded : count ≤ 256)
    (small : exceedsCap r = false) : count * (span r + 1) ≤ 65536 := by
  have h := exceedsCap_iff r
  rw [small] at h
  simp only [Bool.false_eq_true, false_iff] at h
  exact Nat.mul_le_mul bounded (Nat.le_of_not_gt h)

-- #192. The upper endpoint zero is the first value requiring all 64 bits.
private def boundary : Interval := ⟨minI64, 0, by decide, by decide, by decide⟩
example : width boundary = 64 ∧ encode boundary (-2) = -2 := by decide

end Ultra.Semantics.Packing
