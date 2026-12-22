/* Tests: each CHECK that fails prints where, and the program exits 1, which
 * is what CTest counts as a failure. F7 runs them. */
#include <stdio.h>

#include "@ID@.h"

static int failures = 0;
#define CHECK(expr) do { if (!(expr)) { ++failures; printf("%s:%d: FAILED: CHECK( %s )\n", __FILE__, __LINE__, #expr); } } while (0)

int main(void) {
    CHECK(@ID@_add(2, 3) == 5);
    CHECK(@ID@_add(-1, 1) == 0);
    if (failures == 0) printf("All tests passed\n");
    return failures ? 1 : 0;
}
