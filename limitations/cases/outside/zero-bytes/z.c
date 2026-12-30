#include <stdio.h>
FILE *popen(const char *, const char *);
int pclose(FILE *);
int main(void) {
    char b[64];
    FILE *f = popen("printf 'one\\0two\\0'", "r");
    if (!f) return 1;
    printf("%zu\n", fread(b, 1, sizeof b, f));
    return pclose(f);
}
