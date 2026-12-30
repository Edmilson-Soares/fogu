# `any`: values whose type is known only when the program runs

A type that is written, or inferred, stays what it is, and that code stays native. `any` is for the rest: `[1, "a", true]`, `{ name: "Ana", age: 30 }`, JSON of unknown shape.

## When a value is an `any`

- Where the program writes it: `let x: any = [1]`, a parameter `data: any`, a field, `list<any>`.
- Where a type is missing, which until 0.9.1 was an error: `{}`, `[]`, `nil` and `chan()` when nothing else gives them a type, and a list or map literal whose values are of several types.
- What is read from an `any`, or computed with one.

Nothing else is. `{ a: 1, b: 2 }` is a `map<str, int>` and `[1, 2]` a `list<int>`, and no other line of the program changes that: to put a text in that map later is an error when it compiles, and `let m: any = { a: 1 }` is how to say that anything fits. A program that compiles with 0.9.1 means the same.

## The value

`any` is one word of 64 bits:

| Bits | |
|---|---|
| `...1` | an `int` of 63 bits |
| `2`, `6`, `10` | `nil`, `false`, `true`; 0, the value of what was moved, reads as `nil` too |
| an address | a block with the number of references, a mark for what cannot change, and the value |

The blocks hold the other ints, `float`, text, `bytes`, errors, lists, maps, functions, structs and channels. A list is the runtime's own list with `any` elements, and a map is its map with text keys and `any` values, so `list<any>` and `map<str, any>` become `any` without copying the elements. A map is read in the alphabetical order of its keys; a typed `map<K, V>` keeps the order of insertion.

A struct in an `any` is the same struct, with the functions that read and change its fields, call its methods and end it. The compiler writes them only for the structs that go into an `any`.

## Which `equals` is called

`x.contains(v)` and `x.index_of(v)` of an `any` call the argument's, `v.equals(element)`, from the first element, and stop at the first that is equal; `a == b` of lists calls each element's, `a[i].equals(b[i])`, and stops at the first that is not. An `equals` that is not symmetric therefore gives answers that depend on the side. What is compared is what the lists had when the comparison began.

## An object and a typed map

| | an object (`any`) | `map<K, V>` |
|---|---|---|
| made by | `{ name: "x", n: 1 }`, `{}`, `let m: any = { a: 1 }` | `{ a: 1, b: 2 }`, `let m: map<str, int> = {}` |
| order of `for k in m`, `keys()`, `values()`, `print` | alphabetical order of the keys | order of insertion |
| a key that is missing | `nil` | an error, `key 'x' not found`; `get` needs a default |
| `m.clone()` | shallow: the lists and maps inside are shared; `deep_clone()` copies them | a copy of everything |
| `a == b` | compares what they have, inside too | refused when it compiles |
| `let b = m`, an argument | the same object with a second name: a change through one is seen through the other | moved, or borrowed |

## Ownership

Typed values keep all the rules of ownership: `let b = a` moves a list, and to use `a` after it is an error, also when an `any` would make the program work. Only the program decides to share, by writing `any`.

An `any` is shared with a number of references, as channels and functions are: no moves and no borrows, and the last reference frees it. A typed list, map or struct that goes into an `any` is moved into it.

`const` freezes an `any` with everything in it: `cannot change a value held by a const`. The compiler refuses the changes that it sees, and the runtime the others. What the closures in it keep is not frozen, except by a top-level `const` that functions read. Freezing a struct while a reference that changes it is in use (a `&mut P` parameter, a method that changes it) stops the program: `cannot freeze this P in a const: a reference that changes it is in use`.

Freeing, freezing, the collector, `print`, `str`, `==`, `clone` and `deep_clone` do not recurse: a chain of any length does not overflow the stack.

### Cycles

`a.me = a` is allowed, and the number of references alone would never free it. So **a program that may make such a cycle also has a collector, for these cycles only**. All the rest is freed at once, by ownership or by the last reference.

