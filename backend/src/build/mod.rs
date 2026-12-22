//! Building, running and testing: what F9, Ctrl+F9 and F7 do, wherever you
//! are. Which way depends on what the file belongs to ([`Place`]):
//!
//! - a Cargo project, or a lone .rs file: `cargo`
//! - a CMake project: `cmake`
//! - a folder with a Makefile: `make`
//! - a .c or .cpp file on its own: `single`
//!
//! `asm` turns a compiler's assembly into something to read, `modules` gets
//! `import std;` to work, and `check` has clang-tidy, cppcheck and formatting.

mod asm;
mod cargo;
mod check;
mod cmake;
mod make;
mod mir;
mod modules;
mod ownership;
mod profile;
pub mod single;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::config::Config;
use crate::paths::{expand, home, text, tidy};
use crate::roots;
use crate::rpc::{Answer, Windows, answer};
use crate::run::{Runs, Stream, Streamed};
use crate::system::{self, install_hint, which};
use crate::terminal::{EXITED, Open, Opened, Terminals};

pub const METHODS: &[&str] = &[
    "build.build", "build.single", "build.debugSingle", "build.valgrind", "build.tsan", "build.runProgram", "build.tools", "build.installLine",
    "cmake.root", "cmake.configure", "cmake.targets", "cmake.build", "cmake.run", "cmake.debug",
    "ctest.list", "ctest.run", "ctest.locate", "projects.list", "projects.run",
    "sandbox.run", "sandbox.asm", "sandbox.dir", "analyze.tidy", "analyze.cppcheck", "format.file",
    "dos.status", "dos.build", "dos.run", "rust.context", "rust.explain", "rust.tools", "rust.testList", "pty.open", "profile.run", "rust.ownership",
];

pub struct Builder {
    pub config: Arc<Config>,
    pub windows: Arc<Windows>,
    pub runs: Arc<Runs>,
    terminals: Arc<Terminals>,
    /// What CMake said about each project
    models: Mutex<HashMap<PathBuf, Arc<cmake::Model>>>,
    /// What Cargo said, and when its Cargo.toml had last changed
    crates: Mutex<HashMap<PathBuf, (SystemTime, Arc<cargo::Metadata>)>>,
    /// Building the std module takes a while: one at a time
    modules: tokio::sync::Mutex<()>,
}

/// What a window can send. Each method uses a few of them.
#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Params {
    #[serde(deserialize_with = "path")]
    pub file: Option<PathBuf>,
    #[serde(deserialize_with = "path")]
    pub dir: Option<PathBuf>,
    #[serde(deserialize_with = "path")]
    pub root: Option<PathBuf>,
    /// Which program of the project
    pub target: Option<String>,
    /// What you typed after the program's name
    pub args: Option<String>,
    /// valgrind or tsan
    pub tool: Option<String>,
    pub line: Option<u32>,
    pub variant: Option<String>,
    fresh: Option<bool>,
    build_first: Option<bool>,
    indexes: Option<Vec<Value>>,
    name: String,
    id: String,
    test_name: Option<String>,
    source: String,
    text: String,
    /// What the program reads
    input: String,
    lang: Option<String>,
    compiler: Option<String>,
    std: Option<String>,
    opt: Option<String>,
    checks: Option<String>,
    code: Value,
    tools: Vec<String>,
    #[serde(deserialize_with = "path")]
    exe: Option<PathBuf>,
    // a program in a terminal
    cwd: Option<String>,
    command: String,
    title: Option<String>,
    env: HashMap<String, String>,
    flags: Vec<String>,
    argv: Option<Vec<String>>,
    rows: Option<f64>,
    cols: Option<f64>,
    watch: Option<bool>,
    want_tty: Option<bool>,
}

/// A path from a window: "" and null are none. (On Windows it comes with
/// forward slashes; [`tidy`] turns them.)
fn path<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathBuf>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|p| !p.is_empty()).map(|p| tidy(&expand(&p))))
}

impl Params {
    fn file(&self) -> Result<&Path, String> {
        self.file.as_deref().ok_or("Which file?".into())
    }
    pub fn args(&self) -> &str {
        self.args.as_deref().unwrap_or_default().trim()
    }
    fn is_c(&self) -> bool {
        self.lang.as_deref() == Some("c")
    }
}

