#include <arpa/inet.h>
#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <sys/socket.h>
#include <unistd.h>
static int l;
static struct sockaddr_in a = { .sin_family = AF_INET };
static void *serve(void *x) { int c; while ((c = accept(l, NULL, NULL)) >= 0) close(c); return x; }
static int ask(void) {
    char b;
    int r = -1, c = socket(AF_INET, SOCK_STREAM, 0);
    if (c < 0) return -1;
    if (connect(c, (void *)&a, sizeof a) != 0) goto end;
    ssize_t n = read(c, &b, 1);
    r = n == 0 || (n < 0 && errno == ECONNRESET);
end:
    close(c);                                               // every way out goes by here
    return r;
}
int main(void) {
    socklen_t size = sizeof a;
    pthread_t t;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    l = socket(AF_INET, SOCK_STREAM, 0);
    if (bind(l, (void *)&a, size) || listen(l, 128) || getsockname(l, (void *)&a, &size)) return 1;
    if (pthread_create(&t, NULL, serve, NULL)) return 1;
    int made = 0;
    for (int i = 0; i < 200; i++) made += ask() == 1;
    printf("%d\n", made);
    return 0;
}
