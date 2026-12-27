import os
# Writes the borrow_* tests of class 8 (programs, .out, .expect).
d = os.path.dirname(os.path.abspath(__file__))
common = '''struct P {
    tags: list<String> = []
    log: list<int> = []
    name: String = "x"
    add(s: String) { self.tags.push(s) }
    refill() {
        self.tags = []
        for i in 0..50 { self.tags.push(`junk-number-${i}-zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz`) }
    }
    refill_later(go: chan<int>, done: chan<int>) {
        WAITGO
        self.refill()
        done <- 1
    }
    rename() { self.name = "renamed by the other task, " + "a long name on the heap" }
    count(): int {
        let n = 0
        for t in self.tags { n += len(t) }
        return n
    }
    // a reading method that waits inside its loop
    total(c: chan<int>): int {
        let n = 0
        for t in self.tags {
            WAIT
            n += len(t)
        }
        return n
    }
    // a changing method that waits inside its loop over its own list
    consume(c: chan<int>): int {
        let n = 0
        for t in self.tags {
            WAIT
            n += len(t)
            self.log.push(n)
        }
        return n
    }
    // a reading method that keeps a view of a field across the wait
    show(c: chan<int>): int {
        let s: str = self.name
        WAIT
        print(s)
        return len(s)
    }
}
fn read_ref(p: &P, c: chan<int>): int {
    let n = 0
    for t in p.tags {
        WAIT
        n += len(t)
    }
    return n
}
fn read_mut(p: &mut P, c: chan<int>): int {
    let n = 0
    for t in p.tags {
        WAIT
        n += len(t)
        p.log.push(n)
    }
    return n
}
fn show_ref(p: &P, c: chan<int>): int {
    let s: str = p.name
    WAIT
    print(s)
    return len(s)
}
fn replace_mut(p: &mut P) {
    p.tags = []
    for i in 0..50 { p.tags.push(`junk-number-${i}-yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy`) }
}
// writers that take the struct first and wait before they change it
fn replace_later(p: &mut P, go: chan<int>, done: chan<int>) {
    WAITGO
    replace_mut(p)
    done <- 1
}
fn rename_later(p: &mut P, go: chan<int>, done: chan<int>) {
    WAITGO
    p.name = "renamed by the writer, " + "a long name on the heap"
    done <- 1
}
fn task_w(m: any, go: chan<int>, done: chan<int>) {
    W
}
fn task_a(m: any, c: chan<int>, out: chan<int>) {
    out <- A
}
fn task_b(m: any, go: chan<int>, done: chan<int>) {
    <-go
    B
    done <- 1
}
fn main() {
    let m = { p: new P() }
    for i in 0..8 { m.p.add(`item-number-${i}-xxxxxxxxxxxxxxxxxxxxxxxxxxxx`) }
    m.p.name = "the name before, " + "long enough to be on the heap"
    const go: chan<int> = chan(0)
    const done: chan<int> = chan(0)
    const c: chan<int> = chan(0)
    const out: chan<int> = chan(1)
SPAWN
    print(<-out ?? -1)
    print(FINAL)
}
'''
waits = {
 'recv': '<-c',
 'select': 'select {\n                case v = <-c:\n            }',
 'timeout': 'select {\n                case <-timeout(20ms):\n            }',
}
# driving main: A is in its loop (waiting) when B changes the struct
drive = {
 'recv': '''    c <- 1
    go <- 1
    <-done
    for i in 0..STEPS { c <- 1 }''',
 'select': '''    c <- 1
    go <- 1
    <-done
    for i in 0..STEPS { c <- 1 }''',
 'timeout': '''    go <- 1
    <-done''',
}
As = {  # name: (expression, what it borrows, steps after the change, expected first line)
 'ref': ('read_ref(m.p, c)', 'a `&P` argument that is read in a loop', 7, '336'),
 'readmethod': ('m.p.total(c)', 'a reading method looping over self.tags', 7, '336'),
 'mut': ('read_mut(m.p, c)', 'a `&mut P` argument looping over its tags', 7, '336'),
 'writemethod': ('m.p.consume(c)', 'a changing method looping over self.tags', 7, '336'),
 'refview': ('show_ref(m.p, c)', 'a `str` view of a field of a `&P` argument', 0, None),
 'methodview': ('m.p.show(c)', 'a `str` view of self.name in a reading method', 0, None),
}
Bs = {
 'writemethod': ('m.p.refill()', 'a changing method'),
 'mutcall': ('replace_mut(m.p)', 'a `&mut P` call'),
 'fieldwrite': ('m.p.name = "written by the other task, " + "a long name on the heap"', 'a field write'),
 'renamemethod': ('m.p.rename()', 'a changing method on the name'),
 'readmethod': ('print(m.p.count())', 'a reading method'),
}
cases = [
 ('ref', 'recv', 'writemethod'), ('ref', 'select', 'mutcall'), ('ref', 'timeout', 'writemethod'),
 ('readmethod', 'recv', 'mutcall'), ('readmethod', 'select', 'writemethod'), ('readmethod', 'timeout', 'mutcall'),
 ('mut', 'recv', 'writemethod'), ('mut', 'timeout', 'mutcall'), ('mut', 'recv', 'readmethod'),
 ('writemethod', 'recv', 'mutcall'), ('writemethod', 'select', 'writemethod'), ('writemethod', 'recv', 'readmethod'),
 ('refview', 'recv', 'fieldwrite'), ('refview', 'select', 'renamemethod'), ('methodview', 'timeout', 'fieldwrite'),
 ('methodview', 'recv', 'mutcall'),
]
name_before = 'the name before, long enough to be on the heap'
for a, w, b in cases:
    aexpr, adesc, steps, first = As[a]
    bexpr, bdesc = Bs[b]
    for order in ['afirst', 'bfirst']:
        name = f'borrow_{a}_{w}_{b}_{order}'
        spawn = ('    fg task_a(m, c, out)\n    fg task_b(m, go, done)\n' if order == 'afirst'
                 else '    fg task_b(m, go, done)\n    fg task_a(m, c, out)\n')
        dr = drive[w].replace('STEPS', str(steps))
        if a in ('refview', 'methodview') and w != 'timeout':
            dr = '''    c <- 1
    go <- 1
    <-done'''
            if True:
                dr = dr.replace('    c <- 1\n', '')
                dr += '\n    c <- 1'
        src = common.replace('WAITGO', '<-go').replace('    W\n', '    done <- 1\n').replace('WAIT', waits[w]).replace('    out <- A', '    out <- ' + aexpr).replace('    B\n', '    ' + bexpr + '\n')
        src = src.replace('SPAWN\n', spawn + dr + '\n')
        if a in ('refview', 'methodview'):
            final = 'len(m.p.name) > 0'
        else:
            final = 'len(m.p.tags)'
        src = src.replace('FINAL', final)
        head = (f'// Class 8: task A borrows a struct held by an `any` with {adesc} and waits ({w}) inside;\n'
                f'// task B then uses the same struct through the `any` with {bdesc}. '
                f'Task {"A" if order == "afirst" else "B"} is started first.\n'
                '// Expected: A sees what it borrowed (as if B came after it), or a clear run-time error; never a\n'
                '// mixed or wrong result, a crash or a read of freed memory. With 1 core and FOGU_CORES=4.\n')
        open(f'{d}/{name}.fg', 'w').write(head + src)
        # expected output: lines printed by B (readmethod prints count), A's result, final
        lines = []
        if a in ('refview', 'methodview'):
            if b == 'readmethod': lines.append('336')
            lines += [name_before, str(len(name_before)), 'true']
        else:
            if b == 'readmethod': lines.append('336')
            lines += [first, '8' if b == 'readmethod' else '50']
        open(f'{d}/{name}.out', 'w').write('\n'.join(lines) + '\n')
        open(f'{d}/{name}.expect', 'w').write('out\nerror\nnoerror stack overflow\nmemcheck\ncores 4 3\n')
