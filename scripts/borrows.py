#!/usr/bin/env python3
"""The borrows of Fogu beside those of Rust, in functions made at random.

The same function is written in both languages. What Fogu accepts, Rust has to accept: a borrow that Fogu does not see is
memory that may be read after it is freed. What only Rust accepts is counted, and is not a failure: Fogu may be stricter.
The functions that both accept then run, and have to print the same, with nothing left in memory.

A list of Rust would refuse `&l[0].t` beside `l[1].n = 1`, because `[]` is a function there: here it is an array, whose
elements the compiler of Rust follows as Fogu does. And `f(&mut o, o.n)` is only right in Rust when the first one is the
object of a method: here the number is taken before, which is the same, because `&mut o` reads nothing until the call.
In `const r = &mut o`, `const q = &r.i.n`, Rust keeps all of `o` borrowed while `q` lives, although nothing uses `r` any
more. What it refuses is given to it again, each way through the function apart, with `q = &o.i.n` where that
is the same (`direct`): a use of memory that is not there any more is still refused, and this is not.

usage: borrows.py --fogu <compiler> [--seed N] [--count N] [--self-test]     (needs rustc)"""
import argparse, os, random, re, subprocess, sys, tempfile

FOGU = '''
struct In {
    t: String = "in"
    n: int = 1
}
struct Out {
    a: String = "a"
    b: String = "bb"
    n: int = 2
    i: In = new In()
    l: list<In> = [new In(), new In()]
}
fn yes(k: int): bool { return k % 2 == 0 }
fn text(k: int): String { return "x".repeat(k) }
fn take(o: Out) { print(o.n) }
fn set_int(x: &mut int, by: int) { *x = (*x + by) % 1000 }
fn set_text(x: &mut String, by: int) { *x = "y".repeat(by % 9) }
fn set_in(x: &mut In, by: int) { x.n = by x.t = "z".repeat(by % 9) }
fn set_out(x: &mut Out, by: int) { x.n = by x.i.n += 1 }
fn int_text(x: &mut int, y: &String) { *x = len(*y) }
fn text_int(x: &mut String, y: &int) { *x = "w".repeat(*y % 9) }
fn text_text(x: &mut String, y: &String) { *x = *y + "!" }
fn in_text(x: &mut In, y: &String) { x.n = len(*y) }
fn text_in(x: &mut String, y: &In) { *x = "v".repeat(y.n % 9) }
'''
RUST = '''#![allow(warnings)]
struct In { t: String, n: i64 }
struct Out { a: String, b: String, n: i64, i: In, l: [In; 2] }
fn new_in() -> In { In { t: "in".to_string(), n: 1 } }
fn new_out() -> Out { Out { a: "a".to_string(), b: "bb".to_string(), n: 2, i: new_in(), l: [new_in(), new_in()] } }
fn yes(k: i64) -> bool { k % 2 == 0 }
fn text(k: i64) -> String { "x".repeat(k as usize) }
fn take(o: Out) { println!("{}", o.n) }
fn set_int(x: &mut i64, by: i64) { *x = (*x + by) % 1000 }
fn set_text(x: &mut String, by: i64) { *x = "y".repeat((by % 9) as usize) }
fn set_in(x: &mut In, by: i64) { x.n = by; x.t = "z".repeat((by % 9) as usize) }
fn set_out(x: &mut Out, by: i64) { x.n = by; x.i.n += 1 }
fn int_text(x: &mut i64, y: &String) { *x = y.len() as i64 }
fn text_int(x: &mut String, y: &i64) { *x = "w".repeat((*y % 9) as usize) }
fn text_text(x: &mut String, y: &String) { *x = format!("{}!", *y) }
fn in_text(x: &mut In, y: &String) { x.n = y.len() as i64 }
fn text_in(x: &mut String, y: &In) { *x = "v".repeat((y.n % 9) as usize) }
'''
FIELDS = {'Out': [('a', 'text'), ('b', 'text'), ('n', 'int'), ('i', 'In'), ('l[0]', 'In'), ('l[1]', 'In')], 'In': [('t', 'text'), ('n', 'int')]}
PAIRS = [('int', 'text'), ('text', 'int'), ('text', 'text'), ('In', 'text'), ('text', 'In')]


