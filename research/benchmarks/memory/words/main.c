#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
/* C has no map: open addressing with FNV-1a, large enough for these words */
enum { SIZE = 1 << 14 };
typedef struct { char *key; size_t length; int64_t value; } Slot;
static Slot *at(Slot *m, const char *s, size_t n) {
    uint64_t h = 14695981039346656037u;
    for (size_t i = 0; i < n; i++) h = (h ^ (uint8_t)s[i]) * 1099511628211u;
    for (;; h++) { Slot *p = &m[h % SIZE]; if (!p->key || (p->length == n && !memcmp(p->key, s, n))) return p; }
}
int main(void) {
    char *text = malloc(400000 * 10), *end = text;
    for (int64_t i = 0; i < 400000; i++) end += sprintf(end, "word%lld ", (long long)(i * 7919 % 5000));
    int64_t total = 0;
    for (int r = 0; r < 10; r++) {
        Slot *m = calloc(SIZE, sizeof *m);
        int64_t count = 0;
        for (const char *s = text;;) {
            const char *stop = memchr(s, ' ', end - s);
            size_t n = (stop ? stop : end) - s;
            Slot *p = at(m, s, n);
            if (!p->key) { p->key = malloc(n + 1); memcpy(p->key, s, n); p->length = n; count++; }
            p->value++;
            if (!stop) break;
            s = stop + 1;
        }
        total += count + at(m, "word42", 6)->value;
        for (int i = 0; i < SIZE; i++) free(m[i].key);
        free(m);
    }
    printf("%lld\n", (long long)total);
}
