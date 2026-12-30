#!/usr/bin/env python3
"""Small programs with tasks, against a model: every order in which their steps can happen.

Each program has 2 to 4 tasks, `main` among them, with a few operations on channels, task results, `select` and
`fogu:sync`. The model (`Model`) says what `docs/M4.md`, `docs/TASK_RESULTS.md` and `docs/STDLIB.md` promise about each
operation, goes through all the orders, and gives every outcome that is allowed: the lines printed in their order, the
error that ends the program (a deadlock is one), and the errors of tasks that nobody received. Then the real program
runs in memory and as an executable (-O0 and -O2), with FOGU_CORES 1, 2, 4 and 16, and each outcome has to be one of
those. With one core the set is smaller: a task goes on until it waits.

A program that always ends well runs with others in one process, many times. One that may end with an error, or with
tasks that still run, has a process for each run. A program that fails is reduced before it is shown.

usage: python3 scripts/states.py --fogu bin/fogu [--seed 1] [--count 120] [--jobs 4] [--show] [--self-test]
Exits with 1 if a program fails; repeat it with its seed and --count 1.
"""
import argparse, os, random, re, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from copy import deepcopy
from itertools import combinations

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CORES = (1, 2, 4, 16)
LEVELS = ("run", "-O0", "-O2")
MOST = 25000        # states of one program; a larger one is left out
ROUNDS = 40         # of each program in a batch, in one process
TIMES = 4           # processes for each program that has its own, for each level and number of cores
NAMES = "MABC"

# ---- programs ----
# {"chans": [(slots, "i" | "s")], "tasks": [task]}, where the first task is `main`. A task has "ops", "ret" (what it
# returns: none, int, good or fail, the last two with an error in their type), "mode" (statement, discard or keep: what
# is done with its handle), "to" (the task that gets the handle, or None: it stays in `main`) and "pinned" (it uses a
# global, so it does not leave the first core).
#
# ops: ("fg", t) ("send", c, n) ("recv", c) ("each", c) ("close", c) ("len", c) ("lock", m) ("unlock", m) ("held", m)
# ("try", m) ("add", g, n) ("done", g) ("wait", g) ("cancel", x) ("cancelled", x) ("sleep", x) ("until", x)
# ("with", m, fails) ("group", [t], fails) ("await", t) ("say",) ("spin", n) ("select", [case], other), with the cases ("send", c, n) ("recv", c) ("done", x)
# ("task", t), and other None, "default" or "timeout". The mode of a task that `sync.group` launches is "group".


def owner(p, t):
    return p["tasks"][t]["to"] or 0


def received(op):
    """The handles that an operation may receive."""
    if op[0] == "await":
        return [op[1]]
    return [c[1] for c in op[1] if c[0] == "task"] if op[0] == "select" else []


def launches(op):
    return [op[1]] if op[0] == "fg" else op[1] if op[0] == "group" else []


def valid(p):
    launched, used = [], []
    for me, task in enumerate(p["tasks"]):
        for op in task["ops"]:
            for t in launches(op):
                if me or (p["tasks"][t]["mode"] == "group") != (op[0] == "group") or t in launched or any(x["to"] == t and k not in launched for k, x in enumerate(p["tasks"])):
                    return False
                launched.append(t)
            for t in received(op):
                if t in used or owner(p, t) != me or (me == 0 and t not in launched):
                    return False
                used.append(t)
            if op[0] == "select":
                # not the same thing twice
                if not op[1] or len({("task" if c[0] == "task" else "x" if c[0] == "done" else "c", c[1]) for c in op[1]}) < len(op[1]):
                    return False
    for t, task in enumerate(p["tasks"][1:], 1):
        if (t in used or task["to"] is not None) and task["mode"] != "keep":
            return False
        # a function that is a value cannot keep a handle
        if task["mode"] == "group" and (task["ret"] not in ("none", "fail") or any(x["to"] == t for x in p["tasks"])):
            return False
        if task["mode"] == "statement" and task["ret"] in ("good", "fail"):
            return False
    return len(launched) == len(p["tasks"]) - 1