The compiler decides it (`cycles` in `src/frontend/cores.rs`). A cycle needs a write that puts, inside something that an `any` or a closure has, an `any` that was there before: `a.b = c`, `l.push(c)`, `a.f = fn() { return a }`, or a method that does it. A program without such a write does not have the collector in its executable, and pays nothing for it, also if it makes, shares and changes many `any` values: `a.n = 1`, `a.name = "x" + y`, `a.list = [1, { k: 2 }]`, and `rows.push(a)` where `rows` is a typed `list<any>` that no `any` has, make no cycle. When it is not certain, the program has the collector. [COLLECTOR.md](COLLECTOR.md) has the rule, its proof and what it costs. `runtime/any/cycles.rs` uses trial deletion (Bacon and Rajan):

- A list, map or struct whose references go down, but not to none, is a suspect, and so is what a closure keeps when the closure loses a reference and has others. Nothing else is ever looked at: typed code has no suspects.
- It follows what is inside a list or map, every `any` of a struct, also inside its typed fields (`list<any>`, `map<str, any>`, `any?`, a struct, a function), and what a function keeps. The object of a typed closure, which several `any` functions and typed variables may share, is followed as one more value with its own number of references: it is garbage only if all of them come from what is garbage. A closure that keeps another names it to the runtime instead of showing what it keeps, so a chain of closures is followed one by one, and a closure that loses a reference only makes suspects of what it keeps directly: the cost does not grow with the length of the chain. A program without `any` has none of this.
- What is waiting in a channel is not followed: a cycle through the buffer of a channel is never freed.
- When there are 10,000 suspects, the references that come from inside are discounted in what they reach. What has none left is garbage. The next collection waits for as many suspects as there were values found alive, at least 10,000, so a big structure that is alive is not walked again and again; what was freed does not count, or a program that makes much garbage would wait longer each time and grow. But once what the whole program holds (values, text, `bytes`, the items of lists and maps, on all cores: what one core made may be freed by another) has grown since the last collection by an eighth of what it held when that collection's garbage was freed, at least 4 MB, one suspect is enough. On Apple systems malloc keeps that count for all threads; elsewhere each core counts what it makes and frees. What is freed as soon as it is dropped does not count, only what stays: a loop that makes and drops text does not bring the walk of a big live structure nearer (200,000 live cycles and a loop that makes 400,000 texts: 0.85-0.99 s of CPU and 103-113 MB at 1 core, against 0.48-0.54 s and 75 MB for 0.8.9 run side by side, its compile included, so 1.8-2.0 x the time of 0.8.9; it was 5 s and 174 MB when the amount grew only with the values found alive, and 2.5 s, 148 MB when it counted every byte made; `tests/regress6/gc_freq`). A garbage cycle that holds a text that another core made is counted too (a free task makes 8,000 texts of 256 KB and the main task puts each in a garbage cycle: 46-67 MB at 1, 4 and 8 cores, against 1.5 GB at 4 and 8 cores when each core counted only what it made and freed; 0.8.9: 79 MB; `tests/regress6/gc_xcore`), and so is what this core makes and another frees (main makes 400,000 texts that a free task frees, with 200,000 live cycles: 1.13-1.27 s of CPU at 8 cores, 105-115 MB, against 4.4-4.8 s and 121-138 MB; `tests/regress6/gc_freq_x`). While the garbage of a collection is still being freed, what is held does not start another one. The time between collections grows with what is alive, as the walk does, not with the size of what a few garbage cycles hold (3,000 cycles that each hold 1 MB of text: 25-46 MB and 1.2-1.4 s of CPU, and 8-33 MB with 300, over 60 runs at 1, 4 and 8 cores; 0.8.9: 270 MB and 0.47-0.54 s, so 2.5-2.7 x the time of 0.8.9; `tests/regress6/gc_big_text`). Garbage cycles take about an eighth more memory than what is held, at least 4 MB (a program with 300,000 live rows that are cycles and 1,000,000 garbage cycles: 231-260 MB at 1, 4 and 8 cores, against 190-212 MB for the rows alone and 17-27 MB for the garbage alone; with a quarter, 100,000 live rows and 100,000 garbage cycles of 20 KB text went over the bound of `tests/regress6/gc_live_rows` at times; `tests/regress6/gc_live_cycles`). What was alive at a peak and has been dropped since does not count: the next collection waits for an eighth more than what is held when it looks, not than what was held at the last collection (400 MB of texts held through a collection and then dropped, then 3,000 garbage cycles of 256 KB: 421-425 MB at 1, 4 and 8 cores, against 421-423 MB without the cycles, and 415 MB for 0.8.9; 472-749 MB when it waited for an eighth more than the peak; `tests/regress6/gc_after_peak`). The bound is on what malloc says is held, not on the RSS, which also has what malloc keeps after it is freed. Many small garbage cycles with text (3,000,000 of them, and 1,000 live ones) take 5.3-6.2 s and 16-20 MB, against 2.4-2.6 s and 7 MB for 0.8.9: 2.2-2.4 x. The times against 0.8.9 were measured side by side, at a load of 2.4-3, with 0.8.9's `fogu run`, its compile included.
- It stops the program only for that, on the core of the values, and it is in a program only if that may make a cycle.
- At the end of a program the system takes the memory, and nothing is collected. With `FOGU_MEMCHECK=1` collections run first until no suspect is left (what loses a reference while the collector works, such as a cycle whose last outside reference was in a channel that a garbage cycle kept, is a suspect of the next one), so the check says `0 strings live` also with cycles. What a cycle of a top-level `const` holds is the exception: it is never a suspect, and the check counts it.

