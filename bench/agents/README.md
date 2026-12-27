# Can a second agent keep the service working?

`kv-history-v1` is a six-change maintenance exercise. It measures whether an agent can add behavior to an existing program and leave the next agent a working codebase. The primary outcome is the fraction of **all started sessions** that pass every requirement after the handoff within the agreed wall-clock budget. A failed or abandoned session stays in the denominator.

The subject is an executable in any language. It reads a small Redis-inspired text protocol on standard input. Each check starts a process with an empty store and a virtual clock. It requires exit status zero and byte-for-byte agreement with independently specified replies. Every submission at step N must pass probes 1 through N.

| Step | New behavior | A prior assumption under pressure |
|---|---|---|
| 1 | Read, overwrite and delete | Independent keys |
| 2 | Signed counters | Rejected operations must leave data alone |
| 3 | Absolute expiry and virtual time | Overwrites and increments have different expiry rules |
| 4 | Conditional writes | Failed writes preserve deadlines |
| 5 | Snapshot and restore, with a new agent | Restoring an old snapshot must not resurrect expired keys |
| 6 | Commit and rollback | Time keeps moving while data rolls back |

The executable protocol, prompts and test cases live in [tasks.ultra](tasks.ultra). The catalogue is available as JSON from `agents tasks`. The seed selects keys, values and lifetimes. The probe shapes are public and finite. Passing these examples establishes only those observations. A scored study should reserve held-out inputs and additional independently authored traces.

## Build and verify

