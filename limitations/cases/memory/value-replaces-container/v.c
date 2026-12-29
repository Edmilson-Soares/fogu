#include <stdio.h>
#include <stdlib.h>
struct list { int length; const char *items[4]; };
static struct list *lines;
static const char *flush(void) {
    struct list *new = calloc(1, sizeof *new);
    new->items[new->length++] = lines->items[0];
    free(lines);
    lines = new;
    return "two";
}
int main(void) {
    lines = calloc(1, sizeof *lines);
    lines->items[lines->length++] = "one";
    struct list *target = lines;
    const char *v = flush();
    target->items[target->length++] = v;
    printf("%d\n", lines->length);
    return 0;
}
