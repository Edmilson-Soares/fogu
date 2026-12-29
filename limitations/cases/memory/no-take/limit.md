# A value cannot go out of a field

- **Property:** `a program can move x.f and leave nil there, in constant time`.
- **0.9.2:** false, and documented (no `take`). `n.next = self.head` is refused in a method and also when the variable is local, so the most common list, a stack with `head: Node?`, cannot be written. The way round is a `list<Node>` with none or one element (`list.fg`): it works in constant time, but the type no longer says "one or none" and each node pays a list.
- **Rust:** `Option::take`. **C:** an assignment.
- **Solution:** `x.f.take()` for a field, element or variable of type `T?`: it gives the `T?` and leaves `nil`. In `own.rs` it is a change of `x` (as `pop`, which already moves out of a list), so nothing may be viewing it; in `lower.rs`, read the word and write 0. It is refused where a field cannot be replaced (inside a global). No rule becomes weaker: `nil` is a valid value of the field at every moment.
- **Not known:** whether the name `take` is already used by programs in their own structs; as a method of `T?` it does not collide.
- **Review:** `take` has to end a check for `nil` made before, as a call of a method does, or it opens a hole in the types.
