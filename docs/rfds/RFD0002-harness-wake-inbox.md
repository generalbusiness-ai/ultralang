# RFD 0002: Event-driven harness handoffs

The harness checks an opt-in mailbox when stdin is idle. An empty mailbox never
calls the model. A task is claimed by rename and produces one JSON result; the
model gets only that task, no interactive history and no tools. The checked
runtime limits each process to four dispatch attempts. A locked ledger also
limits each inbox to four backend requests per UTC day, across restarts.
Failed backend requests count; they are not retried. Each request asks for
at most 256 output tokens and records provider usage when available. These
are request and payload limits, not an account-wide spend cap.

From the repository root, start a separate harness for each private inbox:

```sh
wake=$(mktemp -d)
export HARNESS_WAKE_DIR="$wake"
export HARNESS_WAKE_URL=http://127.0.0.1:11434/v1/chat/completions
export HARNESS_WAKE_MODEL=llama3.2
ultra run examples/harness
```

Set `HARNESS_WAKE_KEY` if the endpoint requires a bearer token. From another
terminal, using the same inbox path, submit a UTF-8 task (up to 1024 bytes):

```sh
pending=$(mktemp "$wake/task.XXXXXX")
printf '%s\n' 'Draft a handoff for the two-session isolation test.' > "$pending"
ln "$pending" "$wake/inbox.txt"  # won't overwrite a queued task
rm "$pending"
```

Replies and errors land in `result-*.json`. Failed tasks retain their claimed
input; nothing retries automatically. Create `paused` to prevent new dispatches
and remove it to resume. In-flight calls are synchronous: terminal input and
live swaps wait for them to finish. Restarting resets only the process budget, not the daily inbox ledger.
The interactive agent still uses shared scratch files; only handoffs are isolated.

Smoke test with a local mock backend:

```sh
python3 examples/harness/test_wake.py /path/to/ultra
```
