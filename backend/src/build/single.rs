//! One C or C++ file on its own: built, run, checked with Valgrind or
//! ThreadSanitizer, the sandbox, and the DOS corner (Open Watcom, DOSBox-X).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

use super::{Add, Builder, OrAnswer, Params, Ready, asm, exe, joined, modules, need, or_answer, q, sandbox_dir, sandbox_file, told, write};
use crate::paths::{home, name, text};
use crate::parse::Problem;
use crate::run::Stream;
use crate::system::{self, install_hint, which};

pub const NOT_A_SOURCE: &str = "This file is not in a CMake project, and it is not a .c or .cpp file to compile on its own";
/// Leaks, uninitialised reads and bad frees, the classic way
const VALGRIND: &str = "valgrind --leak-check=full --show-leak-kinds=definite,indirect --track-origins=yes --error-exitcode=99";
const TSAN: &str = "TSAN_OPTIONS='second_deadlock_stack=1 history_size=4'";

pub fn is_c(f: &Path) -> bool {
    f.extension().is_some_and(|e| e == "c")
}
pub fn is_source(f: &Path) -> bool {
    f.extension().is_some_and(|e| ["cpp", "cc", "cxx", "c++", "C", "c"].iter().any(|x| e == *x))
}

/// Which compiler, and which version of the language
pub struct Toolchain {
    pub lang: &'static str,
    pub cc: String,
    pub std: String,
}

/// What to compile, and how
pub struct Compile<'a> {
    pub files: &'a [PathBuf],
    pub dir: &'a Path,
    pub tc: Toolchain,
    pub flags: Vec<String>,
    /// After the files: libraries
    pub more: &'a [&'a str],
    pub out: PathBuf,
    /// {cc} and {std} are what was used in the end
    pub title: String,
    pub quiet: bool,
}

/// A program that's been compiled (or not)
pub struct Single {
    /// For the window
    pub answer: Value,
    pub ok: bool,
    pub problems: Vec<Problem>,
    pub output: String,
    pub exe: PathBuf,
    pub flags: Vec<String>,
    /// Something you might not expect about how it was built
    pub note: String,
}
impl From<Single> for Value {
    fn from(s: Single) -> Value {
        s.answer
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}
fn without(flags: Vec<String>, starts: &[&str]) -> Vec<String> {
    flags.into_iter().filter(|f| !starts.iter().any(|s| f.starts_with(s))).collect()
}

/// The sanitizer flags this system can use. Linux: all. Windows' clang has no
/// leak checker. OpenBSD, and gcc on Windows, have no sanitizer runtime at all:
/// there undefined behaviour stops the program on the spot, and that's it.
pub fn sanitizer_flags(flags: Vec<String>, cc: &str) -> Result<Vec<String>, String> {
    sanitizer_flags_on(&system::NAME, flags, cc)
}

fn sanitizer_flags_on(system: &str, flags: Vec<String>, cc: &str) -> Result<Vec<String>, String> {
    let windows = system == "win32";
    if !windows && system != "openbsd" {
        return Ok(flags);
    }
    let gcc = ["g++", "gcc", "c++", "cc"].contains(&name(Path::new(cc)).trim_end_matches(".exe"));
    let windows_clang = windows && !gcc;
    let gone: &[&str] = if windows_clang { &["leak"] } else { &["address", "leak", "memory", "thread", "kernel-address", "hwaddress", "undefined"] };
    let (mut out, mut undefined) = (vec![], false);
    for f in flags {
        if let Some(kinds) = f.strip_prefix("-fsanitize=") {
            if !windows_clang && kinds.split(',').any(|k| k == "fuzzer") {
                return Err(if windows { "Fuzzing needs clang (the default compiler on Windows): choose clang in Settings → Build" } else { "libFuzzer isn't available on OpenBSD: fuzz on Linux (or WSL), or try AFL++ from packages (afl++)" }.into());
            }
            undefined |= !windows_clang && kinds.split(',').any(|k| k == "undefined");
            let rest: Vec<&str> = kinds.split(',').filter(|k| !gone.contains(k)).collect();
            if !rest.is_empty() {
                out.push(format!("-fsanitize={}", rest.join(",")));
            }
        } else if windows_clang || !(f.starts_with("-fsanitize-recover") || f.starts_with("-fno-sanitize-recover")) {
            out.push(f);
        }
    }
    if undefined {
        out.extend(strings(&["-fsanitize=undefined", "-fsanitize-trap=undefined"]));
    }
    Ok(out)
}

/// ThreadSanitizer finds data races between threads
fn tsan_available() -> Result<(), String> {
    if system::windows() {
        return Err("ThreadSanitizer isn't available on Windows without WSL: use the WSL version for data races (or reason them through with a Mutex)".into());
    }
    if system::NAME.ends_with("bsd") {
        return Err("ThreadSanitizer isn't available on OpenBSD: try it on Linux or WSL".into());
    }
    Ok(())
}

impl Builder {
    /// Settings' choice, unless the sandbox has one of its own
    pub fn toolchain(&self, c: bool, compiler: Option<&str>, std: Option<&str>) -> Toolchain {
        let pick = |wanted: Option<&str>, known: &[&str], setting: &str, usual: &str| {
            let set = self.config.text(setting);
            wanted.filter(|w| known.contains(w)).map(String::from).or(Some(set).filter(|s| !s.is_empty())).unwrap_or_else(|| usual.into())
        };
        if c {
            Toolchain { lang: "c", cc: pick(compiler, &["gcc", "clang"], "/build/cCompiler", "gcc"), std: pick(std, &["c89", "c99", "c11", "c17", "c2x"], "/build/cStd", "c17") }
        } else {
            Toolchain { lang: "cpp", cc: pick(compiler, &["g++", "clang++"], "/build/compiler", "g++"), std: pick(std, &["c++17", "c++20", "c++23"], "/build/std", "c++20") }
        }
    }

