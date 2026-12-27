/-!
# Evidence for type arguments

The input is a pair of resolved, canonical type expressions at a branch
join. `known` includes i64, nominal declarations and complete mutable
collection types. Applications represent immutable constructor arguments,
written left-associatively so any arity fits. Only an omitted argument can
supply `hole`. Conversion of an individual literal before construction and
the compiler's interning and representation choices are outside this proof.
-/
namespace Ultra.Semantics.Compatibility

inductive Evidence where
  | hole
  | known (key : Nat)
  | app (head argument : Evidence)
  deriving DecidableEq, Repr

open Evidence

/-- A refinement fills holes and retains all previous observations. -/
inductive Refines : Evidence → Evidence → Prop where
  | fill (e) : Refines hole e
  | fixed (id) : Refines (known id) (known id)
  | app {a b x y} : Refines a x → Refines b y → Refines (app a b) (app x y)

theorem Refines.refl (a : Evidence) : Refines a a := by
  induction a with
  | hole => exact .fill _
  | known id => exact .fixed _
  | app _ _ ih₁ ih₂ => exact .app ih₁ ih₂

/-- The two branches must supply compatible evidence at every position. -/
def merge : Evidence → Evidence → Option Evidence
  | hole, b => some b
  | a, hole => some a
  | known a, known b => if a = b then some (known a) else none
  | app a b, app x y => do
      let h ← merge a x
      let t ← merge b y
      pure (app h t)
  | _, _ => none

theorem merge_comm (a b : Evidence) : merge a b = merge b a := by
  induction a generalizing b with
  | hole => cases b <;> rfl
  | known id =>
    cases b with
    | known other =>
      by_cases h : id = other
      · rw [h]
      · simp [merge, h, Ne.symm h]
    | _ => rfl
  | app f x ih₁ ih₂ =>
    cases b with
    | app g y => simp only [merge, ih₁ g, ih₂ y]
    | _ => rfl

theorem merge_left {a b result} (ok : merge a b = some result) :
    Refines a result := by
  induction a generalizing b result with
  | hole => exact .fill _
  | known id =>
    cases b with
    | known other =>
      by_cases h : id = other
      · simp [merge, h] at ok
        rw [← ok, h]
        exact .fixed _
      · simp [merge, h] at ok
    | hole => simp [merge] at ok; rw [← ok]; exact .fixed _
    | app => simp [merge] at ok
  | app f x ih₁ ih₂ =>
    cases b with
    | hole => simp [merge] at ok; rw [← ok]; exact .refl _
    | known => simp [merge] at ok
    | app g y =>
      cases hf : merge f g <;> cases hx : merge x y <;> simp [merge, hf, hx] at ok
      rw [← ok]
      exact .app (ih₁ hf) (ih₂ hx)

theorem merge_sound {a b result} (ok : merge a b = some result) :
    Refines a result ∧ Refines b result :=
  ⟨merge_left ok, merge_left ((merge_comm b a).trans ok)⟩

/-- Any possible common type refines the computed one. In particular a
    failure to merge means there is no assignment to the missing arguments. -/
theorem merge_principal {a b common} (ha : Refines a common) (hb : Refines b common) :
    ∃ result, merge a b = some result ∧ Refines result common := by
  induction ha generalizing b with
  | fill => exact ⟨b, by simp [merge], hb⟩
  | fixed id => cases hb <;> exact ⟨known id, by simp [merge], .fixed _⟩
  | @app f x g y hf hx ih₁ ih₂ =>
    cases hb with
    | fill => exact ⟨app f x, by simp [merge], .app hf hx⟩
    | app hg hy =>
      obtain ⟨h, eh, rh⟩ := ih₁ hg
      obtain ⟨t, et, rt⟩ := ih₂ hy
      exact ⟨app h t, by simp [merge, eh, et], .app rh rt⟩

