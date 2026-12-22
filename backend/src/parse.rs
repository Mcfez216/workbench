//! Tool output into a Problems list: compilers, linkers, CMake, test programs,
//! sanitizers, Rust. What each looks like:
//!
//! ```text
//!   g++ / clang++   file.cpp:12:5: error: expected ';' before 'return'
//!                   (the "note:" lines after an error are kept with it)
//!   ld              main.cpp:7:(.text+0x1a): undefined reference to `calc::add(int, int)'
//!   CMake           CMake Error at CMakeLists.txt:12 (add_executable):
//!   Catch2          /path/test_text_stats.cpp:14: FAILED:
//!   ASan / LSan     ==123==ERROR: AddressSanitizer: heap-use-after-free ...
//!                       #0 0x55d1 in main /path/scratch.cpp:9:12
//!   UBSan           /path/scratch.cpp:6:8: runtime error: signed integer overflow
//!   clang-tidy      same shape as the compiler, with [check-name] at the end
//!   cppcheck        our --template gives the compiler's shape too
//!   Open Watcom     hello.cpp(12): Error! E029: col(5) symbol 'x' has not been declared
//!   rustc / cargo   error[E0382]: borrow of moved value: `s`
//!                     --> src/main.rs:5:20       (the location is on the next lines)
//!                     = help: consider cloning the value
//!   Rust panics     thread 'main' panicked at src/main.rs:4:5:
//!                   index out of bounds: the len is 3 but the index is 7
//!                   (a failing #[test] panics the same way)
//! ```
//!
//! Most tools put a problem on one line. Some don't, and those are why
//! [`Parser`] remembers things between lines: [`Pending`] for a problem whose
//! next lines still belong to it, [`Report`] for a sanitizer's pages of stack
//! frames, `required` for g++'s template errors.

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Serialize;

use crate::paths;

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}
use Severity::{Error, Info, Warning};

/// One entry in the Problems list; its notes are the same shape, with less in
/// them. A field that is None is left out of the JSON.
#[derive(Serialize, Clone, Default, Debug)]
pub struct Problem {
    /// "" when the tool doesn't say where
    pub file: String,
    pub line: u64,
    pub col: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// rustc's E0382 and friends
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<Vec<Problem>>,
    /// Found by running the program, not by building it
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime: Option<bool>,
    /// The error was inside a library; this is the line of yours that led there
    #[serde(skip_serializing_if = "Option::is_none")]
    moved: Option<bool>,
    /// Which part of a sanitizer report a note is from
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<String>,
}

impl Problem {
    /// One that isn't from a tool's output
    pub fn error(file: &str, line: u64, message: &str, source: &str, why: Option<String>) -> Self {
        let at = Place { file: file.into(), line, col: 1 };
        let notes = why.map(|w| vec![Problem::note(Place { file: String::new(), line: 0, col: 0 }, w)]);
        Problem { notes, ..Problem::new(at, Error, message, source) }
    }
    /// The same one, found while your program ran
    pub fn while_running(mut self) -> Self {
        self.runtime = Some(true);
        self
    }
    fn new(at: Place, severity: Severity, message: impl Into<String>, source: &str) -> Self {
        Problem { severity: Some(severity), source: Some(source.into()), ..Problem::bare(at, message) }
    }
    /// A sanitizer's second stack: just a place and a sentence
    fn bare(at: Place, message: impl Into<String>) -> Self {
        Problem { file: at.file, line: at.line, col: at.col, message: message.into(), ..Problem::default() }
    }
    fn note(at: Place, message: impl Into<String>) -> Self {
        Problem { severity: Some(Info), ..Problem::bare(at, message) }
    }
    fn at_run_time(mut self) -> Self {
        self.runtime = Some(true);
        self
    }
    fn with_notes(mut self) -> Self {
        self.notes = Some(Vec::new());
        self
    }
    fn add_note(&mut self, note: Problem) {
        self.notes.get_or_insert_default().push(note);
    }

