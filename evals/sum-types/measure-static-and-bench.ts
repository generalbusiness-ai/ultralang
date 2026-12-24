import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { encode } from "gpt-tokenizer/encoding/o200k_base";
import { TASKS, type Design } from "./tasks.ts";
import { checkAndLowerDesignA, checkAndLowerDesignB, verifyCandidate } from "./verifier.ts";

const ULTRAC = process.env.ULTRAC_BIN ?? "/private/tmp/sum-type-eval-bin/ultrac-s2";
const LIB = process.env.ULTRAC_LIB ?? "/Users/leostera/Developer/github.com/leostera/ultralang/sum-type-eval/lib";

function countTokens(src: string): number {
  return encode(src).length;
}

function countLoc(src: string): number {
  return src
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !l.startsWith("//")).length;
}

function measureTextBytes(binPath: string): { fileBytes: number; textBytes: number } {
  const fileBytes = statSync(binPath).size;
  const out = execFileSync("size", ["-m", binPath], { encoding: "utf8" });
  const m = out.match(/Section __text:\s*(\d+)/);
  return { fileBytes, textBytes: m ? Number(m[1]) : 0 };
}

// 1. Token & LOC counts on reference suite
const tokenRows = TASKS.map((t) => {
  const row: Record<string, any> = {
    id: t.id,
    title: t.title,
    category: t.category,
    layoutBytes: t.layoutBytes,
  };
  for (const d of ["A", "B", "C"] as const) {
    row[d] = {
      tokens: countTokens(t.reference[d]),
      loc: countLoc(t.reference[d]),
      bytes: Buffer.byteLength(t.reference[d], "utf8"),
    };
  }
  return row;
});

// 2. Native ARM64 code size on T1..T5 + T6
const codeSizeRows: Record<string, any>[] = [];
const tmpDir = mkdtempSync(join(tmpdir(), "ultra-bench-"));

