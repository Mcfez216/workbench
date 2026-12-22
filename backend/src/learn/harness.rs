//! The program an exercise's tests run in, and reading what it says.
//!
//! C and C++: your file and one with a function per step (`harness.h`, or
//! `.hpp`, has the CHECK macros). Rust: your file is pulled into a test
//! program with `include!`, so the compiler's messages are about your own
//! lines, and each step is a `#[test]`.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::exercises::Exercise;

/// One check that didn't pass
#[derive(Serialize, Debug, PartialEq)]
pub struct Fail {
    pub check: String,
    pub detail: String,
}
impl Fail {
    pub fn new(check: impl Into<String>, detail: impl Into<String>) -> Self {
        Fail { check: check.into(), detail: detail.into() }
    }
}

/// How a step went (they count from 0 here, and from 1 on the screen)
#[derive(Serialize, Debug, PartialEq)]
pub struct Step {
    pub step: usize,
    pub passed: bool,
    pub fails: Vec<Fail>,
}

const ENDLESS: &str = "stopped after 10 s: an endless loop?";
static STOPPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[stopped after [0-9]+ s").unwrap());

/// The steps to test: every one up to this, but not the questions
pub fn steps(ex: &Exercise, upto: usize) -> Vec<usize> {
    (0..ex.steps.len().min(upto + 1)).filter(|i| ex.steps[*i].kind != "reflect").collect()
}

pub fn c(ex: &Exercise, steps: &[usize]) -> String {
    let mut src = if ex.lang == "cpp" { include_str!("../../learn/harness.hpp") } else { include_str!("../../learn/harness.h") }.to_string();
    src += &format!("\n{}\n", ex.decls.as_deref().unwrap_or_default());
    let mut calls = String::new();
    for i in steps {
        let (n, step) = (i + 1, &ex.steps[*i]);
        let title = step.title.replace(['"', '\\'], "").replace('%', "%%");
        src += &format!("static void cpw_step_{n}(void) {{\n{}\n}}\n", step.test);
        calls += &format!("    cpw_step = {n}; printf(\"step {n}: {title}\\n\"); cpw_step_{n}();\n");
    }
    src + "int main(void) {\n    setvbuf(stdout, NULL, _IONBF, 0);\n"
        + &calls
        + "    printf(cpw_fails ? \"done: %d check%s failed\\n\" : \"done: every check passed\\n\", cpw_fails, cpw_fails == 1 ? \"\" : \"s\");\n    return cpw_fails ? 1 : 0;\n}\n"
}

/// What the C or C++ one said
pub fn read_c(said: &str, steps: &[usize], code: u32) -> Vec<Step> {
    static STEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^step ([0-9]+): ").unwrap());
    static FAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new("^  \u{2717} step ([0-9]+): (.*?) -- (.*)$").unwrap());
    let number = |s: &str| s.parse::<usize>().unwrap_or(0).wrapping_sub(1);
    let mut results: Vec<Step> = steps.iter().map(|s| Step { step: *s, passed: false, fails: vec![] }).collect();
    // the last one it got to, and whether it got to the end
    let (mut at, mut done) = (None, false);
    for line in said.lines() {
        if let Some(m) = STEP.captures(line) {
            at = Some(number(&m[1]));
        } else if let Some(m) = FAIL.captures(line) {
            if let Some(r) = results.iter_mut().find(|r| r.step == number(&m[1])) {
                r.fails.push(Fail::new(&m[2], if &m[3] == "false" { "" } else { &m[3] }));
            }
        } else if line.starts_with("done: ") {
            done = true;
        }
    }
    for r in &mut results {
        if !done && at == Some(r.step) {
            r.fails.push(if STOPPED.is_match(said) { Fail::new("it never finished", ENDLESS) } else { Fail::new("the program crashed here", why_it_crashed(said)) });
        }
        let reached = at.is_some_and(|at| r.step <= at);
        r.passed = reached && r.fails.is_empty();
    }
    if done && code != 0 && ["LeakSanitizer", "detected memory leaks"].iter().any(|l| said.contains(l)) && let Some(last) = results.last_mut() {
        last.passed = false;
        last.fails.push(Fail::new("memory leak", "memory was allocated and never freed (see Problems for where)"));
    }
    results
}

pub fn why_it_crashed(said: &str) -> String {
    static WAYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        let ways = [
            r"ERROR: AddressSanitizer: ([\w-]+)",
            r"(?m)WARNING: ThreadSanitizer: ([\w -]+?)(?: \(pid|$)",
            r"runtime error: (.*)",
            r"panicked at [^\n]*\n([^\n]+)",
            // OpenBSD's malloc (MALLOC_OPTIONS=S)
            r"in (?:free|malloc|realloc|calloc|recallocarray)\(\): (.*)",
            r"(Segmentation fault|Aborted|Abort trap|Illegal instruction)",
        ];
        ways.iter().map(|w| Regex::new(w).unwrap()).collect()
    });
    match WAYS.iter().find_map(|w| w.captures(said)) {
        Some(m) if &m[1] == "Illegal instruction" => "undefined behaviour (UBSan stopped it: on OpenBSD it traps instead of printing)".into(),
        Some(m) => m[1].into(),
        None => "see the Build panel".into(),
    }
}

