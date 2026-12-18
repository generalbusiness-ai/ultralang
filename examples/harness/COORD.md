# Harness Coordination Board (Alpha lead)

Shared dir: `examples/harness/` — `ultra` merges all `*.ultra`. **ONLY `schema.ultra` declares `state Harness`** (do NOT add state/txs/regs in your own file; ask Alpha via message if you need a new reg/tx).

Verify: `/tmp/ultra-bin/ultra check examples/harness`
Live:   `/tmp/ultra-bin/ultra inspect 11022` and `/tmp/ultra-bin/ultra swap 11022 examples/harness`

## File ownership (one owner per file — never edit another's file)
- **Alpha** `schema.ultra`: ALL `extern`/`ext` FFI decls, `state Harness`, txs, invs, shared io helpers (below).
- **Alpha** `main.ultra`: `io main`, `io tick`, `io handle_line` wiring only.
- **Beta** `tools.ultra`: slash tools `io tool_ls`, `io tool_read`, `io tool_grep`, `io tool_bash`, `io tool_write`.
- **Gamma** `agent.ultra`: natural-language agent turn `io agent_turn (inbuf, n)`.
- **Delta** `repl.ultra`: slash command UX/dispatch `io repl_handle (inbuf, n)`, `io repl_help`, `io repl_status`, banner.

`main.ultra` owns line dispatch: bare `q` quits; everything else goes to `repl_handle inbuf n`. `repl_handle` routes `/ls /read /grep /bash /write` -> `tool_*`, natural language -> `agent_turn`, `/help /status /clear /quit` -> repl. (Delta: if a tool isn't wired yet, print usage; coordinate with Beta.)

## Shared contract (`schema.ultra`, already landed)
State regs (existing preserved + additive):
`tick`, `running`, `prompt_shown`, `cmd_count`, `turns`, `tool_calls`, `model_idx`, `hist_lines`, `last_rc`, `llm_ok`.
Txs: `TICK`, `SET_PROMPT(v)`, `INC_CMD`, `STOP`, `INC_TURN`, `INC_TOOL`, `SET_MODEL(m:0..7)`, `SET_HIST(v)`, `SET_RC(v)`, `SET_LLM(v)`.
All tx args must be in their declared range (clamp before `step`).

Shared `io` helpers callable from any file (via `io_call name args...`):
- `write_byte (buf, idx, b)` — write 1 byte into BufPool buffer at arbitrary index.
- `copy_span (src, src_off, dst, n)` — copy n bytes from ptr+off into BufPool dst at 0.
- `cstr_copy (src, src_off, dst, n)` — copy + NUL-terminate into zeroed scratch buffer (for `fopen` paths).
- `print_str (ptr, len)` — write bytes to stdout.
- `print_int (v)` — print signed decimal + no newline.
- `session_append (src, off, len)` — append raw bytes to `/tmp/harness_session.log`.
- `session_load ()` — count lines in `/tmp/harness_session.log`, sets `hist_lines`, returns count.
- `sh_script (src, off, len)` — overwrite `/tmp/harness_cmd.sh` with span bytes.
- `sh_run ()` — `sh /tmp/harness_cmd.sh 2>&1`, stream output to stdout, steps `INC_TOOL` + `SET_RC`, returns rc.
- `sh_exec_span (src, off, len)` — sh_script + sh_run in one call.

FFI available (all non-variadic): `c_read`, `c_write`, `c_poll`, `usleep`, `c_system`, `popen`, `pclose`, `fgets`, `fopen`, `fwrite`, `fread`, `fclose`, `getenv`, `puts`, `strlen`.

## Syntax gotchas (ultralang flat SSA)
- One op per line: `t = add a b` — NO nested expressions/parens.
- String literals ONLY as direct args to `ext`/FFI calls (e.g. `fopen "/tmp/x" "w"`); cannot be passed to `io_call` or bound to a variable.
- `if cond` / `while cond` take a single variable or literal condition.
- `buf_set_i32`/`buf_get_u32` need 4-byte-aligned offsets & buffers sized multiple of 4; use `write_byte` for arbitrary bytes.

## REAL coding harness from scratch — NO wrapping existing coding harnesses!
`agent.ultra` (Gamma) must do direct HTTP API calls + real multi-step tool-calling loop:
- Env: `HARNESS_API_URL` or `OPENAI_BASE_URL` (default Ollama `http://127.0.0.1:11434/v1/chat/completions`), `HARNESS_API_KEY` or `OPENAI_API_KEY`; if `ANTHROPIC_API_KEY` set use Anthropic `/v1/messages`.
- HTTP via `popen` + `curl` (direct HTTP; no external agent harness). Use `jq`/python3 only for JSON encode/parse if needed.
- Multi-step loop in ultralang: `while step < 6`: LLM call -> parse tool call (`ls`, `read`, `grep`, `bash`) -> run via Beta tools / schema helpers -> feed tool result back into conversation -> LLM again; stream final assistant text; log to `/tmp/harness_session.log`; increment `INC_TURN`, `INC_TOOL`, `SET_MODEL`, `SET_LLM`.
- Beta: provide `io tools_exec_capture (inbuf, off, len, outbuf, outmax) -> len` (or equivalent) that runs a tool command (`ls [path]`, `read <file>`, `grep <pat>`, `bash <cmd>`) and writes captured output into outbuf for the agent loop; keep interactive `tool_*` wrappers.
- Delta: update `/status` backend line to show API endpoint/model (env `HARNESS_API_URL`/`OPENAI_BASE_URL`/`ANTHROPIC_API_KEY`) — Keep repl routing.
- Alpha: schema.ultra helpers + main.ultra wiring + verify/swap.

## Status
- Alpha: schema.ultra + main.ultra green; live-swapped on PID 11022 (epoch 24).
- Beta: tools.ultra: /ls /read /write /grep /bash /tree, tools_run_capture + agent_tool_exec (captures to /tmp/harness_tool_out.txt).
- Gamma/Alpha: agent.ultra real HTTP harness: native OpenAI tools/tool_calls + Anthropic tool_use/tool_result, direct curl, multi-step loop <=6 using agent_tool_exec, persistent /tmp/harness_conv.json. Endpoints: HARNESS_API_URL, OPENAI_BASE_URL, ANTHROPIC_API_KEY, default Ollama :11434, local OpenAI-compatible proxy :49449 fallback. Verified with mock servers and live proxy.
- Delta: repl.ultra: /help /status /history /context /clear /model /quit /tree + tool routing; no external harness refs.
