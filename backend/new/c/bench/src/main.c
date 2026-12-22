/* @ID@: benchmarks. Times two ways of doing the same job, several runs
   each, and prints the fastest. Built optimised (Release): timing a Debug
   build with the sanitizers on measures the sanitizers.

   The job here: add up an array, by index and by pointer, and find a
   number in it, one by one and by binary search. Put your own in. */
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static double now(void)
{
    struct timespec t;
    timespec_get(&t, TIME_UTC);
    return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

/* the best of several runs: the least disturbed by everything else */
#define BENCH(label, runs, expr)                                          \
    do {                                                                  \
        double best = 1e9;                                                \
        volatile long sink = 0; /* stops the compiler skipping the work */ \
        for (int r_ = 0; r_ < (runs); r_++) {                             \
            double t0 = now();                                            \
            sink += (expr);                                               \
            double dt = now() - t0;                                       \
            if (dt < best) best = dt;                                     \
        }                                                                 \
        printf("%-28s %10.3f ms\n", label, best * 1e3);                   \
        (void)sink;                                                       \
    } while (0)

static long sum_index(const int *a, size_t n) { long s = 0; for (size_t i = 0; i < n; i++) s += a[i]; return s; }
static long sum_pointer(const int *a, size_t n) { long s = 0; for (const int *p = a, *e = a + n; p < e; p++) s += *p; return s; }
static long find_linear(const int *a, size_t n, int x) { for (size_t i = 0; i < n; i++) if (a[i] == x) return (long)i; return -1; }
static long find_binary(const int *a, size_t n, int x)
{
    size_t lo = 0, hi = n;
    while (lo < hi) { size_t mid = lo + (hi - lo) / 2; if (a[mid] < x) lo = mid + 1; else hi = mid; }
    return lo < n && a[lo] == x ? (long)lo : -1;
}

int main(void)
{
    size_t n = 10 * 1000 * 1000;
    int *a = malloc(n * sizeof *a);
    if (!a) return 1;
    for (size_t i = 0; i < n; i++) a[i] = (int)(2 * i); /* sorted, so binary search works */
    BENCH("sum by index", 10, sum_index(a, n));
    BENCH("sum by pointer", 10, sum_pointer(a, n));
    BENCH("find, one by one", 10, find_linear(a, n, (int)(2 * (n - 1))));
    BENCH("find, binary search", 10, find_binary(a, n, (int)(2 * (n - 1))));
    free(a);
    return 0;
}
