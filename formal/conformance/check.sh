#!/usr/bin/env bash
# Compare executable definitions with the verified native CLI after formal/check.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?set ULTRA to the absolute path of the verified native CLI}"
: "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to the absolute path of S3}"
work=${1:?expected a new external output directory}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work"
cli() { bench/macos.sh "$ULTRA" "$@"; }

cp formal/conformance/primitives.ultra.inc "$work/primitives.ultra"
cli run "$work/primitives.ultra" > "$work/primitives.actual"
(cd formal && lake env lean -DwarningAsError=true --run conformance/Oracle.lean "$work")
schema=examples/ultraredis/schema.ultra
# A new register domain or action needs a new enumerator.
awk '$1=="reg" || $1=="tx" {print $1, $2, $3, $4}' "$schema" > "$work/shape"
diff -u "$work/shape" - <<'SHAPE'
reg phase 0..3 0
reg aof_enabled 0..1 0
reg aof_loaded 0..1 0
reg active_conns 0..256 0
reg has_error 0..1 0
tx BEGIN_LOAD () effects(state)
tx LOAD_OK () effects(state)
tx LOAD_ERROR () effects(state)
tx START_SERVING () effects(state)
tx INIT_ERROR () effects(state)
tx CONN_OPEN () effects(state)
tx CONN_CLOSE () effects(state)
tx STOP_CLEAN () effects(state)
tx STOP_ERROR () effects(state)
SHAPE
cli check --strict-exhaustive "$schema"
cat "$schema" formal/conformance/redis.ultra.inc > "$work/redis.ultra"
cli test "$work/redis.ultra" > "$work/redis.log"
grep -q '^PASS redis_formal_edges ' "$work/redis.log"
grep '^edge ' "$work/redis.log" > "$work/edges.actual"
[[ $(wc -l < "$work/edges.expect") -eq 74016 ]]
cmp "$work/edges.expect" "$work/edges.actual"
echo 'Redis matched 8,224 register tuples × 9 transactions'

# The stock model is the example printed by the actual CLI.
cli spec > "$work/spec"
sed -n '/^reg stock /,/^inv NEVER_OVERSOLD /p' "$work/spec" > "$work/stock.ultra"
cat formal/conformance/stock.ultra.inc >> "$work/stock.ultra"
cli test "$work/stock.ultra" > "$work/stock.log"
grep -q '^PASS stock_formal_edges ' "$work/stock.log"
grep '^stock ' "$work/stock.log" > "$work/stock.actual"
[[ $(wc -l < "$work/stock.expect") -eq 147 ]]
cmp "$work/stock.expect" "$work/stock.actual"
echo 'Stock matched 21 reachable register tuples × 7 calls'

# An unrelated compilation error must never count as a rejected effect.
[[ $(wc -l < "$work/effects.expect") -eq 81 ]]
while read -r caller callee expected; do
  stem="$work/$caller-$callee"
  cat > "$stem.ultra" <<SRC
effect audit
effect net
fn child () effects($callee)
  return 1
end
fn parent () effects($caller)
  return child
end
SRC
  if cli check "$stem.ultra" </dev/null > "$stem.log" 2>&1; then
    actual=1
  else
    [[ $? == 1 ]] && grep -q 'effect contract violated in parent' "$stem.log" ||
      { cat "$stem.log" >&2; exit 1; }
    actual=0
  fi
  if [[ $actual != "$expected" ]]; then
    echo "$caller calling $callee expected $expected, got $actual" >&2
    cat "$stem.log" >&2
    exit 1
  fi
done < "$work/effects.expect"
echo 'All 81 direct call effect comparisons matched'

# Test both directions of scalar compatibility with a real enum match.
cat > "$work/enum.ultra" <<'SRC'
enum Color
  Red
  Green
end
fn other (c:Color) -> Color effects(pure)
  match c
    Red => Color.Green
    Green => Color.Red
  end
end
fn main () effects(io)
  n:i64 = other Color.Red
  println n
end
SRC
cli run "$work/enum.ultra" > "$work/enum.log"
[[ $(cat "$work/enum.log") == 1 ]]
sed 's/other Color.Red/other 1/' "$work/enum.ultra" > "$work/invalid.ultra"
if cli check "$work/invalid.ultra" > "$work/invalid.log" 2>&1; then exit 1; fi
grep -F 'expected Color, got i64' "$work/invalid.log"

# Distinct sparse tags must select the same case in either arm order.
cat > "$work/sparse.ultra" <<'SRC'
enum Color
  Red = 42
  Green = 7
end
fn forward (c:Color) effects(pure)
  match c
    Red => 10
    Green => 20
  end
end
fn backward (c:Color) effects(pure)
  match c
    Green => 20
    Red => 10
  end
end
fn main () effects(io)
  println (forward Color.Green)
  println (backward Color.Green)
end
SRC
cli run "$work/sparse.ultra" > "$work/sparse.log"
printf '20\n20\n' > "$work/sparse.expect"
cmp "$work/sparse.expect" "$work/sparse.log"
# A payload crosses the same boundary as an assignment (issue 177), and the
# tags of a declaration are distinct (issue 178).
cat > "$work/payload.ultra" <<'SRC'
enum Color
  Red
  Green
end
fn paint () -> Option<Color> effects(alloc)
  return Some(Color.Green)
end
fn main () effects(io)
  match paint
    Some(c) => println c
    None => println "none"
  end
