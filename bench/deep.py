#!/usr/bin/env python3
"""A long chain of structs, each with a String, a list and a map: time to make it and to free it, peak memory,
and how many of its structs were made and freed, counted outside the program (on macOS).

The program makes one struct more than the chain, in its place. The rows with 1 are the control: what is made
there besides 2 are other blocks of the same size, of the runtime.

usage: bench/deep.py [compiler]...      (without any: bin/fogu)
"""
import os, platform, re, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# a struct of 9 fields is the only block of 72 bytes that the program asks for
PROGRAM = '''import * as time from "fogu:time"
struct Node { a: int = 0 b: int = 0 c: int = 0 d: int = 0 e: int = 0 name: String = "" list: list<int> = [] map: map<int, int> = {} next: Node? = nil }
fn chain(n: int): Node {
    let first = new Node()
    for i in 1..n {
        let x = new Node()
        x.name = "node" + str(i)
        x.list.push(i)
        x.map[i] = i
        x.next = first
        first = x
    }
    return first
}
fn work(n: int) {
    const start = time.monotonic()
    let c = chain(n)
    const made = time.monotonic()
    c = new Node()
    const freed = time.monotonic()
    print(int((made - start) * 1000.0), int((freed - made) * 1000.0))
}
fn task(n: int, done: chan<int>) { work(n) done <- 1 }
fn main() { WHERE }
'''
WHERE = {
    "main": "work(N)",
    "task": "const done = chan<int>(0) fg task(N, done) const x = <-done select { case <-timeout(5): {} }",
}
COUNT = '''#include <malloc/malloc.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
/* every block of 72 bytes has its place here from when it is made until it is freed */
#define PLACES (1 << 23)
static void *all[PLACES];
static long made, freed;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static size_t start(void *p) { return ((size_t)p >> 4) * 0x9E3779B97F4A7C15u >> 41; }
#define GONE ((void *)1)
static void *my_malloc(size_t n) {
    void *p = malloc(n);
    if (n != 72 || !p) return p;
    pthread_mutex_lock(&lock);
    size_t i = start(p);
    while (all[i] && all[i] != GONE) i = (i + 1) % PLACES;
    all[i] = p;
    made++;
    pthread_mutex_unlock(&lock);
    return p;
}
static void my_free(void *p) {
    if (p && malloc_size(p) == 80) {
        pthread_mutex_lock(&lock);
        size_t i = start(p);
        while (all[i] && all[i] != p) i = (i + 1) % PLACES;
        if (all[i] == p) all[i] = GONE, freed++;
        pthread_mutex_unlock(&lock);
    }
    free(p); /* freeing twice ends the process here */
}
__attribute__((used, section("__DATA,__interpose"))) static struct { void *a, *b; } those[] = {{(void *)my_malloc, (void *)malloc}, {(void *)my_free, (void *)free}};
__attribute__((destructor)) static void end(void) {
    malloc_statistics_t s;
    malloc_zone_statistics(NULL, &s);
    fprintf(stderr, "structs made %ld, freed %ld; in use %zu KB, reserved %zu KB\\n", made, freed, s.size_in_use >> 10, s.size_allocated >> 10);
}
'''


def timed(exe, env):
    """Without any instrumentation: what it prints, and the peak that the system gives (`/usr/bin/time`)."""
    p = subprocess.run(["/usr/bin/time", "-l" if sys.platform == "darwin" else "-v", exe], env=env, capture_output=True, text=True)
    peak = re.search(r"(\d+)\s+maximum resident|Maximum resident set size \(kbytes\): (\d+)", p.stderr)
    return p.returncode, p.stdout.split(), int(peak[1]) / 2**20 if peak[1] else int(peak[2]) / 1024


def main():
    compilers = sys.argv[1:] or [os.path.join(ROOT, "bin", "fogu")]
    folder = tempfile.mkdtemp()
    counter = None
    if platform.system() == "Darwin":
        source, counter = os.path.join(folder, "count.c"), os.path.join(folder, "count.dylib")
        with open(source, "w") as f:
            f.write(COUNT)
        subprocess.run(["cc", "-O2", "-dynamiclib", source, "-o", counter], check=True)
    print(platform.platform(), platform.machine(), "load", " ".join(f"{x:.0f}" for x in os.getloadavg()))
    print("| compiler | where | cores | structs | make, ms | free, ms | peak RSS, MB | exit | FOGU_MEMCHECK | counted outside, and the allocator at the end |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for fogu in compilers:
        for where, code in WHERE.items():
            for n in (1, 100_000, 1_000_000):
                path = os.path.join(folder, "p.fg")
                with open(path, "w") as f:
                    f.write(PROGRAM.replace("WHERE", code).replace("N)", f"{n})").replace("(N,", f"({n},"))
                exe = os.path.join(folder, "p")
                subprocess.run([fogu, "build", "-O2", path, "-o", exe], check=True, capture_output=True)
                for cores in (1, 4):
                    if where == "main" and cores > 1:
                        continue
                    env = {**os.environ, "FOGU_CORES": str(cores)}
                    env.pop("FOGU_MEMCHECK", None)
                    runs = [timed(exe, env) for _ in range(3)]
                    code_, out, mb = min(runs, key=lambda r: int(r[1][1]) if len(r[1]) == 2 else 10**9)
                    if any(r[0] != 0 for r in runs):
                        code_, out = "/".join(str(r[0]) for r in runs), ["-", "-"]
                    # what is checked is measured in runs of its own
                    check = subprocess.run([exe], env={**env, "FOGU_MEMCHECK": "1"}, capture_output=True, text=True).stderr
                    live = re.search(r"\d+ strings live", check)
                    seen = None
                    if counter:
                        seen = re.search(r"structs (.*)", subprocess.run([exe], env={**env, "DYLD_INSERT_LIBRARIES": counter}, capture_output=True, text=True).stderr)
                    print(f"| {os.path.basename(fogu)} | {where} | {cores} | {n} | {out[0]} | {out[1]} | {mb:.0f} | {code_} | {live[0] if live else '-'} | {seen[1] if seen else '-'} |", flush=True)


main()
