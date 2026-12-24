import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ULTRAC = process.env.ULTRAC_BIN ?? "/private/tmp/sum-type-eval-bin/ultrac-s2";
const LIB = process.env.ULTRAC_LIB ?? "/Users/leostera/Developer/github.com/leostera/ultralang/sum-type-eval/lib";

// Apples-to-apples native ARM64 benchmarks compiled directly by Stage-2 `ultrac build --native`:
// All three use direct inline `alloc` (no extra wrapper call for B, matching what a native compiler lowers).
//
// Layout modeled faithfully for T3 recursive Expr (Lit, Neg, Add, Mul, IfZero):
//   A_boxed:  Expr = 16B (tag + 1 union slot), BinExpr = 16B (separate alloc!), IfzExpr = 24B (separate alloc!)
//   B_inline: Expr = 32B (tag + 3 inline overlaid payload slots, single alloc, zero pointer chasing!)
//   C_flat:   Expr = 40B (tag + n + a + b + c; or 48B if unaliased; single alloc, larger stride!)
//   C_unaliased: Expr = 56B (tag + n + x + l + r + c + t + f — what developers/LLMs write without manual slot reuse!)

const SRC_A = `
enum ExprTag { Lit, Neg, Add, Mul, IfZero }
struct BinExpr (l: Expr, r: Expr)
struct IfzExpr (c: Expr, t: Expr, f: Expr)
struct Expr (tag: ExprTag, u0: i64)

fn to_i64 (x) -> i64 effects(pure); return x; end
fn as_expr (x) -> Expr effects(pure); return x; end
fn as_bin (x) -> BinExpr effects(pure); return x; end
fn as_ifz (x) -> IfzExpr effects(pure); return x; end

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Lit; e.u0 = n; return e
end
fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Neg; e.u0 = to_i64(x); return e
end
fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  b = alloc BinExpr; b.l = l; b.r = r
  e = alloc Expr; e.tag = ExprTag.Add; e.u0 = to_i64(b); return e
end
fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  b = alloc BinExpr; b.l = l; b.r = r
  e = alloc Expr; e.tag = ExprTag.Mul; e.u0 = to_i64(b); return e
end
fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  p = alloc IfzExpr; p.c = c; p.t = t; p.f = f
  e = alloc Expr; e.tag = ExprTag.IfZero; e.u0 = to_i64(p); return e
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return e.u0
    Neg => return -eval_expr(as_expr(e.u0))
    Add =>
      b: BinExpr = as_bin(e.u0)
      return eval_expr(b.l) + eval_expr(b.r)
    Mul =>
      b: BinExpr = as_bin(e.u0)
      return eval_expr(b.l) * eval_expr(b.r)
    IfZero =>
      p: IfzExpr = as_ifz(e.u0)
      return if eval_expr(p.c) == 0 then eval_expr(p.t) else eval_expr(p.f) end
  end
  return 0
end
`;

const SRC_B = `
enum ExprTag { Lit, Neg, Add, Mul, IfZero }
struct Expr (tag: ExprTag, p0: i64, p1: i64, p2: i64)

fn to_i64 (x) -> i64 effects(pure); return x; end
fn as_expr (x) -> Expr effects(pure); return x; end

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Lit; e.p0 = n; return e
end
fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Neg; e.p0 = to_i64(x); return e
end
fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Add; e.p0 = to_i64(l); e.p1 = to_i64(r); return e
end
fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Mul; e.p0 = to_i64(l); e.p1 = to_i64(r); return e
end
fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.IfZero; e.p0 = to_i64(c); e.p1 = to_i64(t); e.p2 = to_i64(f); return e
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return e.p0
    Neg => return -eval_expr(as_expr(e.p0))
    Add => return eval_expr(as_expr(e.p0)) + eval_expr(as_expr(e.p1))
    Mul => return eval_expr(as_expr(e.p0)) * eval_expr(as_expr(e.p1))
    IfZero => return if eval_expr(as_expr(e.p0)) == 0 then eval_expr(as_expr(e.p1)) else eval_expr(as_expr(e.p2)) end
  end
  return 0
end
`;

const SRC_C_ALIASED = `
enum ExprTag { Lit, Neg, Add, Mul, IfZero }
struct Expr (tag: ExprTag, n: i64, a: Expr, b: Expr, c: Expr)

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Lit; e.n = n; return e
end
fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Neg; e.a = x; return e
end
fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Add; e.a = l; e.b = r; return e
end
fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Mul; e.a = l; e.b = r; return e
end
fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.IfZero; e.a = c; e.b = t; e.c = f; return e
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
`;

