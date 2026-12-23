// Test-only watchdog: a synchronous Wasm loop cannot block this parent timeout.
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const verifier = fileURLToPath(new URL('./verify-alloc-oom.mjs', import.meta.url));
const result = spawnSync(process.execPath, [verifier, ...process.argv.slice(2)], {
  timeout: 30000,
  killSignal: 'SIGKILL',
  stdio: 'inherit',
});
if (result.error) console.error(`OOM oracle failed: ${result.error.message}`);
process.exitCode = result.status ?? 1;
