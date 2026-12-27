/-!
# Preserving address kinds in branches and arithmetic

This is the resolved fragment of the primitive binary operators,
compound assignment and branch joins in lib/compiler/ir.ultra. It
distinguishes a literal zero at a join from an integer of unknown value.
An integer offset can itself be zero. Element keys belong to one image.
As in the compiler, 5 and 7 represent u8 and i8, and 99 is the erased
element of a void pointer.

The result concerns type evidence. It says nothing about bounds, overflow,
allocation, aliasing or the runtime value of a non-null pointer. Raw words,
overloaded operators, casts and the separate ptr_add builtin are outside
this fragment.
-/
namespace Ultra.Semantics.Address

inductive Form where
  | array (extent : Option Nat)
  | nonnull
  | nullable
  deriving DecidableEq, Repr

structure View where
  elem : Nat
  form : Form
  deriving DecidableEq, Repr

/-- A branch can keep its view or use a compatible pointer view. It cannot
    strengthen a nullable pointer, narrow a void pointer or invent an array. -/
def Keeps (src dst : View) : Prop :=
  src = dst ∨ ((dst.elem = src.elem ∨ dst.elem = 99) ∧
    (dst.form = .nullable ∨ (dst.form = .nonnull ∧ src.form ≠ .nullable)))

instance (a b : View) : Decidable (Keeps a b) := by
  unfold Keeps
  infer_instance

theorem Keeps.trans {a b c : View} (ab : Keeps a b) (bc : Keeps b c) : Keeps a c := by
  unfold Keeps at *
  grind

theorem Keeps.antisymm {a b : View} (ab : Keeps a b) (ba : Keeps b a) : a = b := by
  cases a
  cases b
  unfold Keeps at *
  grind

theorem Keeps.nullable {a b : View} (h : Keeps a b) (may : a.form = .nullable) :
    b.form = .nullable := by
  unfold Keeps at h
  grind

inductive Kind where
  | number
  | zero
  | addr (view : View)
  deriving DecidableEq, Repr

open Kind

def withZero (a : View) : View :=
  if a.form = .nonnull then {a with form := .nullable} else a

/-- Only a view already available on one side can serve as the common
    pointer representation. Literal zero is the explicit exception. -/
def join : Kind → Kind → Option Kind
  | .addr a, .addr b =>
    if Keeps b a then some (.addr a) else if Keeps a b then some (.addr b) else none
  | .addr a, .zero | .zero, .addr a => some (.addr (withZero a))
  | .addr _, .number | .number, .addr _ => none
  | .zero, .zero => some .zero
  | _, _ => some .number

theorem join_comm (x y : Kind) : join x y = join y x := by
  cases x <;> cases y <;> try rfl
  case addr.addr a b =>
    by_cases ab : Keeps a b <;> by_cases ba : Keeps b a <;> simp [join, ab, ba]
    exact ab.antisymm ba

theorem join_keeps {a : View} {y r : Kind} (ok : join (.addr a) y = some r) :
    ∃ b, r = .addr b ∧ Keeps a b := by
  cases y with
  | number => contradiction
  | zero =>
    simp [join] at ok
    subst r
    simp [withZero, Keeps]
    split <;> simp_all
  | addr b =>
    simp only [join] at ok
    split at ok
    · exact ⟨a, (Option.some.inj ok).symm, Or.inl rfl⟩
    split at ok
    · exact ⟨b, (Option.some.inj ok).symm, by assumption⟩
    contradiction

theorem nullable_join (k : Nat) :
    join (.addr ⟨k, .nonnull⟩) .zero = some (.addr ⟨k, .nullable⟩) ∧
    join .zero (.addr ⟨k, .nonnull⟩) = some (.addr ⟨k, .nullable⟩) := by
  constructor <;> rfl

inductive Op where
  | add | sub | compare | other
  deriving DecidableEq, Repr

/-- Raw arithmetic changes an address by bytes. Wider typed pointers
    require element offsets through ptr_add. Array arithmetic is unchanged. -/
