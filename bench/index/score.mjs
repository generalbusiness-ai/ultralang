#!/usr/bin/env node
/**
 * Language-Index Edition 13 Rubric Scorer & Same-Host C Reference Runner
 *
 * Implements the exact scoring formula from ParkerrDev/language-index
 * (evaluation/matched/score.py @ beebbc30d69048a65f685536baedb0df98af67cc):
 *   - Per task, 6 costs vs C baseline c:
 *       [wall_ns, cpu_us, rss_kib, o200k_base, cl100k_base, p50k_base]
 *     Each cost x scores: 100 * c / (c + x)   (so C = 50.00)
 *   - Category scores (equal 1/3 weight each):
 *       time_score   = mean(wall_pt, cpu_pt)
 *       memory_score = rss_pt
 *       source_score = mean(o200k_pt, cl100k_pt, p50k_pt)
 *       index_score  = mean(time_score, memory_score, source_score)
 *   - Aggregation: arithmetic mean within each of the 24 families,
 *     then equal-weight arithmetic mean across all 24 families.
 *   - Startup (`empty` binary vs C empty `main`) is measured and shown unscored.
 *
 * Zero tracked .c files: the small POSIX wait4/clock_gettime meter and the
 * upstream C reference suite (stored in c-reference.json) are materialized
 * strictly inside a temporary scratch directory at runtime.
 */

import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const C_REF_PATH = path.join(HERE, "c-reference.json");

const METER_C = `#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int64_t to_ns(struct timespec t) {
    return (int64_t)t.tv_sec * 1000000000LL + (int64_t)t.tv_nsec;
}
static long long to_us(struct timeval t) {
    return (long long)t.tv_sec * 1000000LL + (long long)t.tv_usec;
}
int main(int argc, char **argv) {
    struct timespec before, after;
    struct rusage ru;
    int status = 0;
    if (argc < 2 || clock_gettime(CLOCK_MONOTONIC, &before) != 0) return 1;
    pid_t child = fork();
    if (child < 0) return 1;
    if (child == 0) {
        execv(argv[1], argv + 1);
        _exit(127);
    }
    pid_t got;
    do {
        got = wait4(child, &status, 0, &ru);
    } while (got < 0 && errno == EINTR);
    if (got != child || clock_gettime(CLOCK_MONOTONIC, &after) != 0 ||
        !WIFEXITED(status) || WEXITSTATUS(status) == 127) return 1;
    long long wall_ns = (long long)(to_ns(after) - to_ns(before));
    long long cpu_us = to_us(ru.ru_utime) + to_us(ru.ru_stime);
    fprintf(stderr, "\\nKERN_METER %lld %lld %ld %d\\n",
            wall_ns, cpu_us, (long)ru.ru_maxrss, WEXITSTATUS(status));
    return 0;
}
`;

