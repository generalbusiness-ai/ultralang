import Ultra.Semantics.CheckedCoreSafety

/-!
# Live function signatures

The VM indexes parameter types through a flat vector, per-function offsets
and arities. This model relates those parallel tables to the declarations
used by CheckedCore. It assumes the compiler assigned the same type keys.
Register migration and code generation are separate obligations.
-/
namespace Ultra.Semantics.LiveMetadata
open CheckedCore

structure Tables where
  starts : List Nat
  arities : List Nat
  kinds : List Ty
  results : List Ty

abbrev Signature := List Ty × Ty

def signature (f : Func) : Signature := (f.params, f.result)

def lookup (tables : Tables) (i : Nat) : Option Signature := do
  let start ← tables.starts[i]?
  let n ← tables.arities[i]?
  let result ← tables.results[i]?
  return ((tables.kinds.drop start).take n, result)

def offsets (base : Nat) : Program → List Nat
  | [] => []
  | f :: fs => base :: offsets (base + f.params.length) fs

def pack (p : Program) (prior : List Ty := []) : Tables :=
  ⟨offsets prior.length p, p.map (fun f => f.params.length),
   prior ++ p.flatMap Func.params, p.map Func.result⟩

/-- A slot recovers exactly its own parameters even when earlier functions
use different arities, including zero. -/
theorem packed_lookup (p : Program) (i : Nat) (prior : List Ty) :
    lookup (pack p prior) i = p[i]?.map signature := by
  induction p generalizing prior i with
  | nil => simp [lookup, pack, offsets]
  | cons f fs ih =>
    cases i with
    | zero => simp [lookup, pack, offsets, signature]
    | succ i =>
      simpa [lookup, pack, offsets, List.append_assoc] using ih i (prior ++ f.params)

structure Image where
  code : Program
  tables : Tables
  aliasing : List Bool
  frames : List (Option Nat)

def Coherent (image : Image) : Prop :=
  ∀ i, lookup image.tables i = image.code[i]?.map signature

def install (p : Program) (aliasing : List Bool) : Image :=
  ⟨p, pack p, aliasing, []⟩

structure VM where
  active : Image
  previous : Option Image
  epoch : Nat

def publish (vm : VM) (candidate : Image) : VM :=
  ⟨candidate, some vm.active, vm.epoch + 1⟩

def rollback (vm : VM) : VM :=
  match vm.previous with
  | none => vm
  | some old => ⟨old, none, vm.epoch + 1⟩

theorem rollback_metadata (p : Program) (oldFlags : List Bool) (measurements : List (Option Nat))
    (prior : Option Image) (epoch : Nat) (candidate : Image) :
    let old := {install p oldFlags with frames := measurements}
    let restored := rollback (publish ⟨old, prior, epoch⟩ candidate)
    Coherent restored.active ∧ restored.active.frames = measurements ∧
      restored.active.aliasing = oldFlags ∧ restored.previous = none ∧
      restored.epoch = epoch + 2 := by
  exact ⟨fun i => packed_lookup p i [], rfl, rfl, rfl, rfl⟩

/-- The previous implementation restored the return kind alone. -/
example :
    let old := pack [⟨[.i64], .i64, .ret (.slot 0)⟩]
    let fresh := pack [⟨[.ref], .ref, .ret (.slot 0)⟩]
    lookup {old with starts := fresh.starts, kinds := fresh.kinds} 0 =
      some ([.ref], .i64) := by decide

def replace (vm : VM) (fresh : Image) : VM :=
  ⟨fresh, none, vm.epoch + 1⟩

theorem fresh_history (vm : VM) (p : Program) (flags : List Bool) :
    let next := replace vm (install p flags)
    rollback next = next ∧ next.previous = none ∧ Coherent next.active := by
  exact ⟨rfl, rfl, fun i => packed_lookup p i []⟩

end Ultra.Semantics.LiveMetadata
