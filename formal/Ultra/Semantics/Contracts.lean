import Ultra.Semantics.Effects

/-!
The in-process VM checks memory compatibility on declaration identities.
An already checked caller can additionally retain its effect proof when
the declared effects narrow. Whole-program rechecking permits wider effects.
We assume the loader supplies unique paths and the same effect slot assignment.
Memory rights here are the declared interface. The implementation's evidence
that a body respects those rights is a separate obligation.
-/
namespace Ultra.Semantics.Contracts
open Effects

structure Name where
  path : String
  source : String
  deriving DecidableEq

structure Rights where
  borrow : Mask
  exclusive : Mask
  own : Mask
  view : Nat
  deriving DecidableEq

structure Memory where
  rights : Rights
  grow : Mask
  region : Bool
  heap : Option Nat
  stack : Option Nat

/-- An absent limit permits any finite charge or no declared limit at all. -/
def within : Option Nat → Option Nat → Bool
  | _, none => true
  | none, some _ => false
  | some x, some y => decide (x ≤ y)

theorem within_trans {x y z} (h : within x y) (k : within y z) : within x z := by
  cases x <;> cases y <;> cases z <;> simp_all [within] <;> omega

/-- The direction is from the candidate back to the old caller's demand.
Local initialization checks are internal to the function. -/
def fits : Option Memory → Option Memory → Bool
  | none, none => true
  | some n, some o =>
      n.rights == o.rights && (n.grow &&& o.grow) == n.grow &&
      (!o.region || n.region) && within n.heap o.heap && within n.stack o.stack
  | _, _ => false

theorem fits_trans {a b c} (h : fits a b) (k : fits b c) : fits a c := by
  cases a <;> cases b <;> cases c <;> simp [fits, mask_iff] at h k ⊢
  rcases h with ⟨⟨⟨⟨hr, hg⟩, hrgn⟩, hh⟩, hs⟩
  rcases k with ⟨⟨⟨⟨kr, kg⟩, krgn⟩, kh⟩, ks⟩
  exact ⟨⟨⟨⟨hr.trans kr, hg.trans kg⟩, by grind⟩, within_trans hh kh⟩, within_trans hs ks⟩

structure Interface where
  effects : Mask
  memory : Option Memory

def Refines (new old : Interface) : Prop :=
  Allowed new.effects old.effects ∧ fits new.memory old.memory

theorem Refines.trans {a b c} (h : Refines a b) (k : Refines b c) : Refines a c :=
  ⟨h.1.trans k.1, fits_trans h.2 k.2⟩

/-- An old call site with an allowance for each resource is still valid
after any finite sequence of compatible replacements. -/
inductive Updates : Interface → Interface → Prop where
  | initial (x) : Updates x x
  | replace {x y z} : Updates x y → Refines z y → Updates x z

theorem caller_valid {old new caller} (ok : Refines old caller)
    (edits : Updates old new) : Refines new caller := by
  induction edits with
  | initial => exact ok
  | replace _ step ih => exact step.trans ih

/-- An index into a compiled image is local to that image. A swap compares
the fresh and retained images at the same logical name, even after reordering. -/
structure Image where
  slot : Name → Option Nat
  contract : Nat → Option Memory

def lookup (image : Image) (name : Name) : Option Memory :=
  (image.slot name).bind image.contract

/-- The retained declarations impose obligations. A fresh helper has no
old callers. A retained helper without a contract cannot acquire a requirement. -/
def Accepts (previous candidate : Image) : Prop :=
  ∀ name i, previous.slot name = some i →
    fits (lookup candidate name) (previous.contract i)

theorem renumber {old next : Image} (same : ∀ name i,
    old.slot name = some i → lookup next name = old.contract i) :
    Accepts old next := by
  intro name i found
  rw [same name i found]
  cases old.contract i with
  | none => rfl
  | some m =>
    simp [fits]
    cases m.heap <;> cases m.stack <;> simp [within]

theorem cannot_drop {old next : Image} (ok : Accepts old next)
    {name i m} (found : old.slot name = some i) (held : old.contract i = some m) :
    ∃ j n, next.slot name = some j ∧ next.contract j = some n ∧ fits (some n) (some m) := by
  have h := ok name i found
  rw [held] at h
  unfold lookup at h
  cases s : next.slot name with
  | none => simp [s, fits] at h
  | some j =>
    cases t : next.contract j with
    | none => simp [s, t, fits] at h
    | some n => exact ⟨j, n, rfl, t, by simpa [s, t] using h⟩

end Ultra.Semantics.Contracts
