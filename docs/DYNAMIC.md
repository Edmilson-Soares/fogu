# `any`: values whose type is known only when the program runs

Fogu 0.8 was dynamic. Fogu 0.9 infers a type for everything that has one, and that code stays native. `any` is for the rest: `[1, "a", true]`, a map used as an object, JSON of unknown shape. The rule of when a value is `any` is in `SPECIFICATION.md`; this is how it works. Objects, lists and maps of `any` do what they do in 0.8: `tests/any` runs the same programs, and what it expects is what 0.8.9 prints.

## The value

`any` is one word of 64 bits:

| Bits | |
|---|---|
| `...1` | an `int` of 63 bits |
| `2`, `6`, `10` | `nil`, `false`, `true`; 0, the value of what was moved, reads as `nil` too |
| an address | a block with the number of references, a mark for what cannot change, and the value |

The blocks hold the other ints, `float`, text, `bytes`, errors, lists, maps, functions, structs and channels. A list is the runtime's own list with `any` elements, and a map is its map with text keys and `any` values, so `list<any>` and `map<str, any>` become `any` without copying the elements. A map is read in the alphabetical order of its keys, as in 0.8; a typed `map<K, V>` keeps the order of insertion.

A field of text without a written type (`name = ""`), or written `str`, takes any text, as a `let` without a type does: `x.name = name` with a `str` parameter keeps a copy (`untyped_text_field.fg`). A field written `String` asks for a `String`.

A struct in an `any` is the same struct, with the functions that read and change its fields, call its methods and end it. The compiler writes them only for the structs that go into an `any`.

## Which `equals` is called

As in 0.8.9: `l.contains(x)` and `l.index_of(x)` call the argument's, `x.equals(element)`, from the first element, and stop at the first that is equal; `a == b` of lists calls each element's, `a[i].equals(b[i])`, and stops at the first that is not. An `equals` that is not symmetric therefore gives answers that depend on the side (`tests/any/equals_side.fg`). What is compared is what the lists had when the comparison began: an `equals` that changes the list being compared does not change the answer of `==`, which differs from 0.8.9 (see "Differences from 0.8.9 that remain").

A list literal without a type whose elements are structs, `[k("a"), k("b")]`, is a `list<K>` until `contains` or `index_of` is called on it, which a typed list of structs does not have (`==` does not compare them): then it is an `any`, as the same list made with `push` is, and they call the argument's `equals` (`equals_literal_list.fg`). A typed `list<K>` says so: `'contains' of a list<K> needs '==' of its elements, which K does not have`.

## A map literal without a type

`{ name: "x", n: 1 }` without a type is an `any`, as every map of 0.8.9, also when all the values have one type; `map<str, int>` is written. It does what 0.8.9 does, and so it differs from a typed `map<K, V>`, which keeps the meaning of 0.9.0-beta.1 (`tests/any/untyped_maps.fg` and the `err_` tests named here show each point):

| | map literal without a type (`any`) | typed `map<K, V>` |
|---|---|---|
| order of `for k in m`, `keys()`, `values()`, `print` | alphabetical order of the keys | order of insertion |
| `m["missing"]`, `m.missing`, `m.get("missing")` | `nil` | an error, `key 'missing' not found` (`err_typed_map_missing.fg`); `get` needs a default |
| `m.clone()` | shallow: the lists and maps inside are shared; `deep_clone()` copies them | a copy of everything |
| `const k = m.clone()` | freezes the clone and what it shares with `m`, so `m.l.push(x)` stops (`err_clone_const.fg`) | freezes only the copy |
| `a == b` | compares what they have, inside too | refused when it compiles, as in 0.9.0-beta.1 (`==` is not defined for a typed `map` or `list`); compare the elements |
| a method maps do not have, `m.size()` | an error when the program runs (`err_untyped_map_method.fg`) | refused when it compiles |
| `let b = m`, an argument | the same map with a second name: a change through one is seen through the other | moved, or borrowed |
| `for v in m["k"]` with a channel inside | receives until the channel is closed (`channels_in_any.fg`) | the same |

## Ownership

**The rule.** Where Fogu 0.8.9 would share a value between two places, 0.9 shares it too (as an `any`), or refuses the program when it compiles with a message that says what to write. It never copies it without saying so. The one exception: a copy is made where the place it comes from or goes to has a type that the program *wrote* (a field annotation, a parameter type, `let x: T`): a written type asks for the value semantics of 0.9. A type that was only inferred from a literal does not count as written. So:

