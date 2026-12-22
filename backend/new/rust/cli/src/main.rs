//! @PACKAGE@: a command-line tool. Prints files (or standard input), with
//! options. A starting point: change what it does to each line.
//!
//!   @PACKAGE@ [-n] [-u] [FILE...]
//!     -n   number the lines
//!     -u   capitals
//!     -h   help;  --version  the version
//!
//! Errors go to standard error, with exit code 1 (a file that can't be read)
//! or 2 (a wrong option). No libraries: when you want more, the clap crate
//! (Tools → Add a library) writes the option parsing for you.
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

#[derive(Default)]
struct Options {
    number_lines: bool,
    upper: bool,
    files: Vec<String>,
}

const USAGE: &str = "usage: @PACKAGE@ [-n] [-u] [FILE...]\n  -n  number the lines\n  -u  capitals";

enum Parsed {
    Run(Options),
    Exit(u8),
}

fn parse(args: &[String]) -> Parsed {
    let mut o = Options::default();
    let mut i = 0;
    while i < args.len() && args[i].len() > 1 && args[i].starts_with('-') {
        match args[i].as_str() {
            "--help" => {
                println!("{USAGE}");
                return Parsed::Exit(0);
            }
            "--version" => {
                println!("@PACKAGE@ 0.1.0");
                return Parsed::Exit(0);
            }
            flags => {
                for c in flags.chars().skip(1) {
                    match c {
                        'n' => o.number_lines = true,
                        'u' => o.upper = true,
                        'h' => {
                            println!("{USAGE}");
                            return Parsed::Exit(0);
                        }
                        _ => {
                            eprintln!("@PACKAGE@: unknown option -{c}\n{USAGE}");
                            return Parsed::Exit(2);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    o.files = args[i..].to_vec();
    Parsed::Run(o)
}

fn process(input: impl BufRead, o: &Options, out: &mut impl Write) -> io::Result<()> {
    for (n, line) in input.lines().enumerate() {
        let line = line?;
        let line = if o.upper { line.to_uppercase() } else { line };
        if o.number_lines {
            write!(out, "{:6}  ", n + 1)?;
        }
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o = match parse(&args) {
        Parsed::Run(o) => o,
        Parsed::Exit(code) => return ExitCode::from(code),
    };
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    if o.files.is_empty() {
        let _ = process(io::stdin().lock(), &o, &mut out);
        return ExitCode::SUCCESS;
    }
    let mut status = 0;
    for name in &o.files {
        match std::fs::File::open(name) {
            Ok(f) => {
                let _ = process(io::BufReader::new(f), &o, &mut out);
            }
            Err(e) => {
                eprintln!("@PACKAGE@: {name}: can't open it ({e})");
                status = 1;
            }
        }
    }
    ExitCode::from(status)
}