def directOffset (v : View) : Bool :=
  match v.form with
  | .array _ => true
  | .nonnull | .nullable => decide (v.elem = 5 ∨ v.elem = 7)

def offsetResult (a : View) : Option Kind :=
  if directOffset a then some (.addr a) else none

@[simp] theorem offsetResult_iff (a b : View) :
    offsetResult a = some (.addr b) ↔ directOffset b ∧ a = b := by
  by_cases same : a = b <;> simp [offsetResult, same]

/-- Comparisons produce an integer. The remaining operators other than
    addition and subtraction require two integer operands. -/
def binary (op : Op) (x y : Kind) : Option Kind :=
  match x, y with
  | .addr _, .addr _ => if op = .sub ∨ op = .compare then some .number else none
  | .addr a, _ =>
    if op = .add ∨ op = .sub then offsetResult a
    else if op = .compare then some .number else none
  | _, .addr b =>
    if op = .add then offsetResult b
    else if op = .compare then some .number else none
  | _, _ => some .number

/-- A compound operation must also preserve the kind of its destination.
    A literal zero by itself cannot stand on the left of an assignment. -/
def update (op : Op) (x y : Kind) : Option Kind :=
  if op ≠ .compare ∧ binary op x y = some x then some x else none

theorem offset_iff (op : Op) (x y : Kind) (a : View) :
    binary op x y = some (.addr a) ↔
    directOffset a ∧
      (((op = .add ∨ op = .sub) ∧ x = .addr a ∧ (y = .number ∨ y = .zero)) ∨
       (op = .add ∧ y = .addr a ∧ (x = .number ∨ x = .zero))) := by
  cases x <;> cases y <;> cases op <;> simp [binary]

theorem wrong_operation (a : View) (x : Kind) :
    binary .other (.addr a) x = none ∧ binary .other x (.addr a) = none := by
  cases x <;> constructor <;> rfl

theorem difference (a b : View) :
    binary .sub (.addr a) (.addr b) = some .number := rfl

theorem update_address_iff (op : Op) (a : View) (y : Kind) :
    update op (.addr a) y = some (.addr a) ↔
    directOffset a ∧ (op = .add ∨ op = .sub) ∧ (y = .number ∨ y = .zero) := by
  cases op <;> cases y <;> simp [update, binary]

/-- Both pointer forms require byte-sized elements, even for literal
    zero. This restriction concerns offsets, never pointer differences. -/
theorem nonbyte_offsets_rejected (a : View) (n : Kind)
    (ptr : a.form = .nonnull ∨ a.form = .nullable)
    (wide : a.elem ≠ 5 ∧ a.elem ≠ 7) (integer : n = .number ∨ n = .zero) :
    binary .add (.addr a) n = none ∧ binary .add n (.addr a) = none ∧
    binary .sub (.addr a) n = none ∧ update .add (.addr a) n = none ∧
    update .sub (.addr a) n = none := by
  have denied : directOffset a = false := by
    rcases ptr with h | h <;> simp [directOffset, h, wide.1, wide.2]
  rcases integer with rfl | rfl <;> simp [update, binary, offsetResult, denied]

theorem array_offsets (elem : Nat) (extent : Option Nat) :
    let a := .addr ⟨elem, .array extent⟩
    binary .add .number a = some a ∧ update .sub a .number = some a := by
  simp [update, binary, directOffset]

theorem no_address_rhs_update (op : Op) (x : Kind) (b : View) :
    update op x (.addr b) = none := by
  cases op <;> cases x <;> cases h : directOffset b <;> simp [update, binary, offsetResult, h]

/-- Follow one arm of a computation. Other arms may provide any resolved
    kind. Comparisons and pointer differences intentionally end the path. -/
inductive Step where
  | left (other : Kind)
  | right (other : Kind)
  | offset (op : Op)
  | reverse (op : Op)
  | inPlace (op : Op)

