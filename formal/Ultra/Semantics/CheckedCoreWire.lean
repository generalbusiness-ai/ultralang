import Ultra.Semantics.CheckedCoreSafety

/-!
# From flat signed words to the checked core

The independent Ultra verifier consumes a flat vector. These definitions
describe its wire format and decode untrusted input before applying the
executable checker. Every representable raw tree round-trips, including
ill-typed trees. Admission additionally requires an exact encoding, so no
unconsumed words can be silently ignored. The native implementation is
compared differentially with the verified model.
-/
namespace Ultra.Semantics.CheckedCore.Wire

abbrev Words := List Int
abbrev Reader (α : Type) := Words → Option (α × Words)

def putTy : Ty → Words
  | .i64 => [0]
  | .ref => [1]

def putArg : Arg → Words
  | .lit w => [0, w.toInt]
  | .slot i => [1, i]

def putOp : Op → Words
  | .copy a => 1 :: putArg a
  | .add a b => 2 :: (putArg a ++ putArg b)
  | .sub a b => 3 :: (putArg a ++ putArg b)
  | .div a b => 4 :: (putArg a ++ putArg b)
  | .alloc a => 5 :: putArg a
  | .load a => 6 :: putArg a
  | .store a b => 7 :: (putArg a ++ putArg b)

def putTerm : Term → Words
  | .ret a => 0 :: putArg a
  | .bind op k => putOp op ++ putTerm k
  | .branch c y n => 8 :: (putArg c ++ putTerm y ++ putTerm n)
  | .call i args k => 9 :: i :: args.length :: (args.flatMap putArg ++ putTerm k)

def putFunc (f : Func) : Words :=
  let body := putTerm f.body
  f.params.length :: (putTy f.result ++ f.params.flatMap putTy ++ ((body.length : Int) :: body))

def encode (p : Program) : Words := p.length :: p.flatMap putFunc

def readTy : Reader Ty
  | 0 :: rest => some (.i64, rest)
  | 1 :: rest => some (.ref, rest)
  | _ => none

def readArg : Reader Arg
  | 0 :: w :: rest => some (.lit (BitVec.ofInt 64 w), rest)
  | 1 :: i :: rest => if i < 0 then none else some (.slot i.toNat, rest)
  | _ => none

def many (read : Reader α) : Nat → Reader (List α)
  | 0, words => some ([], words)
  | count + 1, words => do
    let (x, tail) ← read words
    let (xs, rest) ← many read count tail
    return (x :: xs, rest)

def unary (op : Arg → Op) (words : Words) : Option (Op × Words) := do
  let (a, rest) ← readArg words
  return (op a, rest)

def binary (op : Arg → Arg → Op) (words : Words) : Option (Op × Words) := do
  let (a, tail) ← readArg words
  let (b, rest) ← readArg tail
  return (op a b, rest)

/-- Each instruction consumes at least one word, so the declared body
length supplies sufficient recursion fuel for every valid term. -/
def readTerm : Nat → Reader Term
  | 0, _ => none
  | _ + 1, [] => none
  | fuel + 1, tag :: ws => do
    match tag with
    | 0 =>
      let (a, rest) ← readArg ws
      return (.ret a, rest)
    | 8 =>
      let (c, afterCond) ← readArg ws
      let (y, afterYes) ← readTerm fuel afterCond
      let (n, rest) ← readTerm fuel afterYes
      return (.branch c y n, rest)
    | 9 =>
      let i :: argc :: ops := ws | none
      if i < 0 || argc < 0 then none else
        let (args, afterArgs) ← many readArg argc.toNat ops
        let (k, rest) ← readTerm fuel afterArgs
        return (.call i.toNat args k, rest)
    | _ =>
      let (op, tail) ← match tag with
        | 1 => unary .copy ws
        | 2 => binary .add ws
        | 3 => binary .sub ws
        | 4 => binary .div ws
        | 5 => unary .alloc ws
        | 6 => unary .load ws
        | 7 => binary .store ws
        | _ => none
      let (k, rest) ← readTerm fuel tail
      return (.bind op k, rest)

def readFunc : Reader Func
  | [] => none
  | arity :: ws => do
    if arity < 0 then none else
      let (result, ps) ← readTy ws
      let (params, size :: body) ← many readTy arity.toNat ps | none
      if size < 0 || size.toNat > body.length then none else
        let (term, []) ← readTerm size.toNat (body.take size.toNat) | none
        return (⟨params, result, term⟩, body.drop size.toNat)

def representable (ws : Words) : Bool :=
  ws.all fun w => decide (-(2^63) ≤ w ∧ w < 2^63)

def parse : Words → Option Program
  | [] => none
  | count :: rest => do
    if count < 0 then none else
      let (fs, []) ← many readFunc count.toNat rest | none
      return fs

