/-!
# Explicit effect bounds for direct calls

This models the ordinary function fragment of RFD 0025 after name resolution.
The input is a finite graph of lowered bodies. Each primitive instruction carries
its requirement from the IR classifier, so classifying opcodes and proving their
runtime behavior lie outside the theorem. There is no control-flow pruning.
A path may traverse dead code or the same call many times.

See `lib/compiler/ir.ultra` for `__u_close_effects`, `__u_fn_needed_effects`,
`__u_check_effects` and `ultra_swap`. Fiber dispatch, indirect calls and
source-level parsing need separate rules.
-/

namespace Ultra.Semantics.Effects

abbrev Mask := BitVec 64

/-- Custom names have already been resolved to distinct slots in this program. -/
inductive Effect where
  | read | write | alloc | io | state | trap
  | user (slot : Fin 55)
  deriving DecidableEq

def Effect.bit : Effect → Mask
  | .read => 1
  | .write => 2
  | .alloc => 4
  | .io => 8
  | .state => 16
  | .trap => 32
  | .user i => 1#64 <<< (6 + i.val)

/-- The IR mask operation. IO grants allocation, writing, reading and trapping.
State and nominal effects are independent of that chain. -/
def close (m : Mask) : Mask :=
  if m &&& 8 ≠ 0 then m ||| 47
  else if m &&& 4 ≠ 0 then m ||| 3
  else if m &&& 2 ≠ 0 then m ||| 1
  else m

/-- Declarative permission ordering, one bit at a time. -/
def Allowed (need bound : Mask) : Prop :=
  ∀ i, i < 64 → need.getLsbD i = true → bound.getLsbD i = true

theorem mask_iff (a b : Mask) : (a &&& b) = a ↔ Allowed a b := by
  rw [BitVec.eq_of_getLsbD_eq_iff]
  unfold Allowed
  apply forall_congr'
  intro i
  apply forall_congr'
  intro _hi
  simp only [BitVec.getLsbD_and]
  cases a.getLsbD i <;> cases b.getLsbD i <;> decide

theorem Allowed.trans {a b c : Mask} (h : Allowed a b) (k : Allowed b c) :
    Allowed a c := fun i hi hv => k i hi (h i hi hv)

theorem allowed_union {a b c : Mask} :
    Allowed (a ||| b) c ↔ Allowed a c ∧ Allowed b c := by
  simp [Allowed, or_imp, forall_and]

theorem close_extensive (m : Mask) : Allowed m (close m) := by
  unfold close
  intro i _ hi
  repeat' split
  all_goals simp [hi]

/-- No closure rule changes the state permission or any custom effect. -/
theorem close_independent (m : Mask) :
    close m &&& ~~~(47 : Mask) = m &&& ~~~(47 : Mask) := by
  unfold close
  repeat' split
  all_goals simp [BitVec.and_or_distrib_right]

/-- Repeated normalization adds no permissions. -/
theorem close_idempotent (m : Mask) : close (close m) = close m := by
  unfold close
  split
  · simp [BitVec.and_or_distrib_right, BitVec.or_assoc]
  · next h8 =>
    simp at h8
    split
    · simp [BitVec.and_or_distrib_right, BitVec.or_assoc, h8]
    · next h4 =>
      simp at h4
      split
      · simp [BitVec.and_or_distrib_right, BitVec.or_assoc, h8, h4]
      · simp [h8, h4]

/-- `pure` is an explicit choice. The other form has a nonempty list of names. -/
inductive Clause where
  | pure
  | grants (first : Effect) (rest : List Effect := [])

def Clause.names : Clause → List Effect
  | .pure => []
  | .grants e es => e :: es

def Clause.bound (c : Clause) : Mask :=
  close (c.names.foldr (fun e m => e.bit ||| m) 0)

/-- Function IDs refer to entries in this very graph, including recursive calls. -/
inductive Op (n : Nat) where
  | primitive (need : Mask)
  | call (callee : Fin n)

structure Body (n : Nat) where
  clause : Clause
  ops : List (Op n)

abbrev Program (n : Nat) := Fin n → Body n

variable {n : Nat}

def bound (p : Program n) (f : Fin n) : Mask := (p f).clause.bound

/-- A caller must grant everything the callee declared, even for an empty body. -/
def need (p : Program n) : Op n → Mask
  | .primitive bits => bits
  | .call g => bound p g

def total (p : Program n) : List (Op n) → Mask
  | [] => 0
  | op :: ops => need p op ||| total p ops

def check (p : Program n) : Bool :=
  (List.finRange n).all fun f =>
    let used := total p (p f).ops
    decide (p f).clause.names.Nodup && (used &&& bound p f == used)

/-- Per-instruction specification, independent of the mask accumulation strategy. -/
def ValidAt (p : Program n) (f : Fin n) : Prop :=
  (p f).clause.names.Nodup ∧ ∀ op ∈ (p f).ops, Allowed (need p op) (bound p f)

def Valid (p : Program n) : Prop := ∀ f, ValidAt p f

theorem total_iff (p : Program n) (ops : List (Op n)) (b : Mask) :
    Allowed (total p ops) b ↔ ∀ op ∈ ops, Allowed (need p op) b := by
  induction ops with
  | nil => simp [total, Allowed]
  | cons op ops ih => simp [total, allowed_union, ih]

theorem check_iff (p : Program n) : check p = true ↔ Valid p := by
  simp [check, mask_iff, total_iff, Valid, ValidAt]