// Minimal Linux x86-64 nostdlib VmHWM launcher (mirrors ParkerrDev/language-index observe/peak.c)
const LINUX_PEAK_C = `typedef long long i64;
struct timeval { i64 tv_sec, tv_usec; };
struct rusage {
    struct timeval ru_utime, ru_stime;
    long ru_maxrss, ru_ixrss, ru_idrss, ru_isrss, ru_minflt, ru_majflt, ru_nswap,
        ru_inblock, ru_oublock, ru_msgsnd, ru_msgrcv, ru_nsignals, ru_nvcsw, ru_nivcsw;
};
enum { READ = 0, WRITE = 1, OPEN = 2, CLOSE = 3, FORK = 57, EXECVE = 59, EXIT = 60,
       WAIT4 = 61, PTRACE = 101, TRACEME = 0, CONT = 7, SETOPTIONS = 0x4200,
       TRACEEXEC = 0x10, TRACEEXIT = 0x40, EVENT_EXIT = 6, SIGTRAP = 5, EINTR = 4 };
static long sys(long n, long a, long b, long c, long d) {
    long r;
    register long r10 __asm__("r10") = d;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10)
                     : "rcx", "r11", "memory");
    return r;
}
static char *num(char *p, unsigned long v) {
    char t[24]; int n = 0;
    do t[n++] = '0' + v % 10; while (v /= 10);
    while (n) *p++ = t[--n];
    return p;
}
static long high_water(long pid) {
    static char text[4096];
    char path[40] = "/proc/", *p = num(path + 6, pid);
    const char *tail = "/status", *key = "VmHWM:";
    while ((*p++ = *tail++)) {}
    long fd = sys(OPEN, (long)path, 0, 0, 0);
    if (fd < 0) return -1;
    long size = 0, got;
    while (size < (long)sizeof text - 1 &&
           (got = sys(READ, fd, (long)text + size, sizeof text - 1 - size, 0)) > 0) size += got;
    sys(CLOSE, fd, 0, 0, 0);
    text[size] = 0;
    for (long i = 0; i + 6 < size; i++) {
        int k = 0;
        while (k < 6 && text[i + k] == key[k]) k++;
        if (k < 6 || (i && text[i - 1] != '\\n')) continue;
        long value = -1;
        for (i += 6; text[i] == ' ' || text[i] == '\\t'; i++) {}
        for (; text[i] >= '0' && text[i] <= '9'; i++)
            value = (value < 0 ? 0 : value * 10) + text[i] - '0';
        return value;
    }
    return -1;
}
static int run_child(long argc, char **argv) {
    struct rusage ru; int status = 0; long seen = -1;
    if (argc < 2) return 1;
    long child = sys(FORK, 0, 0, 0, 0);
    if (child < 0) return 1;
    if (!child) {
        if (!sys(PTRACE, TRACEME, 0, 0, 0))
            sys(EXECVE, (long)argv[1], (long)(argv + 1), (long)(argv + argc + 1), 0);
        sys(EXIT, 127, 0, 0, 0);
    }
    int ready = 0;
    for (;;) {
        long res = sys(WAIT4, child, (long)&status, 0, (long)&ru);
        if (res == -EINTR) continue;
        if (res != child) return 1;
        if ((status & 0xff) != 0x7f) break;
        int sig = (status >> 8) & 0xff, ev = status >> 16;
        if (ev == EVENT_EXIT) {
            long now = high_water(child);
            if (now > seen) seen = now;
            sig = 0;
        } else if (ev) {
            sig = 0;
        } else if (sig == SIGTRAP && !ready) {
            if (sys(PTRACE, SETOPTIONS, child, 0, TRACEEXIT | TRACEEXEC)) return 1;
            ready = 1; sig = 0;
        }
        if (sys(PTRACE, CONT, child, 0, sig)) return 1;
    }
    if ((status & 0x7f) || ((status >> 8) & 0xff) == 127 || !ready) return 1;
    long peak = ru.ru_maxrss > seen ? ru.ru_maxrss : seen;
    char line[96], *p = line;
    const char *tag = "\\nKERN_PEAK ";
    while (*tag) *p++ = *tag++;
    p = num(p, peak); *p++ = ' ';
    p = num(p, seen < 0 ? 0 : seen); *p++ = ' ';
    p = num(p, ru.ru_maxrss); *p++ = ' ';
    p = num(p, (status >> 8) & 0xff); *p++ = '\\n';
    return sys(WRITE, 2, (long)line, p - line, 0) != p - line;
}
__attribute__((used)) static void enter(long argc, char **argv) {
    sys(EXIT, run_child(argc, argv), 0, 0, 0);
    for (;;) {}
}
__asm__(".global _start\\n_start:\\n  mov (%rsp), %rdi\\n  lea 8(%rsp), %rsi\\n  and $-16, %rsp\\n  call enter\\n");
`;

export function findCCompiler() {
  // Upstream evaluation/matched/build.py builds C with `gcc -O3 Suite.c -o suite`.
  // Prefer gcc (so Linux CI matches upstream gcc -O3), falling back to clang/cc.
  for (const cc of ["gcc", "clang", "cc"]) {
    const r = spawnSync("which", [cc], { encoding: "utf8" });
    if (r.status === 0 && r.stdout.trim()) return r.stdout.trim();
  }
  return null;
}

export function detectCCompilerLabel(cc) {
  const r = spawnSync(cc, ["--version"], { encoding: "utf8" });
  const first = (r.stdout || r.stderr || "").trim().split("\n")[0] || path.basename(cc);
  return first;
}

