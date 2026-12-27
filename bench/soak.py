#!/usr/bin/env python3
"""A server in Fogu for a long time, with clients that connect, go away in the middle and come back; now and then the
server is killed and started again. Looks for memory, open files or threads that grow, for answers that are not
those of the request, and for a server that stops answering.

usage: bench/soak.py [--fogu PATH] [--minutes N] [--cores N] [--port N] [--restart MINUTES] [--out FILE.csv]

The result is right when: no answer was wrong; the server answered at every sample; it never ended by itself; and
memory, files and threads at the end are not above those after the first tenth by more than the tolerance."""
import argparse, json, os, random, re, signal, socket, struct, subprocess, sys, tempfile, threading, time

here = os.path.dirname(os.path.abspath(__file__))
p = argparse.ArgumentParser()
p.add_argument("--fogu", default=os.path.join(here, "../target/release/fogu"))
p.add_argument("--minutes", type=float, default=2)
p.add_argument("--cores", default="4")
p.add_argument("--port", type=int, default=18473)
p.add_argument("--restart", type=float, default=0, help="kill the server every so many minutes (0: never)")
p.add_argument("--out")
a = p.parse_args()

tmp = tempfile.mkdtemp()
for name in ("server", "client"):
    subprocess.run([a.fogu, "build", "-O2", f"{here}/soak/{name}.fg", "-o", f"{tmp}/{name}"], check=True, stdout=subprocess.DEVNULL)
env = dict(os.environ, FOGU_CORES=a.cores)
stop = threading.Event()
lock = threading.Lock()
seen = {"answers": 0, "wrong": 0, "failed": 0, "dropped": 0}
restarting = threading.Event()


def count(what, n=1):
    with lock:
        seen[what] += n


def start():
    s = subprocess.Popen([f"{tmp}/server", str(a.port)], env=env, stdout=subprocess.PIPE, stderr=open(f"{tmp}/server.err", "ab"))
    assert s.stdout.readline() == b"ready\n", open(f"{tmp}/server.err").read()
    return s


def connect():
    return socket.create_connection(("127.0.0.1", a.port), timeout=10)


def answer(f):
    """One answer: status and body."""
    status = int(f.readline().split()[1])
    size = 0
    while (line := f.readline().strip()):
        k, v = line.split(b":", 1)
        if k.lower() == b"content-length":
            size = int(v)
    return status, f.read(size)


