#include <limits.h>
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
    int n = argc > 1 ? (int)strlen(argv[1]) : 0, l[3] = {1, 2, 3};
    if (!strcmp(argv[1], "overflow")) printf("%d\n", INT_MAX - 7 + n);
    if (!strcmp(argv[1], "zero")) printf("%d\n", n / (n - 4));
    if (!strcmp(argv[1], "index")) printf("%d\n", l[n]);
    return 0;
}