    /// Point an error inside a library at your line, and keep where the
    /// library tripped over it as the first note
    fn relocate(&mut self, to: Place) {
        let lib = Place { file: std::mem::take(&mut self.file), line: self.line, col: self.col };
        let message = format!("inside the library: {}:{}", paths::name(lib.file.as_ref()), lib.line);
        self.notes.get_or_insert_default().insert(0, Problem::note(lib, message));
        (self.file, self.line, self.col) = (to.file, to.line, to.col.max(1));
        self.moved = Some(true);
    }
}

#[derive(Clone, Default)]
struct Place {
    file: String,
    line: u64,
    col: u64,
}

/// A problem that the next lines may still add to. The numbers are indexes
/// into `Parser::problems`.
enum Pending {
    /// rustc's first line says what; "--> file:line:col" further down says
    /// where, and only then is there a problem to show
    Rust { severity: Severity, code: Option<String>, message: String, problem: Option<usize>, quoted: u64 },
    /// `taken`: how many lines have been added to the message
    Panic { problem: usize, taken: u8 },
    CMake { problem: usize, taken: u8 },
    Catch { problem: usize, taken: u8 },
}

/// A sanitizer's report: an error, then one or more stacks, of which only the
/// first frame in your own code matters
struct Report {
    /// ASan, LSan...
    kind: String,
    what: String,
    stage: String,
    problem: Option<usize>,
}

/// ThreadSanitizer's: two stacks, one for each thread's access
struct Race {
    what: String,
    /// in the second stack
    previous: bool,
    /// "write of size..., by thread T1"
    who: String,
    problem: Option<usize>,
}

pub struct Parser {
    /// Where relative names start. make goes in and out of folders.
    folders: Vec<PathBuf>,
    problems: Vec<Problem>,
    /// What to call the compiler (gcc, clang-tidy...)
    source: Option<String>,
    pending: Option<Pending>,
    report: Option<Report>,
    race: Option<Race>,
    /// g++'s last "required from here" in your code
    required: Option<Place>,
}

/// The patterns are JavaScript's, from parse.js. Here \d and \w would match
/// every script's digits and letters, and . would match \r: make them mean what
/// they mean there.
fn js(pattern: &str) -> Regex {
    let p = pattern.replace(r"\d", "[0-9]").replace(r"\w", "[0-9A-Za-z_]");
    Regex::new(&format!("(?R){p}")).expect("checked by the tests")
}