    /// The flags in Settings (warnings, and the sanitizers), changed for:
    /// - `debug`: no optimisation. No sanitizers on Windows, where
    ///   AddressSanitizer gets in gdb's way
    /// - `valgrind`: no sanitizers, which can't share a program with it
    /// - `tsan`: ThreadSanitizer instead of the others, and a little
    ///   optimisation to keep its reports readable
    /// - `release`: -O2, and no checks
    /// - `profile`: the same with line numbers. A call at the end of a function
    ///   stays a call, or whoever made it couldn't be told
    pub(super) fn flags(&self, variant: &str, cc: &str) -> Result<Vec<String>, String> {
        let settings = self.config.get();
        let set: Vec<String> = settings["build"]["sandboxFlags"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
        let plain = || without(set.clone(), &["-fsanitize", "-O"]);
        let no_g = |flags: Vec<String>| flags.into_iter().filter(|f| f != "-g").collect::<Vec<_>>();
        Ok(match variant {
            "valgrind" => [plain(), strings(&["-O0", "-g"])].concat(),
            "debug" if system::windows() => [plain(), strings(&["-O0", "-g"])].concat(),
            "debug" => [without(sanitizer_flags(set, cc)?, &["-O"]), strings(&["-O0", "-g"])].concat(),
            "release" => [no_g(plain()), strings(&["-O2"])].concat(),
            "profile" => [no_g(plain()), strings(&["-O2", "-g", "-fno-optimize-sibling-calls"])].concat(),
            "tsan" => [no_g(plain()), strings(&["-O1", "-g", "-fsanitize=thread"])].concat(),
            _ => sanitizer_flags(set, cc)?,
        })
    }

    pub(super) async fn build_single(&self, file: &Path, variant: &str) -> Result<Single, String> {
        if !is_source(file) {
            return Err(NOT_A_SOURCE.into());
        }
        let tc = self.toolchain(is_c(file), None, None);
        let flags = self.flags(variant, &tc.cc)?;
        let end = match variant {
            "valgrind" => ".vg",
            "release" => ".release",
            "tsan" => ".tsan",
            _ => "",
        };
        let out = exe(text(&file.with_extension("")).add(end).into());
        let dir = file.parent().unwrap_or(file);
        let title = format!("{{cc}} {}", name(file));
        self.compile(Compile { files: &[file.into()], dir, tc, flags, more: &[], out, title, quiet: false }).await
    }

    /// C or C++ into a program
    pub async fn compile(&self, c: Compile<'_>) -> Result<Single, String> {
        let Compile { files, dir, tc, flags, out, .. } = c;
        let file = &files[0];
        let (mut cc, mut std, mut before, mut after, mut note) = (tc.cc.clone(), tc.std.clone(), vec![], strings(c.more), String::new());
        let mut with_modules = false;
        if tc.lang == "c" {
            after.push("-lm".into());
        } else {
            // import std; needs the std module first
            match self.std_module(&tc, &flags, file).await {
                Ok(None) => {}
                Ok(Some(m)) => {
                    with_modules = true;
                    after.extend(m.inputs);
                    (cc, std, before, note) = (m.cc, m.std, m.args, m.note);
                }
                Err(why) => {
                    let problem = module_problem(&why, file);
                    self.windows.event("build.output", json!({ "runId": "modules", "text": format!("{why}\n") }));
                    let answer = json!({ "code": 1, "problems": [problem], "kind": "single", "exe": null, "lang": "cpp" });
                    return Ok(Single { answer, ok: false, problems: vec![problem], output: why, exe: out, flags, note });
                }
            }
        }
        let files: Vec<String> = files.iter().map(|f| text(f)).collect();
        let args = [vec![format!("-std={std}")], flags.clone(), before, vec!["-o".into(), text(&out)], files, after].concat();
        let title = c.title.replace("{cc}", &cc).replace("{std}", &std) + &if note.is_empty() { String::new() } else { format!(" ({note})") };
        let mut run = Stream::new(&cc, args.clone(), dir).title(title);
        if c.quiet {
            run = run.quiet();
        }
        let mut r = self.tool(run).await;
        let mut answer = joined([told(&r), json!({ "kind": "single", "exe": out, "lang": tc.lang, "flags": flags })]);
        if with_modules {
            // the window tells clangd this file's real command, so that the
            // editor stops underlining the import
            let mut command = vec![cc];
            let mut args = args.into_iter();
            while let Some(a) = args.next() {
                if a == "-o" {
                    args.next();
                } else if !a.ends_with(".o") {
                    command.push(a);
                }
            }
            answer["clangd"] = json!({ "file": file, "directory": dir, "command": command });
        }
        if !note.is_empty() {
            answer["note"] = note.clone().into();
        }
        Ok(Single { answer, ok: r.code == 0, problems: r.problems, output: r.output.take().unwrap_or_default(), exe: out, flags, note })
    }

    /// Built, and running in a terminal: as it is, or under a `tool`
    pub(super) async fn run_single(&self, file: &Path, args: &str, tool: Option<&str>) -> Result<Value, String> {
        let tool = tool.unwrap_or_default();
        check_tool(tool)?;
        let s = self.build_single(file, if tool.is_empty() { "run" } else { tool }).await?;
        if !s.ok {
            return Ok(joined([json!({ "ok": false }), s.answer]));
        }
        let (program, source) = (name(&s.exe), name(file));
        let (command, title) = match tool {
            "valgrind" => (format!("{VALGRIND} {} {args}", q(&s.exe)), format!("valgrind: {source}")),
            "tsan" => (format!("{TSAN} ./{} {args}", q(&program)), format!("ThreadSanitizer: {source}")),
            _ => (format!("./{} {args}", q(&program)), format!("run: {program}")),
        };
        let flags = if tool.is_empty() { &s.flags[..] } else { &[] };
        let terminal = self.run_program(file.parent().unwrap_or(file), command.trim(), title, HashMap::new(), flags).await?;
        Ok(joined([json!({ "ok": true }), s.answer, json!({ "terminal": terminal, "target": program })]))
    }

    pub(super) async fn single_ready(&self, file: &Path) -> OrAnswer<Ready> {
        let s = self.build_single(file, "debug").await?;
        if !s.ok {
            return Ok(Err(joined([json!({ "ok": false }), s.answer])));
        }
        let lang = if is_c(file) { "c" } else { "cpp" };
        let target = name(&s.exe);
        Ok(Ok(Ready { exe: s.exe, cwd: file.parent().unwrap_or(file).into(), gdb: system::gdb(), main_break: "main".into(), target, lang, build: s.answer }))
    }

    // ---- the sandbox --------------------------------------------------------

    pub(super) async fn sandbox_run(&self, p: &Params) -> Result<Value, String> {
        if p.lang.as_deref() == Some("rust") {
            return self.rust_sandbox_run(p).await;
        }
        let tool = p.tool.as_deref().unwrap_or_default();
        check_tool(tool)?;
        let (dir, tc) = (sandbox_dir()?, self.toolchain(p.is_c(), p.compiler.as_deref(), p.std.as_deref()));
        let (file, lang) = (sandbox_file(tc.lang)?, tc.lang);
        write(&file, &p.source)?;
        let program = match tool {
            "valgrind" => "scratch-vg",
            "tsan" => "scratch-tsan",
            _ => "scratch",
        };
        let out = exe(dir.join(program));
        let program = name(&out);
        let flags = self.flags(tool, &tc.cc)?;
        let s = self.compile(Compile { files: std::slice::from_ref(&file), dir: &dir, tc, flags, more: &[], out, title: "sandbox: {cc} -std={std}".into(), quiet: false }).await?;
        let about = json!({ "ok": s.ok, "file": file, "lang": lang });
        if !s.ok {
            return Ok(joined([s.answer, about]));
        }
        let (command, title) = match tool {
            "valgrind" => (format!("{VALGRIND} ./{program}"), "sandbox: valgrind"),
            "tsan" => (format!("{TSAN} ./{program}"), "sandbox: ThreadSanitizer"),
            _ => (format!("./{program}"), "sandbox: scratch"),
        };
        let flags = if tool.is_empty() { &s.flags[..] } else { &[] };
        let terminal = self.run_program(&dir, &command, title.into(), HashMap::new(), flags).await?;
        Ok(joined([s.answer, about, json!({ "terminal": terminal })]))
    }

    /// What the compiler made of it
    pub(super) async fn sandbox_asm(&self, p: &Params) -> Result<Value, String> {
        if p.lang.as_deref() == Some("rust") {
            return self.rust_sandbox_asm(p).await;
        }
        let (dir, tc) = (sandbox_dir()?, self.toolchain(p.is_c(), p.compiler.as_deref(), p.std.as_deref()));
        let file = dir.join(if tc.lang == "c" { "scratch-asm.c" } else { "scratch-asm.cpp" });
        write(&file, &p.source)?;
        let opt = p.opt.as_deref().filter(|o| ["-O0", "-O1", "-O2", "-O3", "-Os"].contains(o)).unwrap_or("-O1");
        let std = format!("-std={}", tc.std);
        let args = strings(&[&std, opt, "-g", "-S", "-masm=intel", "-fno-asynchronous-unwind-tables", "-fno-dwarf2-cfi-asm", "-o", "-", &text(&file)]);
        let r = self.tool(Stream::new(&tc.cc, args, &dir).title(format!("asm: {} {opt}", tc.cc)).quiet()).await;
        let output = r.output.unwrap_or_default();
        if r.code != 0 {
            return Ok(json!({ "ok": false, "problems": r.problems, "text": output, "lines": [] }));
        }
        let output = if tc.lang == "cpp" { self.demangled(output).await } else { output };
        Ok(json!({ "ok": true, "problems": r.problems, "lines": asm::readable(&output, &name(&file)), "flags": format!("{} {std} {opt} -masm=intel", tc.cc) }))
    }

    /// _Z3addii becomes add(int, int)
    pub(super) async fn demangled(&self, asm: String) -> String {
        let r = self.runs.capture(crate::run::Capture::new("c++filt", vec![], Path::new(".")).input(asm.clone()).keep(64 << 20)).await;
        if r.code == Some(0) { r.out } else { asm }
    }

    pub(super) async fn std_module(&self, tc: &Toolchain, flags: &[String], file: &Path) -> Result<Option<modules::Module>, String> {
        let Some(wanted) = modules::imports(file) else { return Ok(None) };
        let _turn = self.modules.lock().await;
        let first = match modules::prepare(&self.runs, &tc.cc, &tc.std, flags, &wanted).await {
            Ok(m) => return Ok(Some(m)),
            Err(why) => why,
        };
        // g++ before 15 can't: clang++ with libc++ usually can
        if tc.cc.contains("clang") || which("clang++").is_none() {
            return Err(first);
        }
        let mut m = modules::prepare(&self.runs, "clang++", &tc.std, flags, &wanted).await.map_err(|_| first)?;
        let more = if m.note.is_empty() { String::new() } else { format!(". {}", m.note) };
        m.note = format!("{} can't do import std;, so clang++ built this file{more}", tc.cc);
        Ok(Some(m))
    }

    // ---- DOS ----------------------------------------------------------------

    pub(super) async fn dos_build(&self, file: &Path) -> Result<Value, String> {
        let (Some(owcc), Some(watcom)) = watcom() else { return Err("Open Watcom is not installed. Note 0.4: bash scripts/install-open-watcom.sh".into()) };
        let out = file.with_extension("exe");
        let args = strings(&["-bt=dos", "-o", &name(&out), &name(file)]);
        let path = format!("{}:{}", text(&watcom.join("binl64")), std::env::var("PATH").unwrap_or_default());
        let run = Stream::new(&text(&owcc), args, file.parent().unwrap_or(file)).title(format!("owcc -bt=dos {}", name(file)));
        let r = self.tool(run.env("WATCOM", &text(&watcom)).env("INCLUDE", &text(&watcom.join("h"))).env("PATH", &path)).await;
        let base = name(&out.with_extension(""));
        let warning = if base.chars().count() > 8 {
            format!("DOS file names are 8.3: {} will show up as something like {}~1.EXE", name(&out), base.chars().take(6).collect::<String>().to_uppercase())
        } else {
            String::new()
        };
        Ok(joined([told(&r), json!({ "exe": out, "warning": warning })]))
    }

    /// A program of the project under Valgrind or ThreadSanitizer?
    pub(super) async fn cmake_run(&self, root: &Path, p: &Params) -> Result<Value, String> {
        let t = or_answer!(self.cmake_target(root, p).await?);
        let debug = self.build_type() == "Debug";
        let valgrind = match p.tool.as_deref() {
            Some("tsan") => return Err("ThreadSanitizer runs a single file or the sandbox. For a CMake project, add -fsanitize=thread (instead of address) to its Debug flags.".into()),
            Some("valgrind") => {
                check_tool("valgrind")?;
                if debug || crate::roots::cache_value(&super::cmake::build_dir(root), "CMAKE_CXX_FLAGS").is_some_and(|f| f.contains("-fsanitize")) {
                    return Err("Valgrind and AddressSanitizer can't share a program, and Debug builds have ASan on. Use Settings → CMake build type: RelWithDebInfo for Valgrind, or run a single file / the sandbox under Valgrind.".into());
                }
                true
            }
            _ => false,
        };
        let built = self.cmake_build(root, Some(&t.name)).await?;
        if built["code"] != 0 {
            return Ok(joined([json!({ "ok": false }), built]));
        }
        let program = q(t.artifact.as_deref().ok_or("CMake doesn't say where that program is")?);
        let (command, title) = if valgrind { (format!("valgrind --leak-check=full --track-origins=yes --error-exitcode=99 {program} {}", p.args()), format!("valgrind: {}", t.name)) } else { (format!("{program} {}", p.args()), format!("run: {}", t.name)) };
        // the course's CMakeLists.txt turns the sanitizers on for Debug
        let flags = if debug { strings(&["-fsanitize=address"]) } else { vec![] };
        let terminal = self.run_program(root, command.trim(), title, HashMap::new(), &flags).await?;
        Ok(joined([json!({ "ok": true }), built, json!({ "target": t.name, "terminal": terminal })]))
    }
}

/// import std; couldn't be set up: a problem on the line with the import
fn module_problem(why: &str, file: &Path) -> Problem {
    let source = std::fs::read_to_string(file).unwrap_or_default();
    let line = source.lines().position(|l| l.trim_start().strip_prefix("import").is_some_and(|r| r.trim_start().starts_with("std"))).map_or(1, |i| i + 1);
    let (first, rest) = why.split_once('\n').unwrap_or((why, ""));
    let rest: String = rest.replace('\n', " ").chars().take(600).collect();
    Problem::error(&text(file), line as u64, first, "import std", Some(rest).filter(|r| !r.is_empty()))
}

/// Can this program be run under it, here?
fn check_tool(tool: &str) -> Result<(), String> {
    match tool {
        "valgrind" => need("valgrind").map_err(|_| format!("Valgrind is not installed ({})", install_hint("valgrind"))),
        "tsan" => tsan_available(),
        _ => Ok(()),
    }
}

/// (Open Watcom's compiler, its folder)
pub fn watcom() -> (Option<PathBuf>, Option<PathBuf>) {
    let set = std::env::var_os("WATCOM").filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(owcc) = which("owcc") {
        let dir = set.or_else(|| owcc.parent()?.parent().map(Path::to_path_buf));
        return (Some(owcc), dir);
    }
    let usual = [home().join("opt").join("open-watcom-2"), "/opt/watcom".into(), home().join("watcom")];
    let dir = set.into_iter().chain(usual).find(|d| d.join("binl64").join("owcc").exists());
    (dir.as_ref().map(|d| d.join("binl64").join("owcc")), dir)
}

/// In DOSBox-X's own window, which outlives this app if you like
pub fn dos_run(program: &Path) -> Result<Value, String> {
    let dosbox = which("dosbox-x").ok_or_else(|| format!("DOSBox-X is not installed (note 0.4): {}", install_hint("dosbox-x")))?;
    if !program.exists() {
        return Err(format!("{} isn't built yet", name(program)));
    }
    let mut cmd = std::process::Command::new(dosbox);
    cmd.arg(name(program)).current_dir(program.parent().unwrap_or(program)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn().map_err(|e| format!("DOSBox-X didn't start: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(true.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizers_each_system_has() {
        let on = |system: &str, cc: &str, flags: &str| sanitizer_flags_on(system, flags.split(' ').map(String::from).collect(), cc).map(|f| f.join(" "));
        let ask = "-Wall -g -fsanitize=address,undefined -fno-sanitize-recover=all";
        assert_eq!(on("linux", "g++", ask).unwrap(), ask);
        assert_eq!(on("win32", "clang++", ask).unwrap(), ask);
        assert_eq!(on("win32", "clang", "-fsanitize=address,leak").unwrap(), "-fsanitize=address");
        for (system, cc) in [("openbsd", "clang++"), ("win32", "g++"), ("win32", "gcc.exe")] {
            assert_eq!(on(system, cc, ask).unwrap(), "-Wall -g -fsanitize=undefined -fsanitize-trap=undefined", "{system} {cc}");
        }
        assert_eq!(on("openbsd", "clang", "-O2").unwrap(), "-O2");
        assert!(on("openbsd", "clang", "-fsanitize=fuzzer,address").unwrap_err().contains("libFuzzer isn't available on OpenBSD"));
    }
}