class Maker:
    def __init__(self, rng):
        self.rng, self.names = rng, 0

    def path(self, scope, want=None, mutable=False):
        """A place, as (text, type): a variable or a reference, and fields of it."""
        for _ in range(40):
            name, (kind, ref) = self.rng.choice(sorted(scope.items()))
            if ref and mutable and ref != 'mut':
                continue
            text, bare = name, True
            while kind in FIELDS and self.rng.random() < (0.75 if bare else 0.5):
                f, kind = self.rng.choice(FIELDS[kind])
                text, bare = text + '.' + f, False
            if want and kind != want:
                continue
            return ('*' + text if bare and ref else text), kind, bare and ref
        return None

    def number(self, scope):
        p = self.path(scope)
        if not p:
            return '1', '1'
        return number(p)

    def statements(self, scope, depth, count):
        out = []
        scope = dict(scope)
        for _ in range(count):
            s = self.one(scope, depth)
            if s:
                out.append(s)
        return out

    def one(self, scope, depth):
        r, k = self.rng, self.rng.random()
        by = r.randint(1, 9)
        if k < 0.26:
            mutable = r.random() < 0.4
            p = self.path(scope, None, mutable)
            if not p or p[2]:
                return None
            self.names += 1
            name = f'r{self.names}'
            scope[name] = (p[1], 'mut' if mutable else 'ref')
            m = '&mut ' if mutable else '&'
            return (f'const {name} = {m}{p[0]}', f'let {name} = {m}{p[0]};')
        if k < 0.46:
            refs = [n for n in sorted(scope) if scope[n][1]]
            if refs and r.random() < 0.8:
                name = r.choice(refs)
                f, u = number((('*' + name), scope[name][0], True))
            else:
                f, u = self.number(scope)
            return (f'print({f})', f'println!("{{}}", {u});')
        if k < 0.64:
            p = self.path(scope, None, True)
            if not p:
                return None
            text, kind, _ = p
            # what is behind a reference is only replaced where it is a number or a text: another struct is moved there
            if text[0] == '*' and kind in FIELDS:
                return None
            f = {'int': str(by), 'text': f'text({by})', 'In': 'new In()', 'Out': 'new Out()'}[kind]
            u = {'int': str(by), 'text': f'text({by})', 'In': 'new_in()', 'Out': 'new_out()'}[kind]
            return (f'{text} = {f}', f'{text} = {u};')
        if k < 0.68:
            owner = r.choice(['o', 'p'])
            return (f'take({owner})', f'take({owner});')
        if k < 0.71:
            p = self.path(scope, 'Out', True)
            if not p or p[2]:
                return None
            return (f'{p[0]}.l = [new In(), new In()]', f'{p[0]}.l = [new_in(), new_in()];')
        if k < 0.79:
            p = self.path(scope, None, True)
            if not p:
                return None
            f, u = self.number(scope)
            to = p[0][1:] if p[2] else '&mut ' + p[0]
            return (f'set_{p[1].lower()}({to}, {f})', f'{{ let v = {u}; set_{p[1].lower()}({to}, v); }}')
        if k < 0.87:
            a, b = r.choice(PAIRS)
            p, q = self.path(scope, a, True), self.path(scope, b)
            if not p or not q or q[2] == 'mut':
                return None
            to = p[0][1:] if p[2] else '&mut ' + p[0]
            of = q[0][1:] if q[2] else '&' + q[0]
            call = f'{a.lower()}_{b.lower()}({to}, {of})'
            return (call, call + ';')
        if depth == 0:
            return None
        n = r.randint(1, 3)
        if k < 0.95:
            return ('if', by, self.statements(scope, depth - 1, n), self.statements(scope, depth - 1, r.randint(0, 3)))
        self.names += 1
        return ('for', self.names, self.statements(scope, depth - 1, n))


def number(p):
    text, kind, bare = p
    if kind == 'int':
        return text, text
    if kind == 'text':
        return f'len({text})', (f'{text[1:]}.len() as i64' if bare else f'{text}.len() as i64')
    return (text[1:] if bare else text) + '.n', (text[1:] if bare else text) + '.n'


def written(body, side, depth=1):
    pad, out = '    ' * depth, []
    for s in body:
        if s[0] == 'if':
            out += [f'{pad}if yes({s[1]}) {{', *written(s[2], side, depth + 1), pad + '} else {', *written(s[3], side, depth + 1), pad + '}']
        elif s[0] == 'for':
            out += [f'{pad}for k{s[1]} in 0..2 {{', *written(s[2], side, depth + 1), pad + '}']
        else:
            out.append(pad + s[side])
    return out