- `let b = a` of a list or map is a second name of it, shared, if `a` is used after it (in the block where `a` is declared or one inside it; a later variable of the same name is another one); if not, it is a move.
- A list that has a second name, or that a literal without a type made, given to a place of a written type (a parameter `l: list<int>`, a field `xs: list<int>`, an element of a `list<list<int>>` or `map<str, list<int>>`) keeps a copy there: if it or another of its names is used after it, refused, `'a' is used after it was given to a list<int> (which keeps a copy): write a.clone() to give a copy, or give it the type any` (`tests/regress6/rule_sink_*`). The same places without written types share it.
- Sent to another task (`fg f(b)`, `c <- b`) while another of its names is used after it: refused, `'b' shares its list with 'a': a task cannot get a shared list; send b.clone() to send a copy, or do not use 'a' after sending` (`rule_task_*`, `rule_chan_*`).
- A part of a list or map whose type was inferred (`let g = [[1], [2]]; let r = g[0]`) is shared, as in 0.8.9: `g` is an `any` (`rule_part_inferred_shared`).
- A field or element of a written type, returned or given to a `let` (`fn all(): list<int> { return self.items }`, `let x = self.items`, `let t = a.name` of a `String` field), is a copy, deep as `clone()` gives (`field_copy_*`, `string_field_copy`); 0.8.9 returns the field itself. A copy that is then only changed and never read, returned or stored, `let l = self.items; l.push(x)`, is a change that is lost, and is refused: `'l' is a copy of self.items, so this change is lost: change self.items directly, or write self.items.clone() if you want a copy` (`rule_lost_change*`).

The copy costs what `clone()` costs, each time: `len(b.all())` in a loop copies the list on every turn. To read without copying, use what does not copy (`len(self.items)`, `self.items[i]`, `for x in self.items`) inside the struct, or a method that does the work there and returns only the result (a count, a sum, one element). References (`&list<int>`) cannot be returned (`references cannot be returned`), so there is no zero-copy way to return a field yet; copy-on-write lists are left for later.

A value of 0.8 may have several names: `let b = a` and a parameter are the same list. So an `any` is shared with a number of references, as channels and functions already are: no moves and no borrows, and the last reference frees it.

`const` freezes the value with everything in it, as in 0.8: `cannot change a value held by a const`. The compiler refuses the changes that it sees, and the runtime the others. What the closures in it keep is not frozen, as in 0.8.9 (`const c = counter(); c()` counts, `tests/any/const_closure_local.fg`), except by a top-level `const` that functions read (see "Differences from 0.8.9 that remain"). Freezing a struct while a reference that changes it is in use (a `&mut P` parameter, a method that changes it) stops the program: `cannot freeze this P in a const: a reference that changes it is in use`.

Freeing (also through structs and functions that keep an `any`), freezing, the collector, `print`, `str`, `==`, `clone` and `deep_clone` do not recurse: a chain of any length (`tests/any/deep_values.fg` has 200,000 levels of structs, functions, lists, maps and all mixed, also in a task) does not overflow the stack. What a struct or function keeps waits in a list of the core while the one before it is freed.

### Cycles

`a.me = a` is allowed, as in 0.8, and the number of references alone would never free it. `runtime/any/cycles.rs` does, with trial deletion (Bacon and Rajan):