def generate(r):
    count = r.choice([1, 2, 2, 2, 3])
    everyone = list(range(count + 1))
    chans, parts = [], [[] for _ in everyone]
    values = iter(range(1, 100))
    tasks = [{"ops": [], "ret": r.choice(["none", "none", "int", "good", "fail", "fail"]), "mode": "statement", "to": None,
              "pinned": r.random() < 0.15} for _ in everyone]
    used = set()

    def channel():
        if len(chans) < 2 or r.random() < 0.3 and len(chans) < 3:
            chans.append((r.choice([0, 0, 1, 2]), r.choice("is")))
            return len(chans) - 1
        return r.randrange(len(chans))

    def result(t):
        """A handle that nobody receives yet."""
        if t in used:
            return None
        used.add(t)
        later = [k for k in everyone if k > t]
        if later and r.random() < 0.3:
            tasks[t]["to"] = r.choice(later)
        return tasks[t]["to"] or 0

    def pattern():
        kind = r.choice(["channel", "channel", "channel", "mutex", "group", "cancel", "result", "result", "select", "select"])
        a, b = r.sample(everyone, 2)
        if kind == "channel":
            c, n = channel(), r.choice([1, 1, 2])
            parts[a].append([("send", c, next(values)) for _ in range(n)] + [("close", c)] * (r.random() < 0.5))
            parts[b].append([("each", c)] if parts[a][-1][-1][0] == "close" else [("recv", c)] * n)
        elif kind == "mutex":
            for t in everyone if r.random() < 0.4 else (a, b):
                parts[t].append(r.choice([[("lock", 0), ("say",), ("unlock", 0)], [("lock", 0), ("unlock", 0)], [("try", 0)], [("held", 0)], [("with", 0, r.random() < 0.5)]]))
        elif kind == "group":
            some = [t for t in everyone[1:] if r.random() < 0.8] or [1]
            parts[0].insert(0, [("add", 0, len(some))])
            for t in some:
                parts[t].append([("done", 0)])
            for t in {0, a} if r.random() < 0.3 else {0}:
                parts[t].append([("wait", 0)])
        elif kind == "cancel":
            parts[a].append([("cancel", 0)])
            parts[b].append([r.choice([("until", 0), ("cancelled", 0), ("sleep", 0), ("select", [("done", 0)], r.choice([None, "default"]))])])
        elif kind == "result":
            t = r.choice(everyone[1:])
            me = result(t)
            if me is not None:
                parts[me].append([("await", t)])
        else:
            cases = []
            for _ in range(r.choice([1, 2, 2, 3])):
                what = r.choice(["recv", "recv", "send", "task", "done"])
                other = r.choice([t for t in everyone if t != a])
                if what == "recv":
                    c = channel()
                    cases.append(("recv", c))
                    parts[other].append([("send", c, next(values))])
                elif what == "send":
                    c = channel()
                    cases.append(("send", c, next(values)))
                    parts[other].append([("recv", c)])
                elif what == "done":
                    cases.append(("done", 0))
                    parts[other].append([("cancel", 0)])
                else:
                    free = [t for t in everyone[1:] if t not in used and t < a or a == 0 and t not in used]
                    if free:
                        t = r.choice(free)
                        used.add(t)
                        tasks[t]["to"] = a or None
                        cases.append(("task", t))
            if cases:
                parts[a].append([("select", cases, r.choice([None, None, "default", "timeout"]))])

    for _ in range(r.choice([1, 2, 2, 3])):
        pattern()
    grouped = []
    if r.random() < 0.3:
        grouped = [t for t in everyone[1:] if t not in used and not any(x["to"] == t for x in tasks) and r.random() < 0.8]
        for t in grouped:
            tasks[t]["ret"] = r.choice(["none", "fail", "fail"])
        if grouped:
            parts[0].append([("group", grouped, r.random() < 0.2)])
            # someone looks at what it cancels
            parts[r.choice(everyone)].append([r.choice([("cancelled", 0), ("sleep", 0), ("until", 0)])])
    for t in everyone[1:]:
        if t in grouped:
            tasks[t]["mode"] = "group"
            continue
        # a handle that nobody receives
        if t not in used and r.random() < 0.6:
            tasks[t]["mode"] = r.choice(["keep", "keep", "discard"])
        elif t in used:
            tasks[t]["mode"] = "keep"
        elif tasks[t]["ret"] in ("good", "fail"):
            tasks[t]["mode"] = "discard"
    for t, own in enumerate(parts):
        # what comes from two patterns is mixed, each in its order
        ops = tasks[t]["ops"]
        while any(own):
            ops.append(r.choice([part for part in own if part]).pop(0))
    # something that no pattern has: often an error, or a deadlock
    if r.random() < 0.35:
        ops = tasks[r.choice(everyone)]["ops"]
        kind = r.random()
        if kind < 0.4 and ops:
            ops.pop(r.randrange(len(ops)))
        elif kind < 0.6 and len(ops) > 1:
            r.shuffle(ops)
        else:
            c = channel()
            ops.insert(r.randint(0, len(ops)), r.choice([("close", c), ("recv", c), ("send", c, next(values)), ("len", c), ("unlock", 0), ("done", 0), ("lock", 0)]))
    if any(len(task["ops"]) > 5 for task in tasks):
        return None
    ops = tasks[0]["ops"]
    at = 0
    for t in (t for t in everyone[1:] if t not in grouped):
        # most tasks start before `main` does anything else
        at = r.randint(at, len(ops)) if r.random() < 0.3 else at
        while at < len(ops) and ops[at][0] == "add":
            at += 1
        ops.insert(at, ("fg", t))
        at += 1
    for task in tasks:
        for at in range(len(task["ops"]), -1, -1):
            if r.random() < 0.3:
                task["ops"].insert(at, ("spin", r.choice([1, 2, 5, 20])))
    p = {"chans": chans, "tasks": tasks}
    return p if valid(p) else None


# ---- the text of a program ----

PRELUDE = '''import * as sync from "fogu:sync"
import * as cli from "fogu:cli"
let pins = 0
fn spin(n: int): int { let x = n  for i in 0..n { x = (x * 1103515245 + 12345) % 2147483648 }  return x }
'''
# ways to break a program on purpose, for --self-test
BREAK = set()


def value(p, c, n):
    return f'"v" + str({n})' if p["chans"][c][1] == "s" else str(n)


def objects(p, t):
    """What a task uses, with the type and how it is made."""
    found = {}

    def add(name, kind, made):
        found[name] = (kind, made)
    for op in p["tasks"][t]["ops"]:
        for o in op[1] if op[0] == "select" else [op]:
            if o[0] in ("send", "recv", "each", "close", "len"):
                slots, kind = p["chans"][o[1]]
                kind = "String" if kind == "s" else "int"
                add(f"c{o[1]}", f"chan<{kind}>", f"chan<{kind}>({slots or ''})")
            elif o[0] in ("lock", "unlock", "held", "try", "with"):
                add(f"m{o[1]}", "sync.Mutex", "sync.Mutex()")
            elif o[0] in ("add", "wait") or o[0] == "done" and op[0] != "select":
                add(f"g{o[1]}", "sync.WaitGroup", "sync.WaitGroup()")
            elif o[0] in ("cancel", "cancelled", "sleep", "until", "done"):
                add(f"x{o[1]}", "sync.Cancel", "sync.Cancel()")
            elif o[0] == "group":
                add("x0", "sync.Cancel", "sync.Cancel()")
    return dict(sorted(found.items()))


TYPES = {"none": "", "int": "int", "good": "(int, error)", "fail": "(int, error)"}


