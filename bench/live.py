#!/usr/bin/env python3
"""Counts the blocks of memory that a server in Fogu has in use, after more and more requests. A leak makes the count
rise with the requests. The clients check each answer, and some go away in the middle: of a request, or, with
--tls, of the handshake. They stop for a moment before each count,
or for as long as --rest says, and then there is a count before the rest and one after it.

usage: bench/live.py [--fogu PATH] [--tls] [--seconds N] [--counts N] [--rest N] [--cores N] [--port N]

Only on macOS: the count comes from `vmmap --summary`. "blocks" and "bytes" are what the program asked for and did not
give back; "footprint" is the memory of the whole process. The result is right when no answer was wrong, none failed,
and the last count is not above the second by more than 5% and 20 blocks."""
import argparse, os, random, re, socket, ssl, struct, subprocess, sys, tempfile, threading, time

here = os.path.dirname(os.path.abspath(__file__))
p = argparse.ArgumentParser()
p.add_argument("--fogu", default=os.path.join(here, "../target/release/fogu"))
p.add_argument("--tls", action="store_true")
p.add_argument("--seconds", type=float, default=50)
p.add_argument("--counts", type=int, default=5)
p.add_argument("--rest", type=float, default=0)
p.add_argument("--cores", default="4")
p.add_argument("--port", type=int, default=18490)
a = p.parse_args()
if sys.platform != "darwin": sys.exit("live.py: only on macOS")

exe = os.path.join(tempfile.mkdtemp(), "server")
subprocess.run([a.fogu, "build", "-O2", f"{here}/soak/server{'_tls' if a.tls else ''}.fg", "-o", exe], check=True, stdout=subprocess.DEVNULL)
server = subprocess.Popen([exe, str(a.port)], env=dict(os.environ, FOGU_CORES=a.cores), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
server.stdout.readline()
context = ssl.create_default_context()
context.check_hostname = False
context.verify_mode = ssl.CERT_NONE
CLIENTS = 8
right, wrong, cut, failed = ([0] * CLIENTS for _ in range(4))
pause, stop = threading.Event(), threading.Event()

def answer(f):
    f.readline()
    size = 0
    while line := f.readline().strip():
        if line.lower().startswith(b"content-length"): size = int(line.split(b":")[1])
    return f.read(size)

def client(i):
    r = random.Random(i)
    while not stop.is_set():
        if pause.is_set():
            time.sleep(.05)
            continue
        try:
            c = socket.create_connection(("127.0.0.1", a.port), timeout=10)
            away = r.randrange(5)
            if a.tls:
                if away == 0:
                    c.sendall(b"\x16\x03\x01\x02\x00\x01\x00" + os.urandom(r.randrange(1, 60)))
                    if r.random() < .5: c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
                    c.close()
                    cut[i] += 1
                    continue
                c = context.wrap_socket(c)
            f = c.makefile("rb")
            for _ in range(20 if a.tls else 200):
                q = str(r.randrange(10**9)).encode()
                c.sendall(b"GET /echo/" + q + b" HTTP/1.1\r\nhost: x\r\n\r\n")
                if answer(f) == (q + b",") * 50: right[i] += 1
                else: wrong[i] += 1
            if away == 1:
                c.sendall(b"POST /size HTTP/1.1\r\nhost: x\r\ncontent-length: 9000\r\n\r\nabc")
                cut[i] += 1
            f.close()
            c.close()
        except (OSError, ValueError): failed[i] += 1
        time.sleep(r.random() * .03)

threads = [threading.Thread(target=client, args=(i,)) for i in range(CLIENTS)]
for t in threads: t.start()
counts = []

def count(when=""):
    text = subprocess.run(["vmmap", "--summary", str(server.pid)], capture_output=True, text=True).stdout
    zone = next((l.split() for l in text.splitlines() if l.startswith("DefaultMallocZone")), None)
    if server.poll() is not None or not zone: return False
    foot = re.search(r"Physical footprint: +(\S+)", text)[1]
    print(f"right {sum(right)}, wrong {sum(wrong)}, failed {sum(failed)}, cut {sum(cut)}: blocks {zone[5]}, bytes {zone[6]}, allocator {zone[3]}, footprint {foot}{when}", flush=True)
    counts.append(int(zone[5]))
    return True

for _ in range(a.counts):
    time.sleep(a.seconds / a.counts)
    pause.set()
    time.sleep(1.5)
    if not count(): break
    if a.rest:
        time.sleep(a.rest)
        if not count(" after the rest"): break
    pause.clear()
stop.set()
for t in threads: t.join()
alive = server.poll() is None
server.kill()
good = alive and len(counts) == a.counts * (2 if a.rest else 1) and sum(right) and not sum(wrong) and not sum(failed) and counts[-1] <= counts[1] * 1.05 + 20
print("OK" if good else "FAILED" + ("" if alive else ": the server ended by itself"))
sys.exit(not good)