## Weak references

*Since 0.9.3, experimental.* A child that has its parent makes a cycle. With `weak`, it does not:

```fogu
let root: any = { name: "root", kids: [] }
root.kids.push({ name: "leaf", parent: weak(root) })
print(root.kids[0].parent.get().name)   // root
```

- `weak(x)` takes an `any` that is a list, a map, a struct or a function, and gives an `any`. `.get()` gives the value, with a reference that keeps it while it is used, or `nil` if it was already freed. So `parent.get().name` ends the program if the parent is gone, as any field of `nil` does: `parent.get()?.name` does not.
- `const p = w.get()` freezes the value, as every `const` with an `any` does: write `let p = w.get()` if it is going to change.
- What nothing else keeps is freed at once: `weak({ a: 1 })` is refused, because a typed value has one owner, and `weak(p.child)` of a typed field is of a copy that ends there.
- `typeof` gives `weak`, `print` shows `<weak>`, and in JSON it is `null`: what it leads to is written where it is kept. Two are equal if they lead to the same value and it is alive.
- In a copy made by `deepClone`, a weak reference to something that was copied leads to the copy.
- In a top-level `const` it keeps the value, which is frozen with the rest: every core may read it, and it lasts as long as the program.
- A program is without the collector if its links back are written `x.parent = weak(p)`, or `{ parent: weak(p) }`. A weak reference that was first put in a variable counts as any other `any`, since its type does not say it.
- `fogu build --no-collector`, also with `run` and `check`, refuses a program that may make a cycle, and says the first place where it may.

## Several cores

The references are not atomic, except in what a top-level `const` holds, which never changes and any core can read.

| A value reaches another task by | |
|---|---|
| a channel, `fg f(x)` or a function that keeps it | it is the same value for both, so these tasks stay on the first core |
| a top-level `let` | as for any other: on the first core |
| a top-level `const` | frozen: any core. Freezing reaches every `any` inside, also in the typed fields of a struct (`list<any>`, `map<str, any>`, `any?`, a struct, a function, and what a function keeps even when it is in other places). What goes through a channel is not frozen: if the program may put a channel whose values lead to an `any` into an `any`, the tasks that use such a `const` stay on the first core |

A task that only uses its own `any` values, such as one that reads JSON and sends a typed result, goes to any core. `src/frontend/cores.rs` decides this when it compiles. To use every core with the values that cross, give them a type.

## Conversions

