#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
    long n = atol(argv[1]), found = 0;
    char *text = malloc(n + 1);
    for (long i = 0; i < n; i++) text[i] = 'a' + i % 8;
    text[n] = 0;
    char *volatile t = text;
    for (long i = 0; i < n / 4; i++) found += strstr(t, "abc") != NULL;
    printf("%ld\n", found);
}
