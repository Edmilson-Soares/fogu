# `any`: values whose type is known only when the program runs

Fogu 0.8 was dynamic. Fogu 0.9 infers a type for everything that has one, and that code stays native. `any` is for the rest: `[1, "a", true]`, a map used as an object, JSON of unknown shape. The rule of when a value is `any` is in `SPECIFICATION.md`; this is how it works.

## The value

`any` is one word of 64 bits:

| Bits | |
|---|---|
| `...1` | an `int` of 63 bits |
| `2`, `6`, `10` | `nil`, `false`, `true`; 0, the value of what was moved, reads as `nil` too |
| an address | a block with the number of references, a mark for what a `const` holds, and the value |

The blocks hold the other ints, `float`, text, `bytes`, errors, lists, maps and functions. A list is the runtime's own list with `any` elements, and a map is its map with text keys and `any` values, so both keep the order of insertion, and `list<any>` and `map<str, any>` become `any` without copying the elements.

## Ownership

A value of 0.8 may have several names: `let b = a` and a parameter are the same list. So an `any` is shared with a number of references, as channels and functions already are: no moves and no borrows, and the last reference frees it.

- **No cycles.** They would never be freed, and there is no collector. Putting a list or map inside itself is a run-time error. The check walks the value that goes in, and only if the container has another reference.
- **`const`** freezes the value with everything in it, as in 0.8. The compiler refuses the changes that it sees, and the runtime the others.
- Freeing, freezing and that check do not recurse: a long chain does not overflow the stack of a task.

## Several cores

The references are not atomic, except in what is frozen, which never changes: that can be read from any core.

| A value reaches another task by | |
|---|---|
| a channel | it goes whole if nothing else has it; the parts that the sender also has are copied. It is the same with one core |
| `fg f(x)` | it is shared with the one that launches the task, as in 0.8, so both stay on the first core |
| a function that keeps an `any` | what calls it stays on the first core |
| a top-level `let` | as for any other: on the first core |
| a top-level `const` | frozen: any core |

`src/frontend/cores.rs` decides this when it compiles.

## Conversions

- **To `any`**: implicit, where the place is `any`. Numbers and text are copied. A typed list, map or `bytes` is converted element by element into a new value; a variable with one is moved, because what is changed in one would not be seen in the other.
- **From `any`**: implicit where the program wrote a type (a variable, parameter, result, field, element), with a check: `type mismatch: expected int, got str`. An `int` serves as a `float`. Lists and maps are copied, and each element is checked.
- Functions: one that goes into an `any` takes and gives `any`; the compiler writes the function in between when the types are others. In the block there is the address of one that calls it.
- A struct, a channel and a pointer are not part of an `any` yet: a compile error.

## The compiler

- `Type::Any` in `check.rs` is shared like `chan` and `fn`, so `own.rs` has nothing new to prove.
- `TKind::ToAny`, `FromAny` and `AnyCall`, an operation of the runtime that borrows its arguments and gives a new value. Operators, fields, indices, methods and calls of an `any` are all `AnyCall`.
- `crates/fogu-std/src/runtime/any.rs` has the operations, also the methods of 0.8 (`push`, `keys`, `upper`, `map`...), chosen by the kind of the value when the program runs.
- A program without `any` has none of this.