export function buildMeterTools(scratchDir) {
  const cc = findCCompiler();
  if (!cc) return { cc: null, meterBin: null, peakBin: null };

  const meterSrc = path.join(scratchDir, "meter.c");
  const meterBin = path.join(scratchDir, "meter");
  fs.writeFileSync(meterSrc, METER_C);
  const mRes = spawnSync(cc, ["-O2", meterSrc, "-o", meterBin], { encoding: "utf8" });
  const hasMeter = mRes.status === 0;

  let peakBin = null;
  if (process.platform === "linux" && process.arch === "x64") {
    const peakSrc = path.join(scratchDir, "peak.c");
    const candidate = path.join(scratchDir, "peak");
    fs.writeFileSync(peakSrc, LINUX_PEAK_C);
    const pRes = spawnSync(
      cc,
      ["-O2", "-static", "-nostdlib", "-fno-stack-protector", "-fno-pie", "-no-pie", peakSrc, "-o", candidate],
      { encoding: "utf8" }
    );
    if (pRes.status === 0) {
      // Probe once (containers without ptrace will fail cleanly -> fall back to meter ru_maxrss)
      const probe = spawnSync(candidate, ["/bin/true"], { encoding: "utf8" });
      if (probe.status === 0 && probe.stderr.includes("KERN_PEAK ")) {
        peakBin = candidate;
      }
    }
  }

  return { cc, meterBin: hasMeter ? meterBin : null, peakBin };
}

export function runMetered(meterBin, binPath, argv, expected) {
  if (meterBin) {
    const res = spawnSync(meterBin, [binPath, ...argv], {
      encoding: "utf8",
      maxBuffer: 8 * 1024 * 1024,
    });
    if (res.status !== 0) {
      throw new Error(`Metered run failed for ${path.basename(binPath)} task=${argv[0] ?? ""}: ${res.stderr}`);
    }
    if (expected !== null && res.stdout !== expected) {
      const expLines = expected.split("\n");
      const gotLines = res.stdout.split("\n");
      let diffInfo = `expected ${expLines.length - 1} lines, got ${gotLines.length - 1}`;
      for (let i = 0; i < Math.max(expLines.length, gotLines.length); i++) {
        if (expLines[i] !== gotLines[i]) {
          diffInfo = `line ${i + 1}: expected ${JSON.stringify(expLines[i])}, got ${JSON.stringify(gotLines[i])} (input=${JSON.stringify(argv[i + 1])})`;
          break;
        }
      }
      throw new Error(`Output mismatch (${path.basename(binPath)} task ${argv[0]}): ${diffInfo}`);
    }
    const m = res.stderr.match(/KERN_METER\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)/);
    if (!m) throw new Error(`Missing KERN_METER line for ${binPath}: ${res.stderr}`);
    const wallNs = Number(m[1]);
    const cpuUs = Number(m[2]);
    const rawRss = Number(m[3]);
    // macOS ru_maxrss is bytes; Linux ru_maxrss is KiB
    const rssKib = process.platform === "darwin" ? Math.round(rawRss / 1024) : rawRss;
    return {
      wall_ns: wallNs,
      wall_ms: wallNs / 1e6,
      cpu_us: cpuUs,
      cpu_ms: cpuUs / 1000,
      rss_kib: rssKib,
      rss_method: process.platform === "darwin" ? "macOS wait4 ru_maxrss" : "Linux wait4 ru_maxrss",
    };
  }

  // Fallback without C meter
  const t0 = process.hrtime.bigint();
  const res = spawnSync(binPath, argv, { encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  const wallNs = Number(process.hrtime.bigint() - t0);
  if (res.status !== 0) throw new Error(`Run failed for ${binPath}: ${res.stderr}`);
  if (expected !== null && res.stdout !== expected) throw new Error(`Output mismatch for ${binPath} task ${argv[0]}`);
  return {
    wall_ns: wallNs,
    wall_ms: wallNs / 1e6,
    cpu_us: Math.max(1, Math.round(wallNs / 1000)),
    cpu_ms: wallNs / 1e6,
    rss_kib: 0,
    rss_method: "unavailable (no C compiler for wait4 meter)",
  };
}

export function measurePeakVmHwm(peakBin, binPath, argv, expected) {
  if (!peakBin) return null;
  const res = spawnSync(peakBin, [binPath, ...argv], {
    encoding: "utf8",
    maxBuffer: 8 * 1024 * 1024,
  });
  if (res.status !== 0) return null;
  if (expected !== null && res.stdout !== expected) {
    throw new Error(`Output mismatch in VmHWM launch (${path.basename(binPath)} task ${argv[0]})`);
  }
  const m = res.stderr.match(/KERN_PEAK\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)/);
  if (!m) return null;
  const peakKib = Number(m[1]);
  const vmhwmKib = Number(m[2]);
  const ruMaxrssKib = Number(m[3]);
  const exitStatus = Number(m[4]);
  if (exitStatus !== 0 || vmhwmKib <= 0) return null;
  return { rss_kib: peakKib, vmhwm_kib: vmhwmKib, ru_maxrss_kib: ruMaxrssKib };
}