def program(cases, side):
    """The text, and the number of the case of each line."""
    lines = (RUST if side else FOGU).splitlines()
    owner = [None] * len(lines)
    for i, body in enumerate(cases):
        start = ['fn case%d() {' % i, *(['    let mut o = new_out();', '    let mut p = new_out();'] if side else ['    let o = new Out()', '    let p = new Out()']), *written(body, side), '}']
        lines += start
        owner += [i] * len(start)
    calls = [f'    print("{i}")\n    case{i}()' if not side else f'    println!("{i}");\n    case{i}();' for i in range(len(cases))]
    return '\n'.join(lines) + '\nfn main() {\n' + '\n'.join(calls) + '\n}\n', owner


def refused(cases, side, args, folder):
    """Which cases the compiler refuses, with its message."""
    text, owner = program(cases, side)
    path = os.path.join(folder, 'case.rs' if side else 'case.fg')
    open(path, 'w').write(text)
    if side:
        command = ['rustc', '--edition=2021', '--emit=metadata', '-o', os.path.join(folder, 'case.rmeta'), path]
    else:
        command = [args.fogu, 'check', path]
    r = subprocess.run(command, capture_output=True, text=True)
    found, message = {}, None
    for line in r.stderr.splitlines() + r.stdout.splitlines():
        if line.startswith('error'):
            message = line
        at = re.match(r'\s*--> .*?:(\d+):\d+', line)
        if at and message:
            n = int(at[1]) - 1
            if n >= len(owner) or owner[n] is None or (side and not message.startswith('error[E0')):
                sys.exit(f'the error is not in a case: {message} {line}')
            found.setdefault(owner[n], message)
            message = None
    if (r.returncode != 0) != bool(found):
        sys.exit(f'{command[0]}: code {r.returncode} with {len(found)} errors\n{r.stderr[-2000:]}')
    if side:
        # another kind of error stops rustc before it looks at the borrows
        other = [m for m in found.values() if not re.match(r'error\[E0(38[0-9]|49[79]|50[0-9]|59[4679]|71[2-6])\]', m)]
        if other:
            sys.exit('not a borrow: ' + other[0] + '\n' + r.stderr[:3000])
    return found


def paths(body):
    """Each way through the function, without `if` and `for`: a loop has its two turns."""
    ways = [[]]
    for s in body:
        if s[0] == 'if':
            parts = [paths(s[2]), paths(s[3])]
            ways = [w + t for w in ways for part in parts for t in part]
        elif s[0] == 'for':
            turns = [[(a, re.sub(r'\br(\d+)\b', lambda m: m[0] + ('_%d' % turn if m[0] in made(s[2]) else ''), u)) for a, u in t]
                     for turn in (1, 2) for t in paths(s[2])]
            half = len(turns) // 2
            ways = [w + a + b for w in ways for a in turns[:half] for b in turns[half:]]
        else:
            ways = [w + [s] for w in ways]
        if len(ways) > 400:
            return ways[:400]
    return ways


def made(body):
    """The references that these statements declare."""
    return {n for s in body for part in s for n in (made(part) if isinstance(part, list) else re.findall(r'^let (r\d+)', str(part)))}


MADE = re.compile(r'let (r[\d_]+) = (&mut |&)(\w+)(.*);')


def direct(way):
    """The same with the variable in the place of a reference to it: where a reference is made from another one that
    nothing uses after it, and where nothing else has the variable while the reference is used, so that both names mean
    the same. The borrow itself stays, and is refused if it cannot be made."""
    way, known = list(way), {}
    for i, (ours, s) in enumerate(way):
        m = MADE.fullmatch(s)
        if m and m[3] in known and not any(re.search(rf'\b{m[3]}\b', u) for _, u in way[i + 1:]):
            s = f'let {m[1]} = {m[2]}{known[m[3]]}{m[4]};'
            way[i] = (ours, s)
            m = MADE.fullmatch(s)
        if m:
            known[m[1]] = m[3] + m[4]
        if not m:
            continue
        name, how, root, rest = m.groups()
        uses = [k for k in range(i + 1, len(way)) if re.search(rf'\b{name}\b', way[k][1])]
        if not uses or any(re.search(rf'\b{root}\b', way[k][1]) for k in range(i + 1, uses[-1] + 1)):
            continue
        for k in uses:
            t = re.sub(rf'\*{name}\b', root + rest, way[k][1])
            t = re.sub(rf'\b{name}\b(?=\.)', root + rest, t)
            way[k] = (way[k][0], re.sub(rf'\b{name}\b', how + root + rest, t))
    return way


