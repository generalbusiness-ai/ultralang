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

/-! Passes may replace code or metadata, or veto publication. The isolated
candidate includes its own register values. Diagnostics are intentionally
outside this model because a caller must be able to read a failure. -/
structure Candidate (R : Type) where
  image : Image
  registers : R

abbrev Pass (R : Type) := Candidate R → Option (Candidate R)

def stage (candidate : Candidate R) : List (Pass R) → Option (Candidate R)
  | [] => some candidate
  | pass :: rest => (pass candidate).bind fun next => stage next rest

theorem stage_append (c : Candidate R) (before after : List (Pass R)) :
    stage c (before ++ after) = (stage c before).bind fun x => stage x after := by
  induction before generalizing c with
  | nil => rfl
  | cons pass rest ih => simp [stage, Option.bind_assoc, ih]

def activate (swap : Bool) (live : VM × R) (c : Candidate R) (passes : List (Pass R)) :
    VM × R :=
  match stage c passes with
  | none => live
  | some ready =>
    (if swap then publish live.1 ready.image else replace live.1 ready.image, ready.registers)

/-- A veto at *any* pass preserves active code, registers, epoch, and the
older rollback target, even if earlier passes changed all candidate data. -/
theorem rejected_activation (swap : Bool) (live : VM × R)
    {candidate intermediate : Candidate R} {before : List (Pass R)}
    {veto : Pass R} (after : List (Pass R))
    (progress : stage candidate before = some intermediate)
    (rejected : veto intermediate = none) :
    activate swap live candidate (before ++ veto :: after) = live := by
  simp [activate, stage_append, progress, stage, rejected]

/-- A successful swap retains the pre-swap image, never a partially
optimized candidate. The newly installed register values stay live. -/
theorem published_rollback (live : VM × R)
    {candidate ready : Candidate R} {passes : List (Pass R)}
    (accepted : stage candidate passes = some ready) :
    let installed := activate true live candidate passes
    (rollback installed.1).active = live.1.active ∧ installed.2 = ready.registers := by
  simp [activate, accepted, rollback, publish]

/-- The same admission gate applies before a replacement or a swap. The
source scanner supplies the occurrence count. -/
def pointerPolicy (deny : Bool) (count : Nat) : Pass R :=
  fun candidate => if deny && count > 0 then none else some candidate

theorem pointer_policy_parity (swap : Bool) (live : VM × R) (candidate : Candidate R)
    (deny : Bool) (count : Nat) (passes : List (Pass R)) :
    activate swap live candidate (pointerPolicy deny count :: passes) =
      if deny && count > 0 then live else activate swap live candidate passes := by
  by_cases rejected : deny && count > 0
  · simp only [activate, stage, pointerPolicy, ite_eq_left rejected, Option.bind_none]
  · simp only [activate, stage, pointerPolicy, ite_eq_right rejected, Option.bind_some]

/-- A successful retry after a rejection advances the epoch exactly once
and retains the original live image for rollback. -/
theorem retry_after_rejection (live : VM × R) (bad good : Candidate R)
    (failed retry : List (Pass R)) (ready : Candidate R)
    (rejected : stage bad failed = none) (accepted : stage good retry = some ready) :
    let installed := activate true (activate true live bad failed) good retry
    installed.1.epoch = live.1.epoch + 1 ∧ installed.2 = ready.registers ∧
      (rollback installed.1).active = live.1.active := by
  simp [activate, rejected, accepted, publish, rollback]

/-!
## Projecting retained signature information

A machine word alone is insufficient. The ABI kind 0 represents omitted
annotations, i64, u64 and bool. The pointer ABI kind 7000004 represents
both ptr i64 and ptr u64. The parser stores the disambiguating tag above
two flag bits. Bit zero is independent of the core type (consumption for
parameters, numeric-result handling for returns). Bit one marks omission.

We model the partial projection of an in-bounds slot, assuming the parser
emits the indicated fields. This is a statement about declarations. It
does not establish a heap cell's lifetime, source elaboration correctness
or preservation by native machine code.
-/
namespace SignatureKind

structure Slot where
  abi : Int
  flags : Nat

def abi : Ty → Int
  | .i64 => 0
  | .ref => 7000004

def tag : Ty → Nat
  | .i64 => 23
  | .ref => 7000004

def retain (t : Ty) (low : Bool) : Slot :=
  ⟨abi t, 4 * tag t + low.toNat⟩

def project (s : Slot) : Option Ty :=
  if s.flags % 4 ≥ 2 then none
  else if s.abi = 0 ∧ s.flags / 4 = 23 then some .i64
  else if s.abi = 7000004 ∧ s.flags / 4 = 7000004 then some .ref
  else none

/-- A successful projection requires both the matching ABI and a precise
    declaration. No unsupported or erased tag projects by accident. -/
theorem project_iff (s : Slot) (t : Ty) :
    project s = some t ↔
    s.flags % 4 < 2 ∧ s.abi = abi t ∧ s.flags / 4 = tag t := by
  by_cases omitted : 2 ≤ s.flags % 4
  · simp [project, omitted, Nat.not_lt_of_ge omitted]
  by_cases word : s.abi = 0 ∧ s.flags / 4 = 23
  · cases t <;> simp [project, omitted, Nat.lt_of_not_ge omitted, word.1, word.2, abi, tag]
  cases t <;> simp [project, omitted, Nat.lt_of_not_ge omitted, word, abi, tag]

/-- An omitted annotation has a numeric calling convention, but confers
    no right to claim that a source declaration named an exact type. -/
theorem default_no_projection (a : Int) (consume : Bool) :
    project ⟨a, 2 + consume.toNat⟩ = none := by
  cases consume <;> simp [project]

/-- Ownership bit zero never supplies type evidence. A parameter decoder
    can clear that bit without changing any checked projection. -/
theorem clear_consume (a : Int) (flags : Nat) :
    project ⟨a, flags - flags % 2⟩ = project ⟨a, flags⟩ := by
  have defaultBit : (flags - flags % 2) % 4 ≥ 2 ↔ flags % 4 ≥ 2 := by omega
  have high : (flags - flags % 2) / 4 = flags / 4 := by omega
  simp [project, defaultBit, high]

theorem project_retain (t : Ty) (low : Bool) : project (retain t low) = some t := by
  cases t <;> cases low <;> rfl

theorem project_params (params : List Ty) :
    (params.map (fun t => retain t false)).mapM project = some params := by
  induction params with
  | nil => rfl
  | cons t ts ih => simp [List.mapM_cons, project_retain, ih]

def lower (s : Signature) : List Slot × Slot :=
  (s.1.map (fun t => retain t false), retain s.2 (decide (s.2 = .i64)))

def recover (row : List Slot × Slot) : Option Signature := do
  let params ← row.1.mapM project
  let result ← project row.2
  return (params, result)

/-- Combining signature projection with offset lookup recovers exactly the
    parameter order and return class checked for each core function. -/
theorem packed_recover (p : Program) (i : Nat) (prior : List Ty) :
    (lookup (pack p prior) i).bind (fun s => recover (lower s)) =
    p[i]?.map signature := by
  rw [packed_lookup]
  cases p[i]? with
  | none => rfl
  | some f =>
    change recover (lower (signature f)) = some (signature f)
    simp only [recover, lower, project_params, project_retain]
    rfl

end SignatureKind

end Ultra.Semantics.LiveMetadata
