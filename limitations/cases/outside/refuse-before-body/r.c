#include <arpa/inet.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
int main(void) {
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
    socklen_t size = sizeof a;
    int l = socket(AF_INET, SOCK_STREAM, 0);
    if (bind(l, (void *)&a, size) || listen(l, 8) || getsockname(l, (void *)&a, &size)) return 1;
    printf("127.0.0.1:%d\n", ntohs(a.sin_port));
    fflush(stdout);
    for (int i = 0; i < 2; i++) {
        static const char no[] = "HTTP/1.1 401 Unauthorized\r\nconnection: close\r\ncontent-length: 2\r\n\r\nno";
        char head[4096] = "";
        size_t n = 0;
        ssize_t got;
        int c = accept(l, NULL, NULL);
        while (n < sizeof head - 1 && !strstr(head, "\r\n\r\n") && (got = read(c, head + n, sizeof head - 1 - n)) > 0) head[n += got] = 0;
        if (!strstr(head, "authorization:")) (void)!write(c, no, sizeof no - 1);
        close(c);
    }
    return 0;
}
