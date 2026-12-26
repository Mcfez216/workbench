//! The profiler: which lines your program spends its time on.
//!
//! It's built the way you'd build it to be fast (optimised, no sanitizers), in
//! a folder of its own, with the line numbers left in. While it runs,
//! `sampling.rs` notes where it is, about every millisecond. Here that becomes
//! lines: each time counts for the innermost line of your own code, since a
//! sort that takes long is slow because of the line that called it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use addr2line::Loader;
use object::{Object, ObjectSymbol};
use serde::Serialize;
use serde_json::{Value, json};

use super::{Builder, OrAnswer, Params, Place, exe, joined, need, or_answer, sandbox_dir, sandbox_file, single, told, write};
use super::single::Compile;
use crate::files::failed;
use crate::paths::{data_dir, name, text, tidy};
use crate::run::Stream;
use crate::sampling::{Sampler, Samples};
use crate::system;

/// A program that never ends is stopped after this
const LIMIT: f64 = 20_000.0;
/// Fewer than this say nothing
const FEW: usize = 15;

/// Built, and how to run it
struct Program {
    exe: PathBuf,
    cwd: PathBuf,
    name: String,
    build: Value,
    mine: Mine,
}

/// Which code is yours
enum Mine {
    /// That file, and what's next to it
    Beside(PathBuf),
    Project(PathBuf),
}
impl Mine {
    fn has(&self, file: &Path) -> bool {
        let dir = match self {
            Mine::Beside(file) => file.parent().unwrap_or(file),
            Mine::Project(root) => root,
        };
        let other = |c: Component| {
            let c = c.as_os_str().to_string_lossy();
            c.starts_with('.') || c.starts_with("build") || ["_deps", "target", "vendor", "node_modules"].contains(&&*c)
        };
        file.strip_prefix(dir).is_ok_and(|rest| !rest.parent().is_some_and(|p| p.components().any(other)))
    }
}

impl Builder {
    pub(super) async fn profile(&self, p: &Params) -> Result<Value, String> {
        let program = or_answer!(self.profile_build(p).await?);
        let work = data_dir().join("profile");
        fs::create_dir_all(&work).map_err(failed("mkdir", &work))?;
        let work = tempdir(&work)?;
        let sampler = Sampler::new(&self.runs, &self.toolchain(true, None, None).cc, &work.0, &program.exe).await?;
        let args = p.args().split_whitespace().map(String::from).collect();
        let run = Stream::new(&text(&program.exe), args, &program.cwd).input(p.input.clone()).limit(LIMIT);
        let run = self.tool(sampler.attach(run).title(format!("profile: running {}", program.name))).await;
        // it reads the program's line numbers: a while, for a big one
        let mut found = tokio::task::spawn_blocking(move || {
            let samples = sampler.take();
            drop(work);
            json!(count(&samples, |f| program.mine.has(f)))
        })
        .await
        .map_err(|e| e.to_string())?;
        for (k, v) in [
            ("ok", json!(true)),
            ("target", json!(program.name)),
            ("few", json!(found["samples"].as_u64().unwrap_or(0) < FEW as u64)),
            ("exitCode", json!(run.code)),
            ("stopped", json!(run.stopped)),
            ("tooLong", json!(run.timed_out)),
            ("problems", json!(run.problems)),
            ("build", program.build),
        ] {
            found[k] = v;
        }
        self.windows.event("profile.result", &found);
        Ok(found)
    }

    async fn profile_build(&self, p: &Params) -> OrAnswer<Program> {
        let place = if p.source.is_empty() { Place::of(p) } else { Place::Nothing };
        match place {
            Place::Cargo(root) => self.profile_cargo(root, p).await,
            Place::CMake(root) => self.profile_cmake(root, p).await,
            Place::Make(_) => Err("In a Makefile project, the profiler needs the Makefile's flags changed: profile a single file or the sandbox instead".into()),
            Place::Rust(file) => self.profile_file(&file, p).await,
            Place::Nothing if !p.source.is_empty() => {
                let file = sandbox_file(p.lang.as_deref().unwrap_or("cpp"))?;
                write(&file, &p.source)?;
                Ok(self.profile_file(&file, p).await?.map(|x| Program { cwd: sandbox_dir().unwrap_or(x.cwd), ..x }))
            }
            Place::Nothing => match p.file.as_deref().filter(|f| single::is_source(f)) {
                Some(file) => self.profile_file(file, p).await,
                None => Err("Open a .c, .cpp or .rs file (or a file in a project) to profile".into()),
            },
        }
    }

