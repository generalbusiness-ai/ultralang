import { existsSync } from "node:fs";
import type { ChatMessage, CompletionRequest, CompletionResponse, LLMClient } from "./types.ts";

export interface ClientOptions {
  model: string;
  backend?: "auto" | "openai" | "cf" | "pi" | "gguf";
  baseUrl?: string;
  apiKey?: string;
  provider?: string;
  ggufPath?: string;
  contextSize?: number;
}

class OpenAICompatClient implements LLMClient {
  backend: string;
  model: string;
  private baseUrl: string;
  private apiKey?: string;
  private proc?: ReturnType<typeof Bun.spawn>;

  constructor(backend: string, model: string, baseUrl: string, apiKey?: string, proc?: ReturnType<typeof Bun.spawn>) {
    this.backend = backend;
    this.model = model;
    this.baseUrl = baseUrl.replace(/\/+$/, "");
    this.apiKey = apiKey;
    this.proc = proc;
  }

  async complete(req: CompletionRequest): Promise<CompletionResponse> {
    const endpoint = this.baseUrl.endsWith("/chat/completions")
      ? this.baseUrl
      : this.baseUrl.endsWith("/v1")
        ? `${this.baseUrl}/chat/completions`
        : `${this.baseUrl}/v1/chat/completions`;
    const headers: Record<string, string> = { "content-type": "application/json" };
    if (this.apiKey) headers.authorization = `Bearer ${this.apiKey}`;
    const body: Record<string, unknown> = {
      model: this.model,
      messages: req.messages,
      temperature: req.temperature,
      max_tokens: req.maxTokens,
    };
    if (req.seed !== undefined) body.seed = req.seed;

    const t0 = performance.now();
    const res = await fetch(endpoint, { method: "POST", headers, body: JSON.stringify(body) });
    const latencyMs = Math.round(performance.now() - t0);
    if (!res.ok) {
      const errTxt = await res.text();
      throw new Error(`${this.backend} HTTP ${res.status}: ${errTxt.slice(0, 300)}`);
    }
    const j = (await res.json()) as any;
    const content: string = j.choices?.[0]?.message?.content ?? j.result?.response ?? "";
    const promptTokens = j.usage?.prompt_tokens ?? 0;
    const outputTokens = j.usage?.completion_tokens ?? 0;
    const tokPerSec = j.timings?.predicted_per_second
      ? +Number(j.timings.predicted_per_second).toFixed(1)
      : undefined;
    return { content, promptTokens, outputTokens, latencyMs, tokPerSec };
  }

  async tokenize(text: string): Promise<number | null> {
    if (!this.proc) return null;
    try {
      const root = this.baseUrl.replace(/\/v1$/, "");
      const r = await fetch(`${root}/tokenize`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ content: text }),
      });
      if (!r.ok) return null;
      const j = (await r.json()) as any;
      return Array.isArray(j.tokens) ? j.tokens.length : null;
    } catch {
      return null;
    }
  }

  async close(): Promise<void> {
    if (this.proc) {
      this.proc.kill();
      await this.proc.exited;
    }
  }
}

class PiCliClient implements LLMClient {
  backend = "pi";
  model: string;
  private provider: string;

  constructor(provider: string, model: string) {
    this.provider = provider;
    this.model = model;
  }

  private flattenMessages(messages: ChatMessage[]): string {
    return messages
      .map((m) => {
        if (m.role === "system") return m.content;
        if (m.role === "user") return `\n\n---\n\n${m.content}`;
        return `\n\nPrevious assistant output:\n${m.content}`;
      })
      .join("");
  }