/// What a file or folder belongs to
enum Place {
    /// A Cargo project
    Cargo(PathBuf),
    /// A .rs file on its own
    Rust(PathBuf),
    Make(PathBuf),
    CMake(PathBuf),
    Nothing,
}

impl Place {
    fn of(p: &Params) -> Place {
        let Some(start) = p.file.as_deref().or(p.root.as_deref()).or(p.dir.as_deref()) else { return Place::Nothing };
        let within = p.root.as_deref().or(p.dir.as_deref()).unwrap_or(start);
        // A .rs file or Cargo.toml says it all. Otherwise the nearer project
        // wins: Rust inside a CMake project, or the other way round.
        let rust = p.file.as_deref().filter(|f| is_rust(f) || f.ends_with("Cargo.toml"));
        let krate = roots::cargo(rust.unwrap_or(within));
        let cmake = roots::cmake(start);
        match (rust, krate) {
            (Some(f), None) => return Place::Rust(f.into()),
            (Some(_), Some(root)) => return Place::Cargo(root),
            (None, Some(root)) if cmake.as_ref().is_none_or(|c| c.components().count() < root.components().count()) => return Place::Cargo(root),
            _ => {}
        }
        if let Some(root) = &p.root {
            let cmake = root.join("CMakeLists.txt").exists();
            return if !cmake && make::makefile(root).is_some() { Place::Make(root.clone()) } else { Place::CMake(root.clone()) };
        }
        match (cmake, make::root(start)) {
            (Some(root), _) => Place::CMake(root),
            (None, Some(root)) => Place::Make(root),
            (None, None) => Place::Nothing,
        }
    }

    /// For what only projects have (tests, targets): a lone .rs file has none
    fn project(p: &Params) -> Place {
        match Place::of(p) {
            Place::Rust(_) => Place::Nothing,
            place => place,
        }
    }
}

/// A program, built and ready for gdb
pub struct Ready {
    pub exe: PathBuf,
    pub cwd: PathBuf,
    pub gdb: String,
    /// Where its own main is
    pub main_break: String,
    pub target: String,
    /// c, cpp or rust
    pub lang: &'static str,
    /// The build's own answer
    pub build: Value,
}

/// A build that failed, or a question ("which program?"), is an answer too:
/// it goes to the window as it is
pub type OrAnswer<T> = Result<Result<T, Value>, String>;

/// `?` for the inner half of an [`OrAnswer`]
macro_rules! or_answer {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(answer) => return Ok(answer),
        }
    };
}
use or_answer;

impl Builder {
    pub fn new(config: Arc<Config>, windows: Arc<Windows>, runs: Arc<Runs>, terminals: Arc<Terminals>) -> Arc<Self> {
        Arc::new(Builder { config, windows, runs, terminals, models: Mutex::default(), crates: Mutex::default(), modules: Default::default() })
    }

