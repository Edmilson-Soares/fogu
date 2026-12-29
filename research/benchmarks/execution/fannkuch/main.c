#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
int main(void) {
    int64_t n = 10, most = 0, sum = 0, turn = 0, r = n;
    int64_t *perm = calloc(n, 8), *first = calloc(n, 8), *count = calloc(n, 8);
    for (int64_t i = 0; i < n; i++) first[i] = i;
    for (;; turn++) {
        for (; r != 1; r--) count[r - 1] = r;
        for (int64_t i = 0; i < n; i++) perm[i] = first[i];
        int64_t flips = 0;
        for (int64_t k = perm[0]; k != 0; k = perm[0]) {
            for (int64_t i = 0, j = k; i < j; i++, j--) { int64_t t = perm[i]; perm[i] = perm[j]; perm[j] = t; }
            flips++;
        }
        if (flips > most) most = flips;
        sum += turn % 2 == 0 ? flips : -flips;
        for (;; r++) {
            if (r == n) { printf("%lld %lld\n", (long long)sum, (long long)most); return 0; }
            int64_t t = first[0];
            for (int64_t i = 0; i < r; i++) first[i] = first[i + 1];
            first[r] = t;
            if (--count[r] > 0) break;
        }
    }
}
