# RFD 0058 · Type parameters

## Decision

Structs, enums, functions and fibers can have type parameters. A program describes its own data with them, and the language gets no further built-in container types.

```
struct Pair<A, B> (a:A, b:B)

enum Tree<T>
  Leaf
  Node(Tree<T>, T, Tree<T>)
end

fn sum (t:Tree<i64>) -> i64 effects(read)
  match t
    Leaf => 0
    Node(l, x, r) => sum l + x + sum r
  end

fn main () effects(io)
  p = alloc Pair<i64, str>
  t = Tree.Node(Tree<i64>.Leaf, 5, Tree.Leaf)
  println "{sum t} {size_of Pair<u8, u16>}"   // 5 4
end
```

* A parameter is a name that starts with a capital letter. It stands for any type: numbers of every width, text, structs, enums, collections, other uses of the same type.
* Every use names the types: `Pair<i64, str>`. `Pair` alone is an error that says how many types are missing.
* A case of an enum doesn't have to name them when they are already written down: in the type of the variable, field, parameter or result that the value goes to, or in the values that the case holds. The compiler looks at nothing else, so `t = Tree.Leaf` is an error that asks for `Tree<..>.Leaf`.
* `Pair<i64, str>` and `Pair<i64, i64>` are different types. Passing one for the other is an error, and so is text for an `A` that stands for `i64`.

A function names the types it leaves open after its name. A function that belongs to a type knows the names of that type:

```
fn largest<T> (v:Vec<T>) -> T effects(read)
  best = v[0]
  for x in v; if x > best; best = x; end; end
  best

struct Stack<T> (items:Vec<T>)

fn Stack.new () -> Stack<T> effects(alloc)
  s = alloc Stack<T>
  s.items = vec_new<T>
  s

fn Stack.push (self, x:T) effects(alloc)
  vec_push self.items x

fn main () effects(io)
  s = Stack<str>.new
  s.push "pen"
  s.push "ink"
  println (largest s.items)   // pen
end
```

* A call says nothing about the types when its arguments do: `largest s.items`. A result decides them too, when the place it goes to has a type: `s:Stack<str> = Stack.new`. Otherwise the call names them: `Stack<str>.new`, `empty<i64>`. A call that leaves a type open is an error that asks for it.
* The body may do with a `T` whatever the type it stands for can do: add, compare, print, index, call `T.new`. There are no constraints to declare. When a type can't do it, the error names the line in the body and the types: `cannot add strings with + (use fmt "{a}{b}") (in twice<str>)`.
* Operators, `for`, printing and `vec_sort` find the functions of a type with type parameters like those of any other type.
* A function with type parameters can only be called. It has no address and can't be `main` or a kernel.

A vector has one type of item as well, and `vec` is the short name of `Vec<i64>`:

```
fn main () effects(io)
  ages = vec_new
  vec_push ages 31
  names:Vec<str> = vec_new
  vec_push names "ann"
  println "{names[0]} {ages[0]}"   // ann 31
  vec_push ages "bob"              // error: element type mismatch: expected i64, got str (declare the elements: vec_new<str>)
end
```

* `vec_new` makes a vector for the place it goes to: a variable, a field, a parameter, a result, or an item of another vector or map. `vec_new<str>` names the type where no place does. Without either, the vector holds integers.
* `vec` and `Vec<str>` are different types, so one can't be passed for the other.
* An item of a `vec` is an integer: it has no fields and no `.len`, and it can't be used as text.
* The last expression of a function has to fit the type of its result, like the value of a `return`.

`Option` and `Result` become ordinary enums in the next step of #131.

## Why

Of the issues found so far that were language bugs, 22 of 47 were a value of one type read as another. 110 of 164 programs keep something other than numbers in a plain `vec`, which has no element type. Both come from the same gap: data that the built-in types don't cover had to be declared as numbers.

A plain `vec` used to take anything and to give back numbers. After `vec_push names "ann"`, `println names[0]` printed an address, and a list of numbers passed for a list of text ended the program with a crash.

The alternative was one more built-in type for each case, as `Option`, `Result`, `Vec` and `Map` are today. Each has its own code in the compiler, its own error texts and its own section in the manual. A type parameter is one rule for all of them.

## How it works

`struct Pair<A, B>` adds no type to the program, only a description. The first use with new types makes a struct or enum of its own: same fields, with the names standing for the given types while the fields are laid out. From there on it is an ordinary type with its own size, alignment and errors, so the rest of the compiler and every backend stay as they are, and a use costs nothing at run time.

* A field that holds a `Pair<u8, u16>` inside a C struct has the 4 bytes that two such fields need.
* A type that uses itself with ever larger types (`struct Grow<T> (next:Grow<Vec<T>>)`) is an error, found when types nest 16 deep.
* A description is also checked once by itself, so `struct Pair<A, B> (a:A, b:C)` is an error in a program that never uses it.
* A function is compiled once for each combination of types that the program calls it with, from the same lines of source. The calls inside are decided then, so `largest` on numbers is the loop that one would write by hand. A function that calls itself with ever larger types is an error.
* A function that is never called has only its header checked. Its body has no meaning before the types are known.
* In the model checker every value is an integer, so there the names stand for `i64`.
* `>>` closes two lists of types when a `<` stands right behind a name with a capital letter: `Vec<Pair<i64, Vec<i64>>>`. In `v.len<8>>1` it is still a shift.

## Measurements

Compiling the compiler takes the same time with and without this change: 13.31 to 13.35 billion instructions against 13.32, 569 MB of memory.

The repository kept text or objects in a plain `vec` in 220 files. Naming the items takes 0.13% more tokens in the 64 example, package and site files among them, and building the compiler still takes 11.86 billion instructions.