/// `NAME = "pattern";` a line each: compiled the first time it's used
macro_rules! patterns {
    ($($name:ident = $pattern:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| js($pattern));)*
        #[cfg(test)]
        fn compile_all() { $(LazyLock::force(&$name);)* }
    };
}
patterns! {
    COLOUR = r"\x1b\[[0-9;?]*[A-Za-z]";
    DIAG = r"^(.+?):(\d+):(?:(\d+):)?\s+(fatal error|error|warning|note|remark|style|performance|portability|information):\s+(.*)$";
    LD_REF = r"^(?:/usr/bin/)?(?:ld(?:\.\w+)?:\s+)?(/?[^\s:][^:]*?):(\d+):(?:\(.+?\):)?\s*(undefined reference to .*|multiple definition of .*)$";
    LD = r"^(?:/usr/bin/)?(?:ld(?:\.\w+)?|collect2):\s+(?:error:\s+)?(.*)$";
    LD_WORTH = r"undefined reference|multiple definition|cannot find";
    MAKE_IN = r"make(?:\[\d+\])?: Entering directory ['`](.*)'";
    MAKE_OUT = r"make(?:\[\d+\])?: Leaving directory";
    CMAKE = r"^CMake (Error|Warning)(?: \(dev\))? at (.+?):(\d+)(?: \((.+?)\))?:?\s*$";
    CMAKE_PLAIN = r"^CMake (Error|Warning)(?: \(dev\))?:\s*(.*)$";
    CMAKE_MORE = r"^\s{2,}\S";
    CATCH = r"^(.+?):(\d+): FAILED:\s*$";
    CATCH_RULE = r"^[-=.]{10,}";
    WATCOM = r"^(.+?)\((\d+)\): (Error|Warning|Note)! ([EWN]\d+): (?:col\((\d+)\) )?(.*)$";
    // g++'s template backtrace: the line in YOUR code that started it
    REQUIRED = r"^(.+?):(\d+):(\d+):\s+required (?:from|by) (here|.*)$";

    SAN = r"==\d+==\s*ERROR: (AddressSanitizer|LeakSanitizer|ThreadSanitizer|MemorySanitizer):\s*(.*)$";
    SAN_ADDRESS = r" on (unknown )?address 0x[0-9a-f]+.*$";
    SAN_SECTION = r"^(freed by thread|previously allocated by thread|allocated by thread)";
    SAN_ABORT = r"^==\d+==ABORTING";
    LEAK = r"^(Direct|Indirect) leak of (\d+) byte\(s\) in (\d+) object\(s\) allocated from:";
    FRAME = r"^\s*#(\d+) 0x[0-9a-f]+ in (.+?) (/[^\s:]+|[A-Za-z]:[\\/][^:]+):(\d+)(?::(\d+))?\s*$"; // or C:\...
    UBSAN = r"^(.+?):(\d+):(\d+): runtime error: (.*)$";
    RUNTIME_FILE = r"/_deps/|sanitizer_common|asan_|ubsan_|lsan_";

    TSAN = r"^WARNING: ThreadSanitizer: (.*?)(?: \(pid=\d+\))?\s*$";
    TSAN_FRAME = r"^\s*#(\d+) (.+?) (/[^\s:]+):(\d+)(?::(\d+))? \(";
    TSAN_ACCESS = r"^\s*(Read|Write|Atomic read|Atomic write) of size \d+ at 0x[0-9a-f]+ by (main thread|thread T\d+)";
    TSAN_PREVIOUS = r"^\s*Previous (read|write|atomic read|atomic write) of size \d+ at 0x[0-9a-f]+ by (main thread|thread T\d+)";
    TSAN_LOCATION = r"^\s*Location is (global|heap block|stack of (?:main )?thread)[^']*(?:'([^']+)')?";
    TSAN_RULE = r"^={10,}$";
    TSAN_OTHER = r"^\s+(Mutex|Thread|Location|#\d)";

    RUST = r"^(error|warning)(?:\[([EW]\d{4})\])?: (.*)$";
    RUST_AT = r"^\s*--> (.+?):(\d+):(\d+)\s*$";
    RUST_NOTE = r"^\s*= (note|help): (.*)$";
    RUST_HELP = r"^(help): (.*)$";
    RUST_QUOTED = r"^\s*(\d+)\s+\|";                     // " 3 |     let t = s;"
    RUST_LABEL = r"^\s*\|[\s|]*[-^]+\s+(\S.*)$";         // "  |         - value moved here"
    RUST_CARGO = r"^\s*(Compiling|Finished|Running|Checking|Building|warning: build failed|error: could not compile)";
    // Summary lines that look like diagnostics but point at nothing
    RUST_SUMMARY = r"^(aborting due to|could not compile|\d+ warnings? emitted|build failed|unused manifest key|Some errors have detailed explanations|For more information about this error|the lint level is defined)";
    // A panic inside the standard library (or a dependency) isn't your line
    RUST_SYSTEM = r"^(\w:)?/rustc/|/\.?rustup/|/\.?cargo/registry/";
    LIBRARY = r"^/usr/|/_deps/|/include/c\+\+/|/(llvm-mingw|w64devkit)/";
    PANIC = r"^thread '(.*?)'(?: \(\d+\))? panicked at (.+?):(\d+):(\d+):\s*$";
}

/// Part `i` of a match, or "" where that part wasn't there
fn part<'t>(m: &Captures<'t>, i: usize) -> &'t str {
    m.get(i).map_or("", |x| x.as_str())
}
/// The same as a number, or `or` where that part wasn't there
fn number(m: &Captures, i: usize, or: u64) -> u64 {
    m.get(i).map_or(or, |x| x.as_str().parse().unwrap_or(u64::MAX))
}

