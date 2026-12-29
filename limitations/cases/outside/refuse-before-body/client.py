"""client.py server: asks without permission and says that a body of 9 MB comes; then the same with `Expect`.
Prints the status of the first answer to each one, before any byte of the body is sent."""
import socket, subprocess, sys
p = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
host, port = p.stdout.readline().decode().split()[0].split(":")
for more in ("", "expect: 100-continue\r\n"):
    c = socket.create_connection((host, int(port)), timeout=10)
    c.sendall(f"POST / HTTP/1.1\r\nhost: x\r\n{more}content-length: 9000000\r\n\r\n".encode())
    print(c.recv(4096).split()[1].decode())
    c.close()
p.stdin.close()
assert p.wait(20) == 0
