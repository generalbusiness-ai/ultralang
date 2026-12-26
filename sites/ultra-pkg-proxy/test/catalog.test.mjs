// Run after build.mjs --mode catalog. Test the exact prebuilt Worker with
// temporary R2 and KV stores. No network, Cloudflare account or origin needed.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { escapeModulePath } from "../src/encoding.mjs";

function loadMiniflare() {
  for (const tool of ["local", "cf", "wrangler"]) {
    try {
      const source = tool === "local" ? import.meta.url
        : fs.realpathSync(execFileSync("which", [tool], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim());
      const mf = createRequire(source)("miniflare");
      if (mf.convertV4MiniflareOptions) return mf;
    } catch { /* Try the next local distribution. */ }
  }
  throw new Error("Install Miniflare or put the Workers CLI on PATH.");
}

const base = new URL("../.cloudflare/output/v1/workers/default/", import.meta.url);
const read = (file) => fs.readFileSync(new URL(file, base));
const config = JSON.parse(read("worker.config.json"));
const v1 = JSON.parse(read("../../config.json"));
const v0 = JSON.parse(read("../../../v0/config.json"));
assert.equal(v1.buildContext.mode, "catalog");
assert.ok(v1.settings.accountId);
assert.deepEqual(v0, { accountId: v1.settings.accountId, buildContext: v1.buildContext });
for (const part of ["worker.config.json", "bundle/index.mjs", "bundle/catalog.wasm"]) {
  assert.deepEqual(read(part), read("../../../v0/workers/default/" + part));
}
assert.equal(config.name, "ultra-pkg-catalog");
assert.deepEqual(config.triggers, [{ type: "fetch", pattern: "ultra.leostera.dev/pkg/catalog", zone: "leostera.dev" }]);
assert.deepEqual(Object.keys(config.env).sort(), ["DENYLIST", "PKG_CACHE"]);
const wasm = read("bundle/catalog.wasm");
assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(wasm)), []);

const { Miniflare, convertV4MiniflareOptions } = loadMiniflare();
const temp = fs.mkdtempSync(path.join(os.tmpdir(), "ultra-catalog-"));
const opts = convertV4MiniflareOptions({
  modules: [
    { type: "ESModule", path: "index.mjs", contents: read("bundle/index.mjs").toString() },
    { type: "CompiledWasm", path: "catalog.wasm", contents: wasm },
  ],
  compatibilityDate: config.compatibilityDate,
  cf: false, defaultPersistRoot: temp, r2Persist: false, kvPersist: false,
  r2Buckets: ["PKG_CACHE"], kvNamespaces: ["DENYLIST"],
  outboundService: () => { throw new Error("Unexpected origin fetch"); },
});
opts.resourceTmpPath = opts.resourcePersistencePath = opts.isolatedResourcePersistencePath = temp;
const mf = new Miniflare(opts);
const url = "https://ultra.leostera.dev/pkg/catalog";
const get = (cursor) => mf.dispatchFetch(url, cursor ? { headers: { "X-Ultra-Cursor": cursor } } : {});

try {
  const { PKG_CACHE: db, DENYLIST: denied } = await mf.getBindings();
  const response = await get();
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.deepEqual(await response.json(), { packages: [], next: null });
  assert.equal((await mf.dispatchFetch(url + "/foo")).status, 404);
  assert.equal((await mf.dispatchFetch(url.replace("catalog", "index"))).status, 404);
  assert.equal((await mf.dispatchFetch(url, { method: "POST" })).status, 405);
  assert.equal(await (await mf.dispatchFetch(url, { method: "HEAD" })).text(), "");
  assert.equal((await get("bad cursor")).status, 400);
  console.log("PASS isolated read-only endpoint, methods and empty catalog");

  let now = Date.UTC(2026, 11, 25);
  async function seed(name, version, fields, raw) {
    const escaped = escapeModulePath(name);
    const file = escaped.startsWith("ultralang/") ? escaped : "mod/" + escaped;
    const stamp = String(now).padStart(15, "0");
    const timestamp = new Date(now++).toISOString();
    const record = { path: name, version, timestamp, h1: "example" };
    await db.put(`index/${stamp}-${escaped}@${version}.json`, JSON.stringify(record));
    await db.put(`${file}/@v/${version}.ultra.json`,
      raw ?? JSON.stringify({ name, version, ...fields }), { customMetadata: { h1: record.h1 } });
    return timestamp;
  }

  // Eight generated manifests fill an entire page. None describe Ultra
  // packages, but an empty filtered page must still lead to the next one.
  for (let i = 0; i < 8; i++) {
    const stub = { name: "github.com/demo/unrelated", version: "v1.0." + i, requires: {} };
    await seed(stub.name, stub.version, {}, JSON.stringify(stub) + "\n");
  }
  const id = "github.com/Acme/Kit";
  const details = { ultra: ">=0.90", description: "UI • Kit", requires: { "ultralang/cf": "v0.90" }, targets: ["wasm"] };
  const timestamp = await seed(id, "v2.0.0", {
    ...details, version: "2.0.0", replace: { "ultralang/cf": "../private" }, include: ["lib.ultra"],
  });
  const first = await (await get()).json();
  assert.deepEqual(first.packages, []);
  assert.ok(first.next);
  const expected = { path: id, version: "v2.0.0", ...details, timestamp };
  assert.deepEqual(await (await get(first.next)).json(), { packages: [expected], next: null });
  console.log("PASS opaque R2 cursor across an empty page, canonical identity and public metadata");

  await seed("github.com/demo/bad", "v1.0.0", {}, "{");
  await seed("github.com/demo/mismatch", "v1.0.0", { name: id });
  await seed("github.com/demo/version", "v1.0.0", { version: "1.0.1" });
  await seed("github.com/demo/fake", "v1.0.0", {}, " ".repeat(65537));
  await seed(id, "v1.0.0", {});
  await denied.put(escapeModulePath(id) + "@v1.0.0", "hidden");
  const cfTime = await seed("ultralang/cf", "v0.90", { version: "0.90" });
  const cf = { path: "ultralang/cf", version: "v0.90", timestamp: cfTime, description: "", ultra: "", targets: ["all"], requires: {} };
  assert.deepEqual((await (await get(first.next)).json()).packages, [expected, cf]);
  await denied.put(id, "removed");
  assert.deepEqual((await (await get(first.next)).json()).packages, [cf]);
  console.log("PASS hidden versions, module takedown, invalid or oversized records and first-party manifests");
} finally {
  await mf.dispose();
  fs.rmSync(temp, { recursive: true, force: true });
}