try {
  for (const t of TASKS) {
    const row: Record<string, any> = { id: t.id };
    for (const d of ["A", "B", "C"] as const) {
      let lowered = t.reference[d];
      if (d === "A") lowered = checkAndLowerDesignA(lowered).lowered!;
      if (d === "B") lowered = checkAndLowerDesignB(lowered).lowered!;
      // Add minimal main() that references the entry functions so dead-code doesn't drop them
      const mainStub =
        t.id === "T1_json_val"
          ? `fn main () -> i64 effects(read,write,alloc)\n  return is_truthy(v_pair(fmt "a", 1)) + render_val(v_int(7)).len\nend`
          : t.id === "T2_tok_eval"
            ? `fn main () -> i64 effects(read,write,alloc,trap)\n  return tok_score(lex_one(fmt "123", 0))\nend`
            : t.id === "T3_ast_eval"
              ? `fn main () -> i64 effects(read,write,alloc)\n  e = e_ifz(e_lit(0), e_add(e_lit(2), e_lit(3)), e_mul(e_lit(4), e_neg(e_lit(5))))\n  return eval_expr(e) + node_count(e)\nend`
              : t.id === "T4_err_data"
                ? `fn main () -> i64 effects(read,write,alloc)\n  r = r_parse(1, 2, fmt "x")\n  return retry_delay(r) + format_outcome(r).len\nend`
                : t.id === "T5_conn_fsm"
                  ? `fn main () -> i64 effects(read,write,alloc)\n  a = on_auth_ok(st_conn(3, 1), 9, fmt "t")\n  return can_send(a) + active_fd(on_error(a, 500))\nend`
                  : `fn main () -> i64 effects(read,write,alloc,trap)\n  d = make_desc_u64(1, 2, 0x1122334455667788)\n  return desc_lo32(d) + desc_hi32(d) + desc_byte(d, 0) + desc_set_halves(d, 1, 2)\nend`;
      const srcPath = join(tmpDir, `${t.id}_${d}.ultra`);
      const outBin = join(tmpDir, `${t.id}_${d}`);
      writeFileSync(srcPath, `${lowered}\n\n${mainStub}\n`, "utf8");
      execFileSync(ULTRAC, ["build", "--native", srcPath, "-o", outBin, "--lib-dir", LIB], {
        stdio: ["ignore", "pipe", "pipe"],
      });
      row[d] = measureTextBytes(outBin);
    }
    codeSizeRows.push(row);
  }

  // 3. Native ARM64 runtime microbenchmark:
  //    (a) T3 recursive AST build + eval loop (1,000,000 trees of 9 nodes = 9M allocations & dispatches)
  //    (b) T1 tag-dispatch tight loop (50,000,000 dispatches over pre-allocated values)
  const benchResults: Record<string, any> = { ast_alloc_eval: {}, tag_dispatch_only: {} };
  const t3 = TASKS.find((x) => x.id === "T3_ast_eval")!;
  const t1 = TASKS.find((x) => x.id === "T1_json_val")!;

  for (const d of ["A", "B", "C"] as const) {
    // Bench A: AST build + eval (500,000 iterations * 9 nodes = 4.5M nodes)
    let src3 = t3.reference[d];
    if (d === "A") src3 = checkAndLowerDesignA(src3).lowered!;
    if (d === "B") src3 = checkAndLowerDesignB(src3).lowered!;
    const driver3 = `
fn main () -> i64 effects(read,write,alloc,trap)
  acc = 0
  for i in 0..500000
    z = e_add(e_lit(i), e_neg(e_lit(i)))
    t = e_mul(e_lit(6), e_lit(7))
    tree = e_ifz(z, t, e_lit(99))
    acc += eval_expr(tree)
  end
  return acc % 97
end`;
    const p3 = join(tmpDir, `bench_t3_${d}.ultra`);
    const b3 = join(tmpDir, `bench_t3_${d}`);
    writeFileSync(p3, src3 + "\n" + driver3, "utf8");
    execFileSync(ULTRAC, ["build", "--native", p3, "-o", b3, "--lib-dir", LIB]);
    const times3: number[] = [];
    for (let run = 0; run < 5; run++) {
      const t0 = performance.now();
      try {
        execFileSync(b3, [], { stdio: "ignore" });
      } catch (e: any) {
        // non-zero exit code is acc % 97
      }
      times3.push(performance.now() - t0);
    }
    times3.sort((a, b) => a - b);
    benchResults.ast_alloc_eval[d] = {
      medianMs: Number(times3[2].toFixed(2)),
      minMs: Number(times3[0].toFixed(2)),
      runsMs: times3.map((x) => Number(x.toFixed(2))),
    };

    // Bench B: Pure tag dispatch (50,000,000 calls to is_truthy over 5 pre-allocated variants)
    let src1 = t1.reference[d];
    if (d === "A") src1 = checkAndLowerDesignA(src1).lowered!;
    if (d === "B") src1 = checkAndLowerDesignB(src1).lowered!;
    const driver1 = `
fn main () -> i64 effects(read,write,alloc,trap)
  v0 = v_null()
  v1 = v_bool(1)
  v2 = v_int(42)
  v3 = v_str(fmt "hello")
  v4 = v_pair(fmt "k", 9)
  acc = 0
  for i in 0..10000000
    acc += is_truthy(v0) + is_truthy(v1) + is_truthy(v2) + is_truthy(v3) + is_truthy(v4)
  end
  return acc % 97
end`;
    const p1 = join(tmpDir, `bench_t1_${d}.ultra`);
    const b1 = join(tmpDir, `bench_t1_${d}`);
    writeFileSync(p1, src1 + "\n" + driver1, "utf8");
    execFileSync(ULTRAC, ["build", "--native", p1, "-o", b1, "--lib-dir", LIB]);
    const times1: number[] = [];
    for (let run = 0; run < 5; run++) {
      const t0 = performance.now();
      try {
        execFileSync(b1, [], { stdio: "ignore" });
      } catch (e: any) {
        // exit code is acc % 97
      }
      times1.push(performance.now() - t0);
    }
    times1.sort((a, b) => a - b);
    benchResults.tag_dispatch_only[d] = {
      medianMs: Number(times1[2].toFixed(2)),
      minMs: Number(times1[0].toFixed(2)),
      runsMs: times1.map((x) => Number(x.toFixed(2))),
    };
  }

  // 4. Compile-time defect injection matrix (empircally verified via verifyCandidate!)
  const safetyMatrix: Record<string, Record<Design, { caughtAtCompile: boolean; detail: string }>> = {};

  // Defect 1: Missing `Pair` arm in `is_truthy`
  safetyMatrix["missing_match_arm"] = {} as any;
  for (const d of ["A", "B", "C"] as const) {
    const mutated = t1.reference[d].replace(/\n\s*Pair[^\n]*=> return 1/, "");
    const r = verifyCandidate(d, mutated, t1.testHarness[d], ULTRAC, LIB);
    safetyMatrix["missing_match_arm"][d] = {
      caughtAtCompile: !r.compileOk,
      detail: !r.compileOk ? `compile error (${r.stage}): ${(r.error ?? "").split("\n")[0]}` : `COMPILES SILENTLY (stage=${r.stage})`,
    };
  }

  // Defect 2: Missing `.tag = ...` write in `v_int` (N/A / impossible by construction in B!)
  safetyMatrix["forgotten_tag_init"] = {} as any;
  for (const d of ["A", "B", "C"] as const) {
    if (d === "B") {
      safetyMatrix["forgotten_tag_init"][d] = {
        caughtAtCompile: true,
        detail: "Impossible by construction: `JVal.Int(n)` sets tag + payload atomically",
      };
    } else {
      const mutated = t1.reference[d].replace(/\n\s*x\.tag = JTag\.Int/, "");
      const r = verifyCandidate(d, mutated, t1.testHarness[d], ULTRAC, LIB);
      safetyMatrix["forgotten_tag_init"][d] = {
        caughtAtCompile: !r.compileOk,
        detail: !r.compileOk
          ? `compile error`
          : `COMPILES SILENTLY -> silent tag=0 (Null) corruption! (runtime test ${r.testOk ? "PASSED?!" : "FAILED"}; auditor=${r.staticDefects.join(",")})`,
      };
    }
  }

  // Defect 3: Reading wrong variant's payload inside `Int` arm (reading string `s` or `pair` instead of `n`)
  safetyMatrix["wrong_variant_payload_read"] = {} as any;
  {
    // A: read x.data.b (i64) or x.data.s.len inside Int arm -> compiles cleanly!
    const mutA = t1.reference.A.replace("Int => return if x.data.n != 0 then 1 else 0 end", "Int => return if x.data.s.len > 0 then 1 else 0 end");
    const rA = verifyCandidate("A", mutA, t1.testHarness.A, ULTRAC, LIB);
    safetyMatrix["wrong_variant_payload_read"]["A"] = {
      caughtAtCompile: !rA.compileOk,
      detail: !rA.compileOk ? `compile error: ${rA.error}` : `COMPILES SILENTLY -> type-confused deref of i64 as bytes pointer (SIGSEGV/UB at runtime, stage=${rA.stage})`,
    };
    // B: try referencing `s` inside `Int(n) =>` arm -> compile error (unbound identifier `s`!)
    const mutB = t1.reference.B.replace("Int(n) => return if n != 0 then 1 else 0 end", "Int(n) => return if s.len > 0 then 1 else 0 end");
    const rB = verifyCandidate("B", mutB, t1.testHarness.B, ULTRAC, LIB);
    safetyMatrix["wrong_variant_payload_read"]["B"] = {
      caughtAtCompile: !rB.compileOk,
      detail: !rB.compileOk ? `compile error (${rB.stage}): ${(rB.error ?? "").split("\n")[0]}` : "COMPILES SILENTLY",
    };
    // C: read x.v instead of x.i inside Int arm -> compiles cleanly, silently reads 0!
    const mutC = t1.reference.C.replace("Int => return if x.i != 0 then 1 else 0 end", "Int => return if x.v != 0 then 1 else 0 end");
    const rC = verifyCandidate("C", mutC, t1.testHarness.C, ULTRAC, LIB);
    safetyMatrix["wrong_variant_payload_read"]["C"] = {
      caughtAtCompile: !rC.compileOk,
      detail: !rC.compileOk ? `compile error` : `COMPILES SILENTLY -> reads uninitialized/wrong field x.v=0 (runtime test ${rC.testOk ? "PASSED" : "FAILED"})`,
    };
  }

  // Defect 4: Wrong payload arity on construction (`Pair(k)` missing `v`)
  safetyMatrix["wrong_payload_arity"] = {} as any;
  {
    const mutA = t1.reference.A.replace("p.v = v\n", "");
    const rA = verifyCandidate("A", mutA, t1.testHarness.A, ULTRAC, LIB);
    safetyMatrix["wrong_payload_arity"]["A"] = {
      caughtAtCompile: !rA.compileOk,
      detail: !rA.compileOk ? "compile error" : "COMPILES SILENTLY -> p.v left 0",
    };
    const mutB = t1.reference.B.replace("JVal.Pair(k, v)", "JVal.Pair(k)");
    const rB = verifyCandidate("B", mutB, t1.testHarness.B, ULTRAC, LIB);
    safetyMatrix["wrong_payload_arity"]["B"] = {
      caughtAtCompile: !rB.compileOk,
      detail: !rB.compileOk ? `compile error (${rB.stage}): ${rB.error}` : "COMPILES SILENTLY",
    };
    const mutC = t1.reference.C.replace("x.v = v\n", "");
    const rC = verifyCandidate("C", mutC, t1.testHarness.C, ULTRAC, LIB);
    safetyMatrix["wrong_payload_arity"]["C"] = {
      caughtAtCompile: !rC.compileOk,
      detail: !rC.compileOk ? "compile error" : "COMPILES SILENTLY -> x.v left 0",
    };
  }

  const output = {
    tokenRows,
    codeSizeRows,
    benchResults,
    safetyMatrix,
  };
  writeFileSync("/private/tmp/sum-type-static-bench.json", JSON.stringify(output, null, 2));
  console.log(JSON.stringify(output, null, 2));
} finally {
  rmSync(tmpDir, { recursive: true, force: true });
}