    /// Not next to the file: that would be one more program in your folder
    async fn profile_file(&self, file: &Path, p: &Params) -> OrAnswer<Program> {
        let dir = data_dir().join("profile").join(name(file).replace('.', "-"));
        fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
        let (cwd, out) = (file.parent().unwrap_or(file).to_path_buf(), exe(dir.join("program")));
        let answer = if super::is_rust(file) {
            need("rustc")?;
            let edition = p.std.clone().filter(|_| !p.source.is_empty()).unwrap_or_else(|| self.edition());
            let args = ["--edition", &edition, "--color=never", "-O", "-g", "-o", &text(&out), &text(file)].map(String::from).to_vec();
            let r = self.tool(Stream::new("rustc", args, &cwd).title(format!("profile: rustc -O -g {}", name(file))).source("rustc")).await;
            told(&r)
        } else {
            let tc = self.toolchain(single::is_c(file), p.compiler.as_deref(), p.std.as_deref());
            let flags = self.flags("profile", &tc.cc)?;
            let title = format!("profile: {{cc}} -O2 -g {}", name(file));
            self.compile(Compile { files: &[file.into()], dir: &cwd, tc, flags, more: &[], out: out.clone(), title, quiet: false }).await?.answer
        };
        Ok(if answer["code"] == 0 { Ok(Program { exe: out, cwd, name: name(file), build: answer, mine: Mine::Beside(file.into()) }) } else { Err(joined([json!({ "ok": false }), answer])) })
    }

    async fn profile_cargo(&self, root: PathBuf, p: &Params) -> OrAnswer<Program> {
        let (name, usual) = match self.program(&root, p).await? {
            Ok(found) => found,
            Err(answer) => return Ok(Err(answer)),
        };
        // …/target/debug/name: a folder of its own in there, so that your own
        // release build needn't be made again
        let dir = usual.parent().and_then(Path::parent).ok_or("Where does Cargo build it?")?.join("profile");
        let run = self.cargo(&root, &["build", "--release", "--bin", &name, "--target-dir", &text(&dir)])?;
        let run = run.env("CARGO_PROFILE_RELEASE_DEBUG", "true").env("CARGO_PROFILE_RELEASE_STRIP", "false").title(format!("profile: cargo build --release --bin {name}"));
        let build = told(&self.tool(run).await);
        if build["code"] != 0 {
            return Ok(Err(joined([json!({ "ok": false }), build])));
        }
        Ok(Ok(Program { exe: exe(dir.join("release").join(&name)), cwd: root.clone(), name, build, mine: Mine::Project(root) }))
    }

    /// In build-profile/, so that your build stays as it is
    async fn profile_cmake(&self, root: PathBuf, p: &Params) -> OrAnswer<Program> {
        let target = match self.cmake_target(&root, p).await? {
            Ok(t) => t,
            Err(answer) => return Ok(Err(answer)),
        };
        let usual = super::cmake::build_dir(&root);
        let program = target.artifact.as_deref().and_then(|a| a.strip_prefix(&usual).ok()).ok_or("CMake doesn't say where that program is")?;
        let dir = root.join("build-profile");
        let mut args = vec!["-S".into(), text(&root), "-B".into(), text(&dir), "-DCMAKE_BUILD_TYPE=RelWithDebInfo".into()];
        if !dir.join("CMakeCache.txt").exists() {
            args.extend(self.cmake_tools());
        }
        // what it fetched for your build is good for this one
        if usual.join("_deps").is_dir() {
            args.push(format!("-DFETCHCONTENT_BASE_DIR={}", text(&dir.join("_deps"))));
            for e in fs::read_dir(usual.join("_deps")).into_iter().flatten().flatten().filter(|e| name(&e.path()).ends_with("-src")) {
                let source = e.path();
                args.push(format!("-DFETCHCONTENT_SOURCE_DIR_{}={}", name(&source).trim_end_matches("-src").to_uppercase(), text(&source)));
            }
        }
        let build = vec!["--build".into(), text(&dir), "-j".into(), self.jobs(), "--target".into(), target.name.clone()];
        let mut answer = Value::Null;
        for (args, title) in [(args, "profile: configure build-profile/".into()), (build, format!("profile: build {}", target.name))] {
            answer = told(&self.tool(Stream::new("cmake", args, &root).title(title)).await);
            if answer["code"] != 0 {
                return Ok(Err(joined([json!({ "ok": false }), answer])));
            }
        }
        Ok(Ok(Program { exe: dir.join(program), cwd: root.clone(), name: target.name, build: answer, mine: Mine::Project(root) }))
    }
}

