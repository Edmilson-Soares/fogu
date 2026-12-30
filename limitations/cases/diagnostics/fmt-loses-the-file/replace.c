/* the new text goes to a file beside, which then takes the name of the old one */
#include <stdio.h>
int main(int argc, char **argv) {
    char part[4096];
    if (argc < 2) return 2;
    snprintf(part, sizeof part, "%s.tmp", argv[1]);
    FILE *f = fopen(part, "w");
    if (!f) return 1;
    int bad = fputs("fn main() {\n    print(1)\n}\n", f) < 0;
    bad |= fclose(f) != 0;
    if (bad || rename(part, argv[1]) != 0) { remove(part); return 1; }
    return 0;
}
