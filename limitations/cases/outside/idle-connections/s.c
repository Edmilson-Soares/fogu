// One thread, and the system says only which connections have something.
#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
#ifdef __linux__
#include <sys/epoll.h>
static int make(void) { return epoll_create1(0); }
static void add(int q, int fd) { struct epoll_event e = { .events = EPOLLIN, .data.fd = fd }; epoll_ctl(q, EPOLL_CTL_ADD, fd, &e); }
static int next(int q) { struct epoll_event e; return epoll_wait(q, &e, 1, -1) == 1 ? e.data.fd : -1; }
#else
#include <sys/types.h>
#include <sys/event.h>
static int make(void) { return kqueue(); }
static void add(int q, int fd) { struct kevent e; EV_SET(&e, fd, EVFILT_READ, EV_ADD, 0, 0, NULL); kevent(q, &e, 1, NULL, 0, NULL); }
static int next(int q) { struct kevent e; return kevent(q, NULL, 0, &e, 1, NULL) == 1 ? (int)e.ident : -1; }
#endif
int main(void) {
    static const char answer[] = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    socklen_t size = sizeof a;
    int l = socket(AF_INET, SOCK_STREAM, 0), q = make();
    if (bind(l, (void *)&a, size) || listen(l, 128) || getsockname(l, (void *)&a, &size)) return 1;
    printf("127.0.0.1:%d\n", ntohs(a.sin_port));
    fflush(stdout);
    add(q, l);
    add(q, 0);
    for (;;) {
        char b[1024];
        int fd = next(q);
        if (fd == 0) return 0;
        if (fd == l) { add(q, accept(l, NULL, NULL)); continue; }
        if (fd < 0) continue;
        if (read(fd, b, sizeof b) <= 0 || write(fd, answer, strlen(answer)) < 0) close(fd);
    }
}