/-- Any finite prefix of a possibly recursive chain of direct calls. -/
inductive Path (p : Program n) (root : Fin n) : Fin n → Prop where
  | here : Path p root root
  | step {f g} : Path p root f → Op.call g ∈ (p f).ops → Path p root g

theorem path_bound {p : Program n} {root f : Fin n} (ok : check p = true)
    (path : Path p root f) : Allowed (bound p f) (bound p root) := by
  induction path with
  | here => exact fun _ _ h => h
  | @step fromFn toFn _ edge ih =>
    exact Allowed.trans (((check_iff p).mp ok fromFn).2 (.call toFn) edge) ih

/-- Every instruction reachable through ordinary calls is within the root's bound. -/
theorem path_safe {p : Program n} {root f : Fin n} {op : Op n} (ok : check p = true)
    (path : Path p root f) (atSite : op ∈ (p f).ops) :
    Allowed (need p op) (bound p root) :=
  Allowed.trans (((check_iff p).mp ok f).2 op atSite) (path_bound ok path)

/-- An accepted pure function reaches no tracked primitive effect, even
through recursion. This says nothing about termination or pointer validity. -/
theorem pure_path {p : Program n} {root f : Fin n} {bits : Mask}
    (ok : check p = true) (written : (p root).clause = .pure)
    (path : Path p root f) (site : Op.primitive bits ∈ (p f).ops) : bits = 0 := by
  have empty : bound p root = 0 := by
    unfold bound
    rw [written]
    decide
  have h : Allowed bits (bound p root) := path_safe ok path site
  rw [empty, ← mask_iff] at h
  simp at h
  exact h.symm

/-- Effect projection of whole-program replacement with fixed function IDs.
Other activation checks (including protocol compatibility) are summarized by
`otherChecks`. This is separate from ULIV register migration. -/
def activate (old candidate : Program n) (otherChecks : Bool) : Program n :=
  if check candidate && otherChecks then candidate else old

theorem activate_safe {old : Program n} (ok : check old = true) (candidate : Program n)
    (otherChecks : Bool) : check (activate old candidate otherChecks) = true := by
  unfold activate
  split
  · next h => exact (Bool.and_eq_true_iff.mp h).1
  · exact ok

theorem reject_uncovered_call {p : Program n} {f g : Fin n}
    (edge : Op.call g ∈ (p f).ops) (bad : ¬Allowed (bound p g) (bound p f))
    (old : Program n) (otherChecks : Bool) : activate old p otherChecks = old := by
  have fail : check p ≠ true := fun h => bad (((check_iff p).mp h f).2 (.call g) edge)
  simp [activate, fail]

/-- Replacing one function by a locally valid one with a narrower contract
preserves global validity, even when that function is mutually recursive.
The comparison assumes stable function IDs and a shared assignment of custom
effect slots across versions. Whole-program checking needs neither assumption. -/
theorem narrow_replacement {old new : Program n} (f : Fin n) (ok : check old = true)
    (same : ∀ g, g ≠ f → new g = old g)
    (narrow : Allowed (bound new f) (bound old f))
    (localCheck : ValidAt new f) : check new = true := by
  apply (check_iff new).mpr
  intro g
  by_cases eq : g = f
  · exact eq.symm ▸ localCheck
  · have prior := (check_iff old).mp ok g
    have equalBound : bound new g = bound old g := by simp [bound, same g eq]
    unfold ValidAt
    rw [same g eq, equalBound]
    refine ⟨prior.1, ?_⟩
    intro op site
    have edge := prior.2 op site
    cases op with
    | primitive _ => exact edge
    | call h =>
      change Allowed (bound old h) _ at edge
      change Allowed (bound new h) _
      by_cases heq : h = f
      · subst h
        exact narrow.trans edge
      · simpa only [bound, same h heq] using edge

section Examples

private def pair (caller callee : Clause) : Program 2 := fun f =>
  if f = 0 then ⟨caller, [.call 1]⟩ else ⟨callee, []⟩

-- Even a constant implementation of the callee does not waive the contract.
example : check (pair .pure (.grants .io)) = false := by decide
example : check (pair (.grants .io) (.grants .trap)) = true := by decide
example : check (pair (.grants .io) (.grants .state)) = false := by decide
example : check (pair (.grants .io) (.grants (.user 0))) = false := by decide
example : check (pair (.grants (.user 0)) (.grants (.user 1))) = false := by decide
example : check (pair (.grants .alloc [.read, .write]) (.grants .write)) = true := by decide
example : check (pair (.grants .alloc [.alloc]) .pure) = false := by decide

-- The checker traverses every body, including mutual recursion. A primitive
-- in the second body can force an update to both contracts.
private def cycle (first second : Clause) : Program 2 := fun f =>
  if f = 0 then ⟨first, [.call 1]⟩ else ⟨second, [.call 0, .primitive 16]⟩

example : check (cycle .pure .pure) = false := by decide
example : check (cycle .pure (.grants .state)) = false := by decide
example : check (cycle (.grants .state) (.grants .state)) = true := by decide

-- Both narrowing and widening are legal when the replacement graph checks.
example : bound (activate (pair .pure .pure) (pair (.grants .io) (.grants .io)) true) 1 = 47 :=
  by decide
example : bound (activate (pair (.grants .io) (.grants .io)) (pair .pure .pure) true) 1 = 0 :=
  by decide

end Examples

end Ultra.Semantics.Effects
