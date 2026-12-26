# RFD 0062 · Recursive fibers

## Decision

A fiber may loop over itself when the loop does nothing but hand the items on:

```
struct Tree (l:Tree, v, r:Tree)

fiber walk (t:Tree) -> i64 effects(alloc)
  if t == 0; return; end
  for x in walk(t.l); yield x; end
  yield t.v
  for x in walk(t.r); yield x; end
end

fn main () effects(io)
  t = alloc Tree
  t.v = 2
  t.l = alloc Tree
  t.l.v = 1
  for x in walk(t); print "{x} "; end   // 1 2
end
```

It works wherever a fiber works: in `for`, with `fiber_new`, for the items of a type of its own (`fiber Tree.each`), with type parameters. It needs `effects(alloc)`.

A loop that does more, such as `yield x + 1`, is an error, and so are two fibers that loop over each other. Both messages say what to do.

## Why

A `for` loop over a fiber gets a copy of the fiber's code, which is why it costs no calls and no memory. A fiber cannot be copied into itself, so a tree walk needed a stack kept by hand. Stepping a recursive fiber with `fiber_new` worked, but every item was passed up through all levels.

## How it works

The compiler turns the recursion into a loop with a stack. In place of the inner loop, the fiber saves the variables that are needed after it, takes the new arguments and starts again. Where it would end, it takes back what was saved last and goes on behind that loop.

* A loop that is the last thing the fiber does saves nothing. Walking a list this way needs no memory.
* The stack is made when something is saved for the first time.
* The result is an ordinary fiber. Everything that handles fibers, and all targets, stay as they were.
* The depth is limited by memory, not by the machine's stack.

## Measurements

In-order sum over a tree on an M-series Mac, best of three:

| tree | recursive fiber | stack by hand | recursive function | recursive with `fiber_new`, before |
|---|---|---|---|---|
| 1,000,000 nodes, balanced | 1.9 ms | 2.2 ms | 2.1 ms | 110 ms |
| 3,000 nodes, only left children | 0.012 ms | 0.012 ms | 0.020 ms | 67 ms |
| 3,000 nodes, only right children | 0.003 ms | 0.008 ms | 0.003 ms | 67 ms |

596 random recursive fibers gave the same 145,000 items as recursive functions with the same body, in `for`, with an early `break`, nested and stepped by hand. 190 of them also ran in the interpreter, on x86-64 and as WebAssembly.
