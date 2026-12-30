# Standard library

A standard module is imported by name, `import math from "fogu:math"` or `import { sqrt } from "fogu:math"`. It is inside the compiler: nothing to install, and no network.

`fogu:std` has all of them in one import, each with its name, and some modules contain others:

```
import std from "fogu:std"

fn main() {
    print(std.math.sqrt(2.0), std.io.path.join("a", "b"), std.io.process.os)
    print(std.time.date(2026, 12, 16, 0, 0, 0)?.year)
}
```

| | |
|---|---|
| `fogu:std` | `cli` `cron` `crypto` `csv` `events` `excel` `grpc` `html` `http` `image` `io` `json` `json5` `jwt` `log` `markdown` `math` `net` `password` `plot` `protobuf` `regex` `security` `shell` `signal` `socketio` `ssh` `sync` `time` `tls` `toml` `types` `webrtc` `websocket` `webview` `xml` `yaml` `zip` |
| `fogu:io` | `fs` `path` `process` `system`, also `fogu:fs`, `fogu:path`, `fogu:process` and `fogu:system` |
| `fogu:net` | `tcp` `udp`, also `fogu:net/tcp` and `fogu:net/udp` |
| `fogu:process` | `stdin` `stdout` `stderr` (and `io`, with the three) |

Only what a program uses goes into it: with `import std` the executable has the same size as with the import of one module.

## How stable each module is

