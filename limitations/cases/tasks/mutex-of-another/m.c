#include <pthread.h>
#include <stdio.h>
static pthread_mutex_t m;
static int refused;
static void *other(void *p) { refused = pthread_mutex_unlock(&m) != 0; return p; }
int main(void) {
    pthread_mutexattr_t a;
    pthread_t t;
    pthread_mutexattr_init(&a);
    pthread_mutexattr_settype(&a, PTHREAD_MUTEX_ERRORCHECK);
    pthread_mutex_init(&m, &a);
    pthread_mutex_lock(&m);
    pthread_create(&t, 0, other, 0);
    pthread_join(t, 0);
    printf("mine: %s\n", refused ? "true" : "false");
    return 0;
}
