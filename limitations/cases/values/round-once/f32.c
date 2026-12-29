#include <stdio.h>
#include <stdlib.h>
int main(void) {
    volatile long long n = 9007199791611905;
    printf("%lld\n%lld\n%lld\n", (long long)(float)n, (long long)(float)-n, (long long)(float)(unsigned long long)n);
    const char *t[] = {"1.00000017881393432617187501", "1.00000005960464477539062499", "1.00000005960464477539062501"};
    for (int i = 0; i < 3; i++) printf("%lld\n", (long long)(((double)strtof(t[i], NULL) - 1.0) * 8388608.0));
}
