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
| `fogu:std` | `http` `io` `json` `math` `net` `signal` `time` |
| `fogu:io` | `fs` `path` `process` `system`, also `fogu:fs`, `fogu:path`, `fogu:process` and `fogu:system` |
| `fogu:net` | `tcp` `udp`, also `fogu:net/tcp` and `fogu:net/udp` |
| `fogu:process` | `stdin` `stdout` `stderr` (and `io`, with the three) |

Only what a program uses goes into it: with `import std` the executable has the same size as with the import of one module.

## How a module is made

- `std/<name>.fg` is a normal Fogu module: what has `export` is the API, with the same rules for types and ownership as any program. `import * as fs from "fogu:fs"` with `export { fs }` puts a module inside another.
- What needs the system is in `crates/fogu-std`, in Rust. Its functions are `extern` in the `.fg`, with a prefix (`fogu_<name>_`) that a program cannot declare. `scripts/std.sh` compiles them for each target into `prebuilt/std.pack`, which goes inside the compiler.
- `src/frontend/stdlib.rs` lists the modules, and `src/frontend/runtime.rs` the native functions for the JIT.
- The tests are in `tests/std`, for JIT and native, with the check of leaks. Where Fogu 0.8 has the same function, the expected output comes from it.

The native side gives text to a module in a buffer of its own (`String(p)` copies it) and an error as a message that the module puts in `error(...)`. Nothing may wait there: the module asks again after a `timeout`, and so the other tasks go on. Still missing: closing resources (files, sockets) at the end of a scope.

### Options

A function with options takes them last. Give them a struct, with a default in every field that can be left out:

```fg
export struct Options {
    timeout: int = 5000
    method: str = "GET"
    onRetry = nil
}

export fn fetch(url: str, options: &Options): (String, error) { ... }
```

```fg
fetch(url)                              // all the defaults
fetch(url, { timeout: 100 })
fetch(url, { timout: 100 })             // does not compile: there is no such option
```

- The literal becomes the struct when the program compiles: no map is made, and a wrong name or type is an error there. A field without a default is an error if it is missing.
- The last parameter can be missing if it is a struct and all its fields have a default, or an `any`, a `T?` or without a type, which are `nil`.
- What the caller read or built (an `any`) is accepted too, and checked when the program runs: `type mismatch: expected int for 'timeout', got str`.
- For Rust, the function in `.fg` passes the fields as typed arguments: `fogu_http_open(url, options.timeout)`. They cost nothing to read, and no error is left for the native side. This is the way for a package too.

When the options do not have a known shape, such as headers or the data of a template, the parameter is an `any`:

```fg
export fn render(template: str, data: any): String {
    const title: str = data?.title ?? "untitled"      // checked: a run-time error if it is not text
    for name, value in data { ... }
}
```

A module of `crates/fogu-std` can read the value without copying it: the parameter is `&any`, the `extern` takes a `u64` and receives `fogu_handle(data)`, and the function in Rust uses `runtime/any.rs`. `fogu_json_text` is an example.

| | |
|---|---|
| `read(v)` | the `Value`, to `match` on: `Int(n)`, `Text(s)`, `List(l)`, `Map(m)`... |
| `sorted(m)` | the keys and values of a map, in order |
| `fogu_any_field(v, name)` | a field, `nil` if it is missing; give it back with `fogu_any_release` |
| `make` `new_text` `new_list` `put` | new values; `fogu_own_any(handle)` takes one in the `.fg` |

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
| `l.sort()` `l.sort((a, b) => a.age - b.age)` | a new list; equal elements keep their order. Without a function, for numbers, `char` and text |
| `l.find(f)` `l.find_index(f)` `l.any(f)` `l.all(f)` | `nil` or -1 if there is none |
| `l.reduce((acc, x) => acc + x, 0)` | |
| `x.clone()` | of a typed list, map or struct, a copy with everything inside it; only channels and functions are shared. Of an `any` (a map literal without a type, `[1, "a"]`), shallow, as in 0.8.9: the lists and maps inside are shared, and `x.deep_clone()` copies them |