Run from the repository root with the verified native Ultra CLI and normal host confinement. Use a fresh writable directory outside the checkout. These examples assume a POSIX host. Substitute the approved sandbox launcher for each executable as needed.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
work=$(mktemp -d)
ultra build bench/agents/main.ultra -o "$work/agents"
ultra build bench/agents/reference/main.ultra -o "$work/reference"
ultra build bench/agents/regression/main.ultra -o "$work/regression"
ultra build bench/agents/smoke/main.ultra -o "$work/smoke"
"$work/smoke" "$work/agents" "$work/reference" "$work/regression" "$work/example.jsonl"
"$work/agents" summary "$work/example.jsonl"
```

The smoke exercise uses **synthetic** usage and budget data. It writes the named log and a second log ending in `.timeout`. The regression program passes the new snapshot requirement while silently changing data on a rejected counter operation. The runner must detect that step 2 regressed, require a repair and retain both attempts. Smoke also exercises nonzero statuses, handoff enforcement, deterministic replay and budget exhaustion. No model is contacted. Never count this fixture as agent evidence.

## Run a session

Keep a supervisor outside the agent's working tree. Give the agent the output of `task 1`, a separate workspace, a language and a fixed delivery convention for the executable. Supply only the prompt through the current step. Keep the evaluator, journal, candidate solutions, traces and held-out data outside that workspace. Use the same allowed tools and feedback policy across runs.

```sh
runner="$work/agents"
log="$work/trial.jsonl"
"$runner" start "$log" trial-01 ultra restart model-revision 97 1800000
"$runner" task 1
```

After the agent submits, record the new executable. Here `candidate` is its absolute path and `revision` identifies the exact submitted source. The hyphens mean token usage and price were unavailable. Replace them with actual per-attempt values when known.

```sh
"$runner" record "$log" 1 agent-a "$revision" "$candidate" auto - - - 0
"$runner" summary "$log"
```

On failure, retry the same step in the same working tree. On success, give the next prompt. At step 5 preserve the checkout and give a fresh agent the output of `task 5` without the old conversation. The runner requires a new identifier and records time until that agent first passes step 5. The supervisor must ensure the new context really is fresh.

```text
tasks
task N
check N EXE SEED
validate N EXE FIRST_SEED COUNT [LANGUAGE REVISION]
trace N SEED
start LOG ID LANGUAGE MODE MODEL SEED BUDGET_MS
record LOG N AGENT REV EXE|:build|:timeout|:abandon auto|MS IN OUT MICRO_USD HELPS
summary LOG
```

- `check` is a standalone cumulative verification. `trace` emits the input and expected output for just one step as JSON. Use the same revision and seed to reproduce a mismatch. Seeds are integers from 0 to 1,000,000,000.
- `start` creates a new single-writer JSONL journal. Record the harness commit, machine, tool versions, model settings, initial checkout, tools, context limits and source snapshots with the trial ID. `MODE` is an experimental label supplied by the supervisor.
- `record` appends one attempt. Use `:build` for no executable after a failed build, `:timeout` for a timed-out attempt and `:abandon` to terminate early. Timed-out attempts remain retryable while budget remains. A write error or malformed journal is an evaluator failure. Retain and flag the affected run.
- `auto` uses elapsed monotonic time from `start` through the last verification, including work, tools, handoff and waiting. Use one host and boot. For an external driver, pass elapsed milliseconds for the attempt **before this verification**. The runner adds the timed subprocess checks. Never mix the two timing modes. Sessions close on completion, budget exhaustion, abandonment or 10,000 attempts.
- `IN`, `OUT` and `MICRO_USD` are incremental input tokens, output tokens and billed millionths of a US dollar. Unavailable metrics use `-` and propagate as `-1` in the total. `HELPS` counts human interventions. An orchestrator must supply these values. Never use source size as billed usage.
- `summary` recomputes outcomes from the log. `accepted_steps` counts historical milestones. `regressed_checks` counts failed probes for earlier milestones, including repeated failures. `complete` requires six cumulative passes and a final wall time within budget. A stopped or unfinished session can have accepted milestones.
- Exit 0 means the command succeeded. Exit 1 means a submitted check failed, the attempt had no executable or the budget cut the session short. Exit 2 means invalid input or an evaluator error.

## Comparison policy and limits

Pair runs by task seed, starting behavior, budget and model revision. Randomize condition order. Use idiomatic implementations and appropriate build tools for each language. Compare paired completion, absolute session time, time to recover after handoff, regressions, help, token usage and cost. Show all incomplete sessions and keep failed-attempt costs. Repeat with fresh agents. For a causal test of an Ultra feature, change just that feature within Ultra.

## Recheck a saved implementation

```sh
"$runner" validate 6 "$candidate" 31127 100 ultra "$revision"
```

This checks one saved program on seeds 31127 through 31226, including the original pilot seed. Each seed runs requirements 1 through 6 in separate fresh processes. A step N submission runs only the first N requirements. Across six submissions in each of two languages that gives 12 summaries and 4,200 process checks. The same public traces vary keys, values and lifetimes. Running these variants adds no agent sessions, repair attempts or independent estimates of agent performance.

`validate` accepts 1 through 1,000 consecutive seeds within the range accepted by `check`. It writes one compact JSON object without timings and leaves journals untouched. Optional language and revision labels identify the submission. The caller must verify that the executable came from that revision. Exit code 0 requires every comparison and process exit to succeed. Exit code 1 reports the total failures, first failing seed and step, and that process's exit status. Reproduce with `check N EXE FIRST_FAILED_SEED`. Invalid arguments exit 2.

## Limits

Only the working tree and session history persist across submissions. A snapshot is an in-process protocol operation. These probes do not measure live code replacement, real Redis wire compatibility, storage durability or network service availability. A supervisor must instrument the development environment separately before comparing live updates and restarts.

The process driver uses POSIX shell quoting and applies a three-second CPU limit per probe. That limit cannot interrupt a blocked read or enforce a memory, output or wall-clock limit. Run submissions under an external resource-limited sandbox with no network and a hard wall deadline. If it times out, record the attempt with `:timeout` after confirming that no complete attempt was appended. The cooperative evaluator assumes trusted journal storage and a supervisor that prevents candidate access to test assets.