/// Where your bug isn't: the C++ library, and what CMake downloaded
fn system(file: &str) -> bool {
    // Windows: C:\...\llvm-mingw\include\c++\v1\map
    LIBRARY.is_match(&file.replace('\\', "/"))
}
/// Nor is it inside the sanitizer itself
fn your_frame(file: &str) -> bool {
    !system(file) && !RUNTIME_FILE.is_match(file)
}
fn error_or_warning(is_error: bool) -> Severity {
    if is_error { Error } else { Warning }
}

impl Parser {
    pub fn new(cwd: &str, source: Option<String>) -> Self {
        Parser {
            folders: vec![cwd.into()],
            problems: Vec::new(),
            source: source.filter(|s| !s.is_empty()),
            pending: None,
            report: None,
            race: None,
            required: None,
        }
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// A file as a tool wrote it, as a full path
    fn resolve(&self, file: &str) -> String {
        let here = self.folders.last().expect("the first one is never removed");
        paths::text(&paths::tidy(&here.join(file))) // join: a full path stays as it is
    }

    /// Parts `i` and `i + 1` of a match (and `i + 2`: the column, if any)
    fn place(&self, m: &Captures, i: usize) -> Place {
        Place { file: self.resolve(part(m, i)), line: number(m, i + 1, 0), col: number(m, i + 2, 1) }
    }

    fn push(&mut self, p: Problem) -> usize {
        self.problems.push(p);
        self.problems.len() - 1
    }

    /// Read one line
    pub fn line(&mut self, raw: &str) {
        let line = COLOUR.replace_all(raw, "");
        let line = line.strip_suffix('\r').unwrap_or(&line);

        if let Some(m) = MAKE_IN.captures(line) {
            self.folders.push(part(&m, 1).into());
            return;
        }
        if self.folders.len() > 1 && MAKE_OUT.is_match(line) {
            self.folders.pop();
            return;
        }
        // Each says whether the line was its own; the first to say yes ends it
        let _ = self.continues(line) || self.in_race(line) || self.in_report(line) || self.starts(line);
    }

    // ---- the next lines of a problem ----------------------------------------

    fn continues(&mut self, line: &str) -> bool {
        // Taken out, and put back only if it's still going
        let Some(mut pending) = self.pending.take() else { return false };
        let text = line.trim();
        let (mine, goes_on) = match &mut pending {
            Pending::Rust { .. } => {
                let mine = self.continues_rust(line, &mut pending);
                (mine, mine)
            }
            Pending::Panic { problem, taken } => {
                let note = line.starts_with("note: run with `RUST_BACKTRACE");
                if !text.is_empty() && !note && !line.starts_with("stack backtrace:") && *taken < 3 {
                    let join = if *taken > 0 { " / " } else { ": " };
                    self.problems[*problem].message += &format!("{join}{text}");
                    *taken += 1;
                    (true, true)
                } else {
                    (text.is_empty() || line.starts_with("note: run with"), false)
                }
            }
            Pending::CMake { problem, taken } => {
                if *taken < 3 && CMAKE_MORE.is_match(line) {
                    let join = if *taken > 0 { " " } else { ": " };
                    self.problems[*problem].message += &format!("{join}{text}");
                    *taken += 1;
                    (true, true)
                } else {
                    let not_yet = text.is_empty() && *taken == 0;
                    (not_yet, not_yet)
                }
            }
            Pending::Catch { problem, taken } => {
                if !text.is_empty() && *taken < 4 && !CATCH_RULE.is_match(line) {
                    let join = if *taken > 0 { " " } else { ": " };
                    let text = if text == "with expansion:" { "→" } else { text };
                    self.problems[*problem].message += &format!("{join}{text}");
                    *taken += 1;
                    (true, true)
                } else {
                    let not_yet = text.is_empty() && *taken == 0;
                    (not_yet, not_yet)
                }
            }
        };
        if goes_on {
            self.pending = Some(pending);
        }
        mine
    }

    fn continues_rust(&mut self, line: &str, pending: &mut Pending) -> bool {
        let Pending::Rust { severity, code, message, problem, quoted } = pending else { return false };
        let Some(i) = *problem else {
            // Still looking for where it is
            if let Some(m) = RUST_AT.captures(line) {
                let source = match (&code, &self.source) {
                    (Some(c), _) => format!("rustc {c}"),
                    (None, Some(s)) => s.clone(),
                    (None, None) => "rustc".into(),
                };
                let mut p = Problem::new(self.place(&m, 1), *severity, message.clone(), &source).with_notes();
                p.code = code.clone();
                *problem = Some(self.push(p));
                return true;
            }
            return !ends_rust(line);
        };
        let p = &mut self.problems[i];
        if let Some(m) = RUST_NOTE.captures(line).or_else(|| RUST_HELP.captures(line)) {
            p.add_note(Problem::note(Place::default(), format!("{}: {}", part(&m, 1), part(&m, 2))));
            return true;
        }
        // The source lines rustc quotes, and its labels under them: "value
        // moved here" on line 3 becomes a note pointing at line 3
        if let Some(m) = RUST_QUOTED.captures(line) {
            *quoted = number(&m, 1, 0);
            return true;
        }
        if *quoted != 0
            && let Some(m) = RUST_LABEL.captures(line)
            && !part(&m, 1).starts_with("help: ")
        {
            let label = part(&m, 1);
            if !(*quoted == p.line && label == p.message) {
                p.add_note(Problem::note(Place { file: p.file.clone(), line: *quoted, col: 1 }, label));
            }
            return true;
        }
        !ends_rust(line)
    }

    // ---- sanitizer reports --------------------------------------------------

    /// ThreadSanitizer: the access that raced is your line, the other a note
    fn in_race(&mut self, line: &str) -> bool {
        if let Some(m) = TSAN.captures(line) {
            self.race = Some(Race { what: part(&m, 1).into(), previous: false, who: String::new(), problem: None });
            return true;
        }
        let Some(race) = &mut self.race else { return false };
        if let Some(m) = TSAN_ACCESS.captures(line) {
            race.previous = false;
            race.who = format!("{} in {}", part(&m, 1).to_lowercase(), part(&m, 2));
            return true;
        }
        if let Some(m) = TSAN_PREVIOUS.captures(line) {
            race.previous = true;
            race.who = format!("{} in {}", part(&m, 1), part(&m, 2));
            return true;
        }
        if let Some(m) = TSAN_LOCATION.captures(line) {
            let name = part(&m, 2);
            if let Some(i) = race.problem
                && !matches!(name, "" | "<null>")
            {
                self.problems[i].message += &format!(": the variable {name}");
            }
            return true;
        }
        let frame = TSAN_FRAME.captures(line);
        if let Some(m) = &frame
            && your_frame(part(m, 3))
        {
            let at = Place { file: part(m, 3).into(), line: number(m, 4, 0), col: number(m, 5, 1) };
            let (who, func) = (&race.who, part(m, 2));
            match race.problem {
                None if !race.previous => {
                    let message = format!("TSan: {} (a {who}, in {func})", race.what);
                    self.problems.push(Problem::new(at, Error, message, "tsan").at_run_time().with_notes());
                    race.problem = Some(self.problems.len() - 1);
                }
                Some(i) if race.previous && self.problems[i].notes.as_ref().is_none_or(Vec::is_empty) => {
                    self.problems[i].add_note(Problem::bare(at, format!("the other access: a {who} (in {func})")));
                }
                _ => {}
            }
            return true;
        }
        if line.starts_with("SUMMARY: ThreadSanitizer") || race.problem.is_some() && TSAN_RULE.is_match(line.trim()) {
            self.race = None;
            return true;
        }
        frame.is_some() || line.trim().is_empty() || TSAN_OTHER.is_match(line)
    }

    /// AddressSanitizer and its relatives: the error, then a stack, then
    /// perhaps where the memory was freed and where it was allocated
    fn in_report(&mut self, line: &str) -> bool {
        if let Some(m) = SAN.captures(line) {
            let kind = match part(&m, 1) {
                "AddressSanitizer" => "ASan".into(),
                "LeakSanitizer" => "LSan".into(),
                other => other.replace("Sanitizer", "San"),
            };
            let what = SAN_ADDRESS.replace(part(&m, 2), "");
            let what = if what == "detected memory leaks" { "memory leak".into() } else { what };
            self.report = Some(Report { kind, what: what.into(), stage: "main".into(), problem: None });
            return true;
        }
        let Some(report) = &mut self.report else { return false };
        if let Some(m) = LEAK.captures(line) {
            report.what = format!("{} leak of {} bytes", part(&m, 1).to_lowercase(), part(&m, 2));
            report.stage = "main".into();
            report.problem = None; // each leak is a problem of its own
            return true;
        }
        if let Some(m) = SAN_SECTION.captures(line) {
            report.stage = part(&m, 1).into();
            return true;
        }
        if let Some(m) = FRAME.captures(line)
            && your_frame(part(&m, 3))
        {
            let at = Place { file: part(&m, 3).into(), line: number(&m, 4, 0), col: number(&m, 5, 1) };
            let func = part(&m, 2);
            let main = report.stage == "main";
            match report.problem {
                None if main => {
                    let message = format!("{}: {} (in {func})", report.kind, report.what);
                    let p = Problem::new(at, Error, message, &report.kind.to_lowercase()).at_run_time().with_notes();
                    self.problems.push(p);
                    report.problem = Some(self.problems.len() - 1);
                }
                Some(i) if !main => {
                    let p = &mut self.problems[i];
                    if !p.notes.iter().flatten().any(|n| n.stage.as_ref() == Some(&report.stage)) {
                        let what = if report.stage == "freed by thread" { "freed here" } else { "allocated here" };
                        let mut note = Problem::bare(at, format!("{what} (in {func})"));
                        note.stage = Some(report.stage.clone());
                        p.add_note(note);
                    }
                }
                _ => {}
            }
            return true;
        }
        if SAN_ABORT.is_match(line) {
            self.report = None;
            return true;
        }
        line.starts_with("SUMMARY: ")
    }

    // ---- a problem's first line ---------------------------------------------

    fn starts(&mut self, line: &str) -> bool {
        if let Some(m) = PANIC.captures(line) {
            let mut at = self.place(&m, 2);
            if RUST_SYSTEM.is_match(&at.file.replace('\\', "/")) {
                at.file.clear();
            }
            let message = match part(&m, 1) {
                "main" | "<unnamed>" => "panicked".into(),
                test => format!("test {test} panicked"),
            };
            let problem = self.push(Problem::new(at, Error, message, "panic").at_run_time());
            self.pending = Some(Pending::Panic { problem, taken: 0 });
        } else if let Some(m) = RUST.captures(line) {
            if !RUST_SUMMARY.is_match(part(&m, 3)) {
                self.pending = Some(Pending::Rust {
                    severity: error_or_warning(part(&m, 1) == "error"),
                    code: m.get(2).map(|c| c.as_str().into()),
                    message: part(&m, 3).into(),
                    problem: None,
                    quoted: 0,
                });
            }
        } else if let Some(m) = UBSAN.captures(line) {
            let p = Problem::new(self.place(&m, 1), Error, format!("UBSan: {}", part(&m, 4)), "ubsan");
            self.push(p.at_run_time());
        } else if let Some(m) = CATCH.captures(line) {
            let at = Place { col: 1, file: self.resolve(part(&m, 1)), line: number(&m, 2, 0) };
            let problem = self.push(Problem::new(at, Error, "test failed", "test"));
            self.pending = Some(Pending::Catch { problem, taken: 0 });
        } else if let Some(m) = CMAKE.captures(line) {
            let at = Place { col: 1, file: self.resolve(part(&m, 2)), line: number(&m, 3, 0) };
            self.cmake(at, part(&m, 1), part(&m, 4), 0);
        } else if let Some(m) = CMAKE_PLAIN.captures(line) {
            let taken = u8::from(!part(&m, 2).is_empty());
            self.cmake(Place::default(), part(&m, 1), part(&m, 2), taken);
        } else if let Some(m) = WATCOM.captures(line) {
            let at = Place { col: number(&m, 5, 1), file: self.resolve(part(&m, 1)), line: number(&m, 2, 0) };
            let severity = match part(&m, 3) {
                "Error" => Error,
                "Warning" => Warning,
                _ => Info,
            };
            self.push(Problem::new(at, severity, format!("{}: {}", part(&m, 4), part(&m, 6)), "watcom"));
        } else if let Some(m) = REQUIRED.captures(line) {
            let at = self.place(&m, 1);
            if !system(&at.file) {
                self.required = Some(at);
            }
        } else if let Some(m) = DIAG.captures(line).filter(|_| !line.starts_with("In file included from") && !line.starts_with(char::is_whitespace)) {
            self.compiler(&m);
        } else if let Some(m) = LD_REF.captures(line) {
            let at = Place { col: 1, file: self.resolve(part(&m, 1)), line: number(&m, 2, 0) };
            self.push(Problem::new(at, Error, part(&m, 3), "ld"));
        } else if let Some(m) = LD.captures(line).filter(|m| LD_WORTH.is_match(part(m, 1))) {
            self.push(Problem::new(Place::default(), Error, part(&m, 1), "ld"));
        } else {
            return false;
        }
        true
    }

    fn cmake(&mut self, at: Place, kind: &str, message: &str, taken: u8) {
        let message = if message.is_empty() { format!("CMake {}", kind.to_lowercase()) } else { message.into() };
        let problem = self.push(Problem::new(at, error_or_warning(kind == "Error"), message, "cmake"));
        self.pending = Some(Pending::CMake { problem, taken });
    }

    /// file:line:col: error: message, from gcc, clang, clang-tidy and cppcheck
    fn compiler(&mut self, m: &Captures) {
        let severity = match part(m, 4) {
            "fatal error" | "error" => Error,
            "note" | "remark" | "information" => Info,
            _ => Warning,
        };
        let at = self.place(m, 1);
        let source = self.source.as_deref().unwrap_or("compiler");
        let mut p = Problem::new(at.clone(), severity, part(m, 5), source);

        // A template error comes with a page of notes; keep them with the error
        // they explain instead of flooding the list
        if part(m, 4) == "note"
            && let Some(last) = self.problems.last_mut().filter(|l| l.severity != Some(Info) && l.runtime.is_none())
        {
            // clang: "in instantiation of ... requested here", in your code
            let led_here = system(&last.file) && !system(&at.file) && p.message.contains("requested here") && last.moved.is_none();
            last.add_note(p);
            if led_here {
                last.relocate(at);
            }
            return;
        }
        // g++: the error is inside the library, but "required from here" (just
        // before it) says which line of yours asked for it
        let required = self.required.take();
        if severity != Info
            && system(&p.file)
            && let Some(yours) = required
        {
            p.relocate(yours);
        }
        self.push(p);
    }
}

/// Is this the start of something else, after rustc's lines about one error?
fn ends_rust(line: &str) -> bool {
    RUST.is_match(line) || PANIC.is_match(line) || RUST_CARGO.is_match(line)
}

pub fn saved_output(cwd: &str) -> ExitCode {
    let mut bytes = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut bytes) {
        eprintln!("mhde-backend: {e}");
        return ExitCode::FAILURE;
    }
    let mut parser = Parser::new(cwd, None);
    for line in String::from_utf8_lossy(&bytes).split('\n') {
        parser.line(line);
    }
    println!("{}", serde_json::json!(parser.problems()));
    ExitCode::SUCCESS
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