def text(p, i=None):
    """The functions of the program `p<i>`, which gets the number of the round; or, without a number, all of it."""
    batch = i is not None
    out = []

    def says(tag, *what):
        first = f'"p{i}", r, ' if batch else ""
        return f"print({first}{', '.join([chr(34) + tag + chr(34), *what])})"

    def failure(t):
        return f"error(`p{i} ${{r}} {NAMES[t]}`)" if batch else f'error("{NAMES[t]}")'

    def body(t):
        task = p["tasks"][t]
        lines = []
        for at, op in enumerate(task["ops"]):
            kind, tag = op[0], f"{NAMES[t]}{at}"
            c = f"c{op[1]}" if len(op) > 1 and isinstance(op[1], int) else ""
            on = c[1:]
            if kind == "fg":
                k = op[1]
                child = p["tasks"][k]
                given = [f"t{h}" for h, x in enumerate(p["tasks"]) if x["to"] == k]
                call = f"fg p{i if batch else ''}{NAMES[k].lower()}({', '.join((['r', 'fin'] if batch else []) + list(objects(p, k)) + given)})"
                lines.append({"statement": call, "discard": f"const _ = {call}", "keep": f"const t{k} = {call}"}[child["mode"]])
            elif kind == "send":
                lines.append(f"{c} <- {value(p, op[1], op[2] + ('value' in BREAK))}")
            elif kind == "recv":
                lines += [f"const v{at} = <-{c}", says(tag, f"v{at}")]
            elif kind == "each":
                lines += [f"for v in {c} {{ {says(tag, 'v')} }}", says(tag, '"end"')]
            elif kind == "close":
                lines += [f"close({c})"] * ("close" not in BREAK)
            elif kind == "len":
                lines += [f"const v{at} = len({c})", says(tag, f"v{at}")]
            elif kind in ("lock", "unlock"):
                lines += [f"m{on}.{kind}()"] * ("lock" not in BREAK)
            elif kind == "held":
                lines += [f"const v{at} = m{on}.locked", says(tag, f"v{at}")]
            elif kind == "try":
                lines += [f"const v{at} = m{on}.tryLock()", says(tag, f"v{at}"), f"if v{at} {{ m{on}.unlock() }}"]
            elif kind == "add":
                lines.append(f"g{on}.add({op[2]})")
            elif kind in ("done", "wait"):
                lines.append(f"g{on}.{kind}()")
            elif kind == "cancel":
                lines.append(f"x{on}.cancel()")
            elif kind == "cancelled":
                lines += [f"const v{at} = x{on}.cancelled", says(tag, f"v{at}")]
            elif kind == "sleep":
                lines += [f"const v{at} = x{on}.sleep(1)", says(tag, f"v{at}")]
            elif kind == "until":
                lines.append(f"x{on}.wait()")
            elif kind == "say":
                lines.append(says(tag))
            elif kind == "with":
                ends = 'error("wrong")' if op[2] else "nil"
                lines += [f"const e{at} = m{on}.with(() => {{ {says(tag, chr(34) + 'in' + chr(34))}  return {ends} }})", says(tag, f"e{at}")]
            elif kind == "group":
                lines.append(f"const e{at} = sync.group(x0, (g) => {{")
                for k in op[1]:
                    given = ", ".join((["r", "fin"] if batch else []) + list(objects(p, k)))
                    lines.append(f"    g.run(() => p{i if batch else ''}{NAMES[k].lower()}({given}))")
                lines += [f"    return {failure(t) if op[2] else 'nil'}", "})", says(tag, f"e{at}")]
            elif kind == "spin":
                amount = f"(r + {at + 3 * t}) * {op[1]} % 23 * 30" if batch else str(op[1] * 30)
                lines.append(f'if spin({amount}) == -1 {{ print("never") }}')
            elif kind == "await":
                ret = p["tasks"][op[1]]["ret"]
                if ret == "none":
                    lines.append(f"<-t{op[1]}")
                elif ret == "int":
                    lines += [f"const v{at} = <-t{op[1]}", says(tag, f"v{at}")]
                else:
                    lines += [f"const v{at}, e{at} = <-t{op[1]}", f"if e{at} != nil {{ {says(tag, f'e{at}')} }} else {{ {says(tag, f'v{at}')} }}"]
            elif kind == "select":
                lines.append("select {")
                for k, case in enumerate(op[1]):
                    name = f'"case{k}"'
                    if case[0] == "recv":
                        lines.append(f"    case v = <-c{case[1]}: {says(tag, name, 'v')}")
                    elif case[0] == "send":
                        lines.append(f"    case c{case[1]} <- {value(p, case[1], case[2])}: {says(tag, name)}")
                    elif case[0] == "done":
                        lines.append(f"    case <-x{case[1]}.done: {says(tag, name)}")
                    elif p["tasks"][case[1]]["ret"] == "none":
                        lines.append(f"    case <-t{case[1]}: {says(tag, name)}")
                    elif p["tasks"][case[1]]["ret"] == "int":
                        lines.append(f"    case v = <-t{case[1]}: {says(tag, name, 'v')}")
                    else:
                        lines.append(f"    case v, e = <-t{case[1]}: {{ if e != nil {{ {says(tag, name, 'e')} }} else {{ {says(tag, name, 'v')} }} }}")
                if op[2] == "default":
                    lines.append(f"    default: {says(tag, chr(34) + 'default' + chr(34))}")
                elif op[2] == "timeout":
                    lines.append(f"    case <-timeout(1ms): {says(tag, chr(34) + 'time' + chr(34))}")
                lines.append("}")
        # the compiler refuses a handle that is never used and that may have an error
        have = [h for h, x in enumerate(p["tasks"]) if h and x["mode"] == "keep" and owner(p, h) == t]
        lost = [h for h in have if not any(h in received(op) for op in task["ops"])]
        if lost:
            lines.append("const never = false")
        for h in lost:
            two = p["tasks"][h]["ret"] in ("good", "fail")
            lines.append(f"if never {{ {f'const _, e = <-t{h}  print(e)' if two else f'<-t{h}' if p['tasks'][h]['ret'] == 'none' else f'print(<-t{h})'} }}")
        if batch:
            lines.append("fin.done()")
        return lines

    for t in range(len(p["tasks"]) - 1, -1, -1):
        task = p["tasks"][t]
        lines = body(t)
        if t == 0:
            made = {}
            for k in range(len(p["tasks"])):
                made.update(objects(p, k))
            lines = [f"const {name} = {how}" for name, (_, how) in sorted(made.items())] + lines
            out.append(f"fn p{i}(r: int, fin: sync.WaitGroup) {{" if batch else "fn main() {")
        else:
            if task["pinned"]:
                lines.insert(0, "pins += 1")
            lines += [f"return {failure(t) if task['ret'] == 'fail' else 'nil'}"] if task["mode"] == "group" else {"none": [], "int": [f"return {100 + t}"], "good": [f"return {100 + t}, nil"], "fail": [f"return nil, {failure(t)}"]}[task["ret"]]
            takes = ["r: int", "fin: sync.WaitGroup"] if batch else []
            takes += [f"{name}: {kind}" for name, (kind, _) in objects(p, t).items()]
            takes += [f"t{h}: task{'<' + TYPES[x['ret']] + '>' if TYPES[x['ret']] else ''}" for h, x in enumerate(p["tasks"]) if x["to"] == t]
            ret = "error" if task["mode"] == "group" else TYPES[task["ret"]]
            out.append(f"fn p{i if batch else ''}{NAMES[t].lower()}({', '.join(takes)}){': ' + ret if ret else ''} {{")
        out += ["    " + line for line in lines] + ["}"]
    return "\n".join(out) + "\n"