- A list, map or struct whose references go down, but not to none, is a suspect, and so is what a closure keeps when the closure loses a reference and has others. Nothing else is ever looked at: typed code has no suspects.
- It follows what is inside a list or map, every `any` of a struct, also inside its typed fields (`list<any>`, `map<str, any>`, `any?`, a struct, a function), and what a function keeps. The object of a typed closure, which several `any` functions and typed variables may share, is followed as one more value with its own number of references: it is garbage only if all of them come from what is garbage. A closure that keeps another names it to the runtime instead of showing what it keeps, so a chain of closures is followed one by one, and a closure that loses a reference only makes suspects of what it keeps directly: the cost does not grow with the length of the chain (`tests/any/closure_chain.fg`, 200,000 closures). A program without `any` has none of this.
- What is waiting in a channel is not followed: a cycle through the buffer of a channel is never freed.
- When there are 10,000 suspects, the references that come from inside are discounted in what they reach. What has none left is garbage. The next collection waits for as many suspects as there were values found alive, at least 10,000, so a big structure that is alive is not walked again and again; what was freed does not count, or a program that makes much garbage would wait longer each time and grow. But once what the whole program holds (values, text, `bytes`, the items of lists and maps, on all cores: what one core made may be freed by another) has grown since the last collection by an eighth of what it held when that collection's garbage was freed, at least 4 MB, one suspect is enough. On Apple systems malloc keeps that count for all threads; elsewhere each core counts what it makes and frees. What is freed as soon as it is dropped does not count, only what stays: a loop that makes and drops text does not bring the walk of a big live structure nearer (200,000 live cycles and a loop that makes 400,000 texts: 0.85-0.99 s of CPU and 103-113 MB at 1 core, against 0.48-0.54 s and 75 MB for 0.8.9 run side by side, its compile included, so 1.8-2.0 x the time of 0.8.9; it was 5 s and 174 MB when the amount grew only with the values found alive, and 2.5 s, 148 MB when it counted every byte made; `tests/regress6/gc_freq`). A garbage cycle that holds a text that another core made is counted too (a free task makes 8,000 texts of 256 KB and the main task puts each in a garbage cycle: 46-67 MB at 1, 4 and 8 cores, against 1.5 GB at 4 and 8 cores when each core counted only what it made and freed; 0.8.9: 79 MB; `tests/regress6/gc_xcore`), and so is what this core makes and another frees (main makes 400,000 texts that a free task frees, with 200,000 live cycles: 1.13-1.27 s of CPU at 8 cores, 105-115 MB, against 4.4-4.8 s and 121-138 MB; `tests/regress6/gc_freq_x`). While the garbage of a collection is still being freed, what is held does not start another one. The time between collections grows with what is alive, as the walk does, not with the size of what a few garbage cycles hold (3,000 cycles that each hold 1 MB of text: 25-46 MB and 1.2-1.4 s of CPU, and 8-33 MB with 300, over 60 runs at 1, 4 and 8 cores; 0.8.9: 270 MB and 0.47-0.54 s, so 2.5-2.7 x the time of 0.8.9; `tests/regress6/gc_big_text`). Garbage cycles take about an eighth more memory than what is held, at least 4 MB (a program with 300,000 live rows that are cycles and 1,000,000 garbage cycles: 231-260 MB at 1, 4 and 8 cores, against 190-212 MB for the rows alone and 17-27 MB for the garbage alone; with a quarter, 100,000 live rows and 100,000 garbage cycles of 20 KB text went over the bound of `tests/regress6/gc_live_rows` at times; `tests/regress6/gc_live_cycles`). What was alive at a peak and has been dropped since does not count: the next collection waits for an eighth more than what is held when it looks, not than what was held at the last collection (400 MB of texts held through a collection and then dropped, then 3,000 garbage cycles of 256 KB: 421-425 MB at 1, 4 and 8 cores, against 421-423 MB without the cycles, and 415 MB for 0.8.9; 472-749 MB when it waited for an eighth more than the peak; `tests/regress6/gc_after_peak`). The bound is on what malloc says is held, not on the RSS, which also has what malloc keeps after it is freed. Many small garbage cycles with text (3,000,000 of them, and 1,000 live ones) take 5.3-6.2 s and 16-20 MB, against 2.4-2.6 s and 7 MB for 0.8.9: 2.2-2.4 x (`tests/regress6/gc_small`). The times against 0.8.9 were measured side by side, at a load of 2.4-3, with 0.8.9's `fogu run`, its compile included.
- It stops the program only for that, on the core of the values, and it is in a program only if it has an `any`.
- At the end of a program the system takes the memory, and nothing is collected. With `FOGU_MEMCHECK=1` collections run first until no suspect is left (what loses a reference while the collector works, such as a cycle whose last outside reference was in a channel that a garbage cycle kept, is a suspect of the next one), so the check says `0 strings live` also with cycles (`tests/any/cycles_chan_garbage.fg`). What a cycle of a top-level `const` holds is the exception: it is never a suspect, and the check counts it.

Measured with `/usr/bin/time -l` (macOS, x86-64, `-O2`), the most memory that the program keeps: 300,000 objects that contain themselves through a map and a function, one after the other, 28 MB (Fogu 0.8.9: 7.3 MB), and 0.8 MB when they do not; 2,000,000 maps that contain themselves, 31 MB; 300,000 such objects sent between two tasks, 29 MB; 300,000 structs in their own `list<any>` field, 21 MB; 300,000 maps with a function that two of their keys share, 36 MB, and 49 MB with 1,200,000 of them.

## Several cores

The references are not atomic, except in what a top-level `const` holds, which never changes and any core can read.