```fg
const adults = people.filter((p) => p.age >= limit).sort((a, b) => a.age - b.age)
print(adults.map((p) => p.name).join(", "))
```

- The types of the parameters come from the list. Text arrives as `str` and a struct, list or map as a reference (`&Person`), as in `for p in people`.
- The function of these methods borrows what it uses from around it, and cannot change it: `limit` and `people` stay valid after.
- What a new list has is copied. For a large list of structs that is only read, a `for` does not copy.
- A list that is a variable of the module, used by functions, cannot be borrowed: these methods, as `first` and `join`, need a variable of the function.

A method, a field or an index can be taken from a value that has no variable: `f()?.name.trim()`, `"a,b".split(",")[1]`. What is inside such a value (a list, a struct) needs a variable for the whole.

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

## `fogu:math`

| | |
|---|---|
| `PI` `E` `TAU` `LN2` `LN10` `SQRT2` `EPSILON` `INF` `NAN` `MAX_INT` `MIN_INT` | constants |
| `abs(x)` `min(a, b)` `max(a, b)` `clamp(x, lo, hi)` | any number type, the same for all arguments; `min` and `max` ignore a NaN if the other one is a number |
| `sign(x): int` | -1, 0 or 1 |
| `floor(x)` `ceil(x)` `trunc(x)` `round(x)` | `float` to `int`; `round` takes halves away from zero |
| `roundTo(x, digits)` `fract(x)` `lerp(a, b, t)` | `digits` may be negative |
| `sqrt` `cbrt` `pow(x, y)` `hypot(x, y)` | |
| `sin` `cos` `tan` `asin` `acos` `atan` `atan2(y, x)` `sinh` `cosh` `tanh` `asinh` `acosh` `atanh` `degrees` `radians` | |
| `exp` `exp2` `expm1` `log` `log2` `log10` `log1p` | `log` is the natural logarithm |
| `isNaN` `isInf` `isFinite` | |
| `gcd(a, b)` `lcm(a, b)` `factorial(n)` `isPrime(n)` | `int` |
| `band` `bor` `bxor` `bnot` `shl` `shr` `ushr` `popcount` `clz` `ctz` | bits of an `int`; a shift of 64 or more gives 0 (`shr` keeps the sign), and a negative one goes the other way |
| `sum(&l)` `mean(&l)` `median(&l)` | `list<float>`; the list is not changed |
| `random()` `uniform(lo, hi)` `randomInt(lo, hi)` `seed(n)` | xoshiro256**, not for passwords or keys; `random` is in [0, 1), `randomInt` includes both ends |

A mistake in the arguments (`factorial(-1)`, `clamp` with `lo > hi`, `mean` of an empty list, `floor` of a NaN) and an integer result that does not fit end the program with a message. What a floating-point function cannot calculate is NaN, as in C.

### Differences from Fogu 0.8

| Fogu 0.8 | Fogu 0.9 |
|---|---|
| `math.sqrt(4)` | `math.sqrt(4.0)`: there are no implicit conversions |
| `round(x, digits)`, `log(x, base)` | `roundTo(x, digits)`, `log(x) / log(base)`: there are no optional arguments yet |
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
| `writeAtomic(path, text)` | the same as `writeText`, but the file has the old text or the new one, never a part, even if the power goes. For what a program cannot lose |
| `fsync(path)` `sync(path)` | when it returns, what was written to the file is on the disk. Of a folder, its names: after a new file or a `move` |
| `exists` `isFile` `isDir` | `bool`; links are followed |
| `readBytes(path)` `writeBytes(path, data)` | any file, such as an image. `data`, also in `append` and `writeAtomic`, can be `bytes` or text |
| `stat(path)` | `(Stat, error)`: `size`, `isFile`, `isDir`, `modified` (ms since 1970) |
| `list(path)` `glob(pattern)` | the names inside a folder, or the paths like `src/*.fg`, sorted |
| `mkdir(path)` | and those above it; an existing folder is not an error |
| `remove(path)` `removeAll(path)` | `remove`: a file or an empty folder. A link is removed, not what it points to |
| `copy(from, to)` `move(from, to)` | `copy` is for files; what `to` had is replaced |
| `realpath(path)` `cwd()` `tempDir()` | |

