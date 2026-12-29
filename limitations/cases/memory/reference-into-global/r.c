#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static char *name;
static void reload(void) { free(name); name = strdup("changed"); }
int main(void) {
    name = strdup("original 1");
    const char *r = name;
    reload();
    puts(r);
    return 0;
}
