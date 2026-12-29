#include <stdio.h>
#include <stdlib.h>
static long *l[1];
static int swap(void) {
    free(l[0]);
    l[0] = calloc(3, sizeof(long));
    return 2;
}
int main(void) {
    l[0] = calloc(3, sizeof(long));
    long *inner = l[0];
    int i = swap();
    printf("%ld\n", inner[i]);
    return 0;
}
