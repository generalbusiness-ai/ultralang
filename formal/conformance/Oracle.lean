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

def main (args : List String) : IO Unit := do
  let [dir] := args | throw (IO.userError "expected an output directory")
  primitives (System.FilePath.mk dir / "primitives.actual")
  redis (System.FilePath.mk dir / "edges.expect")
  stock (System.FilePath.mk dir / "stock.expect")
  effects (System.FilePath.mk dir / "effects.expect")
