#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
char *realpath(const char *, char *);
int main(void) {
    char *real = realpath("app.conf", NULL), part[4200];
    if (!real) return 1;
    snprintf(part, sizeof part, "%s.tmp", real);
    FILE *f = fopen(part, "w");
    if (!f || fputs("new", f) < 0 || fclose(f) != 0) return 1;
    int r = rename(part, real);
    free(real);
    return r != 0;
}
