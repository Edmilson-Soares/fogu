#include <stdio.h>
static long deep(long n) { return n == -1 ? 0 : deep(n + 1) + n % 7 * deep(n + 2); }
int main(int argc, char **argv) {
    (void)argv;
    printf("before\n");
    printf("%ld\n", deep(argc));
}
