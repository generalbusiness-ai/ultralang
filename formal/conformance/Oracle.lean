import Ultra

/-! Emit predictions from the proof definitions for the independent native tests. -/
open Ultra.Semantics

private def actions : List Redis.Action :=
  [.beginLoad, .loadOk, .loadError, .startServing, .initError,
   .connOpen, .connClose, .stopClean, .stopError]

private def redis (file : System.FilePath) : IO Unit := do
  let out ← IO.FS.Handle.mk file .write
  for phase in [:4] do
    for enabled in [:2] do
      for loaded in [:2] do
        for clients in [:257] do
          for failed in [:2] do
            let s : Redis.State := ⟨phase, enabled, loaded, clients, failed⟩
            for a in actions, i in [:actions.length] do
              let result := Redis.rules.step s a
              let t := result.getD s
              out.putStrLn (s!"edge {phase} {enabled} {loaded} {clients} {failed} {i} " ++
                s!"{result.isSome.toNat} {t.phase} {t.enabled} {t.loaded} {t.conns} {t.error}")

private def stock (file : System.FilePath) : IO Unit := do
  let out ← IO.FS.Handle.mk file .write
  for s in Stock.states do
    for i in [:7] do
      let a := if i = 6 then Stock.Action.sell else .fill (Int.ofNat i - 1)
      let result := Stock.rules.step s a
      let t := result.getD s
      out.putStrLn s!"stock {s.stock} {s.sold} {i} {result.isSome.toNat} {t.stock} {t.sold}"

private def clauses : List (String × Effects.Clause) :=
  [("pure", .pure), ("read", .grants .read), ("write", .grants .write),
   ("alloc", .grants .alloc), ("io", .grants .io), ("state", .grants .state),
   ("trap", .grants .trap), ("audit", .grants (.user 0)), ("net", .grants (.user 1))]

private def effects (file : System.FilePath) : IO Unit := do
  let out ← IO.FS.Handle.mk file .write
  for (caller, a) in clauses do
    for (callee, b) in clauses do
      let p : Effects.Program 2 := fun f =>
        if f = 0 then ⟨a, [.call 1]⟩ else ⟨b, []⟩
      out.putStrLn s!"{caller} {callee} {(Effects.check p).toNat}"

-- Interpret the actual native descriptors with the executable Lean model.
private def primitives (file : System.FilePath) : IO Unit := do
  let rows ← IO.FS.lines file
  unless rows.size == 317 do throw (IO.userError "incomplete primitive inventory")
  for i in [:rows.size] do
    let [some id, some word, some eff, some a, some b, some c, some d] :=
      (rows[i]!.splitOn " ").map String.toNat?
      | throw (IO.userError s!"bad primitive row {i}")
    unless id == i && Primitive.valid word &&
        (Primitive.effects word).toNat == eff &&
        [a, b, c, d] == ([0,1,2,3].map (Primitive.access word)) do
      throw (IO.userError s!"inconsistent effect or memory rights on primitive {i}")

private def observe : PairReturns.Program
  | 0 => .load 0 0
  | 1 => .load 1 8
  | 2 => .zero 0 5
  | 3 => .add 1 1 1
  | 4 => .done 1
  | 5 => .add 1 1 2
  | _ => .done 1

private def pairResults (file : System.FilePath) : IO Unit := do
  let out ← IO.FS.Handle.mk file .write
  let points := (List.range 513).map (fun (i : Nat) => Int.ofNat i - 256) ++ [-(2^63), 2^63-1]
  for x in points do
    let pair : PairReturns.Pair := ⟨if x < 0 then 0 else 1, BitVec.ofInt 64 x⟩
    let frame : PairReturns.Frame := fun i => if i == 2 then 1 else 0
    let .value v := PairReturns.run observe (some pair) 8 0 frame
      | throw (IO.userError "incomplete caller")
    out.putStrLn (toString v.toInt)

private def properties (file : System.FilePath) : IO Unit := do
  let out ← IO.FS.Handle.mk file .write
  for i in [:7] do
    for j in [:33] do
      let left : Property.Interval := ⟨-2, Int.ofNat i - 3⟩
      match Property.checkPairs (fun p => if p.1 < p.2 then 1 else 0)
          left ⟨0, 4⟩ (Int.ofNat j - 1) with
      | .verified n => out.putStrLn s!"pass {n}"
      | .incomplete n => out.putStrLn s!"short {n}"
      | .invalid => out.putStrLn "invalid"
      | .counterexample n (x, y) => out.putStrLn s!"fail {n} {x} {y}"

def main (args : List String) : IO Unit := do
  let [dir] := args | throw (IO.userError "expected an output directory")
  primitives (System.FilePath.mk dir / "primitives.actual")
  pairResults (System.FilePath.mk dir / "pairs.expect")
  properties (System.FilePath.mk dir / "properties.expect")
  redis (System.FilePath.mk dir / "edges.expect")
  stock (System.FilePath.mk dir / "stock.expect")
  effects (System.FilePath.mk dir / "effects.expect")