def alone(p):
    """The program with a real `main`."""
    made = text(p)
    head = PRELUDE.splitlines()
    needs = ["sync.", None, "pins", "spin("]
    return "\n".join([line for line, need in zip(head, needs) if need and need in made] + [made])


def together(programs):
    """A file with many: with no argument, all of them ROUNDS times; with `p3 7`, only that one, in its round 7."""
    rounds = "\n".join([
        "    for r in 0..rounds {", f"        fin.add({sum(len(p['tasks']) for p in programs.values())})",
        *(f"        p{i}(r, fin)" for i in programs), "        fin.wait()", "    }",
        # after `fin.done()` a task still has to return, and its error to be written
        "    select { case <-timeout(200ms): {} }"])
    return "\n".join([
        PRELUDE, *(text(p, i) for i, p in programs.items()),
        "fn all(rounds: int, fin: sync.WaitGroup) {", rounds, "}",
        "fn main() {", "    const which = cli.args()", "    const fin = sync.WaitGroup()", "    const r = int(which[1])",
        '    if which[0] == "all" { all(r, fin) }',
        *(f'    if which[0] == "p{i}" {{ fin.add({len(p["tasks"])})  p{i}(r, fin) }}' for i, p in programs.items()), "}", ""])


# ---- the model ----

NEW, READY, WAITS, LEFT, ENDED = range(5)
FREE, ABANDONED = -1, -2    # nobody has the handle, and nobody will: with FREE its error is not told
DEADLOCK = "deadlock: all tasks are blocked waiting on channels or tasks"
CLOSED = "send on a closed channel"


class TooLarge(Exception):
    pass


