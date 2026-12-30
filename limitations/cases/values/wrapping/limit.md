# There is no arithmetic modulo 2^64

- **Property:** a program can calculate `(a * b) mod 2^64` and `(a + b) mod 2^64` directly.
- **0.9.2:** no. `*` stops with `integer overflow`, which is right and documented; `<<` and `u64(x)` do keep the low bits, but no product or sum does. A hash (FNV, xxHash), a checksum or a generator of numbers needs the product in halves, three multiplications and four masks and easy to get wrong (`halves.fg`). For `u32` it is enough to go through `u64`: `u32(u64(a) * u64(b))`.
- **Rust:** `wrapping_mul`, `wrapping_add`. **C:** any unsigned type.
- **Solution:** `wrapAdd`, `wrapSub` and `wrapMul` in `fogu:math`, for every whole type, lowered to `add`, `sub` and `mul` without the check. Functions and not operators: the place where the check is given up is seen, and the grammar does not change. Cost: small. `fnv.fg` uses these names: change it if others are chosen.
- **Not known:** nothing about speed: 100 million products with `halves` took the same 0.11 s as `wrapping_mul` of Rust, because LLVM recognizes it. This is about what is written, not about time.
