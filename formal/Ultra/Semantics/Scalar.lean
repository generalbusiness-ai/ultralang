/-!
# Resolved scalar expressions

RFD 0067 and `__u_kinds_compat` in `lib/compiler/ir.ultra` allow a payload-free
enum case to flow to an integer slot. The reverse direction requires an explicit
case analysis. The evaluator below stores both in ordinary 64-bit words. The
static judgment must therefore rule out indexing a match with a forged tag.

This fragment starts after name resolution. Slots are de Bruijn indices.
Each enum has a unique resolved name and a table of distinct discriminants,
possibly sparse, as in `__u_parse_enum_elems`.
Match arms have distinct labels and are in declaration order. The checker
verifies their count and checks every branch against one common result type.
We model equal-type joins, the built-in i64 operations below and immutable
bindings. Payloads, user-defined operators, other widths, branch coercions,
mutation and the source-to-core translation are outside this theorem.
-/

namespace Ultra.Semantics.Scalar

abbrev Word := BitVec 64

structure Decl where
  name : String
  tags : List Word
  deriving DecidableEq, Repr

inductive Ty where
  | i64
  | tag (decl : Decl)
  deriving DecidableEq, Repr

/-- The value of a case is its discriminant, with no run-time type field. -/
def Fits (t : Ty) (v : Word) : Prop :=
  match t with
  | .i64 => True
  | .tag d => v ∈ d.tags

/-- The destination of a binding determines whether an implicit conversion is legal. -/
def accepts (dst src : Ty) : Bool :=
  decide (dst = src ∨ dst = .i64)

theorem accepts_tag_iff {d : Decl} {src : Ty} :
    accepts (.tag d) src = true ↔ src = .tag d := by
  simp [accepts, eq_comm]

theorem coerce_fits {dst src : Ty} {v : Word}
    (allowed : accepts dst src = true) (valid : Fits src v) : Fits dst v := by
  simp only [accepts, decide_eq_true_eq] at allowed
  rcases allowed with rfl | rfl
  · exact valid
  · trivial

inductive Expr where
  | num (v : Word)
  | ctor (decl : Decl) (discriminant : Word)
  | slot (index : Nat)
  | bind (dst : Ty) (rhs body : Expr)
  | add (left right : Expr)
  | ite (cond yes no : Expr)
  | cases (decl : Decl) (scrutinee : Expr) (result : Ty)
      (n : Nat) (arms : Fin n → Expr)

/-- No contextual conversions at joins. Result annotations on matches are
    supplied by elaboration and checked against all arms, including dead ones. -/
def infer (Γ : List Ty) : Expr → Option Ty
  | .num _ => some .i64
  | .ctor d k => if k ∈ d.tags then some (.tag d) else none
  | .slot i => Γ[i]?
  | .bind dst rhs body => do
      let src ← infer Γ rhs
      if accepts dst src then infer (dst :: Γ) body else none
  | .add l r => do
      let _ ← infer Γ l
      let _ ← infer Γ r
      some .i64
  | .ite c y n => do
      let tc ← infer Γ c
      let ty ← infer Γ y
      if tc = .i64 ∧ infer Γ n = some ty then some ty else none
  | .cases d e t n arms =>
      if infer Γ e = some (.tag d) ∧ n = d.tags.length ∧ ∀ i, infer Γ (arms i) = some t
      then some t else none

/-- Big-step evaluation. `none` means an unbound slot or an absent match arm.
    The evaluator uses the table of match labels and evaluates only the chosen arm. -/
def eval (ρ : List Word) : Expr → Option Word
  | .num v | .ctor _ v => some v
  | .slot i => ρ[i]?
  | .bind _ rhs body => do
      let v ← eval ρ rhs
      eval (v :: ρ) body
  | .add l r => do
      let a ← eval ρ l
      let b ← eval ρ r
      some (a + b)
  | .ite c y n => do
      let b ← eval ρ c
      if b = 0 then eval ρ n else eval ρ y
  | .cases d e _ n arms => do
      let v ← eval ρ e
      let i := d.tags.idxOf v
      if h : i < n then eval ρ (arms ⟨i, h⟩) else none

