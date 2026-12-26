// Read-only I/O for the catalog. No origin fetch, ingestion, KV writes or
// background tasks. Using an exact route keeps package lookups on the proxy.
import core from "./catalog.wasm";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
// One list and up to two object reads + four denylist checks per entry.
const PAGE_SIZE = 8;

function response(request, body, status = 200) {
  return new Response(request.method === "HEAD" ? null : JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      "Vary": "X-Ultra-Cursor",
      ...(status === 405 ? { Allow: "GET, HEAD" } : {}),
    },
  });
}

// Never hold pointers into Wasm across awaits. Each request owns its runtime.
function parse(api, bytes, manifest) {
  const addr = Number(api.catalog_input(BigInt(bytes.byteLength)));
  if (!addr) return null;
  new Uint8Array(api.memory.buffer, addr, bytes.byteLength).set(bytes);
  const out = Number(api.catalog_run(manifest ? 1n : 0n));
  if (!out) return null;
  const data = new Uint8Array(api.memory.buffer, out, Number(api.catalog_size()));
  return JSON.parse(decoder.decode(data));
}

async function catalogEntry(api, env, key) {
  // index/<15-digit ingested-ms>-<escaped-module>@<version>.json
  const parts = /^index\/(\d{15})-([^@]+)@([^@/]+)\.json$/.exec(key);
  if (!parts) return null;
  const [, , escaped, version] = parts;
  const route = parse(api, encoder.encode(`/pkg/${escaped}/@v/${version}.ultra.json`), false);
  if (route?.kind !== "artifact" || route.ext !== "ultra.json" ||
      route.mod.escaped !== escaped || route.version !== version) return null;

  const path = route.mod.unescaped;
  for (const id of new Set([path, escaped])) {
    if ((await env.DENYLIST.get(id)) !== null ||
        (await env.DENYLIST.get(`${id}@${version}`)) !== null) return null;
  }

  const record = await env.PKG_CACHE.get(key);
  if (!record || record.size > 4096) return null;
  const text = await record.text();
  let entry;
  try { entry = JSON.parse(text); }
  catch { return null; }
  if (entry?.path !== path || entry.version !== version ||
      typeof entry.timestamp !== "string" || !Number.isFinite(Date.parse(entry.timestamp))) return null;

  const prefix = route.mod.kind === "third-party" ? `mod/${escaped}` : path;
  const manifest = await env.PKG_CACHE.get(`${prefix}/@v/${version}.ultra.json`);
  if (!manifest || manifest.size > 65536) return null;
  if (manifest.customMetadata?.h1 && manifest.customMetadata.h1 !== entry.h1) return null;
  const data = parse(api, new Uint8Array(await manifest.arrayBuffer()), true);
  if (!data || data.path !== path || (data.version !== version && `v${data.version}` !== version)) return null;
  return { ...data, version, timestamp: new Date(entry.timestamp).toISOString() };
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname !== "/pkg/catalog" || url.search) return response(request, { error: "Unknown endpoint" }, 404);
    if (!["GET", "HEAD"].includes(request.method)) return response(request, { error: "Method not allowed" }, 405);
    const cursor = request.headers.get("X-Ultra-Cursor");
    if (cursor !== null && !/^[!-~]{1,4096}$/.test(cursor)) return response(request, { error: "Invalid cursor" }, 400);

    try {
      const page = await env.PKG_CACHE.list({ prefix: "index/", limit: PAGE_SIZE, ...(cursor ? { cursor } : {}) });
      if (page.truncated && (!page.cursor || cursor === page.cursor)) throw new Error("No progress");
      const api = new WebAssembly.Instance(core, {}).exports;
      const rows = await Promise.all(page.objects.map(({ key }) => catalogEntry(api, env, key)));
      // A page can consist entirely of hidden records. Follow next even then.
      return response(request, { packages: rows.filter(Boolean), next: page.truncated ? page.cursor : null });
    } catch {
      return response(request, { error: "Package catalog unavailable" }, 503);
    }
  },
};