export function buildAndMeasureCReference(scratchDir, tools, casesData, buildBatchFn, runs, warmup, tokenizer = null) {
  const cRef = JSON.parse(fs.readFileSync(C_REF_PATH, "utf8"));
  if (!tools.cc) {
    return {
      available: false,
      mode: "cross-host-unavailable (no C compiler found)",
      c_tokens_by_task: cRef.c_tokens_by_task,
      tasks: null,
      startup: null,
    };
  }

  // When running with exact tiktoken/gpt-tokenizer, use upstream exact C token counts.
  // If running with the regex fallback tokenizer, tokenize C kernels with the same
  // fallback so source scores remain apples-to-apples (still flagged non-exact).
  let cTokensByTask = cRef.c_tokens_by_task;
  if (tokenizer && !tokenizer.exact) {
    const cKernelRe = /^static long long q(\d+)\([^)]*\)\s*\{[\s\S]*?^\}$/gm;
    const approx = {};
    let m;
    while ((m = cKernelRe.exec(cRef.c_source)) !== null) {
      const idx = Number(m[1]);
      const task = casesData.tasks.find((t) => t.index === idx);
      if (task) approx[task.name] = tokenizer.count(m[0]);
    }
    if (Object.keys(approx).length === casesData.tasks.length) {
      cTokensByTask = approx;
    }
  }

  const cSrcPath = path.join(scratchDir, "c_suite.c");
  const cBinPath = path.join(scratchDir, "c_suite");
  const cEmptySrc = path.join(scratchDir, "c_empty.c");
  const cEmptyBin = path.join(scratchDir, "c_empty");
  fs.writeFileSync(cSrcPath, cRef.c_source);
  fs.writeFileSync(cEmptySrc, cRef.c_empty_source);

  const flags = [...(cRef.compiler_flags || ["-O3"])];
  const t0 = process.hrtime.bigint();
  const rSuite = spawnSync(tools.cc, [...flags, cSrcPath, "-o", cBinPath], { encoding: "utf8" });
  const cBuildMs = Number(process.hrtime.bigint() - t0) / 1e6;
  if (rSuite.status !== 0) {
    throw new Error(`Failed to compile C reference suite with ${tools.cc}: ${rSuite.stderr}`);
  }
  const rEmpty = spawnSync(tools.cc, [...flags, cEmptySrc, "-o", cEmptyBin], { encoding: "utf8" });
  if (rEmpty.status !== 0) {
    throw new Error(`Failed to compile C empty binary with ${tools.cc}: ${rEmpty.stderr}`);
  }

  const median = (arr) => {
    const s = [...arr].sort((a, b) => a - b);
    const mid = Math.floor(s.length / 2);
    return s.length % 2 === 1 ? s[mid] : (s[mid - 1] + s[mid]) / 2;
  };

  // Warm C binaries
  if (warmup > 0 && casesData.tasks.length > 0) {
    const first = buildBatchFn(casesData.tasks[0], casesData.copies_per_batch);
    for (let w = 0; w < 3; w++) runMetered(tools.meterBin, cBinPath, first.argv, first.expected);
    for (let w = 0; w < 3; w++) runMetered(tools.meterBin, cEmptyBin, [], "");
  }

  // Startup (unscored)
  const startWalls = [];
  const startCpus = [];
  const startRsses = [];
  for (let r = 0; r < runs; r++) {
    const m = runMetered(tools.meterBin, cEmptyBin, [], "");
    startWalls.push(m.wall_ns);
    startCpus.push(m.cpu_us);
    const vm = measurePeakVmHwm(tools.peakBin, cEmptyBin, [], "");
    startRsses.push(vm ? vm.rss_kib : m.rss_kib);
  }

  const cTasks = {};
  let rssMethod = tools.peakBin ? "Linux VmHWM (ptrace /proc/PID/status)" : null;
  for (const task of casesData.tasks) {
    const { argv, expected } = buildBatchFn(task, casesData.copies_per_batch);
    for (let w = 0; w < warmup; w++) runMetered(tools.meterBin, cBinPath, argv, expected);
    const walls = [];
    const cpus = [];
    const rsses = [];
    for (let r = 0; r < runs; r++) {
      const m = runMetered(tools.meterBin, cBinPath, argv, expected);
      walls.push(m.wall_ns);
      cpus.push(m.cpu_us);
      const vm = measurePeakVmHwm(tools.peakBin, cBinPath, argv, expected);
      rsses.push(vm ? vm.rss_kib : m.rss_kib);
      if (!rssMethod) rssMethod = m.rss_method;
    }
    const medWallNs = median(walls);
    const medCpuUs = Math.max(1, median(cpus));
    const medRssKib = median(rsses);

    cTasks[task.name] = {
      wall_ns: medWallNs,
      wall_ms: Number((medWallNs / 1e6).toFixed(3)),
      cpu_us: medCpuUs,
      cpu_ms: Number((medCpuUs / 1000).toFixed(3)),
      rss_kib: medRssKib,
      tokens: cTokensByTask[task.name],
    };
  }

  const ccVersion = detectCCompilerLabel(tools.cc);
  return {
    available: true,
    mode: `same-host (${path.basename(tools.cc)} ${flags.join(" ")}; ${ccVersion})`,
    compiler: tools.cc,
    compiler_version: ccVersion,
    flags,
    rss_method: rssMethod,
    suite_bytes: fs.statSync(cBinPath).size,
    empty_bytes: fs.statSync(cEmptyBin).size,
    build_ms: Number(cBuildMs.toFixed(2)),
    startup: {
      wall_ms: Number((median(startWalls) / 1e6).toFixed(3)),
      cpu_us: Math.max(1, median(startCpus)),
      rss_kib: median(startRsses),
    },
    c_tokens_by_task: cTokensByTask,
    tasks: cTasks,
  };
}

