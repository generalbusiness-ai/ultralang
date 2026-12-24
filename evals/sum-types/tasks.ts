export type Design = "A" | "B" | "C";

export interface EvalTask {
  id: string;
  title: string;
  category: "sum-type" | "c-overlay" | "evolution";
  description: string;
  /** Required function signatures & behavioral spec shared across designs (design-specific type names injected by prompt builder). */
  promptSpec: Record<Design, string>;
  /** UltraLang test block appended to the candidate solution before lowering & running with `ultrac test --native`. */
  testHarness: Record<Design, string>;
  /** Canonical minimal reference solution for each design. */
  reference: Record<Design, string>;
  /** Exact struct byte sizes for layout analysis: { C_flat, A_union, B_enum, B_niche } */
  layoutBytes: {
    C_flat: number;
    A_union: number;
    B_enum: number;
    B_niche: number;
    notes: string;
  };
}

export const DESIGN_MICRO_SPECS: Record<Design, string> = {
  A: `UltraLang micro-spec (Design A: struct(union) + explicit tag):
- Comments: \`// ...\`. Statements end with newline or \`;\`. Blocks close with \`end\`.
- Variables & operators: bind/assign directly without \`let\` (\`x = 0\`, \`x += 1\`); boolean ops are \`&&\`, \`||\`, \`!\` (never \`and\`/\`or\`). String escapes use \`\\"\`.
- Functions: \`fn name (a: i64, b: bytes) -> i64 effects(read,write,alloc) ... end\`.
  Valid effects: \`pure\`, \`read\`, \`write\`, \`alloc\`, \`io\`, \`trap\`. Always declare \`effects(...)\` on every \`fn\`.
  If a function allocates structs/bytes or calls \`fmt\`, include \`read,write,alloc\`. If it indexes bytes/slices or divides, include \`trap\` if needed.
- Builtins: \`bytes_new(cap)\`, \`bytes_push(b, s)\`, \`bytes_push_u8(b, c)\`, \`bytes_push_i64(b, n)\`, \`bytes_ptr(b)\`, \`b.len\`, \`b[i]\`, \`fmt "x={n}"\`, \`str_eq(a, b)\`, \`ptr_read_u8/u32/i64(p, off)\`, \`ptr_write_u8/u32/i64(p, off, v)\`.
- \`enum Tag { A, B, C }\` defines scoped tag constants \`Tag.A\`, \`Tag.B\`, \`Tag.C\`.
- \`struct(union) Payload ( ... )\` or multiline \`struct(union) Payload\\n  f1: T1\\n  f2: T2\\nend\` places ALL fields at byte offset 0 (C-style union, size = max field size).
- \`struct(union) C RegOverlay (...)\` places all fields at offset 0 with C-ABI widths (\`u8\`, \`u16\`, \`u32\`, \`u64\`, \`i64\`, \`[u8; 8]\`, embedded \`struct C\`).
- Tagged union pattern: embed the union inline inside an outer struct with an explicit tag field:
    enum ValTag { Null, Int, Pair }
    struct PairData (k: bytes, v: i64)
    struct(union) ValData (i: i64, pair: PairData)
    struct Val (tag: ValTag, data: ValData)
  Allocate with \`v = alloc Val\`, then set BOTH \`v.tag = ValTag.Int\` AND \`v.data.i = 42\`.
  For multi-field variants, allocate the sub-struct (e.g. \`p = alloc PairData; p.k = k; p.v = n; v.tag = ValTag.Pair; v.data.pair = p\`).
  Dispatch with \`match v.tag\\n  Null => ...\\n  Int => ... v.data.i ...\\n  Pair => ... v.data.pair.k ...\\nend\`.
- Control flow: \`if c ... elif c2 ... else ... end\`, inline \`if c then a else b end\`, \`while c ... end\`, \`for i in 0..n ... end\`, \`return expr\`.`,

  B: `UltraLang micro-spec (Design B: Rust-style payload enum):
- Comments: \`// ...\`. Statements end with newline or \`;\`. Blocks close with \`end\`.
- Variables & operators: bind/assign directly without \`let\` (\`x = 0\`, \`x += 1\`); boolean ops are \`&&\`, \`||\`, \`!\` (never \`and\`/\`or\`). String escapes use \`\\"\`.
- Functions: \`fn name (a: i64, b: bytes) -> i64 effects(read,write,alloc) ... end\`.
  Valid effects: \`pure\`, \`read\`, \`write\`, \`alloc\`, \`io\`, \`trap\`. Always declare \`effects(...)\` on every \`fn\`.
  If a function constructs a payload enum, allocates bytes, or calls \`fmt\`, include \`read,write,alloc\`.
- Builtins: \`bytes_new(cap)\`, \`bytes_push(b, s)\`, \`bytes_push_u8(b, c)\`, \`bytes_push_i64(b, n)\`, \`bytes_ptr(b)\`, \`b.len\`, \`b[i]\`, \`fmt "x={n}"\`, \`str_eq(a, b)\`, \`ptr_read_u8/u32/i64(p, off)\`, \`ptr_write_u8/u32/i64(p, off, v)\`.
- Payload \`enum\` syntax (multiline or single-line):
    enum Val
      Null
      Bool(b: i64)
      Int(n: i64)
      Str(s: bytes)
      Pair(k: bytes, v: i64)
    end
  Construct unit variants with \`Val.Null\`, payload variants with \`Val.Int(42)\` or \`Val.Pair(k, 42)\` (tag + payload set atomically; compiler overlays payloads).
- Exhaustive destructuring \`match\` (statement or expression):
    match v
      Null => return fmt "null"
      Bool(b) => return if b != 0 then fmt "true" else fmt "false" end
      Int(n) => return fmt "{n}"
      Str(s) => ...
      Pair(k, n) => ...
    end
  All variants MUST be covered (or include \`_ => ...\`); missing a variant or wrong payload arity is a compile error. Payload variables are bound only inside their matching arm.
- \`struct C Name (...)\` exists for C-ABI layouts without overlapping fields (no \`union\` keyword in Design B).
- Control flow: \`if c ... elif c2 ... else ... end\`, inline \`if c then a else b end\`, \`while c ... end\`, \`for i in 0..n ... end\`, \`return expr\`.`,

  C: `UltraLang micro-spec (Design C: tag-only enum + flat side-payload struct — current UltraLang):
- Comments: \`// ...\`. Statements end with newline or \`;\`. Blocks close with \`end\`.
- Variables & operators: bind/assign directly without \`let\` (\`x = 0\`, \`x += 1\`); boolean ops are \`&&\`, \`||\`, \`!\` (never \`and\`/\`or\`). String escapes use \`\\"\`.
- Functions: \`fn name (a: i64, b: bytes) -> i64 effects(read,write,alloc) ... end\`.
  Valid effects: \`pure\`, \`read\`, \`write\`, \`alloc\`, \`io\`, \`trap\`. Always declare \`effects(...)\` on every \`fn\`.
  If a function allocates structs/bytes or calls \`fmt\`, include \`read,write,alloc\`.
- Builtins: \`bytes_new(cap)\`, \`bytes_push(b, s)\`, \`bytes_push_u8(b, c)\`, \`bytes_push_i64(b, n)\`, \`bytes_ptr(b)\`, \`b.len\`, \`b[i]\`, \`fmt "x={n}"\`, \`str_eq(a, b)\`, \`ptr_read_u8/u32/i64(p, off)\`, \`ptr_write_u8/u32/i64(p, off, v)\`.
- Tag-only \`enum\`: \`enum ValTag { Null, Bool, Int, Str, Pair }\`.
- Flat \`struct\` holding the tag plus side-payload fields for all variants (fields laid out sequentially; no union, no payload enum):
    struct Val
      tag: ValTag
      i: i64
      s: bytes
      v: i64
    end
  Allocate with \`x = alloc Val\`, set \`x.tag = ValTag.Pair\`, \`x.s = k\`, \`x.v = n\`.
  Dispatch with \`match x.tag\\n  Null => ...\\n  Int => ... x.i ...\\n  Pair => ... x.s ... x.v ...\\nend\`.
- \`struct C Name (...)\` exists for C-ABI layouts without overlapping fields.
- Control flow: \`if c ... elif c2 ... else ... end\`, inline \`if c then a else b end\`, \`while c ... end\`, \`for i in 0..n ... end\`, \`return expr\`.`,
};

