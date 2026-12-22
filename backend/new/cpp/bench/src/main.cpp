// @ID@: benchmarks. Times two ways of doing the same job, several runs
// each, and prints the fastest. Built optimised (Release): timing a Debug
// build with the sanitizers on measures the sanitizers.
//
// The jobs here: std::vector against std::list for adding up, and
// std::map against std::unordered_map for lookups. Put your own in.
#include <chrono>
#include <cstdio>
#include <list>
#include <map>
#include <numeric>
#include <unordered_map>
#include <vector>

// the best of several runs: the least disturbed by everything else
template <class F>
void bench(const char* label, int runs, F job)
{
    using clock = std::chrono::steady_clock;
    double best = 1e9;
    volatile long long sink = 0;   // stops the compiler skipping the work
    for (int r = 0; r < runs; ++r) {
        auto t0 = clock::now();
        sink = sink + job();
        double dt = std::chrono::duration<double, std::milli>(clock::now() - t0).count();
        if (dt < best) best = dt;
    }
    std::printf("%-30s %10.3f ms\n", label, best);
}

int main()
{
    const int n = 2'000'000;
    std::vector<int> v(n);
    std::iota(v.begin(), v.end(), 0);
    std::list<int> l(v.begin(), v.end());
    bench("sum a vector", 10, [&] { return std::accumulate(v.begin(), v.end(), 0LL); });
    bench("sum a list", 10, [&] { return std::accumulate(l.begin(), l.end(), 0LL); });

    std::map<int, int> m;
    std::unordered_map<int, int> um;
    for (int i = 0; i < 200'000; ++i) { m[i] = i; um[i] = i; }
    bench("200k lookups, std::map", 10, [&] { long long s = 0; for (int i = 0; i < 200'000; ++i) s += m.find(i)->second; return s; });
    bench("200k lookups, unordered_map", 10, [&] { long long s = 0; for (int i = 0; i < 200'000; ++i) s += um.find(i)->second; return s; });
}
