# RFD 0071 · Measure a change to a working application

## Decision

This snapshot records the benchmark contract. The [application measurements](../../bench/) follow the feedback a developer receives after an edit. The [agent exercise](../../bench/agents/) measures what still works as an application changes hands. Keep their units separate. The kernel index remains useful for investigating code generation and comparing releases.

## What counts as success

A build has to produce the expected artifact again. A rejected edit has to fail for the expected reason. A query has to return the expected stream and status. A timeline change has to draw the new pixels with the unsaved selection and playhead intact. Undo must still work. The [evolution workloads](../../bench/evolution/) also check the old behavior after rejection.

Give the baseline access to the same saved inputs as the candidate. A fresh compiler environment may hold on to its last valid version for rollback. In Studio, compare replay with the rendering host kept alive as well as an actual process launch. This separates startup cost from the cost of reconstructing state. A benchmark extension running in an UltraEnv exercises a narrower operation than replacing a native editor.

## Measurement and publication

The [bench library](../../pkg/bench/) writes individual records. The [manifest](../../bench/lab/manifest.ultra) fixes the expected variants and sample counts. The report rejects a changed sample digest, incomplete series, unexpected series, failed checks and comparisons with unequal amounts of input. The site reads the aggregate and keeps release diagnostics separate. A run identifies the committed tree that produced the samples. Publishing its data requires a subsequent commit.

Store raw observations with the plan and tool identities. Exclude the first round explicitly. Keep tests outside timed sections unless the operation includes verification. Use a clean tree and scratch outputs. Do not add fixed latency gates on shared hosts. Differences in host, stage, target, input and cache policy can dominate a release comparison.

## Agent sessions

The same observable behavior is required in each language. Give an agent one request at a time, preserve its prior work, and require a new agent to implement snapshots. After each submission run all obligations to date. Count retries, cost when available, regressions, intervention and abandonment. Preserve unsuccessful sessions. A source token count alone cannot answer how many attempts were needed to implement a feature.

This small public exercise is easy to learn. The pilots test the harness. A comparative study needs held-out workloads, repeated independent sessions, matched model and tool budgets and randomized order. To isolate a feature, compare the same project with that feature on and off. To measure discovery, run a separate cohort without prescribing a workflow. An isolated timing improvement does not establish an agent productivity improvement.

## Tradeoffs

A single score would simplify the homepage while hiding losses of state and behavioral coverage. Continually replaying one static patch is cheaper than running agents but misses repair and handoff costs. Keep both measurements. Large raw traces will eventually need an archival policy. Small public records and source snapshots live with the code. Do not publish private conversations, credentials or filesystem paths.

## Publication threshold and application coverage

Require 100 timed observations per method, excluding warmups. Report matched differences in round order before sorting, including slower trials and ties. A minimal correctness check can run in CI without publishing a time. When validating a saved agent submission, repeat the behavioral probes with 100 different input seeds. Only independently started agents count as development sessions.

Use the rules of shipping programs for model checking. The [Studio proof](../../tests/modelcheck/studio_history_spec.ultra) imports the history and navigation decisions that run on every document. The document tests use the real API, including serialized checkpoints. The [Redis rules](../../examples/ultraredis/schema.ultra) govern the server poll loop. Both live command paths validate the mapped register values against the destination invariants before replacing the checkpoint. Regressions in the guard or clean-shutdown rule must produce an actionable trace. Never expand a state space just to reach a target number.

The checker may precompute branches for total register and literal comparisons joined by Boolean operators. It must keep evaluating transition invariants on all relevant edges, including edges back to a previously visited state. Expressions with arithmetic, masks, unsupported operations or potential traps retain the full evaluator. Compare the same proof with both toolchains, keep caps and shortest counterexamples stable, and use the exhaustive state count as a correctness requirement.
