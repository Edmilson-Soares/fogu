#include <stdio.h>
enum { RED = 1, GREEN = 2 };
static const char *name(long x) {
    switch (x) {
    case RED: return "red";
    case GREEN: return "green";
    default: return "other";
    }
}
int main(void) { printf("%s %s %s\n", name(1), name(2), name(3)); }
