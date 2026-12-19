export default {
  accountId: "776b37f0f2474156eb01cf93c764b2e9",
  worker: {
    name: "ultra-leostera-dev",
    compatibilityDate: "2026-04-01",
    // Served only on the custom domain behind Cloudflare Access ("All domains in this account").
    // Never expose workers.dev or preview URLs.
    domains: ["ultra.lostera.me.cloudflare.dev"],
    workersDev: false,
    previewUrls: false,
    observability: { enabled: true },
  },
};
