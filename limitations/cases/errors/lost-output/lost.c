#include <stdio.h>
int main(void) {
    printf("text\n");
    if (fflush(stdout) != 0) { perror("stdout"); return 1; }
    return 0;
}
