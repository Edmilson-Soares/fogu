# An answer cut short is an error (holds)

- **Property:** `err == nil  =>  len(body) == the length that the server said`.
- **0.9.2:** true for `Content-Length`, for chunks cut in the middle or without the last one, and for a connection that is reset.
- **Rust and C:** no HTTP in their standard libraries, so there is no program beside it.
- **No solution needed.** An answer without a length that ends with a normal close cannot be told from a whole one: that is HTTP, in every language.