In every 0.9.x the functions of this page keep their name, their types and their meaning, but for the [experimental modules](#experimental-modules); only a defect changes one, and the notes of the version say so. This is not 1.0: a later version may change the language, and its notes will say how to go from one to the other.

| Module | What it does not have | What may change in a later 0.9.x |
|---|---|---|
| text, lists, bytes | a position in a text is of a character, and at a random place of a long text that is not ASCII it is not found at once | — |
| `fogu:cli` | the newest one, with no use yet outside its tests. No prompts, colours, bars or tables, no list of accepted values, no values from the environment | functions are added |
| `fogu:crypto` `fogu:password` `fogu:jwt` | new, but for `randomBytes`. No agreement of keys, no streams: what is encrypted is all in memory | — |
| `fogu:csv` `fogu:log` | new | functions are added |
| `fogu:toml` `fogu:regex` `fogu:events` `fogu:sync` | new | functions are added |
| `fogu:fs` `fogu:path` | permissions of files, watching a folder, reading a file in parts | functions are added |
| `fogu:process` `fogu:system` | talking to a program while it runs: its output comes at its end | functions are added |
| `fogu:websocket` `fogu:protobuf` `fogu:grpc` | new, with no use yet outside their tests ([what is missing](#fogugrpc)) | functions are added |
| `fogu:http` | its HTTP/2 and its events (SSE) are new. Any other answer or body sent in parts as it is made | errors get a code besides the message |
| `fogu:json` | reading a text in parts; changing a text into a struct | errors get a code besides the message |
| `fogu:math` | numbers of any size, matrices | — |
| `fogu:net` | sockets of a file (Unix) | functions are added |
| `fogu:signal` | on Windows, all but Ctrl+C, Ctrl+Break and the end of the session | — |
| `fogu:test` | `expect` for durations, mocks, coverage | matchers are added |
| `fogu:time` | named zones (`America/Sao_Paulo`) | — |
| `fogu:tls` | the newest one: its functions had less use than the others. It does not look at the `keyUsage` of a server certificate | the options |

### Experimental modules

These 18 are new in 0.9.3 and **experimental**: `fogu:json5`, `fogu:yaml`, `fogu:xml`, `fogu:markdown`, `fogu:html`, `fogu:embedded`, `fogu:cron`, `fogu:shell`, `fogu:ssh`, `fogu:security`, `fogu:zip`, `fogu:excel`, `fogu:image`, `fogu:plot`, `fogu:types`, `fogu:socketio`, `fogu:webview` and `fogu:webrtc`.

They work and have tests, but no program outside the project has used them yet. A later 0.9.x may change the name, the types or the meaning of their functions, and its notes will say so. If a program depends on one, keep to one version of Fogu until you have read the notes of the next.

## How a module is made

- `std/<name>.fg` is a normal Fogu module: what has `export` is the API, with the same rules for types and ownership as any program. `import * as fs from "fogu:fs"` with `export { fs }` puts a module inside another.
- What needs the system is in `crates/fogu-std`, in Rust. Its functions are `extern` in the `.fg`, with a prefix (`fogu_<name>_`) that a program cannot declare. `scripts/std.sh` compiles them for each target into `prebuilt/std.pack`, which goes inside the compiler.
- `src/frontend/stdlib.rs` lists the modules, and `src/frontend/runtime.rs` the native functions for the JIT.
- The tests are in `tests/std`, for JIT and native, with the check of leaks. Where Fogu 0.8 has the same function, the expected output comes from it.

The native side gives text to a module in a buffer of its own (`String(p)` copies it) and an error as a message that the module puts in `error(...)`. What has to wait there gives the turn to the other tasks: for a connection with `task::wait_system`, and for a call that stops a thread with a `Pool` of `runtime/worker.rs`, which makes it in another one. The native function puts the text in the buffer only when its task is back, so two tasks do not mix theirs. Still missing: closing resources (files, sockets) at the end of a scope.

## The codes of errors

What the system refuses has a `code`, the same on every platform. It is of `fogu:fs`, `fogu:path`, `fogu:process` and `fogu:net`, and of what is written with them.

```
const text, err = fs.readText("app.json")
if err != nil {
    if err.code != "NOT_FOUND" { return err }
    print("using the defaults")
}
```

| | |
|---|---|
| files | `NOT_FOUND` `PERMISSION_DENIED` `ALREADY_EXISTS` `IS_A_FOLDER` `NOT_A_FOLDER` `NOT_EMPTY` `NO_SPACE` `READ_ONLY` `OTHER_DEVICE` |
| network | `CONNECTION_REFUSED` `CONNECTION_RESET` `CONNECTION_ABORTED` `BROKEN_PIPE` `CLOSED` `ADDRESS_IN_USE` `ADDRESS_NOT_AVAILABLE` `UNREACHABLE` `NAME_NOT_RESOLVED` `TIMED_OUT` |

Any other error of the library has the code `""`: only its message says what happened.

## Text and lists

Methods, with the names of Fogu 0.8; no import. Positions are of characters, and in `slice` a negative one counts from the end.

| | |
|---|---|
| `s.len()` `s.upper()` `s.lower()` `s.trim()` `s.trim_start()` `s.trim_end()` | |
| `s.split(sep)` `s.lines()` `s.chars()` | `list<String>`; the lines have no endings |
| `s.contains(t)` `s.starts_with(t)` `s.ends_with(t)` | `bool` |
| `s.index_of(t)` `s.last_index_of(t)` | -1 if it is not there |
| `s.replace(old, new)` `s.repeat(n)` `s.slice(start)` `s.slice(start, end)` | |
| `s.pad_start(n, fill)` `s.pad_end(n, fill)` | up to `n` characters |
| `l.push(x)` `l.pop()` `l.len()` `l.contains(x)` `l.index_of(x)` `l.join(sep)` `l.first()` `l.last()` | `first` and `last` are `nil` if the list is empty |
| `l.slice(start)` `l.slice(start, end)` `l.reverse()` `l.concat(other)` | a new list |
| `l.map(f)` `l.filter(f)` `l.each(f)` | `map` and `filter` give a new list |
| `l.sort()` `l.sort((a, b) => a.age - b.age)` | a new list; equal elements keep their order. Without a function, for numbers, `char` and text; every NaN goes to the end. The function gives any number: below 0, `a` comes first |
| `l.find(f)` `l.find_index(f)` `l.any(f)` `l.all(f)` | `nil` or -1 if there is none |
| `l.reduce((acc, x) => acc + x, 0)` | |
| `x.clone()` | a copy of a list, a map or a struct with everything inside it; only channels and functions are shared |

For `repeat`, `pad_start`, `pad_end` and `replace`, as for `bytes(n)`, the runtime counts the size before anything is made: a size that is invalid or that cannot be reserved ends the program with `out of memory`. That does not promise that every exhaustion of the memory is caught: on systems that give memory before it is used (Linux, macOS), a size that can be reserved but not filled may still slow the system down or be ended by it.

```fg
const adults = people.filter((p) => p.age >= limit).sort((a, b) => a.age - b.age)
print(adults.map((p) => p.name).join(", "))
```

- The types of the parameters come from the list. Text arrives as `str` and a struct, list or map as a reference (`&Person`), as in `for p in people`.
- The function of these methods borrows what it uses from around it, and cannot change it: `limit` and `people` stay valid after.
- What a new list has is copied. For a large list of structs that is only read, a `for` does not copy.
- A list that is a variable of the module, used by functions, cannot be borrowed: these methods, as `first` and `join`, need a variable of the function.

A method, a field or an index can be taken from a value that has no variable: `f()?.name.trim()`, `"a,b".split(",")[1]`. What is inside such a value (a list, a struct) needs a variable for the whole.

### Numbers from text

`parseInt(text)` and `parseFloat(text)` are built in, with no import, and give the number and an error. They are for text from outside the program: a query, a form, a file, a line of input.

```
const id, err = parseInt(req.query.get("id", ""))
if err { return nil, http.problem(400, err.message) }   // cannot convert 'abc' to int
const total = parseInt(a)? + parseInt(b)?
```

| | |
|---|---|
| `parseInt(text)` | `(int, error)`. Decimal digits with an optional `+` or `-`: `"42"`, `"-7"`, `"+3"`, `"007"`. A number that does not fit in 64 bits is an error (`out of range`) |
| `parseFloat(text)` | `(float, error)`. Also `"1.5"`, `".5"`, `"5."`, `"2.5e-3"`. Only finite numbers: `"inf"`, `"NaN"` and `"1e999"` are errors |

The whole text is the number: `""`, `"12x"`, `"1_000"`, `"0x10"` and spaces before or after it (`" 7"`, `"7\n"`) are errors. To accept spaces, `parseInt(s.trim())`.

`int(text)` and `float(text)` are not like these: a text that is not a number **ends the program**, with `cannot convert 'abc' to int`. They are for text that the program itself made; one HTTP request with `?id=abc` would end a whole server. They also take spaces around the number.

## Bytes

`bytes` is for what is not text: images, compressed files, protocols. It takes one byte of memory for each one, has one owner, like a list, and is lent with `&bytes`. `buffer`, its name in Fogu 0.8, is the same type.

```
const b = bytes("héllo")                    // from text, a list of int, other bytes, or a number of zeros
print(b, b[0], b.hex())                     // <6 bytes: 68 c3 a9 6c 6c 6f> 104 68c3a96c6c6f

let m = bytes(0)
m.push(1)
m.append("ok")
m.append([0, 255])
for x in m { print(x) }                     // each one is an int, 0 to 255

const key, err = bytes("68656c6c6f", "hex") // what comes from outside may be wrong
```

| | |
|---|---|
| `bytes(text, encoding)` | `(bytes, error)`; `utf8`, `hex`, `base64`, `base64url` or `latin1` |
| `b[i]` `b[i] = n` `b.len()` `len(b)` `for x in b` `for i, x in b` | a negative position counts from the end; a value outside 0 to 255 stops the program |
| `b.text()` `b.text(encoding)` `b.hex()` `b.base64()` `b.to_list()` | in a text, what is not UTF-8 becomes U+FFFD, and so does a zero |
| `b.push(n)` `b.append(x)` `b.fill(n)` `b.clear()` | they change `b` |
| `b.slice(from)` `b.slice(from, to)` `b.concat(x)` `b.reverse()` `b.clone()` `b.split(by)` | new bytes |
| `b.index_of(x)` `b.index_of(x, from)` `b.contains(x)` `b.starts_with(x)` `b.ends_with(x)` | -1 if it is not there |
| `b.read_u16(at)` `b.write_u16(at, n)` | also `u8 i8 i16 u32 i32 i64 f32 f64`; with one more argument, `true`, the biggest byte comes first |
| `a == b` `a != b` | by what they have |

Where `x` is, and in every function of `std` that takes bytes, text, a list of int or one byte also serve.

Differences from Fogu 0.8: the names are like the others here (`to_list`), `push` and `append` do not return the bytes, `reverse` gives new ones, and decoding gives an error that has to be checked.

## `fogu:jwt`

```
import * as jwt from "fogu:jwt"
import * as json from "fogu:json"

fn main() {
    let claims = json.object()
    claims.setText("sub", "42")
    let s = new jwt.Signer("the secret")
    s.expiresIn = 3600
    const token = s.sign(&claims)?

    let v = new jwt.Verifier("the secret")
    v.algorithm = "HS256"
    v.leeway = 5
    print(v.verify(token)?.text("sub")?)
}
```

| | |
|---|---|
| `sign(&claims, key)` `verify(token, key)` | `(String, error)`, `(json.Json, error)`: a `Signer` and a `Verifier` without options. `verify` is for a key in PEM: for a secret, a `Verifier` with its `algorithm` |
| `decode(token)` | `(Token, error)`: `header` and `payload`, without verifying anything |
| `new Signer(key)` `s.sign(&claims)` | `algorithm`, `expiresIn` and `notBefore` (seconds), `issuer`, `audience`, `subject`, `id`, `keyId` (`kid`), `typ`, and `timestamp` (`iat`, which is added) |
| `new Verifier(key)` `v.verify(token)` | `algorithm`, `issuer`, `audience`, `ignoreAudience`, `subject`, `leeway` (seconds), `maxAge` (seconds since `iat`, which cannot be in the future), `ignoreExpiration` |
| `v.verifyWith(token, &keys)` | with a set of public keys, as an identity provider publishes it: the `kid` of the token chooses the key |

- The key is a secret, or PEM as in `crypto.sign` and `crypto.verify`. An empty one ends the program in `sign`, and is an error in `verify`.
- A secret for HS256 needs 32 random bytes or more, as `crypto.randomHex(32)`: who has a token can try words against it, with no limit. A short one is not refused.
- A public key that is not PEM (its base64 or hexadecimal, a certificate, a line of OpenSSH, a JWK), also inside quotes or in base64 again, is refused as a secret, because who knows it could make tokens. This does not see every form: the 32 bytes of an Ed25519 key alone are like any secret, and a program that says HS256 with them accepts tokens from whoever has the key.
- A token with `aud` needs a `Verifier` with `audience`: without it, it is an error (RFC 7519, 4.1.3), because it may be for another program. `ignoreAudience = true` accepts it, whoever it is for.
- The algorithm is that of the program, or else that of the key: RS256, ES256, ES384 or EdDSA for PEM. To verify with a secret the program has to say it, `algorithm = "HS256"`; only `sign` takes it for granted. If it were guessed, a public key written in a way that is not PEM would be a secret that everyone knows. The one that the token says has to be the same, and nothing else comes from it: a token with another algorithm, with `none`, or signed with a public key as if it were a secret, is refused.
- `exp`, `nbf` and `aud` are always looked at, if the token has them; the others, if the `Verifier` has them. One with another type is an error.
- A token with `crit`, or written in another way than the only one that is valid (padding, spaces), is refused.

Not yet: key sets from an address and OpenID Connect discovery, which need HTTPS, and a filter made for `app.use` of `fogu:http`. Differences from Fogu 0.8: `jwt.verify(token, secret)` is an error, and needs a `Verifier` with `algorithm = "HS256"` (there a secret accepts HS256, HS384 and HS512 alike); a token with `aud` is an error without `audience` or `ignoreAudience`.

## `fogu:log`

```
import * as log from "fogu:log"

fn main() {
    log.info("server started")
    const db = log.child(&{ module: "db" })
    db.warn("slow query")           // 2026-11-04T12:00:00.000Z WARN  slow query module=db
}
```

| | |
|---|---|
| `trace` `debug` `info` `warn` `error` `(message)` | a line, if the level lets it |
| `child(&fields)` | a `Logger` with the same functions, also `child`, which adds the fields (`map<String, String>`) to each line, in the order of their names |
| `setLevel(level)` `level()` | `trace` `debug` `info` `warn` `error` `off`. Until a program says it, that of `FOGU_LOG`, or `info` |
| `setFormat(format)` | `text` or `json`, an object in each line. Until a program says it, `json` if `FOGU_LOG_FORMAT` is `json` |
| `setOutput(to)` | `stderr` (how it starts), `stdout` or the path of a file, where the lines are added; its folder is created. It can fail. A line that later cannot be written to the file, for example with the disk full, does not stop the program: it is lost, and the first time a message goes to stderr |
| `setTime(show)` | whether the lines start with the date, in UTC |

- What a message or a field has cannot start another line or give orders to the terminal: its control characters are written as `\n` or `\u001b`, and so are the marks that change the order of the text.
- In `text`, a message can still have what looks like a field (`paid user=ana`). If other programs read the lines, use `json`, or put what comes from outside in fields, where it goes in quotes.
- Nothing is hidden: do not write passwords, tokens or keys.
- In JSON a field named `time`, `level` or `msg` is `fields.time`, `fields.level` or `fields.msg`.
- The lines have colours in a terminal, except on Windows or with `NO_COLOR`.
- Any task may write, in any core: the lines do not mix. If a file can no longer be written, the program goes on.

Differences from Fogu 0.8: the fields are text, also in JSON, and only `child` takes them: `log.child(&{ ms: `${ms}` }).info("done")`. An unknown level or format ends the program.

## `fogu:csv`

```
import * as csv from "fogu:csv"

fn main() {
    const people = csv.parse("name;age\nAna;30\nBob;25\n")?
    print(people[0]["name"])
    print(csv.stringify(&people))
}
```

| | |
|---|---|
| `parse(text)` `read(path)` | `(list<map<String, String>>, error)`: the first row has the names. A row with fewer cells has `""` in the others; one with more is an error |
| `rows(text)` | `(list<list<String>>, error)`: every row, also the first one |
| `stringify(&rows)` `write(path, &rows)` | the names that any row has, and then the rows |
| `stringifyRows(&rows)` | of a list of lists |
| `new Format(delimiter)` | the same functions, with another delimiter (`""` to guess it), `trim` (the spaces around each cell) and `columns` (which ones to write, and their order) |

To read, the delimiter is the one of `,` `;` tab and `|` that the first line has more times, and to write, a comma. A cell in quotes may have delimiters, lines and quotes (twice). Empty lines and the mark that Excel writes at the start do not count; a name that comes again is `name_2`.

- Each row of `parse` has its names, so a small text could fill the memory. The names by the rows are 3 million at most, where a long name counts one more for each 128 characters; more is an error. `maxCells` of a `Format` is another limit: each one takes 150 to 300 bytes. `rows` has no limit, and takes memory as the text does.
- A cell that starts with `=`, `+`, `-` or `@` is written as it is, and Excel and others run it as a formula. If the cells come from outside and the file is for a spreadsheet, put a `'` before them.

Differences from Fogu 0.8: the cells are always text (`int(cell)` and `float(cell)` make numbers of them, and end the program if they are not one), a missing one is `""` and not `nil`, and the options are those of a `Format`.

## `fogu:math`

| | |
|---|---|
| `PI` `E` `TAU` `LN2` `LN10` `SQRT2` `EPSILON` `INF` `NAN` `MAX_INT` `MIN_INT` | constants |
| `abs(x)` `min(a, b)` `max(a, b)` `clamp(x, lo, hi)` | any number type, the same for all arguments; `min` and `max` ignore a NaN if the other one is a number |
| `sign(x): int` | -1, 0 or 1 |
| `floor(x)` `ceil(x)` `trunc(x)` `round(x)` | `float` to `int`; `round` takes halves away from zero |
| `roundTo(x, digits)` `fract(x)` `lerp(a, b, t)` | `digits` may be negative. Halves go away from zero, after `x * 10^digits` is computed as a float: `roundTo(2.675, 2)` is 2.68 |
| `sqrt` `cbrt` `pow(x, y)` `hypot(x, y)` | |
| `sin` `cos` `tan` `asin` `acos` `atan` `atan2(y, x)` `sinh` `cosh` `tanh` `asinh` `acosh` `atanh` `degrees` `radians` | |
| `exp` `exp2` `expm1` `log` `log2` `log10` `log1p` | `log` is the natural logarithm |
| `isNaN` `isInf` `isFinite` | |
| `gcd(a, b)` `lcm(a, b)` `factorial(n)` `isPrime(n)` | `int` |
| `band` `bor` `bxor` `bnot` `shl` `shr` `ushr` `popcount` `clz` `ctz` | bits of an `int`; a shift of 64 or more gives 0 (`shr` keeps the sign), and a negative one goes the other way |
| `sum(&l)` `mean(&l)` `median(&l)` | `list<float>`; the list is not changed |
| `random()` `uniform(lo, hi)` `randomInt(lo, hi)` `seed(n)` | xoshiro256**: **never for keys, tokens, salts or passwords**, which come from [`crypto.randomBytes`](#fogucrypto); `random` is in [0, 1), `randomInt` includes both ends |

A mistake in the arguments (`factorial(-1)`, `clamp` with `lo > hi`, `mean` of an empty list, `floor` of a NaN) and an integer result that does not fit end the program with a message. What a floating-point function cannot calculate is NaN, as in C.

### Differences from Fogu 0.8

| Fogu 0.8 | Fogu 0.9 |
|---|---|
| `math.sqrt(4)` | `math.sqrt(4.0)`: there are no implicit conversions |
| `round(x, digits)`, `log(x, base)` | `roundTo(x, digits)`, `log(x) / log(base)` |
| `min` and `max` of any number of values or of a list | of two values |
| `sign(2.5)` is `1.0` | `1` |
| `choice(list)`, `shuffle(list)` | do not exist yet: `list[math.randomInt(0, len(list) - 1)]` |

## `fogu:io`

Names are UTF-8 and paths are written with `/`, also on Windows, where `\` is accepted too.

### `io.fs`

| | |
|---|---|
| `readText(path)` `readLines(path)` | `(String, error)`, `(list<String>, error)`; the lines have no endings (`\n` or `\r\n`) |
| `writeText(path, text)` `append(path, text)` | `writeText` creates the file or replaces it |
| `writePrivate(path, data)` | as `writeAtomic`, and a new file can only be read by its user (on Windows, what its folder says); so can one that takes the place of a link |
| `writeAtomic(path, text)` | the same as `writeText`, but the file has the old text or the new one, never a part, even if the power goes. For what a program cannot lose. Through a link, the file that it names changes, and the link stays |
| `fsync(path)` `sync(path)` | when it returns, what was written to the file is on the disk. Of a folder, its names: after a new file or a `move` |
| `exists` `isFile` `isDir` | `bool`; links are followed |
| `readBytes(path)` `writeBytes(path, data)` | any file, such as an image. `data`, also in `append` and `writeAtomic`, can be `bytes` or text |
| `stat(path)` | `(Stat, error)`: `size`, `isFile`, `isDir`, `modified` (ms since 1970) |
| `list(path)` `glob(pattern)` | the names inside a folder, or the paths like `src/*.fg`, sorted |
| `find(pattern)` | `(list<String>, error)`: as `glob`, and an error if it could not look in one of the folders. `glob` gives what it found, and tells the first problem in `stderr`. A folder that does not exist is not a problem |
| `mkdir(path)` | and those above it; an existing folder is not an error |
| `remove(path)` `removeAll(path)` | `remove`: a file or an empty folder. A link is removed, not what it points to |
| `copy(from, to)` `move(from, to)` | `copy` is for files; what `to` had is replaced |
| `realpath(path)` `cwd()` `tempDir()` | |

A file with a zero byte, or with bytes that are not UTF-8, is not text: `readText` and `readLines` give an error, and never change what they read, so a file read and written back is the same. `readBytes` takes any file, and `readBytes(path)?.text()` turns what is not UTF-8 into U+FFFD, on purpose.

While a task reads or writes a file, lists a folder, searches with `glob`, copies, uses `fsync` or `removeAll`, the other tasks go on. For a task these functions are a wait, as `sleep` is: a global `let` that was read before may have changed after. `stat`, `exists`, `mkdir`, `remove`, `realpath` and a `move` inside one disk answer at once, and do not give the turn. A relative path is looked up when the operation begins, which after a `chdir` may be in the new folder. When the program ends, or calls `exit`, a write that has begun is finished; the task that asked for it does not go on.

### `io.path`

| | |
|---|---|
| `join(a, b)` `normalize(p)` `isAbsolute(p)` `dirname(p)` `basename(p)` `stem(p)` `extname(p)` `sep` | only text: the file may not exist |
| `absolute(p)` `real(p)` | from the working folder; `real` resolves links and gives an error if the file does not exist |
| `isInside(base, p)` `safeJoin(base, name)` | for names that come from outside: `safeJoin` is an error if the result is not inside `base` (`..`, an absolute path, `C:`, `//server/share`). `join("data", "../x")` is `x` |

On Windows `safeJoin` also refuses the names that do not open a file of that name: a device (`CON`, `PRN`, `AUX`, `NUL`, `COM0` to `COM9`, `LPT0` to `LPT9`, also with `¹²³`, `CONIN$`, `CONOUT$`), with an extension or not and in any case (`con.txt`, `Aux.tar.gz`), a part with a `:` (`a:b`, a stream of the file), and a part that ends in a dot or a space (`a.`, `a `), which Windows drops. On the other systems these are names like any other.

### `io.process`

| | |
|---|---|
| `run(program, args)` | `(Output, error)`: `ok`, `code`, `stdout`, `stderr`, `timedOut`. A code that is not 0 is not an error. No shell reads the arguments; on Windows `.bat` and `.cmd` are refused, because they cannot receive any argument safely |
| `runBytes(program, args)` | `(BytesOutput, error)`: the same, with `stdout` and `stderr` in `bytes`. A text has no zero byte, and `run` gives an error for an output that has one |
| `exec(program, args)` | the same, but what the program writes goes to the terminal as it happens |
| `spawn(program, args)` | `(Process, error)`, at once: `pid`, `isRunning()`, `wait()` (the code), `kill()` |
| `shell(command)` | as `run`, with `sh -c` or `cmd /C`. Never with text from outside |
| `new Command(program, args)` | with `cwd`, `env` (more variables), `input` (text for its input) and `timeout` (ms, then it is ended), and then `run()`, `runBytes()`, `exec()` or `spawn()` |
| `env(name): String?` `setEnv(name, value)` `unsetEnv(name)` `environment()` | `environment` is a `map<str, String>` |
| `args` `pid` `os` `arch` | constants. `os`: `linux`, `macos`, `windows`; `arch`: `x86_64`, `aarch64`, `arm`; `args`: `fogu run app.fg -- a b`, without the name of the program |
| `cwd()` `chdir(path)` `execPath()` `exit(code)` | a program that ends, or calls `exit(0)`, when what it printed could not all be written ends with an error and the code 1. The system keeps 8 bits of a code: one that is not 0 and would be 0 there, as 256, is 255 |
| `stdin.readLine()` `stdin.read()` `stdin.readAll()` | a line, or what arrived; `nil` at the end. They read text: an input with a zero byte ends the program with an error |
| `stdin.readBytes()` | all the input, with any bytes |
| `stdout.write(text)` `stdout.writeLine(text)` | and the same in `stderr` |
| `on(name, f)` `off(name)` `emit(name, data)` | signals and events: those of `fogu:signal` |
| `stdin.isTerminal()` | and in `stdout` and `stderr`: to know if there is someone to ask, or if colours make sense |

```
let build = new process.Command("make", ["all"])
build.cwd = "project"
build.env["MODE"] = "release"
build.timeout = 60000
const out = build.run()?
if !out.ok { process.stderr.writeLine(out.stderr) }
```

While a program runs, or the input has nothing, the other tasks go on (on Windows the input still stops them). An empty list of arguments needs a type where there is none: `const none: list<String> = []`.

### `io.system`

`args`, `info` (`os`, `arch`, `cores`, `pid`, `family()`, `env(name)`), `time()` in seconds, `readLine()`, `write(text)`, `writeError(text)`, `exit(code)`.

### Differences from Fogu 0.8

`join` has two arguments, and `basename("..")` is `..` instead of nothing. The options of `run` and `spawn` are fields of `Command`, because there are no optional arguments. There are no streams of files yet.

## `fogu:crypto`

```
import * as crypto from "fogu:crypto"

fn main() {
    print(crypto.hash("sha256", "abc"))
    const box = crypto.encrypt("card 4242", "my secret")
    print(crypto.decrypt(box, "my secret")?)
    const pair = crypto.generateKeyPair("ed25519")
    const signature = crypto.sign("EdDSA", pair.privateKey, "pay 10 to ana")?
    print(crypto.verify("EdDSA", pair.publicKey, "pay 10 to ana", signature)?)      // true
}
```

The algorithms are those of RustCrypto and dalek, in Rust; nothing of the system is needed. Data and keys are bytes or text.

| | |
|---|---|
| `hash(algorithm, data)` `hashBytes(algorithm, data)` `hashFile(algorithm, path)` | in hexadecimal, or bytes: `hashBytes(...).base64()`. `sha256`, `sha384`, `sha512`, and for old data `sha1` and `md5`, which are not safe |
| `hmac(algorithm, key, data)` `hmacBytes(algorithm, key, data)` | the same algorithms. An empty key ends the program: it is a variable that nobody set |
| `equal(a, b)` | in a time that does not say where they differ, for tokens and codes |
| `randomBytes(n)` `randomHex(n)` | `(bytes, error)` and `(String, error)`: `n` new bytes from the system, 0 to 1 MiB (1048576) in one call, as they are or in hexadecimal. A negative `n` or one above that is an error, as is a system that gives no random bytes: there is no other source to fall back on |
| `randomInt(min, max)` | a whole number from the same source, both ends included |
| `encrypt(data, key)` `decrypt(box, key)` `decryptBytes(box, key)` | AES-256-GCM, as text in base64. `key` is a password (Argon2id) or 64 hexadecimal digits. To decrypt, a wrong or empty key and altered data are errors; to encrypt, an empty key ends the program. With Fogu 0.8 it goes only one way: see below |
| `encryptFile(from, to, key)` `decryptFile(from, to, key)` | the same for a file, which is all in memory; how many bytes it wrote. If it fails, `to` stays as it was, and it can be the same file. What `decryptFile` creates can only be read by its user, as with `fs.writePrivate` |
| `seal(cipher, key, data, extra)` `open(cipher, key, sealed, extra)` | for a key of bytes: `aes-128-gcm`, `aes-256-gcm` or `chacha20-poly1305`. The result is the nonce (12 random bytes), the data and the tag; `extra` (`""` for none) is not in it, but has to be the same. Use a key for 2^32 messages at most: with more, two could have the same nonce, which breaks it |
| `generateKeyPair(algorithm)` | `KeyPair`: `algorithm`, `privateKey` and `publicKey`, in PEM. `ed25519`, `p256`, `p384`, `rsa` (2048 bits), `rsa-3072`, `rsa-4096` |
| `sign(algorithm, privateKey, data)` | `(bytes, error)`. `RS256` `RS384` `RS512` `PS256` `PS384` `PS512` `ES256` `ES384` `EdDSA`; of ECDSA it is `r` and `s` |
| `verify(algorithm, key, data, signature)` | `(bool, error)`. `key` is a public key, a certificate (only its key: nothing else of it is checked) or a private key; the signature is bytes, and that of ECDSA can also be in DER, as OpenSSL writes it. The error is a key that does not serve, such as RSA with less than 2048 bits |
| `jwk(key)` `fromJwk(&jwk)` | a public key as a JSON Web Key, and back to PEM |
| `uuid()` `uuidv4()` `uuidv7()` `uuidv5(namespace, name)` `uuidInfo(text)` | random; in the order of creation; from a name, with the namespace `dns`, `url`, `oid`, `x500` or a UUID. `uuidInfo` gives `version`, `variant` and `time` |
| `hex(data)` `base64(data)` `base64url(data)` `fromHex(text)` `fromBase64(text)` | the last two are for text; for any bytes, `bytes(text, "base64")` |
| `hashPassword(pw)` `verifyPassword(pw, hash)` | those of `fogu:password` |

The random source is the one of the system, through the `getrandom` crate: `getrandom(2)` on Linux, or `/dev/urandom` on kernels older than 3.17; `CCRandomGenerateBytes` on macOS; `ProcessPrng` on Windows. `math.random`, `math.randomInt` and `math.uniform` must never be used for secrets: whoever sees some of their numbers can tell the next ones, and `seed` makes them all known. Mixing them with the time or with a hash does not change that.

An unknown algorithm ends the program, and so does an empty key, except to decrypt: there it may be what a user wrote, and it is an error. What takes long (a password, the primes of RSA) goes to other threads, and the other tasks go on. The native side erases its copies of keys and passwords, but not the texts of the program.

### Coming from Fogu 0.8: keep a copy of what is encrypted

- Fogu 0.9 reads what 0.8 encrypted, with `encrypt` or `encryptFile`.
- **Fogu 0.8 cannot read what 0.9 encrypts.** The format has another version, where the salt is authenticated too.
- To read does not change a file. When a program reads one of 0.8 and writes it again with `encrypt` or `encryptFile`, it is in the new format, and 0.8 answers that the data was not made by `crypto.encrypt`: there is no way to write the old one.
- So, **before a program of 0.9 writes files that 0.8 made, keep a copy of them**, until nothing with 0.8 needs them. While both versions use the same files, only 0.8 can write them.

### Differences from Fogu 0.8

The options are other functions: `hashBytes` for `{ base64 }`, `decryptBytes` for `{ bytes }`, `"rsa-4096"` for `{ bits }`. `verify` takes the signature as bytes (`bytes(text, "base64url")?`) and the key as PEM (`fromJwk` for a JWK), and `jwk` gives a `json.Json`, to which `setText("kid", ...)` adds an id. There is no key agreement, as in Fogu 0.8.

## `fogu:password`

```
import * as password from "fogu:password"

fn main() {
    const stored = password.hash("hunter2")                 // $argon2id$v=19$m=19456,t=2,p=1$...
    if password.verify("hunter2", stored)? { print("welcome") }
}
```

| | |
|---|---|
| `hash(pw)` | Argon2id with the parameters of OWASP and a random salt |
| `verify(pw, hash)` | `(bool, error)`, with a hash of any of the algorithms, also from other programs. A text that is not a hash, or one above the limits below, is an error |
| `needsRehash(hash)` | `(bool, error)`: it is weaker than those of `hash`. After a login, store a new one |
| `info(hash)` | `(Info, error)`: `algorithm`, `version`, its parameters and `length` |
| `new Hasher(algorithm)` | `hash(pw)` (here with an error), `verify` and `needsRehash` with other options. `algorithms` has the names: `argon2id` `argon2i` `argon2d` (`memory` in KiB, `time`, `parallelism`), `bcrypt` (`cost`, 12), `scrypt` (`n`, `r`, `p`), `pbkdf2-sha256` and `pbkdf2-sha512` (`iterations`) |
| `h.pepper` | a secret kept outside the database, needed again to verify; `nil` for none. An empty one is an error |
| `limitMemory(kib)` | what all the hashes that are being made may take together |
| `generate(length)` `new Generator()` | a new password; `lower`, `upper`, `digits` and `symbols` are the characters to use, `""` for none, and `excludeAmbiguous` leaves out `Il1O0o` |
| `passphrase(words)` | words of a list, with `-`: about 10 bits each. 5 for an account, where each attempt is slow; 7 or more for the key of something encrypted |

- The hashes are made in as many threads as there are cores, and the next ones wait: a server goes on answering while it verifies many logins.
- The memory of all of them together is limited to 2 GiB, or 256 MiB in a 32-bit system. `limitMemory` makes it less: a machine with little memory, or a container, needs it, because a hash that comes from outside may ask for all that the limit allows. Also refused: `memory * time` above 8 GiB, scrypt with `n` = 1, `p` above 64 or 8 GiB of work, a bcrypt cost above 20, and more than 20 million iterations.
- bcrypt only looks at 72 bytes. A longer password is an error in `hash` and `false` in `verify`; with a pepper there is no limit.

`strength` of Fogu 0.8, which estimates how long a password resists, is `security.passwordStrength` here.

## `fogu:http`

A server and a client of HTTP/1.1, also with TLS (https).

```
import * as http from "fogu:http"
import * as signal from "fogu:signal"

fn main() {
    let app = http.server()
    app.get("/", fn(req) { return http.html("<h1>Hello</h1>"), nil })
    app.get("/users/:id", fn(req) { return http.text("user " + req.params["id"]), nil })
    app.listen("127.0.0.1:8080")?
    signal.wait()           // Ctrl+C
    app.close()
}
```

With the routes in one place, `http.serve` makes the server and starts it:

```
const app = http.serve({
    port: 8080,
    routes: {
        "/": (req) => { return http.html("<h1>Hello</h1>"), nil },
        "GET /users/:id": (req) => { return http.text("user " + req.params["id"]), nil },
    },
})?
signal.wait()
app.close()
```

`examples/http_api.fg` is an API with JSON.

### Server

| | |
|---|---|
| `http.serve({ port: 8080, routes: { "/": f } })` | `(http.Server, error)`: a server that already answers. `"/users"` is a route of every method, and `"POST /users"` of that one |
| `http.Options` | `host` (`"127.0.0.1"`: only this machine; `"0.0.0.0"` for the others too), `port` (8080), `routes`, `maxBody` (bytes), `timeout` (ms) |
| `http.server()` `http.server(options)` | the same without starting: `app.listen()` uses the host and the port of the options |
| `app.get(path, f)` `post` `put` `patch` `delete` `app.on(method, path, f)` | `f` receives a `&http.Request` and returns `(http.Response, error)` |
| `app.all(path, f)` | every method. Of two routes with the same path, the one that says its method answers |
| `app.use(f)` | called before every route, in order: `nil, nil` lets the request go on, and an answer or an error ends it |
| `app.listen(address)` | starts to answer and goes on; with port 0, `app.addr()` says which one it took |
| `app.listenTls(address, &options)` | the same with https: `&new tls.ServerOptions("cert.pem", "key.pem")`, of [`fogu:tls`](#fogutls) |
| `app.close()` | no more connections; waits up to 10 s for the answers that are being made |
| `app.setMaxBody(bytes)` `app.setTimeout(ms)` | 10 MB and 30 s: the time for a whole request to arrive, and for a connection without any |

In a path, `:id` is one part and `*`, at the end, is the rest: `req.params["id"]`, `req.params["*"]`. The most exact route answers, in whatever order they are: `/users/me`, then `/users/:id`, then `/users/*`. Without a route the answer is 404, or 405 with `Allow` if the path has other methods; `HEAD` uses the route of `GET`.

| Request | |
|---|---|
| `method` `path` `params` `query` `headers` `body` `peer` `version` | `path` is decoded, with no `..` and no empty parts; the names of the headers are in lower case |
| `req.header(name)` | `String?` |
| `req.json()` | `(json.Json, error)`; that error is answered with 400 |
| `req.form()` `req.cookies()` | `map<String, String>` |

| Response | |
|---|---|
| `http.text(s)` `http.html(s)` `http.json(&value)` | with status 200 |
| `http.empty(status)` `http.redirect(to)` `http.reply(status, contentType, body)` | |
| `http.sse(call)` | sends events as they happen: [below](#events-as-they-happen-sse) |
| `r.status` `r.headers` `r.cookies` `r.body` | to change before it is returned; each of `cookies` is a `Set-Cookie` |

`return nil, http.problem(404, "no such user")` answers with that status and `{"error": "no such user"}`, also from a function that the handler calls with `?`. The status is one of an error, 400 to 599: with any other (`http.problem(200, "x")`, `http.problem(5, "x")`) the error is not sealed and the client receives a 500, and the server only takes a status of exactly three ASCII digits followed by `": "`. Any other error is a 500 `{"error": "internal error"}`, and its message goes to `stderr`: what the text says does not matter, so `error("404: table users_secret")`, from the program or from the client of another service, never reaches the client. What makes an error public is a seal at the start of its text: `http.problem(status, message)` makes the text `"\x01http:" + MAC + "\x01" + "<status>: <message>"`, where the MAC is an HMAC-SHA256 of `"<status>: <message>"` with a key that the runtime makes from 32 random bytes of the system, once in each run, the first time it needs it. The server answers with the status and message only if the seal verifies over the rest of the text; no text from outside (a query, a form, a JSON body, another service) can make a seal that does. A seal that leaks, in a body or in a log, is harmless: it only fits that same status and message, which the client already saw, and any change makes the error a 500. So `error(err.message)` of a problem is still that problem, and `error("ctx: " + err.message)` is a new text, a 500. To answer with a problem of your own, give `http.problem` the text that you want the client to see, not `err.message` of another problem: that one carries its seal, and `http.problem(502, "upstream: " + err.message)` would put that seal, JSON-escaped (`\u0001http:…`), into the answer.

```fg
const why = "no access for " + name
const _, err = lookup(name)                                   // may be http.problem(403, why)
if err { return nil, http.problem(502, "upstream: " + why) }  // not "upstream: " + err.message
```

With the text in a variable of your own, the client receives `{"error": "upstream: no access for ana"}` and nothing else. If the system gives no random bytes there is no key, and every error is a 500; the log of `stderr` says so once, at the first error that needed the key: `http: no random source is available, so every http.problem answers 500`.

`err.message` and `print(err)` of a problem show the seal, with its control bytes. The runtime also takes what looks like a seal out of every text body that it writes, those of the answers of a server and those of the requests of a client (`api.send`, `api.post`, …), so that they are not cluttered with it; that is a courtesy, not what keeps the errors private, and it applies to any text: one that holds a seal, from wherever it came, loses those 71 bytes. A body of bytes (`http.binary`, or a text with a zero byte) is sent as it is; in JSON the control bytes of a seal are escaped (`\u0001`), so it does not look like one and stays. The log of `stderr` shows a problem whose seal verifies as `http: problem: <status>: <message>`, and any other error as `http: error: <text>`, whatever its text says (`error("problem: 404: x")` is `http: error: problem: 404: x`), on one line: control characters (also U+0085, U+2028 and U+2029), the format characters that hide or reorder text (U+200B to U+200F, U+202A to U+202E, U+2060 to U+2069, U+FEFF), line breaks and `\` escaped as `\n` or `\u{202e}`, at most 4 KiB, with `…(n bytes more)` after it. This is until an error has a code of its own, after beta.2.

An error that ends a program (an index out of the list, for example) ends the server. A number in a query or a form is text from the client: `parseInt(req.query.get("id", ""))` gives an error to answer with a 400, where `int(...)` would end the server.

### Several cores

`FOGU_CORES=all ./server` answers with every core, and the program is the same. Each connection goes to a core without work, as long as no route and no `use` reaches a global variable that changes, a file or a process: with one that does, every answer is made on the first core, one at a time, and nothing has to be protected. A `const` can be read from any core. What the requests share goes in a task of its own, with a channel.

| requests per second, macOS Intel with 4 cores | 1 core | 2 | 4 |
|---|---|---|---|
| a short text | 32 000 | 56 000 | 93 000 |
| one that computes for 0.6 ms | 1 600 | 3 300 | 5 450 |

### Client

| | |
|---|---|
| `http.get(url)` `head` `delete` | `(http.Response, error)` |
| `http.post(url, &value)` `put` `patch` | with a JSON body |
| `http.request(method, url)` and `http.send(call)` | with `call.headers` and `call.body`, or `call.data` with bytes, for the others |
| `http.client(base, options)` | the same functions as methods, for paths of `base`. It keeps its connections for the next requests. The options can be left out: `{ timeout: 5000, headers: {...} }`, with the names of the fields |
| `c.headers` `c.timeout` `c.maxBody` `c.redirects` `c.close()` | the headers go in every request; 30 s, 10 MB and 10 redirects ([what goes with them](#https)) |
| `r.ok()` `r.status` `r.body` `r.bytes()` `r.json()` `r.header(name)` `r.cookies` | |
| `http.encode(text)` | for one part of a path or of a query |
| `http.plain(base)` | a client that refuses https, for a smaller program |

### https

```
let api = http.client("https://127.0.0.1:8443")
api.ca = "ca.pem"                               // also trusts this authority; not needed for public sites
print(api.get("/")?.body)
```

An address with `https://` needs nothing else: the certificate has to be valid, for that host, and signed by an authority that the system trusts ([which ones](#authorities)). The error says what is wrong: `https://example.com: the certificate expired on 2026-01-01`.

| In the client, or in one call | |
|---|---|
| `ca` | authorities to trust besides those of the system |
| `cert` `key` | a certificate of the client, for the servers that ask for one |
| `insecure` | only in a call: accepts any certificate. Whoever is in the middle can read and change everything |
| `allowDowngrade` | follows a redirect from https to http, which is refused without it: the request would go again in clear text, with its headers and, after 307 and 308, its body |

The first three are text in PEM or the name of a file. A connection is only used again by requests that trust the same, and one of an `insecure` call never is.

A redirect to another place (another scheme, host or port) takes with it the method, the body (only after 307 and 308) and the headers of the client and of the call, except `Authorization`, `Cookie`, `Proxy-Authorization` and `Host`. For https there, the `ca` of the client stays, and the `ca`, `insecure`, `cert` and `key` of the call, and the certificate of the client, do not: they were for the first place. Any other header that has a secret, such as `X-Api-Key`, goes too: for those, `c.redirects = 0`, and follow the `location` of the answer after looking at it.

A program with `http.client`, `http.get` and the others has the code of TLS, also if its addresses begin with `http://`: a redirect can lead to https. With only `http.plain`, and in a program that only serves with `listen`, it is not there.

An answer with 4xx or 5xx is not an error; not having an answer is.

### Events as they happen (SSE)

`http.sse(call)` answers with a stream of events (Server-Sent Events), from the server to a page. `call` runs after the headers are sent, and the connection closes when it returns.

```fg
import * as http from "fogu:http"
import * as json from "fogu:json"
import * as time from "fogu:time"

fn main() {
    let app = http.server()
    app.get("/clock", fn(req) {
        return http.sse(fn(s) {
            for i in 0..3 {
                s.send(`tick ${i}`)?
                time.sleep(100)
            }
            let total = json.object()
            total.setInt("n", 3)
            s.sendJson(&total, "total")?
            return nil
        }), nil
    })
    app.listen("127.0.0.1:8080")?
    print(http.get("http://127.0.0.1:8080/clock")?.body)
    app.close()
}
```

The page needs no library:

```js
const news = new EventSource("/clock")
news.onmessage = (e) => console.log(e.data)
news.addEventListener("total", (e) => console.log(JSON.parse(e.data)))
```

| | |
|---|---|
| `s.send(text, event, id)` | the text may have several lines; the name and the id can be left out. It waits while the client does not read, up to the time of the server |
| `s.sendJson(&value, event, id)` | |
| `s.comment(text)` | what the page does not see: one now and then keeps the connection through a proxy that closes the quiet ones |
| `s.retry(ms)` | how long the page waits before it connects again |
| `s.isOpen()` | `false` after the client left or the server closed |

- When the client is gone `send` gives an error with the code `CLOSED`, or `TIMED_OUT` if it did not read, and `?` ends the function. Any other error goes to the log, and the client only sees the end.
- The page connects again by itself, with the last `id` that it received in `req.header("last-event-id")`.
- Only the function of the answer sends. Other tasks give it what to send in a channel.
- It works with HTTP/1.1 and HTTP/2. A browser opens up to 6 connections to a host with HTTP/1.1, and each `EventSource` takes one: use HTTPS, where HTTP/2 has them all in one.
- A proxy may keep the answer until it ends: for nginx, `r.headers["x-accel-buffering"] = "no"`.
- `app.close()` does not wait for them. `http.client` has no reader of events: it waits for the end of the answer.

### HTTP/2

With https, both sides offer HTTP/2 while TLS starts, and speak it if the other one has it: the program is the same. `req.version` and `r.version` say which one it was: `HTTP/1.1` or `HTTP/2`.

- A server answers the requests of a connection at the same time, up to 100. `http.serve` and `listen`, without TLS, have only HTTP/1.1.
- To leave it out: `c.http2 = false` in a client, and `options.alpn.push("http/1.1")` in the `tls.ServerOptions` of a server.
- There are no pushes, and no priorities.
- Any other answer than that of `http.sse` is sent when it is complete.
- One connection of a client makes one request at a time.

### Limits

- A body with a zero byte, as an image, is not text: `body` is empty, `json()` is an error 415, and `bytes()` gives it.
- The headers of a message have up to 64 KB and 100 names.
- What two servers could read in two ways (a repeated `Content-Length`, or one next to `Transfer-Encoding`) is refused.

### Differences from Fogu 0.8

The routes are in the options of `http.serve` or are methods (`app.get`), a handler returns a `Response` and not any value, and the options are fields or methods. The client has no cookie jar, forms or files.

### From `fogu:web` of Fogu 0.8

There is no `fogu:web`: a web application is an `http.server()`.

| `fogu:web` | `fogu:http` |
|---|---|
| `web.app()` | `http.server()`, or `http.serve({ port, routes })` |
| `app.get(path, handler)` and the others | the same methods; the handler returns a `Response` |
| `app.use(fn)` | `app.use(fn)`: `nil, nil` lets the request go on, an answer or an error ends it |
| `ctx.params` `ctx.query` `ctx.headers` | `req.params` `req.query` `req.headers` |
| `web.json` `web.text` `web.html` `web.redirect` | `http.json` `http.text` `http.html` `http.redirect` |
| `app.listen(address)` | `app.listen(address)`, and `app.listenTls` for HTTPS |

Not in `http.server()` yet: `use` for one part of the paths, `after`, `onError`, `static`, a `handler()` to test without the network, signed cookies, and files in a form. For `app.ws` there is [`fogu:websocket`](#foguwebsocket).

## `fogu:websocket`

Messages in both directions over one connection, `ws://` or `wss://` (RFC 6455).

```fg
import * as http from "fogu:http"
import * as websocket from "fogu:websocket"

fn talk(ws: &mut websocket.Socket): error {
    while true {
        const m = ws.next()?
        if m == nil { return nil }          // the other side closed it
        ws.send("you said " + m.text)?
    }
    return nil
}

fn main() {
    let app = http.server()
    app.get("/chat", fn(req) { return websocket.upgrade(req, talk)?, nil })
    app.listen("127.0.0.1:8080")?

    let ws = websocket.connect("ws://127.0.0.1:8080/chat")?
    ws.send("hello")?
    const m = ws.next()?
    if m != nil { print(m.text) }
    ws.close()
    app.close()
}
```

| | |
|---|---|
| `websocket.connect(url, options)` | a client. The options can be left out: `headers` `protocols` `timeout` `maxMessage`, and `ca` `cert` `key` `insecure` for `wss` |
| `websocket.upgrade(req, call, options)` | the answer of a route: `call` has the connection, which closes when it ends, and returns `nil` or an error, which closes it with the code 1011. The options: `protocols` `origins` `maxMessage` |
| `ws.next()` | `(Message?, error)`: waits for a message, and gives `nil` at the end |
| `m.text` `m.data` `m.binary` `m.json()` | |
| `ws.send(text)` `ws.sendBytes(&data)` `ws.sendJson(&value)` `ws.ping()` | any task can send, each one with its `ws.share()`; every message arrives whole |
| `ws.close(code, reason)` | 1000 if nothing is said |
| `ws.closeCode` `ws.closeReason` `ws.protocol` `ws.timeout` `ws.maxMessage` | 16 MB for a message, and no limit of time |

**Pages of other places are refused.** A browser sends the cookies of its user from any page, so a request with an `Origin` that is not of the same host is answered with 403. `origins: ["https://example.com"]` says which ones may, and `"*"` is any.

`app.close()` does not wait for the connections that changed to WebSocket. There is no compression, and no WebSocket over HTTP/2: browsers use HTTP/1.1 for it by themselves. There are no rooms: keep the `share()` of each connection.

## `fogu:protobuf`

Messages of Protocol Buffers (proto2 and proto3) from the text of a `.proto`, without generating code. A message is an object of [`any`](DYNAMIC.md).

```fg
import * as protobuf from "fogu:protobuf"

fn main() {
    const s = protobuf.parse(`syntax = "proto3"; message Item { string sku = 1; int32 qty = 2; }`)?
    const data = s.encode("Item", { sku: "tea", qty: 2 })?
    const back = s.decode("Item", &data)?
    print(back.sku, back.qty)
}
```

| | |
|---|---|
| `protobuf.parse(text)` `protobuf.load(path)` | `(Schema, error)`. A file can import others, found from its folder; those of `google/protobuf` are inside |
| `s.encode(name, value)` | `(bytes, error)`: the error says the field, `items[1].qty: expects an int, and it is text` |
| `s.decode(name, &data)` | `(any, error)` |
| `s.messages()` `s.enums()` `s.methods()` `s.method(name)` | what the schema has |

- The names are those of JSON (`customerName`); to write, `customer_name` is also good. A field that the schema does not have is an error, and one that is read and is not known is left out.
- A field that did not come has its zero (`0`, `""`, `false`, `[]`, `{}`). One that is a message, `optional` or of a `oneof` is not there, and reads as `nil`.
- An enum is the name of its value, or its number if it has no name. A `uint64` that does not fit in an `int` is a text with its digits.
- There are no groups, extensions or editions, and `default` of proto2 is not used. `Timestamp`, `Any` and the others are ordinary messages.

## `fogu:grpc`

Calls to functions of other programs, over HTTP/2, with the messages of `fogu:protobuf`.

```fg
import * as grpc from "fogu:grpc"
import * as protobuf from "fogu:protobuf"

const SCHEMA = `syntax = "proto3"; package demo;
message Hello { string name = 1; }
message Reply { string message = 1; }
service Greeter { rpc Say (Hello) returns (Reply); }`

fn main() {
    const schema = protobuf.parse(SCHEMA)?
    let srv = grpc.server(&schema)
    srv.handle("Say", fn(req, call) {
        if req.name == "" { return nil, grpc.status("INVALID_ARGUMENT", "a name is needed") }
        return { message: "Hello, " + req.name }, nil
    })?
    srv.listen("127.0.0.1:0")?

    let c = grpc.connect(srv.addr(), &schema)?
    print(c.call("Say", { name: "Ana" })?.message)
    c.close()
    srv.close()
}
```

| Server | |
|---|---|
| `srv.handle(method, fn(req, call))` | what answers it: `(any, error)`. If the client sends several messages, `req` is `nil`, and `call.next()` gives each one, and `nil` at the end; to give several, `call.send(value)`, and return `nil` |
| `call.metadata` `call.method` `call.peer` | |
| `srv.use(fn(call))` | before every call: an error ends it |
| `srv.listen(address)` `srv.listenTls(address, &options)` `srv.addr()` `srv.close()` `srv.setMaxMessage(bytes)` | what is handled is said before `listen` |
| `grpc.status(code, message)` | an error for the client. Of any other error the client only knows that it was `INTERNAL`, and the message goes to `stderr` |

| Client | |
|---|---|
| `grpc.connect(address, &schema, options)` | **without TLS**: for this machine, or a network that is safe |
| `grpc.connectTls(address, &schema, options)` | the options: `metadata` `timeout` `connectTimeout` `maxMessage` `ca` `cert` `key` `insecure` |
| `c.call(method, value, { timeout, metadata })` | one message and one answer. `err.code` is the status: `NOT_FOUND`, `DEADLINE_EXCEEDED`, `UNAVAILABLE` |
| `c.stream(method, options)` | `s.send(value)` `s.finish()` `s.next()` `s.close()`, for the others |
| `c.share()` | the same connection for another task; the calls of all of them go at the same time |

A message has up to 4 MB. What one side sends waits when the other one does not read. Not there yet: a new connection by itself after one that was lost, compression, metadata in the answers, `grpc.health.v1` and server reflection.

## `fogu:cli`

The arguments of a program: flags, options with a value, arguments by position, commands, and the text of `--help`.

```
import * as cli from "fogu:cli"

fn main() {
    let app = cli.command("serve", "Serves the files of a folder")
    app.version = "1.0.0"
    app.flag("verbose", "v", "Say what is served")
    app.int("port", "p", 8080, "The port to listen on")
    app.text("host", "", "localhost", "The address to listen on")
    app.argument("folder", cli.TEXT, "What to serve")

    const m = app.run()         // serve -vp 9000 ./site
    print(m.text("folder"), m.text("host"), m.int("port"), m.bool("verbose"))
}
```

`serve --help` prints this, and the program ends with 0:

```
Serves the files of a folder

Usage: serve [options] <folder>

Arguments:
  <folder>  What to serve

Options:
  -v, --verbose      Say what is served
  -p, --port <int>   The port to listen on [default: 8080]
      --host <text>  The address to listen on [default: localhost]
  -h, --help         Show this help
  -V, --version      Show the version
```

`run` is `parse` for the usual case. `parse` takes a list of text and neither prints nor ends the program, so it can be tested and a program can do something else with what it gives:

```
const m, err = app.parse(cli.args())
if err {
    process.stderr.writeLine(`error: ${err.message}`)
    process.exit(2)
}
if m.asked != "" {              // "help" or "version"
    print(m.output)
    return
}
```

| | |
|---|---|
| `cli.command(name, about)` | a new `Command`; `c.version = "1.0.0"` gives it `--version` |
| `c.flag(name, short, help)` | `--name` and `-s`: there or not. `short` is one character, or `""` |
| `c.text(name, short, default, help)` `c.int` `c.float` `c.bool` | an option with a value of that type, and what it is when it is not given |
| `c.require(name)` | that option must be given |
| `c.argument(name, kind, help)` | by position, and it must be given. `kind` is `cli.TEXT`, `cli.INT`, `cli.FLOAT` or `cli.BOOL` |
| `c.optional(name, kind, default, help)` | by position, after the others; the default is text, and `""` is none |
| `c.rest(name, kind, help)` | all the arguments that are left, none or more: the last one |
| `c.command(sub)` | a command inside this one, with its own options and arguments: `app logs --lines 5` |
| `c.parse(args)` | `(Matches, error)`. It takes the list: `c.parse(["-v", "x"])`, `c.parse(cli.args())` |
| `c.run()` | `Matches` of the arguments of the program. `--help` and `--version` print and end with 0; an error is printed to the errors, and it ends with 2 |
| `c.help()` `c.usage()` | the text of `--help`, and its line `Usage: ...` |
| `cli.args()` | the words after the name of the program, a new list: `process.args` |
| `m.text(name)` `m.int(name)` `m.float(name)` `m.bool(name)` | the value, or the default. `text` is of any kind, as it was written; `float` also reads an int; `bool` also a flag |
| `m.count(name)` `m.has(name)` | how many times it was given (3 for `-vvv`), and whether it was |
| `m.texts(name)` `m.ints(name)` `m.floats(name)` | all that were given, in order: of an option that is repeated, or of `rest` |
| `m.command` | the command that was chosen, `""` if none, `"remote add"` for one inside another |
| `m.asked` `m.output` | `"help"` or `"version"` and the text to show, if that was asked for; then there are no values |

How the arguments are read:

- `--port 8080`, `--port=8080`, `-p 8080`, `-p8080` and `-p=8080` are the same. Flags go together, and the last letter may take a value: `-vfp 8080`.
- An option that takes a value takes the next word, whatever it is: `--offset -5`, `--name --x`. A flag takes none: `--verbose=yes` is an error.
- An option that is repeated keeps the last value; `m.texts` has all of them.
- Options and arguments may be mixed. After `--` everything is an argument. `-` alone is an argument, and so is a negative number (`-5`, `-.5`), unless the command has an option with that character.
- An int is a sign and digits, in the range of `int`; a float is digits with a sign, a point and an exponent (`1`, `-0.5`, `.5`, `1e3`), not `inf` or `nan`, and not too large; a bool is `true` `false` `yes` `no` `on` `off` `1` `0`, in any case. A value that is not of its kind is an error, never the end of the program.
- A command has its options before its name: `app -q logs -n 5`, and not `app logs -q`. With a command chosen, `m` has the values of both. A command with commands has no arguments by position, and its command may be left out (`m.command == ""`).
- `--help` and `-h` are of every command, and `--version` and `-V` of those with a version, unless the command declares that name or letter. The help that was asked for comes before the errors in what is after it, not before those that come first.
- The errors: `unknown option '--prot'`, `unknown option '-x' in '-vxf'`, `the option '--port' needs a value`, `the option '--verbose' takes no value`, `invalid value 'abc' for '--port': not a whole number`, `the option '--token' is required`, `the argument <folder> is missing`, `unexpected argument 'x'`, `unknown command 'x'`.
- A mistake in what was declared (a name twice, an argument after `rest`, a default that is not of its kind) is the error of `parse`, starting with `cli:`. Asking a `Matches` for a name that was not declared, or for another kind (`m.int` of a text), ends the program: it is a mistake in it, not in its arguments.
- Limits: the time and the memory grow with the number and size of the arguments, which the system limits; nothing is read twice.

### Differences from Fogu 0.8

Only the arguments are here: the prompts, colours, spinners, bars and tables of `fogu:cli` in Fogu 0.8 are not. There, `cli.parse(spec, argv)` takes a map that describes everything and gives a map of values of any type; here the command is declared with methods and the values are read by type. By default it printed the help or the error and ended the program, which is now `run`; `parse` never does. Not here: `choices`, `env`, and `count` as a type (any flag has `m.count`).

## `fogu:json`

```
import * as json from "fogu:json"

fn main() {
    const d = json.parse("{\"user\": {\"name\": \"Ana\", \"tags\": [\"a\", \"b\"]}}")?
    print(d.text("user.name")?, d.text("user.tags[0]")?, d.size("user.tags")?)

    let o = json.object()
    o.setText("name", "Rui")
    o.setInt("age", 30)
    print(o.stringify())        // {"name":"Rui","age":30}
}
```

A value is read with the path to it: `user.tags[0]`, `[-1]` for the last one, `["a key"]` for a key with `.` or `[`, and `""` for the value itself.

| | |
|---|---|
| `json.parse(text)` | `(Json, error)`; the error says the line and column. Up to 200 levels |
| `d.text(path)` `d.int(path)` `d.float(path)` `d.bool(path)` | the value and an error, if there is nothing there or it is of another type; `float` also reads an int |
| `d.size(path)` `d.keys(path)` | of an array or object; of an object, in order |
| `d.kind(path)` | `null`, `bool`, `int`, `float`, `text`, `array`, `object`, or `""` if there is nothing |
| `d.has(path)` | also true for a `null` |
| `d.get(path)` | `(Json, error)`: a copy of that part |
| `json.object()` `json.array()` `json.ofText(x)` `ofInt` `ofFloat` `ofBool` `ofNull()` | new values |
| `o.setText(key, x)` `setInt` `setFloat` `setBool` `setNull(key)` `o.set(key, value)` `o.remove(key)` | of an object; `set` takes the value |
| `a.push(value)` | of an array |
| `d.stringify()` `d.pretty()` | in one line; with two spaces for each level |

- Whole numbers that fit are `int`; the others are `float`. NaN and infinity are written as `null`.
- `set` on what is not an object, or `push` on what is not an array, ends the program.
- A text with `\u0000` or half of a surrogate pair is an error.

### As an object

`parseAny` gives an `any`, whose parts are read as fields, and `stringify` and `pretty` write any value:

```
import * as json from "fogu:json"

fn main() {
    const d, err = json.parseAny("{\"user\": {\"name\": \"Ana\", \"tags\": [\"a\", 1]}}")
    if err != nil { print(err.message) return }
    print(d.user.name, d.user.tags[0], d.user.age ?? "?")
    print(json.stringify({ name: "Rui", tags: [1, "two", nil] }))
}
```

```
Ana a ?
{"name":"Rui","tags":[1,"two",null]}
```

| | |
|---|---|
| `json.parseAny(text)` | `(any, error)`: maps, lists, text, `int`, `float`, `bool` and `nil`, with the limits of `parse`. The text must be UTF-8 |
| `json.stringify(x)` `json.pretty(x)` | of any value; the keys in alphabetical order. A value that contains itself, or with more than 200 levels, ends the program |

### Differences from Fogu 0.8

`json.parse` gives a `Json`; the maps and lists of Fogu 0.8 (`data.name`) come from `json.parseAny`. The keys of a `Json` keep their order, and `1e999` is an error instead of `null`.

## `fogu:toml`

```
import * as toml from "fogu:toml"

fn main() {
    const d = toml.parse("title = \"app\"\n[server]\nhost = \"localhost\"\nports = [8080, 8443]\n[[user]]\nname = \"Ana\"\n")?
    print(d.text("title")?, d.text("server.host")?, d.int("server.ports[1]")?, d.text("user[0].name")?)

    let o = toml.parse("")?
    o.setText("name", "fogu")
    o.set("server", toml.parse("port = 8080")?)
    print(toml.stringify(&o)?)
}
```

```
app localhost 8443 Ana
name = "fogu"

[server]
port = 8080
```

It reads TOML 1.0. The value is the `Json` of `fogu:json`, with its paths and its methods: a table is an object, and so `d.stringify()` is the same data as JSON.

| | |
|---|---|
| `toml.parse(text)` | `(json.Json, error)`: the object with the keys of the text; the error says the line and column |
| `toml.stringify(&value)` | `(String, error)`: the text of an object, ready for a file. An error if the value is not an object |

- Whole numbers are `int`, also `0xff`, `0o755`, `0b1010` and `1_000`; one that does not fit in 64 bits is an error, and so is a float as `1e999`. `inf` and `nan` are floats.
- A date or a time is the text that is written, `"1979-05-27T07:32:00Z"`, after it is checked: `2023-02-29` is an error. It is written back as a text, between quotes.
- What TOML forbids is an error: a key or a table defined twice, a table that is already a value, adding to an inline table or to an array that is not of tables, a number as `01`, a control character.
- `\u0000` in a text is an error, as in `fogu:json`.
- Limits: 200 levels of tables and arrays, as `fogu:json`, and a text of 16 MiB. More is an error, in `parse` and in `stringify`.
- `stringify` writes the values of a table first and then the tables inside it, each with its `[name]`; an array that only has objects is written with `[[name]]`. A `null` is left out, also inside an array: TOML has none. NaN and infinity are `nan` and `inf`.
- The functions of the module may be called from tasks on any core.

### Differences from Fôgu 0.8

Fôgu 0.8 gives maps and lists; here the value is that of `fogu:json`, and its keys keep their order. `toml.read(path)` and `toml.write(path, value)` are `fs.readText` and `fs.writeText` with `parse` and `stringify`. `stringify` gives an error instead of stopping the program when the value is not a table. A date keeps the text as it is written: Fôgu 0.8 writes it again in one form.

## `fogu:json5`

*Experimental: it may change in a later 0.9.x.*

JSON for the files that people write: comments, a comma at the end, keys without quotes, texts between `'` and in several lines, `0x1F`, `.5`, `+1`, `Infinity` and `NaN` ([JSON5](https://spec.json5.org)).

```
import * as json5 from "fogu:json5"

fn main() {
    const d = json5.parse("{ name: 'app', port: 0x1F90, /* ok */ tags: ['a', 'b',], }")?
    print(d.text("name")?, d.int("port")?, d.text("tags[1]")?)
    print(json5.stringify(&d))
}
```

```
app 8080 b
{name:"app",port:8080,tags:["a","b"]}
```

The value is the `Json` of `fogu:json`, with its paths and its methods.

| | |
|---|---|
| `json5.parse(text)` | `(json.Json, error)`: the whole text must be one value; the error says the line and column |
| `json5.stringify(&value)` `json5.pretty(&value)` | `String`, in one line or with two spaces for each level. A key has quotes only if it needs them |

- A whole number that does not fit in 64 bits is a float, as in `fogu:json`; one as `1e999` is an error. A key that is repeated keeps the last value.
- Unlike in JSON, `NaN` and the infinities are written, and read again.
- Limits: 200 levels, and no zero character in a text, as in `fogu:json`.

Fôgu 0.8 gives maps and lists; here the value is that of `fogu:json`, and its keys keep their order. `json5.read(path)` and `json5.write(path, value)` are `fs.readText` and `fs.writeText` with `parse` and `stringify`.

## `fogu:yaml`

*Experimental: it may change in a later 0.9.x.*

```
import * as yaml from "fogu:yaml"

fn main() {
    const d = yaml.parse("name: app\nserver:\n  ports: [8080, 8443]\nusers:\n  - name: Ana\n")?
    print(d.text("name")?, d.int("server.ports[1]")?, d.text("users[0].name")?)
    print(yaml.stringify(&d))
}
```

```
app 8443 Ana
name: app
server:
  ports:
    - 8080
    - 8443
users:
  - name: Ana
```

It reads YAML 1.2, with its core schema. The value is the `Json` of `fogu:json`, with its paths and its methods.

| | |
|---|---|
| `yaml.parse(text)` | `(json.Json, error)`: the text has one document; an empty one is `null`. The error says the line and column |
| `yaml.parseAll(text)` | `(json.Json, error)`: an array with the documents that `---` separates |
| `yaml.stringify(&value)` | `String`, one value in each line, ready for a file |

- `yes`, `no`, `on` and `off` are texts, and so is a date, as YAML 1.2 says: only `true` and `false` are `bool`. `stringify` puts quotes in those texts, so that a program with the older YAML 1.1 reads the same.
- `012` is 12, `0o14` and `0xC` too. A whole number that does not fit in 64 bits is a text: it may be an identifier, and a float would lose digits.
- A key is the text that is written, also `1:` and `true:`. A key that is repeated is an error, and so is one that is a list or a map.
- `&name` and `*name` work: each `*name` is a copy. All of them together may add up to 1,000,000 values, because a few lines of aliases of aliases could fill the memory. `<<` is a key like any other: YAML 1.2 does not merge maps.
- `!!str`, `!!int`, `!!float`, `!!bool`, `!!null`, `!!seq` and `!!map` are checked. Any other tag, as `!Ref`, is an error: ignoring it would lose what it says.
- Limits: 200 levels, and no zero character in a text, as in `fogu:json`. Comments are not kept.

Fôgu 0.8 gives maps and lists; here the value is that of `fogu:json`, and its keys keep their order.

## `fogu:cron`

*Experimental: it may change in a later 0.9.x.*

```
import * as cron from "fogu:cron"
import * as time from "fogu:time"

fn backup() { print("backup") }

fn main() {
    cron.schedule("0 3 * * *", backup)?         // each day at 3:00, in UTC
    const beat = cron.every(10, fn() { print("beat") })?
    while beat.runs() < 3 {
        cron.tick()
        time.sleep(5)
    }
}
```

| | |
|---|---|
| `cron.every(ms, f)` | `(Job, error)`: runs `f` each `ms` milliseconds, by a clock that nobody changes |
| `cron.schedule(expression, f)` | `(Job, error)`: runs `f` at the dates of the expression, in UTC |
| `cron.next(expression, ms)` | `(int, error)`: the first instant after `ms` that the expression gives, without any job |
| `cron.tick()` | runs the jobs whose time has come; how many |
| `cron.list()` `cron.clear()` | the names of the jobs; takes all of them out |
| `cron.stop()` `cron.start()` `cron.restart()` `cron.reset()` `cron.running()` | for all the jobs |
| `job.stop()` `job.start()` `job.restart()` `job.reset()` `job.running()` | for one. `start` after `stop` waits from now; `restart` always does; `reset` also puts `runs()` at 0 |
| `job.name()` `job.runs()` `job.remove()` `job.removed()` | |

- The jobs run where the program calls `tick()`, one after the other. A job never runs twice at once, and one that is late runs once, not once for each time that it missed. A `tick()` with nothing to do only compares two numbers.
- An expression has five fields: minute, hour, day of the month, month and weekday. Each one is `*`, `n`, `a-b` or a list of them with commas, with `/step` or not. Months and weekdays also have names (`JAN`, `MON-FRI`), and Sunday is 0 or 7. `@yearly`, `@monthly`, `@weekly`, `@daily` and `@hourly` are known. If both the day of the month and the weekday are written, one of them is enough, as in the `cron` of Unix.
- An expression that is not valid is an error when the job is added, and so is a date that never comes, as `0 0 31 2 *`.

## `fogu:xml`

*Experimental: it may change in a later 0.9.x.*

```
import * as xml from "fogu:xml"

fn main() {
    const d = xml.parse("<feed lang=\"pt\"><item id=\"1\">Olá &amp; adeus</item></feed>")?
    print(d.text("attrs.lang")?, d.text("children[0].attrs.id")?, d.text("children[0].text")?)
    let note = xml.element("note", "1 < 2")
    print(xml.stringify(&note)?)
}
```

```
pt 1 Olá & adeus
<note>1 &lt; 2</note>
```

| | |
|---|---|
| `xml.parse(text)` | `(json.Json, error)`: the root element. The error says the line and column |
| `xml.stringify(&element)` | `(String, error)`, in one line |
| `xml.pretty(&element)` | `(String, error)`, with the declaration and each element in its line |
| `xml.element(name, text)` | an element with nothing else, to build one |

- An element is an object with `name`, `attrs` (an object of texts), `children` (its elements, and its texts as text, in order) and `text` (its own texts joined, without those of the elements inside it).
- Space that only separates elements, as the lines of a file written for people, is not a value. In an element that has text, all the space is kept, and `pretty` does not add any.
- To write, only `name` is needed. `text` counts when there are no `children`. An attribute can be a number or a `bool`; `null` is an empty text.
- An error, and never another text: a name or a character that XML does not have, two attributes with the same name, more than one root, an element that does not end, more than 200 levels.
- Nothing outside the text is read. A `DOCTYPE` is passed over, and what it declares does not exist: `&name;` is only known for `lt`, `gt`, `amp`, `quot` and `apos`, so neither an external entity nor one that grows without end does anything.
- Comments and processing instructions are left out. Prefixes stay in the names (`x:id`), and their addresses are not looked up. The text is UTF-8, whatever its declaration says.

## `fogu:markdown`

*Experimental: it may change in a later 0.9.x.*

```
import * as markdown from "fogu:markdown"

fn main() {
    const text = "---\ntitle: Notes\n---\n# Hello, World!\n\nSome **bold** text.\n"
    print(markdown.toHtml(text).trim())
    print(markdown.toText(text))
    for h in markdown.headings(text)? { print(h.level, h.text, h.id) }
    print(markdown.frontmatter(text)?.meta.text("title")?)
}
```

```
<h1>Hello, World!</h1>
<p>Some <strong>bold</strong> text.</p>
Hello, World!

Some bold text.
1 Hello, World! hello-world
Notes
```

| | |
|---|---|
| `markdown.toHtml(text, options?)` | `String` |
| `markdown.toText(text)` | `String`, without the marks |
| `markdown.parse(text)` | `(json.Json, error)`: the blocks, an array of objects with `type` and `children` |
| `markdown.headings(text)` | `(list<Heading>, error)`: `level`, `text` and `id`, its anchor |
| `markdown.toc(text, from = 1, to = 6)` | `String`: a list in Markdown with links to the headings of those levels |
| `markdown.slug(text)` | the anchor of a heading, as GitHub makes it |
| `markdown.frontmatter(text)` | `(Page, error)`: `meta`, the block on top as a `json.Json`, and `body`, the rest |

- `Options`: `gfm` (`true`: tables, struck text, tasks, footnotes, alerts), `sanitize`, `headingIds` (each heading with its anchor) and `smart` (curved quotes and long dashes).
- **For text that is not yours, use `sanitize`.** Markdown lets HTML through: with it, that HTML is shown as text, and a link that runs something (`javascript:`) goes nowhere.
- The block on top is YAML between `---`, or TOML between `+++`. The other functions leave it out.

## `fogu:embedded`

*Experimental: it may change in a later 0.9.x.*

Files that travel inside the program: the executable needs nothing beside it.

```fogu
import * as embedded from "fogu:embedded"

fn main() {
    print(embedded.text("notes.txt"))
    const logo = embedded.bytes("logo.png")
    const site = embedded.folder("public")
    print(len(logo), site.files(), site.readText("index.html")?)
}
```

| Function | What it gives |
|---|---|
| `text(path)` | a file of text (UTF-8), as `String` |
| `bytes(path)` | any file, as `bytes` |
| `folder(path)` | a `Folder` with every file below that folder |
| `project()` | a `Folder` with the files that `"embed"` and `--embed` choose, from the folder of the project |
| `asset(path)` | `(String, error)`: the path of the file or folder on the disk, for what only takes a path |

The compiler reads the files, with `fogu run` and with `fogu build`. So the path is written in the call, between quotes; it starts at the folder of the source file; and a file that is not there is an error of the compiler. It cannot leave the project (the folder with `fogu.json`) or the package, neither with `..` nor through a link.

A `Folder` is read from memory, with paths that the program may work out: `readText(path)`, `readBytes(path)`, `size(path)`, `exists(path)`, `isFile(path)`, `isDir(path)`, `files()` (every file), `list(path)` (the names in one folder), `sub(path)` (a folder in it) and `asset(path)`.

### Which files

`folder`, and a folder or a pattern in `"embed"`, leave out the names that start with `.` (such as `.env`), `node_modules`, `fogu_modules` and `target`. A file with its own name always goes in. In `fogu.json`, or once for each `--embed` of `fogu --compile`:

```json
{ "embed": ["public", "templates/*.html", "data/**"] }
```

`*` and `?` are part of a name, and `**` any number of folders. Anybody with the executable can read what is inside: no passwords or keys.

### Limits

- 256 MiB in all. The same file, asked twice, is there once.
- `text`, `bytes` and `readBytes` give a copy, which uses memory.
- `asset` writes in a folder of this run, in the temporary folder of the system, which only this user can open. It goes away when the program ends; if the system kills the program, it stays.
- `--watch` does not see a change in an embedded file that is not `.fg`.

### Differences from Fogu 0.8

`Fogu.asset(path)` is `embedded.project().asset(path)`, and gives `(String, error)`. There, every file was written to the disk when the program started; here only what `asset` is asked for. `"exclude"` does not exist, and tests and examples inside a chosen folder are not left out.

## `fogu:html`

*Experimental: it may change in a later 0.9.x.*

```
import * as html from "fogu:html"
import * as json from "fogu:json"

fn main() {
    const doc = html.parse("<ul><li><a href='/a'>First</a></li><li><a href='/b'>Second</a></li></ul>")
    for a in doc.select("li > a")? { print(doc.text(a), a.attr("href") ?? "") }
    print(html.sanitize("<p onclick='x()'>hi<script>alert(1)</script></p>"))
    print(html.render("<p>Hi {{ name }}</p>", &json.parse("{\"name\": \"<Ana>\"}")?)?)
}
```

```
First /a
Second /b
<p>hi</p>
<p>Hi &lt;Ana&gt;</p>
```

| | |
|---|---|
| `html.parse(text)` | a `Document`: a whole page, read as a browser does. `html.fragment(text)` reads a piece |
| `doc.select(css)`, `doc.selectIn(e, css)` | `(list<Element>, error)`: those that match, in the page or inside an element |
| `doc.find(css)`, `doc.findIn(e, css)` | `(Element?, error)`: the first one |
| `doc.closest(e, css)` | `(Element?, error)`: the element itself, or the nearest one around it |
| `doc.parent(e)`, `doc.children(e)` | `Element?`, `list<Element>` |
| `doc.text(e)`, `doc.html(e)`, `doc.outerHtml(e)` | the text in one line; the HTML inside; the HTML with the element |
| `doc.toText(e)`, `doc.toMarkdown(e)`, `doc.title()` | `String` |
| `e.tag`, `e.attrs`, `e.attr(name)`, `e.id()`, `e.classes()`, `e.hasClass(name)` | of an element |
| `html.escape(text)`, `html.unescape(text)` | `String` |
| `html.sanitize(text, options?)` | HTML of anybody without scripts, events or links that run something |
| `html.toText(text)`, `html.toMarkdown(text)` | `String` |
| `html.render(template, &data)` | `(String, error)`: a Jinja template; `data` is a `json.Json` |
| `html.template(text, escape = true)` | `(Template, error)`: checked now, and then `t.render(&data)` |
| `html.templates(folder, escape = true)` | `Templates`: `render(name, &data)` and `renderText(text, &data)` |

- There is no error in HTML that is badly written: it is completed, as a browser does. The error of a function with `css` is a selector that is wrong.
- An `Element` is a copy of the tag and the attributes, with its place in the document. It is only good for the document that it came from.
- `Clean`, for `sanitize`: `tags` (only these), `addTags`, `removeTags` (what they have inside stays), `attributes` (in any tag) and `comments`. Adding `script` or `style` lets them through: do it only for text that is yours.
- In a template, each value is escaped. `{{ text | markdown }}` gives HTML that was sanitized, and `striptags` plain text. A value that does not exist prints nothing. With `escape = false`, for what is not HTML, nothing is escaped.
- `{% extends %}`, `include` and `import` find files only in the folder of `html.templates`, never outside it. The files are read at each `render`.

## `fogu:shell`

*Experimental: it may change in a later 0.9.x.*

```
import * as shell from "fogu:shell"

fn main() {
    print(shell.text("echo b a c | tr ' ' '\\n' | sort | head -n 2")?.lines())
    let options = new shell.Options()
    options.env = { "NAME": "x; echo y" }
    print(shell.text("echo $NAME", options)?)          // the value is only text
    const out = shell.run("false || exit 3")?
    print(out.ok(), out.code)
}
```

```
[a, b]
x; echo y
false 3
```

| | |
|---|---|
| `shell.run(line, options?)` | `(Output, error)`: `code`, `stdout`, `stderr` and `ok()`. A code that is not 0 is not an error |
| `shell.exec(line, options?)` | the same, but the output goes to the terminal as it happens |
| `shell.text(line, options?)`, `shell.lines(...)`, `shell.parse(...)` | the output as `String`, as its lines that are not empty, or as a `json.Json`. Here a code that is not 0 is an error |
| `shell.quote(text)` | the text as one word of a line |
| `shell.which(name)` | `String?`: where a program is |

- `Options`: `cwd`, `env` (more variables), `input` (for the first command), `timeout` (milliseconds; after it the code is 124) and `native`.
- A line has pipes, `&&`, `||`, `;`, `>`, `>>`, `2>`, `2>>`, `&>`, `2>&1`, `>&2`, `<`, `$NAME`, `${NAME}`, `$?`, `$(...)`, `NAME=value`, quotes, `\\`, `*`, `?`, `~` and `#`. There are no subshells `( )`, background jobs (`&`), `if`, loops or functions: a line with one is an error, and never something else.
- **Text from outside goes in `env`**, and is read as `$NAME`: it stays one word, whatever it has. `quote` is for when that is not possible.
- These commands are inside, the same on Windows: `echo cat ls pwd cd mkdir rm cp mv touch grep head tail wc sort uniq cut tr tee basename dirname which env export true false exit sleep seq`. They have the usual options, and one that they do not know is an error. `grep` takes the patterns of `fogu:regex`. With `native = false`, those of the system are used.
- `rm` never removes the root of the disk, the folder of the user, the current folder, or a folder that has one of them inside.
- A command ends before the next one of its pipe starts, and its output stays in memory in between: a command that never ends, as `yes`, needs a `timeout`.

## `fogu:ssh`

*Experimental: it may change in a later 0.9.x.*

```
import * as ssh from "fogu:ssh"

fn main() {
    let o = new ssh.Options()
    o.key = "~/.ssh/id_ed25519"
    const s = ssh.connect("deploy@example.com", o)?

    const r = s.run("uname -s; exit 3")?
    print(r.ok(), r.code, r.stdout.trim())          // false 3 Linux

    s.upload("dist/app", "/opt/app/app")?
    s.download("/var/log/app.log", "app.log")?

    const db = s.forward(0, "localhost", 5432)?     // the database of that computer, here
    print("127.0.0.1:" + String(db.port), db.isOpen())
    db.close()
}
```

| | |
|---|---|
| `ssh.connect(target, options?)` | `(Ssh, error)`. The target is `"user@host:port"`; an IPv6 address with a port goes in `[ ]`. It connects once, to know that the host, the user and the key are good |
| `s.run(command, options?)` | `(Output, error)`: `code`, `stdout`, `stderr` and `ok()`. A code that is not 0 is not an error; what stops the connection is |
| `s.runBytes(command, options?)` | the same, for an output that may not be text |
| `s.upload(from, to)`, `s.download(from, to)` | a file, or a folder with what it has. As with `cp -r`, if the destination is a folder that exists it goes inside, with its name |
| `s.forward(port, host, hostPort, bind?)` | `(Tunnel, error)`: a port of this computer that leads to `host:hostPort`, as the other one sees it |
| `s.reverse(port, host, hostPort, bind?)` | `(Tunnel, error)`: a port of the other computer that leads to `host:hostPort`, as this one sees it |
| `t.port` `t.target` `t.isOpen()` `t.close()` | the port where the tunnel listens (with 0, a free one was chosen), and where it leads |
| `ssh.quote(text)` | the text as one word of a command, for a Unix shell |

- `Options`: `user`, `port`, `key` (the file of a private key; then no other is tried), `knownHosts`, `config` (another file than `~/.ssh/config`; `"none"` reads no file), `jump` (through this host, as `"user@host:port"`), `jumpKey`, `timeout` (milliseconds to connect, 10000) and `program` (where `ssh` is). `RunOptions`: `input` and `timeout`.
- **It needs the OpenSSH client** (`ssh`, and `sftp` for the copies). macOS, Windows 10 and most Linux systems have it. Its keys, its agent and `~/.ssh/config` are used.
- **A host that is not in `known_hosts`, or whose key changed, is always refused**, with the code `HOST_KEY`: there is no option to accept it. Connect once with `ssh` in a terminal, or put there a key that you checked.
- Nothing asks in the terminal. **There is no password**: use a key; one with a passphrase, through the agent. OpenSSH has no safe way to receive a password from a program.
- `run` takes one line, that the shell of the other computer reads. **A text from outside goes through `quote`**: `s.run("ls -- " + ssh.quote(name))?`. `quote` is not for a Windows server.
- The code 255 is always an error, because `ssh` uses it to say that the connection failed: a command that ends with 255 is not told apart.
- After its `timeout`, `run` stops waiting, with `TIMED_OUT`; the command may go on in the other computer.
- Each `run`, each copy and each tunnel is a connection of its own, so an `Ssh` has nothing to close. The other tasks go on while one waits.
- A tunnel ends with `close()`, or when the program ends, however it ends. Leaving the variable does not close it. If the connection is lost, `isOpen()` is false, and it does not connect again.
- A tunnel listens on 127.0.0.1; `"*"` in `bind` is every address. For `reverse`, the server decides (`GatewayPorts`).
- Codes: `HOST_KEY`, `NOT_AUTHENTICATED`, `NOT_VALID` (an argument that was refused, such as a host that begins with `-`), `SSH` (anything else that `ssh` said), and [those of files and network](#the-codes-of-errors).
- Not here: a shell that stays open, a terminal (`pty`), and mounting a folder. Fogu 0.8 had them.

## `fogu:security`

*Experimental: it may change in a later 0.9.x.*

```
import * as security from "fogu:security"

fn main() {
    print(security.isPrivate("127.1")?, security.inCidr("10.1.2.3", "10.0.0.0/8")?)
    let limit = new security.RateLimiter(5.0, 2.0)          // 5 a second, 2 at once
    print(limit.allow("1.2.3.4"), limit.allow("1.2.3.4"), limit.allow("1.2.3.4"))
    const secret = security.totpSecret()?
    print(security.verifyTotp(secret, security.totp(secret)?)?)
    print(security.passwordStrength("password")?.score)
}
```

```
true true
true true false
true
0
```

| | |
|---|---|
| `security.isPrivate(ip)` | `(bool, error)`: an address that is not of the public internet, also in the forms that hide one (`127.1`, `0x7f000001`, `::ffff:10.0.0.1`) |
| `security.inCidr(ip, range)`, `security.cidr(range)`, `security.hosts(range, limit = 65536)` | `(bool, error)`, `(Range, error)`, `(list<String>, error)` |
| `new security.RateLimiter(rate, burst)` | `allow(key, cost = 1.0)`, `remaining(key)`, `wait(key)` in seconds |
| `security.totpSecret()`, `security.totp(secret, options?)`, `security.verifyTotp(secret, code, options?)` | codes of two steps (RFC 6238); `Totp` has `step`, `digits`, `window` and `at` |
| `security.otpauthUrl(secret, account, issuer = "")` | what an application of codes reads |
| `security.passwordStrength(password, words = [])` | `(Strength, error)`: `score` from 0 to 4, `guesses` as a power of 10, `warning` and `suggestions` |
| `security.scanSecrets(text)`, `security.scanFiles(path)` | what looks like a key or a password, with its line; only the ends of it are shown. `scanFiles` also gives what it did not read |
| `security.headers(url, &headers, &cookies)` | `Headers`: a grade from A+ to F, what is missing and what is weak, from an answer of `fogu:http` |
| `security.certificate(address, ca = "", timeout = 10000)` | `(Tls, error)`: the certificate, and whether it is valid and why not |
| `security.openPorts(host, "22,80,8000-8100", timeout = 500)` | `(list<int>, error)` |

- **Look only at machines that you may test.** `openPorts` opens a connection to each port, and whoever runs the machine sees it.
- To refuse the private addresses in what a user asks for, take the IP with `net.resolve`, check it, and connect to that IP: a name can give another address the second time.
- A code of two steps is good only once: keep the last one that was used, and limit the attempts.
- A grade, a score or a search with no result does not say that something is safe. `scanSecrets` knows the usual forms, and not every secret.
- There are no DNS questions by kind of record, as MX or TXT. `net.resolve` gives the addresses of a name.
- Hashes, signatures and comparisons are in `fogu:crypto`, passwords in `fogu:password`, and certificates for development in `fogu:tls`.

## `fogu:zip`

*Experimental: it may change in a later 0.9.x.*

```
import * as fs from "fogu:fs"
import * as zip from "fogu:zip"

fn main() {
    zip.write("notes.zip", &{ "a.txt": bytes("one"), "more/b.txt": bytes("two") })?
    for e in zip.list("notes.zip")? { print(e.name, e.size) }
    print(zip.read("notes.zip", "more/b.txt")?.text())
    print(zip.unzip("notes.zip", "notes")?.len(), fs.exists("notes/more/b.txt"))
}
```

```
a.txt 3
more/b.txt 3
two
2 true
```

| | |
|---|---|
| `zip.zip(dest, sources, options?)` | `(int, error)`: files, and folders with all that they have; how many files |
| `zip.write(dest, &files, options?)`, `zip.add(dest, &files, options?)` | the same from a `map<String, bytes>`, in a new archive or in one that exists. A name that ends with `/` is a folder |
| `zip.unzip(src, dest = ".", options?)` | `(list<String>, error)`: the files that it wrote. `Extract` has `only`, `password` and `maxSize` |
| `zip.list(src)`, `zip.read(src, name, password = "", maxSize = 1 GiB)` | `(list<Entry>, error)`, `(bytes, error)` |
| `zip.tar(dest, sources)`, `zip.untar(src, dest = ".", maxSize = 1 GiB)`, `zip.listTar(src)` | tar, in gzip if the name ends with `.gz` or `.tgz` |
| `zip.gzip(&data, level = 6)`, `zip.gunzip(&data, maxSize = 1 GiB)` | `(bytes, error)` |
| `zip.gzipFile(src, dest, level = 6)`, `zip.gunzipFile(src, dest, maxSize = 1 GiB)` | an error |

- `Options` has `level`, from 0 to 9, and `password`: AES-256. With a password, the names of the files can still be read.
- An archive that is made takes the place of the old one only when it is whole.
- An archive that is opened writes nothing outside of `dest`: a name with `..`, a complete path or a link that leaves the folder is an error. It replaces the files that have the same name.
- `maxSize` is of all the files together: a small archive can hold a lot. If an archive ends with an error in the middle, the files that came before stay.

## `fogu:excel`

*Experimental: it may change in a later 0.9.x.*

```
import * as excel from "fogu:excel"
import * as json from "fogu:json"

fn main() {
    const rows = json.parse("[{\"product\": \"Café\", \"price\": 4.5}, {\"product\": \"Pão\", \"price\": 0.8}]")?
    excel.write("shop.xlsx", &rows, "Products")?
    print(excel.sheets("shop.xlsx")?)
    print(excel.read("shop.xlsx")?.text("[1].product")?)
}
```

```
[Products]
Pão
```

| | |
|---|---|
| `excel.sheets(path)` | `(list<String>, error)` |
| `excel.read(path, sheet = "")` | `(Json, error)`: a list with a map for each row, with the names of the first one. With no name, the first sheet |
| `excel.rows(path, sheet = "")` | a list with a list for each row |
| `excel.readAll(path)` | a map with each sheet |
| `excel.write(path, &rows, sheet = "Sheet1")`, `excel.writeAll(path, &sheets)` | an error. `.xlsx` |

- It reads `.xlsx`, `.xlsm`, `.xlsb`, `.xls` and `.ods`. Rows with nothing are left out.
- A date is text: `"2026-12-29"`, `"2026-12-29T10:30:00"`, or `"10:30:00"` for a time. When it writes, text stays text, and it is never a formula nor a date.
- Of a formula, it gives the value that the program that wrote the file kept there. It does not calculate.
- An int with more than 53 bits is written as text, because Excel would round it.

## `fogu:image`

*Experimental: it may change in a later 0.9.x.*

```
import * as image from "fogu:image"

fn main() {
    let img = image.create(320, 200, "#1e293b")?
    let style = new image.Style()
    style.fill = "#f97316"
    style.radius = 12.0
    img.rect(20.0, 20.0, 120.0, 80.0, style)?
    img.save("card.png")?
    const small = image.open("card.png")?.resize(160)?.grayscale()?
    print(small.width, small.height)
    small.save("small.webp")?
}
```

```
160 100
```

| | |
|---|---|
| `image.create(width, height, background = "transparent")`, `image.open(path)`, `image.decode(&data)`, `image.fromSvg(source, options?)` | `(Image, error)` |
| `image.info(path)`, `image.rgba(color)`, `image.measure(words, letters?)` | `(Info, error)`, `(list<int>, error)`, `(Size, error)` |
| `resize(width, height = 0, options?)`, `crop(x, y, width, height)`, `rotate(degrees, background = "")`, `flipH()`, `flipV()` | another image |
| `grayscale()`, `invert()`, `blur(radius)`, `sharpen(radius, threshold)`, `brightness(n)`, `contrast(n)`, `hue(degrees)`, `saturate(times)`, `opacity(n)` | another image |
| `fill(color)`, `rect`, `circle`, `ellipse`, `polygon` with a `Style`; `line`, `path` with a color and a width | draw on this one |
| `text(words, x, y, letters?)`, `paste(&top, x, y, opacity = 1.0)`, `getPixel(x, y)`, `setPixel(x, y, color)` | |
| `save(path, quality = 85, background = "white")`, `encode(format = "png", …)`, `dataUrl(format = "png")` | png, jpg, webp, gif, bmp, ico, tiff |
| `image.gif(&frames, loops = 0)`, `image.frames(&data)` | a GIF with movement, from and to a list of `Frame` |

- A color is `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, `"rgb(1, 2, 3)"`, `"rgba(1, 2, 3, 0.5)"` or a name, as `"orange"`.
- `width`, `height` and `pixels` are of the program: the pixels are `bytes`, with red, green, blue and alpha.
- WebP is written without loss, and `quality` is only for jpg.
- Letters come from the fonts of the system, so an image with words can be different in another machine. `font` can be the file of one.
- An SVG does not read other files. An image has at most 268,435,456 pixels.

## `fogu:plot`

*Experimental: it may change in a later 0.9.x.*

```
import * as plot from "fogu:plot"

fn main() {
    let fig = new plot.Figure()
    fig.title = "Sales"
    let year = new plot.Options()
    year.label = "2026"
    fig.line([1.0, 2.0, 3.0], [10.0, 14.0, 9.0], year)?
    fig.save("sales.svg")?
    fig.save("sales.png")?
    print(fig.series)
}
```

```
1
```

| | |
|---|---|
| `new plot.Figure()` | `title`, `xlabel`, `ylabel`, `width`, `height`, `dark`, `grid`, `legend`, `background`, `xmin`, `xmax`, `ymin`, `ymax` |
| `line(x, y, options?)`, `scatter(…)`, `area(…)` | an error, if `x` and `y` do not have the same size |
| `bar(names, values, options?)`, `hist(values, bins = 10, options?)`, `pie(names, values, donut = false)` | the same |
| `hline(y, color)`, `vline(x, color)`, `text(x, y, words)` | |
| `svg()`, `image(scale = 1.0)`, `save(path, scale = 2.0)` | `String`, `(Image, error)`, an error |

- `Options` has `label`, `color`, `width`, `dash`, `marker`, `size` and `opacity`.
- A value that is not finite is not drawn. A histogram does not take one.

## `fogu:types`

*Experimental: it may change in a later 0.9.x.*

```
import * as json from "fogu:json"
import * as types from "fogu:types"

fn main() {
    const signup = types.object({
        "name": types.text().min(1).max(40),
        "age": types.integer().min(0).optional(),
        "role": types.oneOf(["admin", "user"]).orElse(json.ofText("user"))
    })
    print(signup.parse(&json.parse("{\"name\": \"Ana\"}")?)?.stringify())
    const _, bad = signup.parse(&json.parse("{\"name\": \"\", \"age\": \"x\"}")?)
    print(bad)
}
```

```
{"name":"Ana","role":"user"}
error: types: name: needs 1 character or more, and has 0; age: is a text, and not an int
```

| | |
|---|---|
| `types.text()`, `types.integer()`, `types.number()`, `types.boolean()`, `types.anything()` | a `Schema` |
| `types.listOf(schema)`, `types.mapOf(schema)`, `types.object(fields)`, `types.oneOf(texts)`, `types.either(schemas)` | of other ones |
| `min(n)`, `max(n)` | the value of an int; how many characters or values of a text, a list or a map |
| `between(least, most)` | of a number |
| `matches(pattern, name = "")`, `email()`, `url()`, `uuid()`, `date()` | the form of the whole text |
| `optional()`, `nullable()`, `orElse(json)`, `strict()` | it can be missing; it can be null; what it is when it is missing; no other fields |
| `schema.parse(&json)` | `(Json, error)`: only the fields of the schema, or an error with the code `NOT_VALID` and every problem |
| `schema.parseTexts(&json)` | the same when all the values are text, as in a query or a form |
| `schema.problems(&json)`, `schema.accepts(&json)` | `list<String>`, `bool` |

- Each method gives another schema, and the one that it is called on does not change.
- `email()` and `url()` only see the form.

## `fogu:socketio`

*Experimental: it may change in a later 0.9.x.*

```
import * as http from "fogu:http"
import * as json from "fogu:json"
import * as socketio from "fogu:socketio"

fn main() {
    const io = socketio.server()
    io.onConnect(fn(socket) {
        socket.join("lobby")
        socket.on("chat", fn(e) {
            e.from().room("lobby").emit("chat", &e.json())
            e.reply(&json.ofText("sent"))?
            return nil
        })
        return nil
    })
    const app = http.server()
    io.attach(&app)
    app.listen("127.0.0.1:0")?

    const said = chan<String>(1)
    const client = socketio.connect("http://" + app.addr())?
    client.on("chat", fn(e) { said <- e.text()? return nil })
    print(client.ask("chat", &json.ofText("hello"))?.stringify(), <-said)
}
```

```
"sent" hello
```

| | |
|---|---|
| `socketio.server(options?)` | `onConnect(call, namespace = "/")`, `attach(&app)`, `to(room)`, `emit(name, &json)`, `sockets()`, `close()` |
| `socketio.connect(url, options?)` | `(Socket, error)`: a client. `ClientOptions` has `path`, `namespace`, `auth`, `headers`, `timeout`, `ca` and `insecure` |
| `on(name, call)`, `onDisconnect(call)` | what to do when an event arrives, and when it ends |
| `emit(name, &json)`, `emitAll(name, &list)`, `emitFiles(name, &json, &files)` | an error, if the socket is closed |
| `ask(name, &json, limit = 10000)` | `(Json, error)`: waits for the answer |
| `join(room)`, `leave(room)`, `rooms()`, `room(name)`, `to(room)`, `broadcast()` | in the server. `room` is all of them, `to` all but this one |
| `auth()`, `set(key, text)`, `get(key)`, `isConnected()`, `disconnect()` | |
| `Event` | `name`, `args`, `files`, `from()`, `json(at = 0)`, `text(at = 0)`, `reply(&json)` |

- It is for the clients and the servers of protocol 5, that is, of versions 3 and 4 of the library. The server speaks with long polling and with WebSocket; the client only with WebSocket.
- A page of another host connects only if its address is in `origins`.
- The functions of a socket run one at a time, in the order in which the events came. The error of one goes to the errors of the program.
- With an error from `onConnect`, the client is refused, and it has the message. Do not wait there for an answer of the client: it is not in yet.
- The client does not connect again by itself, and a server does not share its rooms with another process.
- All of it runs on the first core.

## `fogu:webview`

*Experimental: it may change in a later 0.9.x.*

A browser that the program drives: pages that need JavaScript, what they show, clicks, images and PDF. It uses the Chrome, Edge or Chromium of the system, and the language brings none: `find()` says which one there is.

```ts
import * as fs from "fogu:fs"
import * as webview from "fogu:webview"

fn main() {
    let browser = webview.launch()?
    defer browser.close()
    let page = browser.page("https://example.com")?
    print(page.title()?, page.text("h1")?)
    fs.writeBytes("page.png", page.screenshot({ fullPage: true })?)?
    fs.writeBytes("page.pdf", page.pdf()?)?
}
```

| Function | What it does |
|---|---|
| `webview.launch(options?)` | `(Browser, error)`: starts a browser. `options`: `path`, `headless` (true), `width` (1280), `height` (800), `args`, `timeout` (30000 ms, for the start and for each thing that a page does) |
| `webview.find()` | `String?`: the browser that `launch` uses: `FOGU_CHROME`, or the first one in the usual places |
| `webview.render(url, options?)` | `(String, error)`: the HTML after the JavaScript ran, with a browser only for it |
| `browser.page(url?)` | `(Page, error)`: a new page, loaded |
| `browser.close()` | ends it and takes its profile away |
| `page.goto(url)` `page.setHtml(source)` | goes there and waits until it is loaded; shows a page of the program |
| `page.title()` `page.url()` `page.html()` `page.text(selector?)` | `(String, error)`: as they are now |
| `page.eval(code)` | `(json.Json, error)`: the value of an expression in JavaScript; of a promise, what comes from it |
| `page.on(selector, code)` | the same, with the element in `e` |
| `page.waitFor(selector, ms?)` | until it is in the page |
| `page.click(selector)` `page.fill(selector, text)` `page.press(key)` | with the mouse and the keyboard, as a person does |
| `page.screenshot(options?)` | `(bytes, error)`: `selector`, `fullPage`, `format` (`png`, `jpeg`, `webp`) |
| `page.pdf(landscape?)` | `(bytes, error)`: in A4 |
| `page.call(method, params)` | any other command of the DevTools protocol |

- A selector that is not in the page is an error with the code `NOT_FOUND`; what takes longer than `timeout` is one with `TIMED_OUT`.
- **`eval` and `on` run what they receive**: a text from outside goes there with `json.ofText(text).stringify()`, never joined to the code. `text`, `click`, `fill` and `waitFor` do it for their selectors.
- Each browser has a profile of its own, new, in the temporary folder: it has nothing of the browser of the user, and goes away with `close()`. A program that ends without `close()` leaves the browser running.
- While it runs, the browser listens to commands on a port of `127.0.0.1`: another program of the same machine that finds the port can drive it.
- As root on Linux, as in many containers, Chrome only starts with `args: ["--no-sandbox"]`, which takes away its protection from the pages: only for pages of the program.
- One task uses a page at a time. It is a tool to read and test pages, and not a window for an application.

## `fogu:webrtc`

*Experimental: it may change in a later 0.9.x.*

Channels of data straight between two programs, or a program and a browser, also when each one is behind a router. There is no sound nor image. The two sides first have to exchange a description, by any way that they have; two ways are here: a room in a WebSocket, and a request of HTTP.

```ts
import * as webrtc from "fogu:webrtc"

fn main() {
    const a = webrtc.peer()?
    const b = webrtc.peer()?
    const chat = a.channel("chat")?
    a.take(b.answer(a.offer()?)?)?      // each description goes to the other side
    const other = b.accept(5000)?
    chat.send("hello")?
    const m = other.next(5000)?
    if m != nil { print(other.label, m.text) }
    a.close()
    b.close()
}
```

With a server between them, and a browser:

```ts
import * as http from "fogu:http"
import * as signal from "fogu:signal"
import * as webrtc from "fogu:webrtc"

fn echo(c: &webrtc.Channel): error {
    while true {
        const m = c.next()?
        if m == nil { break }
        c.send("echo: " + m.text)?
    }
    return nil
}

fn main() {
    const app = http.server()
    webrtc.signaling(&app, "/rtc")          // rooms, and /rtc/client.js
    webrtc.serve(&app, "/call", echo)       // each POST with an offer has a channel with `echo`
    app.listen("127.0.0.1:8080")?
    signal.wait()
}
```

```html
<script src="/rtc/client.js"></script>
<script type="module">
    const call = await FoguRTC.connectHttp("/call")         // or FoguRTC.connect("/rtc", "room")
    call.channel.onmessage = e => console.log(e.data)
    call.send("hello")
</script>
```

| Function | What it does |
|---|---|
| `webrtc.peer(options?)` | `(Peer, error)`. `options`: `hosts` (its own addresses), `port` (of UDP), `stun` (servers that say what address the internet sees), `patience` (15000 ms that a connection may be lost for) |
| `peer.channel(label, options?)` | `(Channel, error)`: a new channel, before or after the two are connected. `options`: `ordered` (true), `retransmits` or `lifetime` (for messages that may be lost), `protocol` |
| `peer.accept(ms?)` | `(Channel, error)`: the next one that the other side opened |
| `peer.offer()` `peer.answer(offer)` `peer.take(answer)` | who calls makes an offer, the other one answers it, and the answer comes back |
| `peer.candidate(text)` | another address of the other side |
| `peer.wait(ms?)` `peer.state()` `peer.problem()` | until they are connected; `new`, `connecting`, `connected`, `disconnected` or `closed`; why it ended |
| `peer.close()` | waits up to 2 s for what was sent to arrive, and ends |
| `channel.send(text)` `sendBytes` `sendJson` | from 1 byte to 256 KiB; waits while 1 MiB has not arrived. An empty message is an error, but one from a browser arrives |
| `channel.next(ms?)` | `(Message?, error)`, as in `fogu:websocket`; `nil` at the end |
| `channel.ready(ms?)` `channel.isOpen()` `channel.close()` `channel.peer()` | until the other side has it; whether it does; ends it after what was sent; its peer |
| `webrtc.signaling(app, path, options?)` | rooms in a WebSocket. `options.origins` as in `websocket.upgrade` |
| `webrtc.connect(url, room, options?)` | `(Channel, error)`: with the other one that goes to the same room |
| `webrtc.serve(app, path, call, options?)` `webrtc.connectHttp(url, options?)` | the same with a POST: `call` receives the channel in a task, and the peer ends with it |
| `webrtc.client()` | the JavaScript for the browser |

- **Every peer has to be closed**: it goes on until then, also when nothing in the program has it. `connect` and `connectHttp` give a channel, and `channel.peer().close()` ends all of it.
- With no `stun`, only two sides that reach each other's addresses connect: the same machine, the same network, or one with a public address. A server of STUN sees the address of who asks, so none is used unless the program says which.
- There is no TURN: two sides behind routers that change the port for each destination do not connect.
- The channels are encrypted, and each description has the print of its side. **So who carries the descriptions can put itself in the middle**: `signaling` and `serve` belong behind HTTPS, and a room has no password. Who may enter one is for the program to check before.
- What arrives and is not read is kept, up to 64 MiB for each peer; with more, the peer ends. A peer has at most 1024 channels.
- `Peer` and `Channel` only have a number: `share()` gives the same one to another task.

## `fogu:regex`

```
import * as regex from "fogu:regex"

fn main() {
    const email = regex.compile("(?P<user>[\\w.]+)@(?P<host>[\\w.]+)")?
    print(email.test("write to ana@fogu.dev"))                       // true
    const m = email.find("contact: ana@fogu.dev")
    if m != nil { print(m.text, m.start, m.named["host"], m.groups.join(" ")) }   // ana@fogu.dev 9 fogu.dev ana fogu.dev
    print(email.replaceAll("a@x.io, b@y.io", "${user} (at ${host})"))    // a (at x.io), b (at y.io)
    print(regex.split("one, two;three", "\\s*[,;]\\s*")?.join("|"))       // one|two|three
}
```

A search takes time in proportion to the size of the text, whatever the pattern is: `(a+)+$` is as quick as `a+$`. So a pattern that comes from outside the program cannot stop it. The price is that there are no backreferences (`\1`) and no lookaround (`(?=...)`): a pattern with them is an error. In a Fôgu text a `\` is written twice: `"\\d"`.

| | |
|---|---|
| `regex.compile(pattern)` | `(Regex, error)`; the error says the position in the pattern and what is wrong |
| `regex.compileWith(pattern, flags)` | with flags for all the pattern, as `"i"` or `"ms"`: the same as `(?flags)` before it |
| `re.test(text)` `re.matches(text)` | `bool`: a match somewhere; the whole text matches |
| `re.find(text)` | `Match?`: the first match, or `nil` |
| `re.findAll(text)` | `list<Match>`: every match, one after the other |
| `re.replace(text, by)` `re.replaceAll(text, by)` | `String`, with the first match or every match replaced |
| `re.split(text)` `re.splitN(text, limit)` | `list<String>`: the parts between the matches; at most `limit` parts, the last one with the rest |
| `re.source` `re.groups` `re.names` | the pattern, the number of groups, and the names of those that have one |
| `m.text` `m.start` `m.end` | of a `Match`: the text and its positions in characters, `end` after the last one, as in `s.slice(m.start, m.end)` |
| `m.groups` `m.named` | `list<String>` with the text of each group, `groups[0]` for the first; `map<String, String>` for the groups with a name |
| `regex.test(text, pattern)` `matches` `find` `findAll` `split` `regex.replace(text, pattern, by)` `replaceAll` | for a pattern used once: `(value, error)` |
| `regex.escape(text)` | a pattern that matches exactly that text |

- In `by`, `$1` or `${1}` is a group, `${name}` a group with a name, `$0` the whole match and `$$` a `$`. After `$` come all the digits: for group 1 before a digit, `${1}0`. A reference to a group that the pattern does not have stays as it was written.
- A group that took no part in the match, as `(b)` of `(a)|(b)` in "a", is `""`.
- The match is the first one in the text, and at that place the one that the pattern prefers: the first alternative of `a|ab`, the longest for `*`, `+`, `?` and `{n,m}`, the shortest for `*?`, `+?`, `??` and `{n,m}?`. It is not the longest of all, as in POSIX.
- An empty match right after another match is not counted: `a*` has two matches in "baaa", `""` at 0 and `"aaa"`.
- A pattern does not have to be compiled only once to be fast: each core keeps the last 32 compiled, and `regex.test(text, pattern)` in a loop finds its pattern there. Nothing has to be closed.

### The patterns

| | |
|---|---|
| `a` `é` `.` | a character; any character except a line end (`\n`), and with `s` any |
| `[abc]` `[a-z0-9_]` `[^a-z]` | one of them; none of them. A `]` first and a `-` last are those characters |
| `\d` `\w` `\s` | a digit `0` to `9`; a letter or digit of any alphabet, or `_`; a space of Unicode. `\D` `\W` `\S` are the others. Also inside `[...]` |
| `[[:alpha:]]` | inside `[...]`, of ASCII: `alpha` `digit` `alnum` `upper` `lower` `space` `punct` `xdigit` `word` |
| `\n` `\r` `\t` `\f` `\v` `\x41` `\u00e9` `\x{1F600}` `\u{1F600}` | a character by its name or code |
| `\.` `\\` `\(` | the character itself: `\` before any that is not a letter or a digit |
| `x*` `x+` `x?` `x{3}` `x{2,}` `x{2,5}` | repetitions, the longest first; up to 1000 |
| `x*?` `x+?` `x??` `x{2,5}?` | the shortest first |
| `a\|b` | one or the other, the first one first |
| `(x)` `(?:x)` `(?P<name>x)` `(?<name>x)` | a group; one that is not kept; one with a name |
| `^` `$` `\A` `\z` | the start and the end of the text; with `m`, `^` and `$` are those of each line |
| `\b` `\B` | between a character of `\w` and one that is not; where that is not so |
| `(?i)` `(?i:x)` `(?-i)` `(?ims-x)` | flags from there to the end of the group; only for `x`; off; several |

Flags: `i` ignores case, `m` makes `^` and `$` the start and end of each line, `s` lets `.` be a line end, `x` lets the pattern have spaces and comments from `#` to the end of the line (a space is then `\ ` or `[ ]`).

- The characters are those of Unicode, not bytes: `.` and `[^a]` take `é` or `😀` whole, and positions count them as one. A byte of the text that is not UTF-8 counts as U+FFFD.
- `i` compares each character with its lower and upper case when those are one character: `(?i)ÁGUA` matches "água"; `ß` does not match "SS".
- `$` is only the end of the text: not before a last `\n`.
- A `{` that does not start `{n}`, `{n,}` or `{n,m}` is that character.
- Not supported, each one an error: backreferences (`\1`, `\k<name>`), lookahead and lookbehind, Unicode classes (`\p{L}`), a repetition of a repetition without a group (`a**`, `a++`), and the other escapes with a letter. There are no operations between classes (`[a-z&&[^aeiou]]`).

### Limits

- A pattern has at most 10 000 bytes, 100 groups, 100 groups inside each other and 10 000 instructions when compiled: a character is one, and `x{n,m}` is `m` times those of `x`. With many groups the limit is lower: instructions × (groups + 1) × 2 up to 500 000, which is about 8 MB while a search runs. A larger pattern is an error of `compile`.
- One search reads each character of the text once, with at most one step for each instruction of the pattern. `findAll`, `replaceAll` and `split` are one search for each match: with a pattern whose matches are short but which has to read far ahead to know it, as `x(.*y)?` in a text of only `x`, the total grows with the square of the size of the text, as in RE2 and in Rust.
- The memory of `findAll` is that of its result.

### Differences from Fogu 0.8

Fogu 0.8 uses the `regex` library of Rust; here it is a smaller engine inside the runtime, with the same order of matches and the same rules for empty ones. `\d` is only `0` to `9`, `\w` has no combining marks, there are no `\p{...}`, no class operations, no `\Z`, and `(?U)` and `(?u)` do not exist. A `Match` is a struct, and a group that took no part is `""` and not `nil`. `split(text, limit)` is `splitN`, and the options of `compile` are the flags of `compileWith`. The shortcuts return an error for an invalid pattern. In a replacement `$1x` is group 1 and an `x`, not the group named `1x`, `$name` without braces is not a group, and a group that does not exist stays as written instead of being empty.

## `fogu:net`

```
import { tcp } from "fogu:net"

fn handle(conn: tcp.Stream) {
    while true {
        const line, err = conn.readLine()
        if err { break }
        if line == nil { break }                    // the other side ended
        const _, failed = conn.write("echo " + line + "\n")
        if failed { break }
    }
    conn.close()
}

fn main() {
    const server = tcp.server("127.0.0.1:8080")?
    while true {
        const conn = server.accept()?
        fg handle(conn)
    }
}
```

What has to wait gives the turn to the other tasks: one task per connection is the normal way. With `FOGU_CORES` (`M4.md`) they run on several cores, and two tasks can use the same connection. A program that only waits for the network is not a deadlock.

Addresses are `"host:port"`, with brackets for IPv6 (`"[::1]:8080"`). To listen, port 0 is any free one, and `":8080"` is every IPv4 address of the machine.

| | |
|---|---|
| `tcp.server(address)` | `(Server, error)` |
| `server.accept()` | `(Stream, error)`, the next connection |
| `tcp.connect(address)` `tcp.connectWithin(address, ms)` | `(Stream, error)`; the limit is for each address of the host |
| `s.read()` | `(String?, error)`: what arrived, as soon as there is some; `nil` at the end |
| `s.readLine()` | `(String?, error)`, without `\n` or `\r\n`; at most 16 MB |
| `s.readAll()` | `(String, error)`, until the end |
| `s.receive()` `s.readBytes(n)` `s.receiveAll()` | the same for any bytes: `(bytes?, error)`, what arrived; `(bytes, error)`, exactly `n`, or until the end |
| `s.write(data)` | text or bytes; returns when the system has accepted all of it |
| `s.finish()` | nothing more will be written; reading goes on |
| `s.addr()` `s.peer()` `s.isOpen()` | the own address and the one of the other side |
| `udp.server(address)` `udp.connect(address)` | `(Socket, error)`; a connected one only talks to that address |
| `u.send(data)` `u.sendTo(address, data)` `u.receive()` | `send` is for a connected one; `receive` gives a `Packet` with `data` (bytes), `text` and `sender` |
| `resolve(host)` | `(list<String>, error)`: the IP addresses |
| `x.setTimeout(ms)` | for each wait of the next operations, which then fail with `timed out`; 0 is no limit |
| `x.close()` | a task that waits on it receives an error |
| `x.share()` | the same connection or server, for another task: one reads and the other writes |

- Nothing closes by itself: a connection stays open until `close()`, or until the program ends. To use it after that is an error, and never reaches another connection.
- `read`, `readLine` and `readAll` give text: a zero byte is an error. `read` never divides a UTF-8 character.

### Differences from Fogu 0.8

TLS is in [`fogu:tls`](#fogutls). The shared handle is explicit (`share()`).

## `fogu:tls`

TLS 1.2 and 1.3, with `rustls` and the cryptography of `ring`, over the connections of `fogu:net`. For https, `fogu:http` uses it.

```
import * as tls from "fogu:tls"

fn echo(server: tls.Server) {
    while true {
        const conn, err = server.accept()
        if err { return }
        const line, e = conn.readLine()
        if !e { const _, failed = conn.writeLine("echo " + (line ?? "")) if failed { print(failed) } }
        conn.close()
    }
}

fn main() {
    const pair = tls.selfSigned(&["localhost"])?         // for development
    const server = tls.listen("127.0.0.1:0", &new tls.ServerOptions(pair.cert, pair.key))?
    fg echo(server.share())

    let options = new tls.Options()
    options.ca = String(pair.cert)
    options.serverName = "localhost"
    const c = tls.connectWith(server.addr(), &options)?
    c.writeLine("hello")?
    print(c.readLine()? ?? "", c.protocol)               // echo hello TLSv1.3
    c.close()
    server.close()
}
```

| | |
|---|---|
| `tls.connect(address)` `tls.connectWith(address, &options)` | `(Stream, error)` |
| `tls.listen(address, &options)` | `(Server, error)` |
| `server.accept()` | `(Stream, error)`, with TLS already started. A client that is slow, or that fails, does not delay the others |
| `server.failedHandshakes()` `server.lastError()` | how many clients did not get to start TLS, and why the last one did not |
| `tls.upgrade(conn, &options)` `tls.upgradeServer(conn, &options)` | STARTTLS: TLS over a `tcp.Stream` that began without it. Data that arrived before and nobody read is an error |
| `tls.selfSigned(&names)` `tls.selfSignedFor(&names, days)` | `(Pair, error)`: `cert` and `key` in PEM, for hosts and IP addresses; a year, or those days |
| `tls.parseCert(&data)` | `(Certificate, error)`, from PEM or DER: `subject` `commonName` `issuer` `names` `serial` `notBefore` `notAfter` `daysLeft` `expired` `selfSigned` `ca` `signature` `keyType` `keyBits` `sha256` |

A `Stream` has the functions of a `tcp.Stream`, `writeLine`, and:

| | |
|---|---|
| `s.protocol` `s.cipher` `s.alpn` `s.serverName` | `TLSv1.3` or `TLSv1.2`, the cipher, the protocol that both sides chose, and the name that the client asked for |
| `s.peerCert()` | `(Certificate?, error)`: the certificate of the other side |
| `s.stream()` | the same connection as a `tcp.Stream`, for a function that takes one: what goes through it also has TLS |

| Options to connect | |
|---|---|
| `ca` | the authorities to trust, in place of those of the system |
| `serverName` | the name that the certificate has to have; the host of the address, if nothing is said |
| `cert` `key` | a certificate of the client |
| `alpn` | protocols to offer, in order |
| `timeout` | 30 s in ms, to connect and then for TLS to start |
| `insecure` | accepts any certificate. Whoever is in the middle can read and change everything |

| Options to serve | |
|---|---|
| `cert` `key` | `new tls.ServerOptions(cert, key)`; in `cert`, after the one of the server, those between it and the authority |
| `ca` `optionalClient` | clients have to show a certificate signed by `ca`; with `optionalClient`, they can also show none |
| `alpn` `timeout` | 10 s, for TLS to start |

A certificate or a key is text in PEM or the name of a file. A key with a password is not supported. An error never shows the value given, as it could be a key: not even the name of a file that is not there (it says `not PEM text, and no such file`). A value with lines, or of more than 4096 bytes, is never the name of a file.

- The end of the connection without the end of TLS is an error of `read` and `readAll`: someone may have cut what was missing.
- A certificate that says that it is of an authority (`CA:TRUE`, as `openssl req -x509` makes it) is refused as the one of a server: `selfSigned` makes one that is good for both.
- Revoked certificates are not detected.
- Of the certificate of a server, its extended key usage (EKU) has to allow serverAuth, if it has one; its key usage (`keyUsage`, such as `digitalSignature`) is not looked at, as in rustls and most browsers.

### Authorities

Those of the system are read once, the first time a program checks a server, from where the system has them:

| | |
|---|---|
| Linux | the first of `/etc/ssl/certs/ca-certificates.crt`, `/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem`, `/etc/pki/tls/certs/ca-bundle.crt`, `/etc/ssl/ca-bundle.pem`, `/etc/ssl/cert.pem`, `/etc/pki/tls/cacert.pem` and `/usr/local/share/certs/ca-root-nss.crt` that has certificates that can be used; if none has, the files of the folder `/etc/ssl/certs` |
| macOS | the keychains, through Security.framework, which is part of the system: the roots of the system, and what the administrator and the user set for TLS in Keychain Access (an authority that a company added is trusted, and one that the user refused is not). The framework is only loaded when a program first checks a server. Not everything that Keychain Access can say is applied: see below |
| Windows | the store `ROOT` of the user and the machine, those that are for servers, without those of the store `Disallowed`. Windows adds some authorities to it only when its own programs need them, and until then they are missing |

With `SSL_CERT_FILE` (a file in PEM) or `SSL_CERT_DIR` (folders with files in PEM, separated by `:`, `;` on Windows) in the environment, the authorities are the ones there, on every system, and not those of the system. An empty container has none, and the error says so: install `ca-certificates`, or use the variables.

They are read by a thread of their own, which a client of https starts when it begins to connect (`http.client`, `tls.connect`), so that the connection and the reading go at the same time; the keychain of macOS takes from 0.5 to 2 s. That time counts in the `timeout` of the connection, and a task that waits for them lets the others run. If the system does not give them (the keychain does not answer, for example), the error says so and the next connection tries again; once they are read, they are kept.

What the authorities of macOS and Windows do not have here, because rustls checks the certificates and not the system:

- macOS: of the trust settings of Keychain Access, only "trust as a root" and "never trust" for SSL, of a certificate as a whole, are applied. A setting only for some host names (the policy string), only for some key usages, or that allows some errors, is not; nor is "never trust" on an intermediate certificate, which the server sends; nor the limits that Apple puts on some roots (for example to the certificates issued before a date), which are not in the keychain.
- Windows: the store `Disallowed` takes roots out, but an intermediate certificate in it is still accepted, and the other rules of Windows (the date limits of its program of roots, the authorities that it would download) are not applied.

### Licences of the code that goes in the programs

An executable that uses TLS (`fogu:tls`, or https in `fogu:http`) carries the code of rustls (Apache-2.0 OR ISC OR MIT), rustls-webpki (ISC), ring (Apache-2.0 AND ISC, with code of BoringSSL and fiat-crypto), untrusted (ISC), subtle (BSD-3-Clause), flagset (Apache-2.0) and other crates under MIT or Apache-2.0. Their notices are in `THIRD_PARTY_LICENSES`, which comes with the compiler (`fogu-THIRD_PARTY_LICENSES` in the folder where the installer put it), and they have to go with the executables that you distribute. Every executable that `fogu build` makes also carries the standard library of Rust and the crates that it uses (gimli, addr2line, object, rustc-demangle, memchr, hashbrown and others); one for a Linux musl target also carries musl (MIT), and one for x86_64-pc-windows-gnu the C runtime of mingw-w64, winpthreads and libunwind, which zig links; their notices are in the same file. `scripts/licenses.py` makes that file from `Cargo.lock` and the texts in `third_party/licenses` (LLVM, the standard library of Rust and its crates, and what zig links), and `--check` fails if one of them is missing or is of another version than the Rust, zig or LLVM in use.

### Differences from Fogu 0.8

The options are a struct and not a map, and `verify: false` is `insecure = true`. `peerCert`, `failedHandshakes` and `lastError` are methods, and there is no `for conn in server`. `ca` replaces the authorities of the system here and adds to them in `fogu:http`, as in 0.8.

## `fogu:signal`

Holds the program until it has to end, and gives the signals of the system.

```
import * as signal from "fogu:signal"

fn main() {
    fg serve()
    print("stopping:", signal.wait())       // Ctrl+C, or the end of the service
}
```

As in Go, the signals can arrive in a channel, next to other things:

```
const stop = signal.notify([signal.INTERRUPT, signal.TERMINATE])
select {
    case name = <-stop: print(name ?? "")
    case <-timeout(10s): print("nobody stopped it")
}
```

| | |
|---|---|
| `wait()` | until Ctrl+C (`SIGINT`) or the request to end (`SIGTERM`); which one. The other tasks go on |
| `notify(names)` | a `chan<String>` with the names that arrive. It holds 8 that nobody has read; the next ones are lost |
| `on(name, f)` | calls `f(data)` in a task of its own each time; for a signal, `data` is its name |
| `off(name)` | ends all the `on` and `notify` of that name |
| `emit(name, data)` | an event of the program, or a signal as if it had come from the system |
| `INTERRUPT` `TERMINATE` `HANGUP` `QUIT` `USER1` `USER2` `BREAK` | the names: `"SIGINT"`, `"SIGTERM"`, `"SIGHUP"`, `"SIGQUIT"`, `"SIGUSR1"`, `"SIGUSR2"`, `"SIGBREAK"` |

- A signal that the program listens to does not end it any more, also after `off`. If it is computing and does not see the first Ctrl+C, the second one ends it.
- A signal that comes before the program listens has its normal effect.
- When `main` ends the program ends, also with functions in `on`: `wait()` is what holds it.
- Windows has Ctrl+C, Ctrl+Break (`BREAK`) and the end of the session or of the window (`TERMINATE`), for which it gives some seconds. The others never arrive there.

### Differences from Fogu 0.8

It is a module, not `Fogu.signal`. The data of an event is text, and `wait` has no names or limit of time: that is `notify` with `select`.

## `fogu:events`

An emitter of events with names, as the `EventEmitter` of Fogu 0.8: the listeners of an event are called, one after the other, when it is emitted. It is all written in Fogu.

```
import * as events from "fogu:events"

fn main() {
    const bus = new events.EventEmitter()
    bus.on("request", fn(path) { print("got:", path) })
    bus.once("start", fn(data) { print("only the first time") })

    print(bus.emit("request", "/home")?)        // got: /home, and then 1: one listener was called
    bus.emit("start", "")?
    print(bus.emit("start", "")?)               // 0: nobody listens any more
    print(bus.listeners("request"), bus.eventNames(), bus.hasListeners("start"))    // 1 [request] false
    bus.off("request")
}
```

| | |
|---|---|
| `new EventEmitter()` | an emitter with no listeners |
| `on(name, f)` | `f(data)` is called each time `name` is emitted; `data` is a `str`. Gives the number of the listener, for `remove` |
| `once(name, f)` | the same, only the next time |
| `onTry(name, f)` `onceTry(name, f)` | a listener that may fail: `fn(str): (bool, error)` |
| `emit(name, data)` | `(int, error)`: calls the listeners of `name`, in the order in which they were added, and gives how many it called. It ends when they have all returned |
| `remove(id)` | takes out one listener; `false` if the emitter does not have it |
| `off(name)` | takes out the listeners of `name`; how many |
| `removeAll()` | takes out all the listeners of the emitter; how many |
| `listeners(name)` `hasListeners(name)` | how many listeners the event has, and whether it has any |
| `eventNames()` | the events that have listeners, sorted |

- The data is text. More than text goes as JSON: `bus.emit("user", d.stringify())` and, in the listener, `json.parse(data)`. A listener that keeps the data copies it: `String(data)`.
- Any text is a name, also `""`. An event with no listeners is not an error: `emit` gives 0.
- A function has no identity in Fogu 0.9, so one listener is taken out by its number: `const id = bus.on(...)`, `bus.remove(id)`.

**An emitter is shared, like a channel.** `bus.clone()` is the same emitter, not another with the same listeners. A function that listens keeps what it uses (a reference is refused), so the one that uses the emitter keeps a clone, and so does a task:

```
const bus = new events.EventEmitter()
const inner = bus.clone()
const id = bus.on("line", fn(text) { if text == "end" { inner.off("line") } })
fg reader(bus.clone())
```

An emitter of the whole program is a `const` at the top of a file, and each function takes its clone: `const bus = app.clone()`. A function can also receive it by reference (`bus: &events.EventEmitter`).

**A listener that changes the listeners**, of the emitter that is calling it or of another:

- one that is added during an `emit` is called from the next `emit` on;
- one that is taken out is not called any more, also by the `emit` that is running, if its turn had not come;
- one of `once` leaves before it is called: if it emits the same event, it is not called again;
- an `emit` inside a listener runs whole before the listener goes on. One that emits its own event without end fills the stack, as any function that calls itself without end.

**A listener that fails.** A function given to `on` returns nothing; one that returns an error is refused there, and is given to `onTry`. Its first value is not used: it is there because the type of a function that only returns an error cannot be written yet.

```
bus.onTry("save", fn(text) {
    fs.writeText("out.txt", text)?
    return nil, nil
})
const n, err = bus.emit("save", "hello")        // or bus.emit("save", "hello")?
```

The first error ends the `emit`, which returns it with the number of listeners called, the one that failed included. The next listeners are not called, and the emitter stays as it was: only a listener of `once` that failed has left. Because a listener may fail, what `emit` returns is never ignored, as with any function that can fail.

**Tasks and cores.** The listeners run in the task that calls `emit`, not in tasks of their own (those of `fogu:signal` do). A listener that waits, on a channel or on the network, holds its `emit`; the other tasks go on, and may add, take out and emit meanwhile, with the rules above. Every task that uses an emitter stays on the first core, where one runs at a time (see `M4.md`): the listeners of all the emitters are in the module, which the compiler sees as shared. So with `FOGU_CORES` there is no data race, and also no listener on another core: a task that computes there gives its result through a channel to one that emits.

### Limits

- `emit`, `off`, `remove` and the others look at every listener of every emitter of the program: it is made for hundreds of listeners, not for one per connection of a busy server.
- An emitter does not take its listeners with it at the end of its scope (nothing closes at the end of a scope yet): `removeAll()` frees them and what they keep. At the end of the program everything is freed.
- A listener that never returns holds the place of the listeners that were taken out after its `emit` started, until the program ends.

### Differences from Fogu 0.8

`new events.EventEmitter()` instead of `events.EventEmitter()`. The data is one text, not any number of values of any type, and a listener always has that parameter. `emit` gives how many listeners it called and an error, instead of `true` or `false`. `off(name, f)` and `removeListener` are `remove(id)`, with the number that `on` gives; `removeAll(name)` is `off(name)`; `clear` is `removeAll`. A listener taken out during an `emit` is not called by it (in Fogu 0.8 it still is, that time). An error in a listener is a value that `emit` returns, of a listener of `onTry`.

## `fogu:sync`

What tasks share and wait for.

```
import * as sync from "fogu:sync"

fn download(url: String, gate: sync.Semaphore, total: sync.Atomic<int>, wg: sync.WaitGroup) {
    gate.acquire()
    total.add(size(url))
    gate.release()
    wg.done()
}

fn main() {
    const wg = sync.WaitGroup()
    const gate = sync.Semaphore(4)              // four at a time
    const total = sync.Atomic(0)
    for url in urls() {
        wg.add()
        fg download(url, gate, total, wg)
    }
    wg.wait()
    print(total.get())
}
```

| | |
|---|---|
| `WaitGroup()` | `add(n)` and `add()`, `done()`, `wait()` until the count is zero, `count` |
| `Mutex()` | `lock()` `unlock()` `tryLock()` `locked`; first come, first served. `with(f)` runs `f` with the lock and always unlocks (below) |
| `Semaphore(n)` | a mutex for `n` tasks: `acquire()` `tryAcquire()` `release()` `available` `size` |
| `Once()` | `do(f)` calls `f` the first time only, and the others do not wait for it; `done` |
| `Atomic(value)` | `get()` `set(v)` `compareAndSwap(old, new)`; `add(n)` and `add()`, only for `int`, give the new value. Also `load()` and `store(v)`. `Atomic()` starts at 0 |
| `Worker(f)` | runs `f` beside the program, one call at a time: `call(...)` waits for `(T, error)`; `close()` `closed` `queued` (`docs/WORKER.md`) |
| `Channel<T>(n)` | the same as `chan<T>(n)` |
| `Cancel()` | asks tasks to stop: `cancel()`, `cancelAfter(ms)`; in the task, `cancelled`, `sleep(ms)`, which is `false` if it was cancelled first, `wait()`, and `done`, a channel for `select` |
| `group(stop, body)` | launches tasks, waits for all of them and gives their failures (below) |

- They are shared like channels: passing one to a function or a task does not move it, and a `const` with one can be used by tasks of any core. Their types are `sync.Mutex`, `sync.Atomic<int>`, and so on.
- Who waits gives its turn to the other tasks, and never stops a core. When all the tasks wait, the program ends with the same error as with channels.
- `get()` gives a copy. An `Atomic` can have anything that a channel can: numbers, text, lists, structs, but not `T?`.
- `const n = m.get()` followed by `m.set(n + 1)` is two steps, and another task may come between them: `add`, `compareAndSwap` or a `Mutex` make it one.
- A `Cancel` ends nothing by force. The task looks at it, between two steps or while it waits, and returns: what it has is freed, and its `defer` run. The same object is given to every task that should stop together.

```
fn poll(url: String, stop: sync.Cancel) {
    while stop.sleep(1s) {
        check(url)
    }
}

const stop = sync.Cancel()
const task = fg poll("https://example.com", stop)
stop.cancelAfter(30s)
<-task
```

### A group of tasks

*Since 0.9.3, and experimental, as `Mutex.with`: a later 0.9.x may change them.* The reasons and the limits are in `STRUCTURED.md`.

```
fn sizes(urls: list<String>): (int, error) {
    const stop = sync.Cancel()
    const total = sync.Atomic(0)
    sync.group(stop, (g) => {
        for url in urls {
            g.run(() => {
                if stop.cancelled { return nil }
                total.add(size(url)?)
                return nil
            })
        }
        return nil
    })?
    return total.get(), nil
}
```

- When `group` returns, every task of `g.run` has ended, also if the body left before with a `?` or an error.
- The function of `g.run`, and the body, return `error`: `nil` if all went well. The first failure cancels `stop`, and the tasks that look at it return. Nothing is ended by force.
- The error of `group` has the code of the first failure and the text of all: `disk full; no route`. As any error, it cannot be ignored.
- `g` is only for the body and the functions that it calls: a task cannot have it. For a group inside another, a task calls `sync.group`, with the same `stop` or with its own.
- A limit of time is `stop.cancelAfter(5s)`; a limit of tasks at a time, a `Semaphore`.

`m.with(f)` is `lock`, `f` and `unlock`, also when `f` fails. `f` returns `error`, which is the result:

```
m.with(() => {
    const text = read()?        // leaves with the mutex unlocked
    total.set(text.len())
    return nil
})?
```

For a function that gives a value, `m.lock()` and `defer m.unlock()` do the same.

## `fogu:time`

| | |
|---|---|
| `now(): int` `monotonic(): float` | ms since 1970; seconds from a fixed point, which never go back |
| `sleep(ms)` | the other tasks go on |
| `utc()` `local()` `at(ms)` | a `Date`: now in UTC, now in the zone of the system, and an instant in UTC |
| `date(year, month, day, hour, minute, second)` | `(Date, error)`, in UTC |
| `parse(text)` | `(Date, error)` from ISO 8601: `2026-11-04`, `2026-11-04 12:30`, `2026-11-04T12:30:05.25+01:00`; UTC if there is no zone |
| `parseFormat(text, format)` | with the codes of `format` |
| `localOffset(ms)` | minutes east of UTC in the zone of the system, at that instant |
| `isLeapYear(year)` `daysInMonth(year, month)` | |
| `SECOND` `MINUTE` `HOUR` `DAY` | in ms |

A `Date` is an instant (`ms`) and an `offset` from UTC in minutes. It also has `year`, `month` (1 to 12), `day`, `hour`, `minute`, `second`, `millis` and `weekday` (0 is Sunday). They are for reading: changing one does not change the others.

| | |
|---|---|
| `d.format(codes)` | `%Y %y %m %d %e %H %I %M %S %3f %p %A %a %B %b %j %V %G %u %w %z %:z %Z %s %F %T %%`, with names in English |
| `d.iso()` | `2026-11-04T12:30:05.250Z`, or with `+01:00` |
| `d.dayOfYear()` `d.week()` | `week` is the one of ISO 8601 |
| `d.add(ms)` `d.addMonths(n)` `d.addYears(n)` | a new date; from 31 January, one month later is the last day of February |
| `d.startOfDay()` `d.startOfMonth()` `d.startOfYear()` | |
| `d.utc()` `d.local()` `d.withOffset(minutes)` | the same instant |

A date keeps its offset: `addMonths` on a local date does not follow a change to summer time (`d.local()` again does). Two dates are compared by `ms`. A new date has a name before it is used: `const next = d.addMonths(1)` and then `next.iso()`.

### Differences from Fogu 0.8

There are no named zones (`America/Sao_Paulo`). `add({ months: 1 })` is `addMonths(1)`, `startOf("month")` is `startOfMonth()`, `toISOString()` is `utc()` and `iso()`, and the week and the day of the year are methods.

## `fogu:test` and `fogu test`

A test file is a file whose name ends in `.test.fg`. It is written as in Fogu 0.8: its top level registers tests with `test("name", fn)`, in groups made by `describe`, with hooks, and checks values with `expect(value).toBe(expected)`:

```
// tests/math.test.fg
import { describe, test, expect, beforeEach } from "fogu:test"
import { divide } from "../src/lib"

let calls = []
beforeEach(() => calls.clear())

describe("divide", () => {
    test("two numbers", () => {
        const n, err = divide(10, 2)
        expect(err).toBeNil()
        expect(n).toBe(5)
    })
    test("by zero", () => {
        const _, err = divide(1, 0)
        expect(err).toBeError()
        expect(err.message).not.toContain("overflow")
    })
})
```

```
$ fogu test
tests/math.test.fg
  ok    divide > two numbers (0 ms)
  ok    divide > by zero (0 ms)

2 passed, 0 failed [180 ms]
```

A test file may also have functions `test_*` with expectations as functions, `equal(actual, expected)`, as in 0.9.0-beta.1; both kinds can be in the same file. Only a test file may have statements at its top level, which run in order when it starts, before the tests. It has no `main`, and a file with `main` cannot be imported, so what is tested goes in a module.

### Tests and groups

| | |
|---|---|
| `test(name, fn)` `it(name, fn)` | a test: it passes if `fn` ends, and fails if an expectation fails, it stops with a runtime error, or it returns an `error` |
| `describe(name, fn)` | a group: `fn` declares its tests, hooks and groups; they are named `group > test`, and groups nest |
| `test.skip(name, fn)` `it.skip` `skip(name, fn)` | shown as skipped, not run |
| `test.todo(name)` | a test still to write: shown as "to do" |
| `test.only(name, fn)` `describe.only(name, fn)` | if a file has one, only these tests and the tests of these groups run |
| `describe.skip(name, fn)` | every test of the group is skipped |
| `test.skipIf(condition)(name, fn)` | skipped if `condition` is true |
| `test.if(condition)(name, fn)` | run only if `condition` is true |
| `test.each(rows)(name, fn)` `describe.each(rows)(name, fn)` | a test (or group) for each row: a list row gives its values as the arguments, another row is the argument. In the name, `%s %d %i %f %j %o %p` take the values of the row in order (`%d` and `%i` as integers, `%j %o %p` in JSON), `%#` is the number of the row, `%%` is `%`, and `$key` is a field of a map row |

The body of a `describe` runs when it is declared: a test is declared in the group whose body is running.

### Hooks

`beforeAll(fn)`, `afterAll(fn)`, `beforeEach(fn)` and `afterEach(fn)` belong to the group they are declared in, or to the file at its top level.

- A group's `beforeAll` runs before its first test, and its `afterAll` after its last one; only if some test of the group runs.
- Around each test, the `beforeEach` of the outer groups run first, and the `afterEach` of the inner groups first.
- Cleanup always runs: `afterEach` after a test that failed or a `beforeEach` that failed, `afterAll` after failures, also after a test or a hook that ends the process (see `fogu test`).
- A `beforeAll` that fails fails the tests of its group (`beforeAll failed: ...`); a `beforeEach` or `afterEach` that fails fails its test. An `afterAll` that fails is reported as one more failure, `group > afterAll`.
- Several hooks of one kind in one group run in the order they were declared.

The order of a file with a group inside another (`tests/testlib/hooks.test.fg`): `file beforeAll`, `outer beforeAll`, then for a test of `outer`: `file beforeEach`, `outer beforeEach`, the test, `outer afterEach`, `file afterEach`; `inner beforeAll` before the first test of `inner`, whose tests also have `inner beforeEach` and `inner afterEach` inside those of `outer`; `inner afterAll` after its last test, `outer afterAll`, and `file afterAll` at the end.

A function keeps a copy of the local variables it uses, so what hooks and tests share is a variable at the top level of the file (`let calls = []`), or a list or map that they change (`let db = { rows: [] }` in the `describe`, and `db.rows.push(x)` in a hook).

### `expect`

`expect(value)` takes any value, as an `any`, and then one matcher. `.not` turns it into the opposite: `expect(x).not.toBe(3)`; two of them cancel out, as in 0.8. The first matcher that fails ends the test, with the place of the `expect` and both values: `error: tests/math.test.fg:9: expected 4 to be 5`. Text is shown in quotes.

| | passes when the value |
|---|---|
| `toBe(x)` `toEqual(x)` | is equal to `x`, with `==` of `any`: lists and maps by their contents, inside too; an `int` equals the same `float` |
| `toBeTruthy()` | is not `nil` nor `false` (`0`, `""` and `[]` are truthy, as in 0.8) |
| `toBeFalsy()` | is `nil` or `false` |
| `toBeNil()` | is `nil` |
| `toBeError()` | is an `error` |
| `toBeType(name)` | has this `typeof`: `nil` `bool` `int` `float` `str` `buffer` `error` `list` `map` `fn` `chan` `struct` |
| `toContain(x)` | is a list with an element equal to `x`, text with the text `x` in it, or a map with the key `x` |
| `toHaveLength(n)` | is a list, a map or text with `n` elements, entries or characters; another value fails the test |
| `toBeGreaterThan(n)` `toBeLessThan(n)` | is a number greater (less) than `n`; another value fails the test |
| `toBeCloseTo(x, tolerance?)` | is a number at most `tolerance` from `x` (`0.000000001` if not given) |

### Expectations as functions

The functions of 0.9.0-beta.1 remain, for the functions `test_*` and for any test. Each one ends the test if it fails, with the place of the call.

| | |
|---|---|
| `equal(actual, expected)` `notEqual(actual, unwanted)` | numbers, text, `bool`, `char` |
| `near(actual, expected, tolerance)` | `float` |
| `equalLists(actual, expected)` | element by element |
| `isTrue(x)` `isFalse(x)` | |
| `isNil(x)` `notNil(x)` | errors and optionals |
| `fail(message)` | |

The compiler adds the place of the call as a last argument: these functions and `expect` have one parameter more in `std/test.fg`, `at`. `test.skip` and the others are functions of `std/test.fg` too, `testSkip`, which the compiler calls for them.

### `fogu test`

`fogu test [path]... [-t text | --filter text] [--timeout 30s]` (`--help` shows it)

- It looks for the files `*.test.fg` of the project (or of the paths). Folders that are hidden or called `build`, `dist`, `fogu_modules` or `node_modules`, and other projects inside this one, are skipped.
- `-t text` (or `--filter text`) runs only the tests with that text in their full name, with their groups: `-t "divide > by"`. For a function, its name.
- `--timeout` is the time of each call: of the body of each test and of each hook, apart, from when it starts (the time to compile the file does not count, and neither does the top level of the file, which has a time of its own; for a function `test_*`, from when its program starts, which is also the time that is shown). 30 s if not given (also `FOGU_TEST_TIMEOUT`); `500ms`, `30s` (or `30`) and `2m` are times. A call that takes longer fails, and the process with it, with the programs that it started.
- The tests that a file registers run in one process, one after the other, in the order of the file, as in 0.8: they share the variables of the top level. A test or a hook that ends the process (an expectation that fails, a runtime error, a crash, the time limit) fails, and the file starts again in a new process. Its top level runs again; then comes the cleanup that the process that ended owes: the `afterEach` of its test that had not run (all of them, or those after the one that ended it), and the `afterAll` of every group that it had entered and not left, inner groups first (from the one after an `afterAll` that ended it). Then the tests that are left run, with the `beforeAll` of their groups again. So each `beforeAll` that runs has its `afterAll`, in its process or in the next one, and a failure in any of them is shown. A test or a hook that ends the program itself, with `exit(code)`, fails too: `the test ended the program with exit code 3`. A test or a hook that the system ends says so, `the hook was ended by the system: signal: 15 (SIGTERM)`, and an overflow of the stack says `stack overflow`. A test or a hook that returns an error fails without ending the process. The file is compiled once: on Linux and macOS each of its processes is a copy (`fork`) of the one that compiled it, so a new process costs little; on Windows each one compiles it again.
- A task (`fg`) belongs to the test that started it (in its hooks or its body), or to the `beforeAll` or `afterAll` that started it. If it fails after the test has ended, that test fails, `in a task (fg) that the test started, which failed after the test had ended`; one of a `beforeAll` or an `afterAll` fails that hook, `group > beforeAll`. What was running then is not blamed, and runs again in the new process: a test whole, an `afterEach` or an `afterAll` in the cleanup. A task of a `beforeAll` that fails again while the tests of its group run fails the test, `in a task (fg) that group > beforeAll started`. (0.8 dropped the tasks of a test when it returned.)
- Each function `test_*` is a program of its own, in another process: the top-level variables start again for each one. It ends when that program ends, as a file of registered tests: a program that it started and left running does not keep it.
- On Linux and macOS, the programs that a test starts (`process.spawn`) are in the group of the process of the tests, and are ended with it: what they would write later does not go to another test. Ctrl-C ends `fogu test` and all of them.
- What a test writes is only output: the events that `fogu test` reads have a pipe of their own (file descriptor 3, which the programs that a test starts do not get; on Windows, lines of the output with a mark). The tests are trusted code: this keeps a test from passing for an event by accident, not one that sets out to lie, which can write to that pipe.
- The files and the functions run at the same time, so two of them must not write the same file.
- The output shows each file, and in it `ok`, `FAIL`, `skip` or `todo`, the full name of each test and its time. What a test writes is only shown if it fails, before the message. A summary ends it: `3 passed, 1 failed, 2 skipped, 1 to do [250 ms]`. An error at the top level of a file is one failure, `(the top level of the file)`; a file that does not compile is shown with its error.
- The exit code is 0 if everything passed, 1 if something failed or does not compile, 2 if there was nothing to run (no test files, or no test with the text of `-t`).
- Known limits. A process of the tests that ends with no event between two tests (a task that the system ends, with SIGKILL, after its test has ended) cannot be told apart from the test that comes next: that test, or `(the top level of the file)` if it comes at the end, is blamed, and the tests after it in the file do not run. And a program that a test starts which makes a process group of its own (`setsid`, or a `fogu test` inside a test) is not in the group of the test: the time limit and Ctrl-C do not reach it.
- `fogu run a.test.fg` (or `fogu jit`, or an executable of `fogu build`) runs the registered tests of one file in one process, and prints `ok`, `FAIL`, `skip` and `todo` and the summary; the first test that ends the program ends it, with exit code 1. `fogu check a.test.fg` checks it.

### Differences from Fogu 0.8

- A test or a hook that ends the process (an expectation that fails, a runtime error) starts the file again: what the top level did happens again and its variables start again, and the groups that it was in have their `afterAll` and then their `beforeAll` again. In 0.8 everything ran once, in one interpreter.
- The body of a `describe` runs when it is declared; in 0.8, after the top level of the file. It only shows in what the bodies do besides declaring.
- A runtime error shows what is wrong but not where, as all those of 0.9; a failed expectation shows its place.
- What a test prints is only shown if it fails. The output says `ok`, `FAIL`, `skip` and `todo` (0.8: `✓`, `✗`, `○`).
- Each test and hook has 30 seconds if `--timeout` is not given; 0.8 has no limit. `1h` is not a time.
- A function cannot assign to a local variable around it (see the hooks above), so `let path = ""` in a `describe` and `path = ...` in a `beforeAll` is an error when it compiles: use a top-level `let`, or a map.
- `toBeGreaterThan`, `toBeLessThan` and `toBeCloseTo` take numbers; 0.8 also takes durations.
- `?` cannot be used in the function of a test, which has no error result: `const v, err = f()` and `expect(err).toBeNil()`. A function `test_*` may use it.