/// A folder that goes when it's done with
struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tempdir(within: &Path) -> Result<TempDir, String> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = within.join(format!("run-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
    Ok(TempDir(dir))
}

// ---- from addresses to lines ------------------------------------------------

/// A call the program was in
#[derive(Clone, Debug)]
struct Call {
    function: String,
    /// Where in it, when that's known
    at: Option<(PathBuf, u32)>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Profile {
    samples: usize,
    cpu_ms: f64,
    /// Percent of the time that none of your code was in it (starting up)
    elsewhere: f64,
    /// The slowest first
    files: Vec<File>,
    functions: Vec<Function>,
}

#[derive(Serialize, Debug)]
struct File {
    file: PathBuf,
    percent: f64,
    lines: BTreeMap<u32, Line>,
}

#[derive(Serialize, Debug, Default)]
struct Line {
    /// Percent of the time spent on it, and in what it calls that isn't yours
    own: f64,
    /// And in your functions it calls
    all: f64,
    /// What it called that isn't yours, with percents of the whole time
    #[serde(skip_serializing_if = "Vec::is_empty")]
    calls: Vec<(String, f64)>,
}

#[derive(Serialize, Debug)]
struct Function {
    name: String,
    file: PathBuf,
    /// Its slowest line
    line: u32,
    own: f64,
    all: f64,
}

/// Which calls each address is in: several, where the compiler copied one
/// function into another
struct Names<'a> {
    samples: &'a Samples,
    /// Each module, once something was in it
    files: HashMap<usize, Option<(Loader, Exports)>>,
    known: HashMap<u64, Vec<Call>>,
}

/// The names a library offers, in order: many have no others
type Exports = Vec<(u64, u64, String)>;

fn exports(file: &Path) -> Option<Exports> {
    let data = fs::read(file).ok()?;
    let object = object::File::parse(&*data).ok()?;
    let mut all: Exports = object.dynamic_symbols().filter(|s| s.size() > 0).filter_map(|s| Some((s.address(), s.size(), s.name().ok()?.to_string()))).collect();
    all.sort();
    Some(all)
}

impl Names<'_> {
    /// Innermost first
    fn of(&mut self, address: u64) -> &[Call] {
        if !self.known.contains_key(&address) {
            let calls = self.look_up(address).unwrap_or_default();
            self.known.insert(address, calls);
        }
        &self.known[&address]
    }

    fn look_up(&mut self, address: u64) -> Option<Vec<Call>> {
        let (i, module) = self.samples.modules.iter().enumerate().find(|(_, m)| (m.start..m.end).contains(&address))?;
        let unknown = || vec![Call { function: name(&module.path), at: None }];
        let Some((loader, exports)) = self.files.entry(i).or_insert_with(|| Some((Loader::new(&module.path).ok()?, exports(&module.path).unwrap_or_default()))) else { return Some(unknown()) };
        let at = address - module.moved + loader.relative_address_base();
        let mut calls = vec![];
        if let Ok(mut frames) = loader.find_frames(at) {
            while let Ok(Some(f)) = frames.next() {
                let function = f.function.as_ref().and_then(|n| n.demangle().ok().map(|n| n.into_owned()));
                let place = f.location.and_then(|l| Some((tidy(Path::new(l.file?)), l.line.filter(|l| *l > 0)?)));
                calls.push(Call { function: function.unwrap_or_default(), at: place });
            }
        }
        // a function without line numbers may still have a name
        if let [only] = &mut calls[..]
            && only.function.is_empty()
        {
            only.function = loader.find_symbol(at).map(plain).unwrap_or_else(|| name(&module.path));
        }
        if calls.is_empty() {
            let before = exports.partition_point(|e| e.0 <= at);
            let exported = before.checked_sub(1).map(|i| &exports[i]).filter(|e| at < e.0 + e.1).map(|e| e.2.as_str());
            let function = loader.find_symbol(at).or(exported).map(plain);
            return Some(function.map_or_else(unknown, |function| vec![Call { function, at: None }]));
        }
        Some(calls)
    }
}

