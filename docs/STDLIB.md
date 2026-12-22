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
| `fogu:std` | `http` `io` `json` `math` `net` `regex` `signal` `time` `tls` |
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
| `x.clone()` | a copy of a list, a map or a struct with everything inside it; only channels and functions are shared |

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

While a program runs, or the input has nothing, the other tasks go on (on Windows the input still stops them). An empty list of arguments needs a type where there is none: `const none: list<String> = []`.

### `io.system`

`args`, `info` (`os`, `arch`, `cores`, `pid`, `family()`, `env(name)`), `time()` in seconds, `readLine()`, `write(text)`, `writeError(text)`, `exit(code)`.

### Differences from Fogu 0.8

`join` has two arguments, and `basename("..")` is `..` instead of nothing. The options of `run` and `spawn` are fields of `Command`, because there are no optional arguments. There are no streams of files yet.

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

`examples/http_api.fg` is an API with JSON.

### Server

| | |
|---|---|
| `app.get(path, f)` `post` `put` `patch` `delete` `app.on(method, path, f)` | `f` receives a `&http.Request` and returns `(http.Response, error)` |
| `app.use(f)` | called before every route, in order: `nil, nil` lets the request go on, and an answer or an error ends it |
| `app.listen(address)` | starts to answer and goes on; with port 0, `app.addr()` says which one it took |
| `app.listenTls(address, &options)` | the same with https: `&new tls.ServerOptions("cert.pem", "key.pem")`, of [`fogu:tls`](#fogutls) |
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

### Limits

- There is no HTTP/2 or WebSocket.
- A body with a zero byte, as an image, is not text: `body` is empty, `json()` is an error 415, and `bytes()` gives it.
- The headers of a message have up to 64 KB and 100 names.
- What two servers could read in two ways (a repeated `Content-Length`, or one next to `Transfer-Encoding`) is refused.

### Differences from Fogu 0.8

The routes are methods (`app.get`) and not a map, a handler returns a `Response` and not any value, and the options are fields or methods. The client has no cookie jar, forms or files.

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

### Differences from Fogu 0.8

Fogu 0.8 gives maps and lists (`data.name`), which need values of any type. Keys keep their order, and `1e999` is an error instead of `null`.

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

```
// tests/math.test.fg
import { equal, notNil } from "fogu:test"
import { divide } from "../src/lib"

fn test_divide() {
    equal(divide(10, 2)?, 5)          // an error that reaches the test fails it
}

fn test_divide_by_zero() {
    const _, err = divide(1, 0)
    notNil(err)
    equal(err.message, "division by zero")
}
```

`fogu test [path]... [-t text] [--timeout 30s]` looks for the files `*.test.fg` of the project (or of the paths) and runs their functions `test_*`, which have no parameters and return nothing. `-t` chooses the tests with that text in the name. Folders that are hidden or called `build`, `dist`, `fogu_modules` or `node_modules`, and other projects inside this one, are skipped.

- Each test is a program of its own, in another process: the top-level variables start again, and a test that fails, crashes or does not end (30 s) does not stop the others. They run at the same time, so two tests must not write the same file.
- What a test prints is only shown if it fails.
- The exit code is 0 if everything passed, 1 if something failed or does not compile, 2 if there was nothing to run.
- A test file has no `main`. It imports the exports of other files; a file with `main` cannot be imported, so what is to be tested goes in a module.

| | |
|---|---|
| `equal(actual, expected)` `notEqual(actual, unwanted)` | numbers, text, `bool`, `char` |
| `near(actual, expected, tolerance)` | `float` |
| `equalLists(actual, expected)` | element by element |
| `isTrue(x)` `isFalse(x)` | |
| `isNil(x)` `notNil(x)` | errors and optionals |
| `fail(message)` | |

The first expectation that fails ends the test, with the file and line of the call. The compiler adds that place as a last argument: the functions of `std/test.fg` have one parameter more, `at`.

### Differences from Fogu 0.8

Tests are functions called `test_*`, not `test("name", fn)`. `expect(x).toBe(y)` needs generics, which Fogu does not have yet.
