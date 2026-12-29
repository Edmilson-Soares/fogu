#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
/* a queue of 100 with a mutex, and one thread for each piece of work */
static int64_t queue[100];
static int count;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t space = PTHREAD_COND_INITIALIZER, ready = PTHREAD_COND_INITIALIZER;
static void *work(void *arg) {
    int64_t n = (int64_t)arg;
    pthread_mutex_lock(&lock);
    while (count == 100) pthread_cond_wait(&space, &lock);
    queue[count++] = n * n;
    pthread_cond_signal(&ready);
    pthread_mutex_unlock(&lock);
    return NULL;
}
static int64_t sum;
static int take(int wait) {
    pthread_mutex_lock(&lock);
    while (wait && !count) pthread_cond_wait(&ready, &lock);
    int n = count;
    while (count) sum += queue[--count];
    pthread_cond_broadcast(&space);
    pthread_mutex_unlock(&lock);
    return n;
}
int main(void) {
    pthread_attr_t small;
    pthread_attr_init(&small);
    pthread_attr_setstacksize(&small, 64 * 1024);
    pthread_attr_setdetachstate(&small, PTHREAD_CREATE_DETACHED);
    for (int r = 0; r < 10; r++) {
        int got = 0;
        for (int64_t i = 0; i < 5000; i++) {
            pthread_t t;
            while (pthread_create(&t, &small, work, (void *)i)) got += take(0);
            got += take(0);
        }
        while (got < 5000) got += take(1);
    }
    printf("%lld\n", (long long)sum);
}
