import Lean
import Ultra

/-!
Run `lake build` and then `lake env lean Audit.lean` from this directory.
Audit the whole imported Ultra library, including private helpers and generated
declarations. A theorem inherits the assumptions of every declaration it uses.
-/

open Lean

run_cmd do
  let header := (← getEnv).header
  -- A new module must be reachable from the package root to be audited.
  let root ← IO.currentDir
  for path in ← (root / "Ultra").walkDir do
    if path.extension == some "lean" then
      let mod ← moduleNameOfFileName path (some root)
      unless header.moduleNames.contains mod do
        throwError "{mod} is missing from the imports of Ultra.lean"
  let allowed := #[``propext, ``Classical.choice, ``Quot.sound]
  let mut checked : Nat := 0
  for mod in header.moduleNames, data in header.moduleData do
    unless (`Ultra).isPrefixOf mod do continue
    for decl in data.constNames do
      for ax in ← collectAxioms decl do
        unless allowed.contains ax do
          throwError "{mod}: {decl} depends on unapproved axiom {ax}"
      checked := checked + 1
  if checked == 0 then throwError "No Ultra declarations found"
  logInfo m!"Checked the axiom dependencies of {checked} Ultra declarations"