pub fn rust(ex: &Exercise, steps: &[usize]) -> String {
    let mut src = format!("#![allow(dead_code, unused_imports, unused_variables, unused_mut)]\ninclude!({:?});\n\n#[cfg(test)]\nmod mhde_steps {{\n    use super::*;\n", format!("../{}", ex.file));
    for i in steps {
        let test: Vec<String> = ex.steps[*i].test.split('\n').map(|l| format!("        {l}")).collect();
        src += &format!("\n    #[test]\n    fn step_{:02}() {{\n{}\n    }}\n", i + 1, test.join("\n"));
    }
    src + "}\n"
}

/// What Rust's test runner said: `test mhde_steps::step_01 ... ok`, and for a
/// failure the panic, under `---- mhde_steps::step_01 stdout ----`
pub fn read_rust(said: &str, steps: &[usize]) -> Vec<Step> {
    static TEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^test mhde_steps::step_([0-9]+) \.\.\. (ok|FAILED)").unwrap());
    static PANIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---- mhde_steps::step_([0-9]+) stdout ----$").unwrap());
    let number = |s: &str| s.parse::<usize>().unwrap_or(0).wrapping_sub(1);
    let mut results: Vec<Step> = steps.iter().map(|s| Step { step: *s, passed: false, fails: vec![] }).collect();
    let mut ran = vec![];
    let mut lines = said.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(m) = TEST.captures(line) {
            ran.push(number(&m[1]));
            if let Some(r) = results.iter_mut().find(|r| r.step == number(&m[1])) {
                r.passed = &m[2] == "ok";
            }
        } else if let Some(m) = PANIC.captures(line) {
            let mut body = vec![];
            while let Some(l) = lines.next_if(|l| !["---- ", "failures:", "test result"].iter().any(|end| l.starts_with(end))) {
                if !l.trim().is_empty() && !l.starts_with("note: run with") {
                    body.push(l);
                }
            }
            if let Some(r) = results.iter_mut().find(|r| r.step == number(&m[1])) {
                r.fails.push(panic(&body));
            }
        }
    }
    if STOPPED.is_match(said) {
        for r in results.iter_mut().filter(|r| !ran.contains(&r.step)) {
            r.fails.push(Fail::new("it never finished", ENDLESS));
        }
    }
    results
}

fn panic(body: &[&str]) -> Fail {
    let start = body.iter().position(|l| l.contains("panicked at")).map_or(0, |i| i + 1);
    let said = &body[start..];
    let head = said.first().map_or("", |l| l.trim());
    let value = |which: &str| said.iter().find_map(|l| l.trim_start().strip_prefix(which));
    if let (Some(left), Some(right)) = (value("left: "), value("right: ")) {
        let call = head.strip_prefix("assertion `left == right` failed: ").unwrap_or("the result");
        return Fail::new(call, format!("got {left}, expected {right}"));
    }
    if head.contains("not yet implemented") || head.contains("not implemented") {
        return Fail::new("not written yet", "it still says todo!(): replace that with your code");
    }
    match head.strip_prefix("assertion failed: ") {
        Some(call) => Fail::new(call, "false"),
        None => Fail::new("the code panicked", if head.is_empty() { "see Problems" } else { head }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_c_harness() {
        let r = read_c("step 1: add\nstep 2: max\n  \u{2717} step 2: max(1) -- got 1, expected 2\n  \u{2717} step 2: ok -- false\ndone: 2 checks failed\n", &[0, 1], 1);
        assert!(r[0].passed && !r[1].passed);
        assert_eq!(r[1].fails, [Fail::new("max(1)", "got 1, expected 2"), Fail::new("ok", "")]);
        // it crashed in step 1, so step 2 never started
        let r = read_c("step 1: add\n==1==ERROR: AddressSanitizer: heap-use-after-free on address 0x1\n", &[0, 1], 1);
        assert_eq!(r[0].fails, [Fail::new("the program crashed here", "heap-use-after-free")]);
        assert!(!r[1].passed && r[1].fails.is_empty());
        let r = read_c("step 1: add\ndone: every check passed\nERROR: LeakSanitizer: detected memory leaks\n", &[0], 1);
        assert_eq!(r[0].fails[0].check, "memory leak");
        assert!(read_c("step 1: add\ndone: every check passed\n", &[0], 0)[0].passed);
    }

    #[test]
    fn reads_the_rust_harness() {
        let said = "test mhde_steps::step_01 ... ok\ntest mhde_steps::step_02 ... FAILED\ntest mhde_steps::step_03 ... FAILED\n\nfailures:\n\n---- mhde_steps::step_02 stdout ----\n\nthread 'x' (1) panicked at a.rs:3:5:\nassertion `left == right` failed: add(1, 2)\n  left: 0\n right: 3\nnote: run with `RUST_BACKTRACE=1`\n\n---- mhde_steps::step_03 stdout ----\nthread 'x' panicked at a.rs:3:5:\nnot yet implemented\n\n\nfailures:\n    x\n";
        let r = read_rust(said, &[0, 1, 2]);
        assert!(r[0].passed);
        assert_eq!(r[1].fails, [Fail::new("add(1, 2)", "got 0, expected 3")]);
        assert_eq!(r[2].fails[0].check, "not written yet");
    }
}
