# Changes in 0.9.0-beta.2 that programs written for 0.9.0-beta.1 can see

Draft of the release notes. `any` (`docs/DYNAMIC.md`) is new in beta.2; this lists only what changes for
code that already compiled, or was refused, with 0.9.0-beta.1. "Before" is the output of 0.9.0-beta.1.

## Accepted now

- A `let` without a type whose value has no single type is an `any`, as in Fogu 0.8.9: `let l = []`,
  `let l = [1, 2.0]`, `let p = nil`, `const c = chan()`, a function that returns `nil` without a written
  type. Before: `an empty list needs a type`, `type mismatch`, `cannot infer`.
- A template takes a list, a map and an optional: `` `${l}` `` gives `[1, 2]`, `` `${o}` `` gives `nil` or the
  value. Before: `a template does not take list<int>` (and `P?`). A struct optional is still refused, now
  with `P? cannot be part of a text`.
- A field written `str` is allowed, and is a `String` (the struct owns its text). Before: `a field cannot be
  str`. Such a field, and one without a type whose default is text (`name = ""`), takes a `str` too, of which
  it keeps a copy, as a `let` does (`x.name = name` with `name: str`). A field written `String` still asks
  for a `String`.
- A list or map without a type that is used after it went into a list literal (`let outer = [a]`) or a
  closure that keeps it is shared by both, as in 0.8.9: a change through one is seen through the other.
  Before: `use of moved value 'a'`. So is one into which an `any` is pushed (`a.push(y)` with `y = []`),
  which before compiled and stopped when it ran with `type mismatch: expected int, got list`.
- `nil` given to a variable whose type was inferred, `let x = 5; x = nil`, makes it an `any`; only a written
  type refuses `nil`.
- `contains` and `index_of` of a list without a type with a value of another kind (`[1, 2].contains("a")`)
  give `false` and `-1`, as in 0.8.9: the list is an `any`.
- With a written type (`let a: list<int>`), such a `contains` or `index_of` is still refused, and the error
  now has a note that names the method: `'contains' on a list<int> looks for int: a list without a written
  type takes any value`.
- Text inside a list or map read out of an `any` is named `str` in the error, as the program writes it:
  `expected str for an element of list<str>, got int`. Before: `String` and `list<String>`.

- A method may return a field of an owned type, `return self.items` with `items: list<int>`, and
  `let x = self.items` is allowed: both are a copy, deep as `clone()` gives. Before: `cannot move a value
  out of a field or element`.

## Refused, or different messages

- `nil` where a written type cannot hold it (`let n: int = nil`, an argument, a field, `push`, a map value,
  a return, `&mut`, `return nil, nil` for `(int, error)`) is refused when the program compiles with `'nil' does not fit in int: only an optional
  (T?), an any, an error or a pointer can be nil`. Before: `'nil' needs a pointer type, e.g. let p: *u8 = nil`.
- Borrow errors name the variable that owns the value, not the reference through which it is reached:
  `cannot borrow 'a' while it is borrowed` for `let r = &mut a; f(r, r)` (before: `'r'`;
  `tests/m2/cerr_same_ref_twice.fg`, `tests/m3/cerr_ref_iter_push.fg`).
- `a reference cannot outlive the temporary value it points to` (`const r = &make()`) points at the whole
  statement (column 5 in `tests/m3/cerr_ref_temp_call.fg`), not at `&make()` (column 16).
- `'?.'` on a written optional (`p?.name` with `p: P?`) says `'?.' is for an any; on a P? it is not supported
  yet: test it with 'if x != nil { ... }', inside which it is a P`. Before: `'?' needs a call that returns
  (T, error)`.
- `contains` and `index_of` of a typed list of structs or lists, which `==` does not compare, say so and
  how to have it: `'contains' of a list<K> needs '==' of its elements, which K does not have: leave the list
  without a written type, so that it is an any and calls their 'equals'`. A list literal without a type,
  `[k("a"), k("b")]`, used so is now an `any`, as the same list made with `push` was, and calls the
  argument's `equals` (as 0.8.9). Before: `'contains' works on numbers, bool, char and text`, and for
  `index_of` an error about `list_index_of`.