const SRC_C_NAMED = `
enum ExprTag { Lit, Neg, Add, Mul, IfZero }
struct Expr (tag: ExprTag, n: i64, x: Expr, l: Expr, r: Expr, c: Expr, t: Expr, f: Expr)

fn e_lit (n: i64) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Lit; e.n = n; return e
end
fn e_neg (x: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Neg; e.x = x; return e
end
fn e_add (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Add; e.l = l; e.r = r; return e
end
fn e_mul (l: Expr, r: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.Mul; e.l = l; e.r = r; return e
end
fn e_ifz (c: Expr, t: Expr, f: Expr) -> Expr effects(read,write,alloc)
  e = alloc Expr; e.tag = ExprTag.IfZero; e.c = c; e.t = t; e.f = f; return e
end

fn eval_expr (e: Expr) -> i64 effects(read)
  match e.tag
    Lit => return e.n
    Neg => return -eval_expr(e.x)
    Add => return eval_expr(e.l) + eval_expr(e.r)
    Mul => return eval_expr(e.l) * eval_expr(e.r)
    IfZero => return if eval_expr(e.c) == 0 then eval_expr(e.t) else eval_expr(e.f) end
  end
  return 0
end
`;

const DRIVER_EVAL_ONLY = `
fn build_big (depth: i64) -> Expr effects(read,write,alloc)
  if depth <= 0
    return e_lit(1)
  end
  a = build_big(depth - 1)
  b = build_big(depth - 1)
  return e_ifz(e_add(e_lit(1), e_neg(e_lit(1))), e_add(a, b), e_mul(a, b))
end

fn main () -> i64 effects(read,write,alloc,trap)
  // Build one balanced AST once (depth 10 -> ~5,119 nodes), evaluate 10,000 times = ~51M node dispatches!
  tree = build_big(10)
  acc = 0
  for i in 0..10000
    acc += eval_expr(tree)
  end
  return acc % 97
end
`;

const DRIVER_ALLOC_AND_EVAL = `
fn main () -> i64 effects(read,write,alloc,trap)
  acc = 0
  for i in 0..500000
    z = e_add(e_lit(i), e_neg(e_lit(i)))
    t = e_mul(e_lit(6), e_lit(7))
    tree = e_ifz(z, t, e_lit(99))
    acc += eval_expr(tree)
  end
  return acc % 97
end
`;

const variants: Record<string, string> = {
  A_boxed_16B: SRC_A,
  B_inline_32B: SRC_B,
  C_aliased_40B: SRC_C_ALIASED,
  C_named_64B: SRC_C_NAMED,
};

function measureTextBytes(binPath: string): number {
  const out = execFileSync("size", ["-m", binPath], { encoding: "utf8" });
  const m = out.match(/Section __text:\s*(\d+)/);
  return m ? Number(m[1]) : 0;
}

function runTimed(binPath: string, runs = 7): { medianMs: number; minMs: number; runsMs: number[] } {
  // 2 warmup runs
  for (let w = 0; w < 2; w++) {
    try { execFileSync(binPath, [], { stdio: "ignore" }); } catch {}
  }
  const times: number[] = [];
  for (let r = 0; r < runs; r++) {
    const t0 = performance.now();
    try { execFileSync(binPath, [], { stdio: "ignore" }); } catch {}
    times.push(performance.now() - t0);
  }
  times.sort((a, b) => a - b);
  return {
    medianMs: Number(times[Math.floor(runs / 2)].toFixed(2)),
    minMs: Number(times[0].toFixed(2)),
    runsMs: times.map((x) => Number(x.toFixed(2))),
  };
}

const dir = mkdtempSync(join(tmpdir(), "ultra-native-bench-"));
try {
  const out: Record<string, any> = { eval_only_51M_nodes: {}, alloc_and_eval_4_5M_nodes: {}, text_bytes: {} };
  for (const [name, src] of Object.entries(variants)) {
    const p1 = join(dir, `${name}_eval.ultra`);
    const b1 = join(dir, `${name}_eval`);
    writeFileSync(p1, src + "\n" + DRIVER_EVAL_ONLY);
    execFileSync(ULTRAC, ["build", "--native", p1, "-o", b1, "--lib-dir", LIB]);
    out.text_bytes[name] = measureTextBytes(b1);
    out.eval_only_51M_nodes[name] = runTimed(b1);

    const p2 = join(dir, `${name}_alloc.ultra`);
    const b2 = join(dir, `${name}_alloc`);
    writeFileSync(p2, src + "\n" + DRIVER_ALLOC_AND_EVAL);
    execFileSync(ULTRAC, ["build", "--native", p2, "-o", b2, "--lib-dir", LIB]);
    out.alloc_and_eval_4_5M_nodes[name] = runTimed(b2);
  }
  writeFileSync("/private/tmp/sum-type-native-bench.json", JSON.stringify(out, null, 2));
  console.log(JSON.stringify(out, null, 2));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
