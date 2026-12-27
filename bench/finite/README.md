# Finite property checks

When a sale increases by one cent, can the commission go down? Run
`ultra test bench/finite/main.ultra` for two native tests. Run
`ultra run bench/finite` to print the first regression. The correct function
passes all three million inputs. Its faulty replacement loses 6,399 cents
on a tier 2 sale that increases from 79,999 to 80,000 cents.

Import `std/property` and define a type with a static `holds` method.

```ultra
use std/property

enum Ascending { Rule }

fn Ascending.holds (x, y) -> bool effects(pure)
  x < y
end

test disjoint_intervals
  match check_pairs<Ascending> (finite 0 2) (finite 3 8) 18
    Verified(n) => assert_eq n 18
    _ => assert 0
  end
end
```

`finite lo hi` includes both endpoints. `check_pairs<P>` increments the
second argument first. `check_values<P> (finite lo hi) budget` takes a
one-argument predicate. Both stop at the first counterexample.

| Result | Meaning |
| --- | --- |
| `Verified(n)` | All n inputs passed. |
| `Counterexample(n, input)` | Input number n failed. For pairs use `input.first` and `input.second`. |
| `Incomplete(n)` | The budget ran out with inputs still unchecked. |
| `Invalid(reason)` | A domain was missing or reversed, the budget was negative, or the predicate returned a value outside 0 and 1. |

The predicate must terminate on each input. The compiler enforces the
pure call boundary, including rejection of calls requiring the trap effect.
The budget bounds evaluations and cannot interrupt a nonterminating call.

[The Lean model](../../formal/Ultra/Semantics/Property.lean) proves coverage,
the position of the first counterexample, and the budget rule assuming a
total predicate. The executable tests check the native implementation.
