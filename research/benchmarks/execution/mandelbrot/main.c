#include <stdint.h>
#include <stdio.h>
int main(void) {
    int64_t size = 1600, inside = 0;
    for (int64_t y = 0; y < size; y++) {
        double ci = 2.0 * y / size - 1.0;
        for (int64_t x = 0; x < size; x++) {
            double cr = 2.0 * x / size - 1.5, zr = 0, zi = 0;
            int64_t i = 0;
            while (i < 100 && zr * zr + zi * zi <= 4.0) {
                double t = zr * zr - zi * zi + cr;
                zi = 2.0 * zr * zi + ci;
                zr = t;
                i++;
            }
            if (i == 100) inside++;
        }
    }
    printf("%lld\n", (long long)inside);
}
