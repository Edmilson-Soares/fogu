#include <stdio.h>
#include <string.h>
FILE *popen(const char *, const char *);
int main(int argc, char **argv) {
    char command[4200], part[256];
    if (argc < 3) return 2;
    snprintf(command, sizeof command, "cat '%s'", argv[2]);
    FILE *f = strcmp(argv[1], "file") == 0 ? fopen(argv[2], "r") : popen(command, "r");
    if (!f) return 1;
    long n = 0;
    while (fgets(part, sizeof part, f)) n += strchr(part, '\n') != NULL;
    printf("%ld\n", n);
    return ferror(f) != 0;
}
