#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
static int order(const void *a, const void *b) {
    int64_t x = *(const int64_t *)a, y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
int main(void) {
    int64_t n = 3000000, *l = malloc(n * 8), x = 42, sum = 0;
    for (int64_t i = 0; i < n; i++) l[i] = x = (x * 1103515245 + 12345) % 2147483648;
    qsort(l, n, 8, order);
    for (int64_t i = 0; i < n; i += 1000) sum += l[i];
    printf("%lld %lld\n", (long long)sum, (long long)l[0]);
}
