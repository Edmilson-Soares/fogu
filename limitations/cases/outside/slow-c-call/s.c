#define _DEFAULT_SOURCE
#define _DARWIN_C_SOURCE
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>
static atomic_int stop;
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }
static void *call(void *x) { usleep(300000); atomic_store(&stop, 1); return x; }
int main(void) {
    pthread_t t;
    double last = now(), longest = 0;
    if (pthread_create(&t, NULL, call, NULL)) return 1;
    while (!atomic_load(&stop)) {
        usleep(2000);
        double n = now();
        if (n - last > longest) longest = n - last;
        last = n;
    }
    pthread_join(t, NULL);
    printf("%d\n", (int)longest);
    return 0;
}
