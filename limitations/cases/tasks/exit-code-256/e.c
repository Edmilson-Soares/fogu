#include <stdlib.h>
int main(void) {
    int failures = 256;
    exit(failures > 255 ? 255 : failures);
}