  async complete(req: CompletionRequest): Promise<CompletionResponse> {
    const prompt = this.flattenMessages(req.messages);
    const t0 = performance.now();
    const p = Bun.spawn(
      [
        "pi",
        "-p",
        "--mode",
        "json",
        "--no-session",
        "--no-mcp",
        "--no-skills",
        "--no-context-files",
        "--no-tools",
        "--provider",
        this.provider,
        "--model",
        this.model,
        "--thinking",
        "off",
      ],
      { stdin: new Response(prompt), stdout: "pipe", stderr: "pipe" },
    );
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      p.kill();
    }, 180_000);
    const stdout = await new Response(p.stdout).text();
    const stderr = await new Response(p.stderr).text();
    await p.exited;
    clearTimeout(timer);
    const latencyMs = Math.round(performance.now() - t0);

    let content = "";
    let promptTokens = 0;
    let outputTokens = 0;
    for (const line of stdout.split("\n")) {
      if (!line.startsWith("{")) continue;
      try {
        const ev = JSON.parse(line);
        if (ev.type === "turn_end" && ev.message) {
          content = (ev.message.content ?? [])
            .filter((b: any) => b.type === "text")
            .map((b: any) => b.text)
            .join("\n");
          promptTokens = ev.message.usage?.input ?? 0;
          outputTokens = ev.message.usage?.output ?? 0;
        }
      } catch {}
    }
    if (!content) {
      if (timedOut) {
        throw new Error(`pi CLI timed out after 180s (${this.provider}/${this.model})`);
      }
      if (stderr.trim()) {
        throw new Error(`pi CLI failed (${this.provider}/${this.model}): ${stderr.trim().slice(0, 300)}`);
      }
    }
    return { content, promptTokens, outputTokens, latencyMs };
  }
}

async function startLlamaServer(ggufPath: string, contextSize: number): Promise<{ url: string; proc: ReturnType<typeof Bun.spawn> }> {
  if (!existsSync(ggufPath)) {
    throw new Error(`GGUF model file not found: ${ggufPath}`);
  }
  const port = 18100 + Math.floor(Math.random() * 700);
  const proc = Bun.spawn(
    ["llama-server", "-m", ggufPath, "--port", String(port), "-c", String(contextSize), "-ngl", "99", "--log-disable"],
    { stdout: "ignore", stderr: "pipe" },
  );
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(`http://127.0.0.1:${port}/health`);
      if (r.ok) return { url: `http://127.0.0.1:${port}/v1`, proc };
    } catch {}
    await Bun.sleep(100);
  }
  proc.kill();
  const err = await new Response(proc.stderr).text();
  throw new Error(`llama-server failed to start for ${ggufPath}: ${err.slice(0, 300)}`);
}

export async function createClient(opts: ClientOptions): Promise<LLMClient> {
  const backend = opts.backend ?? "auto";
  const baseUrl = opts.baseUrl ?? process.env.EVAL_BASE_URL ?? process.env.OPENAI_BASE_URL;
  const cfAccount = process.env.CF_ACCOUNT_ID ?? process.env.CLOUDFLARE_ACCOUNT_ID;
  const cfToken = process.env.CF_API_TOKEN ?? process.env.CLOUDFLARE_API_TOKEN;
  const provider = opts.provider ?? process.env.EVAL_PROVIDER ?? "opencode-cf";

  if (backend === "gguf" || opts.ggufPath || opts.model.endsWith(".gguf")) {
    const ggufPath = opts.ggufPath ?? opts.model;
    const { url, proc } = await startLlamaServer(ggufPath, opts.contextSize ?? 4096);
    const shortName = ggufPath.split("/").pop() ?? ggufPath;
    return new OpenAICompatClient("llama-server", shortName, url, undefined, proc);
  }

  if (backend === "openai" || (backend === "auto" && baseUrl)) {
    if (!baseUrl) throw new Error("--base-url (or EVAL_BASE_URL) is required for --backend openai");
    const apiKey = opts.apiKey ?? process.env.EVAL_API_KEY ?? process.env.OPENAI_API_KEY;
    return new OpenAICompatClient("openai-compat", opts.model, baseUrl, apiKey);
  }

  if (backend === "cf" || (backend === "auto" && cfAccount && cfToken)) {
    if (!cfAccount || !cfToken) {
      throw new Error("Cloudflare Workers AI requires CF_ACCOUNT_ID and CF_API_TOKEN env vars");
    }
    const cfUrl = `https://api.cloudflare.com/client/v4/accounts/${cfAccount}/ai/v1`;
    return new OpenAICompatClient("cloudflare-ai", opts.model, cfUrl, cfToken);
  }

  // Fallback to `pi` CLI
  return new PiCliClient(provider, opts.model);
}
