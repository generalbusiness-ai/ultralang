import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Design } from "./tasks.ts";

export interface VerifyResult {
  design: Design;
  compileOk: boolean;
  testOk: boolean;
  stage: "frontend-check" | "ultrac-compile" | "runtime-test" | "pass";
  error?: string;
  exhaustivenessError?: boolean;
  arityError?: boolean;
  staticDefects: string[];
  loweredSource?: string;
}

const PRIMITIVE_TYPES = new Set([
  "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8", "f64", "bytes", "vec", "ptr", "str",
]);

function typeWidthBytes(ty: string, cStructs: Map<string, CStructDef>): { size: number; align: number } {
  const t = ty.trim();
  if (t === "u8" || t === "i8") return { size: 1, align: 1 };
  if (t === "u16" || t === "i16") return { size: 2, align: 2 };
  if (t === "u32" || t === "i32") return { size: 4, align: 4 };
  if (t === "u64" || t === "i64" || t === "f64" || t === "bytes" || t === "vec" || t === "ptr") {
    return { size: 8, align: 8 };
  }
  const arr = t.match(/^\[(\w+)\s*;\s*(\d+)\]$/);
  if (arr) {
    const elem = typeWidthBytes(arr[1], cStructs);
    return { size: elem.size * Number(arr[2]), align: elem.align };
  }
  const sub = cStructs.get(t);
  if (sub) return { size: sub.size, align: sub.align };
  return { size: 8, align: 8 };
}

function alignUp(n: number, a: number): number {
  return (n + a - 1) & ~(a - 1);
}

interface FieldDecl {
  name: string;
  type: string;
  offset: number;
  size: number;
}

interface CStructDef {
  name: string;
  isUnion: boolean;
  isC: boolean;
  fields: FieldDecl[];
  size: number;
  align: number;
}

function splitTopLevel(s: string, sep = ","): string[] {
  const out: string[] = [];
  let depth = 0;
  let inStr = false;
  let start = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === '"' && s[i - 1] !== "\\") inStr = !inStr;
    if (inStr) continue;
    if (c === "(" || c === "[" || c === "{" || c === "<") depth++;
    else if (c === ")" || c === "]" || c === "}" || c === ">") depth--;
    else if (c === sep && depth === 0) {
      out.push(s.slice(start, i).trim());
      start = i + 1;
    }
  }
  const tail = s.slice(start).trim();
  if (tail) out.push(tail);
  return out;
}

function stripLineComment(line: string): string {
  let inStr = false;
  let inChr = false;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (!inChr && c === '"' && line[i - 1] !== "\\") inStr = !inStr;
    else if (!inStr && c === "'" && line[i - 1] !== "\\") inChr = !inChr;
    else if (!inStr && !inChr && c === "/" && line[i + 1] === "/") {
      return line.slice(0, i);
    }
  }
  return line;
}

function parseFields(rawFields: string[]): { name: string; type: string }[] {
  const out: { name: string; type: string }[] = [];
  for (const raw of rawFields) {
    const clean = stripLineComment(raw).trim().replace(/;$/, "").trim();
    if (!clean) continue;
    const m = clean.match(/^([A-Za-z_]\w*)\s*:\s*(.+)$/);
    if (m) out.push({ name: m[1], type: m[2].trim() });
  }
  return out;
}

