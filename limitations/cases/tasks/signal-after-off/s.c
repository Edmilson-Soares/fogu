#include <signal.h>
#include <stdio.h>
static volatile sig_atomic_t came;
static void note(int s) { came = s; }
int main(void) {
    signal(SIGTERM, note);
    raise(SIGTERM);
    printf("%s\n", came == SIGTERM ? "SIGTERM" : "");
    fflush(stdout);
    signal(SIGTERM, SIG_DFL);
    raise(SIGTERM);
    printf("ignored\n");
}
