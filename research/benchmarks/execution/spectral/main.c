#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
static double a(int64_t i, int64_t j) { return 1.0 / ((i + j) * (i + j + 1) / 2 + i + 1); }
static void times(const double *v, double *out, int64_t n, bool turned) {
    for (int64_t i = 0; i < n; i++) {
        double sum = 0;
        for (int64_t j = 0; j < n; j++) sum += (turned ? a(j, i) : a(i, j)) * v[j];
        out[i] = sum;
    }
}
int main(void) {
    int64_t n = 2000;
    double *u = malloc(n * 8), *v = calloc(n, 8), *t = calloc(n, 8), uv = 0, vv = 0;
    for (int64_t i = 0; i < n; i++) u[i] = 1;
    for (int i = 0; i < 10; i++) {
        times(u, t, n, false); times(t, v, n, true);
        times(v, t, n, false); times(t, u, n, true);
    }
    for (int64_t i = 0; i < n; i++) { uv += u[i] * v[i]; vv += v[i] * v[i]; }
    printf("%.17g\n", sqrt(uv / vv));
}