def applyStep (x : Kind) : Step → Option Kind
  | .left y => join x y
  | .right y => join y x
  | .offset op => binary op x .number
  | .reverse op => binary op .number x
  | .inPlace op => update op x .number

def run (x : Kind) : List Step → Option Kind
  | [] => some x
  | s :: ss => do
    let y ← applyStep x s
    run y ss

def Step.preserves : Step → Prop
  | .left _ | .right _ => True
  | .offset op | .reverse op | .inPlace op => op ≠ .compare

theorem one_step {a : View} {s : Step} {y : Kind} (path : s.preserves)
    (ok : applyStep (.addr a) s = some y) : ∃ b, y = .addr b ∧ Keeps a b := by
  cases s with
  | left => exact join_keeps ok
  | right => rw [applyStep, join_comm] at ok; exact join_keeps ok
  | offset op | reverse op | inPlace op =>
    refine ⟨a, ?_, Or.inl rfl⟩
    cases op <;> cases h : directOffset a <;>
      simp_all [applyStep, Step.preserves, update, binary, offsetResult]

/-- Any accepted chain of offsets, compound updates and branch choices
    keeps the original address evidence, including possible nullability. -/
theorem run_keeps {a : View} {steps : List Step} {r : Kind}
    (path : ∀ s ∈ steps, s.preserves) (ok : run (.addr a) steps = some r) :
    ∃ b, r = .addr b ∧ Keeps a b := by
  induction steps generalizing a with
  | nil => exact ⟨a, (Option.some.inj ok).symm, Or.inl rfl⟩
  | cons s ss ih =>
    rw [run] at ok
    cases h : applyStep (.addr a) s with
    | none => simp [h] at ok
    | some y =>
      obtain ⟨b, rfl, ab⟩ := one_step (path s (by simp)) h
      obtain ⟨c, eq, bc⟩ := ih (a := b) (fun t ht => path t (by simp [ht])) (by simpa [h] using ok)
      exact ⟨c, eq, ab.trans bc⟩

/-- Once a non-null pointer meets zero, no sequence of accepted offsets,
    updates and further choices can recover a non-null pointer. -/
theorem after_zero (elem : Nat) {steps : List Step} {r : Kind}
    (path : ∀ s ∈ steps, s.preserves)
    (ok : run (.addr ⟨elem, .nonnull⟩) (.left .zero :: steps) = some r) :
    ∃ e, r = .addr ⟨e, .nullable⟩ ∧ (e = elem ∨ e = 99) := by
  change run (.addr ⟨elem, .nullable⟩) steps = some r at ok
  obtain ⟨⟨e, form⟩, rfl, kept⟩ := run_keeps path ok
  have h : form = .nullable := kept.nullable rfl
  exact ⟨e, by rw [h], by unfold Keeps at kept; grind⟩

private def p : Kind := .addr ⟨5, .nonnull⟩
private def q : Kind := .addr ⟨5, .nullable⟩

example : run p [.reverse .add, .left .zero, .inPlace .sub, .right p] = some q := by decide
example : binary .add p .number = some p := by decide
example : binary .add .number p = some p := by decide
example : binary .sub p q = some .number := by decide
example : binary .sub .number p = none := by decide
example : binary .add p q = none := by decide
example : binary .other p .number = none := by decide
example : update .sub p q = none := by decide
example : join p (.addr ⟨7, .nonnull⟩) = none := by decide
example : join q (.addr ⟨99, .nullable⟩) = some (.addr ⟨99, .nullable⟩) := by decide

example : binary .add (.addr ⟨7, .nonnull⟩) .zero = some (.addr ⟨7, .nonnull⟩) := by decide
example : binary .add .number (.addr ⟨4, .nullable⟩) = none := by decide
example : update .sub (.addr ⟨99, .nonnull⟩) .number = none := by decide
example : binary .sub (.addr ⟨4, .nullable⟩) (.addr ⟨4, .nonnull⟩) = some .number := by decide

end Ultra.Semantics.Address
