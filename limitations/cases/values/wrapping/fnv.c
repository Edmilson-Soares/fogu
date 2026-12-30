#include <stdint.h>
#include <stdio.h>
int main(void) {
    uint64_t h = 14695981039346656037u;
    for (const char *b = "a"; *b; b++) h = (h ^ (unsigned char)*b) * 1099511628211u;
    printf("%llu\n", (unsigned long long)h);
}