    pub async fn call(&self, method: &str, params: &str) -> Answer {
        let p: Params = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        answer(match method {
            "build.build" | "cmake.build" => self.build(&p).await?,
            "build.single" => self.build_single(p.file()?, p.variant.as_deref().unwrap_or("run")).await?.into(),
            "build.debugSingle" => self.debug(&Params { root: None, dir: None, ..p }).await?,
            "build.valgrind" => self.run_single(p.file()?, p.args(), Some("valgrind")).await?,
            "build.tsan" => self.run_single(p.file()?, p.args(), Some("tsan")).await?,
            "build.runProgram" => {
                let cwd = p.cwd.as_deref().map_or_else(home, expand);
                let title = p.title.clone().unwrap_or_else(|| format!("run: {}", p.command));
                json!(self.run_program(&cwd, &p.command, title, p.env, &p.flags).await?)
            }
            "build.tools" => tools(),
            "build.installLine" => {
                let packages: Vec<&str> = p.tools.iter().filter_map(|t| system::package(t)).collect();
                let each: serde_json::Map<String, Value> = p.tools.iter().map(|t| (t.clone(), system::package(t).into())).collect();
                json!({ "line": system::install_line(&packages), "packages": each })
            }
            "cmake.root" => match Place::project(&p) {
                Place::Make(root) => json!({ "root": root, "build": root, "configured": true, "kind": "make" }),
                Place::Cargo(root) => json!({ "root": root, "build": root.join("target"), "configured": true, "kind": "cargo" }),
                Place::CMake(root) => json!({ "root": root, "build": cmake::build_dir(&root), "configured": cmake::is_configured(&root) }),
                _ => json!({ "root": null, "build": null, "configured": false }),
            },
            "cmake.configure" => match Place::project(&p) {
                Place::Cargo(_) => json!({ "kind": "configure", "code": 0, "problems": [], "cargo": true }),
                Place::Make(_) => json!({ "kind": "configure", "code": 0, "problems": [], "make": true }),
                Place::CMake(root) => self.configure(&root, p.fresh == Some(true)).await?,
                _ => return Err("No CMakeLists.txt here".into()),
            },
            "cmake.targets" => self.targets(&p).await?,
            "cmake.run" => self.run(&p).await?,
            "cmake.debug" => self.debug(&p).await?,
            "ctest.list" => self.test_list(&p).await?,
            "ctest.run" => self.test_run(&p).await?,
            "ctest.locate" => self.test_locate(&p),
            "projects.list" => self.projects_list(&p).await?,
            "projects.run" => self.project_run(&p).await?,
            "sandbox.run" => self.sandbox_run(&p).await?,
            "sandbox.asm" => self.sandbox_asm(&p).await?,
            "sandbox.dir" => json!({ "dir": sandbox_dir()?, "files": { "c": sandbox_file("c")?, "cpp": sandbox_file("cpp")?, "rust": sandbox_file("rust")? } }),
            "analyze.tidy" => self.tidy(&p).await?,
            "analyze.cppcheck" => self.cppcheck(&p).await?,
            "format.file" => json!({ "text": self.format(&p).await? }),
            "dos.status" => {
                let (owcc, watcom) = single::watcom();
                json!({ "owcc": owcc, "watcom": watcom, "dosbox": which("dosbox-x") })
            }
            "dos.build" => self.dos_build(p.file()?).await?,
            "dos.run" => single::dos_run(p.exe.as_deref().ok_or("Which program?")?)?,
            "rust.context" => cargo::context(&p),
            "rust.explain" => self.explain(&p.code).await?,
            "rust.tools" => cargo::tools(),
            "rust.testList" => self.cargo_tests(p.root.as_deref().ok_or("Which project?")?).await?,
            "rust.ownership" => self.ownership(&p).await?,
            "profile.run" => self.profile(&p).await?,
            "pty.open" => json!(self.open_terminal(p).await?),
            _ => return Err(format!("Unknown method {method}")),
        })
    }

    // ---- the keys -----------------------------------------------------------

    /// F9
    pub async fn build(&self, p: &Params) -> Result<Value, String> {
        match Place::of(p) {
            Place::Rust(file) => Ok(self.rustc(&file).await?.into()),
            Place::Cargo(root) => {
                let r = self.cargo_build(&root, p.target.as_deref()).await?;
                if r["code"] == 0 {
                    self.windows.event("cmake.changed", json!({ "root": root }));
                }
                Ok(r)
            }
            Place::Make(root) => self.make(&root, p.target.as_deref()).await,
            Place::CMake(root) => self.cmake_build(&root, p.target.as_deref()).await,
            Place::Nothing => match &p.file {
                Some(file) => Ok(self.build_single(file, "run").await?.into()),
                None => Err(single::NOT_A_SOURCE.into()),
            },
        }
    }

    /// Ctrl+F9: build the program this file is part of, and run it in a
    /// terminal, where it can read what you type
    pub async fn run(&self, p: &Params) -> Result<Value, String> {
        match Place::of(p) {
            Place::Rust(file) => self.run_rust_file(&file, p.args()).await,
            Place::Cargo(root) => self.cargo_run(&root, p).await,
            Place::Make(root) => self.make_run(&root, p).await,
            Place::CMake(root) => self.cmake_run(&root, p).await,
            Place::Nothing => match p.file.as_deref().filter(|f| single::is_source(f)) {
                Some(file) => self.run_single(file, p.args(), p.tool.as_deref()).await,
                None => Err("Open a .c or .cpp file (or a file in a CMake project) first".into()),
            },
        }
    }

