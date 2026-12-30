#include <stdio.h>
#include <stdlib.h>
struct node { long v; struct node *next; };
int main(void) {
    struct node *head = NULL;
    for (long i = 0; i < 3; i++) {
        struct node *n = malloc(sizeof *n);
        *n = (struct node){ i, head };
        head = n;
    }
    printf("%ld\n", head->v);
    while (head) { struct node *next = head->next; free(head); head = next; }
    return 0;
}