- **To `any`**: implicit, where the place is `any`. Numbers and text are copied. The int of an `any` is an `i64`: a `u64` or `usize` above 9223372036854775807 does not fit, and the program stops. A typed list, map, struct or `bytes` is moved into it.
- **From `any`**: implicit where the program wrote a type (a variable, parameter, result, field, element), with a check: `type mismatch: expected int, got str`. An `int` serves as a `float`. Lists and maps are copied, and each element is checked. A struct is taken by reference, `&P` or `&mut P`, as the argument of a call, which keeps it alive meanwhile; a variable for it has no type. While that call runs, no other path to the same struct (another argument, the `self` of a method, a global, an `any` argument, a function that keeps the `any`, another task) may change it, because the reference may be reading a field or going through a list: as with a `RefCell`, a `&mut P`, a method that changes the struct, or setting a field through the `any` needs that no other reference is in use (`cannot change this P: a reference to it is in use`), and a `&P` cannot begin while a `&mut P` or a method that changes it is in use (`cannot take a reference to this P: a reference that changes it is in use`). A method that only reads may run while one that changes is in use: in the same task it ends first; in another task (the tasks that share an `any` are on one core, and take turns only where one waits) the one that changes it is waiting, and the method that reads may not wait until it ends, or that task would go on and change what it reads: `a method that reads a struct which another task is changing cannot wait, nor start a task` (a server whose `run()` loop changes it while another task asks its `status()` works; `tests/regress6/borrow_task_reader_*`). Starting a task with `fg` counts as waiting where the new task runs at once on this core and the others may take their turn. With `FOGU_CORES` above 1, a task that the compiler knows to be independent (a free task) starts on another core instead, and this one goes on without giving its turn: there the same program is not refused, and is right (in the review, `spawnbypass2` and `r_closure` are refused with `FOGU_CORES=1` and run with 4 and 8). That is not a hole in the check: what is checked is whether this core lets the task that changes the struct go on, and with a free task it does not. Reading a field through the `any` gives a copy and is always allowed.
- The errors name the type that the program wrote: `expected str, got int` for a `str` (which is a `String` once it comes out), and for what is inside a list or map, which one: `expected int for an element of list<int>, got str`, `expected int for a value of map<str, int>, got str`. A number beyond the range of a `float32` does not fit (`1e300 does not fit in float32`), as an int beyond that of an `i8` does not.
- `&mut` of an `any` does not fit a `&mut list<int>`, which would change a copy: give the parameter the type `any`.
- `?.` is for an `any`. On a written optional, `p?.name` with `p: P?`, it is refused with what to write instead: `if p != nil { ... }`, inside which `p` is a `P`.
- `for x in v` with an `any`: the elements of a list, the keys of a map, the characters of text, the bytes of `bytes`, as they are when the loop begins; of a channel, what it receives until it is closed, one at a time, as over a typed channel (`for k, v` is not for channels).
- A map given to a struct: a literal is checked when it compiles, and costs what `new P()` does. An `any` is checked when it runs, with the name of what is wrong. See "Options" in `STDLIB.md`.
- Functions: one that goes into an `any` takes and gives `any`; the compiler writes the function in between when the types are others.
- What is read from a typed field of a struct in an `any` (`p.tags`, with `tags: list<int>`) is a frozen copy: to change the field, use a method. Changing the copy (`p.tags.push(1)`) is refused only when the program runs, since the compiler does not know what the `any` has. A field without a type is shared.

## The compiler

- `Type::Any` in `check.rs` is shared like `chan` and `fn`, so `own.rs` has nothing new to prove.
- `cycles` in `cores.rs` says if the program has the collector: only then does `main` begin with `fogu_any_collector`, the one function that leads to it.
- `TKind::ToAny`, `FromAny` and `AnyCall`, an operation of the runtime that borrows its arguments and gives a new value. Operators, fields, indices, methods and calls of an `any` are all `AnyCall`.
- `crates/fogu-std/src/runtime/any.rs` has the operations and `base/any.rs` the methods of 0.8 (`push`, `keys`, `upper`, `map`...), chosen by the kind of the value when the program runs.
- A program without `any` has none of this.

## Coming from Fogu 0.8

- Lists, maps and structs with a type are moved, not shared. Where a program of 0.8 gives one value several names, write `any` at its declaration, or `.clone()` where a copy is right.
- An object is read in alphabetical order, a missing key is `nil`, and `?.` works.
- A run-time error says what is wrong but not where.
- A function prints as `<fn>`, without its name.
- `json.parse` gives a `Json`, as in the other 0.9; `json.parseAny` gives an object.