| A value reaches another task by | |
|---|---|
| a channel, `fg f(x)` or a function that keeps it | it is the same value for both, as in 0.8, so these tasks stay on the first core |
| a top-level `let` | as for any other: on the first core |
| a top-level `const` | frozen: any core. Freezing reaches every `any` inside, also in the typed fields of a struct (`list<any>`, `map<str, any>`, `any?`, a struct, a function, and what a function keeps even when it is in other places). What goes through a channel is not frozen: if the program may put a channel whose values lead to an `any` into an `any`, the tasks that use such a `const` stay on the first core |

A task that only uses its own `any` values, such as one that reads JSON and sends a typed result, goes to any core. `src/frontend/cores.rs` decides this when it compiles. To use every core with the values that cross, give them a type.

## Conversions

- **To `any`**: implicit, where the place is `any`. Numbers and text are copied. The int of an `any` is an `i64`: a `u64` or `usize` above 9223372036854775807 does not fit, and the program stops (`... does not fit in an any, whose int is i64`); one that comes out of an `any` into a `u64` is checked against the range of `u64`. A typed list, map or `bytes` is converted into a new value; a variable with one is moved, because what is changed in one would not be seen in the other. A list or struct without an annotation that goes into an `any`, or gets a second name (`let b = a`, a list literal `[a]`, a closure that keeps it, an `any` pushed into it), is an `any` from the start, and the names share it. Such a variable cannot be given as a `&mut list<int>` or `&mut map<str, int>`, which would change a copy that the other names do not see: that is refused when it compiles (`'b' is an any (it has a second name, or values of several types), and a '&mut list<int>' would change a copy of it`). Only a variable that is an `any` because it was an empty literal, `let l = []`, takes the type of such a parameter. `nil` given to a variable whose type was inferred, `let x = 5; x = nil`, makes it an `any` too; a written type refuses it.
- **From `any`**: implicit where the program wrote a type (a variable, parameter, result, field, element), with a check: `type mismatch: expected int, got str`. An `int` serves as a `float`. Lists and maps are copied, and each element is checked. A struct is taken by reference, `&P` or `&mut P`, as the argument of a call, which keeps it alive meanwhile; a variable for it has no type. While that call runs, no other path to the same struct (another argument, the `self` of a method, a global, an `any` argument, a function that keeps the `any`, another task) may change it, because the reference may be reading a field or going through a list: as with a `RefCell`, a `&mut P`, a method that changes the struct, or setting a field through the `any` needs that no other reference is in use (`cannot change this P: a reference to it is in use`), and a `&P` cannot begin while a `&mut P` or a method that changes it is in use (`cannot take a reference to this P: a reference that changes it is in use`). A method that only reads may run while one that changes is in use: in the same task it ends first; in another task (the tasks that share an `any` are on one core, and take turns only where one waits) the one that changes it is waiting, and the method that reads may not wait until it ends, or that task would go on and change what it reads: `a method that reads a struct which another task is changing cannot wait, nor start a task` (a server whose `run()` loop changes it while another task asks its `status()` works, as in 0.8.9; `tests/regress6/borrow_task_reader_*`). Starting a task with `fg` counts as waiting where the new task runs at once on this core and the others may take their turn. With `FOGU_CORES` above 1, a task that the compiler knows to be independent (a free task) starts on another core instead, and this one goes on without giving its turn: there the same program is not refused, and is right (in the review, `spawnbypass2` and `r_closure` are refused with `FOGU_CORES=1` and run with 4 and 8). That is not a hole in the check: what is checked is whether this core lets the task that changes the struct go on, and with a free task it does not. Reading a field through the `any` gives a copy and is always allowed.
- The errors name the type that the program wrote: `expected str, got int` for a `str` (which is a `String` once it comes out), and for what is inside a list or map, which one: `expected int for an element of list<int>, got str`, `expected int for a value of map<str, int>, got str`. A number beyond the range of a `float32` does not fit (`1e300 does not fit in float32`), as an int beyond that of an `i8` does not.
- `&mut` of a variable that is an `any` because it has a second name, or values of several types, is refused when it compiles: what the parameter changed would be a copy, which the other names do not see (`cerr_mutref_shared.fg`). Give the parameter the type `any`. A variable whose value is a list or map literal of its own (`let l = []`, `let m = {a: 1}`) takes the type of the parameter (`mutref_promoted.fg`). `let b = a` gives `a` a second name only if `a` is used after it; if not, it is a move, and a `&mut` of `b` (or of `a` before it) changes the one list there is. A list that went to another task (`fg f(a)`, `c <- a`) and is used after it is refused: `use of moved value`, with the note `to another task`.
- `?.` is for an `any`. On a written optional, `p?.name` with `p: P?`, it is refused with what to write instead: `if p != nil { ... }`, inside which `p` is a `P`.
- `for x in v` with an `any`: the elements of a list, the keys of a map, the characters of text, the bytes of `bytes`, as they are when the loop begins; of a channel, what it receives until it is closed, one at a time, as over a typed channel (`for k, v` is not for channels).
- A map given to a struct: a literal is checked when it compiles, and costs what `new P()` does. An `any` is checked when it runs, with the name of what is wrong. See "Options" in `STDLIB.md`.
- Functions: one that goes into an `any` takes and gives `any`; the compiler writes the function in between when the types are others.
- What is read from a typed field of a struct in an `any` (`p.tags`, with `tags: list<int>`) is a frozen copy: to change the field, use a method. Changing the copy (`p.tags.push(1)`) is refused only when the program runs, since the compiler does not know what the `any` has. A field without a type is shared.

