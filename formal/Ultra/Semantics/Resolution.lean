/-!
# Module-local names

Fix one spelling in a merged source. A declaration includes its owner and
kind. The visibility flag summarizes exports and privacy. The index stores
only whether each scope offers zero, one or several declarations. This rule
uses the defining module of the expression, including a called function body.

The compiler rejects duplicate declarations within a module. We model that
case as ambiguous. The result concerns the index after registration. Header
parsing, the representation of keys in native maps and the visibility flags
supplied by the loader are separate obligations.
-/

namespace Ultra.Semantics.Resolution

structure Decl where
  owner : Nat
  visible : Bool
  kind : Nat
  id : Nat
  deriving DecidableEq

inductive Choice where
  | absent
  | one (d : Decl)
  | ambiguous
  deriving DecidableEq

def summarize : List Decl → Choice
  | [] => .absent
  | [d] => .one d
  | _ :: _ :: _ => .ambiguous

def Choice.add (d : Decl) : Choice → Choice
  | .absent => .one d
  | _ => .ambiguous

theorem summarize_cons (d : Decl) (ds : List Decl) :
    summarize (d :: ds) = (summarize ds).add d := by
  match ds with
  | [] | [_] | _ :: _ :: _ => rfl

structure Index where
  own : Choice
  shared : Choice

def build (m : Nat) : List Decl → Index
  | [] => ⟨.absent, .absent⟩
  | d :: ds =>
    let i := build m ds
    ⟨if d.owner == m then i.own.add d else i.own,
     if d.visible then i.shared.add d else i.shared⟩

/-- The two small summaries capture the full candidate lists. -/
theorem build_eq (m : Nat) (ds : List Decl) :
    build m ds = ⟨summarize (ds.filter (·.owner == m)), summarize (ds.filter (·.visible))⟩ := by
  induction ds with
  | nil => rfl
  | cons d ds ih =>
    simp only [build, ih, List.filter_cons]
    split <;> split <;> simp [summarize_cons]

def Index.resolve (i : Index) : Choice :=
  match i.own with
  | .absent => i.shared
  | found => found

/-- A declaration of any kind shadows every import, even a public name
    shared by several other modules. A wrong kind cannot trigger fallback. -/
theorem local_first {m : Nat} {ds : List Decl} {d : Decl}
    (own : ds.filter (·.owner == m) = [d]) :
    (build m ds).resolve = .one d := by
  rw [build_eq, own]
  rfl

theorem imported_iff {m : Nat} {ds : List Decl} {d : Decl}
    (noLocal : ds.filter (·.owner == m) = []) :
    (build m ds).resolve = .one d ↔ ds.filter (·.visible) = [d] := by
  rw [build_eq, noLocal]
  change summarize _ = _ ↔ _
  generalize ds.filter (·.visible) = visible
  match visible with
  | [] | [_] | _ :: _ :: _ => simp [summarize]

theorem summary_perm {a b : List Decl} (p : a.Perm b) : summarize a = summarize b := by
  induction p with
  | nil => rfl
  | cons _ _ ih => rw [summarize_cons, summarize_cons, ih]
  | swap => rfl
  | trans _ _ ih jk => exact ih.trans jk

/-- The resolution is independent of dependency traversal order, keeping
    declaration identities fixed. -/
theorem resolve_perm (m : Nat) {a b : List Decl} (p : a.Perm b) :
    (build m a).resolve = (build m b).resolve := by
  rw [build_eq, build_eq, summary_perm (p.filter (·.owner == m)), summary_perm (p.filter (·.visible))]

-- #180. The two LIMITs at the call and declaration sites must stay distinct.
private def limits : List Decl := [⟨1, true, 0, 10⟩, ⟨2, true, 0, 5⟩]
example : (build 1 limits).resolve = .one ⟨1, true, 0, 10⟩ := by decide
example : (build 2 limits).resolve = .one ⟨2, true, 0, 5⟩ := by decide
example : (build 3 limits).resolve = .ambiguous := by decide

/-! #194. The loader has already supplied positive IDs and nonempty
    paths. Repeating an identical pair resumes a module. The inverse table
    excludes both forms of ambiguity before looking up a live contract. -/

structure Modules where
  path : Nat → Option String
  number : String → Option Nat

def Modules.empty : Modules := ⟨fun _ => none, fun _ => none⟩

def Modules.coherent (m : Modules) : Prop :=
  ∀ i p, m.path i = some p ↔ m.number p = some i

def Modules.register (m : Modules) (i : Nat) (p : String) : Option Modules :=
  if m.number p = some i then some m
  else if m.number p = none ∧ m.path i = none then
    some ⟨fun j => if j = i then some p else m.path j,
          fun q => if q = p then some i else m.number q⟩
  else none

theorem empty_coherent : Modules.empty.coherent := by
  intro i p
  simp [Modules.empty]

theorem register_coherent {m n : Modules} {i : Nat} {p : String}
    (valid : m.coherent) (ok : m.register i p = some n) :
    n.coherent ∧ n.path i = some p := by
  unfold Modules.register at ok
  split at ok
  · rename_i repeated
    cases ok
    exact ⟨valid, (valid i p).mpr repeated⟩
  split at ok
  · rename_i fresh
    cases ok
    refine ⟨?_, by simp⟩
    intro j q
    by_cases a : j = i
    · subst j
      by_cases b : q = p
      · subst q; simp
      · simp [b, Ne.symm b, (valid i q).symm, fresh.2]
    · by_cases b : q = p
      · subst q; simp [a, Ne.symm a, valid j p, fresh.1]
      · simp [a, b, valid j q]
  · contradiction

/-- Another header can never rewrite an earlier declaration's path. -/
theorem registration_preserves {m n : Modules} {i j : Nat} {p q : String}
    (old : m.path j = some q) (ok : m.register i p = some n) :
    n.path j = some q := by
  unfold Modules.register at ok
  split at ok
  · cases ok; exact old
  split at ok
  · rename_i fresh
    cases ok
    have distinct : j ≠ i := by
      intro same
      subst j
      simp [fresh.2] at old
    simp [distinct, old]
  · contradiction

/-- Lookup by module number and lookup by path identify the same
    declaration owner in a coherent table. -/
theorem identity_unique {m : Modules} {i j : Nat} {p q : String}
    (valid : m.coherent) (a : m.path i = some p) (b : m.path j = some q) :
    i = j ↔ p = q := by
  constructor
  · intro h; subst j
    exact Option.some.inj (a.symm.trans b)
  · intro h; subst q
    exact Option.some.inj (((valid i p).mp a).symm.trans ((valid j p).mp b))

end Ultra.Semantics.Resolution