- `&mut` of a list or map that has a second name (`let b = a; push(&mut b, 3)` with
  `push(l: &mut list<int>, ...)`, also `let x = s.l` of an `any`, and in either order) is refused: `'b' is
  an any (it has a second name, or values of several types), and a '&mut list<int>' would change a copy of
  it: give the parameter the type any`. The other name would not have seen the change. A literal of its
  own without other names (`let l = []`, `let m = {a: 1}`) takes the type of the parameter, and `let b = a`
  is a second name only if `a` is used after it (else it is a move). A list sent to another task
  (`fg f(a)`, `c <- a`) and used after it stays refused, with the note `moved at line N, to another task`.

## Standard library

- `fogu:json`: `o.remove(k)` returns the value that was removed, or `nil` if there was none, as in Fogu 0.8.9.
  Before: `true` or `false`. A JSON value is an `any` now: `o.push(x)` on an object fails with
  `'map' has no method 'push'` (before: `json: 'push' needs an array, and this is object`), and it prints.
- `json.parse` refuses text that is not valid UTF-8.

## Maps without a written type

A map literal without a type is an `any` and behaves as in 0.8.9 (`docs/DYNAMIC.md`, "A map literal
without a type"): its keys are read in alphabetical order, a missing key is `nil`, and `clone()` is
shallow. So the clone of a `const` map can get new keys, but the lists and maps inside are still the ones
of the `const`, and changing them stops the program with `cannot change a value held by a const`
(0.8.9 does the same); `deep_clone()` copies them. A typed `map<K, V>` keeps the beta.1 behaviour, in
which `clone()` copies everything.

## The rule: share, refuse, or a written type

- Where 0.8.9 shares a value between two places, 0.9 shares it or refuses the program when it compiles;
  it copies only where a type is written. New refusals:
  - an untyped list used after it was given to a place of a written type: `'a' is used after it was given
    to a list<int> (which keeps a copy): write a.clone() to give a copy, or give it the type any`;
  - a list with a second name sent to another task while the other name is used after it: `'b' shares its
    list with 'a': a task cannot get a shared list; send b.clone() to send a copy, or do not use 'a' after
    sending`;
  - a copy of a field or element that is only changed and then ends: `'l' is a copy of self.items, so this
    change is lost: change self.items directly, or write self.items.clone() if you want a copy`.
- A part of a list or map whose type was inferred, `let r = g[0]`, is shared, as in 0.8.9. Before: a copy.
- `let b = a` is a second name only if `a` (that variable, not another of the same name) is used after it.
- `let t = a.name` of a `String` field is a copy, a `String` (`typeof` says `String`). Before: a view, `str`,
  that kept `a` borrowed, so `a.set(t)` and `a.set(a.name)` were refused; they are allowed.
- A list global moved out (`let b = a` of a top-level `let`) says to copy it with `clone()`. Before: with
  `String(...)`.
- A method that reads a struct which another task is changing may not start a task with `fg` either (it
  runs at once, and the other task could go on): `cannot wait, nor start a task`. Before, `fg` went past the
  check, and the other task could free what the method was reading. With `FOGU_CORES` above 1 a free
  task starts on another core and this one does not give its turn, so the same program runs there (and is
  right): refused at 1 core and accepted at 4 or 8 is expected, not a hole.
- The collector of cycles waits until what the whole program holds, on all cores, has grown by an eighth
  (at least 4 MB) before it collects again, so a big live structure is not walked again and again, and
  garbage cycles take about an eighth more memory than what is held. What was alive at a peak and was
  dropped since does not count: after 400 MB were held and dropped, 3,000 garbage cycles of 256 KB keep
  the max RSS at 421-425 MB (0.8.9: 415 MB). The bound is on what malloc says is held, not on the RSS.
  It costs time: side by side with 0.8.9 (load 2.4-3, 0.8.9 with its compile), 200,000 live cycles and
  400,000 texts take 1.8-2.0 x the CPU time of 0.8.9 (`gc_freq`), 3,000,000 small garbage cycles 2.2-2.4 x
  (`gc_small`), and 3,000 cycles of 1 MB text 2.5-2.7 x, in a tenth of the memory (`gc_big_text`: 25-46 MB
  against 270 MB).
