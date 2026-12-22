#include <limits.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int cpw_step = 0, cpw_fails = 0;
static void cpw_fail(const char *what, const char *detail) {
    cpw_fails++;
    printf("  \u2717 step %d: %s -- %s\n", cpw_step, what, detail && *detail ? detail : "false");
}
#define CHECK(e) do { if (!(e)) cpw_fail(#e, ""); } while (0)
#define CHECK_INT(a, b) do { long long cpw_a = (long long)(a), cpw_b = (long long)(b); if (cpw_a != cpw_b) { char cpw_d[128]; snprintf(cpw_d, sizeof cpw_d, "got %lld, expected %lld", cpw_a, cpw_b); cpw_fail(#a, cpw_d); } } while (0)
#define CHECK_DBL(a, b) do { double cpw_a = (a), cpw_b = (b); if (fabs(cpw_a - cpw_b) > 1e-6 * (fabs(cpw_b) > 1 ? fabs(cpw_b) : 1)) { char cpw_d[128]; snprintf(cpw_d, sizeof cpw_d, "got %g, expected %g", cpw_a, cpw_b); cpw_fail(#a, cpw_d); } } while (0)
#define CHECK_STR(a, b) do { const char *cpw_a = (a), *cpw_b = (b); if (!cpw_a || strcmp(cpw_a, cpw_b) != 0) { char cpw_d[320]; snprintf(cpw_d, sizeof cpw_d, "got \"%.140s\", expected \"%.140s\"", cpw_a ? cpw_a : "(NULL)", cpw_b); cpw_fail(#a, cpw_d); } } while (0)