A file with a zero byte is not text, and `readText` refuses it: `readBytes` takes any file. Reading a file stops all the tasks until it finishes.

### `io.path`

| | |
|---|---|
| `join(a, b)` `normalize(p)` `isAbsolute(p)` `dirname(p)` `basename(p)` `stem(p)` `extname(p)` `sep` | only text: the file may not exist |
| `absolute(p)` `real(p)` | from the working folder; `real` resolves links and gives an error if the file does not exist |
| `isInside(base, p)` `safeJoin(base, name)` | for names that come from outside: `safeJoin` is an error if the result is not inside `base`. `join("data", "../x")` is `x` |

### `io.process`

| | |
|---|---|
| `run(program, args)` | `(Output, error)`: `ok`, `code`, `stdout`, `stderr`, `timedOut`. A code that is not 0 is not an error. No shell reads the arguments; on Windows `.bat` and `.cmd` are refused, because they cannot receive any argument safely |
| `exec(program, args)` | the same, but what the program writes goes to the terminal as it happens |
| `spawn(program, args)` | `(Process, error)`, at once: `pid`, `isRunning()`, `wait()` (the code), `kill()` |
| `shell(command)` | as `run`, with `sh -c` or `cmd /C`. Never with text from outside |
| `new Command(program, args)` | with `cwd`, `env` (more variables), `input` (text for its input) and `timeout` (ms, then it is ended), and then `run()`, `exec()` or `spawn()` |
| `env(name): String?` `setEnv(name, value)` `unsetEnv(name)` `environment()` | `environment` is a `map<str, String>` |
| `args` `pid` `os` `arch` | constants. `os`: `linux`, `macos`, `windows`; `arch`: `x86_64`, `aarch64`; `args`: `fogu run app.fg -- a b`, without the name of the program |
| `cwd()` `chdir(path)` `execPath()` `exit(code)` | |
| `stdin.readLine()` `stdin.read()` `stdin.readAll()` | a line, or what arrived; `nil` at the end |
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

While a program runs, or the input has nothing, the other tasks go on (on Windows the input still stops them).

### `io.system`

`args`, `info` (`os`, `arch`, `cores`, `pid`, `family()`, `env(name)`), `time()` in seconds, `readLine()`, `write(text)`, `writeError(text)`, `exit(code)`.

### Differences from Fogu 0.8

`join` has two arguments, and `basename("..")` is `..` instead of nothing. The options of `run` and `spawn` are fields of `Command`, because there are no optional arguments. There are no streams of files yet.

## `fogu:http`

A server and a client of HTTP/1.1.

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

`examples/http_api.fg` is an API with JSON.

### Server

| | |
|---|---|
| `app.get(path, f)` `post` `put` `patch` `delete` `app.on(method, path, f)` | `f` receives a `&http.Request` and returns `(http.Response, error)` |
| `app.use(f)` | called before every route, in order: `nil, nil` lets the request go on, and an answer or an error ends it |
| `app.listen(address)` | starts to answer and goes on; with port 0, `app.addr()` says which one it took |
| `app.close()` | no more connections; waits up to 10 s for the answers that are being made |
| `app.setMaxBody(bytes)` `app.setTimeout(ms)` | 10 MB and 30 s: the time for a whole request to arrive, and for a connection without any |

In a path, `:id` is one part and `*`, at the end, is the rest: `req.params["id"]`, `req.params["*"]`. The most exact route answers, in whatever order they are: `/users/me`, then `/users/:id`, then `/users/*`. Without a route the answer is 404, or 405 with `Allow` if the path has other methods; `HEAD` uses the route of `GET`.

| Request | |
|---|---|
| `method` `path` `params` `query` `headers` `body` `peer` | `path` is decoded, with no `..` and no empty parts; the names of the headers are in lower case |
| `req.header(name)` | `String?` |
| `req.json()` | `(json.Json, error)`; that error is answered with 400 |
| `req.form()` `req.cookies()` | `map<String, String>` |