function fmean(arr) {
  return arr.reduce((a, b) => a + b, 0) / arr.length;
}

/**
 * Exact Edition 13 scoring formula (ParkerrDev/language-index/evaluation/matched/score.py):
 *   points[i] = 100 * c[i] / (c[i] + x[i])
 *   categories = [mean(wall, cpu), memory, mean(o200k, cl100k, p50k)]
 *   index_score = mean(categories)
 */
export function scoreProgram(ultraCosts, cCosts) {
  if (ultraCosts.length !== 6 || cCosts.length !== 6) {
    throw new Error("Expected 6 cost metrics [wall_ns, cpu_us, rss_kib, o200k, cl100k, p50k]");
  }
  const pts = ultraCosts.map((x, i) => {
    const c = cCosts[i];
    if (!Number.isFinite(x) || !Number.isFinite(c) || x <= 0 || c <= 0) {
      throw new Error(`Invalid non-positive cost at slot ${i}: ultra=${x}, c=${c}`);
    }
    return (100 * c) / (c + x);
  });
  const timeScore = fmean([pts[0], pts[1]]);
  const memoryScore = pts[2];
  const sourceScore = fmean([pts[3], pts[4], pts[5]]);
  const indexScore = fmean([timeScore, memoryScore, sourceScore]);
  return {
    index_score: indexScore,
    time_score: timeScore,
    memory_score: memoryScore,
    source_score: sourceScore,
    points: {
      wall: pts[0],
      cpu: pts[1],
      memory: pts[2],
      o200k: pts[3],
      cl100k: pts[4],
      p50k: pts[5],
    },
  };
}