    /// Build it for gdb, and say how to start it
    pub async fn prepare(&self, p: &Params) -> OrAnswer<Ready> {
        match Place::of(p) {
            Place::Rust(file) => self.rust_file_ready(&file).await,
            Place::Cargo(root) => self.cargo_ready(&root, p).await,
            Place::Make(root) => self.make_ready(&root, p).await,
            Place::CMake(root) => self.cmake_ready(&root, p).await,
            Place::Nothing => match p.file.as_deref().filter(|f| single::is_source(f)) {
                Some(file) => self.single_ready(file).await,
                None => Err("Open a .c or .cpp file, or a file in a CMake project, to debug".into()),
            },
        }
    }

    /// gdb in a terminal, stopped at the line you're on, or else at main
    async fn debug(&self, p: &Params) -> Result<Value, String> {
        let r = or_answer!(self.prepare(p).await?);
        let here = p.file.as_deref().zip(p.line.filter(|l| *l > 0)).filter(|(f, _)| if r.lang == "rust" { is_rust(f) } else { single::is_source(f) || is_header(f) });
        let stop = here.map_or(r.main_break.clone(), |(f, line)| format!("{}:{line}", if r.lang == "rust" { crate::paths::name(f) } else { text(f) }));
        let mut argv = [&r.gdb, "-q", "-ex", "set pagination off", "-ex", &format!("break {stop}"), "-ex", "run", "--args", &text(&r.exe)].map(String::from).to_vec();
        argv.extend(p.args().split_whitespace().map(String::from));
        let mut open = Open::new(&r.cwd, format!("{}: {}", if r.lang == "rust" { "rust-gdb" } else { "gdb" }, r.target), argv);
        // LeakSanitizer can't work under a debugger; the rest of it can
        open.env.insert("ASAN_OPTIONS".into(), "detect_leaks=0".into());
        let terminal = self.open(open).await?;
        Ok(joined([json!({ "ok": true }), r.build, json!({ "exe": r.exe, "target": r.target, "terminal": terminal, "breakpoint": stop })]))
    }

    async fn targets(&self, p: &Params) -> Result<Value, String> {
        match Place::project(p) {
            Place::Make(root) => {
                let one = |x: &make::Program| json!({ "name": x.name, "type": "executable", "kind": "program", "sources": [], "dirRel": x.folder(), "artifact": x.path });
                Ok(json!({ "root": root, "configured": true, "kind": "make", "targets": make::programs(&root).iter().map(one).collect::<Vec<_>>() }))
            }
            Place::Cargo(root) => self.cargo_targets(&root).await,
            Place::CMake(root) => self.cmake_targets(&root).await,
            _ => Ok(json!({ "root": null, "configured": false, "targets": [] })),
        }
    }

    async fn test_list(&self, p: &Params) -> Result<Value, String> {
        match Place::project(p) {
            Place::Make(root) => Ok(make::tests(&root)),
            Place::Cargo(root) => self.cargo_tests(&root).await,
            Place::CMake(root) => self.ctest_list(&root).await,
            _ => Ok(json!({ "root": null, "tests": [], "configured": false })),
        }
    }

    /// F7: all of them, or the ones picked by number
    async fn test_run(&self, p: &Params) -> Result<Value, String> {
        let picked: Option<Vec<u64>> = p.indexes.as_ref().map(|i| i.iter().filter_map(crate::rpc::id).collect()).filter(|i: &Vec<u64>| !i.is_empty());
        match Place::project(p) {
            Place::Make(root) => self.make_test(&root).await,
            Place::Cargo(root) => self.cargo_test(&root, picked).await,
            Place::CMake(root) => self.ctest_run(&root, picked, p.build_first != Some(false)).await,
            _ => Err("No CMake project here".into()),
        }
    }

