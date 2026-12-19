export interface ChatMessage {
  role: "system" | "user" | "assistant";
  content: string;
}

export interface CompletionRequest {
  messages: ChatMessage[];
  temperature: number;
  maxTokens: number;
  seed?: number;
}

export interface CompletionResponse {
  content: string;
  promptTokens: number;
  outputTokens: number;
  latencyMs: number;
  tokPerSec?: number;
}

export interface LLMClient {
  backend: string;
  model: string;
  complete(req: CompletionRequest): Promise<CompletionResponse>;
  tokenize?(text: string): Promise<number | null>;
  close?(): Promise<void>;
}

export interface EvalContext {
  repoRoot: string;
  evalsDir: string;
  ultraBin: string;
  wasmDir: string;
  maxTurns: number;
  baseTemp: number;
  repairMode: "v1" | "v2";
  taskFilter: string[] | null;
}

export interface TurnLog {
  turn: number;
  temperature: number;
  passed: boolean;
  latencyMs: number;
  promptTokens: number;
  outputTokens: number;
  tokPerSec?: number;
  verifyMs: number;
  wasmBytes?: number;
  failureMode: string | null;
  feedback: string;
  artifact: string;
}

export interface TrialResult {
  suite: string;
  model: string;
  backend: string;
  taskId: string;
  taskTitle: string;
  passAt1: boolean;
  passAt3: boolean;
  turnsUsed: number;
  totalLatencyMs: number;
  turn1LatencyMs: number;
  totalOutputTokens: number;
  totalPromptTokens: number;
  avgVerifyMs: number;
  firstFailureMode: string | null;
  finalFailureMode: string | null;
  turns: TurnLog[];
}

export interface EvalSuite {
  id: string;
  name: string;
  description: string;
  tasks: Array<{ id: string; title: string }>;
  run(client: LLMClient, ctx: EvalContext): Promise<TrialResult[]>;
}

export function formatMarkdownTable(results: TrialResult[]): string {
  const bySuite = new Map<string, TrialResult[]>();
  for (const r of results) {
    const arr = bySuite.get(r.suite) ?? [];
    arr.push(r);
    bySuite.set(r.suite, arr);
  }
  const lines: string[] = [];
  lines.push("| Suite | Task | Pass@1 | Pass@3 | Turns | T1 Lat (ms) | Tot Lat (ms) | Out Tok | Verify (ms) | T1 / Final Error |");
  lines.push("| --- | --- | :---: | :---: | :---: | ---: | ---: | ---: | ---: | --- |");
  for (const [suite, rows] of bySuite) {
    for (const r of rows) {
      const p1 = r.passAt1 ? "PASS" : "FAIL";
      const p3 = r.passAt3 ? (r.passAt1 ? "PASS@1" : `PASS@${r.turnsUsed}`) : "FAIL";
      const err = r.passAt1
        ? "—"
        : r.passAt3
          ? `${r.firstFailureMode ?? "err"} -> fixed`
          : `${r.firstFailureMode ?? "err"} / ${r.finalFailureMode ?? "err"}`;
      lines.push(
        `| ${suite} | \`${r.taskId}\` | ${p1} | ${p3} | ${r.turnsUsed} | ${r.turn1LatencyMs} | ${r.totalLatencyMs} | ${r.totalOutputTokens} | ${r.avgVerifyMs.toFixed(1)} | ${err} |`,
      );
    }
    const n = rows.length;
    const s1 = rows.filter((r) => r.passAt1).length;
    const s3 = rows.filter((r) => r.passAt3).length;
    const avgT1 = Math.round(rows.reduce((a, b) => a + b.turn1LatencyMs, 0) / Math.max(1, n));
    const avgTot = Math.round(rows.reduce((a, b) => a + b.totalLatencyMs, 0) / Math.max(1, n));
    const avgTok = Math.round(rows.reduce((a, b) => a + b.totalOutputTokens, 0) / Math.max(1, n));
    const avgVer = (rows.reduce((a, b) => a + b.avgVerifyMs, 0) / Math.max(1, n)).toFixed(1);
    lines.push(
      `| **${suite} TOTAL** | **${n} tasks** | **${s1}/${n} (${Math.round((100 * s1) / n)}%)** | **${s3}/${n} (${Math.round((100 * s3) / n)}%)** | — | **${avgT1}** | **${avgTot}** | **${avgTok}** | **${avgVer}** | — |`,
    );
  }
  return lines.join("\n");
}
