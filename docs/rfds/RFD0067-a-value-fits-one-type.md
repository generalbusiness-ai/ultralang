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

## Arrays

```
fn main () effects(io)
  rows = vec_new<u8[]> 3
  for y in 0..3; vec_push rows (array u8 4); end
  rows[1][2] = 7
  println rows[1][2]    // 7
  a = array i64 3
  a[0] = "x"            // error: element type mismatch: expected i64, got str (an array holds numbers: use vec_new<str>)
end
```

* `array T n`, `stack_array T n`, `T[]` and `[T; n]` hold numbers. So do `bytes` and the memory behind a `ptr`.
* Text, objects and other arrays go into a vector. `Node[]` and `array Node 8` are errors that name it. Before, both compiled and meant `i64[]`.
* What is read from an array is a number and never stands for an object.
* Some memory has to hold an address: the arguments of a C function, a structure that C reads, a block that threads share. The program writes the address out, `args[1] = ptr_cast(u8, node)`, and `ptr_cast(Node, args[1])` gives the object back.

## Why

A table of 20 kinds of values against 16 declared types, in 10 places where a value can go, showed what the compiler accepted. An enum without values took anything and went anywhere: `show 7` printed the first case, and `b:bytes = Color.Red` compiled.

Of the 1,165 programs, modules and test files in the repository, 8 used an enum in a way that is an error now or kept its values in fields declared as `i64`. Those fields and parameters have the type of the enum now.

Arrays took everything too. After `rows[y] = array u8 16`, `rows[1][1] = 7` wrote byte 8 of the row, because the item had lost its type, and `a[0] = "text"` followed by `n:Node = a[0]` read the text as a `Node`. In 39 files an array held text, objects or other arrays: windows with their event queues, the meshes of UltraEngine, jobs of worker threads, arguments of C and GPU functions. They use vectors now, or write out the address that C needs.