/// A symbol as it's written in the program; memcpy's variant for your
/// processor (__memcpy_avx_unaligned) is memcpy
fn plain(symbol: &str) -> String {
    let named = addr2line::demangle_auto(symbol.into(), None);
    let c = named.trim_start_matches('_');
    let variant = ["_avx", "_sse", "_evex", "_erms", "_unaligned", "_generic"].iter().filter_map(|v| c.find(v)).min();
    match variant {
        Some(end) if named.starts_with('_') && end > 0 => c[..end].into(),
        _ => named.into_owned(),
    }
}

/// `bool std::operator==<char, …>(std::__cxx11::basic_string<…> const&, …)` is
/// std::operator== to you. Rust's names are short already.
fn brief(name: &str) -> String {
    let Some(end) = name.rfind(')').filter(|_| !name.starts_with('<') && !name.contains("{{")) else { return name.into() };
    let (mut depth, mut start) = (0, None);
    for (i, c) in name[..=end].char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            start = Some(i);
            break;
        }
    }
    let Some(before) = start.map(|i| &name[..i]).filter(|b| !b.is_empty()) else { return name.into() };
    // operator<, operator->, operator new: not brackets, and not a space
    // between two things
    let (body, operator) = match before.find("operator") {
        Some(i) => {
            let sign = before[i..].trim_end();
            let symbol: String = sign["operator".len()..].chars().take_while(|c| !c.is_alphanumeric() && *c != ' ').collect();
            // operator<< <…>, operator==<…>
            let known = ["<=>", "<<=", ">>=", "->*", "<<", ">>", "<=", ">=", "==", "!=", "+=", "-=", "*=", "/=", "->", "()", "[]", "&&", "||", "++", "--", "<", ">", "+", "-", "*", "/", "%", "=", "!", "&", "|", "^", "~", ","];
            let short = known.iter().find(|k| symbol.starts_with(**k)).map(|k| format!("operator{k}"));
            (&before[..i], short.unwrap_or_else(|| sign.into()))
        }
        None => (before, String::new()),
    };
    let (mut depth, mut out) = (0, String::new());
    for c in body.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            // what it gives back comes first
            ' ' if depth == 0 => out.clear(),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = (out + &operator).replace("std::__cxx11::", "std::").replace("std::__1::", "std::");
    if out.is_empty() { name.into() } else { out }
}