| Response | |
|---|---|
| `http.text(s)` `http.html(s)` `http.json(&value)` | with status 200 |
| `http.empty(status)` `http.redirect(to)` `http.reply(status, contentType, body)` | |
| `r.status` `r.headers` `r.cookies` `r.body` | to change before it is returned; each of `cookies` is a `Set-Cookie` |

`return nil, http.problem(404, "no such user")` answers with that status and `{"error": "no such user"}`, also from a function that the handler calls with `?`. Any other error is a 500 without its message, which goes to `stderr`. An error that ends a program (an index out of the list, for example) ends the server.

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
| `http.client(base)` | the same functions as methods, for paths of `base`. It keeps its connections for the next requests |
| `c.headers` `c.timeout` `c.maxBody` `c.redirects` `c.close()` | the headers go in every request; 30 s, 10 MB and 10 redirects |
| `r.ok()` `r.status` `r.body` `r.bytes()` `r.json()` `r.header(name)` `r.cookies` | |
| `http.encode(text)` | for one part of a path or of a query |

An answer with 4xx or 5xx is not an error; not having an answer is. A redirect to another host does not take `Authorization` or `Cookie` with it.

### Limits

- There is no HTTPS, HTTP/2 or WebSocket. For HTTPS, put the server behind a proxy.
- A body with a zero byte, as an image, is not text: `body` is empty, `json()` is an error 415, and `bytes()` gives it.
- The headers of a message have up to 64 KB and 100 names.
- What two servers could read in two ways (a repeated `Content-Length`, or one next to `Transfer-Encoding`) is refused.

### Differences from Fogu 0.8

The routes are methods (`app.get`) and not a map, a handler returns a `Response` and not any value, and the options are fields or methods. The client has no cookie jar, forms or files.

## `fogu:json`

```
import json from "fogu:json"

fn main() {
    const d = json.parse("{\"user\": {\"name\": \"Ana\", \"tags\": [\"a\", \"b\"]}}")?
    print(d.user.name, d.user.tags[0], len(d.user.tags), d.user.age ?? "?")

    const o = { name: "Rui", tags: [1, "two", nil] }
    print(json.stringify(o))        // {"name":"Rui","tags":[1,"two",null]}
}
```

| | |
|---|---|
| `json.parse(text)` | `(any, error)`: maps, lists, text, `int`, `float`, `bool` and `nil`. The error says the line and column. Up to 200 levels |
| `json.stringify(x)` `json.pretty(x)` | of any value: in one line; with two spaces for each level. Keys in alphabetical order |

`Json` is another name of the type `any`, for the values that come from a JSON. These methods check what is there, with the path to it: `user.tags[0]`, `[-1]` for the last one, `["a key"]` for a key with `.` or `[`, and `""` for the value itself.

| | |
|---|---|
| `d.text(path)` `d.int(path)` `d.float(path)` `d.bool(path)` | the value and an error, if there is nothing there or it is of another type; `float` also reads an int |
| `d.size(path)` `d.keys(path)` | of an array or object; of an object, in order |
| `d.kind(path)` | `null`, `bool`, `int`, `float`, `text`, `array`, `object`, or `""` if there is nothing |
| `d.has(path)` | also true for a `null` |
| `d.get(path)` | `(Json, error)`: that part |
| `json.object()` `json.array()` `json.ofText(x)` `ofInt` `ofFloat` `ofBool` `ofNull()` | new values, the same as `{}`, `[]` and the others |
| `o.setText(key, x)` `setInt` `setFloat` `setBool` `setNull(key)` `o.set(key, value)` `o.remove(key)` | of an object |
| `d.stringify()` `d.pretty()` | as `json.stringify(d)` |

- A map with a key of the same name as a method that holds a function has that function, and not the method.
- Whole numbers that fit are `int`; the others are `float`. NaN and infinity are written as `null`.
- A value that contains itself, or with more than 200 levels, ends the program in `stringify`.
- A text with `\u0000` or half of a surrogate pair is an error.

### Differences from Fogu 0.8

`1e999` is an error instead of `null`.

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

There is no TLS yet. The shared handle is explicit (`share()`).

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
