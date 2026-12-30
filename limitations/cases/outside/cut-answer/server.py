"""server.py client: runs the client with the address of a server whose answers end too early."""
import socket, struct, subprocess, sys, threading, time
START = b"HTTP/1.1 200 OK\r\n"
ANSWERS = {
    b"/whole": b"content-length: 3\r\n\r\nabc",
    b"/length": b"content-length: 9\r\n\r\nabc",
    b"/chunk": b"transfer-encoding: chunked\r\n\r\n9\r\nabc",           # in the middle of a part
    b"/chunks": b"transfer-encoding: chunked\r\n\r\n3\r\nabc\r\n",      # without the last part
    b"/reset": b"\r\nabc",                                              # until the end, which is a reset
}
def serve(l):
    while True:
        c = l.accept()[0]
        path = c.recv(4096).split()[1]
        c.sendall(START + ANSWERS[path])
        if path == b"/reset":
            time.sleep(.2)
            c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        c.close()
l = socket.create_server(("127.0.0.1", 0))
threading.Thread(target=serve, args=(l,), daemon=True).start()
sys.exit(subprocess.run([*sys.argv[1:], "127.0.0.1:%d" % l.getsockname()[1]], timeout=30).returncode)
