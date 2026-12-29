#include <stdio.h>
#include <stdlib.h>
static double **matrix(int n, double seed) {
    double **rows = malloc(n * sizeof *rows);
    for (int i = 0; i < n; i++) {
        rows[i] = malloc(n * sizeof **rows);
        for (int j = 0; j < n; j++) rows[i][j] = seed * (double)(i - j) * (double)(i + j);
    }
    return rows;
}
int main(void) {
    int n = 500;
    double **a = matrix(n, 0.5), **b = matrix(n, 0.25), **c = malloc(n * sizeof *c);
    for (int i = 0; i < n; i++) {
        double *row = calloc(n, sizeof *row);
        for (int k = 0; k < n; k++) {
            double x = a[i][k], *from = b[k];
            for (int j = 0; j < n; j++) row[j] += x * from[j];
        }
        c[i] = row;
    }
    printf("%.17g %.17g\n", c[n / 2][n / 2], c[1][n - 1]);
}
