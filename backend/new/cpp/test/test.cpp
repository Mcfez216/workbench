// Tests for @FUNCTION@. Each CHECK that fails says where; the program exits 1,
// which is what CTest counts as a failure.
#include <iostream>

@DECLARATION@

static int failures = 0;
#define CHECK(expr) do { if (!(expr)) { ++failures; std::cout << __FILE__ << ':' << __LINE__ << ": FAILED: CHECK( " #expr " )\n"; } } while (0)

int main() {
    // one CHECK per thing @FUNCTION@ should do: the normal case, the edges (0, empty, negative, the biggest)
    CHECK(1 == 1);   // TODO: CHECK(@FUNCTION@(...) == ...);
    if (failures == 0) std::cout << "All tests passed\n";
    return failures ? 1 : 0;
}
