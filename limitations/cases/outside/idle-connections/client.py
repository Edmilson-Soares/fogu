"""client.py IDLE server: opens IDLE connections that ask for nothing, and makes 1000 requests in another one.
Prints the milliseconds of processor that the server used in all."""
import os, resource, socket, subprocess, sys
resource.setrlimit(resource.RLIMIT_NOFILE, (4096, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
p = subprocess.Popen(sys.argv[2:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
host, port = p.stdout.readline().decode().split()[0].split(":")
idle = [socket.create_connection((host, int(port)), timeout=10) for _ in range(int(sys.argv[1]))]
c = socket.create_connection((host, int(port)), timeout=10)
for _ in range(1000):
    c.sendall(b"GET / HTTP/1.1\r\nhost: x\r\n\r\n")
    assert c.recv(4096).endswith(b"ok")
c.close()
for s in idle:
    s.close()
p.stdin.close()
_, status, used = os.wait4(p.pid, 0)
p.returncode = 0
assert status == 0
print(round((used.ru_utime + used.ru_stime) * 1000))
