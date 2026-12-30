# A server without descriptors comes back by itself (holds)

- **Property:** `idle connections >= descriptors  =>  a new request has an answer after the time of the server`, even if the idle ones are never closed by their clients.
- **0.9.2:** true: with 64 descriptors, 100 idle connections and `setTimeout(1000)`, a new request is answered after about 1 s. `next` in `std/http.fg` waits 20 ms after an `accept` that fails and tries again.
- **What it does not say:** until then no new request is answered, up to 30 s with the time that nobody changes, on macOS the new connections were reset, and the server writes nothing to `stderr` about it. One line in the log, at most once a minute, would help. Closing the oldest idle connection when `accept` gives `EMFILE` would let the new one in at once.
- **Rust and C:** no HTTP in their standard libraries, so there is no program beside it.
