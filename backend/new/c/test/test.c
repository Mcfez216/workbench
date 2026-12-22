/* Tests for @FUNCTION@. Each CHECK that fails says where; the program exits 1,
 * which is what CTest counts as a failure. */
#include <stdio.h>

@DECLARATION@

static int failures = 0;
#define CHECK(expr) do { if (!(expr)) { ++failures; printf("%s:%d: FAILED: CHECK( %s )\n", __FILE__, __LINE__, #expr); } } while (0)

int main(void) {
    /* one CHECK per thing @FUNCTION@ should do: the normal case, the edges (0, empty, negative, the biggest) */
    CHECK(1 == 1);   /* TODO: CHECK(@FUNCTION@(...) == ...); */
    if (failures == 0) printf("All tests passed\n");
    return failures ? 1 : 0;
}
