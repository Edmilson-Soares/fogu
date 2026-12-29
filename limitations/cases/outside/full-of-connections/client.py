"""client.py server: takes every descriptor of the server (64) with connections that ask for nothing and are never
closed, and then asks again and again, up to 10 s, until there is an answer."""
import socket, subprocess, sys, time
p = subprocess.Popen(["/bin/sh", "-c", 'ulimit -n 64; exec "$0"', *sys.argv[1:]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
host, port = p.stdout.readline().decode().split()[0].split(":")
def ask():
    try:
        with socket.create_connection((host, int(port)), timeout=2) as c:
            c.sendall(b"GET / HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
            return c.recv(4096).endswith(b"ok")
    except OSError:
        return False
print("before", ask())
idle = [socket.create_connection((host, int(port)), timeout=5) for _ in range(100)]
time.sleep(.2)
start, answered = time.monotonic(), False
while not answered and time.monotonic() - start < 10:
    answered = ask()
    time.sleep(.05)
print("after", answered)
print(f"{time.monotonic() - start:.1f} s", file=sys.stderr)
p.stdin.close()
assert p.wait(20) == 0
