#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
typedef struct Node { struct Node *left, *right; } Node;
static Node *make(int depth) {
    Node *n = calloc(1, sizeof *n);
    if (depth > 0) { n->left = make(depth - 1); n->right = make(depth - 1); }
    return n;
}
static int64_t count(const Node *n) { return 1 + (n->left ? count(n->left) : 0) + (n->right ? count(n->right) : 0); }
static void drop(Node *n) { if (n) { drop(n->left); drop(n->right); free(n); } }
int main(void) {
    int64_t t = 0;
    for (int i = 0; i < 40; i++) { Node *n = make(16); t += count(n); drop(n); }
    printf("%lld\n", (long long)t);
}