def polite(r):
    """Several requests on a connection, each with an answer that is known."""
    with connect() as c, c.makefile("rb") as f:
        for _ in range(r.randint(1, 20)):
            kind = r.randrange(6)
            if kind < 3:
                id = f"p{r.randrange(10**9)}"
                c.sendall(f"GET /echo/{id} HTTP/1.1\r\nhost: x\r\n\r\n".encode())
                wanted = (200, f"{id},".encode() * 50)
            elif kind == 3:
                n = r.choice([0, 1, 500, 100000])
                c.sendall(f"POST /size HTTP/1.1\r\nhost: x\r\ncontent-length: {n}\r\n\r\n".encode() + b"x" * n)
                wanted = (200, str(n).encode())
            elif kind == 4:
                c.sendall(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n")
                wanted = (200, b"done")
            else:
                c.sendall(b"GET /broken HTTP/1.1\r\nhost: x\r\n\r\n")
                wanted = (500, None)
            status, body = answer(f)
            count("answers" if status == wanted[0] and wanted[1] in (None, body) else "wrong")


def rude(r):
    """Goes away in the middle: before, during or after the request, sometimes with a reset."""
    c = connect()
    kind = r.randrange(6)
    if kind == 1:
        c.sendall(b"GET /echo/x HT")
    elif kind == 2:
        c.sendall(b"POST /size HTTP/1.1\r\nhost: x\r\ncontent-length: 100000\r\n\r\n" + b"x" * r.randrange(99999))
    elif kind == 3:
        c.sendall(b"GET /big HTTP/1.1\r\nhost: x\r\n\r\n")
        c.recv(r.randrange(1, 5000))
    elif kind == 4:
        c.sendall(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n")
    elif kind == 5:
        c.sendall(os.urandom(r.randrange(1, 3000)))
    if r.random() < 0.5:
        c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
    c.close()
    count("dropped")


def client(f, seed):
    r = random.Random(seed)
    while not stop.is_set():
        try:
            f(r)
        except (OSError, ValueError, IndexError):
            if not restarting.is_set() and not stop.is_set():
                count("failed")
            time.sleep(0.05)
        # a system has some 16,000 to 28,000 ports for clients, and each one rests for up to a minute after its connection
        time.sleep(r.random() * 0.1)


def memory(pid):
    """In KB. On macOS what `ps` says also has pages that the program gave back and that the system did not take yet:
    the footprint is what counts."""
    if sys.platform == "darwin":
        text = subprocess.run(["vmmap", "--summary", str(pid)], capture_output=True, text=True).stdout
        found = re.search(r"Physical footprint: +([0-9.]+)([KMG])", text)
        if found:
            return int(float(found[1]) * {"K": 1, "M": 1024, "G": 1024**2}[found[2]])
    return int(subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout or 0)


def usage(pid):
    rss = memory(pid)
    if os.path.isdir(f"/proc/{pid}"):
        return rss, len(os.listdir(f"/proc/{pid}/fd")), len(os.listdir(f"/proc/{pid}/task"))
    files = subprocess.run(["lsof", "-a", "-p", str(pid), "-d", "0-99999", "-Fn"], capture_output=True, text=True).stdout.count("\nf")
    threads = len(subprocess.run(["ps", "-M", "-p", str(pid)], capture_output=True, text=True).stdout.splitlines()) - 1
    return rss, files, threads


signal.signal(signal.SIGTERM, lambda *_: problems.append("stopped from outside"))
problems = []
server = start()
fogu = subprocess.Popen([f"{tmp}/client", str(a.port)], env=env, stdout=open(f"{tmp}/client.out", "wb"), stderr=open(f"{tmp}/client.err", "wb"))
for i in range(12):
    threading.Thread(target=client, args=(polite if i < 6 else rude, i), daemon=True).start()

begin = time.monotonic()
length = a.minutes * 60
step = min(60, max(2, length / 40))
samples, restarts, last = [], 0, begin
out = open(a.out, "w") if a.out else None
columns = "seconds,server_kb,server_files,server_threads,client_kb,client_files,answers,failed,dropped,wrong"
print(columns, file=out or sys.stdout, flush=True)
while time.monotonic() - begin < length and not problems:
    time.sleep(step)
    if server.poll() is not None:
        problems.append(f"the server ended by itself: exit {server.returncode}")
        break
    if fogu.poll() is not None:
        problems.append(f"the client in Fogu ended: exit {fogu.returncode}")
        break
    try:
        with connect() as c, c.makefile("rb") as f:
            c.sendall(b"GET /echo/alive HTTP/1.1\r\nhost: x\r\n\r\n")
            assert answer(f) == (200, b"alive," * 50)
    except (OSError, AssertionError, ValueError, IndexError) as e:
        problems.append(f"the server did not answer: {e!r}")
    s, c = usage(server.pid), usage(fogu.pid)
    now = time.monotonic()
    samples.append((now - begin, *s, *c[:2]))
    print(f"{now - begin:.0f},{s[0]},{s[1]},{s[2]},{c[0]},{c[1]},{seen['answers']},{seen['failed']},{seen['dropped']},{seen['wrong']}", file=out or sys.stdout, flush=True)
    if a.restart and now - last > a.restart * 60:
        last = now
        restarts += 1
        restarting.set()
        server.kill()
        server.wait()
        time.sleep(1)
        server = start()
        time.sleep(1)
        restarting.clear()
stop.set()
for x in (server, fogu):
    x.kill()

lines = open(f"{tmp}/client.out").read().splitlines()
good, failed, wrong = map(int, (lines or ["0 0 0"])[-1].split())
print(f"client in Fogu: {good} right, {failed} failed, {wrong} wrong; server restarted {restarts} times")
print(f"other clients: {json.dumps(seen)}")
if wrong or seen["wrong"]:
    problems.append("wrong answers")
if not restarts and (failed or seen["failed"]):
    problems.append("requests failed, and the server was always there")
if not good or not seen["answers"]:
    problems.append("no answers")
# the middle of a few samples after the start, and of the last ones
n = max(3, len(samples) // 10)
if len(samples) >= 3 * n:
    middle = lambda rows, i: sorted(row[i] for row in rows)[len(rows) // 2]
    names = ["memory of the server", "files of the server", "threads of the server", "memory of the client", "files of the client"]
    for i, (name, allowed) in enumerate(zip(names, (1.15, 1.5, 1.0, 1.15, 1.5)), 1):
        a0, a1 = middle(samples[n : 2 * n], i), middle(samples[-n:], i)
        grew = a1 > a0 * allowed + (0 if "threads" in name else 20 if "files" in name else 2048)
        print(f"{name}: {a0} -> {a1}{'  GREW' if grew else ''}")
        if grew:
            problems.append(f"{name} grew")
for e in ("server.err", "client.err"):
    text = open(f"{tmp}/{e}").read()
    odd = [l for l in text.splitlines() if "on purpose" not in l]
    if odd:
        print(f"{e} ({len(odd)} lines):", *odd[:5], sep="\n  ")
print("soak:", "; ".join(problems) or "OK")
sys.exit(bool(problems))
