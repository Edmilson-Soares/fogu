#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static char *last;
static void retry(void) { free(last); last = NULL; }
int main(void) {
    last = strdup("first problem 1");
    const char *message = last;
    retry();
    puts(message);
    return 0;
}
