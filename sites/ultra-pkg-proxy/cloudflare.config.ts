// Cloudflare Worker configuration for UltraLang Package Proxy & CDN (RFD0039 §4).
//
// Deploy production (requires coordinator approval):
//   XDG_CONFIG_HOME="$HOME/.config" cf deploy . --profile personal
//
// Deploy isolated staging preview under /pkg/_staging/*:
//   XDG_CONFIG_HOME="$HOME/.config" cf deploy . --profile personal --mode staging

export default ({ mode } = { mode: "production" }) => {
  const isStaging = mode === "staging";
  // The catalog is built with deploy.sh --mode catalog (prebuilt Wasm).
  // Even plain config inspection must never resolve it to the proxy route.
  const isCatalog = mode === "catalog";
  return {
    accountId: "0f436d2aabf1f872be90b8dd9d5715e6",
    worker: {
      name: isCatalog ? "ultra-pkg-catalog" : isStaging ? "ultra-pkg-proxy-staging" : "ultra-pkg-proxy",
      entrypoint: isCatalog ? "./src/catalog.mjs" : "./src/index.mjs",
      compatibilityDate: "2026-04-01",
      workersDev: false,
      previewUrls: false,
      observability: { enabled: true },
      triggers: [
        {
          type: "fetch",
          pattern: isCatalog ? "ultra.leostera.dev/pkg/catalog" : isStaging
            ? "ultra.leostera.dev/pkg/_staging/*"
            : "ultra.leostera.dev/pkg/*",
          zone: "leostera.dev",
        },
      ],
      env: {
        PKG_CACHE: { type: "r2", name: "ultra-pkg-cache" },
        DENYLIST: { type: "kv", id: "e193d3b5a9cb4171a96e4f64c9ccaf2b" },
        ...(isCatalog ? {} : {
          RATE_LIMIT: { type: "kv", id: "8d2745829acc4a248df8dfe06517db7a" },
          PROXY_MODE: { type: "text", value: isStaging ? "staging" : "production" },
        }),
      },
    },
  };
};
