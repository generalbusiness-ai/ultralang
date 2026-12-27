# RFD 0069 · Zero-cost nominal types

## Proposal

Give an integer a type whose identity comes from its declaration. A frame number and a height can both fit in one `i64`. If a caller swaps them, the compiler should point at the call. The machine should execute the same instructions as it would for two plain integers. The syntax below is proposed.

```
type Frame = distinct i64
type Height = distinct i64

fn above_ground (at:Frame, y:Height) effects(pure)
  at.raw >= 0 && y.raw > 0
end

fn main () effects(pure)
  at = Frame(3)
  y = Height(12)
  return above_ground at y
end
```

`above_ground y at` must fail on the first argument with `expected Frame, got Height`. So must `above_ground 3 12` with `expected Frame, got i64`. A literal has no special permission to cross the boundary.

## Why

In [UltraEngine](../../pkg/UltraEngine/runtime/program/model.ultra), `program_key` accepts seven numbers after the program. In a 16-frame scene, setting Y to 12 at frame 3 and setting Y to 3 at frame 12 both passed the compiler and the runtime checks. Each call made a valid, different animation.

Today's `p.key(actor, state, slot, Property.Y, 3, Keyframe.Linear(12))` gives the property and the key distinct types. Playback reads ordinary numeric tracks. The role, state, slot and frame are still interchangeable integers. Making each one an enum with a payload works for type checking, but constructing even a single-case `Frame.At(3)` required `effects(alloc)` in a probe using [the compiler at 0297c2be](https://github.com/leostera/ultralang/tree/0297c2be3015bcdcebeb7a834ee40462c199af2b). An identifier should also work in a pure function, a typed array or a tight loop.

[Typed actor references](RFD0007-typed-actor-protocols.md) provide a useful precedent. Check the identity while the compiler knows the type, then pass a scalar to the backend.

## Construction and use

* `type Name = distinct T` introduces a fresh type at module scope. Initially `T` is one built-in signed or unsigned integer width. Exclude floats, pointers, references, type parameters and other distinct types. Parse `distinct` in this position only.
* `Name(x)` takes exactly one value of the underlying integer type. An integer literal must fit. A variable of another width must first be stored as `T` using the ordinary integer rules. `x.raw` exposes the underlying integer. Both operations are pure, evaluate their operand once and preserve its bits. Neither adds a runtime tag or check.
* Copy, pass, return and compare values of the same nominal type directly. Equality and ordering use the signedness of `T`. A nominal value cannot stand in for a condition, index, count, shift amount, numeric pattern or arithmetic operand. Use `at.raw + 1` and wrap the result explicitly. Type-specific functions can name meaningful operations such as advancing a frame.
* A nominal type accepts only its own values in assignments, calls, returns, fields, branches, pattern bindings and generic substitutions. The numeric-width and payload-free enum exceptions in [RFD 0067](RFD0067-a-value-fits-one-type.md) do not bypass this rule. Two imports of the same declaration through different paths agree. Identically spelled declarations in different modules remain distinct. Diagnostics qualify both names when needed.

A constructor makes the unit explicit. It cannot tell whether `Frame(12)` was the author's intention. Nor does a `Frame` guarantee membership in a particular shot. Check that at the point where the shot length is known. A validated or opaque constructor would be a separate feature.

## Storage and boundaries

A nominal value occupies exactly the size and alignment of its underlying integer, including in a struct, an array or a vector. Zero-initialized storage contains the nominal value with all bits zero. Every bit pattern is valid. `Vec<Frame>` cannot become `Vec<Height>` or `Vec<i64>` by assignment, indexing or generic inference. Preserve the type on loads and check it on stores. Support nominal map keys only where the underlying key type is supported, using the same equality and hashing. An absent entry follows the existing zero-value rule.

Keep the qualified declaration identity and representation in type checking, generic instantiation, public signatures, diagnostics and cached interfaces. Two instantiations with equal storage may share code after all type-dependent operations have been resolved. Lower construction and extraction to the existing scalar value. No implicit allocation, extra call, dispatch, conversion, tag field, runtime type table or new effect is permitted. The cost of evaluating an operand remains visible in the caller’s effects.

For the first version, use ordinary integers at external entry points, C layouts, raw pointer operations, GPU kernels and model or live-schema boundaries. Reject nominal types in those positions with a diagnostic showing where to wrap or unwrap. For example, a Wasm export can take `i64` and call a typed helper with `Frame(n)`. Keep the register and transaction rules of [RFD 0064](RFD0064-ranges-belong-to-the-model.md). A future live interface must treat a change from `Frame` to `Height` as a contract change even when their machine representations agree.

## Alternatives and cost

Descriptive parameter names and named arguments help readers but cannot distinguish an existing height variable supplied as a frame. An alias also lets the mistake compile. A struct or a payload enum expresses the distinction today and remains a good choice for compound data. A nominal scalar avoids making allocation part of its contract.

Explicit construction adds code at import, arithmetic and serialization boundaries. Overuse can turn straightforward math into a series of `.raw` conversions. Start with identifiers, time units and coordinates that have caused real confusion. Keep ordinary loop counters as numbers.

## Acceptance evidence

1. Run paired positive and negative programs through `ultra` and `ultrac`. Exercise two same-width units, imported names, literals at each width limit, mixed comparisons, branch joins, fields, generic functions, vectors, arrays and maps. Check that the swapped call points at the offending argument and names both types.
2. Compare a pure frame loop against its integer equivalent at identical optimization settings. Use the same public integer entry points. Compare native function bodies and Wasm instructions without source capsules or debug metadata. Confirm identical sizes, alignment, strides, calling convention and allocation counts. Exercise both signed and unsigned comparisons and operand side effects.
3. Build existing sources unchanged, including the compiler and both apps. Time uncached self-builds and a migrated animation workload with interleaved controls. Report compilation cost separately from runtime cost. Check that editing a public nominal type invalidates consumers even if its width is unchanged.

## Open question

Should the first version also allow a nominal integer as the key of a `match` with explicit nominal constants? Until the pattern rules are settled, match on `value.raw` for numeric cases.
