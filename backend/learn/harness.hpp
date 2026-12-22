#include <climits>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <sstream>
#include <string>
#include <vector>
static int cpw_step = 0, cpw_fails = 0;
static void cpw_fail(const std::string& what, const std::string& detail) {
    cpw_fails++;
    std::printf("  \u2717 step %d: %s -- %s\n", cpw_step, what.c_str(), detail.empty() ? "false" : detail.c_str());
}
template <class T> static std::string cpw_show(const std::vector<T>& v) {
    std::ostringstream o; o << '{';
    for (std::size_t i = 0; i < v.size(); ++i) o << (i ? ", " : "") << v[i];
    o << '}'; return o.str();
}
#define CHECK(e) do { if (!(e)) cpw_fail(#e, ""); } while (0)
#define CHECK_INT(a, b) do { long long cpw_a = (long long)(a), cpw_b = (long long)(b); if (cpw_a != cpw_b) cpw_fail(#a, "got " + std::to_string(cpw_a) + ", expected " + std::to_string(cpw_b)); } while (0)
#define CHECK_DBL(a, b) do { double cpw_a = (a), cpw_b = (b); if (std::fabs(cpw_a - cpw_b) > 1e-6 * (std::fabs(cpw_b) > 1 ? std::fabs(cpw_b) : 1)) cpw_fail(#a, "got " + std::to_string(cpw_a) + ", expected " + std::to_string(cpw_b)); } while (0)
#define CHECK_STR(a, b) do { std::string cpw_a = (a), cpw_b = (b); if (cpw_a != cpw_b) cpw_fail(#a, "got \"" + cpw_a + "\", expected \"" + cpw_b + "\""); } while (0)
#define CHECK_VEC(a, b) do { auto cpw_a = (a); auto cpw_b = (b); if (cpw_a != cpw_b) cpw_fail(#a, "got " + cpw_show(cpw_a) + ", expected " + cpw_show(cpw_b)); } while (0)