    /// Where a test is written
    fn test_locate(&self, p: &Params) -> Value {
        match Place::project(p) {
            Place::Cargo(root) => cargo::locate_test(&root, &p.name),
            Place::CMake(root) => self.ctest_locate(&root, &p.name, p.target.as_deref()),
            _ => Value::Null,
        }
    }

    /// The course's projects: ones with a part for you to write, and tests
    async fn projects_list(&self, p: &Params) -> Result<Value, String> {
        match Place::project(p) {
            Place::Cargo(root) => Ok(cargo::projects(&root)),
            Place::Make(root) => Ok(json!({ "root": root, "configured": true, "projects": [] })),
            Place::CMake(root) => self.cmake_projects(&root).await,
            _ => Ok(json!({ "root": null, "configured": false, "projects": [] })),
        }
    }

    async fn project_run(&self, p: &Params) -> Result<Value, String> {
        let result = match Place::project(p) {
            Place::Cargo(root) => self.cargo_project_run(&root, p).await?,
            Place::CMake(root) => self.cmake_project_run(&root, p).await?,
            _ => return Err(format!("No project {}", p.id)),
        };
        if p.test_name.is_none() && result["built"] == true {
            self.windows.event("projects.result", &result);
        }
        Ok(result)
    }

    // ---- running things -----------------------------------------------------

    /// Run a tool: its output goes to the Build panel, and what it complains
    /// about to the Problems list
    pub async fn tool(&self, s: Stream) -> Streamed {
        self.runs.stream(s, &self.windows, |_| {}).await
    }

    async fn open(&self, p: Open) -> Result<Opened, String> {
        let terminals = self.terminals.clone();
        tokio::task::spawn_blocking(move || terminals.open(p)).await.map_err(|e| e.to_string())
    }

    /// A new terminal tab: your shell, or a program
    async fn open_terminal(&self, p: Params) -> Result<Opened, String> {
        let argv = p.argv.filter(|a| !a.is_empty()).unwrap_or_else(system::terminal_shell);
        let name = crate::paths::name(Path::new(&argv[0]));
        let title = p.title.filter(|t| !t.is_empty()).unwrap_or_else(|| name.strip_suffix(".exe").unwrap_or(&name).into());
        let mut open = Open::new(&p.cwd.as_deref().filter(|c| !c.is_empty()).map_or_else(home, expand), title, argv);
        open.env.extend(p.env);
        (open.rows, open.cols) = (p.rows.unwrap_or(open.rows), p.cols.unwrap_or(open.cols));
        (open.watch, open.want_tty) = (p.watch == Some(true), p.want_tty == Some(true));
        self.open(open).await
    }

    /// Your program, in a terminal of its own that stays until you press
    /// Enter. What it prints is watched for sanitizer reports. `flags`: what it
    /// was built with.
    pub async fn run_program(&self, cwd: &Path, command: &str, title: String, env: HashMap<String, String>, flags: &[String]) -> Result<Opened, String> {
        // (the trap: Ctrl+C ends your program, and not this script with it, so
        // you can still read what it had printed)
        let script = format!(
            "trap : INT\n{command}\nstatus=$?\nprintf '\\n\\033[7m{EXITED}%s - press Enter to close]\\033[0m' \"$status\"\nread -r _"
        );
        let mut open = Open::new(cwd, title, vec![system::shell(), "-c".into(), script]);
        open.env.extend(run_env(flags).map(|(k, v)| (k.into(), v.into())));
        open.env.extend(env);
        open.watch = true;
        self.open(open).await
    }
}

/// {...a, ...b}: several objects as one, where the later ones win
fn joined<const N: usize>(parts: [Value; N]) -> Value {
    let mut all = serde_json::Map::new();
    for p in parts {
        if let Value::Object(o) = p {
            all.extend(o);
        }
    }
    all.into()
}

/// A tool's result as the window wants it: it has had the output already
fn told(r: &Streamed) -> Value {
    let mut v = json!(r);
    v.as_object_mut().expect("it's a struct").remove("output");
    v
}

/// 'quoted' for a shell
pub fn q(s: impl AsRef<std::ffi::OsStr>) -> String {
    format!("'{}'", s.as_ref().to_string_lossy().replace('\'', r"'\''"))
}

