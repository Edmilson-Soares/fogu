#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
/* C has no map: open addressing, growing at 3/4 */
typedef struct { int64_t key, value; } Slot;
typedef struct { Slot *slots; uint8_t *used; uint64_t mask; int64_t count; } Map;
static Map map(uint64_t size) { return (Map){malloc(size * sizeof(Slot)), calloc(size, 1), size - 1, 0}; }
static uint64_t place(const Map *m, int64_t key) {
    uint64_t h = (uint64_t)key * 0x9E3779B97F4A7C15u;
    for (h ^= h >> 32;; h++) if (!m->used[h & m->mask] || m->slots[h & m->mask].key == key) return h & m->mask;
}
static int64_t *at(Map *m, int64_t key) {
    if ((uint64_t)m->count * 4 >= (m->mask + 1) * 3) {
        Map to = map((m->mask + 1) * 2);
        for (uint64_t i = 0; i <= m->mask; i++) if (m->used[i]) { uint64_t p = place(&to, m->slots[i].key); to.slots[p] = m->slots[i]; to.used[p] = 1; to.count++; }
        free(m->slots); free(m->used); *m = to;
    }
    uint64_t p = place(m, key);
    if (!m->used[p]) { m->used[p] = 1; m->slots[p] = (Slot){key, 0}; m->count++; }
    return &m->slots[p].value;
}
int main(void) {
    Map m = map(16);
    int64_t x = 42, found = 0;
    for (int i = 0; i < 2000000; i++) { x = (x * 1103515245 + 12345) % 2147483648; ++*at(&m, x % 500000); }
    for (int64_t k = 0; k < 1000000; k++) { uint64_t p = place(&m, k); if (m.used[p]) found += m.slots[p].value; }
    printf("%lld %lld\n", (long long)m.count, (long long)found);
}
