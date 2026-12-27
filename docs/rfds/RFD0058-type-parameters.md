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

Every program starts with two enum declarations.

```ultra
enum Option<T> { Some(T), None }
enum Result<T, E> { Ok(T), Err(E) }
```

The names `Some`, `None`, `Ok` and `Err` are short ways to write their cases. Both `x:Option<i64> = Some(0)` and `x = Option<i64>.Some(0)` say that a value is present. A function of `Option` can use `T`, just as a function of `Tree` can. The compiler still checks unused results, propagates failures with `?` and runs `errdefer` on a failure.

## Why

Of the issues found so far that were language bugs, 22 of 47 were a value of one type read as another. 110 of 164 programs keep something other than numbers in a plain `vec`, which has no element type. Both come from the same gap: data that the built-in types don't cover had to be declared as numbers.

A plain `vec` used to take anything and to give back numbers. After `vec_push names "ann"`, `println names[0]` printed an address, and a list of numbers passed for a list of text ended the program with a crash.

The old compiler had a separate table for collections and outcomes. It could forget which enum a map key belonged to and had two sets of rules for patterns. Keeping those tables and patching each mistake would leave the same problem for the next type.

## How it works

`struct Pair<A, B>` adds no type to the program, only a description. The first use with new types makes a struct or enum of its own: same fields, with the names standing for the given types while the fields are laid out. From there on it is an ordinary type with its own size, alignment and errors, so the rest of the compiler and every backend stay as they are, and a use costs nothing at run time.

* A field that holds a `Pair<u8, u16>` inside a C struct has the 4 bytes that two such fields need.
* A type that uses itself with ever larger types (`struct Grow<T> (next:Grow<Vec<T>>)`) is an error, found when types nest 16 deep.
* A description is also checked once by itself, so `struct Pair<A, B> (a:A, b:C)` is an error in a program that never uses it.
* A function is compiled once for each combination of types that the program calls it with, from the same lines of source. The calls inside are decided then, so `largest` on numbers is the loop that one would write by hand. A function that calls itself with ever larger types is an error.
* A function that is never called has only its header checked. Its body has no meaning before the types are known.
* In the model checker every value is an integer, so there the names stand for `i64`.
* `>>` closes two open type argument lists in `Vec<Pair<i64, Vec<i64>>>` and `width<_Local<i64>>()`. A `<` immediately after a generic function or capitalized type name opens a list. The first letter of a private type name follows its leading underscore. In `v.len<8>>1` or a comparison with a local variable such as `_N<8>>1`, `>>` remains a shift.

### How an instance is stored

The [front end](../../lib/compiler/ir.ultra) reads the two prelude declarations with the same tokenizer, header and case parser as source declarations. Embedding the declarations lets the standalone compiler and the in-memory checker agree without reading files. A bare `None` can leave its type argument open until an assignment or branch supplies it. The compiler distinguishes an open argument from an explicit `i64`.

The instance table indexes the declaration and its ordered arguments. It also holds `Vec<T>` and `Map<K, V>`. A plain `vec` and `Vec<i64>` select the same specialization. The runtime still has operations for these two collections. A map keyed by a scalar enum stores numeric keys and preserves their declared type when iterating.

1. An enum of constants keeps its numeric values. Empty cases of a payload enum share immutable records by discriminant and width. All instances of `Option` share the same `None`, so `?` can pass it from `Option<bytes>` to `Option<i64>` or back.
2. A single case that holds one word is that word. When exactly one case holds a single reference and all others are empty, the reference itself distinguishes that case from the static records. This leaves zero available as a payload. A nested enum could already hold the address of such a record, so the compiler keeps an outer tag in that case.
3. Other payloads use a tagged record. A bounded optimization in shared IR carries the two words of a small producer as separate locals if every use reads just the tag or payload. It checks definitions, uses, branch targets and argument staging before inlining. This covers ordinary cases, `match`, `unwrap_or` and short chains of `?`. It preserves the existing calling convention. Escaping records, larger bodies and unsupported control flow keep their storage. Effects are checked before this optimization, so a source-level allocation may still require `alloc`.

Always boxing would simplify access at the cost of a fresh allocation per call. A two-register calling convention would cover more calls but would require coordinated changes to all targets and to indirect calls. The shared optimization limits code growth and lets the existing backends handle the same instructions.

## Measurements

The original type parameter measurements for compiling the compiler were 13.31 to 13.35 billion instructions against 13.32, 569 MB of memory.

The repository kept text or objects in a plain `vec` in 220 files. Naming the items takes 0.13% more tokens in the 64 example, package and site files among them, and building the compiler still takes 11.86 billion instructions.

### Returning a value or an error

[The small return benchmark](../../bench/small_returns.ultra) calls a function 100 million times. One call in eight returns an error. Both cases contribute to the checksum `4375000050000000`. On an M1 Ultra, five alternating warm runs of the native executable gave these medians. The baseline uses the same program built with `da78e9d8`.

| Build | Elapsed | Instructions | Peak resident memory |
| --- | ---: | ---: | ---: |
| Baseline | 0.48 s | 6.42 billion | 1,527 MiB |
| With scalar replacement | 0.15 s | 1.81 billion | 1.44 MiB |

Build each copy with the corresponding verified CLI. Measure execution with `/usr/bin/time -l bench/macos.sh "$binary"` using the [benchmark setup](../../bench/README.md). The figures include the launcher and exclude compilation. The [IR tests](../../tests/compiler/small_returns_test.ultra) also check that storing a result in an object keeps the storage it needs.

The [example comparison](../../bench/adt/README.md) measures whole programs. The rate limiter, task queue and HTTP router together went from 6,331 to 6,003 Ultra tokens and from 10,592 to 9,905 tokens with the agent tokenizer. The rewrite also removes parallel fields and shares parsing code, so the difference includes those changes.