class Model:
    """Goes through all the states of a program. With `ends`, the program ends with `main`, as they do; without it,
    `main` is a function as the others, and the outcome is there when all of them have ended.

    A state is (tasks, channels, mutexes, groups, handles, lines, errors, current). A task is (state, next operation,
    line that it has to print, or an error that ends the program). A channel is (closed, values, who waits to receive,
    who waits to send), with the task, the case and the value of each one. A `Cancel` is a channel too, closed when it
    is cancelled, and the second mutex: was it asked? A handle is (owner, ended)."""

    def __init__(self, p, ends, one_core, broken=None):
        self.p, self.ends, self.one, self.broken = p, ends, one_core, broken
        self.code, self.tags = [], []
        for t, task in enumerate(p["tasks"]):
            code = [(op, f"{NAMES[t]}{at}") for at, op in enumerate(task["ops"]) if op[0] != "spin"]
            # the `unlock` after a `tryLock` that was `true`
            code = [(step, tag) for op, tag in code for step in self.parts(op, tag)]
            if task["mode"] == "group":
                code += [(step, "") for step in self.failure(task["ret"] == "fail", NAMES[t]) + [("done", 1)]]
            self.code.append([op for op, _ in code])
            self.tags.append([tag for _, tag in code])
        # after the channels, the `Cancel`, and what the tasks of `sync.group` failed with
        self.slots = [slots for slots, _ in p["chans"]] + [0, 0]
        self.cancel = len(p["chans"])
        self.found = set()
        self.states = 0

    def failure(self, fails, name):
        """In `sync.group`: it is kept, and then the others are asked to stop."""
        return [("fails", name), ("ask",), ("cancel", 0)] if fails else []

    def parts(self, op, tag):
        """The steps of an operation that has more than one."""
        if op[0] == "try":
            return [op, ("unlock", op[1])]
        if op[0] == "cancel":
            return [("ask",), op]
        if op[0] == "with":
            return [("lock", op[1]), ("says", f"{tag} in"), ("unlock", op[1]), ("says", f"{tag} {'error: wrong' if op[2] else 'nil'}")]
        if op[0] == "group":
            starts = [step for t in op[1] for step in (("add", 1, 1), ("fg", t))]
            return [*starts, *self.failure(op[2], "M"), ("wait", 1), ("failures",)]
        return [op]

    def outcomes(self):
        n = len(self.p["tasks"])
        tasks = ((READY, 0, None),) + ((NEW, 0, None),) * (n - 1)
        first = (tasks, ((False, (), (), ()),) * len(self.slots), ((False, ()),) * 2, ((0, ()),) * 2, ((FREE, False),) * n, (), (), 0 if self.one else -1)
        seen, todo = {first}, [first]
        while todo:
            for s in self.next(todo.pop()):
                if s not in seen:
                    seen.add(s)
                    todo.append(s)
            if len(seen) > MOST:
                raise TooLarge
        self.states = len(seen)
        return self.found

    def end(self, how, s, errors=()):
        if self.broken == "error" and how == "ok":
            errors = ()
        self.found.add((how, s[5], tuple(sorted(errors))))

    def fatal(self, how, s, t):
        """A mistake that ends the program. On one core nothing else runs; on several, the others go on until it ends."""
        if self.one:
            self.stop(how, s, t)
            return []
        tasks = list(s[0])
        tasks[t] = (READY, tasks[t][1], (how,))
        return [(tuple(tasks),) + s[1:]]

    def stop(self, how, s, t=None):
        """An error ends the program: the errors that nobody received yet are told too."""
        if self.broken == "deadlock" and how == DEADLOCK:
            how = "ok"
        waiting = [NAMES[t] for t, (own, ended) in enumerate(s[4]) if own >= 0 and ended and self.p["tasks"][t]["ret"] == "fail"]
        # one that arrived, and that who received it did not print yet, may be told or not
        arrived = [task[2][-1] for t, task in enumerate(s[0]) if isinstance(task[2], str) and " error: " in task[2] and self.code[t][task[1] - 1][0] in ("await", "select")]
        # another core may be ending it too, and both say why
        others = [task[2][0] for k, task in enumerate(s[0]) if isinstance(task[2], tuple) and k != t]
        for n in range(len(others) + 1):
            for more in combinations(others, n):
                said = how if how == "ok" else " + ".join(sorted("error: " + x for x in (how, *more)))
                for k in range(len(arrived) + 1):
                    self.end(said, s, [*s[6], *waiting, *arrived[:k]])

    def next(self, s):
        tasks, current = s[0], s[7]
        ready = [t for t, task in enumerate(tasks) if task[0] in (READY, LEFT)]
        if self.one and current >= 0:
            if current in ready:
                return self.step(s, current)
            s = s[:7] + (-1,)
        after = []
        for t in ready:
            after += self.step(s[:7] + (t if self.one else -1,), t)
        timers = [t for t, task in enumerate(tasks) if task[0] == WAITS and self.timed(t, task[1])]
        for t in timers:
            new = [list(x) for x in s[:5]]
            self.wake(new, t, "time", None)
            after.append(tuple(map(tuple, new)) + s[5:])
        if not ready and not timers:
            if not self.ends and all(task[0] == ENDED for task in tasks):
                self.end("ok", s, s[6])
            else:
                self.stop(DEADLOCK, s)
        return after

    def timed(self, t, at):
        op = self.code[t][at]
        return op[0] == "sleep" or op[0] == "select" and op[2] == "timeout"

    def result(self, t):
        ret = self.p["tasks"][t]["ret"]
        return {"none": None, "int": str(100 + t), "good": str(100 + t), "fail": "error: " + NAMES[t]}[ret]

    def after(self, t, case, v):
        """The task after its operation, which got this value: where it is, and what it prints."""
        at = self.pc
        op, tag = self.code[t][at], self.tags[t][at]
        kind = op[0]
        if kind == "each":
            return (READY, at, f"{tag} {v}") if v is not None else (READY, at + 1, f"{tag} end")
        line = None
        if kind == "recv":
            line = f"{tag} {'nil' if v is None else v}"
        elif kind == "await" and v is not None:
            line = f"{tag} {v}"
        elif kind == "sleep":
            line = f"{tag} {'true' if case == 'time' else 'false'}"
        elif kind == "select":
            line = f"{tag} {case}"
            if isinstance(case, int):
                line = f"{tag} case{case}"
                what = op[1][case][0]
                if what == "recv":
                    line += f" {'nil' if v is None else v}"
                elif what == "task" and v is not None:
                    line += f" {v}"
        return (READY, at + 1, line)

    def wake(self, new, t, case, v, fails=False):
        """What the task waited for happened. It leaves all the queues."""
        self.pc = new[0][t][1]
        new[0][t] = (READY, self.pc, (CLOSED,)) if fails else self.after(t, case, v)
        op = self.code[t][self.pc]
        for k, (closed, values, takes, sends) in enumerate(new[1]):
            new[1][k] = (closed, values, tuple(w for w in takes if w[0] != t), tuple(w for w in sends if w[0] != t))
        for h in received(op):
            if op[0] == "await" or case != "time" and not fails and op[1][case] == ("task", h):
                new[4][h] = (FREE, True)

    def cases(self, op):
        """What an operation waits for, as the cases of a `select`."""
        kind = op[0]
        if kind == "select":
            return [("recv", self.cancel) if c[0] == "done" else c for c in op[1]]
        if kind in ("sleep", "until"):
            return [("recv", self.cancel)]
        return [("task", op[1]) if kind == "await" else ("recv", op[1]) if kind == "each" else op]

    def try_case(self, s, t, k, case):
        """The states after this case went ahead: one for each task that it may meet. None if it is not ready."""
        def new():
            return [list(x) for x in s[:5]]
        kind, c = case[0], case[1]
        if kind == "task":
            own, ended = s[4][c]
            if not ended:
                return []
            n = new()
            n[4][c] = (FREE, True)
            n[0][t] = self.after(t, k, self.result(c))
            return [n]
        closed, values, takes, sends = s[1][c]
        all_ = []
        if kind == "send":
            v = self.value(c, case[2])
            for who, other, _ in takes:
                n = new()
                n[1][c] = (closed, values, tuple(w for w in takes if w[0] != who), sends)
                self.wake(n, who, other, v)
                self.pc = s[0][t][1]
                n[0][t] = self.after(t, k, None)
                all_.append(n)
            if not takes and len(values) < self.slots[c]:
                n = new()
                n[1][c] = (closed, values + (v,), takes, sends)
                n[0][t] = self.after(t, k, None)
                all_.append(n)
            return all_
        for who, other, theirs in sends:
            n = new()
            got, left = (values[0], values[1:] + (theirs,)) if values else (theirs, ())
            n[1][c] = (closed, left, takes, tuple(w for w in sends if w[0] != who))
            self.wake(n, who, other, None)
            self.pc = s[0][t][1]
            n[0][t] = self.after(t, k, got)
            all_.append(n)
        if not sends and (values or closed):
            n = new()
            got = values[0] if values else None
            n[1][c] = (closed, values[1:], takes, sends)
            n[0][t] = self.after(t, k, got)
            all_.append(n)
        return all_

    def value(self, c, n):
        return f"v{n}" if self.p["chans"][c][1] == "s" else str(n)

    def step(self, s, t):
        """The states after the next step of a task, which can go on."""
        tasks, chans, mutexes, groups, handles, lines, errors, current = s
        state, at, line = tasks[t]
        new = [list(x) for x in s[:5]]

        def done(n=None, lines=lines, errors=errors, current=current):
            return [tuple(map(tuple, n or new)) + (lines, errors, current)]
        if isinstance(line, tuple):
            self.stop(line[0], s, t)
            return []
        if line is not None:
            new[0][t] = (state, at, None)
            return done(lines=lines + (line,))
        if state == LEFT:
            if t == 0 and self.ends:
                self.end("ok", s, errors)
                return []
            new[0][t] = (ENDED, at, None)
            own = handles[t][0]
            new[4][t] = (own, True)
            if own == ABANDONED and self.p["tasks"][t]["ret"] == "fail":
                errors = tuple(sorted((*errors, NAMES[t])))
            elif own >= 0 and tasks[own][0] == WAITS:
                op = self.code[own][tasks[own][1]]
                if t in received(op):
                    k = 0 if op[0] == "await" else op[1].index(("task", t))
                    self.wake(new, own, k, self.result(t))
            return done(errors=errors)
        if at == len(self.code[t]):
            # its variables end: the handles that it still has
            for h, (own, ended) in enumerate(handles):
                if own == t:
                    new[4][h] = (ABANDONED, ended)
                    if ended and self.p["tasks"][h]["ret"] == "fail":
                        errors = tuple(sorted((*errors, NAMES[h])))
            new[0][t] = (LEFT, at, None)
            return done(errors=errors)

        op, tag = self.code[t][at], self.tags[t][at]
        kind = op[0]
        self.pc = at
        new[0][t] = (READY, at + 1, None)
        if kind == "fg":
            k = op[1]
            new[0][k] = (READY, 0, None)
            new[4][k] = (t if self.p["tasks"][k]["mode"] == "keep" else FREE, False)
            for h, x in enumerate(self.p["tasks"]):
                if x["to"] == k:
                    new[4][h] = (k, handles[h][1])
            return done(current=k if self.one else -1)
        if kind == "say":
            new[0][t] = (READY, at + 1, tag)
        elif kind == "says":
            new[0][t] = (READY, at + 1, op[1])
        elif kind == "fails":
            closed, values, *queues = chans[self.cancel + 1]
            new[1][self.cancel + 1] = (closed, values + (op[1],), *queues)
        elif kind == "failures":
            all_ = chans[self.cancel + 1][1]
            if self.broken == "group":
                all_ = all_[:1]
            new[0][t] = (READY, at + 1, f"{tag} error: {'; '.join(all_)}" if all_ else f"{tag} nil")
        elif kind == "len":
            new[0][t] = (READY, at + 1, f"{tag} {len(chans[op[1]][1])}")
        elif kind == "cancelled":
            new[0][t] = (READY, at + 1, f"{tag} {str(mutexes[1][0]).lower()}")
        elif kind == "ask":
            # `cancelled` is true a moment before `done` is closed: no document says that they are one step
            new[2][1] = (True, ())
            new[0][t] = (READY, at + (2 if mutexes[1][0] else 1), None)
        elif kind in ("close", "cancel"):
            c = self.cancel if kind == "cancel" else op[1]
            closed, values, takes, sends = chans[c]
            new[1][c] = (True, values, (), ())
            if self.broken != "close":
                for who, k, _ in takes:
                    self.wake(new, who, k, None)
            for who, k, _ in sends:
                self.wake(new, who, k, None, fails=True)
        elif kind == "held":
            new[0][t] = (READY, at + 1, f"{tag} {str(mutexes[op[1]][0]).lower()}")
        elif kind == "lock":
            held, queue = mutexes[op[1]]
            new[2][op[1]] = (True, queue + (t,) if held else queue)
            if held:
                new[0][t] = (WAITS, at, None)
        elif kind == "try":
            held, queue = mutexes[op[1]]
            if self.broken == "try":
                held = False
            new[2][op[1]] = (True, queue)
            new[0][t] = (READY, at + 2, f"{tag} false") if held else (READY, at + 1, f"{tag} true")
        elif kind == "unlock":
            held, queue = mutexes[op[1]]
            if not held:
                return self.fatal("unlock of a mutex that is not locked", s, t)
            # it goes to the first one that waits
            new[2][op[1]] = (bool(queue), queue[1:])
            for who in queue[:1]:
                new[0][who] = (READY, tasks[who][1] + 1, None)
        elif kind in ("add", "done"):
            n, queue = groups[op[1]]
            n += op[2] if kind == "add" else -1
            if n < 0:
                return self.fatal("WaitGroup.done() called more times than add()", s, t)
            new[3][op[1]] = (n, queue if n else ())
            for who in queue if n == 0 else ():
                new[0][who] = (READY, tasks[who][1] + 1, None)
        elif kind == "wait":
            n, queue = groups[op[1]]
            if n:
                new[3][op[1]] = (n, queue + (t,))
                new[0][t] = (WAITS, at, None)
        else:
            return self.choose(s, t, op, new, done)
        return done()

    def choose(self, s, t, op, new, done):
        cases = self.cases(op)
        if any(c[0] == "send" and s[1][c[1]][0] for c in cases):
            return self.fatal(CLOSED, s, t)
        ready = []
        for k, case in enumerate(cases):
            ready += self.try_case(s, t, k, case)
            self.pc = s[0][t][1]
        if ready:
            return [x for n in ready for x in done(n)]
        if op[0] == "select" and op[2] == "default":
            new[0][t] = self.after(t, "default", None)
            # it may give a turn to the others
            return done() + (done(current=-1) if self.one else [])
        new[0][t] = (WAITS, self.pc, None)
        for k, case in enumerate(cases):
            if case[0] == "task":
                continue
            closed, values, takes, sends = new[1][case[1]]
            if case[0] == "send":
                sends += ((t, k, self.value(case[1], case[2])),)
            else:
                takes += ((t, k, None),)
            new[1][case[1]] = (closed, values, takes, sends)
        return done()


