use std::io::{self, BufWriter, Read, Write};

fn solve(input: &mut std::str::SplitAsciiWhitespace, out: &mut impl Write) {
    let n: i64 = input.next().unwrap().parse().unwrap();
    writeln!(out, "{}", n).unwrap();
}

fn main() {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text).unwrap();
    let mut input = text.split_ascii_whitespace();
    let out = &mut BufWriter::new(io::stdout().lock());
    let test_cases = 1;
    // let test_cases: usize = input.next().unwrap().parse().unwrap();
    for _ in 0..test_cases {
        solve(&mut input, out);
    }
}