def decode (ws : Words) : Option Program := do
  let p ← parse ws
  if representable ws && decide (encode p = ws) then some p else none

def verify (ws : Words) : Bool :=
  match decode ws with
  | none => false
  | some p => check p

@[simp] theorem read_ty (t : Ty) (tail : Words) :
    readTy (putTy t ++ tail) = some (t, tail) := by cases t <;> rfl

@[simp] theorem read_arg (a : Arg) (tail : Words) :
    readArg (putArg a ++ tail) = some (a, tail) := by
  cases a <;> simp [putArg, readArg, BitVec.ofInt_toInt]

theorem read_many {put : α → Words} {read : Reader α}
    (one : ∀ x rest, read (put x ++ rest) = some (x, rest)) (xs : List α) (tail : Words) :
    many read xs.length (xs.flatMap put ++ tail) = some (xs, tail) := by
  induction xs with
  | nil => rfl
  | cons x xs ih => simp [many, List.append_assoc, one, ih]

theorem read_term (t : Term) (tail : Words) (fuel : Nat)
    (enough : (putTerm t).length ≤ fuel) :
    readTerm fuel (putTerm t ++ tail) = some (t, tail) := by
  induction t generalizing fuel tail with
  | ret a =>
    cases fuel with
    | zero => simp [putTerm] at enough
    | succ fuel => simp [putTerm, readTerm]
  | bind op k ih =>
    have pos : 0 < (putOp op).length := by cases op <;> simp [putOp]
    simp only [putTerm, List.length_append] at enough
    cases fuel with
    | zero => omega
    | succ fuel =>
      have next := ih tail fuel (by omega)
      cases op <;> simp [putTerm, putOp, readTerm, unary, binary, List.append_assoc, next]
  | branch c y n iy ineg =>
    simp only [putTerm, List.length_append, List.length_cons] at enough
    cases fuel with
    | zero => omega
    | succ fuel =>
      have yes := iy (putTerm n ++ tail) fuel (by omega)
      have no := ineg tail fuel (by omega)
      simp [putTerm, readTerm, List.append_assoc, yes, no]
  | call i args k ih =>
    simp only [putTerm, List.length_append, List.length_cons] at enough
    cases fuel with
    | zero => omega
    | succ fuel =>
      have next := ih tail fuel (by omega)
      simp [putTerm, readTerm, List.append_assoc, read_many read_arg, next]

theorem read_func (f : Func) (tail : Words) :
    readFunc (putFunc f ++ tail) = some (f, tail) := by
  have body := read_term f.body [] (putTerm f.body).length (Nat.le_refl _)
  rw [List.append_nil] at body
  simp [putFunc, readFunc, List.append_assoc, read_many read_ty, body]
  omega

theorem parse_encode (p : Program) : parse (encode p) = some p := by
  have all := read_many read_func p []
  rw [List.append_nil] at all
  simp [encode, parse, all]

/-- Body extents, call arities, indices and every signed literal survive
the representation boundary. This requires no typing assumption. -/
theorem decode_iff {ws : Words} {p : Program} :
    decode ws = some p ↔ representable ws ∧ encode p = ws := by
  constructor
  · intro ok
    simp [decode, Option.bind_eq_some_iff] at ok
    exact ok.2
  · rintro ⟨range, rfl⟩
    simp [decode, parse_encode, range]

theorem verify_iff {ws : Words} :
    verify ws ↔ representable ws ∧ ∃ p, encode p = ws ∧ check p := by
  constructor
  · intro ok
    unfold verify at ok
    split at ok
    · contradiction
    next p found =>
      obtain ⟨range, exactWords⟩ := decode_iff.mp found
      exact ⟨range, p, exactWords, ok⟩
  · rintro ⟨range, p, exactWords, checked⟩
    have recovered := decode_iff.mpr ⟨range, exactWords⟩
    simp [verify, recovered, checked]

/-- Untrusted words accepted by this verifier denote a program with an
accounted execution for *every* budget. -/
theorem verified_run {ws : Words} (ok : verify ws) :
    ∃ p main, encode p = ws ∧ p[0]? = some main ∧ ∀ fuel,
      Accounted p (start main) main.result fuel (run p fuel) := by
  obtain ⟨_, p, exactWords, checked⟩ := verify_iff.mp ok
  obtain ⟨main, entry, safe⟩ := run_sound checked
  exact ⟨p, main, exactWords, entry, safe⟩

example : verify (encode Witness.counters) = true := by decide
example : verify [1, 0, 0, 3, 0, 0, 7, 9] = false := by decide
example : verify [1, 0, 0, 3, 0, 0, 2^63] = false := by decide
example : verify [1, 0, 0, 3, 0, 0, -(2^63)] = true := by decide

end Ultra.Semantics.CheckedCore.Wire