def allowed(p, ends, cores, broken=None):
    return Model(p, ends, cores == 1, broken).outcomes()


# ---- running ----

def outcome(code, out, err):
    """What the model says of a program, from what the real one did."""
    fatal, errors = [], []
    for line in err.splitlines():
        told = re.fullmatch(r"error in task '\w+', launched at \S+: (?:p\d+ \d+ )?(\w)", line)
        if told:
            errors.append(told[1])
        elif not line.startswith("fogu: the task launched at "):
            fatal.append(line)
    lines = tuple(re.sub(r"p\d+ \d+ ", "", line) for line in out.splitlines())
    how = "ok" if code == 0 and not fatal else " + ".join(sorted(fatal)) if code == 1 and fatal else f"exit {code}: {fatal}"
    return how, lines, tuple(sorted(errors))


def show(o):
    how, lines, errors = o
    return f"{how}; prints [{', '.join(lines)}]" + (f"; errors of tasks: {', '.join(errors)}" if errors else "")


class Failure(Exception):
    pass


class Runner:
    def __init__(self, fogu, folder):
        self.fogu, self.folder, self.runs = fogu, folder, 0

    def file(self, name, source):
        path = os.path.join(self.folder, name + ".fg")
        with open(path, "w") as f:
            f.write(source)
        return path

    def command(self, path, level):
        """In memory, or the executable, which is made here."""
        if level == "run":
            return [self.fogu, "run", path]
        exe = path[:-3] + level
        if not os.path.exists(exe):
            p = subprocess.run([self.fogu, "build", level, path, "-o", exe], capture_output=True, text=True)
            if p.returncode != 0:
                raise Failure(f"{open(path).read()}\ndoes not compile:\n{p.stderr}")
        return [exe]

    def run(self, command, cores):
        self.runs += 1
        env = {**os.environ, "FOGU_CORES": str(cores)}
        try:
            p = subprocess.run(command, capture_output=True, text=True, timeout=30, env=env)
            return p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired as e:
            return "hangs", (e.stdout or b"").decode(), (e.stderr or b"").decode()

    def batch(self, programs, path, level, cores, rounds):
        """The outcomes of each program, for each round."""
        code, out, err = self.run([*self.command(path, level), "all", str(rounds)], cores)
        lines, errors, rest = {}, {}, []
        for line in out.splitlines():
            m = re.match(r"p(\d+) (\d+) ", line)
            lines.setdefault((int(m[1]), int(m[2])), []).append(line) if m else rest.append(line)
        for line in err.splitlines():
            m = re.search(r": p(\d+) (\d+) \w$", line)
            errors.setdefault((int(m[1]), int(m[2])), []).append(line) if m else rest.append(line)
        rest = [line for line in rest if not line.startswith("fogu: the task launched at ")]
        ended = code == 0 and not rest
        # a batch that stops leaves rounds that did not begin
        last = max([r for _, r in lines] + [0]) if not ended else rounds - 1
        found = {}
        for i in programs:
            all_ = [outcome(0, "\n".join(lines.get((i, r), [])), "\n".join(errors.get((i, r), []))) for r in range(last + 1)]
            found[i] = Counter(all_)
        return found, "" if ended else f"exit {code}: {rest[:3]}"

    def fails(self, p, own, level, cores, broken=None, tries=1):
        """An outcome that is not allowed, and those that are; or None."""
        try:
            may = allowed(p, own, cores, broken)
            if not own and any(how != "ok" for how, _, _ in may):
                return None
        except TooLarge:
            return None
        self.made = getattr(self, "made", 0) + 1
        path = self.file(f"small{self.made}", together({0: p}))
        for k in range(tries * (10 if own else 1)):
            if own:
                got = {outcome(*self.run([*self.command(path, level), "p0", str(k)], cores)): 1}
                problem = ""
            else:
                found, problem = self.batch({0: p}, path, level, cores, 100)
                got = found[0]
            for o in got:
                if o not in may:
                    return (problem or o[0], *o[1:]), may
            if problem:
                return (problem, (), ()), may
        return None

    def reduce(self, p, own, level, cores, broken=None):
        """The smallest program that still fails, without one task, operation or case after another."""
        best = self.fails(p, own, level, cores, broken, 5)
        if best is None:
            return p, None
        smaller = True
        while smaller:
            smaller = False
            for q in parts(p):
                if valid(q):
                    f = self.fails(q, own, level, cores, broken, 3)
                    if f:
                        p, best, smaller = q, f, True
                        break
        return p, best