## The compiler

- `Type::Any` in `check.rs` is shared like `chan` and `fn`, so `own.rs` has nothing new to prove.
- What turns out to need an `any` (a literal that gets a second name, an empty list) is marked, and the function is inferred again.
- `TKind::ToAny`, `FromAny` and `AnyCall`, an operation of the runtime that borrows its arguments and gives a new value. Operators, fields, indices, methods and calls of an `any` are all `AnyCall`.
- `crates/fogu-std/src/runtime/any.rs` has the operations and `base/any.rs` the methods of 0.8 (`push`, `keys`, `upper`, `map`...), chosen by the kind of the value when the program runs.
- A program without `any` has none of this.

## Differences from 0.8.9 that remain

- `a == b` of lists or maps compares what they had when the comparison began. When an element's `equals` changes the list or map being compared (clears it, pushes, removes), 0.8.9 walks what it has then and answers `false`; 0.9 answers on the snapshot, so `true` if the elements were equal (`tests/any/changed_while_compared.fg`: `clear`, `push`, `remove`, `pop` and the map whose values remove its keys). The snapshot keeps the walk from reading what the `equals` freed.
- Tasks that share a struct of an `any`: a method that reads it may not leave its task (wait on a channel, `select` without `default`, a timeout, I/O, or start a task with `fg`, which runs at once) while another task is inside a method that changes it, and a method that changes it may not begin while a method of another task that reads it is waiting, or a field be set through the `any` meanwhile (`cannot change this P: a reference to it is in use`). 0.8.9 lets both go on; in 0.9 the typed fields that the reader is going through would be freed.
- A field without a type whose default is text, `name = ""`, takes only text (a `str` or `String`); 0.8.9 takes any value there.
- A struct field of a function type that takes a struct by value, `f: fn(In): int`, can be read and printed through an `any`, but calling it through the `any` stops the program (`this function takes In, which does not come out of an any`): an `any` has a reference to a struct, not a struct to give. Give it `&In`.

- A top-level `const` that functions read freezes also what its closures keep, so a function in it that changes what it keeps stops with `cannot change a value held by a const` (`err_const_closure.fg`); 0.8.9 lets it change. Tasks on every core read such a `const` at once, without atomic references, and a closure in it may be called by several of them: if what it keeps could change, two cores would change the same list, and the numbers of references of what is in it, at the same time. A `const` in a function, or a top-level one that only `main` reads, is a variable of `main` that no task reaches except through a channel, `fg f(x)` or a closure, which keep those tasks on the first core: it leaves what closures keep as 0.8.9 does.

- `sort()` without a function and a `NaN`: a `NaN` is neither before nor after a number, so it stays where the merge leaves it (`[3.0, NaN, 1.0, 2.0].sort()` gives `[1.0, 2.0, 3.0, NaN]`, `[NaN, 3.0, 1.0].sort()` gives `[NaN, 1.0, 3.0]`), which may differ from 0.8.9.
- `json.parse` refuses text that is not valid UTF-8, which 0.8.9 accepts.

## Left for later

- Copy-on-write lists and maps, so that returning a field of a written type (`return self.items`) costs nothing until one side changes it.
- Interfaces: an `any` with a struct knows its methods by name, so checking that it has those of an interface needs no change in the value.
- A run-time error says what is wrong but not where, as all those of 0.9.
- A function prints as `<fn>`, without its name.

What changes for programs written for 0.9.0-beta.1 is listed in `notes/beta2-changes.md`.
