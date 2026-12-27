/-!
# Adjacent closing angle brackets

The scanner projects the prefix of the current token stream onto single
angle brackets. At a less-than sign, it knows whether the preceding name
is adjacent, local and a recognized generic function (including built-ins).
These lookup results are inputs to this model. No name resolution is assumed.
-/
namespace Ultra.Semantics.TypeArguments

inductive Angle where
  | less (name : List Char) (adjacent isLocal generic : Bool)
  | greater

def capital (c : Char) : Bool := 'A' ≤ c && c ≤ 'Z'

def typeName (name : List Char) (isLocal : Bool) : Bool :=
  match name with
  | '_' :: c :: _ => !isLocal && capital c
  | c :: _ => capital c
  | [] => false

def advance (depth : Nat) : Angle → Nat
  | .less name adjacent isLocal generic =>
    if adjacent && (typeName name isLocal || generic) then depth + 1 else depth
  | .greater => depth - 1

def splits (tokens : List Angle) : Prop := 2 ≤ tokens.foldl advance 0

/-- Marking a capitalized type private preserves the decision at any later
    double angle bracket, including after other lists have opened and closed. -/
theorem private_preserves_split (pref rest : List Angle) (c : Char) (name : List Char)
    (adjacent generic : Bool) (letter : capital c) :
    splits (pref ++ .less ('_' :: c :: name) adjacent false generic :: rest) ↔
    splits (pref ++ .less (c :: name) adjacent false generic :: rest) := by
  have h : c ≠ '_' := by
    rintro rfl
    contradiction
  simp [splits, List.foldl_append, advance, typeName, h, letter]

/-- Any number of comparisons with underscore-prefixed locals that are
    not generic function names leave a following shift intact. -/
theorem local_comparisons_shift (names : List (List Char)) (pref : List Angle)
    (shift : ¬splits pref) :
    ¬splits (pref ++ names.map fun n => .less ('_' :: n) true true false) := by
  have unchanged (d : Nat) :
      (names.map fun n => Angle.less ('_' :: n) true true false).foldl advance d = d := by
    clear shift
    induction names with
    | nil => rfl
    | cons n ns ih =>
      have localName : typeName ('_' :: n) true = false := by cases n <;> rfl
      simp [advance, localName, ih]
  simpa only [splits, List.foldl_append, unchanged] using shift

example : splits [.less "width".toList true false true, .less "_Local".toList true false false] := by
  unfold splits
  decide

end Ultra.Semantics.TypeArguments
