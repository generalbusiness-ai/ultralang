# RFD 0067 · A value fits one type

## Decision

A value goes only where its own type is wanted. The compiler reports every other combination where it is written, with both types in the message. There are no conversions that a program doesn't spell out, with two exceptions that lose nothing:

* A number goes where a number of another width is wanted. A constant that doesn't fit is an error.
* A case of an enum without values can be used as a number.

`vec` is the short name of `Vec<i64>`, so a plain `vec` holds integers only (RFD 0058).

## Enums

```
enum Color
  Red
  Green
end

const NAMES = ["red", "green"]

fn other (c:Color) -> Color effects(pure)
  match c
    Red => Color.Green
    Green => Color.Red
  end

fn main () effects(io)
  c = Color.Green
  println NAMES[c]      // green
  println (other c)     // 0
  other 1               // error: argument type mismatch in call to 'other': expected Color, got i64
end
```

* A number, a value of another enum, text or an object never stands for a case. So a `match` that covers every case really covers every value.
* `c += 1` and `c = n` are errors for a `Color`. Two enums can't be compared.
* The type of the matched value alone says which cases there are. On a `Color` the arms name its cases and have to cover them, or end with `_`. On a number, `Color.Red` is a constant like any other, and a `match` that gives a value needs `_`.
* A program makes a case out of a number by matching it, which also says what happens to numbers that are no case:

```
fn color_of (n) -> Color effects(pure)
  match n
    Color.Green => Color.Green
    _ => Color.Red
  end
```

Two forms are gone. `match n Color` named the enum in the `match`, which hid that `n` could be anything: with `n = 7` no arm ran and the result was 0. And the first arm no longer decides that a number is meant as an enum.

A transaction still checks the parameter `m:Mode` when it runs, because a caller from outside of the program can pass any number.

## Why

A table of 20 kinds of values against 16 declared types, in 10 places where a value can go, showed what the compiler accepted. An enum without values took anything and went anywhere: `show 7` printed the first case, and `b:bytes = Color.Red` compiled.

Of the 1,165 programs, modules and test files in the repository, 8 used an enum in a way that is an error now or kept its values in fields declared as `i64`. Those fields and parameters have the type of the enum now.