fn is_rust(f: &Path) -> bool {
    f.extension().is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}
fn is_header(f: &Path) -> bool {
    f.extension().is_some_and(|e| ["hpp", "hh", "h", "ipp"].iter().any(|h| e == *h))
}

/// A program's file: name.exe on Windows
pub fn exe(p: PathBuf) -> PathBuf {
    if system::windows() && !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { text(&p).add(".exe").into() } else { p }
}
trait Add {
    fn add(self, end: &str) -> String;
}
impl Add for String {
    fn add(mut self, end: &str) -> String {
        self.push_str(end);
        self
    }
}

/// An error unless it's installed
fn need(tool: &str) -> Result<(), String> {
    which(tool).map(drop).ok_or_else(|| format!("{tool} isn't installed ({})", install_hint(tool)))
}

fn sandbox_dir() -> Result<PathBuf, String> {
    let dir = crate::paths::data_dir().join("sandbox");
    std::fs::create_dir_all(&dir).map_err(crate::files::failed("mkdir", &dir))?;
    Ok(dir)
}
/// One scratch file per language
fn sandbox_file(lang: &str) -> Result<PathBuf, String> {
    Ok(sandbox_dir()?.join(match lang {
        "c" => "scratch.c",
        "rust" => "scratch.rs",
        _ => "scratch.cpp",
    }))
}
pub fn write(file: &Path, text: &str) -> Result<(), String> {
    std::fs::write(file, text).map_err(crate::files::failed("open", file))
}

/// What a program built with these flags should be run with. OpenBSD's strict
/// malloc stands in for AddressSanitizer there; on Windows AddressSanitizer
/// has no leak checker, and asking for one is an error.
pub fn run_env(flags: &[String]) -> impl Iterator<Item = (&'static str, &'static str)> + use<> {
    run_env_on(&system::NAME, flags)
}

fn run_env_on(system: &str, flags: &[String]) -> impl Iterator<Item = (&'static str, &'static str)> + use<> {
    let has = |what: &str| flags.iter().any(|f| f.strip_prefix("-fsanitize=").is_some_and(|k| k.contains(what)));
    let openbsd = (system == "openbsd" && has("")).then_some(("MALLOC_OPTIONS", "S"));
    let windows = (system == "win32" && has("address")).then_some(("ASAN_OPTIONS", "detect_leaks=0:abort_on_error=0"));
    openbsd.into_iter().chain(windows)
}

/// Is each tool installed?
fn tools() -> Value {
    let names = ["gcc", "g++", "clang", "clang++", "cmake", "ctest", "ninja", "gdb", "clangd", "clang-tidy", "clang-format", "cppcheck", "valgrind", "git", "rg", "secret-tool"];
    let mut all: serde_json::Map<String, Value> = names.iter().map(|n| (n.to_string(), which(n).is_some().into())).collect();
    if system::NAME.ends_with("bsd") {
        all.insert("egdb".into(), which("egdb").is_some().into());
    }
    if system::windows() {
        // Windows keeps passwords itself, and has no Valgrind
        all.extend([("secret-tool".into(), true.into()), ("valgrind".into(), false.into()), ("sh".into(), which("sh").is_some().into())]);
    }
    all.extend(cargo::tools().as_object().cloned().unwrap_or_default());
    all.extend([("owcc".into(), single::watcom().0.is_some().into()), ("dosbox-x".into(), which("dosbox-x").is_some().into())]);
    all.into()
}

/// How a program's tests went
#[derive(Serialize, PartialEq, Debug)]
struct Summary {
    total: u64,
    passed: u64,
    failed: u64,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_sanitized_programs_run_with() {
        let on = |system: &str, flag: &str| run_env_on(system, &[flag.to_string()]).collect::<Vec<_>>();
        assert_eq!(on("openbsd", "-fsanitize=undefined"), [("MALLOC_OPTIONS", "S")]);
        assert_eq!(on("win32", "-fsanitize=address,undefined"), [("ASAN_OPTIONS", "detect_leaks=0:abort_on_error=0")]);
        assert_eq!(on("openbsd", "-O2"), []);
        assert_eq!(on("linux", "-fsanitize=address"), []);
    }
}
