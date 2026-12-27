import Ultra.Semantics.CheckedCoreWire

/-! The producer compiles the same functions natively and to production
IR. Check the wire independently, then compare its execution in the Lean
semantics with both observed results, including signed overflow. -/
open Ultra.Semantics.CheckedCore
open Ultra.Semantics.CheckedCore.Wire

namespace Ultra.Semantics.CheckedBridge

/-- A zero timestamp means the native slot is uninitialized. Each write
    pushes a binding at index zero in the core and records the new depth. -/
def readSlot (locals : Locals) (birth : Nat → Nat) (slot : Nat) : Option Val :=
  if birth slot = 0 ∨ birth slot > locals.length then none
  else locals[locals.length - birth slot]?

/-- The stack translation implements destructive assignment. Reading the
    overwritten slot returns the new value. Every other read, including
    an uninitialized slot or an earlier copy, gives exactly the old answer. -/
theorem write_slot (locals : Locals) (birth : Nat → Nat) (dst src : Nat) (v : Val)
    (bounded : ∀ slot, birth slot ≤ locals.length) :
    readSlot (v :: locals) (fun i => if i = dst then locals.length + 1 else birth i) src =
      if src = dst then some v else readSlot locals birth src := by
  by_cases hit : src = dst
  · simp [readSlot, hit]
  · have old := bounded src
    have shift : locals.length + 1 - birth src = locals.length - birth src + 1 := by omega
    have fresh : birth src ≤ locals.length + 1 := by omega
    simp [readSlot, hit, shift, Nat.not_lt_of_ge old, Nat.not_lt_of_ge fresh]

end Ultra.Semantics.CheckedBridge

private def checkLine (line : String) : Bool := Id.run do
  let some (native :: vm :: words) := (line.splitOn " ").mapM String.toInt? | return false
  let some p := decode words | return false
  if !check p then return false
  -- One transition per binding, call or return is less than the wire size.
  let .done (.word value) := run p words.length | return false
  return native == value.toInt && vm == value.toInt

def main (args : List String) : IO Unit := do
  let [path] := args | throw (IO.userError "expected a projection journal")
  let rows ← IO.FS.lines path
  unless rows.size == 1 + 8 + 3 * 8 * 8 do
    throw (IO.userError s!"expected 201 programs, got {rows.size}")
  for row in rows, i in [:rows.size] do
    unless checkLine row do throw (IO.userError s!"projection {i} rejected or disagreed: {row}")
  IO.println s!"Native, IR VM and checked Lean execution agreed on {rows.size} projections"
