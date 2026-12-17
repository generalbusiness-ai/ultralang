//! Ultra-compact (~450-token) language specification & unrelated idiom examples for LLM agents.

pub const AGENT_SPEC: &str = r#"# ultralang v0.2 Spec (Agent-Native Flat SSA)

## Rules
- Flat lines, zero nesting, zero braces. `#` or `//` starts comments.
- Bind values with `x = op a b` (or omit `x =` for the final return value / side-effect lines).
- Params are named in headers: `fn f (a:[N]i64) -> i64`, `tx T (id:0..7)`.
- Last instruction is the return value. Optional `end` closes blocks.
- Types: `i64`, `b1` (0..1), `u8` (0..255), `lo..hi`, 1D `[N]T`, 2D `[H,W]T` (`*` for dynamic length).
- Safe by construction: total (no unbounded loops), no pointers, `div`/`rem` forbid 0-containing divisors (use `divz` for safe 0-on-zero division).

## Pure Kernels: `fn <name> (p0:<ty>, ...) -> <ty>`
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

## Unrelated Toy Examples
```
fn scale_clip (xs:[N]i64) -> [N]i64
a = mul xs 2
b = min a 100
max b 0
```
```
fn acc_mul (acc:i64, x:i64) -> i64
p = mul acc x
add p 1

fn poly_fold (xs:[N]i64) -> i64
fold acc_mul 1 xs
```
```
state Pool
reg open 0..8 0
tbl jobs cap 8 cols 1
tx ADD (id:0..7)
ex = tbl_has jobs id
ok = not ex
guard ok
tbl_put jobs id 1
c = reg_get open
n = add c 1
reg_set open n
inv synced count_eq tbl jobs open
```
"#;