/-- Every accessible slot contains a word admitted by its declared type. -/
def EnvFits (Γ : List Ty) (ρ : List Word) : Prop :=
  ∀ (i : Nat) t, Γ[i]? = some t → ∃ v, ρ[i]? = some v ∧ Fits t v

theorem EnvFits.extend {Γ ρ t v} (h : EnvFits Γ ρ) (hv : Fits t v) :
    EnvFits (t :: Γ) (v :: ρ) := by
  intro i u hu
  cases i with
  | zero =>
    simp only [List.getElem?_cons_zero, Option.some.injEq] at hu
    exact ⟨v, rfl, hu ▸ hv⟩
  | succ i => exact h i u (by simpa using hu)

/-- Progress and preservation for the entire fragment, including open terms. -/
theorem sound {e : Expr} {Γ : List Ty} {ρ : List Word} {t : Ty}
    (checked : infer Γ e = some t) (env : EnvFits Γ ρ) :
    ∃ v, eval ρ e = some v ∧ Fits t v := by
  induction e generalizing Γ ρ t with
  | num k =>
    simp only [infer, Option.some.injEq] at checked
    subst t
    exact ⟨k, rfl, trivial⟩
  | ctor d k =>
    simp [infer] at checked
    obtain ⟨hk, rfl⟩ := checked
    exact ⟨k, rfl, hk⟩
  | slot i => exact env i t checked
  | bind dst rhs body hr hb =>
    simp [infer, Option.bind_eq_some_iff] at checked
    obtain ⟨_, hs, allowed, ok⟩ := checked
    obtain ⟨v, ev, hv⟩ := hr hs env
    simpa [eval, ev] using hb ok (env.extend (coerce_fits allowed hv))
  | add l r hl hr =>
    simp [infer, Option.bind_eq_some_iff] at checked
    obtain ⟨⟨_, left⟩, ⟨_, right⟩, rfl⟩ := checked
    obtain ⟨a, ea, _⟩ := hl left env
    obtain ⟨b, eb, _⟩ := hr right env
    exact ⟨a + b, by simp [eval, ea, eb], trivial⟩
  | ite c y n hc hy hn =>
    simp [infer, Option.bind_eq_some_iff] at checked
    obtain ⟨_, cond, yes, rfl, no⟩ := checked
    obtain ⟨v, ev, _⟩ := hc cond env
    by_cases zero : v = 0#64
    · simpa [eval, ev, zero] using hn no env
    · simpa [eval, ev, zero] using hy yes env
  | cases d e t n arms he hs =>
    simp [infer] at checked
    obtain ⟨⟨scrut, rfl, branches⟩, rfl⟩ := checked
    obtain ⟨v, ev, hv⟩ := he scrut env
    have lt : d.tags.idxOf v < d.tags.length := List.idxOf_lt_length_of_mem hv
    let i : Fin d.tags.length := ⟨d.tags.idxOf v, lt⟩
    simpa [eval, ev, lt, i] using hs i (branches i) env

/-- A closed expression that synthesizes an enum cannot return a word outside
    the enum, even when it introduces integer locals internally. -/
theorem closed_tag {e : Expr} {d : Decl} (checked : infer [] e = some (.tag d)) :
    ∃ k, eval [] e = some k ∧ k ∈ d.tags :=
  sound checked (by intro i t h; simp at h)

/-- No number can become an enum through the binding rule, even if the number
    happens to be a declared discriminant. -/
theorem reject_numeric_tag {Γ : List Ty} {d : Decl} {rhs body : Expr}
    (num : infer Γ rhs = some .i64) :
    infer Γ (.bind (.tag d) rhs body) = none := by
  simp [infer, num, accepts]

/-- In an accepted match, the actual run-time word selects a supplied arm. -/
theorem match_covered {Γ ρ d e t n arms u}
    (checked : infer Γ (.cases d e t n arms) = some u) (env : EnvFits Γ ρ) :
    ∃ i : Fin n, ∃ v, eval ρ e = some v ∧ d.tags[i.val]? = some v ∧
      infer Γ (arms i) = some u ∧ eval ρ (.cases d e t n arms) = eval ρ (arms i) := by
  simp [infer] at checked
  obtain ⟨⟨scrut, rfl, branches⟩, rfl⟩ := checked
  obtain ⟨v, ev, hv⟩ := sound scrut env
  have lt : d.tags.idxOf v < d.tags.length := List.idxOf_lt_length_of_mem hv
  let i : Fin d.tags.length := ⟨d.tags.idxOf v, lt⟩
  have key : d.tags[i.val]? = some v := by
    rw [List.getElem?_eq_getElem lt, List.getElem_idxOf]
  exact ⟨i, v, ev, key, branches i, by simp [eval, ev, lt, i]⟩