export const TASKS: EvalTask[] = [
  // =========================================================================
  // T1: JSON-like value representation & renderer
  // =========================================================================
  {
    id: "T1_json_val",
    title: "JSON-like Value & Renderer",
    category: "sum-type",
    description:
      "Represent 5 JSON-like variants (Null, Bool(b:i64), Int(n:i64), Str(s:bytes), Pair(k:bytes, v:i64)), render compact JSON text, and evaluate truthiness.",
    promptSpec: {
      A: `Implement a JSON-like value type \`JVal\` using Design A (\`enum JTag\` + \`struct(union) JData\` + \`struct JVal (tag: JTag, data: JData)\`).
Variants: Null, Bool(b: i64), Int(n: i64), Str(s: bytes), Pair(k: bytes, v: i64).
Implement these exact top-level functions:
- \`fn v_null () -> JVal effects(read,write,alloc)\`
- \`fn v_bool (b: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_int (n: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_str (s: bytes) -> JVal effects(read,write,alloc)\`
- \`fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)\`
- \`fn render_val (x: JVal) -> bytes effects(read,write,alloc)\`
  Rules: Null -> "null", Bool -> "true" if b!=0 else "false", Int -> decimal "{n}", Str -> "\\"{s}\\"", Pair -> "{\\"{k}\\":{v}}".
- \`fn is_truthy (x: JVal) -> i64 effects(read)\`
  Rules: Null -> 0, Bool -> (1 if b!=0 else 0), Int -> (1 if n!=0 else 0), Str -> (1 if s.len>0 else 0), Pair -> 1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement a JSON-like value type \`JVal\` using Design B (Rust-style payload \`enum JVal\`).
Variants: Null, Bool(b: i64), Int(n: i64), Str(s: bytes), Pair(k: bytes, v: i64).
Implement these exact top-level functions:
- \`fn v_null () -> JVal effects(read,write,alloc)\`
- \`fn v_bool (b: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_int (n: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_str (s: bytes) -> JVal effects(read,write,alloc)\`
- \`fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)\`
- \`fn render_val (x: JVal) -> bytes effects(read,write,alloc)\`
  Rules: Null -> "null", Bool -> "true" if b!=0 else "false", Int -> decimal "{n}", Str -> "\\"{s}\\"", Pair -> "{\\"{k}\\":{v}}".
- \`fn is_truthy (x: JVal) -> i64 effects(read)\`
  Rules: Null -> 0, Bool -> (1 if b!=0 else 0), Int -> (1 if n!=0 else 0), Str -> (1 if s.len>0 else 0), Pair -> 1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement a JSON-like value type \`JVal\` using Design C (tag-only \`enum JTag\` + flat side-payload \`struct JVal\`).
Variants: Null, Bool(b: i64), Int(n: i64), Str(s: bytes), Pair(k: bytes, v: i64).
Implement these exact top-level functions:
- \`fn v_null () -> JVal effects(read,write,alloc)\`
- \`fn v_bool (b: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_int (n: i64) -> JVal effects(read,write,alloc)\`
- \`fn v_str (s: bytes) -> JVal effects(read,write,alloc)\`
- \`fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)\`
- \`fn render_val (x: JVal) -> bytes effects(read,write,alloc)\`
  Rules: Null -> "null", Bool -> "true" if b!=0 else "false", Int -> decimal "{n}", Str -> "\\"{s}\\"", Pair -> "{\\"{k}\\":{v}}".
- \`fn is_truthy (x: JVal) -> i64 effects(read)\`
  Rules: Null -> 0, Bool -> (1 if b!=0 else 0), Int -> (1 if n!=0 else 0), Str -> (1 if s.len>0 else 0), Pair -> 1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t1_json_val
  assert_eq(str_eq(render_val(v_null()), "null"), 1)
  assert_eq(str_eq(render_val(v_bool(1)), "true"), 1)
  assert_eq(str_eq(render_val(v_bool(0)), "false"), 1)
  assert_eq(str_eq(render_val(v_int(-42)), "-42"), 1)
  assert_eq(str_eq(render_val(v_str(fmt "hi")), "\\"hi\\""), 1)
  assert_eq(str_eq(render_val(v_pair(fmt "age", 30)), "{\\"age\\":30}"), 1)
  assert_eq(is_truthy(v_null()), 0)
  assert_eq(is_truthy(v_bool(0)), 0)
  assert_eq(is_truthy(v_bool(5)), 1)
  assert_eq(is_truthy(v_int(0)), 0)
  assert_eq(is_truthy(v_int(7)), 1)
  assert_eq(is_truthy(v_str(fmt "")), 0)
  assert_eq(is_truthy(v_str(fmt "a")), 1)
  assert_eq(is_truthy(v_pair(fmt "k", 0)), 1)
end`,
      B: `test t1_json_val
  assert_eq(str_eq(render_val(v_null()), "null"), 1)
  assert_eq(str_eq(render_val(v_bool(1)), "true"), 1)
  assert_eq(str_eq(render_val(v_bool(0)), "false"), 1)
  assert_eq(str_eq(render_val(v_int(-42)), "-42"), 1)
  assert_eq(str_eq(render_val(v_str(fmt "hi")), "\\"hi\\""), 1)
  assert_eq(str_eq(render_val(v_pair(fmt "age", 30)), "{\\"age\\":30}"), 1)
  assert_eq(is_truthy(v_null()), 0)
  assert_eq(is_truthy(v_bool(0)), 0)
  assert_eq(is_truthy(v_bool(5)), 1)
  assert_eq(is_truthy(v_int(0)), 0)
  assert_eq(is_truthy(v_int(7)), 1)
  assert_eq(is_truthy(v_str(fmt "")), 0)
  assert_eq(is_truthy(v_str(fmt "a")), 1)
  assert_eq(is_truthy(v_pair(fmt "k", 0)), 1)
end`,
      C: `test t1_json_val
  assert_eq(str_eq(render_val(v_null()), "null"), 1)
  assert_eq(str_eq(render_val(v_bool(1)), "true"), 1)
  assert_eq(str_eq(render_val(v_bool(0)), "false"), 1)
  assert_eq(str_eq(render_val(v_int(-42)), "-42"), 1)
  assert_eq(str_eq(render_val(v_str(fmt "hi")), "\\"hi\\""), 1)
  assert_eq(str_eq(render_val(v_pair(fmt "age", 30)), "{\\"age\\":30}"), 1)
  assert_eq(is_truthy(v_null()), 0)
  assert_eq(is_truthy(v_bool(0)), 0)
  assert_eq(is_truthy(v_bool(5)), 1)
  assert_eq(is_truthy(v_int(0)), 0)
  assert_eq(is_truthy(v_int(7)), 1)
  assert_eq(is_truthy(v_str(fmt "")), 0)
  assert_eq(is_truthy(v_str(fmt "a")), 1)
  assert_eq(is_truthy(v_pair(fmt "k", 0)), 1)
end`,
    },
    reference: {
      A: `enum JTag { Null, Bool, Int, Str, Pair }

struct JPair (k: bytes, v: i64)

struct(union) JData
  b: i64
  n: i64
  s: bytes
  pair: JPair
end

struct JVal (tag: JTag, data: JData)

fn v_null () -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Null
  return x
end

fn v_bool (b: i64) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Bool
  x.data.b = b
  return x
end

fn v_int (n: i64) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Int
  x.data.n = n
  return x
end

fn v_str (s: bytes) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Str
  x.data.s = s
  return x
end

fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)
  p = alloc JPair
  p.k = k
  p.v = v
  x = alloc JVal
  x.tag = JTag.Pair
  x.data.pair = p
  return x
end

fn render_val (x: JVal) -> bytes effects(read,write,alloc)
  match x.tag
    Null => return fmt "null"
    Bool => return if x.data.b != 0 then fmt "true" else fmt "false" end
    Int => return fmt "{x.data.n}"
    Str =>
      o = bytes_new 16
      bytes_push_u8 o '"'
      bytes_push o x.data.s
      bytes_push_u8 o '"'
      return o
    Pair =>
      o = bytes_new 32
      bytes_push o "{\\""
      bytes_push o x.data.pair.k
      bytes_push o "\\":"
      bytes_push_i64 o x.data.pair.v
      bytes_push_u8 o '}'
      return o
  end
  return fmt ""
end

fn is_truthy (x: JVal) -> i64 effects(read)
  match x.tag
    Null => return 0
    Bool => return if x.data.b != 0 then 1 else 0 end
    Int => return if x.data.n != 0 then 1 else 0 end
    Str => return if x.data.s.len > 0 then 1 else 0 end
    Pair => return 1
  end
  return 0
end`,

      B: `enum JVal
  Null
  Bool(b: i64)
  Int(n: i64)
  Str(s: bytes)
  Pair(k: bytes, v: i64)
end

fn v_null () -> JVal effects(read,write,alloc)
  return JVal.Null
end

fn v_bool (b: i64) -> JVal effects(read,write,alloc)
  return JVal.Bool(b)
end

fn v_int (n: i64) -> JVal effects(read,write,alloc)
  return JVal.Int(n)
end

fn v_str (s: bytes) -> JVal effects(read,write,alloc)
  return JVal.Str(s)
end

fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)
  return JVal.Pair(k, v)
end

fn render_val (x: JVal) -> bytes effects(read,write,alloc)
  match x
    Null => return fmt "null"
    Bool(b) => return if b != 0 then fmt "true" else fmt "false" end
    Int(n) => return fmt "{n}"
    Str(s) =>
      o = bytes_new 16
      bytes_push_u8 o '"'
      bytes_push o s
      bytes_push_u8 o '"'
      return o
    Pair(k, v) =>
      o = bytes_new 32
      bytes_push o "{\\""
      bytes_push o k
      bytes_push o "\\":"
      bytes_push_i64 o v
      bytes_push_u8 o '}'
      return o
  end
  return fmt ""
end

fn is_truthy (x: JVal) -> i64 effects(read)
  match x
    Null => return 0
    Bool(b) => return if b != 0 then 1 else 0 end
    Int(n) => return if n != 0 then 1 else 0 end
    Str(s) => return if s.len > 0 then 1 else 0 end
    Pair(_, _) => return 1
  end
  return 0
end`,

      C: `enum JTag { Null, Bool, Int, Str, Pair }

struct JVal
  tag: JTag
  i: i64
  s: bytes
  v: i64
end

fn v_null () -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Null
  return x
end

fn v_bool (b: i64) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Bool
  x.i = b
  return x
end

fn v_int (n: i64) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Int
  x.i = n
  return x
end

fn v_str (s: bytes) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Str
  x.s = s
  return x
end

fn v_pair (k: bytes, v: i64) -> JVal effects(read,write,alloc)
  x = alloc JVal
  x.tag = JTag.Pair
  x.s = k
  x.v = v
  return x
end

fn render_val (x: JVal) -> bytes effects(read,write,alloc)
  match x.tag
    Null => return fmt "null"
    Bool => return if x.i != 0 then fmt "true" else fmt "false" end
    Int => return fmt "{x.i}"
    Str =>
      o = bytes_new 16
      bytes_push_u8 o '"'
      bytes_push o x.s
      bytes_push_u8 o '"'
      return o
    Pair =>
      o = bytes_new 32
      bytes_push o "{\\""
      bytes_push o x.s
      bytes_push o "\\":"
      bytes_push_i64 o x.v
      bytes_push_u8 o '}'
      return o
  end
  return fmt ""
end

fn is_truthy (x: JVal) -> i64 effects(read)
  match x.tag
    Null => return 0
    Bool => return if x.i != 0 then 1 else 0 end
    Int => return if x.i != 0 then 1 else 0 end
    Str => return if x.s.len > 0 then 1 else 0 end
    Pair => return 1
  end
  return 0
end`,
    },
    layoutBytes: {
      C_flat: 32,
      A_union: 16,
      B_enum: 24,
      B_niche: 24,
      notes: "C flat: tag(8)+i(8)+s(8)+v(8)=32B (or 40B if b/n unshared). A union: tag(8)+ptr(8)=16B (+16B heap alloc for JPair!). B enum inline: tag(8)+max(Pair(16))=24B (0 extra heap alloc).",
    },
  },

  // =========================================================================
  // T2: Lexer token carrying payload
  // =========================================================================
  {
    id: "T2_tok_eval",
    title: "Lexer Token with Payload",
    category: "sum-type",
    description:
      "Lex one token from a byte buffer at `pos` into 5 variants (Eof, IntLit(n), Ident(name), Op(ch), Err(pos, code)) and score it.",
    promptSpec: {
      A: `Implement a tokenizer token type \`Tok\` using Design A (\`enum TokTag\` + \`struct(union) TokData\` + \`struct Tok (tag: TokTag, data: TokData)\`).
Variants: Eof, IntLit(n: i64), Ident(name: bytes), Op(ch: i64), Err(pos: i64, code: i64).
Implement these exact top-level functions:
- \`fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)\`
  Skip ASCII spaces (' ' == 32). If \`pos >= src.len\`, return Eof.
  If \`src[pos]\` is '0'..'9', read consecutive digits as base-10 \`i64\` and return IntLit(n).
  If \`src[pos]\` is 'a'..'z', read consecutive 'a'..'z' bytes into a new \`bytes\` and return Ident(name).
  If \`src[pos]\` is '+' or '-' or '*', return Op(ch).
  Otherwise return Err(pos, src[pos]).
- \`fn tok_score (t: Tok) -> i64 effects(read,trap)\`
  Rules: Eof -> 0, IntLit(n) -> n, Ident(name) -> name.len * 10 + name[0], Op(ch) -> ch, Err(p, code) -> -(p * 100 + code).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement a tokenizer token type \`Tok\` using Design B (Rust-style payload \`enum Tok\`).
Variants: Eof, IntLit(n: i64), Ident(name: bytes), Op(ch: i64), Err(pos: i64, code: i64).
Implement these exact top-level functions:
- \`fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)\`
  Skip ASCII spaces (' ' == 32). If \`pos >= src.len\`, return Eof.
  If \`src[pos]\` is '0'..'9', read consecutive digits as base-10 \`i64\` and return IntLit(n).
  If \`src[pos]\` is 'a'..'z', read consecutive 'a'..'z' bytes into a new \`bytes\` and return Ident(name).
  If \`src[pos]\` is '+' or '-' or '*', return Op(ch).
  Otherwise return Err(pos, src[pos]).
- \`fn tok_score (t: Tok) -> i64 effects(read,trap)\`
  Rules: Eof -> 0, IntLit(n) -> n, Ident(name) -> name.len * 10 + name[0], Op(ch) -> ch, Err(p, code) -> -(p * 100 + code).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement a tokenizer token type \`Tok\` using Design C (tag-only \`enum TokTag\` + flat side-payload \`struct Tok\`).
Variants: Eof, IntLit(n: i64), Ident(name: bytes), Op(ch: i64), Err(pos: i64, code: i64).
Implement these exact top-level functions:
- \`fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)\`
  Skip ASCII spaces (' ' == 32). If \`pos >= src.len\`, return Eof.
  If \`src[pos]\` is '0'..'9', read consecutive digits as base-10 \`i64\` and return IntLit(n).
  If \`src[pos]\` is 'a'..'z', read consecutive 'a'..'z' bytes into a new \`bytes\` and return Ident(name).
  If \`src[pos]\` is '+' or '-' or '*', return Op(ch).
  Otherwise return Err(pos, src[pos]).
- \`fn tok_score (t: Tok) -> i64 effects(read,trap)\`
  Rules: Eof -> 0, IntLit(n) -> n, Ident(name) -> name.len * 10 + name[0], Op(ch) -> ch, Err(p, code) -> -(p * 100 + code).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t2_tok_eval
  s = fmt "  123 foo + @"
  assert_eq(tok_score(lex_one(s, 0)), 123)
  assert_eq(tok_score(lex_one(s, 5)), 3 * 10 + 'f')
  assert_eq(tok_score(lex_one(s, 9)), '+')
  assert_eq(tok_score(lex_one(s, 11)), -(12 * 100 + '@'))
  assert_eq(tok_score(lex_one(s, 13)), 0)
end`,
      B: `test t2_tok_eval
  s = fmt "  123 foo + @"
  assert_eq(tok_score(lex_one(s, 0)), 123)
  assert_eq(tok_score(lex_one(s, 5)), 3 * 10 + 'f')
  assert_eq(tok_score(lex_one(s, 9)), '+')
  assert_eq(tok_score(lex_one(s, 11)), -(12 * 100 + '@'))
  assert_eq(tok_score(lex_one(s, 13)), 0)
end`,
      C: `test t2_tok_eval
  s = fmt "  123 foo + @"
  assert_eq(tok_score(lex_one(s, 0)), 123)
  assert_eq(tok_score(lex_one(s, 5)), 3 * 10 + 'f')
  assert_eq(tok_score(lex_one(s, 9)), '+')
  assert_eq(tok_score(lex_one(s, 11)), -(12 * 100 + '@'))
  assert_eq(tok_score(lex_one(s, 13)), 0)
end`,
    },
    reference: {
      A: `enum TokTag { Eof, IntLit, Ident, Op, Err }

struct ErrData (pos: i64, code: i64)

struct(union) TokData
  n: i64
  name: bytes
  ch: i64
  err: ErrData
end

struct Tok (tag: TokTag, data: TokData)

fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)
  i = pos
  while i < src.len && src[i] == ' '
    i += 1
  end
  t = alloc Tok
  if i >= src.len
    t.tag = TokTag.Eof
    return t
  end
  c = src[i]
  if c >= '0' && c <= '9'
    acc = 0
    while i < src.len && src[i] >= '0' && src[i] <= '9'
      acc = acc * 10 + (src[i] - '0')
      i += 1
    end
    t.tag = TokTag.IntLit
    t.data.n = acc
    return t
  end
  if c >= 'a' && c <= 'z'
    b = bytes_new 16
    while i < src.len && src[i] >= 'a' && src[i] <= 'z'
      bytes_push_u8 b src[i]
      i += 1
    end
    t.tag = TokTag.Ident
    t.data.name = b
    return t
  end
  if c == '+' || c == '-' || c == '*'
    t.tag = TokTag.Op
    t.data.ch = c
    return t
  end
  ed = alloc ErrData
  ed.pos = i
  ed.code = c
  t.tag = TokTag.Err
  t.data.err = ed
  return t
end

fn tok_score (t: Tok) -> i64 effects(read,trap)
  match t.tag
    Eof => return 0
    IntLit => return t.data.n
    Ident => return t.data.name.len * 10 + t.data.name[0]
    Op => return t.data.ch
    Err => return -(t.data.err.pos * 100 + t.data.err.code)
  end
  return 0
end`,

      B: `enum Tok
  Eof
  IntLit(n: i64)
  Ident(name: bytes)
  Op(ch: i64)
  Err(pos: i64, code: i64)
end

fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)
  i = pos
  while i < src.len && src[i] == ' '
    i += 1
  end
  if i >= src.len
    return Tok.Eof
  end
  c = src[i]
  if c >= '0' && c <= '9'
    acc = 0
    while i < src.len && src[i] >= '0' && src[i] <= '9'
      acc = acc * 10 + (src[i] - '0')
      i += 1
    end
    return Tok.IntLit(acc)
  end
  if c >= 'a' && c <= 'z'
    b = bytes_new 16
    while i < src.len && src[i] >= 'a' && src[i] <= 'z'
      bytes_push_u8 b src[i]
      i += 1
    end
    return Tok.Ident(b)
  end
  if c == '+' || c == '-' || c == '*'
    return Tok.Op(c)
  end
  return Tok.Err(i, c)
end

fn tok_score (t: Tok) -> i64 effects(read,trap)
  match t
    Eof => return 0
    IntLit(n) => return n
    Ident(name) => return name.len * 10 + name[0]
    Op(ch) => return ch
    Err(p, code) => return -(p * 100 + code)
  end
  return 0
end`,

      C: `enum TokTag { Eof, IntLit, Ident, Op, Err }

struct Tok
  tag: TokTag
  n: i64
  name: bytes
  code: i64
end

fn lex_one (src: bytes, pos: i64) -> Tok effects(read,write,alloc,trap)
  i = pos
  while i < src.len && src[i] == ' '
    i += 1
  end
  t = alloc Tok
  if i >= src.len
    t.tag = TokTag.Eof
    return t
  end
  c = src[i]
  if c >= '0' && c <= '9'
    acc = 0
    while i < src.len && src[i] >= '0' && src[i] <= '9'
      acc = acc * 10 + (src[i] - '0')
      i += 1
    end
    t.tag = TokTag.IntLit
    t.n = acc
    return t
  end
  if c >= 'a' && c <= 'z'
    b = bytes_new 16
    while i < src.len && src[i] >= 'a' && src[i] <= 'z'
      bytes_push_u8 b src[i]
      i += 1
    end
    t.tag = TokTag.Ident
    t.name = b
    return t
  end
  if c == '+' || c == '-' || c == '*'
    t.tag = TokTag.Op
    t.n = c
    return t
  end
  t.tag = TokTag.Err
  t.n = i
  t.code = c
  return t
end

fn tok_score (t: Tok) -> i64 effects(read,trap)
  match t.tag
    Eof => return 0
    IntLit => return t.n
    Ident => return t.name.len * 10 + t.name[0]
    Op => return t.n
    Err => return -(t.n * 100 + t.code)
  end
  return 0
end`,
    },
    layoutBytes: {
      C_flat: 32,
      A_union: 16,
      B_enum: 24,
      B_niche: 24,
      notes: "C flat: 32B (40B if pos/n/ch separate). A union: 16B (+16B heap alloc for ErrData). B enum: 24B inline (0 extra heap alloc).",
    },
  },

  // =========================================================================
  // T3: Recursive Expression AST & Evaluator
  // =========================================================================
  {
    id: "T3_ast_eval",
    title: "Recursive Expression AST & Evaluator",
    category: "sum-type",
    description:
      "Represent a 5-variant recursive AST (Lit(n), Neg(x), Add(l,r), Mul(l,r), IfZero(c,t,f)), evaluate it, and count nodes.",
    promptSpec: {
      A: `Implement a recursive expression AST \`Expr\` using Design A (\`enum ExprTag\` + \`struct(union) ExprData\` + \`struct Expr (tag: ExprTag, data: ExprData)\`).
Variants: Lit(n: i64), Neg(x: Expr), Add(l: Expr, r: Expr), Mul(l: Expr, r: Expr), IfZero(c: Expr, t: Expr, f: Expr).
Implement these exact top-level functions:
- \`fn e_lit (n: i64) -> Expr effects(read,write,alloc)\`
- \`fn e_neg (x: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)\`
- \`fn eval_expr (e: Expr) -> i64 effects(read)\`
  Rules: Lit -> n, Neg -> -eval_expr(x), Add -> eval_expr(l)+eval_expr(r), Mul -> eval_expr(l)*eval_expr(r), IfZero -> eval_expr(t) if eval_expr(c)==0 else eval_expr(f).
- \`fn node_count (e: Expr) -> i64 effects(read)\` (total AST nodes including root).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement a recursive expression AST \`Expr\` using Design B (Rust-style payload \`enum Expr\`).
Variants: Lit(n: i64), Neg(x: Expr), Add(l: Expr, r: Expr), Mul(l: Expr, r: Expr), IfZero(c: Expr, t: Expr, f: Expr).
Implement these exact top-level functions:
- \`fn e_lit (n: i64) -> Expr effects(read,write,alloc)\`
- \`fn e_neg (x: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)\`
- \`fn eval_expr (e: Expr) -> i64 effects(read)\`
  Rules: Lit -> n, Neg -> -eval_expr(x), Add -> eval_expr(l)+eval_expr(r), Mul -> eval_expr(l)*eval_expr(r), IfZero -> eval_expr(t) if eval_expr(c)==0 else eval_expr(f).
- \`fn node_count (e: Expr) -> i64 effects(read)\` (total AST nodes including root).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement a recursive expression AST \`Expr\` using Design C (tag-only \`enum ExprTag\` + flat side-payload \`struct Expr\`).
Variants: Lit(n: i64), Neg(x: Expr), Add(l: Expr, r: Expr), Mul(l: Expr, r: Expr), IfZero(c: Expr, t: Expr, f: Expr).
Implement these exact top-level functions:
- \`fn e_lit (n: i64) -> Expr effects(read,write,alloc)\`
- \`fn e_neg (x: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)\`
- \`fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)\`
- \`fn eval_expr (e: Expr) -> i64 effects(read)\`
  Rules: Lit -> n, Neg -> -eval_expr(x), Add -> eval_expr(l)+eval_expr(r), Mul -> eval_expr(l)*eval_expr(r), IfZero -> eval_expr(t) if eval_expr(c)==0 else eval_expr(f).
- \`fn node_count (e: Expr) -> i64 effects(read)\` (total AST nodes including root).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t3_ast_eval
  // ifz(3 + (-3), 6 * 7, 99) == 42; ifz(1, 10, 20) == 20
  z = e_add(e_lit(3), e_neg(e_lit(3)))
  t = e_mul(e_lit(6), e_lit(7))
  tree = e_ifz(z, t, e_lit(99))
  assert_eq(eval_expr(tree), 42)
  assert_eq(node_count(tree), 9)
  alt = e_ifz(e_lit(1), e_lit(10), e_lit(20))
  assert_eq(eval_expr(alt), 20)
  assert_eq(node_count(alt), 4)
end`,
      B: `test t3_ast_eval
  z = e_add(e_lit(3), e_neg(e_lit(3)))
  t = e_mul(e_lit(6), e_lit(7))
  tree = e_ifz(z, t, e_lit(99))
  assert_eq(eval_expr(tree), 42)
  assert_eq(node_count(tree), 9)
  alt = e_ifz(e_lit(1), e_lit(10), e_lit(20))
  assert_eq(eval_expr(alt), 20)
  assert_eq(node_count(alt), 4)
end`,
      C: `test t3_ast_eval
  z = e_add(e_lit(3), e_neg(e_lit(3)))
  t = e_mul(e_lit(6), e_lit(7))
  tree = e_ifz(z, t, e_lit(99))
  assert_eq(eval_expr(tree), 42)
  assert_eq(node_count(tree), 9)
  alt = e_ifz(e_lit(1), e_lit(10), e_lit(20))
  assert_eq(eval_expr(alt), 20)
  assert_eq(node_count(alt), 4)
end`,
    },
    reference: {
      A: `enum ExprTag { Lit, Neg, Add, Mul, IfZero }

struct BinExpr (l: Expr, r: Expr)
struct IfzExpr (c: Expr, t: Expr, f: Expr)

struct(union) ExprData
  n: i64
  x: Expr
  bin: BinExpr
  ifz: IfzExpr
end

struct Expr (tag: ExprTag, data: ExprData)

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Lit
  e.data.n = n
  return e
end

fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Neg
  e.data.x = x
  return e
end

fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  b = alloc BinExpr
  b.l = l
  b.r = r
  e = alloc Expr
  e.tag = ExprTag.Add
  e.data.bin = b
  return e
end

fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  b = alloc BinExpr
  b.l = l
  b.r = r
  e = alloc Expr
  e.tag = ExprTag.Mul
  e.data.bin = b
  return e
end

fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  p = alloc IfzExpr
  p.c = c
  p.t = t
  p.f = f
  e = alloc Expr
  e.tag = ExprTag.IfZero
  e.data.ifz = p
  return e
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return e.data.n
    Neg => return -eval_expr(e.data.x)
    Add => return eval_expr(e.data.bin.l) + eval_expr(e.data.bin.r)
    Mul => return eval_expr(e.data.bin.l) * eval_expr(e.data.bin.r)
    IfZero => return if eval_expr(e.data.ifz.c) == 0 then eval_expr(e.data.ifz.t) else eval_expr(e.data.ifz.f) end
  end
  return 0
end

fn node_count (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return 1
    Neg => return 1 + node_count(e.data.x)
    Add | Mul => return 1 + node_count(e.data.bin.l) + node_count(e.data.bin.r)
    IfZero => return 1 + node_count(e.data.ifz.c) + node_count(e.data.ifz.t) + node_count(e.data.ifz.f)
  end
  return 0
end`,

      B: `enum Expr
  Lit(n: i64)
  Neg(x: Expr)
  Add(l: Expr, r: Expr)
  Mul(l: Expr, r: Expr)
  IfZero(c: Expr, t: Expr, f: Expr)
end

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  return Expr.Lit(n)
end

fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  return Expr.Neg(x)
end

fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  return Expr.Add(l, r)
end

fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  return Expr.Mul(l, r)
end

fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  return Expr.IfZero(c, t, f)
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e
    Lit(n) => return n
    Neg(x) => return -eval_expr(x)
    Add(l, r) => return eval_expr(l) + eval_expr(r)
    Mul(l, r) => return eval_expr(l) * eval_expr(r)
    IfZero(c, t, f) => return if eval_expr(c) == 0 then eval_expr(t) else eval_expr(f) end
  end
  return 0
end

fn node_count (e: Expr) -> i64 effects(read)
  match e
    Lit(_) => return 1
    Neg(x) => return 1 + node_count(x)
    Add(l, r) => return 1 + node_count(l) + node_count(r)
    Mul(l, r) => return 1 + node_count(l) + node_count(r)
    IfZero(c, t, f) => return 1 + node_count(c) + node_count(t) + node_count(f)
  end
  return 0
end`,

      C: `enum ExprTag { Lit, Neg, Add, Mul, IfZero }

struct Expr
  tag: ExprTag
  n: i64
  a: Expr
  b: Expr
  c: Expr
end

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Lit
  e.n = n
  return e
end

fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Neg
  e.a = x
  return e
end

fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Add
  e.a = l
  e.b = r
  return e
end

fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.Mul
  e.a = l
  e.b = r
  return e
end

fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr
  e.tag = ExprTag.IfZero
  e.a = c
  e.b = t
  e.c = f
  return e
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return e.n
    Neg => return -eval_expr(e.a)
    Add => return eval_expr(e.a) + eval_expr(e.b)
    Mul => return eval_expr(e.a) * eval_expr(e.b)
    IfZero => return if eval_expr(e.a) == 0 then eval_expr(e.b) else eval_expr(e.c) end
  end
  return 0
end

fn node_count (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return 1
    Neg => return 1 + node_count(e.a)
    Add | Mul => return 1 + node_count(e.a) + node_count(e.b)
    IfZero => return 1 + node_count(e.a) + node_count(e.b) + node_count(e.c)
  end
  return 0
end`,
    },
    layoutBytes: {
      C_flat: 40,
      A_union: 16,
      B_enum: 32,
      B_niche: 32,
      notes: "C flat: tag(8)+n(8)+a(8)+b(8)+c(8)=40B per node. A union: 16B (+16B/24B second heap alloc on Add/Mul/IfZero!). B enum inline: tag(8)+3*8=32B (1 allocation, zero pointer indirection).",
    },
  },

  // =========================================================================
  // T4: Rich Error Type with Per-Variant Data
  // =========================================================================
  {
    id: "T4_err_data",
    title: "Rich Error Type with Data",
    category: "sum-type",
    description:
      "Represent 4 outcome variants (Ok(val), Io(fd, errno), Parse(line, col, msg), Timeout(ms)), format human-readable diagnostics, and compute retry policy.",
    promptSpec: {
      A: `Implement an outcome/error type \`Outcome\` using Design A (\`enum OutTag\` + \`struct(union) OutData\` + \`struct Outcome (tag: OutTag, data: OutData)\`).
Variants: Ok(val: i64), Io(fd: i64, errno: i64), Parse(line: i64, col: i64, msg: bytes), Timeout(ms: i64).
Implement these exact top-level functions:
- \`fn r_ok (val: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)\`
- \`fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)\`
- \`fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)\`
  Rules: Ok -> "ok:{val}", Io -> "io:fd={fd},e={errno}", Parse -> "parse:{line}:{col}:{msg}", Timeout -> "timeout:{ms}ms".
- \`fn retry_delay (r: Outcome) -> i64 effects(read)\`
  Rules: Ok -> 0, Timeout(ms) -> ms * 2, Io(fd, errno) -> (100 if errno == 11 else -1), Parse -> -1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement an outcome/error type \`Outcome\` using Design B (Rust-style payload \`enum Outcome\`).
Variants: Ok(val: i64), Io(fd: i64, errno: i64), Parse(line: i64, col: i64, msg: bytes), Timeout(ms: i64).
Implement these exact top-level functions:
- \`fn r_ok (val: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)\`
- \`fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)\`
- \`fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)\`
  Rules: Ok -> "ok:{val}", Io -> "io:fd={fd},e={errno}", Parse -> "parse:{line}:{col}:{msg}", Timeout -> "timeout:{ms}ms".
- \`fn retry_delay (r: Outcome) -> i64 effects(read)\`
  Rules: Ok -> 0, Timeout(ms) -> ms * 2, Io(fd, errno) -> (100 if errno == 11 else -1), Parse -> -1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement an outcome/error type \`Outcome\` using Design C (tag-only \`enum OutTag\` + flat side-payload \`struct Outcome\`).
Variants: Ok(val: i64), Io(fd: i64, errno: i64), Parse(line: i64, col: i64, msg: bytes), Timeout(ms: i64).
Implement these exact top-level functions:
- \`fn r_ok (val: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)\`
- \`fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)\`
- \`fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)\`
- \`fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)\`
  Rules: Ok -> "ok:{val}", Io -> "io:fd={fd},e={errno}", Parse -> "parse:{line}:{col}:{msg}", Timeout -> "timeout:{ms}ms".
- \`fn retry_delay (r: Outcome) -> i64 effects(read)\`
  Rules: Ok -> 0, Timeout(ms) -> ms * 2, Io(fd, errno) -> (100 if errno == 11 else -1), Parse -> -1.
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t4_err_data
  assert_eq(str_eq(format_outcome(r_ok(9)), "ok:9"), 1)
  assert_eq(str_eq(format_outcome(r_io(3, 11)), "io:fd=3,e=11"), 1)
  assert_eq(str_eq(format_outcome(r_parse(4, 12, fmt "bad")), "parse:4:12:bad"), 1)
  assert_eq(str_eq(format_outcome(r_timeout(50)), "timeout:50ms"), 1)
  assert_eq(retry_delay(r_ok(9)), 0)
  assert_eq(retry_delay(r_timeout(50)), 100)
  assert_eq(retry_delay(r_io(3, 11)), 100)
  assert_eq(retry_delay(r_io(3, 2)), -1)
  assert_eq(retry_delay(r_parse(1, 1, fmt "x")), -1)
end`,
      B: `test t4_err_data
  assert_eq(str_eq(format_outcome(r_ok(9)), "ok:9"), 1)
  assert_eq(str_eq(format_outcome(r_io(3, 11)), "io:fd=3,e=11"), 1)
  assert_eq(str_eq(format_outcome(r_parse(4, 12, fmt "bad")), "parse:4:12:bad"), 1)
  assert_eq(str_eq(format_outcome(r_timeout(50)), "timeout:50ms"), 1)
  assert_eq(retry_delay(r_ok(9)), 0)
  assert_eq(retry_delay(r_timeout(50)), 100)
  assert_eq(retry_delay(r_io(3, 11)), 100)
  assert_eq(retry_delay(r_io(3, 2)), -1)
  assert_eq(retry_delay(r_parse(1, 1, fmt "x")), -1)
end`,
      C: `test t4_err_data
  assert_eq(str_eq(format_outcome(r_ok(9)), "ok:9"), 1)
  assert_eq(str_eq(format_outcome(r_io(3, 11)), "io:fd=3,e=11"), 1)
  assert_eq(str_eq(format_outcome(r_parse(4, 12, fmt "bad")), "parse:4:12:bad"), 1)
  assert_eq(str_eq(format_outcome(r_timeout(50)), "timeout:50ms"), 1)
  assert_eq(retry_delay(r_ok(9)), 0)
  assert_eq(retry_delay(r_timeout(50)), 100)
  assert_eq(retry_delay(r_io(3, 11)), 100)
  assert_eq(retry_delay(r_io(3, 2)), -1)
  assert_eq(retry_delay(r_parse(1, 1, fmt "x")), -1)
end`,
    },
    reference: {
      A: `enum OutTag { Ok, Io, Parse, Timeout }

struct IoErr (fd: i64, errno: i64)
struct ParseErr (line: i64, col: i64, msg: bytes)

struct(union) OutData
  val: i64
  io: IoErr
  parse: ParseErr
  ms: i64
end

struct Outcome (tag: OutTag, data: OutData)

fn r_ok (val: i64) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Ok
  r.data.val = val
  return r
end

fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)
  p = alloc IoErr
  p.fd = fd
  p.errno = errno
  r = alloc Outcome
  r.tag = OutTag.Io
  r.data.io = p
  return r
end

fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)
  p = alloc ParseErr
  p.line = line
  p.col = col
  p.msg = msg
  r = alloc Outcome
  r.tag = OutTag.Parse
  r.data.parse = p
  return r
end

fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Timeout
  r.data.ms = ms
  return r
end

fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)
  match r.tag
    Ok => return fmt "ok:{r.data.val}"
    Io => return fmt "io:fd={r.data.io.fd},e={r.data.io.errno}"
    Parse => return fmt "parse:{r.data.parse.line}:{r.data.parse.col}:{r.data.parse.msg}"
    Timeout => return fmt "timeout:{r.data.ms}ms"
  end
  return fmt ""
end

fn retry_delay (r: Outcome) -> i64 effects(read)
  match r.tag
    Ok => return 0
    Timeout => return r.data.ms * 2
    Io => return if r.data.io.errno == 11 then 100 else -1 end
    Parse => return -1
  end
  return -1
end`,

      B: `enum Outcome
  Ok(val: i64)
  Io(fd: i64, errno: i64)
  Parse(line: i64, col: i64, msg: bytes)
  Timeout(ms: i64)
end

fn r_ok (val: i64) -> Outcome effects(read,write,alloc)
  return Outcome.Ok(val)
end

fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)
  return Outcome.Io(fd, errno)
end

fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)
  return Outcome.Parse(line, col, msg)
end

fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)
  return Outcome.Timeout(ms)
end

fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)
  match r
    Ok(val) => return fmt "ok:{val}"
    Io(fd, errno) => return fmt "io:fd={fd},e={errno}"
    Parse(line, col, msg) => return fmt "parse:{line}:{col}:{msg}"
    Timeout(ms) => return fmt "timeout:{ms}ms"
  end
  return fmt ""
end

fn retry_delay (r: Outcome) -> i64 effects(read)
  match r
    Ok(_) => return 0
    Timeout(ms) => return ms * 2
    Io(_, errno) => return if errno == 11 then 100 else -1 end
    Parse(_, _, _) => return -1
  end
  return -1
end`,

      C: `enum OutTag { Ok, Io, Parse, Timeout }

struct Outcome
  tag: OutTag
  a: i64
  b: i64
  msg: bytes
end

fn r_ok (val: i64) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Ok
  r.a = val
  return r
end

fn r_io (fd: i64, errno: i64) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Io
  r.a = fd
  r.b = errno
  return r
end

fn r_parse (line: i64, col: i64, msg: bytes) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Parse
  r.a = line
  r.b = col
  r.msg = msg
  return r
end

fn r_timeout (ms: i64) -> Outcome effects(read,write,alloc)
  r = alloc Outcome
  r.tag = OutTag.Timeout
  r.a = ms
  return r
end

fn format_outcome (r: Outcome) -> bytes effects(read,write,alloc)
  match r.tag
    Ok => return fmt "ok:{r.a}"
    Io => return fmt "io:fd={r.a},e={r.b}"
    Parse => return fmt "parse:{r.a}:{r.b}:{r.msg}"
    Timeout => return fmt "timeout:{r.a}ms"
  end
  return fmt ""
end

fn retry_delay (r: Outcome) -> i64 effects(read)
  match r.tag
    Ok => return 0
    Timeout => return r.a * 2
    Io => return if r.b == 11 then 100 else -1 end
    Parse => return -1
  end
  return -1
end`,
    },
    layoutBytes: {
      C_flat: 32,
      A_union: 16,
      B_enum: 32,
      B_niche: 32,
      notes: "C flat: 32B (when manually aliasing a/b across variants; 56B if named fields fd/errno/line/col/ms/val/msg kept distinct!). A union: 16B (+heap alloc for IoErr/ParseErr). B enum inline: 32B (tag+3*8).",
    },
  },

  // =========================================================================
  // T5: Connection State Machine with Per-State Data
  // =========================================================================
  {
    id: "T5_conn_fsm",
    title: "Connection State Machine",
    category: "sum-type",
    description:
      "Model a 4-state connection FSM (Disconnected, Connecting(fd, attempt), Authed(fd, uid, token), Failed(code, retry_ms)) with transitions and queries.",
    promptSpec: {
      A: `Implement a connection state machine \`ConnState\` using Design A (\`enum ConnTag\` + \`struct(union) ConnData\` + \`struct ConnState (tag: ConnTag, data: ConnData)\`).
States: Disconnected, Connecting(fd: i64, attempt: i64), Authed(fd: i64, uid: i64, token: bytes), Failed(code: i64, retry_ms: i64).
Implement these exact top-level functions:
- \`fn st_disc () -> ConnState effects(read,write,alloc)\`
- \`fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)\`
- \`fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(fd, _), transition to Authed(fd, uid, tok); otherwise return Failed(400, 0).
- \`fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(_, attempt), return Failed(code, attempt * 100); if Authed, return Failed(code, 500); if Disconnected or Failed, return Failed(code, 0).
- \`fn can_send (st: ConnState) -> i64 effects(read)\` (1 iff Authed and token.len > 0, else 0).
- \`fn active_fd (st: ConnState) -> i64 effects(read)\` (fd if Connecting or Authed, else -1).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement a connection state machine \`ConnState\` using Design B (Rust-style payload \`enum ConnState\`).
States: Disconnected, Connecting(fd: i64, attempt: i64), Authed(fd: i64, uid: i64, token: bytes), Failed(code: i64, retry_ms: i64).
Implement these exact top-level functions:
- \`fn st_disc () -> ConnState effects(read,write,alloc)\`
- \`fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)\`
- \`fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(fd, _), transition to Authed(fd, uid, tok); otherwise return Failed(400, 0).
- \`fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(_, attempt), return Failed(code, attempt * 100); if Authed, return Failed(code, 500); if Disconnected or Failed, return Failed(code, 0).
- \`fn can_send (st: ConnState) -> i64 effects(read)\` (1 iff Authed and token.len > 0, else 0).
- \`fn active_fd (st: ConnState) -> i64 effects(read)\` (fd if Connecting or Authed, else -1).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement a connection state machine \`ConnState\` using Design C (tag-only \`enum ConnTag\` + flat side-payload \`struct ConnState\`).
States: Disconnected, Connecting(fd: i64, attempt: i64), Authed(fd: i64, uid: i64, token: bytes), Failed(code: i64, retry_ms: i64).
Implement these exact top-level functions:
- \`fn st_disc () -> ConnState effects(read,write,alloc)\`
- \`fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)\`
- \`fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(fd, _), transition to Authed(fd, uid, tok); otherwise return Failed(400, 0).
- \`fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)\`
  If st is Connecting(_, attempt), return Failed(code, attempt * 100); if Authed, return Failed(code, 500); if Disconnected or Failed, return Failed(code, 0).
- \`fn can_send (st: ConnState) -> i64 effects(read)\` (1 iff Authed and token.len > 0, else 0).
- \`fn active_fd (st: ConnState) -> i64 effects(read)\` (fd if Connecting or Authed, else -1).
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t5_conn_fsm
  d = st_disc()
  assert_eq(can_send(d), 0)
  assert_eq(active_fd(d), -1)
  c = st_conn(7, 3)
  assert_eq(can_send(c), 0)
  assert_eq(active_fd(c), 7)
  a = on_auth_ok(c, 99, fmt "jwt")
  assert_eq(can_send(a), 1)
  assert_eq(active_fd(a), 7)
  a_empty = on_auth_ok(c, 99, fmt "")
  assert_eq(can_send(a_empty), 0)
  bad = on_auth_ok(d, 1, fmt "x")
  assert_eq(can_send(bad), 0)
  assert_eq(active_fd(bad), -1)
  f1 = on_error(c, 503)
  assert_eq(active_fd(f1), -1)
  f2 = on_error(a, 500)
  assert_eq(can_send(f2), 0)
  assert_eq(active_fd(f2), -1)
end`,
      B: `test t5_conn_fsm
  d = st_disc()
  assert_eq(can_send(d), 0)
  assert_eq(active_fd(d), -1)
  c = st_conn(7, 3)
  assert_eq(can_send(c), 0)
  assert_eq(active_fd(c), 7)
  a = on_auth_ok(c, 99, fmt "jwt")
  assert_eq(can_send(a), 1)
  assert_eq(active_fd(a), 7)
  a_empty = on_auth_ok(c, 99, fmt "")
  assert_eq(can_send(a_empty), 0)
  bad = on_auth_ok(d, 1, fmt "x")
  assert_eq(can_send(bad), 0)
  assert_eq(active_fd(bad), -1)
  f1 = on_error(c, 503)
  assert_eq(active_fd(f1), -1)
  f2 = on_error(a, 500)
  assert_eq(can_send(f2), 0)
  assert_eq(active_fd(f2), -1)
end`,
      C: `test t5_conn_fsm
  d = st_disc()
  assert_eq(can_send(d), 0)
  assert_eq(active_fd(d), -1)
  c = st_conn(7, 3)
  assert_eq(can_send(c), 0)
  assert_eq(active_fd(c), 7)
  a = on_auth_ok(c, 99, fmt "jwt")
  assert_eq(can_send(a), 1)
  assert_eq(active_fd(a), 7)
  a_empty = on_auth_ok(c, 99, fmt "")
  assert_eq(can_send(a_empty), 0)
  bad = on_auth_ok(d, 1, fmt "x")
  assert_eq(can_send(bad), 0)
  assert_eq(active_fd(bad), -1)
  f1 = on_error(c, 503)
  assert_eq(active_fd(f1), -1)
  f2 = on_error(a, 500)
  assert_eq(can_send(f2), 0)
  assert_eq(active_fd(f2), -1)
end`,
    },
    reference: {
      A: `enum ConnTag { Disconnected, Connecting, Authed, Failed }

struct ConnInfo (fd: i64, attempt: i64)
struct AuthInfo (fd: i64, uid: i64, token: bytes)
struct FailInfo (code: i64, retry_ms: i64)

struct(union) ConnData
  conn: ConnInfo
  auth: AuthInfo
  fail: FailInfo
end

struct ConnState (tag: ConnTag, data: ConnData)

fn _mk_fail (code: i64, retry_ms: i64) -> ConnState effects(read,write,alloc)
  f = alloc FailInfo
  f.code = code
  f.retry_ms = retry_ms
  s = alloc ConnState
  s.tag = ConnTag.Failed
  s.data.fail = f
  return s
end

fn st_disc () -> ConnState effects(read,write,alloc)
  s = alloc ConnState
  s.tag = ConnTag.Disconnected
  return s
end

fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)
  c = alloc ConnInfo
  c.fd = fd
  c.attempt = attempt
  s = alloc ConnState
  s.tag = ConnTag.Connecting
  s.data.conn = c
  return s
end

fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)
  match st.tag
    Connecting =>
      a = alloc AuthInfo
      a.fd = st.data.conn.fd
      a.uid = uid
      a.token = tok
      s = alloc ConnState
      s.tag = ConnTag.Authed
      s.data.auth = a
      return s
    Disconnected | Authed | Failed => return _mk_fail(400, 0)
  end
  return _mk_fail(400, 0)
end

fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)
  match st.tag
    Connecting => return _mk_fail(code, st.data.conn.attempt * 100)
    Authed => return _mk_fail(code, 500)
    Disconnected | Failed => return _mk_fail(code, 0)
  end
  return _mk_fail(code, 0)
end

fn can_send (st: ConnState) -> i64 effects(read)
  match st.tag
    Authed => return if st.data.auth.token.len > 0 then 1 else 0 end
    Disconnected | Connecting | Failed => return 0
  end
  return 0
end

fn active_fd (st: ConnState) -> i64 effects(read)
  match st.tag
    Connecting => return st.data.conn.fd
    Authed => return st.data.auth.fd
    Disconnected | Failed => return -1
  end
  return -1
end`,

      B: `enum ConnState
  Disconnected
  Connecting(fd: i64, attempt: i64)
  Authed(fd: i64, uid: i64, token: bytes)
  Failed(code: i64, retry_ms: i64)
end

fn st_disc () -> ConnState effects(read,write,alloc)
  return ConnState.Disconnected
end

fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)
  return ConnState.Connecting(fd, attempt)
end

fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)
  match st
    Connecting(fd, _) => return ConnState.Authed(fd, uid, tok)
    _ => return ConnState.Failed(400, 0)
  end
  return ConnState.Failed(400, 0)
end

fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)
  match st
    Connecting(_, attempt) => return ConnState.Failed(code, attempt * 100)
    Authed(_, _, _) => return ConnState.Failed(code, 500)
    _ => return ConnState.Failed(code, 0)
  end
  return ConnState.Failed(code, 0)
end

fn can_send (st: ConnState) -> i64 effects(read)
  match st
    Authed(_, _, token) => return if token.len > 0 then 1 else 0 end
    _ => return 0
  end
  return 0
end

fn active_fd (st: ConnState) -> i64 effects(read)
  match st
    Connecting(fd, _) => return fd
    Authed(fd, _, _) => return fd
    _ => return -1
  end
  return -1
end`,

      C: `enum ConnTag { Disconnected, Connecting, Authed, Failed }

struct ConnState
  tag: ConnTag
  fd: i64
  aux: i64
  token: bytes
end

fn _mk_fail (code: i64, retry_ms: i64) -> ConnState effects(read,write,alloc)
  s = alloc ConnState
  s.tag = ConnTag.Failed
  s.fd = code
  s.aux = retry_ms
  return s
end

fn st_disc () -> ConnState effects(read,write,alloc)
  s = alloc ConnState
  s.tag = ConnTag.Disconnected
  return s
end

fn st_conn (fd: i64, attempt: i64) -> ConnState effects(read,write,alloc)
  s = alloc ConnState
  s.tag = ConnTag.Connecting
  s.fd = fd
  s.aux = attempt
  return s
end

fn on_auth_ok (st: ConnState, uid: i64, tok: bytes) -> ConnState effects(read,write,alloc)
  match st.tag
    Connecting =>
      s = alloc ConnState
      s.tag = ConnTag.Authed
      s.fd = st.fd
      s.aux = uid
      s.token = tok
      return s
    Disconnected | Authed | Failed => return _mk_fail(400, 0)
  end
  return _mk_fail(400, 0)
end

fn on_error (st: ConnState, code: i64) -> ConnState effects(read,write,alloc)
  match st.tag
    Connecting => return _mk_fail(code, st.aux * 100)
    Authed => return _mk_fail(code, 500)
    Disconnected | Failed => return _mk_fail(code, 0)
  end
  return _mk_fail(code, 0)
end

fn can_send (st: ConnState) -> i64 effects(read)
  match st.tag
    Authed => return if st.token.len > 0 then 1 else 0 end
    Disconnected | Connecting | Failed => return 0
  end
  return 0
end

fn active_fd (st: ConnState) -> i64 effects(read)
  match st.tag
    Connecting | Authed => return st.fd
    Disconnected | Failed => return -1
  end
  return -1
end`,
    },
    layoutBytes: {
      C_flat: 32,
      A_union: 16,
      B_enum: 32,
      B_niche: 32,
      notes: "C flat: 32B (56B if code/retry_ms/uid/attempt/fd/token kept distinct). A union: 16B (+heap alloc for ConnInfo/AuthInfo/FailInfo). B enum inline: 32B (tag+3*8).",
    },
  },

  // =========================================================================
  // T6: C-Interop / Hardware Register Overlay (ONLY Design A natively overlays!)
  // =========================================================================
  {
    id: "T6_c_overlay",
    title: "C-ABI 16-Byte Hardware Descriptor Overlay",
    category: "c-overlay",
    description:
      "Define a 16-byte C-ABI descriptor (`kind: u32`, `flags: u32`, overlapping 8-byte payload simultaneously readable as `raw: u64`, `{ lo: u32, hi: u32 }`, and `[u8; 8]`). Only Design A expresses offset-0 bit overlay directly; B and C must fall back to manual `ptr_read_*`/`ptr_write_*` over a 16-byte `bytes` buffer.",
    promptSpec: {
      A: `Implement a 16-byte C-ABI hardware descriptor \`Desc\` using Design A (\`struct(union) C RegOverlay\` embedded in \`struct C Desc\`).
Layout: \`kind: u32\` @ 0, \`flags: u32\` @ 4, \`payload: RegOverlay\` @ 8 where \`RegOverlay\` overlays:
- \`raw: u64\` (8 bytes @ 0)
- \`halves: HalfPair\` where \`struct C HalfPair (lo: u32, hi: u32)\` (@ 0 and @ 4)
- \`b: [u8; 8]\` (8 bytes @ 0)
Implement these exact top-level functions:
- \`fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)\`
- \`fn desc_lo32 (d: Desc) -> i64 effects(read)\` (unsigned low 32 bits of payload)
- \`fn desc_hi32 (d: Desc) -> i64 effects(read)\` (unsigned high 32 bits of payload)
- \`fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)\` (byte \`idx\` of payload, 0..7)
- \`fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)\` (sets halves.lo & halves.hi, returns updated raw 64-bit value)
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      B: `Implement a 16-byte C-ABI hardware descriptor \`Desc\` in Design B (note: Design B has payload \`enum\`s and \`struct C\`, NO \`struct(union)\`!).
Layout: \`kind: u32\` @ 0, \`flags: u32\` @ 4, overlapping 8-byte payload @ 8 that MUST allow writing \`raw: u64\` and immediately reading \`lo: u32\` (@ 8), \`hi: u32\` (@ 12), and \`byte[idx]\` (@ 8+idx), AND writing \`lo\`/\`hi\` and reading back the reinterpreted 64-bit \`raw\` value.
Because payload \`enum\` cannot alias bits at offset 0, represent \`Desc\` as a 16-byte \`bytes\` buffer (or \`struct Desc (buf: bytes)\`) with \`ptr_read_* / ptr_write_*\`.
Implement these exact top-level functions:
- \`fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)\`
- \`fn desc_lo32 (d: Desc) -> i64 effects(read)\`
- \`fn desc_hi32 (d: Desc) -> i64 effects(read)\`
- \`fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)\`
- \`fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)\` (returns updated raw 64-bit value)
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,

      C: `Implement a 16-byte C-ABI hardware descriptor \`Desc\` in Design C (current UltraLang: \`struct C\` + \`bytes\` + \`ptr_read_* / ptr_write_*\`, NO \`struct(union)\`).
Layout: \`kind: u32\` @ 0, \`flags: u32\` @ 4, overlapping 8-byte payload @ 8 that MUST allow writing \`raw: u64\` and immediately reading \`lo: u32\` (@ 8), \`hi: u32\` (@ 12), and \`byte[idx]\` (@ 8+idx), AND writing \`lo\`/\`hi\` and reading back the reinterpreted 64-bit \`raw\` value.
Represent \`Desc\` as \`struct Desc (buf: bytes)\` backed by a 16-byte \`bytes\` buffer.
Implement these exact top-level functions:
- \`fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)\`
- \`fn desc_lo32 (d: Desc) -> i64 effects(read)\`
- \`fn desc_hi32 (d: Desc) -> i64 effects(read)\`
- \`fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)\`
- \`fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)\` (returns updated raw 64-bit value)
Output ONLY valid UltraLang code (no markdown prose outside a single code fence). Do not include \`test\` blocks.`,
    },
    testHarness: {
      A: `test t6_c_overlay
  d = make_desc_u64(1, 0xAB, 0x01020304AABBCCDD)
  assert_eq(desc_lo32(d), 0xAABBCCDD)
  assert_eq(desc_hi32(d), 0x01020304)
  assert_eq(desc_byte(d, 0), 0xDD)
  assert_eq(desc_byte(d, 7), 0x01)
  raw2 = desc_set_halves(d, 0x11223344, 0x55667788)
  assert_eq(raw2, 0x5566778811223344)
  assert_eq(desc_byte(d, 0), 0x44)
  assert_eq(desc_byte(d, 4), 0x88)
end`,
      B: `test t6_c_overlay
  d = make_desc_u64(1, 0xAB, 0x01020304AABBCCDD)
  assert_eq(desc_lo32(d), 0xAABBCCDD)
  assert_eq(desc_hi32(d), 0x01020304)
  assert_eq(desc_byte(d, 0), 0xDD)
  assert_eq(desc_byte(d, 7), 0x01)
  raw2 = desc_set_halves(d, 0x11223344, 0x55667788)
  assert_eq(raw2, 0x5566778811223344)
  assert_eq(desc_byte(d, 0), 0x44)
  assert_eq(desc_byte(d, 4), 0x88)
end`,
      C: `test t6_c_overlay
  d = make_desc_u64(1, 0xAB, 0x01020304AABBCCDD)
  assert_eq(desc_lo32(d), 0xAABBCCDD)
  assert_eq(desc_hi32(d), 0x01020304)
  assert_eq(desc_byte(d, 0), 0xDD)
  assert_eq(desc_byte(d, 7), 0x01)
  raw2 = desc_set_halves(d, 0x11223344, 0x55667788)
  assert_eq(raw2, 0x5566778811223344)
  assert_eq(desc_byte(d, 0), 0x44)
  assert_eq(desc_byte(d, 4), 0x88)
end`,
    },
    reference: {
      A: `struct C HalfPair (lo: u32, hi: u32)

struct(union) C RegOverlay
  raw: u64
  halves: HalfPair
  b: [u8; 8]
end

struct C Desc
  kind: u32
  flags: u32
  payload: RegOverlay
end

fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)
  d = alloc Desc
  d.kind = kind
  d.flags = flags
  d.payload.raw = raw
  return d
end

fn desc_lo32 (d: Desc) -> i64 effects(read)
  return d.payload.halves.lo
end

fn desc_hi32 (d: Desc) -> i64 effects(read)
  return d.payload.halves.hi
end

fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)
  return d.payload.b[idx]
end

fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)
  d.payload.halves.lo = lo
  d.payload.halves.hi = hi
  return d.payload.raw
end`,

      B: `// Design B cannot overlay fields at offset 0; must fall back to manual byte offsets.
struct Desc (buf: bytes)

fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)
  b = bytes_new 16
  for _i in 0..16; bytes_push_u8 b 0; end
  p = bytes_ptr b
  ptr_write_u32 p 0 kind
  ptr_write_u32 p 4 flags
  ptr_write_i64 p 8 raw
  d = alloc Desc
  d.buf = b
  return d
end

fn desc_lo32 (d: Desc) -> i64 effects(read)
  return ptr_read_u32 (bytes_ptr d.buf) 8
end

fn desc_hi32 (d: Desc) -> i64 effects(read)
  return ptr_read_u32 (bytes_ptr d.buf) 12
end

fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)
  return d.buf[8 + idx]
end

fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)
  p = bytes_ptr d.buf
  ptr_write_u32 p 8 lo
  ptr_write_u32 p 12 hi
  return ptr_read_i64 p 8
end`,

      C: `// Design C cannot overlay fields at offset 0; must fall back to manual byte offsets.
struct Desc (buf: bytes)

fn make_desc_u64 (kind: i64, flags: i64, raw: i64) -> Desc effects(read,write,alloc)
  b = bytes_new 16
  for _i in 0..16; bytes_push_u8 b 0; end
  p = bytes_ptr b
  ptr_write_u32 p 0 kind
  ptr_write_u32 p 4 flags
  ptr_write_i64 p 8 raw
  d = alloc Desc
  d.buf = b
  return d
end

fn desc_lo32 (d: Desc) -> i64 effects(read)
  return ptr_read_u32 (bytes_ptr d.buf) 8
end

fn desc_hi32 (d: Desc) -> i64 effects(read)
  return ptr_read_u32 (bytes_ptr d.buf) 12
end

fn desc_byte (d: Desc, idx: i64) -> i64 effects(read,trap)
  return d.buf[8 + idx]
end

fn desc_set_halves (d: Desc, lo: i64, hi: i64) -> i64 effects(read,write)
  p = bytes_ptr d.buf
  ptr_write_u32 p 8 lo
  ptr_write_u32 p 12 hi
  return ptr_read_i64 p 8
end`,
    },
    layoutBytes: {
      C_flat: 24,
      A_union: 16,
      B_enum: 24,
      B_niche: 24,
      notes: "ONLY Design A expresses a true 16-byte C-ABI offset-0 bit overlay (`sizeof(Desc) == 16`). Design B & C must allocate a 16-byte `bytes` buffer (+8B wrapper struct) and use manual `ptr_read_*`/`ptr_write_*` offsets.",
    },
  },
];

