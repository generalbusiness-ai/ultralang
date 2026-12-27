# Why an exhaustive match needs a typing theorem

An Ultra function receives a color and returns 10 for red or 20 for green. Can it return zero?

```ultra
enum Color
  Red
  Green
end

fn show (c:Color) effects(pure)
  match c
    Red => 10
    Green => 20
  end
end
```

The answer depends on a property of every caller. Whenever control enters the match, the word representing `c` has to be a declared discriminant of `Color`. Checking the two arm labels establishes only half the argument.

## A resolved expression language

[Scalar.lean](../Ultra/Semantics/Scalar.lean) begins after resolution. A type is either a 64-bit integer or a payload-free enum declaration with a name and a list of distinct 64-bit tags. Assume names uniquely identify declarations. Every variable reference is an index into a stack of bindings. The newest slot has index zero. Match arms are indexed in declaration order after resolving labels. The list of tags can be sparse or unsorted.

The evaluator uses the same untagged word representation for both types. Integer addition wraps modulo 2⁶⁴. A conditional chooses the first branch when its condition is nonzero. The checker visits both branches and requires equal result types. A match looks up the input word in the declaration's table and evaluates the corresponding arm. Failure to find a slot or an arm is explicit in the evaluator.

Write Γ for the list of static types and ρ for the list of runtime words. A word fits an integer slot unconditionally. It fits an enum slot exactly when it belongs to that declaration's tag list. The predicate `EnvFits Γ ρ` requires a fitting word for each declared slot. A binding uses the directional conversion rule of [RFD 0067](../../docs/rfds/RFD0067-a-value-fits-one-type.md). A case can flow into an integer slot. A number cannot flow into an enum slot, even if it happens to equal a valid discriminant.

## The theorem

For every resolved expression e in this fragment and every environment, [`Scalar.sound`](../Ultra/Semantics/Scalar.lean) establishes

```text
infer Γ e = some T     EnvFits Γ ρ
──────────────────────────────────────────
∃ v, eval ρ e = some v ∧ Fits T v
```

The proof proceeds by structural induction. At a binding, the induction hypothesis produces a fitting word. The conversion lemma `coerce_fits` supplies the premise for extending the environment. At a match, the input's type yields membership in the discriminant table. Its index is therefore strictly smaller than the table length. The checker requires precisely that many branches and checks every one. Applying the induction hypothesis to the indexed branch yields the result. The separate theorem `match_covered` identifies the selected label with the runtime word.

This proof establishes termination and value safety for the finite expression trees in the model. It does not include loops, calls, dynamic allocation, mutable memory, parser correctness or machine-code generation.

## Which arm is selected?

Coverage alone says that some arm applies. The stronger question is whether the selected arm belongs to the case that was constructed. Encode index i as its word, then look up that word in the tag table. The theorem `case_roundtrip_iff` proves that this recovers every original index exactly when the table has no duplicate words. If two indices encode the same word, the lookup has only one answer for both. Conversely, with unique tags, the first occurrence of the word at i is i itself. The theorem `case_dispatch` lifts this fact to evaluation in any environment.

[Issue 178](https://github.com/leostera/ultralang/issues/178) records the native behavior at `b28dbb5b`. With both red and green assigned 42, `show Color.Green` returns 10. Reversing the arms returns 20. With distinct tags 42 and 7, both orders return 20. The Lean witness `duplicate_tags` demonstrates the loss of identity before any execution of the selected branch. A resolver must establish uniqueness to justify ordering the arms by declaration.

## Crossing a constructor boundary

The checker learns the type of a binding from the selected constructor. In `Packet<Color>.Data(3, Green)`, for example, a pattern `Data(_, c)` discards the first field and binds `c` to a `Color`. An earlier `Data(n, c) if n > 0` arm takes priority only when its guard succeeds. A guard alone does not cover the constructor.

[GenericADT.lean](../Ultra/Semantics/GenericADT.lean) uses a list of field types per resolved constructor. The executable check handles arbitrary arity. Given the local typing rule for a field, `constructor_sound` proves that each operand evaluates to a value of its declared type. An ignored binder drops a type and value together. The theorem `select_sound` shows that coverage of the declared signatures supplies a first enabled arm with well-typed bindings, for any total guard predicate.

[Payload.lean](../Ultra/Semantics/Payload.lean) instantiates these rules with scalar expressions. The theorem `bind_sound` proves that the selected body executes under the extended environment and its result has the declared type. `Option`, `Result` and [the sparse Packet example](../../tests/lang/flat_patterns_test.ultra) are ordinary instances. Resolution, unique tags, substitution and decoding the physical representation remain separate obligations. The pattern fragment covers flat constructors and wildcards.

[Issue 177](https://github.com/leostera/ultralang/issues/177) records a counterexample at `ffc7bcd9`. Directly returning 42 as a color fails. Returning `Some(42)` as `Option<Color>` succeeds. Passing the extracted word into `show` produces zero on native ARM64. Both positions of `Result` reproduce the error. The compiler has since rejected such payloads and declarations with a repeated discriminant ([issue 178](https://github.com/leostera/ultralang/issues/178)). The [comparison script](../conformance/check.sh) checks both.

`Payload.Issue177.missing_arm` proves that the word 42 violates the environment premise and reaches no arm in the reference evaluator. The evaluator returns `none` in this situation. Zero is an observation of the executable. A compiler correspondence proof must explain why the invalid path is impossible for every accepted program.

## A different obligation for effects

[Effects.lean](../Ultra/Semantics/Effects.lean) models effect bounds after lowering. The input assigns primitive instructions their required masks and resolves each direct call to a function identifier. [RFD 0025](../../docs/rfds/RFD0025-scalar-call-effects.md) makes the callee's declared bound visible to callers. The checker unions instruction requirements and compares the result with the caller's closed mask.

`check_iff` equates that executable test with the per-instruction rule. Induction on finite call paths gives `path_safe`, including recursive paths. Consequently any primitive reachable from a pure function requires an empty mask. This argument depends on correct classification of primitives and complete direct-call edges. It makes no claim about indirect dispatch or termination.

For a live edit, `narrow_replacement` gives a sufficient local rule. With stable function identities and effect slots, a locally valid replacement whose bound shrinks keeps every unchanged caller valid. A wider bound can also be safe when the whole graph checks again. The theorem `reject_uncovered_call` explains why even one caller missing a required permission blocks activation in the reference model.
