/-!
# Checked loans and linear exits

An instruction reads slots, overwrites slots and may mutate the contents of
an object. A slot overwrite ends liveness of its old value. Mutating the
object through a different alias does not. A return has no successors.

We check finite sets of program counters as certificates. The native checker
builds its own sets by traversal. The proof assumes the input successors,
slot accesses and conservative alias families. Instruction decoding, alias
discovery, traversal implementation and the heap are separate obligations.
-/
namespace Ultra.Semantics.Ownership

structure Graph where
  next : Nat → List Nat
  reads : Nat → List Nat
  replaces : Nat → List Nat
  mutates : Nat → List Nat

inductive Reach (g : Graph) (starts : List Nat) : Nat → Prop
  | here {pc} : pc ∈ starts → Reach g starts pc
  | step {pc dst} : Reach g starts pc → dst ∈ g.next pc → Reach g starts dst

def covers (g : Graph) (starts region : List Nat) : Bool :=
  starts.all (· ∈ region) && region.all fun pc => (g.next pc).all (· ∈ region)

theorem covers_path {g : Graph} {starts region : List Nat} {pc : Nat}
    (ok : covers g starts region = true) (path : Reach g starts pc) : pc ∈ region := by
  simp only [covers, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq] at ok
  induction path with
  | here h => exact ok.1 _ h
  | step _ edge ih => exact ok.2 _ ih _ edge

/-- Reads at the replacing instruction itself still observe the old value. -/
def beforeDef (g : Graph) (slot : Nat) : Graph :=
  { g with next := fun pc => if slot ∈ g.replaces pc then [] else g.next pc }

def dead (g : Graph) (starts aliases : List Nat) (region : Nat → List Nat) : Bool :=
  aliases.all fun slot =>
    covers (beforeDef g slot) starts (region slot) &&
    (region slot).all fun pc => slot ∉ g.reads pc

/-- From the continuation of a move, no alias can read the moved value
    before replacing it. This includes reads after a loop back edge. -/
theorem move_safe {g : Graph} {starts aliases : List Nat} {region : Nat → List Nat}
    {slot pc : Nat} (ok : dead g starts aliases region = true)
    (alias : slot ∈ aliases) (path : Reach (beforeDef g slot) starts pc) :
    slot ∉ g.reads pc := by
  simp only [dead, List.all_eq_true, Bool.and_eq_true, decide_eq_true_eq] at ok
  obtain ⟨closed, unread⟩ := ok slot alias
  exact unread pc (covers_path closed path)

/-- Each write to any source alias must leave every view alias dead. -/
def checkView (g : Graph) (start : Nat) (sources views region : List Nat)
    (later : Nat → Nat → List Nat) : Bool :=
  covers g [start] region && region.all fun pc =>
    sources.all fun owner =>
      if owner ∈ g.mutates pc then dead g (g.next pc) views (later pc) else true

theorem view_safe {g : Graph} {start owner slot write use : Nat}
    {sources views region : List Nat} {later : Nat → Nat → List Nat}
    (ok : checkView g start sources views region later = true)
    (source : owner ∈ sources) (alias : slot ∈ views)
    (first : Reach g [start] write) (changes : owner ∈ g.mutates write)
    (afterWrite : Reach (beforeDef g slot) (g.next write) use) :
    slot ∉ g.reads use := by
  simp only [checkView, Bool.and_eq_true, List.all_eq_true] at ok
  have check := ok.2 write (covers_path ok.1 first) owner source
  simp only [changes, ↓reduceIte] at check
  exact move_safe check alias afterWrite

/-! #190. After obtaining a view, the loop condition (2) either exits
    at 3 or resumes at 0, mutating the source before reading the view at 1.
    A lexical suffix misses 0 and 1. No valid certificate can accept it. -/
private def loop : Graph where
  next := fun | 0 => [1] | 1 => [2] | 2 => [0, 3] | _ => []
  mutates := fun | 0 => [7] | _ => []
  reads := fun | 1 => [8] | _ => []
  replaces := fun | 1 => [8] | _ => []

example : covers loop [2] [2, 3] = false := by decide

theorem loop_rejected (region : List Nat) (later : Nat → Nat → List Nat) :
    checkView loop 2 [7] [8] region later ≠ true := by
  intro ok
  have back : Reach loop [2] 0 := .step (.here (pc := 2) (by decide)) (by decide)
  have next : Reach (beforeDef loop 8) (loop.next 0) 1 := .here (by decide)
  exact view_safe (owner := 7) ok (by decide) (by decide) back (by decide) next (by decide)

/-! A linear handle carries a separate exit obligation. Consider one
    acquired resource along one path to an exit, after expanding deferred
    operations and counting a returned handle as a transfer. A move out of
    this scope and explicit disposal both discharge the obligation. -/
inductive Action where
  | read
  | transfer
  | dispose
  deriving DecidableEq

def exits (linear : Bool) : List Action → Bool
  | [] => !linear
  | .read :: rest => exits linear rest
  | .transfer :: rest | .dispose :: rest => rest.isEmpty

def discharges : List Action → Nat
  | [] => 0
  | .read :: rest => discharges rest
  | .transfer :: rest | .dispose :: rest => 1 + discharges rest

theorem linear_exactly_once {trace : List Action}
    (ok : exits true trace = true) : discharges trace = 1 := by
  induction trace with
  | nil => contradiction
  | cons action rest ih =>
    cases action with
    | read => exact ih ok
    | transfer | dispose =>
      cases rest with
      | nil => rfl
      | cons => contradiction

example : exits false [.read] = true ∧ exits true [.read] = false := by decide
example : exits true [.read, .transfer] = true ∧ exits true [.dispose, .read] = false := by decide

end Ultra.Semantics.Ownership