/-- Erase a named constructor to a word, then resolve the word back to
an arm index. This recovers *every* original index exactly when the
discriminants are distinct, independent of their numeric ordering. -/
theorem case_roundtrip_iff (d : Decl) :
    (∀ i : Fin d.tags.length, d.tags.idxOf d.tags[i.val] = i.val) ↔ d.tags.Nodup := by
  constructor
  · intro roundtrip
    apply List.nodup_iff_eq_of_getElem_eq.mpr
    intro i j hi hj heq
    have at_i := roundtrip ⟨i, hi⟩
    have at_j := roundtrip ⟨j, hj⟩
    simpa only [at_i, at_j] using congrArg (fun w => d.tags.idxOf w) heq
  · intro distinct i
    exact distinct.idxOf_getElem i.val i.isLt

/-- Once resolution has supplied a distinct tag table and ordered the arms,
dispatch selects the exact arm of the constructed case in any environment. -/
theorem case_dispatch {d : Decl} (distinct : d.tags.Nodup) (i : Fin d.tags.length)
    (t : Ty) (arms : Fin d.tags.length → Expr) (ρ : List Word) :
    eval ρ (.cases d (.ctor d d.tags[i.val]) t d.tags.length arms) =
      eval ρ (arms i) := by
  have index := (case_roundtrip_iff d).mpr distinct i
  simp [eval, index, i.isLt]

/-- Issue #178. The second case is erased to the first case's word.
Membership and coverage still hold, but the second arm cannot be selected. -/
theorem duplicate_tags :
    let d : Decl := ⟨"Color", [42, 42]⟩
    let arms : Fin 2 → Expr := fun i => if i.val = 0 then .num 10 else .num 20
    let call := Expr.cases d (.ctor d d.tags[1]) .i64 2 arms
    infer [] call = some .i64 ∧ eval [] call = some 10 ∧ eval [] (arms 1) = some 20 := by
  decide

namespace Examples

private def color : Decl := ⟨"Color", [0, 1]⟩
private def red : Expr := .ctor color 0
private def green : Expr := .ctor color 1

-- RFD 0067's `other`, with the input in slot 0.
private def other : Expr :=
  .cases color (.slot 0) (.tag color) 2 (fun i => if i.val = 0 then green else red)

example : infer [.tag color] other = some (.tag color) := by decide
example : eval [1] other = some 0 := by decide
example : eval [0] other = some 1 := by decide

-- Named enums remain distinct even when their discriminants coincide.
example : infer [] (.bind (.tag color) (.ctor ⟨"Mode", [0, 1]⟩ 1) (.slot 0)) = none := by decide
example : infer [] (.bind (.tag color) (.num 1) (.slot 0)) = none := by decide
example : infer [] (.bind .i64 green (.slot 0)) = some .i64 := by decide
example : eval [] (.bind .i64 green (.slot 0)) = some 1 := by decide

-- Missing second arm, or an ill-typed dead arm. Neither can pass checking.
example : infer [] (.cases color red .i64 1 (fun _ => .num 7)) = none := by decide
example : infer [] (.ite (.num 1) red (.slot 0)) = none := by decide
example : eval [] (.add (.num 0xffffffffffffffff) (.num 1)) = some 0 := by decide

-- An untrusted caller supplying raw word 2 violates EnvFits. This input needs
-- a boundary check, just as a transaction parameter of enum type does.
example : eval [2] other = none := by decide

-- Explicit discriminants need not be small, contiguous, or sorted.
private def mode : Decl := ⟨"Mode", [42, 7]⟩
private def branch : Expr :=
  .cases mode (.ctor mode 7) .i64 2 (fun i => if i.val = 0 then .num 1 else .num 2)

example : infer [] branch = some .i64 := by decide
example : eval [] branch = some 2 := by decide
example : infer [] (.ctor mode 1) = none := by decide

end Examples
end Ultra.Semantics.Scalar
