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
| `fogu:std` | `crypto` `csv` `http` `io` `json` `jwt` `log` `math` `net` `password` `signal` `time` |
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

Not yet: key sets from an address and OpenID Connect discovery, which need HTTPS, and the middleware of `fogu:web`. Differences from Fogu 0.8: `jwt.verify(token, secret)` is an error, and needs a `Verifier` with `algorithm = "HS256"` (there a secret accepts HS256, HS384 and HS512 alike); a token with `aud` is an error without `audience` or `ignoreAudience`.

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
| `setOutput(to)` | `stderr` (how it starts), `stdout` or the path of a file, where the lines are added; its folder is created. It can fail |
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
| `writePrivate(path, data)` | as `writeAtomic`, and a new file can only be read by its user (on Windows, what its folder says); so can one that takes the place of a link |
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
| `args` `pid` `os` `arch` | constants. `os`: `linux`, `macos`, `windows`; `arch`: `x86_64`, `aarch64`, `arm`; `args`: `fogu run app.fg -- a b`, without the name of the program |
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
| `randomBytes(n)` `randomHex(n)` `randomInt(min, max)` | from the system, for keys; `randomInt` includes both ends |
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

Not yet: `strength`, which in Fogu 0.8 estimates how long a password resists.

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