fn count(samples: &Samples, mine: impl Fn(&Path) -> bool) -> Profile {
    let weight = |i: usize| samples.weights.get(i).copied().unwrap_or(1);
    let total: u64 = (0..samples.stacks.len()).map(weight).sum();
    let percent = |n: u64| (n as f64 * 1000.0 / total.max(1) as f64).round() / 10.0;
    let mut names = Names { samples, files: HashMap::new(), known: HashMap::new() };
    type Place = (PathBuf, u32);
    let mut own: HashMap<Place, u64> = HashMap::new();
    let mut all: HashMap<Place, u64> = HashMap::new();
    let mut called: HashMap<Place, HashMap<String, u64>> = HashMap::new();
    /// Its own time, all of it, and its own by line
    type Spent = (u64, u64, HashMap<u32, u64>);
    let mut functions: HashMap<(PathBuf, String), Spent> = HashMap::new();
    let mut elsewhere = 0;
    for (i, stack) in samples.stacks.iter().enumerate() {
        let time = weight(i);
        let mut inner: Option<String> = None;
        let (mut lines, mut seen) = (HashSet::new(), HashSet::new());
        for address in stack {
            for call in names.of(*address) {
                let Some(place) = call.at.as_ref().filter(|(f, _)| mine(f)) else {
                    if lines.is_empty() {
                        inner = Some(call.function.clone());
                    }
                    continue;
                };
                let function = (place.0.clone(), call.function.clone());
                if lines.is_empty() {
                    *own.entry(place.clone()).or_default() += time;
                    if let Some(name) = inner.take().filter(|n| !n.is_empty()) {
                        *called.entry(place.clone()).or_default().entry(name).or_default() += time;
                    }
                    let f = functions.entry(function.clone()).or_default();
                    f.0 += time;
                    *f.2.entry(place.1).or_default() += time;
                }
                // once, though it may call itself
                lines.insert(place.clone());
                seen.insert(function);
            }
        }
        elsewhere += if lines.is_empty() { time } else { 0 };
        for place in lines {
            *all.entry(place).or_default() += time;
        }
        for f in seen {
            functions.entry(f).or_default().1 += time;
        }
    }
    let mut files: BTreeMap<PathBuf, (u64, BTreeMap<u32, Line>)> = BTreeMap::new();
    for ((file, line), n) in &all {
        let place = (file.clone(), *line);
        let mine = own.get(&place).copied().unwrap_or(0);
        let mut calls: Vec<_> = called.remove(&place).unwrap_or_default().into_iter().collect();
        calls.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let calls = calls.into_iter().take(3).map(|(f, n)| (brief(&f), percent(n))).filter(|c| c.1 >= 0.5).collect();
        let f = files.entry(place.0).or_default();
        f.0 += mine;
        f.1.insert(place.1, Line { own: percent(mine), all: percent(*n), calls });
    }
    let mut files: Vec<_> = files.into_iter().map(|(file, (n, lines))| File { file, percent: percent(n), lines }).collect();
    files.sort_by(|a, b| b.percent.total_cmp(&a.percent));
    let mut functions: Vec<_> = functions
        .into_iter()
        .map(|((file, name), (own, total, lines))| {
            // main's slowest line may be one that calls: then any it was on
            let line = lines.into_iter().max_by_key(|l| (l.1, std::cmp::Reverse(l.0))).map_or(0, |l| l.0);
            Function { name: brief(&name), file, line, own: percent(own), all: percent(total) }
        })
        .collect();
    functions.sort_by(|a, b| b.own.total_cmp(&a.own).then_with(|| b.all.total_cmp(&a.all)).then_with(|| a.name.cmp(&b.name)));
    functions.truncate(100);
    Profile { samples: samples.stacks.len(), cpu_ms: samples.cpu.as_secs_f64() * 1000.0, elsewhere: percent(elsewhere), files, functions }
}

