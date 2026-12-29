#include <glob.h>
#include <stdio.h>
int main(void) {
    glob_t g;
    int r = glob("data/*/*.txt", GLOB_ERR, NULL, &g);
    if (r != 0) { fprintf(stderr, "glob: %s\n", r == GLOB_ABORTED ? "a folder cannot be read" : "nothing"); return 1; }
    for (size_t i = 0; i < g.gl_pathc; i++) puts(g.gl_pathv[i]);
    return 0;
}
