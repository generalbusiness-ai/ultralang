# Two maintenance pilots

One Codex session per language, each with a fresh Codex agent at change five. Both started with an empty application directory. Agents received only the current and earlier requirements from [the task catalogue](tasks.json). The Ultra agents had the native language spec. Go agents used the standard library and the installed Go 1.26.3 arm64 toolchain. The trials used Ultra at `56d8dfe2` and a single Apple M1 Ultra. No network access was needed. The supervisor held the test inputs.

Each journal captures every submitted revision and its cumulative checks. The SHA-256 of each numbered source snapshot matches the corresponding journal revision. The snapshots are inert text so source discovery will not compile them. [Replay](../../replay.sh) rebuilds them in a fresh directory with `--submissions`. Each probe starts a new process, using seed 31127. This measures maintenance across changes with a fresh conversation at the handoff. It does not exercise live patching.

The agents recorded their start and end using epoch seconds in each working directory. The supervisor used these intervals for external work time, then recorded each attempt and its check time. The journals themselves started when the first submission was ready. Time outside those intervals, including coordination between changes, is excluded. Token and billing data are unavailable and stored as -1. The samples have insufficient replication, timing precision and control of model context to rank languages. They establish that the exercise can be completed, scored and replayed in both languages. Failed attempts in future trials must remain in their journals.

## Replaying the recorded programs

[validation.jsonl](validation.jsonl) records a separate verification pass. Each of the twelve source files was rebuilt and checked with the 100 consecutive seeds starting at 31127. Step N has N cumulative requirements per seed. Each language therefore contributes 2,100 behavioral checks. The summaries contain no timing fields. This pass leaves the journals, budgets, number of attempts and number of agent sessions unchanged.