impl Builder {
    /// Windows: CMake would look for Visual Studio
    pub(super) fn cmake_tools(&self) -> Vec<String> {
        if !system::windows() {
            return vec![];
        }
        let (cpp, c) = (self.toolchain(false, None, None), self.toolchain(true, None, None));
        vec!["-G".into(), "Ninja".into(), format!("-DCMAKE_C_COMPILER={}", c.cc), format!("-DCMAKE_CXX_COMPILER={}", cpp.cc)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_symbols() {
        assert_eq!(plain("__memcpy_avx_unaligned_erms"), "memcpy");
        assert_eq!(plain("_ZN3foo3barEv"), "foo::bar()");
        assert_eq!(plain("malloc"), "malloc");
    }

    #[test]
    fn short_names() {
        let known = "known(std::vector<std::__cxx11::basic_string<char, std::char_traits<char> >, std::allocator<char> > const&, int (*)(int))";
        assert_eq!(brief(known), "known");
        assert_eq!(brief("bool std::operator==<char, std::char_traits<char> >(std::__cxx11::basic_string<char> const&)"), "std::operator==");
        assert_eq!(brief("void std::sort<int*>(int*, int*)"), "std::sort");
        assert_eq!(brief("std::__cxx11::basic_string<char>::_M_append(char const*, unsigned long)"), "std::basic_string::_M_append");
        assert_eq!(brief("std::ostream& operator<< <char>(std::ostream&, char)"), "operator<<");
        assert_eq!(brief("operator new(unsigned long)"), "operator new");
        for same in ["main", "a::slow", "<a::B as core::fmt::Display>::fmt", "a::main::{{closure}}", "malloc"] {
            assert_eq!(brief(same), same);
        }
    }

    #[test]
    fn what_is_yours() {
        let p = Mine::Project("/w".into());
        assert_eq!(["/w/src/a.c", "/w/build/_deps/x/a.c", "/w/.cargo/a.rs", "/usr/include/a.h"].map(|f| p.has(Path::new(f))), [true, false, false, false]);
        assert!(Mine::Beside("/w/build/a.c".into()).has(Path::new("/w/build/b.h")));
    }

    /// All of it: a program of ours, built here, sampled, and its slow line found
    async fn slow_line(source: &str, file: &str, build: impl Fn(&str, &str) -> Option<(&'static str, Vec<String>)>) {
        let dir = tempdir(&std::env::temp_dir()).unwrap();
        let (src, out) = (dir.0.join(file), exe(dir.0.join("program")));
        fs::write(&src, source).unwrap();
        let Some((cc, args)) = build(&text(&src), &text(&out)) else { return };
        let runs = crate::run::Runs::default();
        let windows = crate::rpc::Windows::default();
        let r = runs.stream(Stream::new(cc, args, &dir.0), &windows, |_| {}).await;
        assert_eq!(r.code, 0, "{:?}", r.output);
        // Windows' stack walker does one program at a time: the other test's
        // would be over before this one's turn, or this one before that one's
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _mine = TURN.lock().await;
        let sampler = Sampler::new(&runs, "gcc", &dir.0, &out).await.unwrap();
        let r = runs.stream(sampler.attach(Stream::new(&text(&out), vec![], &dir.0)).limit(LIMIT), &windows, |_| {}).await;
        assert_eq!(r.code, 0, "{:?}", r.output);
        let mine = Mine::Beside(src.clone());
        let samples = sampler.take();
        let p = count(&samples, |f| mine.has(f));
        assert!(p.samples > FEW && p.cpu_ms > 100.0, "{p:?}");
        let line = |mark: &str| source.lines().position(|l| l.contains(mark)).unwrap() as u32 + 1;
        let lines = &p.files.first().unwrap_or_else(|| panic!("{p:?}")).lines;
        // the processor may name the instruction after the slow one, and that's
        // the loop's own: with its `for`, on the line before
        let own = |n: u32| lines.get(&n).map_or(0.0, |l| l.own);
        assert!(own(line("SLOW")) + own(line("SLOW") - 1) > 80.0, "{p:?}");
        assert!(lines[&line("CALLS")].all > 80.0, "{p:?}");
        assert!(p.functions[0].name.contains("slow") && p.functions[0].own > 80.0, "{p:?}");
        assert!(p.functions.iter().any(|f| f.name.ends_with("main") && f.all > 80.0), "{p:?}");
    }

    #[cfg(any(target_os = "linux", all(windows, target_arch = "x86_64")))]
    #[tokio::test]
    async fn the_slow_line_in_c() {
        let source = "#include <stdio.h>\n__attribute__((noinline)) static unsigned slow(unsigned n)\n{\n    unsigned x = n;\n    for (unsigned i = 0; i < n; i++)\n        x = (x % 1000003u) * (x % 7919u) + i % (x % 97u + 1u); /* SLOW */\n    return x;\n}\nint main(void)\n{\n    unsigned x = slow(60000000u); /* CALLS */\n    printf(\"%u\\n\", x);\n    return 0;\n}\n";
        slow_line(source, "a.c", |src, out| crate::system::which("gcc").map(|_| ("gcc", ["-O2", "-g", "-o", out, src].map(String::from).to_vec()))).await;
    }

    #[cfg(any(target_os = "linux", all(windows, target_arch = "x86_64")))]
    #[tokio::test]
    async fn the_slow_line_in_rust() {
        let source = "#[inline(never)]\nfn slow(n: u32) -> u32 {\n    let mut x = n;\n    for i in 0..n {\n        x = (x % 1000003).wrapping_mul(x % 7919).wrapping_add(i % (x % 97 + 1)); // SLOW\n    }\n    x\n}\nfn main() {\n    let x = slow(60_000_000); // CALLS\n    println!(\"{x}\");\n}\n";
        slow_line(source, "b.rs", |src, out| Some(("rustc", ["-O", "-g", "-o", out, src].map(String::from).to_vec()))).await;
    }
}
