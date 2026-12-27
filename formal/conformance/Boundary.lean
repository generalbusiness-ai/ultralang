import Ultra.Semantics.NumberBoundary

/-! Generate independent, one-operation Ultra programs. Only the Lean
    category rule supplies the expected answer. Each negative uses exactly
    the same syntax as a positive destination-type control. -/
open Ultra.Semantics.NumberBoundary

private structure BoundaryType where
  label : String
  spelling : String
  kind : Kind

private def word : BoundaryType := ⟨"i64", "i64", .number⟩
private def byte : BoundaryType := ⟨"u8", "u8", .number⟩
private def refs : List BoundaryType :=
  [⟨"str", "str", .reference true⟩, ⟨"bytes", "bytes", .reference true⟩,
   ⟨"ptr", "ptr u8", .reference false⟩, ⟨"array", "i64[]", .reference true⟩,
   ⟨"record", "Dog", .reference true⟩, ⟨"vector", "Vec<i64>", .reference true⟩,
   ⟨"map", "Map<str,i64>", .reference true⟩, ⟨"option", "Option<i64>", .reference false⟩,
   ⟨"result", "Result<i64,str>", .reference false⟩]

private def programs (dst src : BoundaryType) : List (String × String) := Id.run do
  let t := dst.spelling
  let s := src.spelling
  let start := s!"fn example (x:{s}) effects(io)\n"
  let statement := fun body => s!"{start}  {body}\n  return 0"
  let call := fun param => s!"fn accept ({param}) effects(pure)\n  0\nend\n{start}  return accept x"
  let mut cases :=
    [("call", call s!"a:{t}"),
     ("return", s!"fn example (x:{s}) -> {t} effects(io)\n  return x"),
     ("bind", statement s!"y:{t} = x"),
     ("write", s!"fn example (x:{s}, y:{t}) effects(io)\n  y = x\n  return 0"),
     ("field", s!"struct Slot (value:{t})\n" ++ statement "s = alloc Slot\n  s.value = x"),
     ("adt", s!"enum Packet\n  Data({t})\nend\n" ++ statement "p = Packet.Data(x)"),
     ("some", statement s!"p:Option<{t}> = Some(x)"),
     ("qualified", statement s!"p = Option<{t}>.Some(x)"),
     ("push", statement s!"v = vec_new<{t}>\n  vec_push v x"),
     ("vector", statement s!"v = vec_new<{t}>\n  v[0] = x"),
     ("map", statement s!"m = map_new<str,{t}>\n  m[\"a\"] = x")]
  if dst.label == "i64" then
    cases := ("omitted", call "a") :: cases
  if dst.kind == .number then
    cases := ("array", statement s!"a = array {t} 2\n  a[0] = x") :: cases
  if ["i64", "str", "bytes"].contains t then
    cases := ("key", statement s!"m = map_new<{t},i64>\n  m[x] = 1") :: cases
  return cases

private def emit (dir : System.FilePath) (out : IO.FS.Handle) (site label : String)
    (dst : Kind) (src : Source) (program : String) : IO Unit := do
  let name := s!"{site}-{label}"
  IO.FS.writeFile (dir / s!"{name}.ultra") ("struct Dog (tag:i64)\n" ++ program ++ "\nend\n")
  out.putStrLn s!"{name} {(accepts (.typed dst) src).toNat}"

private def checkPair (dir : System.FilePath) (out : IO.FS.Handle) (dst src : BoundaryType) :
    IO Unit := do
  for (site, body) in programs dst src do
    emit dir out site s!"{src.label}-to-{dst.label}" dst.kind (.value src.kind) body

def main (args : List String) : IO Unit := do
  let [path] := args | throw (IO.userError "expected output directory")
  let dir := System.FilePath.mk path
  let out ← IO.FS.Handle.mk (dir / "boundary.expect") .write
  for dst in [word, byte] ++ refs do
    checkPair dir out dst dst
  for dst in word :: refs do
    let label := s!"i64-to-{dst.label}"
    let t := dst.spelling
    let make := fun body => s!"fn example () effects(io)\n  {body}\n  return 0"
    emit dir out "local" label dst.kind (.value .number)
      (make s!"n:i64 = 5\n  y:{t} = n")
    emit dir out "alias" label dst.kind (.value .number)
      (make s!"n:i64 = 5\n  x = n\n  y:{t} = x")
    emit dir out "mapread" label dst.kind (.value .number)
      (make s!"m = map_new<str,i64>\n  m[\"a\"] = 5\n  x = m[\"a\"]\n  y:{t} = x")
    emit dir out "zero" s!"to-{dst.label}" dst.kind .zeroLiteral
      (make s!"y:{t} = 0")
  for dst in [word, byte] do
    emit dir out "enum" s!"to-{dst.label}" dst.kind (.value .scalarEnum)
      s!"enum Color\n  Red\n  Blue\nend\nfn example (x:Color) -> {dst.spelling} effects(pure)\n  return x"
  for ref in refs do
    checkPair dir out word ref
    checkPair dir out byte ref
    checkPair dir out ref word
