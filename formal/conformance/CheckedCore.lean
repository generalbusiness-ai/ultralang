import Ultra.Semantics.CheckedCoreWire

/-! Generate raw signed vectors and independent verdicts. One vector per
line, including the empty vector. Expected results stay in a separate file. -/
open Ultra.Semantics.CheckedCore
open Ultra.Semantics.CheckedCore.Wire

private def seeds : List Program :=
  [[], [Witness.forever], [Witness.forged], Witness.counters,
   Witness.parity 4, Witness.quotient 7 0, Witness.quotient (-7) 2,
   [⟨[], .i64, .ret (.lit (-(2^63)))⟩],
   [⟨[], .ref, .bind (.alloc (.lit 1)) (.ret (.slot 0))⟩],
   [⟨[], .i64, .ret (.lit 1)⟩, Witness.forged],
   [⟨[], .i64, .branch (.lit 1) (.bind (.copy (.lit 1)) (.ret (.slot 0)))
      (.ret (.slot 0))⟩],
   [⟨[], .i64, .branch (.lit 1) (.ret (.lit 0))
      (.branch (.lit 1) (.ret (.lit 1)) (.ret (.lit 2)))⟩]]

private def corpus : Array Words := Id.run do
  let mut out := #[]
  -- Change every word of each seed including lengths, arities, opcodes,
  -- constructor tags, indices, result types and literal bit patterns.
  for p in seeds do
    let ws := encode p
    out := out.push ws
    out := out.push (ws ++ [0])
    for i in [:ws.length] do
      out := out.push (ws.take i)
      for v in ([-(2^63), -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 2^63 - 1] : Words) do
        if ws[i]? != some v then out := out.push (ws.set i v)
  -- Every operator, both result types, arity and call-site permutations.
  -- The innermost scope holds a word and then a pointer. Slot 2 is absent.
  let args : List Arg := [.lit 0, .lit (-1), .slot 0, .slot 1, .slot 2]
  for a in args do
    for b in args do
      for ty in [Ty.i64, .ref] do
        let scope := fun body => Func.mk [] ty (.bind (.alloc (.lit 5)) (.bind (.copy (.lit 8)) body))
        for op in [Op.copy a, .add a b, .sub a b, .div a b, .alloc a, .load a, .store a b] do
          out := out.push (encode [scope (.bind op (.ret (.slot 0)))])
        for c in args do
          out := out.push (encode [scope (.branch c (.ret a) (.ret b))])
        for ts in [[Ty.i64, .ref], [.ref, .i64], [.i64, .i64], [.ref, .ref]] do
          for actual in [[a], [a, b], [a, b, a]] do
            out := out.push (encode [scope (.call 1 actual (.ret (.slot 0))), ⟨ts, ty, .ret (.slot 0)⟩])
  return out

def main (args : List String) : IO Unit := do
  let [dest] := args | throw (IO.userError "expected an output directory")
  let inputs ← IO.FS.Handle.mk (dest ++ "/programs") .write
  let expected ← IO.FS.Handle.mk (dest ++ "/expected") .write
  let mut passed := 0
  for ws in corpus, i in [:corpus.size] do
    let ok := verify ws
    inputs.putStrLn (String.intercalate " " (ws.map toString))
    expected.putStrLn s!"{i} {ok.toNat}"
    if ok then passed := passed + 1
  IO.println s!"Lean accepted {passed} and rejected {corpus.size - passed} word vectors"
