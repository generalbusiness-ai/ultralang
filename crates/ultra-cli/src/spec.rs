//! Ultra-compact (~450-token) language specification & idiom cookbook for LLM agents.

pub const AGENT_SPEC: &str = r#"# ultralang v0 Spec (Agent-Native Flat SSA)

## Rules
- Flat lines, zero nesting, zero braces. `#` or `//` starts comments.
- Inside `fn`/`tx`, params are `@0, @1, ...`; each instruction line implicitly defines the next `@k`.
- Last instruction is the return value. Optional `end` closes blocks.
- Types: `i64`, `b1` (0..1), `u8` (0..255), `lo..hi`, 1D `[N]T`, 2D `[H,W]T` (`*` for dynamic length).
- Safe by construction: total (no unbounded loops), no pointers, `div`/`rem` forbid 0-containing divisors (use `divz` for safe 0-on-zero division).

## Pure Kernels: `fn <name> (<ty>, ...) -> <ty>`
- Broadcast ops (scalar/1D/2D): `add sub mul div divz rem mod min max eq ne lt le gt ge and or xor shl shr` (`op a b`), `neg abs not` (`op a`), `sel cond t f`, `id a`.
- Arrays: `iota n`, `fill n val`, `len a`, `rows a`, `cols a`, `at a idx [default]`, `at2 a r c [default]`, `slice a start len`.
- Stencils/transforms: `shift1 a delta fill`, `shift2 a dr dc fill`, `win_sum1 w a` (centered 0-padded 1D window sum), `win_sum2 kh kw a` (centered 0-padded 2D window sum), `rev a`, `sort a`, `keep mask a`, `where mask`, `hist a bins`.
- Reductions/LA: `sum a`, `sum_rows a`, `sum_cols a`, `prod a`, `amin a`, `amax a`, `scan_add a`, `scan_max a`, `scan_min a`, `dot a b`, `matmul a b`.
- Higher-order (all total): `map fn a`, `zip fn a b`, `fold fn init a` (scalar fn `(acc,x)->acc`), `scan fn init a`, `gen fn n`, `gen2 fn h w`, `fix max_steps fn init` (stops when `next==cur`), `call fn args...`.

## Bounded State Machines (`state`, `tx`, `inv`) — Model-Checked at Compile Time
`state <Name>` items:
- `reg <name> <lo..hi> <init>`
- `tbl <name> cap <N> cols <C>` (keyed by integer id)
- `rel <name> cap <N> arity <A>` (set of A-tuples)
- `queue <name> cap <N>` (FIFO ring)

`tx <Name> (p0:lo..hi, ...)` ops:
- All scalar ops + `call fn args...`
- `reg_get r`, `reg_set r v`
- `tbl_has t id`, `tbl_get t id col`, `tbl_put t id c0...`, `tbl_del t id`, `tbl_count t`
- `rel_has r v0...`, `rel_add r v0...`, `rel_del r v0...`, `rel_del_where r col val`, `rel_count r`
- `q_len q`, `q_full q`, `q_push q v`, `q_peek q`, `q_pop q`
- `guard cond` (aborts tx atomically if 0), `emit tag val`

`inv <Name> <pred>` (exhaustively BFS-checked):
- `no_dangling <rel> <col> <tbl>`
- `col_implies_no_rel <tbl> <col> <eq_val> <rel> <rel_col>`
- `count_eq tbl|rel|queue <name> <reg>`
- `reg_bound <reg> ==|!=|<|<=|>|>= <lit|reg>`
- `count_bound tbl|rel|queue <name> ==|!=|<|<=|>|>= <lit>`

## Idiom Examples
```
fn life ([H,W]0..1) -> [H,W]0..1
win_sum2 3 3 @0
sub @1 @0
eq @2 3
eq @2 2
and @0 @4
or @3 @5
```
```
fn step_max (i64, i64) -> i64
add @0 @1
max @2 0

fn kadane ([N]i64) -> i64
scan step_max 0 @0
amax @1
```
```
state IRC
tbl clients cap 8 cols 1
rel members cap 16 arity 2
tx CONNECT (c:0..7)
tbl_put clients @0 1
tx JOIN (c:0..7, ch:0..3)
tbl_has clients @0
guard @2
rel_add members @0 @1
tx DROP (c:0..7)
rel_del_where members 0 @0
tbl_del clients @0
inv no_ghosts no_dangling members 0 clients
```
"#;
