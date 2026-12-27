/-!
# Flat patterns over resolved ADT signatures

A declaration supplies one signature per constructor. A caller resolves
the constructor (including its owning declaration) and substitutes type
arguments before checking fields. An arm identifies that declaration's
case by its discriminant and has a mask of named or ignored fields.
Guards are abstract, total predicates. They do not contribute coverage.
Nested patterns, OR patterns, spelling, layout and lowering lie outside
this model. A field may itself have a compound type.
-/
namespace Ultra.Semantics.GenericADT

structure Signature (T : Type) where
  tag : BitVec 64
  fields : List T

/-- Resolve type parameters without changing arity, order or discriminant. -/
def Signature.specialize (c : Signature T) (resolve : T → U) : Signature U :=
  ⟨c.tag, c.fields.map resolve⟩

/-- The relation relates each declared field to the value in that position. -/
inductive Fields (fits : T → V → Prop) : List T → List V → Prop where
  | empty : Fields fits [] []
  | cons {t v ts vs} : fits t v → Fields fits ts vs → Fields fits (t :: ts) (v :: vs)

def check (accept : T → E → Bool) : List T → List E → Bool
  | [], [] => true
  | t :: ts, e :: es => accept t e && check accept ts es
  | _, _ => false

/-- A local field rule suffices to check the entire constructor. Both
    missing and extra operands are rejected by the executable checker. -/
theorem constructor_sound {accept : T → E → Bool} {eval : E → Option V}
    {fits : T → V → Prop} {ts es}
    (single : ∀ t e, accept t e = true → ∃ v, eval e = some v ∧ fits t v)
    (ok : check accept ts es = true) :
    ∃ vs, es.mapM eval = some vs ∧ Fields fits ts vs := by
  induction ts generalizing es with
  | nil =>
    cases es with
    | nil => exact ⟨[], rfl, .empty⟩
    | cons => contradiction
  | cons t ts ih =>
    cases es with
    | nil => contradiction
    | cons e es =>
      simp only [check, Bool.and_eq_true] at ok
      obtain ⟨v, ev, fv⟩ := single t e ok.1
      obtain ⟨vs, evs, fvs⟩ := ih ok.2
      exact ⟨v :: vs, by simp [List.mapM_cons, ev, evs], .cons fv fvs⟩

inductive Pattern where
  | any
  | ctor (tag : BitVec 64) (binders : List Bool)

def Pattern.matches (p : Pattern) (c : Signature T) : Bool :=
  match p with
  | .any => true
  | .ctor tag bs => tag == c.tag && bs.length == c.fields.length

private def project : List Bool → List T → List T
  | b :: bs, x :: xs => if b then x :: project bs xs else project bs xs
  | _, _ => []

def Pattern.bind (p : Pattern) (xs : List T) : List T :=
  match p with
  | .any => []
  | .ctor _ bs => project bs xs

/-- Ignoring a payload drops its type and its value in lockstep. -/
theorem bind_sound {fits : T → V → Prop} {ts vs} (p : Pattern)
    (ok : Fields fits ts vs) : Fields fits (p.bind ts) (p.bind vs) := by
  cases p with
  | any => exact .empty
  | ctor _ bs =>
    simp only [Pattern.bind]
    induction ok generalizing bs with
    | empty => cases bs <;> exact .empty
    | cons fv _ ih =>
      cases bs with
      | nil => exact .empty
      | cons b bs =>
        cases b with
        | false => exact ih bs
        | true => exact .cons fv (ih bs)

structure Arm where
  pattern : Pattern
  guardId : Option Nat

def enabled (c : Signature T) (test : Nat → Bool) (a : Arm) : Bool :=
  a.pattern.matches c && (a.guardId.map test).getD true

def exhaustive (decl : List (Signature T)) (arms : List Arm) : Bool :=
  decl.all fun c => arms.any fun a => a.pattern.matches c && a.guardId.isNone

def select (c : Signature T) (test : Nat → Bool) (arms : List Arm) : Option Arm :=
  arms.find? (enabled c test)

/-- Coverage gives a first enabled arm for every declared constructor
    and every guard outcome, with a well-typed environment for its body. -/
theorem select_sound {fits : T → V → Prop} {vs decl arms} {c : Signature T}
    (member : c ∈ decl) (fields : Fields fits c.fields vs)
    (covers : exhaustive decl arms = true) (test : Nat → Bool) :
    ∃ a, select c test arms = some a ∧ a.pattern.matches c = true ∧
      Fields fits (a.pattern.bind c.fields) (a.pattern.bind vs) ∧
      ∃ before after, arms = before ++ a :: after ∧
        ∀ prior ∈ before, enabled c test prior = false := by
  obtain ⟨arm, mem, h⟩ := List.any_eq_true.mp (List.all_eq_true.mp covers c member)
  have runs : enabled c test arm = true := by
    simp only [Bool.and_eq_true, Option.isNone_iff_eq_none] at h
    simp [enabled, h.1, h.2]
  cases picked : arms.find? (enabled c test) with
  | none => exact False.elim (List.find?_eq_none.mp picked arm mem runs)
  | some a =>
    obtain ⟨yes, l, r, eq, first⟩ := List.find?_eq_some_iff_append.mp picked
    simp only [enabled, Bool.and_eq_true] at yes
    exact ⟨a, picked, yes.1, bind_sound _ fields, l, r,
      eq, fun prior m => by simpa using first prior m⟩

end Ultra.Semantics.GenericADT
