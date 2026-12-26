// Ends a program between any two steps that change a disk, for crash_trials.py. It is put into the program with
// DYLD_INSERT_LIBRARIES, so that the program itself has nothing for it. STOP_AT is the step that doesn't happen any
// more, and STEPS_TO is where the number of steps goes when the program ends by itself.
#include <copyfile.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/attr.h>
#include <sys/clonefile.h>
#include <sys/stat.h>
#include <sys/uio.h>
#include <sys/xattr.h>
#include <unistd.h>

static atomic_long g_steps;
static long g_stop;

__attribute__((constructor)) static void begin(void) {
    const char *stop = getenv("STOP_AT");
    g_stop = stop ? atol(stop) : 0;
}
__attribute__((destructor)) static void finish(void) {
    const char *to = getenv("STEPS_TO");
    long steps = atomic_load(&g_steps);
    // This file is no step of the program's.
    g_stop = 0;
    FILE *file = to ? fopen(to, "w") : NULL;
    if (!file) return;
    fprintf(file, "%ld\n", steps);
    fclose(file);
}
static void step(void) {
    // Nothing runs after this, not even another thread's step.
    if (atomic_fetch_add(&g_steps, 1) + 1 == g_stop) kill(getpid(), SIGKILL);
}
static void step_on(int file) {
    struct stat it;
    if (fstat(file, &it) == 0 && (S_ISREG(it.st_mode) || S_ISDIR(it.st_mode))) step();
}

#define SWAP(new, old) \
    __attribute__((used, section("__DATA,__interpose"))) static struct { const void *a, *b; } swap_##new = {(const void *)new, (const void *)old}
#define STEP(name, parameters, arguments) \
    static int my_##name parameters { step(); return name arguments; } \
    SWAP(my_##name, name)
#define STEP_ON(type, name, parameters, arguments) \
    static type my_##name parameters { step_on(file); return name arguments; } \
    SWAP(my_##name, name)

STEP(rename, (const char *a, const char *b), (a, b));
STEP(renameat, (int x, const char *a, int y, const char *b), (x, a, y, b));
STEP(renamex_np, (const char *a, const char *b, unsigned how), (a, b, how));
STEP(renameatx_np, (int x, const char *a, int y, const char *b, unsigned how), (x, a, y, b, how));
STEP(unlink, (const char *a), (a));
STEP(unlinkat, (int x, const char *a, int how), (x, a, how));
STEP(rmdir, (const char *a), (a));
STEP(mkdir, (const char *a, mode_t mode), (a, mode));
STEP(mkdirat, (int x, const char *a, mode_t mode), (x, a, mode));
STEP(link, (const char *a, const char *b), (a, b));
STEP(linkat, (int x, const char *a, int y, const char *b, int how), (x, a, y, b, how));
STEP(symlink, (const char *a, const char *b), (a, b));
STEP(symlinkat, (const char *a, int x, const char *b), (a, x, b));
STEP(clonefile, (const char *a, const char *b, uint32_t how), (a, b, how));
STEP(clonefileat, (int x, const char *a, int y, const char *b, uint32_t how), (x, a, y, b, how));
STEP(fclonefileat, (int x, int y, const char *b, uint32_t how), (x, y, b, how));
STEP(chmod, (const char *a, mode_t mode), (a, mode));
STEP(lchmod, (const char *a, mode_t mode), (a, mode));
STEP(fchmod, (int x, mode_t mode), (x, mode));
STEP(fchmodat, (int x, const char *a, mode_t mode, int how), (x, a, mode, how));
STEP(chflags, (const char *a, unsigned flags), (a, flags));
STEP(lchflags, (const char *a, unsigned flags), (a, flags));
STEP(fchflags, (int x, unsigned flags), (x, flags));
STEP(setxattr, (const char *a, const char *n, const void *v, size_t s, uint32_t p, int how), (a, n, v, s, p, how));
STEP(fsetxattr, (int x, const char *n, const void *v, size_t s, uint32_t p, int how), (x, n, v, s, p, how));
STEP(removexattr, (const char *a, const char *n, int how), (a, n, how));
STEP(fremovexattr, (int x, const char *n, int how), (x, n, how));
STEP(setattrlist, (const char *a, void *l, void *b, size_t s, uint32_t how), (a, l, b, s, how));
STEP(fsetattrlist, (int x, void *l, void *b, size_t s, uint32_t how), (x, l, b, s, how));
STEP(setattrlistat, (int x, const char *a, void *l, void *b, size_t s, uint32_t how), (x, a, l, b, s, how));
STEP(truncate, (const char *a, off_t size), (a, size));
STEP_ON(int, ftruncate, (int file, off_t size), (file, size));
STEP_ON(ssize_t, write, (int file, const void *b, size_t s), (file, b, s));
STEP_ON(ssize_t, pwrite, (int file, const void *b, size_t s, off_t at), (file, b, s, at));
STEP_ON(ssize_t, writev, (int file, const struct iovec *v, int n), (file, v, n));

extern ssize_t write_quick(int, const void *, size_t) __asm("_write$NOCANCEL");
extern ssize_t pwrite_quick(int, const void *, size_t, off_t) __asm("_pwrite$NOCANCEL");
STEP_ON(ssize_t, write_quick, (int file, const void *b, size_t s), (file, b, s));
STEP_ON(ssize_t, pwrite_quick, (int file, const void *b, size_t s, off_t at), (file, b, s, at));

#define MAKES (O_CREAT | O_TRUNC)
#define MODE(how, last) \
    int mode = 0; \
    va_list more; \
    va_start(more, last); \
    if ((how) & O_CREAT) mode = va_arg(more, int); \
    va_end(more); \
    if ((how) & MAKES) step()
extern int open_quick(const char *, int, ...) __asm("_open$NOCANCEL");
extern int openat_quick(int, const char *, int, ...) __asm("_openat$NOCANCEL");
static int my_open(const char *a, int how, ...) { MODE(how, how); return open(a, how, mode); }
static int my_openat(int x, const char *a, int how, ...) { MODE(how, how); return openat(x, a, how, mode); }
static int my_open_quick(const char *a, int how, ...) { MODE(how, how); return open_quick(a, how, mode); }
static int my_openat_quick(int x, const char *a, int how, ...) { MODE(how, how); return openat_quick(x, a, how, mode); }
SWAP(my_open, open);
SWAP(my_openat, openat);
SWAP(my_open_quick, open_quick);
SWAP(my_openat_quick, openat_quick);

// A helper goes on for a while when the program is gone.
static int my_spawn(pid_t *p, const char *a, const posix_spawn_file_actions_t *f, const posix_spawnattr_t *t,
                    char *const *v, char *const *e) {
    int why = posix_spawn(p, a, f, t, v, e);
    step();
    return why;
}
SWAP(my_spawn, posix_spawn);
