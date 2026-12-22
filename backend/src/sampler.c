/*
 * MHDE's profiler, on Linux: loaded into your program (LD_PRELOAD), it notes
 * where the program is about a thousand times per second of processor time.
 * The notes go to a file that's mapped into memory, so they're there however
 * the program ends.
 *
 * The file (see sampling.rs), in native 64-bit numbers:
 *   0       how many notes, then the processor time used so far (ns)
 *   64      text: a line per loaded file, "bias start end path"
 *   65536   the notes, NOTE numbers each: how many addresses, then those,
 *           from where the program is outwards
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <link.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#include <unwind.h>

#define NOTE 128
#define NOTES 40000
#define TEXT_AT 64
#define NOTES_AT 65536

static uint64_t *file;

struct walk {
    uint64_t *note;
    int started;
};

static _Unwind_Reason_Code step(struct _Unwind_Context *context, void *arg)
{
    struct walk *w = arg;
    int before = 0;
    uintptr_t ip = _Unwind_GetIPInfo(context, &before);
    /* the first frames are this handler's: the one the signal interrupted is
       the first whose address is the instruction itself */
    if (before)
        w->started = 1;
    if (!w->started)
        return _URC_NO_REASON;
    if (!ip || w->note[0] == NOTE - 1)
        return _URC_END_OF_STACK;
    /* a return address is after the call: the call is the line we want */
    w->note[++w->note[0]] = ip - !before;
    return _URC_NO_REASON;
}

static void tick(int signal)
{
    int saved = errno;
    uint64_t n = __atomic_fetch_add(&file[0], 1, __ATOMIC_RELAXED);
    struct timespec used;
    (void)signal;
    if (n < NOTES) {
        struct walk w = { file + NOTES_AT / 8 + n * NOTE, 0 };
        _Unwind_Backtrace(step, &w);
    }
    if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &used) == 0)
        file[1] = (uint64_t)used.tv_sec * 1000000000u + (uint64_t)used.tv_nsec;
    errno = saved;
}

static int loaded(struct dl_phdr_info *info, size_t size, void *arg)
{
    size_t *at = arg;
    uintptr_t start = UINTPTR_MAX, end = 0;
    (void)size;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const ElfW(Phdr) *p = &info->dlpi_phdr[i];
        if (p->p_type != PT_LOAD)
            continue;
        if (info->dlpi_addr + p->p_vaddr < start)
            start = info->dlpi_addr + p->p_vaddr;
        if (info->dlpi_addr + p->p_vaddr + p->p_memsz > end)
            end = info->dlpi_addr + p->p_vaddr + p->p_memsz;
    }
    int left = (int)(NOTES_AT - TEXT_AT - *at);
    int n = snprintf((char *)file + TEXT_AT + *at, (size_t)left, "%lx %lx %lx %s\n",
                     (unsigned long)info->dlpi_addr, (unsigned long)start, (unsigned long)end, info->dlpi_name);
    if (n < left)
        *at += (size_t)n;
    return n >= left;
}

static _Unwind_Reason_Code nothing(struct _Unwind_Context *context, void *arg)
{
    (void)context, (void)arg;
    return _URC_NO_REASON;
}

__attribute__((constructor)) static void start(void)
{
    const char *path = getenv("MHDE_SAMPLES");
    size_t size = NOTES_AT + (size_t)NOTES * NOTE * 8, at = 0;
    /* only this program: not the ones it starts */
    unsetenv("LD_PRELOAD");
    if (!path)
        return;
    int fd = open(path, O_RDWR | O_CLOEXEC);
    unsetenv("MHDE_SAMPLES");
    if (fd < 0)
        return;
    if (ftruncate(fd, (off_t)size) == 0) {
        void *m = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        file = m == MAP_FAILED ? NULL : m;
    }
    close(fd);
    if (!file)
        return;
    dl_iterate_phdr(loaded, &at);
    /* the first walk sets things up, which a signal handler may not do */
    _Unwind_Backtrace(nothing, NULL);

    struct sigaction act = { .sa_handler = tick, .sa_flags = SA_RESTART | SA_ONSTACK };
    sigemptyset(&act.sa_mask);
    /* not quite 1 ms, so as not to keep step with something periodic */
    struct itimerval every = { { 0, 997 }, { 0, 997 } };
    if (sigaction(SIGPROF, &act, NULL) == 0)
        setitimer(ITIMER_PROF, &every, NULL);
}
