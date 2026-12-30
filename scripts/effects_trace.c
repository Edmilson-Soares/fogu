// For scripts/effects.py, on macOS: put into a program with DYLD_INSERT_LIBRARIES, it writes to the file of
// EFFECTS_TRACE each function of the system that the program calls and that is a capability, and the functions
// that were being called: `files open fogu_io_read main`.
#include <arpa/inet.h>
#include <copyfile.h>
#include <dirent.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <mach/mach_vm.h>
#include <netdb.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/clonefile.h>
#include <sys/random.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#include <CommonCrypto/CommonRandom.h>

static int out = -1;
static __thread int busy;
static _Atomic unsigned long seen[1 << 16];

// the stack may be that of a task, so each step is read with care
static int peek(unsigned long at, unsigned long *to) {
    mach_vm_size_t size = 0;
    return mach_vm_read_overwrite(mach_task_self(), at, 16, (mach_vm_address_t)to, &size) == KERN_SUCCESS && size == 16;
}

__attribute__((noinline)) static void record(const char *kind, const char *name) {
    if (busy) return;
    busy = 1;
    char line[8192];
    size_t n = (size_t)snprintf(line, sizeof line, "%s %s", kind, name);
    unsigned long frame = (unsigned long)__builtin_frame_address(0), pair[2], hash = (unsigned long)name;
    for (int i = 0; i < 200 && frame && !(frame & 7) && peek(frame, pair); i++) {
        Dl_info info;
        if (dladdr((void *)pair[1], &info) && info.dli_sname && n + strlen(info.dli_sname) + 2 < sizeof line)
            n += (size_t)snprintf(line + n, sizeof line - n, " %s", info.dli_sname);
        hash = hash * 31 + pair[1];
        if (pair[0] <= frame) break;
        frame = pair[0];
    }
    if (seen[hash % (1 << 16)] != hash) {
        seen[hash % (1 << 16)] = hash;
        line[n++] = '\n';
        write(out, line, n);
    }
    busy = 0;
}

// before the start of the program there are no variables of a thread, such as `busy`
static void note(const char *kind, const char *name) {
    if (out >= 0) record(kind, name);
}

#define SWAP(new, old) __attribute__((used, section("__DATA,__interpose"))) static struct { const void *a, *b; } swap_##old = {(const void *)new, (const void *)old};
#define TRACE(kind, ret, name, params, args) \
    static ret my_##name params { note(kind, #name); return name args; } \
    SWAP(my_##name, name)

static int my_open(const char *p, int flags, ...) {
    va_list l; va_start(l, flags); int mode = va_arg(l, int); va_end(l);
    note(!strcmp(p, "/dev/urandom") ? "randomness" : "files", "open");
    return open(p, flags, mode);
}
SWAP(my_open, open)
static int my_openat(int d, const char *p, int flags, ...) {
    va_list l; va_start(l, flags); int mode = va_arg(l, int); va_end(l);
    note("files", "openat");
    return openat(d, p, flags, mode);
}
SWAP(my_openat, openat)
TRACE("files", int, stat, (const char *p, struct stat *s), (p, s))
TRACE("files", int, lstat, (const char *p, struct stat *s), (p, s))
TRACE("files", int, fstatat, (int d, const char *p, struct stat *s, int f), (d, p, s, f))
TRACE("files", int, access, (const char *p, int m), (p, m))
TRACE("files", int, mkdir, (const char *p, mode_t m), (p, m))
TRACE("files", int, rmdir, (const char *p), (p))
TRACE("files", int, unlink, (const char *p), (p))
TRACE("files", int, unlinkat, (int d, const char *p, int f), (d, p, f))
TRACE("files", int, rename, (const char *a, const char *b), (a, b))
TRACE("files", ssize_t, readlink, (const char *p, char *b, size_t n), (p, b, n))
TRACE("files", char *, realpath, (const char *p, char *b), (p, b))
TRACE("files", DIR *, opendir, (const char *p), (p))
TRACE("files", int, symlink, (const char *a, const char *b), (a, b))
TRACE("files", int, chmod, (const char *p, mode_t m), (p, m))
TRACE("files", int, fclonefileat, (int s, int d, const char *p, uint32_t f), (s, d, p, f))
TRACE("files", int, fcopyfile, (int a, int b, copyfile_state_t s, copyfile_flags_t f), (a, b, s, f))
TRACE("network", int, socket, (int a, int b, int c), (a, b, c))
TRACE("network", int, connect, (int s, const struct sockaddr *a, socklen_t n), (s, a, n))
TRACE("network", int, bind, (int s, const struct sockaddr *a, socklen_t n), (s, a, n))
TRACE("network", int, listen, (int s, int n), (s, n))
TRACE("network", int, accept, (int s, struct sockaddr *a, socklen_t *n), (s, a, n))
TRACE("network", ssize_t, send, (int s, const void *b, size_t n, int f), (s, b, n, f))
TRACE("network", ssize_t, recv, (int s, void *b, size_t n, int f), (s, b, n, f))
TRACE("network", ssize_t, sendto, (int s, const void *b, size_t n, int f, const struct sockaddr *a, socklen_t l), (s, b, n, f, a, l))
TRACE("network", ssize_t, recvfrom, (int s, void *b, size_t n, int f, struct sockaddr *a, socklen_t *l), (s, b, n, f, a, l))
TRACE("network", int, getaddrinfo, (const char *h, const char *s, const struct addrinfo *w, struct addrinfo **r), (h, s, w, r))
TRACE("processes", pid_t, fork, (void), ())
TRACE("processes", int, execvp, (const char *p, char *const a[]), (p, a))
TRACE("processes", int, posix_spawn, (pid_t *p, const char *f, const posix_spawn_file_actions_t *a, const posix_spawnattr_t *b, char *const c[], char *const e[]), (p, f, a, b, c, e))
TRACE("processes", int, posix_spawnp, (pid_t *p, const char *f, const posix_spawn_file_actions_t *a, const posix_spawnattr_t *b, char *const c[], char *const e[]), (p, f, a, b, c, e))
TRACE("processes", int, kill, (pid_t p, int s), (p, s))
// those that the runtime reads for itself
static char *my_getenv(const char *n) {
    if (strncmp(n, "FOGU_", 5) && strcmp(n, "RUST_MIN_STACK") && strcmp(n, "RUST_BACKTRACE")) note("environment", "getenv");
    return getenv(n);
}
SWAP(my_getenv, getenv)
TRACE("environment", int, setenv, (const char *n, const char *v, int o), (n, v, o))
TRACE("environment", int, unsetenv, (const char *n), (n))
TRACE("environment", char *, getcwd, (char *b, size_t n), (b, n))
TRACE("environment", int, chdir, (const char *p), (p))
TRACE("environment", pid_t, getpid, (void), ())
TRACE("clock", int, clock_gettime, (clockid_t c, struct timespec *t), (c, t))
TRACE("clock", int, gettimeofday, (struct timeval *t, void *z), (t, z))
TRACE("clock", uint64_t, mach_absolute_time, (void), ())
TRACE("environment", struct tm *, localtime_r, (const time_t *t, struct tm *r), (t, r))
TRACE("randomness", int, getentropy, (void *b, size_t n), (b, n))
TRACE("randomness", CCRNGStatus, CCRandomGenerateBytes, (void *b, size_t n), (b, n))
TRACE("randomness", void, arc4random_buf, (void *b, size_t n), (b, n))

__attribute__((constructor)) static void start(void) {
    const char *path = getenv("EFFECTS_TRACE");
    if (path) out = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0644);
}
