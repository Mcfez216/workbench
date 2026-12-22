//! @PACKAGE@: benchmarks. Times two ways of doing the same job, several runs
//! each, and prints the fastest. Run it optimised: cargo run --release
//! (a debug build checks every index and overflow, and measures that).
//!
//! The jobs here: a Vec against a LinkedList for adding up, and a
//! BTreeMap against a HashMap for lookups. Put your own in.
use std::collections::{BTreeMap, HashMap, LinkedList};
use std::hint::black_box;
use std::time::Instant;

/// The best of several runs: the least disturbed by everything else.
/// black_box stops the compiler working the answer out ahead of time.
fn bench(label: &str, runs: u32, mut job: impl FnMut() -> u64) {
    let mut best = f64::MAX;
    for _ in 0..runs {
        let t0 = Instant::now();
        black_box(job());
        best = best.min(t0.elapsed().as_secs_f64() * 1e3);
    }
    println!("{label:<30} {best:>10.3} ms");
}

fn main() {
    if cfg!(debug_assertions) {
        println!("(a debug build: use cargo run --release for real numbers)\n");
    }
    let n = 2_000_000u64;
    let v: Vec<u64> = (0..n).collect();
    let l: LinkedList<u64> = v.iter().copied().collect();
    bench("sum a Vec", 10, || black_box(&v).iter().sum());
    bench("sum a LinkedList", 10, || black_box(&l).iter().sum());

    let bt: BTreeMap<u64, u64> = (0..200_000).map(|i| (i, i)).collect();
    let hm: HashMap<u64, u64> = (0..200_000).map(|i| (i, i)).collect();
    bench("200k lookups, BTreeMap", 10, || (0..200_000).map(|i| bt[&black_box(i)]).sum());
    bench("200k lookups, HashMap", 10, || (0..200_000).map(|i| hm[&black_box(i)]).sum());
}
