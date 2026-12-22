// Tests: each CHECK that fails prints where, and the program exits 1, which
// is what CTest counts as a failure. F7 runs them.
#include <iostream>

#include "@ID@.hpp"

static int failures = 0;
#define CHECK(expr) do { if (!(expr)) { ++failures; std::cout << __FILE__ << ':' << __LINE__ << ": FAILED: CHECK( " #expr " )\n"; } } while (0)

int main() {
    CHECK(@ID@::add(2, 3) == 5);
    CHECK(@ID@::add(-1, 1) == 0);
    if (failures == 0) std::cout << "All tests passed\n";
    return failures ? 1 : 0;
}