def parts(p):
    """The programs with one thing less, the largest first."""
    for t in range(len(p["tasks"]) - 1, 0, -1):
        q = deepcopy(p)
        del q["tasks"][t]
        for task in q["tasks"]:
            ops = []
            for op in task["ops"]:
                if op[0] == "group":
                    op = ("group", [k - (k > t) for k in op[1] if k != t], op[2])
                elif op[0] in ("fg", "await"):
                    if op[1] == t:
                        continue
                    op = (op[0], op[1] - (op[1] > t))
                elif op[0] == "select":
                    cases = [(c[0], c[1] - (c[1] > t)) if c[0] == "task" else c for c in op[1] if c != ("task", t)]
                    op = ("select", cases, op[2])
                ops.append(op)
            task["ops"] = [op for op in ops if op[0] != "select" or op[1]]
            task["to"] = None if task["to"] == t else task["to"] and task["to"] - (task["to"] > t)
        yield q
    for t, task in enumerate(p["tasks"]):
        for at, op in enumerate(task["ops"]):
            if op[0] != "fg":
                q = deepcopy(p)
                del q["tasks"][t]["ops"][at]
                yield q
            if op[0] in ("group", "with") and op[2]:
                q = deepcopy(p)
                q["tasks"][t]["ops"][at] = (*op[:2], False)
                yield q
            if op[0] == "select":
                for k in range(len(op[1])):
                    q = deepcopy(p)
                    q["tasks"][t]["ops"][at] = ("select", op[1][:k] + op[1][k + 1:], op[2])
                    yield q
        for name, plain in (("ret", "none"), ("pinned", False), ("to", None)):
            if t and task[name] != plain:
                q = deepcopy(p)
                q["tasks"][t][name] = plain
                yield q


# ---- the whole ----

def make(seed):
    """The program of a seed, with a process of its own or not, and what is allowed with one core and with several."""
    r = random.Random(seed)
    # the others may end with an error
    wants = r.random() < 0.65
    while True:
        p = generate(r)
        if p is None:
            continue
        try:
            safe = all(how == "ok" for how, _, _ in allowed(p, False, 4))
            if safe != wants:
                continue
            own = not safe or r.random() < 0.2
            sets = {cores: allowed(p, own, cores) for cores in (1, 4)}
            # most have to depend on the order, and all of them to show something
            if any(lines for _, lines, _ in sets[4]) and (len(sets[4]) > 1 or r.random() < 0.1):
                return p, own, sets
        except TooLarge:
            continue


