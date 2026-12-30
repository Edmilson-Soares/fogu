#include "events.h"

/* defined in src/main.fg */
extern int64_t price_of(int32_t item, int64_t amount);
extern void note(const char *text, double value);
extern int8_t negated(int8_t v);
extern uint8_t next_byte(uint8_t v);
extern _Bool is_odd(uint32_t v);
extern float half(float v);
extern void nothing(void);
extern size_t depth(size_t n);

static visit kept;
static void *kept_data;

int64_t each(const int64_t *items, size_t n, visit f, void *data) {
    int64_t sum = 0;
    if (!f) return -1;
    for (size_t i = 0; i < n; i++) sum += f(items[i], data);
    return sum;
}
void keep(visit f, void *data) { kept = f; kept_data = data; }
int64_t fire(int64_t v) { return kept ? kept(v, kept_data) : -1; }

int64_t total(void) {
    nothing();
    note("total", 2.5);
    return price_of(3, 10) + price_of(4, 1);
}
int64_t small(void) {
    return negated(5) == -5 && next_byte(255) == 0 && is_odd(7) && !is_odd(8) && half(5.0f) == 2.5f;
}
/* C -> Fogu -> C -> Fogu ... */
size_t down(size_t n) { return n == 0 ? 0 : 1 + depth(n - 1); }