end
SRC
cli run "$work/payload.ultra" > "$work/payload.log"
[[ $(cat "$work/payload.log") == 1 ]]
sed 's/Some(Color.Green)/Some(42)/' "$work/payload.ultra" > "$work/forged.ultra"
if cli check "$work/forged.ultra" > "$work/forged.log" 2>&1; then exit 1; fi
grep -F 'expected Color, got i64' "$work/forged.log"
sed 's/^  Green$/  Green = 0/' "$work/payload.ultra" > "$work/twice.ultra"
if cli check "$work/twice.ultra" > "$work/twice.log" 2>&1; then exit 1; fi
grep -F 'Green has the same value as Red' "$work/twice.log"

# Match Live.Examples. The positive schema has no unsafe successor.
echo 'reg score 0..10 7' > "$work/old.ultra"
cat > "$work/compatible.ultra" <<'SRC'
reg bonus 0..5 3
reg score 0..9 0
inv within score <= 7
SRC
sed 's/<= 7/<= 6/' "$work/compatible.ultra" > "$work/incompatible.ultra"
state="$work/current.uliv"
cli live init "$state" "$work/old.ultra" > "$work/start.json"
cp "$state" "$work/original.uliv"
if cli live swap "$state" "$work/incompatible.ultra" > "$work/rejected.log" 2>&1; then exit 1; fi
grep -F 'current-value invariant failure' "$work/rejected.log"
cmp "$work/original.uliv" "$state"
cli live swap "$state" "$work/compatible.ultra" > "$work/swap.json"
grep -qF '"epoch":1,' "$work/swap.json"
grep -qF '"history":1,"regs":{"bonus":3,"score":7}' "$work/swap.json"
cli live rollback "$state" > "$work/rollback.json"
cmp "$work/start.json" "$work/rollback.json"
cmp "$work/original.uliv" "$state"
echo 'Enum compatibility, payloads, distinct tags, rejection, migration and rollback matched'

# #180. Use the real loader. The helper sees its own declaration in both
# execution and the model, even if its importer defines the same name.
mkdir "$work/shadow"
cat > "$work/shadow/limit.ultra" <<'SRC'
const LIMIT = 10
fn clamp (x:i64) -> i64 effects(pure)
  return min x LIMIT
end
SRC
cat > "$work/shadow/main.ultra" <<'SRC'
use ./limit
const LIMIT = 5
reg n 0..100 0
tx T () effects(state)
  n = clamp 50
end
SRC
cp "$work/shadow/main.ultra" "$work/shadow/execute.ultra"
echo 'inv SMALL n <= 5' >> "$work/shadow/main.ultra"
cat >> "$work/shadow/execute.ultra" <<'SRC'
fn main () effects(state,io)
  T()
  println n
end
SRC
cli run "$work/shadow/execute.ultra" > "$work/shadow/native"
[[ $(cat "$work/shadow/native") == 10 ]]
if cli check "$work/shadow/main.ultra" > "$work/shadow/model" 2>&1; then exit 1; fi
grep -F 'invariant violated: SMALL' "$work/shadow/model"
grep -F 'init -> T' "$work/shadow/model"

# #176. A fresh model is safe from 0. Membership in its initial reachable
# set is sufficient but unnecessary. From 6 it is safe, from 7 it is not.
cat > "$work/resume.ultra" <<'SRC'
reg score 0..10 0
tx STEP () effects(state)
  guard score == 7
  score = 8
end
inv within score <= 7
SRC
cli check --strict-exhaustive "$work/resume.ultra"
if cli live swap "$state" "$work/resume.ultra" > "$work/unsafe.log" 2>&1; then exit 1; fi
grep -F 'unsafe continuation' "$work/unsafe.log"
grep -F 'init -> STEP' "$work/unsafe.log"
cmp "$work/original.uliv" "$state"
echo 'reg score 0..10 6' > "$work/six.ultra"
cli live init "$work/six.uliv" "$work/six.ultra" > "$work/six.json"
cp "$work/six.uliv" "$work/saved.uliv"
cli live swap "$work/six.uliv" "$work/resume.ultra" > "$work/resumed.json"
grep -F '"score":6' "$work/resumed.json"
cli live rollback "$work/six.uliv" > "$work/restored.json"
cmp "$work/six.json" "$work/restored.json"
cmp "$work/saved.uliv" "$work/six.uliv"
echo 'Resolved symbols, checkpoint successors and atomic rejection matched'

# Compare the native pair consumer with the boxed semantics, including wraparound.
cp formal/conformance/pairs.ultra.inc "$work/pairs.ultra"
cli run --verify-opt "$work/pairs.ultra" > "$work/pairs.actual"
cmp "$work/pairs.expect" "$work/pairs.actual"
echo '515 native pair observations matched'

cp formal/conformance/property.ultra.inc "$work/property.ultra"
cli run "$work/property.ultra" > "$work/properties.actual"
cmp "$work/properties.expect" "$work/properties.actual"
echo '231 finite-domain outcomes and first witnesses matched'

# #192. The new domain needs 64 bits even though its upper bound is zero.
# A one-bit encoding would turn the migrated -2 into the minimum integer.
echo 'reg x -2..0 -2' > "$work/negative.ultra"
cat > "$work/full-width.ultra" <<'SRC'
reg x -9223372036854775808..0 -1
tx STEP () effects(state)
  guard x == -2
  x = 0
end
inv nonzero x != 0
SRC
cli live init "$work/negative.uliv" "$work/negative.ultra" > "$work/negative.json"
cp "$work/negative.uliv" "$work/untouched.uliv"
if cli live swap "$work/negative.uliv" "$work/full-width.ultra" > "$work/width.log" 2>&1; then exit 1; fi
grep -F 'unsafe continuation (nonzero)' "$work/width.log"
grep -F 'init -> STEP' "$work/width.log"
cmp "$work/untouched.uliv" "$work/negative.uliv"