def check(a, folder, broken=None, stop=False):
    """Runs everything, and gives the failures: (seed, program, own, level, cores, outcome)."""
    runner = Runner(a.fogu, folder)
    seeds = range(a.seed, a.seed + a.count)
    failures, tally = [], Counter()
    seen, may = {}, {}
    with ThreadPoolExecutor(a.jobs) as pool:
        def attempt(jobs, one):
            for bad in pool.map(one, jobs):
                failures.extend(bad)
                if stop and failures:
                    break

        programs, own = {}, {}
        with ProcessPoolExecutor(a.jobs) as makers:
            made = list(makers.map(make, seeds, chunksize=4))
        for seed, (p, alone_, sets) in zip(seeds, made):
            if broken:
                sets = {cores: allowed(p, alone_, cores, broken) for cores in sets}
            (own if alone_ else programs)[seed] = p
            may[seed] = {cores: sets[1 if cores == 1 else 4] for cores in CORES}
            seen[seed] = set()
            tally["with one outcome" if len(may[seed][4]) == 1 else "with several outcomes"] += 1
            if a.show:
                print(f"--- seed {seed}, {'alone' if alone_ else 'in a batch'}: {len(may[seed][1])} outcomes with one core, {len(may[seed][4])} with several\n{alone(p)}")

        def bad(seed, own, level, cores, found):
            seen[seed].update(found)
            return [(seed, own, level, cores, o) for o in found if o not in may[seed][cores]][:1]

        def groups(of, size):
            names = list(of)
            return [{k: of[k] for k in names[i:i + size]} for i in range(0, len(names), size)]

        def batch(job):
            path, some, level, cores = job
            found, problem = runner.batch(some, path, level, cores, ROUNDS)
            wrong = [x for i in some for x in bad(i, False, level, cores, found[i])]
            return wrong or ([(None, False, level, cores, (problem, (), ()))] if problem else [])

        def process(job):
            path, seed, level, cores, k = job
            command = runner.command(path, level)
            o = outcome(*runner.run(command + ([f"p{seed}", str(k)] if level != "run" else []), cores))
            return bad(seed, True, level, cores, [o])

        batches = [(runner.file(f"batch{some and min(some)}", together(some)), some) for some in groups(programs, 12)]
        many = [(runner.file(f"own{min(some)}", together(some)), some) for some in groups(own, 25)]
        single = {seed: runner.file(f"p{seed}", alone(p)) for seed, p in own.items()}
        # each executable is made once
        list(pool.map(lambda job: runner.command(*job), [(path, level) for path, _ in batches + many for level in LEVELS[1:]]))
        attempt([(path, some, level, cores) for path, some in batches for level in LEVELS for cores in CORES], batch)
        attempt([(path, seed, level, cores, k) for path, some in many for seed in some for level in LEVELS[1:] for cores in CORES for k in range(TIMES)], process)
        attempt([(single[seed], seed, "run", cores, 0) for seed in own for cores in CORES], process)
    for seed in own:
        for how in {how for how, _, _ in may[seed][4]}:
            tally["may end with: " + how] += 1
    everything = {**programs, **own}
    tally["in a batch"], tally["with a process of its own"] = len(programs), len(own)
    tally["processes"] = runner.runs
    tally["outcomes seen"], tally["outcomes allowed"] = sum(map(len, seen.values())), sum(len(x[4]) for x in may.values())
    return failures, everything, tally, runner


def tell(failure, everything, runner, broken=None):
    seed, own, level, cores, o = failure
    where = f"{'in memory' if level == 'run' else 'executable ' + level}, FOGU_CORES={cores}"
    if seed is None:
        return print(f"FAIL {where}: a batch stopped, and each of its programs did what it may: {o[0]}")
    p, small = runner.reduce(everything[seed], own, level, cores, broken)
    print(f"FAIL seed {seed}, {where}: {show(o)}")
    if small is None:
        print("it did not fail again: this is the whole program")
        small = o, allowed(p, own, cores, broken)
    o, may = small
    print(alone(p) if own else text(p, 0))
    print(f"outcome:  {show(o)}\nallowed, {len(may)}:" + "".join(f"\n  {show(x)}" for x in sorted(may)[:20]) + ("\n  ..." if len(may) > 20 else ""), flush=True)
    return p


def self_test(a):
    """With a model or programs that are wrong on purpose, something has to fail."""
    a.count = min(a.count, 40)
    missed = 0
    for kind, what in [("model", "deadlock"), ("model", "error"), ("model", "close"), ("model", "try"), ("model", "group"), ("program", "value"), ("program", "close"), ("program", "lock")]:
        BREAK.clear()
        if kind == "program":
            BREAK.add(what)
        with tempfile.TemporaryDirectory() as folder:
            broken = what if kind == "model" else None
            failures, everything, _, runner = check(a, folder, broken, stop=True)
            print(f"self-test, a mistake about '{what}' in the {kind}: {'found' if failures else 'NOT FOUND'}")
            missed += not failures
            if failures:
                tell(failures[0], everything, runner, broken)
    BREAK.clear()
    return missed


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--fogu", default=os.path.join(ROOT, "bin", "fogu"))
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=120)
    a.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    a.add_argument("--show", action="store_true", help="print the programs")
    a.add_argument("--self-test", action="store_true", help="break the model and the programs on purpose: it has to fail")
    a = a.parse_args()
    a.fogu = os.path.abspath(a.fogu)
    try:
        if a.self_test:
            missed = self_test(a)
            sys.exit(f"{missed} mistakes were not found" if missed else 0)
        with tempfile.TemporaryDirectory() as folder:
            failures, everything, tally, runner = check(a, folder)
            told = {}
            for f in failures:
                if f[0] not in told:
                    told[f[0]] = f
            for f in list(told.values())[:5]:
                tell(f, everything, runner)
    except Failure as e:
        sys.exit(str(e))
    print(f"states: seeds {a.seed} to {a.seed + a.count - 1}: " + ", ".join(f"{k}: {n}" for k, n in tally.items()) + f", programs that failed: {len(told)}")
    return 1 if told else 0


if __name__ == "__main__":
    sys.exit(main())