export function computeEdition13Rubric(ultraTasks, cRefResult, familyNames, tokenizerExact = true) {
  if (!cRefResult || !cRefResult.available || !cRefResult.tasks) {
    return null;
  }

  const taskScores = {};
  for (const t of ultraTasks) {
    const ct = cRefResult.tasks[t.name];
    const uCosts = [
      Math.max(1, t.wall_ns),
      Math.max(1, t.cpu_us),
      Math.max(1, t.rss_kib),
      t.tokens.o200k_base,
      t.tokens.cl100k_base,
      t.tokens.p50k_base,
    ];
    const cCosts = [
      Math.max(1, ct.wall_ns),
      Math.max(1, ct.cpu_us),
      Math.max(1, ct.rss_kib),
      ct.tokens.o200k_base,
      ct.tokens.cl100k_base,
      ct.tokens.p50k_base,
    ];
    taskScores[t.name] = scoreProgram(uCosts, cCosts);
  }

  const round2 = (v) => Number(v.toFixed(2));
  const families = {};
  const famList = [];
  for (const famName of familyNames) {
    const members = ultraTasks.filter((t) => t.family === famName).map((t) => taskScores[t.name]);
    const agg = {
      index_score: fmean(members.map((m) => m.index_score)),
      time_score: fmean(members.map((m) => m.time_score)),
      memory_score: fmean(members.map((m) => m.memory_score)),
      source_score: fmean(members.map((m) => m.source_score)),
    };
    families[famName] = {
      index_score: round2(agg.index_score),
      time_score: round2(agg.time_score),
      memory_score: round2(agg.memory_score),
      source_score: round2(agg.source_score),
    };
    famList.push(agg);
  }

  const overall = {
    index_score: round2(fmean(famList.map((f) => f.index_score))),
    time_score: round2(fmean(famList.map((f) => f.time_score))),
    memory_score: round2(fmean(famList.map((f) => f.memory_score))),
    source_score: round2(fmean(famList.map((f) => f.source_score))),
  };

  return {
    rubric_version: "language-index-edition-13",
    score_version: 1,
    tokenizer_exact: tokenizerExact,
    c_baseline_mode: cRefResult.mode,
    c_reference_commit: JSON.parse(fs.readFileSync(C_REF_PATH, "utf8")).upstream_commit,
    overall,
    families,
    tasks: Object.fromEntries(
      Object.entries(taskScores).map(([k, v]) => [
        k,
        {
          index_score: round2(v.index_score),
          time_score: round2(v.time_score),
          memory_score: round2(v.memory_score),
          source_score: round2(v.source_score),
        },
      ])
    ),
  };
}

export function runSafetyAudit(ultrac, libDir, suitePath, scratchDir) {
  const src = fs.readFileSync(suitePath, "utf8");
  const rawPtrOps = (src.match(/\bptr_(read|write)_[a-z0-9_]+\b/g) || []).length;
  const externDecls = (src.match(/^\s*(extern|ext)\b/gm) || []).length;
  const unsafeKw = (src.match(/\bunsafe\b/g) || []).length;
  const explicitEffectKernels = (src.match(/^fn q\d+ [^\n]*effects\([^)]+\)/gm) || []).length;

  const chk = spawnSync(ultrac, ["check", "--lib-dir", libDir, suitePath], {
    encoding: "utf8",
    maxBuffer: 8 * 1024 * 1024,
  });
  const checkOk = chk.status === 0;

  const voptBin = path.join(scratchDir, "suite-verify-opt");
  const vopt = spawnSync(
    ultrac,
    ["build", "--native", "--verify-opt", suitePath, "--lib-dir", libDir, "-o", voptBin],
    { encoding: "utf8", maxBuffer: 8 * 1024 * 1024 }
  );
  const verifyOptOk = vopt.status === 0;

  return {
    ultrac_check_ok: checkOk,
    verify_opt_ok: verifyOptOk,
    raw_ptr_ops: rawPtrOps,
    extern_decls: externDecls,
    unsafe_ops: unsafeKw,
    explicit_effect_kernels: explicitEffectKernels,
    summary: `check=${checkOk ? "PASS" : "FAIL"} verify_opt=${verifyOptOk ? "PASS" : "FAIL"} raw_ptr=${rawPtrOps} extern=${externDecls} effects=${explicitEffectKernels}/96`,
  };
}