/-- No implicit narrowing of an already constructed payload (#188). -/
theorem fixed_payload {a b x y result}
    (ok : merge (app a (known x)) (app b (known y)) = some result) : x = y := by
  obtain ⟨ha, hb⟩ := merge_sound ok
  cases ha with
  | app _ hx =>
    cases hb with
    | app _ hy => cases hx; cases hy; rfl

/-- The inner type survives a join with an uninformative first arm (#187). -/
example (option text : Nat) :
    merge (app (known option) (app (known option) hole))
          (app (known option) (app (known option) (known text))) =
      some (app (known option) (app (known option) (known text))) := by
  simp [merge]

/-- The separate conversion step checks the source integer before putting
    it into a narrow field. Widths are in bits, independently of byte order. -/
def constantFits (signed : Bool) (width : Nat) (n : Int) : Bool :=
  if signed then decide (-(2 ^ (width - 1)) ≤ n ∧ n < 2 ^ (width - 1))
  else decide (0 ≤ n ∧ n < ↑(2 ^ width : Nat))

def narrow (signed : Bool) (width : Nat) (n : Int) : Int :=
  let bits := BitVec.ofInt width n
  if signed then bits.toInt else ↑bits.toNat

/-- The constant rule admits precisely the values unchanged by narrowing.
    This describes the reference conversion, independent of its spelling. -/
theorem constantFits_iff (signed : Bool) {width : Nat} (hw : 0 < width) (n : Int) :
    constantFits signed width n = true ↔ narrow signed width n = n := by
  cases signed with
  | false =>
    simp only [constantFits, narrow, Bool.false_eq_true, ↓reduceIte, decide_eq_true_eq]
    constructor
    · rintro ⟨lo, hi⟩
      rw [BitVec.toNat_ofInt, Int.emod_eq_of_lt lo hi, Int.toNat_of_nonneg lo]
    · intro ok
      have hi := Int.ofNat_lt.mpr (BitVec.isLt (BitVec.ofInt width n))
      rw [ok] at hi
      exact ⟨by omega, hi⟩
  | true =>
    simp only [constantFits, narrow, ↓reduceIte, decide_eq_true_eq]
    constructor
    · rintro ⟨lo, hi⟩
      exact BitVec.toInt_ofInt_eq_self hw lo hi
    · intro ok
      have lo := BitVec.le_toInt (BitVec.ofInt width n)
      have hi := BitVec.toInt_lt (x := BitVec.ofInt width n)
      rw [ok] at lo hi
      exact ⟨lo, hi⟩

example : constantFits false 8 300 = false := by decide
example : narrow false 8 300 = 44 := by decide

/-!
## Reading versus aliasing a resolved word

A tag of a payload-free enum is a valid signed integer. Reading that word
as an integer in an immutable result is safe. Aliasing a mutable slot this
way would also allow writing arbitrary integers, including invalid tags.
Reference values keep their declaration identity even on a machine where
a pointer occupies the same number of bits. This model starts after type
resolution and excludes untyped words, explicit pointer casts and the ABI.
-/
namespace Storage

inductive Kind where
  | integer
  | tag (declaration : Nat)
  | reference (declaration : Nat)
  deriving DecidableEq

inductive Value where
  | number (word : BitVec 64)
  | address (declaration : Nat) (word : BitVec 64)

def Valid (member : Nat → BitVec 64 → Prop) : Kind → Value → Prop
  | .integer, .number _ => True
  | .tag id, .number n => member id n
  | .reference id, .address other _ => id = other
  | _, _ => False

/-- Non-identical kinds can only agree on an immutable read of a tag. -/
def fits (writable : Bool) (want got : Kind) : Bool :=
  match want, got with
  | .integer, .tag _ => !writable
  | _, _ => decide (want = got)

theorem read_preserves (member : Nat → BitVec 64 → Prop) {want got : Kind}
    {writable : Bool} {value : Value} (ok : fits writable want got = true)
    (wellFormed : Valid member got value) : Valid member want value := by
  cases want <;> cases got <;> simp [fits] at ok
  · exact wellFormed
  · cases value <;> simp_all [Valid]
  · rw [ok]; exact wellFormed
  · rw [ok]; exact wellFormed

/-- A write through either alias preserves the other alias's type. -/
theorem write_preserves (member : Nat → BitVec 64 → Prop) {want got : Kind}
    {value : Value} (ok : fits true want got = true)
    (wellFormed : Valid member want value) : Valid member got value := by
  have same : want = got := by cases want <;> cases got <;> simp_all [fits]
  rw [← same]
  exact wellFormed

theorem no_reference_coercion (id : Nat) (writable : Bool) :
    fits writable (.reference id) .integer = false ∧
    fits writable .integer (.reference id) = false := by
  simp [fits]

end Storage

/-!
## Direct operand and argument conflicts

Each resolved word parameter starts with no observations. A direct integer
operand contributes `numeric`. A known object or array at a call contributes
`reference`. Neutral uses (such as passing a raw address onward) add nothing.
This checks direct occurrences, without following aliases or call chains.
-/
namespace Operand

inductive Fact where
  | numeric
  | reference
  deriving DecidableEq

/-- The compiler stores the two observations in the parameter flags. We
    erase the particular reference kind used only for its diagnostic. -/
def check : Option Fact → List Fact → Bool
  | _, [] => true
  | none, x :: xs => check (some x) xs
  | some seen, x :: xs => decide (seen = x) && check (some seen) xs

theorem seen_iff (seen : Fact) (xs : List Fact) :
    check (some seen) xs = true ↔ ∀ x ∈ xs, seen = x := by
  induction xs with
  | nil => simp [check]
  | cons x xs ih => simp [check, ih]

theorem accepted_iff (xs : List Fact) :
    check none xs = true ↔ ¬ (Fact.numeric ∈ xs ∧ Fact.reference ∈ xs) := by
  cases xs with
  | nil => simp [check]
  | cons x xs =>
    rw [check, seen_iff]
    cases x <;> simp
    · constructor
      · exact fun h member => by cases h _ member
      · intro h a member
        cases a
        · rfl
        · exact False.elim (h member)
    · constructor
      · exact fun h member => by cases h _ member
      · intro h a member
        cases a
        · exact False.elim (h member)
        · rfl

/-- A forward call and a definition seen before its callers agree. -/
theorem order_independent {xs ys : List Fact} (order : xs.Perm ys) :
    check none xs = true ↔ check none ys = true := by
  rw [accepted_iff, accepted_iff, order.mem_iff, order.mem_iff]

end Operand

/-!
## Integer expressions reaching a reference boundary

`word` stands for a resolved integer read (a declared parameter or local,
a typed collection read or a computed integer). Its bits may be zero.
Only literal zero can stand for a missing reference, including through
copies and joins of such zeros. This fragment excludes legacy unknown
results, explicitly cast addresses, and C-layout interop.
-/
namespace WordExpr

inductive Expr where
  | word (bits : BitVec 64)
  | zero
  | copy (source : Expr)
  | choose (condition : Bool) (left right : Expr)
  | add (left right : Expr)

def eval : Expr → BitVec 64
  | .word bits => bits
  | .zero => 0
  | .copy x => eval x
  | .choose b x y => if b then eval x else eval y
  | .add x y => eval x + eval y

/-- The reference boundary needs evidence of a sentinel, never a test
    of the run-time integer. Either branch could execute. -/
def sentinel : Expr → Bool
  | .zero => true
  | .copy x => sentinel x
  | .choose _ x y => sentinel x && sentinel y
  | _ => false

theorem sentinel_safe (e : Expr) (ok : sentinel e = true) : eval e = 0 := by
  induction e with
  | zero => rfl
  | copy x ih => exact ih ok
  | choose b x y ihx ihy =>
    obtain ⟨hx, hy⟩ := Bool.and_eq_true_iff.mp ok
    simp [eval, ihx hx, ihy hy]
  | _ => contradiction

/-- Aliasing cannot erase a known integer, even when its bits are zero.
    A join cannot erase it by putting a sentinel in the other arm. -/
inductive CarriesWord : Expr → Prop where
  | read (bits) : CarriesWord (.word bits)
  | arithmetic (x y) : CarriesWord (.add x y)
  | copy {x} : CarriesWord x → CarriesWord (.copy x)
  | left {x} (b y) : CarriesWord x → CarriesWord (.choose b x y)
  | right {y} (b x) : CarriesWord y → CarriesWord (.choose b x y)

theorem word_excluded {e} (h : CarriesWord e) : sentinel e = false := by
  induction h <;> simp_all [sentinel]

/-- At an explicitly typed destination a legacy unknown contributes no
    proof that the value is an integer. It also cannot cancel evidence
    from any other arm. Untyped variable rebinding is outside this rule. -/
inductive Arm where
  | zero
  | unknown
  | number
  deriving DecidableEq

def typedJoin : Arm → Arm → Arm
  | .number, _ | _, .number => .number
  | .unknown, _ | _, .unknown => .unknown
  | .zero, .zero => .zero

theorem typedJoin_assoc (a b c : Arm) :
    typedJoin (typedJoin a b) c = typedJoin a (typedJoin b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem typedJoin_number_iff (arms : List Arm) :
    arms.foldr typedJoin .zero = .number ↔ Arm.number ∈ arms := by
  induction arms with
  | nil => simp
  | cons a rest ih =>
    have step (x y : Arm) :
        typedJoin x y = .number ↔ x = .number ∨ y = .number := by
      cases x <;> cases y <;> simp [typedJoin]
    simp [step, ih, eq_comm]

/-- A bare statement block may still be followed by another statement.
    Instead of diagnosing discarded values, the compiler can remember
    just the numeric evidence until it sees an implicit return. -/
def remember (seen : Bool) (arm : Arm) : Bool :=
  seen || decide (arm = .number)

theorem remember_iff (arms : List Arm) (seen : Bool) :
    arms.foldl remember seen = true ↔ seen = true ∨ Arm.number ∈ arms := by
  induction arms generalizing seen with
  | nil => simp
  | cons a rest ih =>
    rw [List.foldl_cons, ih]
    cases a <;> simp [remember]

/-- The deferred check in the compiler scans left to right. It rejects
    precisely the same word arms as an explicit return of this block. -/
theorem implicit_explicit_agree (arms : List Arm) :
    arms.foldl remember false = true ↔ arms.foldr typedJoin .zero = .number := by
  rw [remember_iff, typedJoin_number_iff]
  simp

end WordExpr

end Ultra.Semantics.Compatibility