waitgo = {'recv': '<-go', 'select': 'select {\n            case v = <-go:\n        }', 'timeout': '<-go'}
Ws = {
 'mutcall': ('replace_later(m.p, go, done)', 'a `&mut P` call that waits before it replaces the tags'),
 'writemethod': ('m.p.refill_later(go, done)', 'a changing method that waits before it replaces the tags'),
 'renamecall': ('rename_later(m.p, go, done)', 'a `&mut P` call that waits before it writes the name'),
}
wcases = [('mutcall', 'recv', 'readmethod'), ('mutcall', 'select', 'ref'), ('writemethod', 'recv', 'readmethod'),
          ('writemethod', 'select', 'ref'), ('writemethod', 'timeout', 'readmethod'), ('mutcall', 'timeout', 'ref'),
          ('renamecall', 'recv', 'methodview'), ('renamecall', 'select', 'refview'),
          ('writemethod', 'select', 'readmethod'), ('renamecall', 'timeout', 'methodview')]
n = len(cases) * 2
for wk, w, r in wcases:
    wexpr, wdesc = Ws[wk]
    rexpr, rdesc, steps, first = As[r]
    name = f'borrow_writerfirst_{wk}_{w}_{r}'
    src = common.replace('WAITGO', waitgo[w]).replace('    B\n', '    print("unused")\n').replace('WAIT', waits[w]).replace('    out <- A', '    out <- ' + rexpr).replace('    W\n', '    ' + wexpr + '\n')
    view = r in ('refview', 'methodview')
    if w == 'timeout':
        dr = '    fg task_w(m, go, done)\n    fg task_a(m, c, out)\n    go <- 1\n    <-done\n'
    else:
        dr = '    fg task_w(m, go, done)\n    fg task_a(m, c, out)\n' + ('' if view else '    c <- 1\n') + '    go <- 1\n    <-done\n'
        dr += '    c <- 1\n' if view else '    for i in 0..7 { c <- 1 }\n'
    src = src.replace('SPAWN\n', dr).replace('FINAL', 'len(m.p.name) > 0' if view else 'len(m.p.tags)')
    head = (f'// Class 8 (writer first): task W takes the struct held by an `any` with {wdesc};\n'
            f'// task A then borrows it with {rdesc} and waits ({w}) inside; W changes it while A waits.\n'
            '// Expected: A sees one state, before or after the change, never a mix; or a clear run-time\n'
            '// error. Never a crash or a read of freed memory. With 1 core and FOGU_CORES=4.\n')
    open(f'{d}/{name}.fg', 'w').write(head + src)
    if view:
        lines = [name_before, str(len(name_before)), 'true']
    else:
        lines = ['336', '50']
    open(f'{d}/{name}.out', 'w').write('\n'.join(lines) + '\n')
    open(f'{d}/{name}.expect', 'w').write('out\nerror\nnoerror stack overflow\nmemcheck\ncores 4 3\n')
    n += 1
print(n)
