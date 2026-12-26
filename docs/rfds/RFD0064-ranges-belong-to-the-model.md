# RFD 0064 · Ranges belong to the model

## Decision

Two things have a range: a register, and a parameter of a transaction. They are what `ultra check` explores.

```
reg level 0..3 0

tx SET (to:0..3) effects(state)
  level = to
end
```

Only transactions change the registers that transactions or invariants use, together with the functions that nothing but transactions calls. Tests may set them, to prepare a state. The public functions of the program's own file count as called from outside, because a browser or another program can call them; a function of an imported module counts when the program uses it.

Everywhere else stands a type. A range on a function's parameter or result, on a field, a variable or a type argument is an error that says to write `i64`. So is anything else that is no type, such as `k:5`.

`x:i64` means what `x` means. The interval check, which used to look at functions whose types were all written out, is removed.

A constant that an operator cannot take is an error on its line: a divisor 0, and now a shift outside 0..63.

## Why

The compiler parsed `fn f (k:0..3)`, `hp:0..100` in a struct and `k:0..3 = x`, and kept none of these promises: `hp` could hold 200. Only the interval check read some of them, and only in functions made of numbers with every type written out: 485 of the 15,070 functions in this repository. For those it demanded proof that a divisor is not 0 and that a shift is within 0..63, so `fn rest (a:i64, b:i64) -> i64` was rejected where `fn rest (a, b)` was accepted.

No program here declared a range outside the model. History shows guards added to satisfy the check, and no mistake that it found.

`ultra check` explores what transactions do. When `main` set a register of the model, the check still reported `exhaustive:true`, and the program broke its own invariant. Six browser examples changed registers of their model in ordinary functions, mostly by accident: `score = reg_get score` was meant to make a local copy, but registers are visible by name, so it wrote the register.

## Alternative

Every range could be enforced: a comparison at each call, return and store. That is a promise worth making only if programs want it, and none did. Since a range is an error now, enforcing it can still be added without changing the meaning of an existing program.

## Cost

`ultrac build` no longer parses the program a second time. A self-build takes 11.8 billion instructions instead of 12.3. `std/scalar_check` and `std/interval`, 862 lines, are gone.