/** Find matching closing paren from `openIdx` (where src[openIdx] === '('). */
function findMatchingParen(src: string, openIdx: number): number {
  let depth = 0;
  let inStr = false;
  let inChr = false;
  for (let i = openIdx; i < src.length; i++) {
    const c = src[i];
    if (!inChr && c === '"' && src[i - 1] !== "\\") inStr = !inStr;
    else if (!inStr && c === "'" && src[i - 1] !== "\\") inChr = !inChr;
    if (inStr || inChr) continue;
    if (c === "(") depth++;
    else if (c === ")") {
      depth--;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function sanitizeTypeIdent(ty: string): string {
  return ty.replace(/[^A-Za-z0-9_]/g, "_");
}

// ============================================================================
// DESIGN A: struct(union) Checker, Static Defect Auditor & Lowerer
// ============================================================================

export function checkAndLowerDesignA(source: string): {
  ok: boolean;
  error?: string;
  lowered?: string;
  staticDefects: string[];
} {
  const staticDefects: string[] = [];
  const lines = source.split("\n");

  const cStructs = new Map<string, CStructDef>();
  const unionDefs = new Map<string, CStructDef>();
  const outerWithUnion = new Map<
    string,
    {
      name: string;
      isC: boolean;
      fields: { name: string; type: string; isUnionField: boolean }[];
      unionFieldName: string;
      unionTypeName: string;
    }
  >();

  // Pass 1: parse all struct / struct C / struct(union) declarations
  const keptLines: string[] = [];
  const declBlocks: {
    startLine: number;
    endLine: number;
    header: string;
    name: string;
    isUnion: boolean;
    isC: boolean;
    fields: { name: string; type: string }[];
  }[] = [];

  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const code = stripLineComment(raw).trim();
    // Single-line struct(union) [C] Name (f1: T1, ...)
    const mUnionInline = code.match(
      /^struct\s*\(\s*union\s*\)\s*(C\s+)?([A-Za-z_]\w*)\s*\((.*)\)\s*$/,
    );
    if (mUnionInline) {
      declBlocks.push({
        startLine: i,
        endLine: i,
        header: raw,
        name: mUnionInline[2],
        isUnion: true,
        isC: Boolean(mUnionInline[1]),
        fields: parseFields(splitTopLevel(mUnionInline[3], ",")),
      });
      continue;
    }
    // Multiline struct(union) [C] Name
    const mUnionMulti = code.match(/^struct\s*\(\s*union\s*\)\s*(C\s+)?([A-Za-z_]\w*)\s*$/);
    if (mUnionMulti) {
      const flines: string[] = [];
      let j = i + 1;
      while (j < lines.length && stripLineComment(lines[j]).trim() !== "end") {
        flines.push(lines[j]);
        j++;
      }
      if (j >= lines.length) {
        return { ok: false, error: `unterminated struct(union) ${mUnionMulti[2]}`, staticDefects };
      }
      declBlocks.push({
        startLine: i,
        endLine: j,
        header: raw,
        name: mUnionMulti[2],
        isUnion: true,
        isC: Boolean(mUnionMulti[1]),
        fields: parseFields(flines),
      });
      i = j;
      continue;
    }
    // Single-line struct [C] Name (...)
    const mStructInline = code.match(/^struct\s+(C\s+)?([A-Za-z_]\w*)\s*\((.*)\)\s*$/);
    if (mStructInline) {
      declBlocks.push({
        startLine: i,
        endLine: i,
        header: raw,
        name: mStructInline[2],
        isUnion: false,
        isC: Boolean(mStructInline[1]),
        fields: parseFields(splitTopLevel(mStructInline[3], ",")),
      });
      continue;
    }
    // Multiline struct [C] Name
    const mStructMulti = code.match(/^struct\s+(C\s+)?([A-Za-z_]\w*)\s*$/);
    if (mStructMulti) {
      const flines: string[] = [];
      let j = i + 1;
      while (j < lines.length && stripLineComment(lines[j]).trim() !== "end") {
        flines.push(lines[j]);
        j++;
      }
      if (j < lines.length) {
        declBlocks.push({
          startLine: i,
          endLine: j,
          header: raw,
          name: mStructMulti[2],
          isUnion: false,
          isC: Boolean(mStructMulti[1]),
          fields: parseFields(flines),
        });
        i = j;
        continue;
      }
    }
  }

  // Reject invalid empty unions or transparent+union
  for (const d of declBlocks) {
    if (d.isUnion && d.fields.length === 0) {
      return { ok: false, error: `struct(union) ${d.name} must have at least one field`, staticDefects };
    }
  }

  // Compute C layout for all structs & unions in declaration order
  for (const d of declBlocks) {
    let cur = 0;
    let maxAl = 1;
    let maxEnd = 0;
    const laidOut: FieldDecl[] = [];
    for (const f of d.fields) {
      const { size, align } = typeWidthBytes(f.type, cStructs);
      const off = d.isUnion ? 0 : alignUp(cur, align);
      if (!d.isUnion) cur = off + size;
      if (align > maxAl) maxAl = align;
      if (off + size > maxEnd) maxEnd = off + size;
      laidOut.push({ name: f.name, type: f.type, offset: off, size });
    }
    const def: CStructDef = {
      name: d.name,
      isUnion: d.isUnion,
      isC: d.isC,
      fields: laidOut,
      size: alignUp(Math.max(maxEnd, 1), maxAl),
      align: maxAl,
    };
    cStructs.set(d.name, def);
    if (d.isUnion) unionDefs.set(d.name, def);
  }

  if (unionDefs.size === 0) {
    return {
      ok: false,
      error: "Design A requires a `struct(union)` declaration, none found",
      staticDefects,
    };
  }

  // Identify outer structs embedding a union field
  for (const d of declBlocks) {
    if (d.isUnion) continue;
    const uf = d.fields.find((f) => unionDefs.has(f.type));
    if (uf) {
      const tagField = d.fields.find((f) => f.name === "tag" || f.name === "kind");
      if (tagField && (tagField.type === "i64" || tagField.type === "i32" || tagField.type === "u32")) {
        if (!d.isC) {
          staticDefects.push(`RAW_INT_TAG:${d.name}.${tagField.name}:${tagField.type}`);
        }
      }
      outerWithUnion.set(d.name, {
        name: d.name,
        isC: d.isC || unionDefs.get(uf.type)!.isC,
        fields: d.fields.map((f) => ({ ...f, isUnionField: f.name === uf.name })),
        unionFieldName: uf.name,
        unionTypeName: uf.type,
      });
    }
  }

  // Static audit: check for missing tag initialization on non-C outer structs
  const fnRe = /^fn\s+([A-Za-z_]\w*)/;
  let curFn = "";
  let fnBodyLines: string[] = [];
  const flushFnAudit = () => {
    if (!curFn) return;
    const body = fnBodyLines.join("\n");
    for (const [sname, odef] of outerWithUnion.entries()) {
      if (odef.isC) continue;
      const allocRe = new RegExp(`([A-Za-z_]\\w*)\\s*=\\s*alloc\\s+${sname}\\b`, "g");
      let m: RegExpExecArray | null;
      while ((m = allocRe.exec(body)) !== null) {
        const vname = m[1];
        if (!new RegExp(`\\b${vname}\\.tag\\s*=`).test(body)) {
          staticDefects.push(`MISSING_TAG_INIT:${curFn}:${vname}:${sname}`);
        }
      }
    }
  };
  for (const l of lines) {
    const c = stripLineComment(l).trim();
    const fm = c.match(fnRe);
    if (fm) {
      flushFnAudit();
      curFn = fm[1];
      fnBodyLines = [l];
    } else if (curFn) {
      fnBodyLines.push(l);
    }
  }
  flushFnAudit();

  // Determine whether we are lowering C-ABI byte-overlay mode (T6) or slot-union mode (T1-T5)
  const cOverlayOuters = new Set<string>();
  for (const [name, o] of outerWithUnion.entries()) {
    if (o.isC) cOverlayOuters.add(name);
  }

  // Collect all custom cast helper types needed
  const helperTypes = new Set<string>();
  for (const u of unionDefs.values()) {
    for (const f of u.fields) {
      if (f.type !== "i64" && !f.type.startsWith("[")) {
        helperTypes.add(f.type);
      }
    }
  }

  // Rebuild source lines replacing union declarations & outer struct declarations
  const skipLine = new Set<number>();
  const replaceAt = new Map<number, string>();
  for (const d of declBlocks) {
    if (d.isUnion) {
      for (let k = d.startLine; k <= d.endLine; k++) skipLine.add(k);
      // Emit a dummy 1-field struct only if user allocates the union standalone
      replaceAt.set(d.startLine, `struct ${d.name} (__u0: i64)`);
    } else if (outerWithUnion.has(d.name)) {
      const o = outerWithUnion.get(d.name)!;
      for (let k = d.startLine; k <= d.endLine; k++) skipLine.add(k);
      if (o.isC) {
        // C-ABI overlay struct: backed by a raw `bytes` handle of exact `sizeof`!
        replaceAt.set(d.startLine, `struct ${d.name} (__raw: bytes)`);
      } else {
        const regularFields = o.fields
          .filter((f) => !f.isUnionField)
          .map((f) => `  ${f.name}: ${f.type}`);
        regularFields.push(`  __u0: i64`);
        replaceAt.set(d.startLine, `struct ${d.name}\n${regularFields.join("\n")}\nend`);
      }
    }
  }

  for (let i = 0; i < lines.length; i++) {
    if (replaceAt.has(i)) keptLines.push(replaceAt.get(i)!);
    else if (!skipLine.has(i)) keptLines.push(lines[i]);
  }

  let out = keptLines.join("\n");

  // Helper generators
  const helpers: string[] = [
    `fn __a_to_i64 (x) -> i64 effects(pure)\n  return x\nend`,
  ];
  for (const ty of helperTypes) {
    if (cStructs.has(ty) && cStructs.get(ty)!.isC && cOverlayOuters.size > 0) continue;
    if (ty === "u64" || ty === "u32" || ty === "i32" || ty === "u16" || ty === "i16" || ty === "u8" || ty === "i8") continue;
    const s = sanitizeTypeIdent(ty);
    helpers.push(`fn __a_as_${s} (x) -> ${ty} effects(pure)\n  return x\nend`);
  }
  for (const cname of cOverlayOuters) {
    const def = cStructs.get(cname)!;
    helpers.push(
      `fn __a_alloc_${cname} () -> ${cname} effects(read,write,alloc)\n` +
        `  __b = bytes_new ${def.size}\n` +
        `  for __i in 0..${def.size}; bytes_push_u8 __b 0; end\n` +
        `  __s = alloc ${cname}\n` +
        `  __s.__raw = __b\n` +
        `  return __s\n` +
        `end`,
    );
  }

  // Rewrite C-ABI overlay accesses (T6)
  for (const cname of cOverlayOuters) {
    const def = cStructs.get(cname)!;
    const o = outerWithUnion.get(cname)!;
    const udef = unionDefs.get(o.unionTypeName)!;
    const uFieldOff = def.fields.find((f) => f.name === o.unionFieldName)!.offset;

    // alloc Desc -> __a_alloc_Desc()
    out = out.replace(new RegExp(`\\balloc\\s+${cname}\\b`, "g"), `__a_alloc_${cname}()`);

    // Build flat path map for every leaf access on an instance variable of `cname`
    // Identify variables of type `cname` (params and alloc vars)
    const varsOfC = new Set<string>();
    for (const m of out.matchAll(new RegExp(`\\b([A-Za-z_]\\w*)\\s*:\\s*${cname}\\b`, "g"))) {
      varsOfC.add(m[1]);
    }
    for (const m of out.matchAll(new RegExp(`\\b([A-Za-z_]\\w*)\\s*=\\s*__a_alloc_${cname}\\(\\)`, "g"))) {
      varsOfC.add(m[1]);
    }

    const rwFor = (ty: string): { read: string; write: string } => {
      if (ty === "u8" || ty === "i8") return { read: "ptr_read_u8", write: "ptr_write_u8" };
      if (ty === "u16" || ty === "i16") return { read: "ptr_read_u16", write: "ptr_write_u16" };
      if (ty === "u32") return { read: "ptr_read_u32", write: "ptr_write_u32" };
      if (ty === "i32") return { read: "ptr_read_i32", write: "ptr_write_i32" };
      return { read: "ptr_read_i64", write: "ptr_write_i64" };
    };

    const accessPaths: { path: string; off: number; type: string; isByteArr?: boolean }[] = [];
    for (const f of def.fields) {
      if (f.name === o.unionFieldName) {
        for (const uf of udef.fields) {
          const arrM = uf.type.match(/^\[u8\s*;\s*\d+\]$/);
          if (arrM) {
            accessPaths.push({
              path: `${o.unionFieldName}\\.${uf.name}`,
              off: uFieldOff + uf.offset,
              type: "u8",
              isByteArr: true,
            });
          } else if (cStructs.has(uf.type)) {
            const sub = cStructs.get(uf.type)!;
            for (const sf of sub.fields) {
              accessPaths.push({
                path: `${o.unionFieldName}\\.${uf.name}\\.${sf.name}`,
                off: uFieldOff + uf.offset + sf.offset,
                type: sf.type,
              });
            }
          } else {
            accessPaths.push({
              path: `${o.unionFieldName}\\.${uf.name}`,
              off: uFieldOff + uf.offset,
              type: uf.type,
            });
          }
        }
      } else {
        accessPaths.push({ path: f.name, off: f.offset, type: f.type });
      }
    }
    // Sort longest paths first so nested paths rewrite before prefixes
    accessPaths.sort((a, b) => b.path.length - a.path.length);

    for (const v of varsOfC) {
      for (const ap of accessPaths) {
        if (ap.isByteArr) {
          // write: v.payload.b[idx] = rhs
          out = out.replace(
            new RegExp(`\\b${v}\\.${ap.path}\\[([^\\]]+)\\]\\s*=\\s*([^\\n;]+)`, "g"),
            `ptr_write_u8(bytes_ptr(${v}.__raw), ${ap.off} + ($1), $2)`,
          );
          // read: v.payload.b[idx]
          out = out.replace(
            new RegExp(`\\b${v}\\.${ap.path}\\[([^\\]]+)\\]`, "g"),
            `ptr_read_u8(bytes_ptr(${v}.__raw), ${ap.off} + ($1))`,
          );
        } else {
          const { read, write } = rwFor(ap.type);
          // write: v.path = rhs (avoid ==)
          out = out.replace(
            new RegExp(`\\b${v}\\.${ap.path}\\s*=(?!=)\\s*([^\\n;]+)`, "g"),
            `${write}(bytes_ptr(${v}.__raw), ${ap.off}, $1)`,
          );
          // read: v.path
          out = out.replace(
            new RegExp(`\\b${v}\\.${ap.path}\\b`, "g"),
            `${read}(bytes_ptr(${v}.__raw), ${ap.off})`,
          );
        }
      }
    }
  }

  // Rewrite non-C tagged-union accesses (T1-T5)
  for (const [sname, o] of outerWithUnion.entries()) {
    if (o.isC) continue;
    const udef = unionDefs.get(o.unionTypeName)!;
    const ufName = o.unionFieldName;

    // Collect all field names in union
    for (const uf of udef.fields) {
      const fty = uf.type;
      const needsCast = fty !== "i64" && fty !== "u64" && fty !== "i32" && fty !== "u32";
      // 1. Nested field access read/write through handle field: `v.data.pair.k`
      //    Rewrite `v.data.<uf>.<subf>` -> `(__a_as_<fty>(v.__u0)).<subf>`
      //    Wait: UltraLang `fmt "{x.data.pair.k}"` can't call a fn inside `{...}` easily;
      //    let's handle both `{v.data.<uf>}` inside fmt AND normal expressions!
      // Write directly to union slot: `v.data.<uf> = rhs` (not `==`)
      out = out.replace(
        new RegExp(`([A-Za-z_]\\w*)\\.${ufName}\\.${uf.name}\\s*=(?!=)\\s*([^\\n;]+)`, "g"),
        needsCast ? `$1.__u0 = __a_to_i64($2)` : `$1.__u0 = $2`,
      );
      // Read inside fmt `{v.data.<uf>.<subf>}` or `{v.data.<uf>}` -> extract temp before line!
      // General expression read of nested field: `v.data.<uf>.<subf>`
      if (needsCast) {
        const castFn = `__a_as_${sanitizeTypeIdent(fty)}`;
        // Handle `fmt "...{v.data.uf.sub}..."` by hoisting temp var before the line!
        const outLines = out.split("\n");
        let tmpId = 0;
        const rewrittenLines: string[] = [];
        for (const ln of outLines) {
          let curLn = ln;
          const indent = curLn.match(/^(\s*)/)?.[1] ?? "";
          const preLines: string[] = [];
          // Match `ident.ufName.uf.name` optionally followed by `.sub`
          const nestedRe = new RegExp(`\\b([A-Za-z_]\\w*)\\.${ufName}\\.${uf.name}\\.([A-Za-z_]\\w*)\\b`, "g");
          curLn = curLn.replace(nestedRe, (_all, vr, sub) => {
            const t = `__au_${uf.name}_${tmpId++}`;
            const t2 = `__av_${sub}_${tmpId++}`;
            preLines.push(`${indent}${t}: ${fty} = ${castFn}(${vr}.__u0)`);
            preLines.push(`${indent}${t2} = ${t}.${sub}`);
            return t2;
          });
          // Match remaining `ident.ufName.uf.name` (e.g. `x.data.s`, `x.data.s.len` already handled above, or `fmt "{x.data.s}"`)
          const plainRe = new RegExp(`\\b([A-Za-z_]\\w*)\\.${ufName}\\.${uf.name}\\b`, "g");
          curLn = curLn.replace(plainRe, (_all, vr) => {
            const t = `__au_${uf.name}_${tmpId++}`;
            preLines.push(`${indent}${t}: ${fty} = ${castFn}(${vr}.__u0)`);
            return t;
          });
          // If line is an arm like `    Str => return ...`, hoisting BEFORE the arm breaks `match` syntax!
          // Move hoisted lines INSIDE the arm body when the line has `=>`!
          if (preLines.length > 0 && curLn.includes("=>")) {
            const arrowIdx = curLn.indexOf("=>");
            const lhs = curLn.slice(0, arrowIdx + 2);
            const rhs = curLn.slice(arrowIdx + 2).trim();
            const armIndent = indent + "  ";
            rewrittenLines.push(lhs);
            for (const pl of preLines) rewrittenLines.push(armIndent + pl.trim());
            rewrittenLines.push(armIndent + rhs);
          } else {
            for (const pl of preLines) rewrittenLines.push(pl);
            rewrittenLines.push(curLn);
          }
        }
        out = rewrittenLines.join("\n");
      } else {
        out = out.replace(
          new RegExp(`\\b([A-Za-z_]\\w*)\\.${ufName}\\.${uf.name}\\b`, "g"),
          `$1.__u0`,
        );
      }
    }
  }

  return {
    ok: true,
    lowered: helpers.join("\n\n") + "\n\n" + out,
    staticDefects,
  };
}

// ============================================================================
// DESIGN B: Rust-Style Payload Enum Checker (Exhaustive!) & Lowerer
// ============================================================================

interface VariantDef {
  name: string;
  tagVal: number;
  params: { name: string; type: string }[];
}

interface PayloadEnumDef {
  name: string;
  variants: VariantDef[];
  byName: Map<string, VariantDef>;
  maxArity: number;
}

export function checkAndLowerDesignB(source: string): {
  ok: boolean;
  error?: string;
  exhaustivenessError?: boolean;
  arityError?: boolean;
  lowered?: string;
  staticDefects: string[];
} {
  const staticDefects: string[] = [];
  const lines = source.split("\n");
  const enums = new Map<string, PayloadEnumDef>();

  // Pass 1: parse payload enum declarations
  // Supports:
  //   enum Name\n  V1\n  V2(a: T, b: U)\nend
  //   enum Name (V1, V2(a: T), ...)
  //   enum Name { V1, V2(a: T), ... }
  const skipLine = new Set<number>();
  const replaceAt = new Map<number, string>();

  const parseVariantSpec = (spec: string, idx: number): VariantDef | string => {
    const clean = stripLineComment(spec).trim().replace(/,$/, "").trim();
    if (!clean) return "";
    const m = clean.match(/^([A-Za-z_]\w*)(?:\s*\((.*)\))?\s*$/);
    if (!m) return `invalid enum variant syntax: '${clean}'`;
    const vname = m[1];
    const params: { name: string; type: string }[] = [];
    if (m[2] !== undefined && m[2].trim() !== "") {
      const parts = splitTopLevel(m[2], ",");
      for (let pi = 0; pi < parts.length; pi++) {
        const pm = parts[pi].match(/^([A-Za-z_]\w*)\s*:\s*(.+)$/);
        if (pm) {
          params.push({ name: pm[1], type: pm[2].trim() });
        } else {
          // Tuple-style payload `Int(i64)` also supported!
          params.push({ name: `_p${pi}`, type: parts[pi].trim() });
        }
      }
    }
    return { name: vname, tagVal: idx, params };
  };

  for (let i = 0; i < lines.length; i++) {
    const code = stripLineComment(lines[i]).trim();
    const mSingle = code.match(/^enum\s+([A-Za-z_]\w*)\s*[\(\{](.*)[\)\}]\s*$/);
    if (mSingle) {
      const ename = mSingle[1];
      const rawVars = splitTopLevel(mSingle[2], ",");
      const variants: VariantDef[] = [];
      let hasPayload = false;
      for (const rv of rawVars) {
        const p = parseVariantSpec(rv, variants.length);
        if (typeof p === "string") {
          if (p) return { ok: false, error: p, staticDefects };
          continue;
        }
        if (p.params.length > 0) hasPayload = true;
        variants.push(p);
      }
      if (hasPayload) {
        const byName = new Map(variants.map((v) => [v.name, v]));
        const maxArity = Math.max(0, ...variants.map((v) => v.params.length));
        enums.set(ename, { name: ename, variants, byName, maxArity });
        skipLine.add(i);
        replaceAt.set(i, emitPayloadEnumDecls(enums.get(ename)!));
      }
      continue;
    }
    // Multiline `enum Name` ... `end` (or `enum Name (` ... `)` / `enum Name {` ... `}`)
    const mMulti = code.match(/^enum\s+([A-Za-z_]\w*)\s*([\(\{])?\s*$/);
    if (mMulti) {
      const ename = mMulti[1];
      const closer = mMulti[2] === "(" ? ")" : mMulti[2] === "{" ? "}" : "end";
      const variants: VariantDef[] = [];
      let hasPayload = false;
      let j = i + 1;
      while (j < lines.length && stripLineComment(lines[j]).trim() !== closer) {
        const lineClean = stripLineComment(lines[j]).trim();
        if (lineClean) {
          for (const piece of splitTopLevel(lineClean, ",")) {
            const p = parseVariantSpec(piece, variants.length);
            if (typeof p === "string") {
              if (p) return { ok: false, error: p, staticDefects };
              continue;
            }
            if (p.params.length > 0) hasPayload = true;
            variants.push(p);
          }
        }
        j++;
      }
      if (j >= lines.length) {
        return { ok: false, error: `unterminated enum ${ename}`, staticDefects };
      }
      if (hasPayload) {
        const byName = new Map(variants.map((v) => [v.name, v]));
        const maxArity = Math.max(0, ...variants.map((v) => v.params.length));
        enums.set(ename, { name: ename, variants, byName, maxArity });
        for (let k = i; k <= j; k++) skipLine.add(k);
        replaceAt.set(i, emitPayloadEnumDecls(enums.get(ename)!));
      }
      i = j;
    }
  }

  // If there are NO payload enums (e.g. T6_c_overlay fallback in Design B), pass directly to ultrac!
  if (enums.size === 0) {
    return { ok: true, lowered: source, staticDefects };
  }

  // Collect helper cast types
  const castTypes = new Set<string>();
  for (const e of enums.values()) {
    for (const v of e.variants) {
      for (const p of v.params) {
        if (p.type !== "i64") castTypes.add(p.type);
      }
    }
  }
  const helpers: string[] = [
    `fn __b_to_i64 (x) -> i64 effects(pure)\n  return x\nend`,
  ];
  for (const ty of castTypes) {
    const s = sanitizeTypeIdent(ty);
    helpers.push(`fn __b_as_${s} (x) -> ${ty} effects(pure)\n  return x\nend`);
  }

  // Build enum constructors
  const ctors: string[] = [];
  for (const e of enums.values()) {
    for (const v of e.variants) {
      const pSig = v.params.map((p, idx) => `p${idx}: ${p.type}`).join(", ");
      const assigns = v.params
        .map((p, idx) =>
          p.type === "i64"
            ? `  __v.__p${idx} = p${idx}`
            : `  __v.__p${idx} = __b_to_i64(p${idx})`,
        )
        .join("\n");
      ctors.push(
        `fn __bctor_${e.name}_${v.name} (${pSig}) -> ${e.name} effects(read,write,alloc)\n` +
          `  __v = alloc ${e.name}\n` +
          `  __v.tag = __BTag_${e.name}.${v.name}\n` +
          (assigns ? assigns + "\n" : "") +
          `  return __v\n` +
          `end`,
      );
    }
  }

  // Reconstruct source lines without payload enum defs
  const bodyLines: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    if (replaceAt.has(i)) bodyLines.push(replaceAt.get(i)!);
    else if (!skipLine.has(i)) bodyLines.push(lines[i]);
  }
  let code = bodyLines.join("\n");

  // Track variable types from fn signatures (`x: EnumName`) so we know which `match` targets a payload enum
  const varEnumType = new Map<string, string>();
  for (const e of enums.keys()) {
    for (const m of code.matchAll(new RegExp(`\\b([A-Za-z_]\\w*)\\s*:\\s*${e}\\b`, "g"))) {
      varEnumType.set(m[1], e);
    }
  }

  // Pass 2: Validate & rewrite `match` blocks on payload enums!
  // We do a structured line-by-line scan tracking nested `if`/`while`/`for`/`match` -> `end`.
  const codeLines = code.split("\n");
  const outLines: string[] = [];
  let matchCounter = 0;

  for (let i = 0; i < codeLines.length; i++) {
    const raw = codeLines[i];
    const trimmed = stripLineComment(raw).trim();
    const indent = raw.match(/^(\s*)/)?.[1] ?? "";
    // Match `match <expr> [:]` or `lhs = match <expr> [:]` or `return match <expr> [:]`
    const mm = trimmed.match(/^(?:(return\s+|[A-Za-z_]\w*\s*=\s*))?match\s+(.+?)\s*:?\s*$/);
    if (!mm) {
      outLines.push(raw);
      continue;
    }
    const prefix = mm[1] ?? "";
    const scrut = mm[2].trim();

    // Find matching `end` for this match block
    let depth = 1;
    let endIdx = -1;
    for (let j = i + 1; j < codeLines.length; j++) {
      const t = stripLineComment(codeLines[j]).trim();
      if (/^(if|while|for|match)\b/.test(t) && !/\bend\s*$/.test(t) && !/\bthen\b/.test(t)) {
        depth++;
      } else if (/^end\b/.test(t)) {
        depth--;
        if (depth === 0) {
          endIdx = j;
          break;
        }
      }
    }
    if (endIdx < 0) {
      return { ok: false, error: `unterminated match block at line ${i + 1}`, staticDefects };
    }

    // Determine if this `match` targets one of our payload enums
    let targetEnum: PayloadEnumDef | undefined;
    if (varEnumType.has(scrut)) {
      targetEnum = enums.get(varEnumType.get(scrut)!);
    }
    if (!targetEnum) {
      // Infer from first arm variant name
      for (let j = i + 1; j < endIdx; j++) {
        const at = stripLineComment(codeLines[j]).trim();
        const am = at.match(/^(?:([A-Za-z_]\w*)\.)?([A-Za-z_]\w*)\s*(?:\([^)]*\))?\s*=>/);
        if (am) {
          if (am[1] && enums.has(am[1])) {
            targetEnum = enums.get(am[1]);
            break;
          }
          for (const e of enums.values()) {
            if (e.byName.has(am[2])) {
              targetEnum = e;
              break;
            }
          }
          if (targetEnum) break;
        }
      }
    }

    if (!targetEnum) {
      // Not a payload enum match — keep untouched
      outLines.push(raw);
      continue;
    }

    // Parse arms inside [i+1 .. endIdx-1]
    interface Arm {
      armIndent: string;
      patterns: { variant: string; bindings: string[] }[];
      isWildcard: boolean;
      inlineRhs: string;
      bodyLines: string[];
    }
    const arms: Arm[] = [];
    let nestedDepth = 0;
    for (let j = i + 1; j < endIdx; j++) {
      const ln = codeLines[j];
      const t = stripLineComment(ln).trim();
      if (!t) continue;
      if (nestedDepth === 0 && t.includes("=>")) {
        const arrowIdx = t.indexOf("=>");
        const patStr = t.slice(0, arrowIdx).trim();
        const rhsStr = t.slice(arrowIdx + 2).trim();
        const armIndent = ln.match(/^(\s*)/)?.[1] ?? indent + "  ";
        if (patStr === "_") {
          arms.push({ armIndent, patterns: [], isWildcard: true, inlineRhs: rhsStr, bodyLines: [] });
        } else {
          const alts = splitTopLevel(patStr, "|");
          const patterns: { variant: string; bindings: string[] }[] = [];
          for (const alt of alts) {
            const pm = alt.match(/^(?:([A-Za-z_]\w*)\.)?([A-Za-z_]\w*)(?:\s*\((.*)\))?\s*$/);
            if (!pm) {
              return { ok: false, error: `invalid pattern '${alt}' in match on ${targetEnum.name}`, staticDefects };
            }
            if (pm[1] && pm[1] !== targetEnum.name) {
              return {
                ok: false,
                error: `pattern enum mismatch: expected ${targetEnum.name}, got ${pm[1]}`,
                staticDefects,
              };
            }
            const vname = pm[2];
            const vdef = targetEnum.byName.get(vname);
            if (!vdef) {
              return {
                ok: false,
                error: `unknown variant '${vname}' for enum ${targetEnum.name}`,
                staticDefects,
              };
            }
            const bindings =
              pm[3] !== undefined && pm[3].trim() !== ""
                ? splitTopLevel(pm[3], ",").map((b) => b.trim())
                : [];
            if (bindings.length !== vdef.params.length) {
              return {
                ok: false,
                arityError: true,
                error: `pattern arity mismatch on ${targetEnum.name}.${vname}: expected ${vdef.params.length} payload binding(s), got ${bindings.length}`,
                staticDefects,
              };
            }
            patterns.push({ variant: vname, bindings });
          }
          arms.push({ armIndent, patterns, isWildcard: false, inlineRhs: rhsStr, bodyLines: [] });
        }
        if (rhsStr && /^(if|while|for|match)\b/.test(rhsStr) && !/\bend\s*$/.test(rhsStr) && !/\bthen\b/.test(rhsStr)) {
          nestedDepth++;
        }
      } else {
        if (arms.length === 0) {
          return { ok: false, error: `unexpected statement inside match before first arm: '${t}'`, staticDefects };
        }
        arms[arms.length - 1].bodyLines.push(ln);
        if (/^(if|while|for|match)\b/.test(t) && !/\bend\s*$/.test(t) && !/\bthen\b/.test(t)) {
          nestedDepth++;
        } else if (/^end\b/.test(t)) {
          nestedDepth = Math.max(0, nestedDepth - 1);
        }
      }
    }

    // Strict exhaustiveness & duplicate-arm verification!
    const covered = new Set<string>();
    let hasWildcard = false;
    for (const arm of arms) {
      if (arm.isWildcard) {
        hasWildcard = true;
      } else {
        for (const p of arm.patterns) {
          if (covered.has(p.variant)) {
            return {
              ok: false,
              error: `duplicate match arm for ${targetEnum.name}.${p.variant}`,
              staticDefects,
            };
          }
          covered.add(p.variant);
        }
      }
    }
    if (!hasWildcard) {
      const missing = targetEnum.variants.filter((v) => !covered.has(v.name)).map((v) => v.name);
      if (missing.length > 0) {
        return {
          ok: false,
          exhaustivenessError: true,
          error: `non-exhaustive match on enum ${targetEnum.name}: missing variant(s): ${missing.join(", ")}`,
          staticDefects,
        };
      }
    }

    // Emit lowered match on `__ms.tag` with typed payload destructuring!
    const msVar = `__ms_${matchCounter++}`;
    outLines.push(`${indent}${msVar}: ${targetEnum.name} = ${scrut}`);
    const isExprMatch = prefix.trim() !== "" && !prefix.trim().startsWith("return");
    const isRetMatch = prefix.trim().startsWith("return");
    const exprResVar = isExprMatch ? prefix.replace(/\s*=\s*$/, "").trim() : "";

    outLines.push(`${indent}match ${msVar}.tag`);
    for (const arm of arms) {
      if (arm.isWildcard) {
        const uncovered = targetEnum.variants.filter((v) => !covered.has(v.name));
        if (uncovered.length === 0) continue;
        const patTags = uncovered.map((v) => v.name).join(" | ");
        outLines.push(`${arm.armIndent}${patTags} =>`);
        const bInd = arm.armIndent + "  ";
        if (arm.inlineRhs) {
          if (isRetMatch && !arm.inlineRhs.startsWith("return ") && !arm.inlineRhs.startsWith("ret ")) {
            outLines.push(`${bInd}return ${arm.inlineRhs}`);
          } else if (isExprMatch) {
            outLines.push(`${bInd}${exprResVar} = ${arm.inlineRhs}`);
          } else {
            outLines.push(`${bInd}${arm.inlineRhs}`);
          }
        }
        for (const bl of arm.bodyLines) outLines.push(bl);
      } else {
        for (const p of arm.patterns) {
          const vdef = targetEnum.byName.get(p.variant)!;
          outLines.push(`${arm.armIndent}${p.variant} =>`);
          const bInd = arm.armIndent + "  ";
          for (let bi = 0; bi < p.bindings.length; bi++) {
            const bname = p.bindings[bi];
            if (bname === "_") continue;
            const pty = vdef.params[bi].type;
            if (pty === "i64") {
              outLines.push(`${bInd}${bname} = ${msVar}.__p${bi}`);
            } else {
              outLines.push(`${bInd}${bname}: ${pty} = __b_as_${sanitizeTypeIdent(pty)}(${msVar}.__p${bi})`);
            }
          }
          if (arm.inlineRhs) {
            if (isRetMatch && !arm.inlineRhs.startsWith("return ") && !arm.inlineRhs.startsWith("ret ")) {
              outLines.push(`${bInd}return ${arm.inlineRhs}`);
            } else if (isExprMatch) {
              outLines.push(`${bInd}${exprResVar} = ${arm.inlineRhs}`);
            } else {
              outLines.push(`${bInd}${arm.inlineRhs}`);
            }
          }
          for (const bl of arm.bodyLines) outLines.push(bl);
        }
      }
    }
    outLines.push(`${indent}end`);
    i = endIdx;
  }

  let loweredBody = outLines.join("\n");

  // Pass 3: Validate & rewrite constructors `Enum.Variant(...)` and unit `Enum.Unit`!
  // Scan left-to-right so nested calls like `Expr.Add(Expr.Lit(1), Expr.Lit(2))` work cleanly!
  const enumNames = [...enums.keys()].sort((a, b) => b.length - a.length);
  const ctorPattern = new RegExp(`\\b(${enumNames.join("|")})\\.([A-Za-z_]\\w*)\\b`, "g");

  let changed = true;
  let guard = 0;
  while (changed && guard++ < 50) {
    changed = false;
    ctorPattern.lastIndex = 0;
    const m = ctorPattern.exec(loweredBody);
    if (!m) break;
    const ename = m[1];
    const vname = m[2];
    const edef = enums.get(ename)!;
    const vdef = edef.byName.get(vname);
    if (!vdef) {
      return {
        ok: false,
        error: `unknown variant '${vname}' on enum ${ename}`,
        staticDefects,
      };
    }
    const startPos = m.index;
    const afterName = startPos + m[0].length;
    // Check if followed by `(`
    let ws = afterName;
    while (ws < loweredBody.length && loweredBody[ws] === " ") ws++;
    if (loweredBody[ws] === "(") {
      const closeIdx = findMatchingParen(loweredBody, ws);
      if (closeIdx < 0) {
        return { ok: false, error: `unclosed '(' in constructor ${ename}.${vname}`, staticDefects };
      }
      const rawArgs = loweredBody.slice(ws + 1, closeIdx).trim();
      const args = rawArgs === "" ? [] : splitTopLevel(rawArgs, ",");
      if (args.length !== vdef.params.length) {
        return {
          ok: false,
          arityError: true,
          error: `constructor arity mismatch on ${ename}.${vname}: expected ${vdef.params.length} arg(s), got ${args.length}`,
          staticDefects,
        };
      }
      const repl = `__bctor_${ename}_${vname}(${args.join(", ")})`;
      loweredBody = loweredBody.slice(0, startPos) + repl + loweredBody.slice(closeIdx + 1);
      changed = true;
    } else {
      if (vdef.params.length !== 0) {
        return {
          ok: false,
          arityError: true,
          error: `constructor ${ename}.${vname} requires ${vdef.params.length} payload argument(s)`,
          staticDefects,
        };
      }
      const repl = `__bctor_${ename}_${vname}()`;
      loweredBody = loweredBody.slice(0, startPos) + repl + loweredBody.slice(afterName);
      changed = true;
    }
  }

  return {
    ok: true,
    lowered: helpers.join("\n\n") + "\n\n" + loweredBody + "\n\n" + ctors.join("\n\n"),
    staticDefects,
  };
}

function emitPayloadEnumDecls(e: PayloadEnumDef): string {
  const tags = e.variants.map((v) => `${v.name} = ${v.tagVal}`).join(", ");
  const slots = Array.from({ length: e.maxArity }, (_, idx) => `  __p${idx}: i64`).join("\n");
  return (
    `enum __BTag_${e.name} { ${tags} }\n` +
    `struct ${e.name}\n` +
    `  tag: __BTag_${e.name}\n` +
    (slots ? slots + "\n" : "") +
    `end`
  );
}

// ============================================================================
// End-to-End Verifier: Check + Lower + Compile & Run with Real `ultrac`
// ============================================================================

export function verifyCandidate(
  design: Design,
  candidateCode: string,
  testHarness: string,
  ultracBin: string,
  libDir: string,
): VerifyResult {
  let lowered = candidateCode;
  let staticDefects: string[] = [];

  if (design === "A") {
    const res = checkAndLowerDesignA(candidateCode);
    staticDefects = res.staticDefects;
    if (!res.ok) {
      return {
        design,
        compileOk: false,
        testOk: false,
        stage: "frontend-check",
        error: res.error,
        staticDefects,
      };
    }
    lowered = res.lowered!;
  } else if (design === "B") {
    const res = checkAndLowerDesignB(candidateCode);
    staticDefects = res.staticDefects;
    if (!res.ok) {
      return {
        design,
        compileOk: false,
        testOk: false,
        stage: "frontend-check",
        error: res.error,
        exhaustivenessError: res.exhaustivenessError,
        arityError: res.arityError,
        staticDefects,
      };
    }
    lowered = res.lowered!;
  }

  // Write lowered code + test harness and run real `ultrac test --native`!
  const dir = mkdtempSync(join(tmpdir(), "ultra-sum-eval-"));
  const srcPath = join(dir, "cand.ultra");
  const fullSrc = `${lowered}\n\n${testHarness}\n`;
  writeFileSync(srcPath, fullSrc, "utf8");

  try {
    // First compile-check without tests to cleanly distinguish compile errors vs test assertion failures
    const checkOnlyPath = join(dir, "cand_only.ultra");
    writeFileSync(checkOnlyPath, lowered + "\n", "utf8");
    try {
      execFileSync(ultracBin, ["check", checkOnlyPath, "--lib-dir", libDir], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
        timeout: 15_000,
      });
    } catch (e: any) {
      const msg = (e.stderr || e.stdout || e.message || "").toString().trim();
      const exhaust = /non-exhaustive|missing variant/i.test(msg);
      return {
        design,
        compileOk: false,
        testOk: false,
        stage: "ultrac-compile",
        error: msg.slice(0, 600),
        exhaustivenessError: exhaust,
        staticDefects,
        loweredSource: lowered,
      };
    }

    // Now run full native test!
    try {
      execFileSync(ultracBin, ["test", "--native", srcPath, "--lib-dir", libDir], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
        timeout: 20_000,
      });
      return {
        design,
        compileOk: true,
        testOk: true,
        stage: "pass",
        staticDefects,
        loweredSource: lowered,
      };
    } catch (e: any) {
      const msg = (e.stderr || e.stdout || e.message || "").toString().trim();
      const isCompileErr = /parse error|type error|unknown |effect |non-exhaustive|compile error/i.test(msg);
      return {
        design,
        compileOk: !isCompileErr,
        testOk: false,
        stage: isCompileErr ? "ultrac-compile" : "runtime-test",
        error: msg.slice(0, 600),
        exhaustivenessError: /non-exhaustive|missing variant/i.test(msg),
        staticDefects,
        loweredSource: lowered,
      };
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
