#!/usr/bin/env python3
"""Structs with a field of every type that two constructors make (a list of maps, a function of an optional...), inside
an `any`: each is printed, its field read and another one changed, with -O0 and -O2. Neither the compiler nor the program
may break, nothing may be left in memory, and only a type that the language does not have (`T??`, an optional channel)
may be refused. usage: scripts/anyshapes.py <fogu> <folder for the programs> [one of how many]"""
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
fogu, out = sys.argv[1], sys.argv[2]
os.makedirs(out,exist_ok=True)
B=[("int","-3"),("u64","u64(9)"),("i8","i8(-5)"),("float","1.5"),("float32","float32(0.5)"),("bool","true"),("char","'x'"),("String",'String("t")'),("bytes",'bytes("ab")'),("any",'"dyn"'),("In","new In()"),("int|String","7")]
def W(t,v,arg=True):
    if t.startswith("fn") and v.startswith("fn"): v=f"({v})"
    p=f"({t})" if "|" in t or t.startswith("fn") else t
    yield f"list<{t}>",f"[{v}]"
    yield f"{p}?",v
    yield f"map<str, {t}>",'{"k": '+v+'}'
    yield f"map<int, {t}>",'{[4]: '+v+'}'
    yield f"fn(): {t}",f"fn(): {t} {{ return {v} }}"
    yield f"fn({t}): int",f"fn(x: {t}): int {{ return 1 }}"
    yield f"fn(&{p}): int",f"fn(x: &{p}): int {{ return 1 }}"
    yield f"chan<{t}>",f"chan<{t}>(1)"
one=[w for b in B for w in W(*b)]
two=[w for o in one for w in W(*o)]
cases=B+one+two
if len(sys.argv)>3: cases=[c for i,c in enumerate(cases) if i%int(sys.argv[3])==0]
def run(k):
    t,v=cases[k]
    src=f"""struct In {{ v: int = 1 }}
fn make(): {t} {{ return {v} }}
struct S {{
    f: {t} = make()
    n: int = 5
}}
struct T {{
    f: {t} = make()
}}
fn main() {{
    let s = new S()
    let x: any = s
    print(len(String(x)) > 0, x.n)
    let y = x.f
    print(typeof(y))
    x.n = 6
    let z: any = new T()
    print(typeof(z.f), x.n)
}}
"""
    f=f"{out}/s{k}.fg"; open(f,"w").write(src); r=[]
    for o in ("-O0","-O2"):
        try: p=subprocess.run([fogu,"run",o,f],capture_output=True,text=True,timeout=60,env={**os.environ,"FOGU_MEMCHECK":"1"})
        except subprocess.TimeoutExpired: return t,"TIMEOUT",""
        r.append((p.returncode,p.stdout,p.stderr))
    a,b=r
    if a!=b: return t,"DIFFER",str(r)[:300]
    if a[0]==0 and "fogu: 0 strings live" in a[2]: return t,"ok",""
    if a[0]==1 and a[2].startswith("error") and "internal" not in a[2]: return t,"refused",a[2].split("\n")[0]
    return t,"BAD",f"{a[0]} {a[2][:200]}"
from collections import Counter
c=Counter(); w=Counter()
with ThreadPoolExecutor(7) as ex:
    for k,(t,s,d) in enumerate(ex.map(run,range(len(cases)))):
        c[s]+=1
        if s=="refused": w[d.split("'")[0][:70]]+=1
        elif s!="ok": print(s,k,t,d,flush=True)
bad = sum(n for s, n in c.items() if s not in ("ok", "refused"))
other = [k for k in w if not k.startswith(("error: unknown or unsupported type", "error: expected `{`"))]
print(w.most_common(12))
print(f"anyshapes: {c['ok']} right, {c['refused']} refused, failures={bad + len(other)}")
sys.exit(1 if bad or other or not c["ok"] else 0)