def unsafe(cases, args, folder):
    """Those with a way that Rust refuses also when it is alone."""
    ways = [(i, direct(w)) for i, c in enumerate(cases) for w in paths(c)]
    found = refused([w for _, w in ways], 1, args, folder)
    return {ways[k][0]: message for k, message in found.items()}


def refused_by_fogu(cases, args, folder):
    """The compiler shows at most 20 errors at once: small groups, each until nothing is refused."""
    found = {}
    for start in range(0, len(cases), 40):
        left = list(range(start, min(start + 40, len(cases))))
        while left:
            now = refused([cases[i] for i in left], 0, args, folder)
            if not now:
                break
            found.update({left[i]: message for i, message in now.items()})
            left = [n for i, n in enumerate(left) if i not in now]
    return found


def smaller(body, bad):
    """Without the statements that the failure does not need."""
    changed = True
    while changed:
        changed = False
        for candidate in cuts(body):
            if bad(candidate):
                body, changed = candidate, True
                break
    return body


def cuts(body):
    for i, s in enumerate(body):
        yield body[:i] + body[i + 1:]
        if s[0] in ('if', 'for'):
            for part in (p for p in s if isinstance(p, list)):
                yield body[:i] + part + body[i + 1:]
            for j, part in enumerate(s):
                if isinstance(part, list):
                    for c in cuts(part):
                        yield body[:i] + [s[:j] + (c,) + s[j + 1:]] + body[i + 1:]


def main():
    a = argparse.ArgumentParser()
    a.add_argument('--fogu', required=True)
    a.add_argument('--seed', type=int, default=1)
    a.add_argument('--count', type=int, default=2000)
    a.add_argument('--self-test', action='store_true', help='forgets what Fogu refuses: this has to fail')
    args = a.parse_args()
    args.fogu = os.path.abspath(args.fogu)
    rng = random.Random(args.seed)
    cases = [Maker(rng).statements({'o': ('Out', None), 'p': ('Out', None)}, 2, rng.randint(2, 9)) for _ in range(args.count)]
    with tempfile.TemporaryDirectory() as folder:
        ours = {} if args.self_test else refused_by_fogu(cases, args, folder)
        theirs = refused(cases, 1, args, folder)
        holes = sorted(set(theirs) - set(ours))
        again = unsafe([cases[h] for h in holes], args, folder)
        whole = len(holes) - len(again)
        holes = [h for i, h in enumerate(holes) if i in again]
        if args.self_test:
            print(f'self-test: {len(holes)} cases that Rust refuses would be holes')
            return 0 if holes else 1
        for h in holes[:3]:
            def bad(c):
                try:
                    return not refused([c], 0, args, folder) and bool(unsafe([c], args, folder))
                except SystemExit:
                    return False  # a cut that took the declaration of what stays
            small = smaller(cases[h], bad)
            print(f'HOLE seed {args.seed} case {h}: Fogu accepts it, and Rust says: {theirs[h]}')
            print('\n'.join(written(small, 0)))
        both = [c for i, c in enumerate(cases) if i not in ours and i not in theirs]
        strict = len(set(ours) - set(theirs))
        outputs = []
        for side, name in ((0, 'run.fg'), (1, 'run.rs')):
            path, exe = os.path.join(folder, name), os.path.join(folder, 'exe%d' % side)
            open(path, 'w').write(program(both, side)[0])
            subprocess.run([args.fogu, 'build', '-O2', path, '-o', exe] if not side else ['rustc', '--edition=2021', '-o', exe, path], check=True, capture_output=True)
            r = subprocess.run([exe], capture_output=True, text=True, env={**os.environ, 'FOGU_MEMCHECK': '1'})
            outputs.append((r.returncode, r.stdout))
            if not side and 'fogu: 0 strings live' not in r.stderr:
                print('LEFT IN MEMORY', r.stderr[-500:])
                holes.append(-1)
        if outputs[0] != outputs[1]:
            print('DIFFERENT OUTPUT', next((x for x in zip(outputs[0][1].splitlines(), outputs[1][1].splitlines()) if x[0] != x[1]), outputs[0][0]))
            holes.append(-1)
    print(f'borrows: seed {args.seed}: {len(cases)} functions: {len(both)} accepted by both and equal, {len(set(ours) & set(theirs))} refused by both, {strict} refused only by Fogu, {whole} that Rust accepts one way at a time, holes={len(holes)}')
    return 1 if holes else 0


sys.exit(main())
