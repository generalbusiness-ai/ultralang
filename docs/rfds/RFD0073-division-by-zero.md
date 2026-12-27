# RFD 0073 · Division by zero stops the program

## Decision

`a / b` and `a % b` end the program when `b` is 0. The message names the line, and the exit status is 1. Where the compiler can tell that the divisor is 0, the program doesn't compile.

```
fn share (total, parts) effects(trap)
  return total / parts

fn main () effects(io)
  println (share 12 4)  // 3
  println (divz 12 0)   // 0
  println (share 12 0)  // division by zero at line 2
end
```

* In a test only that test fails, and the next one runs. On WebAssembly the program traps.
* `divz a b` is the quotient, and 0 when `b` is 0. A program that wants the 0 says so.
* A function that divides by a variable declares `trap`, or `io`, which includes it. Division by a constant needs no effect, also when a variable holds the constant: after `n = 10`, `x / n` is `effects(pure)`. `divz` needs none either.
* These don't compile: a divisor that is the constant 0, a variable that is only ever 0, `100 / i` in the first round of `for i in 0..n`, and a division by 0 in a `const`.
* A kernel has no way to stop. There `/` and `%` take a constant divisor, and the error for any other names `divz(a, b)` and `a - b * divz(a, b)`.
* `f64` and `f32` keep the rules of IEEE 754: `1.0 / 0.0` is infinite.
* In a transaction or an invariant, `ultra check` reports `div_by_zero` or `rem_by_zero` with the shortest way to it, as it did before.

## Why

Both operators gave 0 on every target. An average over no items was 0, a hash table without buckets put every key into bucket 0, and nothing said so. The model checker called the same division an error, so a program and its model disagreed.

`trap` was already the effect of a division by a variable. Now the effect says what happens.

## How it is compiled

Before each division by a variable the front end writes a jump that is taken when the divisor is 0. The jumps of one function lead to one block behind its last `return`, which knows the line of each. A division itself stays one instruction.

Before inlining, a pass in the shared optimiser removes the tests that can't fail. A divisor isn't 0 when

* the same value was tested before on every way to the division,
* a comparison on the way excludes it, as in `if n > 0` or `while b != 0`,
* it starts at a positive constant and only counts up.

A failure block that no jump leads to goes away. The call in it never returns, so a function without other calls still needs no stack frame.

## Cost

Over the 96 kernels of the speed index, programs need 0.16% fewer instructions than before, because the code for a remainder no longer computes a 0 for the divisor 0. Only `area` needs clearly more, 2.6%.

A first version cost `area` 20%, because the call in the failure block gave the function a stack frame. A version with the check next to every division cost the kernels 0.6% on average, and `rotation` 16%.

930 random programs full of divisions, compiled for five targets, agree with a model of the rules written in Python in all of their 81,432 calls. Earlier runs found two mistakes in the optimiser, which are fixed.

## Alternatives

* **`a / b` gives an `Option`.** Every average and every index into a hash table would have to be matched. A program that wants to handle the case writes `if n != 0`, and that also removes the test.
* **Leave it to the processor.** x86-64 stops with a signal that says nothing about the line. ARM64 and RISC-V don't stop at all.
