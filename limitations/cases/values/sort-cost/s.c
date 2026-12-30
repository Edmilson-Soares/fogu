#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define N 2000000
static int order(const void *a, const void *b) {
    long long x = *(const long long *)a, y = *(const long long *)b;
    return (x > y) - (x < y);
}
int main(void) {
    long long *l = malloc(N * sizeof *l), *s = malloc(N * sizeof *s), x = 1;
    for (int i = 0; i < N; i++) l[i] = x = (x * 1103515245 + 12345) % 2147483648;
    memcpy(s, l, N * sizeof *s);
    qsort(s, N, sizeof *s, order);
    printf("%lld %lld %lld\n", s[0], s[N / 2], s[N - 1]);
}