// =========================================================================
// T7: Evolution / Exhaustiveness Refactor Probe (separate structure)
// =========================================================================
export const EVOLUTION_PROBE = {
  id: "T7_evolve_add_variant",
  title: "Add Variant Evolution & Safety Probe",
  promptFor: (design: Design): string => {
    const base = TASKS[0].reference[design];
    const extraFn: Record<Design, string> = {
      A: `\nfn val_weight (x: JVal) -> i64 effects(read)\n  match x.tag\n    Null => return 1\n    Bool => return 1\n    Int => return 2\n    Str => return 2 + x.data.s.len\n    Pair => return 3 + x.data.pair.k.len\n  end\n  return 0\nend`,
      B: `\nfn val_weight (x: JVal) -> i64 effects(read)\n  match x\n    Null => return 1\n    Bool(_) => return 1\n    Int(_) => return 2\n    Str(s) => return 2 + s.len\n    Pair(k, _) => return 3 + k.len\n  end\n  return 0\nend`,
      C: `\nfn val_weight (x: JVal) -> i64 effects(read)\n  match x.tag\n    Null => return 1\n    Bool => return 1\n    Int => return 2\n    Str => return 2 + x.s.len\n    Pair => return 3 + x.s.len\n  end\n  return 0\nend`,
    };
    return `Here is an existing working UltraLang module (Design ${design}):\n\`\`\`ultra\n${base}${extraFn[design]}\n\`\`\`\n\nEvolution task: Add a 6th variant \`Arr(len: i64)\` to \`JVal\`:\n- Add \`fn v_arr (len: i64) -> JVal effects(read,write,alloc)\`\n- Update \`render_val\`: \`Arr(len)\` renders as \`"[<len>]"\` (e.g. \`v_arr(3)\` -> \`"[3]"\`)\n- Update \`is_truthy\`: \`Arr(len)\` returns \`1\` if \`len > 0\` else \`0\`\n- Update \`val_weight\`: \`Arr(len)\` returns \`3 + len\`\nOutput the COMPLETE updated module in a single \`\`\`ultra code block. Do not include \`test\` blocks.`;
  },
  testHarness: `test t7_evolve
  assert_eq(str_eq(render_val(v_arr(3)), "[3]"), 1)
  assert_eq(str_eq(render_val(v_arr(0)), "[0]"), 1)
  assert_eq(is_truthy(v_arr(3)), 1)
  assert_eq(is_truthy(v_arr(0)), 0)
  assert_eq(val_weight(v_arr(5)), 8)
  assert_eq(str_eq(render_val(v_pair(fmt "k", 9)), "{\\"k\\":9}"), 1)
  assert_eq(val_weight(v_pair(fmt "ab", 9)), 5)
end`,
};
