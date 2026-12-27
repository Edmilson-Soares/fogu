# Writes the depth_* tests of class 4 (except depth_*_json): the programs, their .expect and .out,
# and for `print` the sha256 of the text that print must give. DEPTH_N=50 DEPTH_DIR=/tmp/x for a small copy.
import hashlib, os
d = os.path.dirname(os.path.abspath(__file__))
N = int(os.environ.get('DEPTH_N', 200000))
d = os.environ.get('DEPTH_DIR', d)
# build(n) returns the chain in an `any`, and `size(n)` the length of str() of it, computed without recursion.
kinds = {
 'struct': ('''fn build(n: int): any {
    let head: any = nil
    for i in 0..n {
        let x = new N()
        x.v = i
        x.next = head
        head = x
    }
    return head
}
fn size(n: int): int {
    let l = 3
    for i in 0..n { l += len("N{next: , v: }") + len(str(i)) }
    return l
}''', 'a chain of structs N, each with an untyped field `next`'),
 'closure': ('''fn build(n: int): any {
    let f: any = fn() { return 0 }
    for i in 0..n {
        let prev = f
        f = fn() { return prev }
    }
    return f
}''', 'a chain of functions, each one keeping the one before'),
 'list': ('''fn build(n: int): any {
    let a: any = []
    for i in 0..n { a = [a] }
    return a
}
fn size(n: int): int { return 2 * n + 2 }''', 'a chain of lists, each one inside the next'),
 'map': ('''fn build(n: int): any {
    let a: any = nil
    for i in 0..n { a = { next: a } }
    return a
}
fn size(n: int): int { return 3 + n * len("{next: }") }''', 'a chain of maps, `{ next: ... }`'),
 'mixed': ('''fn build(n: int): any {
    let head: any = nil
    for i in 0..n {
        let r = i % 3
        if r == 0 { head = [head] } else if r == 1 { head = { next: head } } else {
            let x = new N()
            x.v = i
            x.next = head
            head = x
        }
    }
    return head
}
fn size(n: int): int {
    let l = 3
    for i in 0..n {
        let r = i % 3
        if r == 0 { l += 2 } else if r == 1 { l += len("{next: }") } else { l += len("N{next: , v: }") + len(str(i)) }
    }
    return l
}''', 'a chain of lists, maps and structs, one after the other'),
 'mixedfn': ('''fn build(n: int): any {
    let head: any = nil
    for i in 0..n {
        let r = i % 4
        if r == 0 { head = [head] } else if r == 1 { head = { next: head } } else if r == 2 {
            let x = new N()
            x.v = i
            x.next = head
            head = x
        } else {
            let prev = head
            head = fn() { return prev }
        }
    }
    return head
}''', 'a chain of lists, maps, structs and functions, one after the other'),
}
ops = {
 # name: (body, expected output lines, kinds, accepts error)
 'free': ('''    let head = build(N)
    print("built")
    head = nil
    print("freed")''', 'built\nfreed\n', None, False),
 'str': ('''    let head = build(N)
    print(len(str(head)) == size(N))
    head = nil
    print("freed")''', 'true\nfreed\n', ['struct', 'list', 'map', 'mixed'], True),
 'print': ('''    let head = build(N)
    print(head)
    head = nil''', None, ['struct', 'list', 'map', 'mixed'], True),
 'eq': ('''    let a = build(N)
    let b = build(N)
    print(a == b, a == a)''', 'true true\n', ['list', 'map'], True),
 'clone': ('''    let head = build(N)
    let w = [head]
    let c = w.clone()
    head = nil
    w = nil
    print(len(c))
    c = nil
    print("freed")''', '1\nfreed\n', None, False),
 'deep_clone': ('''    let head = build(N)
    let w = [head]
    let c = w.deep_clone()
    head = nil
    w = nil
    print(len(c))
    c = nil
    print("freed")''', '1\nfreed\n', None, True),
 'const': ('''    const c = build(N)
    print(typeof(c), typeof(top))
    let w = [c]
    w = nil''', None, None, False),
 'chan': ('''    const ch: chan<any> = chan(1)
    ch <- build(N)
    let got = <-ch
    print(typeof(got))
    got = nil
    ch <- build(N)
    print("sent twice")''', None, None, False),
}
def text(kind, n):
    # what print() shows for build(n): the opening of each level, from the outside, nil, the closings
    opens, closes = [], []
    for i in range(n):
        if kind == 'list' or (kind == 'mixed' and i % 3 == 0):
            opens.append('['); closes.append(']')
        elif kind == 'map' or (kind == 'mixed' and i % 3 == 1):
            opens.append('{next: '); closes.append('}')
        else:
            opens.append('N{next: '); closes.append(', v: ' + str(i) + '}')
    inner = 'nil'
    if kind == 'list':
        inner = '[]'
    return ''.join(reversed(opens)) + inner + ''.join(closes)
def top_type(kind):
    last = N - 1
    if kind == 'struct': return 'struct'
    if kind == 'closure': return 'fn'
    if kind == 'list': return 'list'
    if kind == 'map': return 'map'
    if kind == 'mixed': return ['list', 'map', 'struct'][last % 3]
    return ['list', 'map', 'struct', 'fn'][last % 4]
names = []
for place in ['main', 'task']:
    for kind, (code, desc) in kinds.items():
        for op, (body, out, only, err) in ops.items():
            if only and kind not in only: continue
            if place == 'task' and op in ('print',): continue
            name = f'depth_{place}_{kind}_{op}'
            if op == 'const':
                out = f'{top_type(kind)} {top_type(kind)}\n'
            if op == 'chan':
                out = f'{top_type(kind)}\nsent twice\n'
            src = f'// Class 4: {desc}, {N} long, in an `any`: `{op}`'
            src += ' in main' if place == 'main' else ' inside a task'
            src += '.\n// Expected: it works' + (', or a clear run-time error that the runtime chose (never a crash, and not\n// `stack overflow`, which the same program in main does not give).' if err else ' (freeing, freezing and sending do not recurse, DYNAMIC.md).') + '\n'
            src += 'struct N {\n    v: int = 0\n    next = nil\n}\n'
            src += 'const N = %d\n' % N if False else ''
            src += code + '\n'
            if op == 'const':
                src += 'const top: any = build(%d)\n' % N
            b = body.replace('(N)', '(%d)' % N)
            if place == 'main':
                src += 'fn main() {\n' + b + '\n}\n'
            else:
                src += 'fn work(out: chan<int>) {\n' + b + '\n    out <- 1\n}\n'
                src += 'fn main() {\n    const out: chan<int> = chan(1)\n    fg work(out)\n    print(<-out ?? -1)\n}\n'
            open(f'{d}/{name}.fg', 'w').write(src)
            exp = []
            if op == 'print':
                full = text(kind, N) + '\n'
                exp.append('outsha ' + hashlib.sha256(full.encode()).hexdigest())
            else:
                o = out + ('1\n' if place == 'task' else '')
                open(f'{d}/{name}.out', 'w').write(o)
                exp.append('out')
            if err: exp.append('error')
            exp += ['noerror stack overflow', 'memcheck', 'nogmalloc', 'timeout 120']
            open(f'{d}/{name}.expect', 'w').write('\n'.join(exp) + '\n')
            names.append(name)
# check the formula of print against small n with the same function
print(len(names))
for k in ['struct', 'list', 'map', 'mixed']:
    print(k, repr(text(k, 4)))
