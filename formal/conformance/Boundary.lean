import Ultra.Semantics.NumberBoundary

/-! Generate independent Ultra programs with one observed boundary. Only the Lean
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

/-- A known numeric result may pass through a projection or a control-flow
    join before its first use at a typed destination. Each source runs once
    per destination, with the same program accepting an ordinary i64. -/
private def numericSources (t : String) : List (String × String) :=
  let assign := fun (e : String) => s!"y:{t} = {e}"
  let program := fun (args body : String) => s!"fn example ({args}) effects(io)\n  {body}\n  return 0"
  let read := fun args e => program args (assign e)
  let iter := fun (args names source e : String) =>
    program args s!"for {names} in {source}; {assign e}; end"
  let constants := "const N=7\nconst WORDS=[1,2,3]\nconst DIGITS:[u8]=[51,52]\n"
  let nested := "struct Box (dog:Dog, count:u64, ready:bool, data:[i64;4])\n"
  let math := "p:i64, q:i64, f:bool"
  [("literal", read "" "5"),
   ("named", constants ++ read "" "N"),
   ("table", constants ++ read "p:i64" "WORDS[p]"),
   ("constget", constants ++ read "p:i64" "const_get WORDS p"),
   ("constlen", constants ++ read "" "const_len WORDS"),
   ("constbyte", constants ++ read "p:i64" "DIGITS[p]"),
   ("nestedfield", nested ++ read "x:Box" "x.dog.tag"),
   ("unsignedfield", nested ++ read "x:Box" "x.count"),
   ("boolfield", nested ++ read "x:Box" "x.ready"),
   ("fixedarray", nested ++ read "x:Box" "x.data[0]"),
   ("arrayread", read "a:i64[]" "a[0]"),
   ("vectorread", read "v:Vec<i64>" "v[0]"),
   ("vectorpop", read "v:Vec<i64>" "vec_pop v"),
   ("mapvalue", read "m:Map<str,i64>" "map_val_i64 m 0"),
   ("optionpredicate", read "o:Option<i64>" "o.is_some()"),
   ("resultpredicate", read "r:Result<i64,str>" "r.is_err()"),
   ("optionread", read "o:Option<i64>" "o.unwrap_or(7)"),
   ("clock", read "" "clock_ns"),
   ("arglength", read "" "arg_len 0"),
   ("rangeindex", iter "" "i" "0..3" "i"),
   ("vectorindex", iter "v:Vec<bytes>" "i,x" "v" "i"),
   ("vectoritem", iter "v:Vec<i64>" "x" "v" "x"),
   ("textitem", iter "s:str" "ch" "s" "ch"),
   ("tableitem", constants ++ iter "" "x" "WORDS" "x"),
   ("negated", read "p:i64" "-p"),
   ("shifted", read math "((p + q) << 2) ^ q"),
   ("negatedsum", read math "-(p + q)"),
   ("join", read math "if f then p + q else p - q end"),
   ("zerojoin", read math "if f then 0 else -(p + q) end"),
   ("joinedalias", program math s!"n = if f then p * q else q - p end; x=n; {assign "x"}"),
   ("joinedshift", program math s!"n = if f then p + q else p * q end; {assign "(n << 2) ^ q"}"),
   ("nestedjoin", read math "if f then (if p then -q else q * 2 end) else (p ^ q) end")]

/-- Branches use the same resolved parameter. The join cannot invent a
    conversion, so the declaration must enforce exactly the direct rule. -/
private def checkBlocks (dir : System.FilePath) (out : IO.FS.Handle)
    (dst src : BoundaryType) : IO Unit := do
  let label := s!"{src.label}-to-{dst.label}"
  let bind := fun value =>
    s!"fn example (x:{src.spelling}, flag:i64) -> i64 effects(io)\n  y:{dst.spelling} = {value}\n  return 0"
  let check := fun site value => emit dir out site label dst.kind (.value src.kind) (bind value)
  check "ifblock" "if flag\n    x\n  else\n    x\n  end"
  check "matchblock" "match flag\n    1 => x\n    _ => x\n  end"
  let aliases := ["u64", "bool"]
  if aliases.contains dst.label || aliases.contains src.label then
    check "bind" "x"

/-- An omitted parameter or result denotes a word. Read the type on
    either side of the call, and after copying or narrowing a number. -/
private def checkWords (dir : System.FilePath) (out : IO.FS.Handle)
    (t : BoundaryType) : IO Unit := do
  let read := fun (site : String) (src : BoundaryType) (input body : String) =>
    emit dir out site s!"{src.label}-to-{t.label}" t.kind (.value src.kind)
      s!"fn example ({input}) -> i64 effects(io)\n  {body}\n  y:{t.spelling} = x\n  return 0"
  read "omittedparam" word "p" "x = p"
  read "bytecopy" byte "p:u8" "x = p"
  read "narrowcopy" byte "p:i64" "x:u8 = p"
  read "narrowalias" byte "p:i64" "b:u8 = p\n  x = b"
  emit dir out "omittedresult" s!"i64-to-{t.label}" t.kind (.value .number)
    ("fn number (x:i64) effects(pure)\n  return x\nend\n" ++
      s!"fn example (x:i64) -> i64 effects(io)\n  y:{t.spelling} = number x\n  return 0")
  emit dir out "omittedreturn" s!"{t.label}-to-i64" .number (.value t.kind)
    s!"fn example (x:{t.spelling}) effects(io)\n  return x"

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
  for dst in word :: refs do
    for (site, body) in numericSources dst.spelling do
      emit dir out site s!"i64-to-{dst.label}" dst.kind (.value .number) body
  for src in word :: refs do
    emit dir out "unary" s!"{src.label}-to-i64" .number (.value src.kind)
      s!"fn example (p:{src.spelling}) -> i64 effects(io)\n  return -p"
  let numbers : List BoundaryType := [word, byte, ⟨"u64", "u64", .number⟩, ⟨"bool", "bool", .number⟩]
  for t in numbers ++ refs do
    checkBlocks dir out t t
  for num in numbers do
    for ref in refs do
      checkBlocks dir out num ref
      checkBlocks dir out ref num
  for t in word :: refs do
    checkWords dir out t
