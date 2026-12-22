//! "Build a real thing": a project folder per track and language in
//! ~/mhde-builds/<track>-<lang>, made the way a real project is (Cargo.toml or
//! CMakeLists.txt, so F9, Ctrl+F9 and the debugger work in it too), and
//! checked a milestone at a time by running the program as a person would.
//! "Install it" builds it optimised and puts it on your PATH.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::exercises::{checked_flags, sanitizer_env};
use super::{Learn, data, first_chars, load, now, parsed, same, save, signal_name};
use crate::build::single::Compile;
use crate::build::{exe, write};
use crate::files::failed;
use crate::parse::Problem;
use crate::paths::{expand, home, text};
use crate::run::{Capture, Captured, Stream};
use crate::system;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    id: String,
    /// The program's name
    name: String,
    title: String,
    blurb: String,
    skills: Vec<String>,
    milestones: Vec<Milestone>,
    /// The language of the program you write again in another one
    port: Option<String>,
    langs: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Milestone {
    title: String,
    brief: String,
    /// By language, or "all"
    #[serde(default)]
    hints: BTreeMap<String, Vec<String>>,
    tests: Vec<Test>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Test {
    name: String,
    #[serde(default)]
    files: BTreeMap<String, Text>,
    run: Vec<Run>,
    /// The files it leaves; false: it should be gone
    #[serde(default)]
    after: BTreeMap<String, After>,
}

/// One command, and what should come of it
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Run {
    #[serde(default)]
    args: Vec<String>,
    stdin: Option<Text>,
    out: Option<Text>,
    out_has: Option<String>,
    #[serde(default)]
    code: u32,
    /// Something on standard error
    #[serde(default)]
    err: bool,
    err_has: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum After {
    Holds(String),
    Exists(bool),
}

/// Text, or pieces of a long one
#[derive(Deserialize)]
#[serde(untagged)]
enum Text {
    Plain(String),
    Pieces(Vec<Piece>),
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Piece {
    Plain(String),
    Repeat { repeat: String, times: u32 },
}

impl Text {
    fn text(&self) -> String {
        let piece = |p: &Piece| match p {
            Piece::Plain(s) => s.clone(),
            Piece::Repeat { repeat, times } if !repeat.contains("i}") && !repeat.contains("{i") => repeat.repeat(*times as usize),
            Piece::Repeat { repeat, times } => (0..*times).map(|i| repeat.replace("{i}", &i.to_string()).replace("{i%10}", &(i % 10).to_string()).replace("{5000-i}", &5000u32.saturating_sub(i).to_string())).collect(),
        };
        match self {
            Text::Plain(s) => s.clone(),
            Text::Pieces(all) => all.iter().map(piece).collect(),
        }
    }
}

static TRACKS: LazyLock<Vec<Track>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        track: Vec<Track>,
    }
    parsed::<File>(include_str!("../../learn/tracks.toml")).track
});

/// The finished programs, and the originals to port
fn given(id: &str, name: &str) -> Option<&'static str> {
    macro_rules! files {
        ($($f:literal),*) => { [$(($f, include_str!(concat!("../../learn/tracks/", $f)))),*] };
    }
    static FILES: &[(&str, &str)] = &files![
        "adventure/solution.c", "adventure/solution.cpp", "adventure/solution.rs", "count/solution.c", "count/solution.cpp", "count/solution.rs",
        "jsonq/solution.c", "jsonq/solution.cpp", "jsonq/solution.rs", "kv/solution.c", "kv/solution.cpp", "kv/solution.rs",
        "todo/solution.c", "todo/solution.cpp", "todo/solution.rs", "port-caesar/original.c", "port-caesar/solution.cpp", "port-caesar/solution.rs",
        "port-rpn/original.c", "port-rpn/solution.cpp", "port-rpn/solution.rs", "port-stats/original.c", "port-stats/solution.cpp", "port-stats/solution.rs"
    ];
    FILES.iter().find(|(f, _)| *f == format!("{id}/{name}")).map(|(_, text)| *text)
}

fn ending(lang: &str) -> &str {
    if lang == "rust" { "rs" } else { lang }
}

impl Track {
    fn langs(&self) -> Vec<&str> {
        self.langs.as_ref().map_or(vec!["c", "cpp", "rust"], |l| l.iter().map(String::as_str).collect())
    }
    fn solution(&self, lang: &str) -> Option<&'static str> {
        given(&self.id, &format!("solution.{}", ending(lang)))
    }
}

/// How far you are: by track and language ("count-c")
#[derive(Deserialize, Serialize, Default, Clone)]
struct Reached {
    /// Milestones passed
    #[serde(default)]
    reached: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    installed: Option<String>,
}
type Progress = BTreeMap<String, Reached>;

/// What went wrong in a test
#[derive(Serialize, Default)]
struct Fail {
    cmd: String,
    what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    got: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    want: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stderr: Option<String>,
}

struct Built {
    ok: bool,
    problems: Vec<Problem>,
    exe: PathBuf,
    /// The sanitizers' part of what it was built with
    checks: Vec<String>,
}

impl Learn {
    pub(super) async fn tracks(&self, method: &str, p: &Value) -> Result<Value, String> {
        if method == "tracks.list" {
            return Ok(self.track_list());
        }
        let (id, lang) = (p["id"].as_str().unwrap_or_default(), p["lang"].as_str().unwrap_or_default());
        let t = TRACKS.iter().find(|t| t.id == id).ok_or(format!("No track {id}"))?;
        if !t.langs().contains(&lang) {
            return Err("Pick a track and a language".into());
        }
        match method {
            "tracks.get" => Ok(self.track(t, lang)),
            "tracks.open" => self.open_track(t, lang),
            "tracks.check" => self.check_track(t, lang, p["milestone"].as_u64()).await,
            "tracks.install" => self.install(t, lang).await,
            "tracks.solution" => {
                let text = t.solution(lang).ok_or("No solution for this one")?;
                Ok(json!({ "text": text, "name": format!("solution.{}", ending(lang)) }))
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    fn track_progress(&self) -> Progress {
        load(&data("tracks", "progress.json"))
    }
    fn change_track(&self, t: &Track, lang: &str, f: impl FnOnce(&mut Reached)) -> Result<(), String> {
        let _turn = self.progress.lock().unwrap();
        let mut all = self.track_progress();
        f(all.entry(format!("{}-{lang}", t.id)).or_default());
        save(&data("tracks", "progress.json"), &all)
    }

    fn track_dir(&self, t: &Track, lang: &str) -> PathBuf {
        let set = self.builder.config.text("/buildsDir");
        expand(if set.is_empty() { "~/mhde-builds" } else { &set }).join(format!("{}-{lang}", t.id))
    }

    fn track_list(&self) -> Value {
        let all = self.track_progress();
        let one = |t: &Track| {
            let langs: Map<String, Value> = t.langs().into_iter().map(|lang| {
                let r = all.get(&format!("{}-{lang}", t.id)).cloned().unwrap_or_default();
                (lang.to_string(), json!({ "reached": r.reached, "started": self.track_dir(t, lang).exists(), "installed": r.installed }))
            }).collect();
            json!({ "id": t.id, "name": t.name, "title": t.title, "blurb": t.blurb, "skills": t.skills, "milestones": t.milestones.len(), "port": t.port, "langs": langs })
        };
        TRACKS.iter().map(one).collect()
    }

    fn track(&self, t: &Track, lang: &str) -> Value {
        let r = self.track_progress().remove(&format!("{}-{lang}", t.id)).unwrap_or_default();
        let dir = self.track_dir(t, lang);
        let milestone = |m: &Milestone| {
            let hints: Vec<_> = [lang, "all"].iter().filter_map(|k| m.hints.get(*k)).flatten().collect();
            let tests: Vec<_> = m.tests.iter().map(|x| json!({ "name": x.name, "commands": x.run.iter().map(|r| command(&t.name, r)).collect::<Vec<_>>() })).collect();
            json!({ "title": m.title, "brief": m.brief, "hints": hints, "tests": tests })
        };
        json!({
            "id": t.id, "lang": lang, "name": t.name, "title": t.title, "blurb": t.blurb, "skills": t.skills, "langs": t.langs(), "port": t.port,
            "original": t.port.as_ref().and_then(|l| given(&t.id, &format!("original.{}", ending(l)))),
            "dir": dir, "main": dir.join("src").join(format!("main.{}", ending(lang))), "started": dir.exists(), "reached": r.reached, "installed": r.installed,
            "milestones": t.milestones.iter().map(milestone).collect::<Vec<_>>(), "hasSolution": t.solution(lang).is_some(),
        })
    }

    /// Start a project, or open it again: a file that's there stays as it is
    fn open_track(&self, t: &Track, lang: &str) -> Result<Value, String> {
        let dir = self.track_dir(t, lang);
        let src = dir.join("src");
        fs::create_dir_all(&src).map_err(failed("mkdir", &src))?;
        for (name, text) in self.project_files(t, lang) {
            let file = dir.join(&name);
            if !file.exists() {
                write(&file, &text)?;
            }
        }
        Ok(json!({ "dir": dir, "main": src.join(format!("main.{}", ending(lang))) }))
    }

    fn project_files(&self, t: &Track, lang: &str) -> Vec<(String, String)> {
        let name = &t.name;
        let mut files = vec![(format!("src/main.{}", ending(lang)), starter(t, lang))];
        if lang == "rust" {
            files.push(("Cargo.toml".into(), format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"{}\"\n\n[dependencies]\n", self.builder.edition())));
            files.push((".gitignore".into(), "target/\n".into()));
        } else {
            let std = self.builder.toolchain(lang == "c", None, None).std;
            let std = std.trim_start_matches(|c: char| !c.is_ascii_digit()).replace("2x", "23").replace("2c", "26");
            let (cmake, ext) = (if lang == "c" { "C" } else { "CXX" }, ending(lang));
            files.push(("CMakeLists.txt".into(), format!(
                "cmake_minimum_required(VERSION 3.20)\nproject({name} {cmake})\n\nset(CMAKE_{cmake}_STANDARD {std})\nset(CMAKE_EXPORT_COMPILE_COMMANDS ON)\nif(NOT CMAKE_BUILD_TYPE)\n    set(CMAKE_BUILD_TYPE Debug)\nendif()\n\nfile(GLOB SOURCES CONFIGURE_DEPENDS src/*.{ext})\nadd_executable({name} ${{SOURCES}})\ntarget_compile_options({name} PRIVATE -Wall -Wextra)\n"
            )));
            files.push((".gitignore".into(), "build/\n.mhde/\n".into()));
        }
        let steps: Vec<_> = t.milestones.iter().enumerate().map(|(i, m)| format!("{}. {}", i + 1, m.title)).collect();
        let readme = format!("# {}\n\n{}\n\n## Milestones\n\n{}\n\nIn MHDE: Learn → Build a real thing → {name}. F7 checks the milestone you're on.\n", t.title, t.blurb, steps.join("\n"));
        files.push(("README.md".into(), readme));
        files
    }

    async fn build_track(&self, t: &Track, lang: &str, release: bool) -> Result<Built, String> {
        let (dir, b) = (self.track_dir(t, lang), &self.builder);
        if lang == "rust" {
            let how = if release { " --release" } else { "" };
            let args = format!("build{how} --color=never").split(' ').map(String::from).collect();
            let r = b.tool(Stream::new("cargo", args, &dir).title(format!("{}: cargo build{how}", t.name)).source("cargo")).await;
            let exe = exe(dir.join("target").join(if release { "release" } else { "debug" }).join(&t.name));
            return Ok(Built { ok: r.code == 0, problems: r.problems, exe, checks: vec![] });
        }
        let src = dir.join("src");
        let mut files: Vec<PathBuf> = fs::read_dir(&src).map_err(failed("scandir", &src))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == ending(lang))).collect();
        files.sort();
        if files.is_empty() {
            return Err(format!("No .{} files in {}", ending(lang), text(&src)));
        }
        let out = dir.join(".mhde");
        fs::create_dir_all(&out).map_err(failed("mkdir", &out))?;
        let out = exe(out.join(if release { format!("{}-release", t.name) } else { t.name.clone() }));
        let tc = b.toolchain(lang == "c", None, None);
        let checks = if release { vec!["-O2".into()] } else { checked_flags(&tc.cc)? };
        let flags = [vec!["-Wall".into(), "-Wextra".into()], checks.clone()].concat();
        let title = format!("{}: {{cc}} {}", t.name, if release { "-O2" } else { "(sanitizers on)" });
        let r = b.compile(Compile { files: &files, dir: &dir, tc, flags, more: &[], out, title, quiet: false }).await?;
        Ok(Built { ok: r.ok, problems: r.problems, exe: r.exe, checks })
    }

    async fn check_track(&self, t: &Track, lang: &str, milestone: Option<u64>) -> Result<Value, String> {
        let reached = self.track_progress().get(&format!("{}-{lang}", t.id)).map_or(0, |r| r.reached);
        let last = t.milestones.len() - 1;
        let at = milestone.map_or(reached, |m| m as usize).min(last);
        let b = self.build_track(t, lang, false).await?;
        if !b.ok {
            return Ok(json!({ "compiled": false, "milestone": at, "problems": b.problems, "results": [] }));
        }
        let (mut results, mut passed) = (vec![], true);
        for test in &t.milestones[at].tests {
            let fails = self.run_test(&b, test, &t.name).await?;
            passed &= fails.is_empty();
            results.push(json!({ "name": test.name, "fails": fails }));
        }
        if passed {
            self.change_track(t, lang, |r| {
                r.reached = r.reached.max(at + 1);
                r.updated = Some(now());
            })?;
        }
        Ok(json!({ "compiled": true, "milestone": at, "passed": passed, "problems": b.problems, "results": results, "finished": passed && at == last }))
    }

    /// A new folder, the test's files, and its commands in order, up to the
    /// first that goes wrong. Nothing wrong: it passed.
    async fn run_test(&self, b: &Built, test: &Test, name: &str) -> Result<Vec<Fail>, String> {
        let dir = Scratch::new()?;
        for (f, text) in &test.files {
            let file = dir.0.join(f);
            let folder = file.parent().unwrap_or(&dir.0);
            fs::create_dir_all(folder).map_err(failed("mkdir", folder))?;
            write(&file, &text.text())?;
        }
        for r in &test.run {
            let mut run = Capture::new(&text(&b.exe), r.args.clone(), &dir.0).env("RUST_BACKTRACE", "0").limit(10_000.0);
            for (k, v) in sanitizer_env(&b.checks) {
                run = run.env(k, v);
            }
            if let Some(typed) = &r.stdin {
                run = run.input(typed.text());
            }
            let fails = judged(r, &self.builder.runs.capture(run).await, &command(name, r));
            if !fails.is_empty() {
                return Ok(fails);
            }
        }
        let mut fails = vec![];
        for (f, want) in &test.after {
            let got = fs::read(dir.0.join(f)).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            let what = match (want, &got) {
                (After::Exists(false), Some(_)) => format!("{f} shouldn't be there"),
                (After::Holds(_) | After::Exists(true), None) => format!("{f} should be there"),
                (After::Holds(want), Some(got)) if got != want => {
                    fails.push(Fail { cmd: "(afterwards)".into(), what: format!("{f} holds something else"), got: Some(first_chars(got, 2000)), want: Some(want.clone()), stderr: None });
                    continue;
                }
                _ => continue,
            };
            fails.push(Fail { cmd: "(afterwards)".into(), what, ..Fail::default() });
        }
        Ok(fails)
    }

    async fn install(&self, t: &Track, lang: &str) -> Result<Value, String> {
        let b = self.build_track(t, lang, true).await?;
        if !b.ok {
            return Ok(json!({ "ok": false, "problems": b.problems }));
        }
        let bin = if system::windows() { system::tools_dir().join("mybin") } else { home().join(".local").join("bin") };
        fs::create_dir_all(&bin).map_err(failed("mkdir", &bin))?;
        let to = exe(bin.join(&t.name));
        // (its permissions come along)
        fs::copy(&b.exe, &to).map_err(failed("copyfile", &to))?;
        self.change_track(t, lang, |r| r.installed = Some(text(&to)))?;
        let on_path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d == bin);
        Ok(json!({ "ok": true, "path": to, "dir": bin, "onPath": on_path, "name": t.name }))
    }
}

/// An empty folder, gone again afterwards
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("mhde-track-{:08x}", getrandom::u32().map_err(|e| e.to_string())?));
        fs::create_dir(&dir).map_err(failed("mkdir", &dir))?;
        Ok(Scratch(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What was wrong with how a command went
fn judged(r: &Run, got: &Captured, cmd: &str) -> Vec<Fail> {
    let fail = |what: String| Fail { cmd: cmd.into(), what, ..Fail::default() };
    let err = got.error.as_ref().unwrap_or(&got.err);
    if got.timed_out {
        return vec![fail("it didn't finish in 10 seconds (waiting for input? an endless loop?)".into())];
    }
    let crash = |l: &&str| ["ERROR: AddressSanitizer", "runtime error", "panicked at", "LeakSanitizer"].iter().any(|c| l.contains(c));
    if let Some(line) = err.lines().find(crash) {
        return vec![Fail { stderr: Some(first_chars(err, 3000)), ..fail(format!("it crashed: {}", line.trim())) }];
    }
    let mut fails = vec![];
    if let Some(want) = r.out.as_ref().map(Text::text).filter(|want| !same(&got.out, want)) {
        fails.push(Fail { got: Some(first_chars(&got.out, 2000)), want: Some(want), ..fail("it printed something else".into()) });
    }
    if let Some(want) = r.out_has.as_ref().filter(|want| !got.out.contains(*want)) {
        fails.push(Fail { got: Some(first_chars(&got.out, 2000)), ..fail(format!("it should print {}", json!(want))) });
    }
    if got.code != Some(r.code) {
        let code = got.signal.map(signal_name).unwrap_or_else(|| got.code.map_or("nothing".into(), |c| c.to_string()));
        fails.push(Fail { stderr: Some(first_chars(err, 1000)), ..fail(format!("it exited with code {code}, expected {}", r.code)) });
    }
    if r.err && err.trim().is_empty() {
        fails.push(fail("it should print an error message on standard error".into()));
    }
    if let Some(want) = r.err_has.as_ref().filter(|want| !err.contains(*want)) {
        let got = if err.is_empty() { "(nothing)".into() } else { first_chars(err, 1000) };
        fails.push(Fail { got: Some(got), ..fail(format!("standard error should say {}", json!(want))) });
    }
    fails
}

/// How you'd type it: count -l 'my file.txt'   (typed: "one\n")
fn command(name: &str, r: &Run) -> String {
    let quoted = |a: &String| {
        let plain = !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "_./=:-".contains(c));
        if plain { a.clone() } else { format!("'{}'", a.replace('\'', r"'\''")) }
    };
    let mut shown = std::iter::once(name.to_string()).chain(r.args.iter().map(quoted)).collect::<Vec<_>>().join(" ");
    if let Some(typed) = r.stdin.as_ref().map(Text::text).filter(|t| !t.is_empty()) {
        let more = if typed.chars().count() > 60 { "…" } else { "" };
        shown += &format!("   (typed: {}{more})", json!(first_chars(&typed, 60)));
    }
    shown
}

fn starter(t: &Track, lang: &str) -> String {
    let head = if t.port.is_some() {
        format!("{}\n\nThe C version is on the track page (Learn → Port it). Write the same\nprogram in this language; F7 checks it behaves exactly the same.", t.title)
    } else {
        format!("{}\n\nMilestone 1: {}. The steps are in Learn → Build a real thing;\nF7 checks the milestone you're on.", t.title, t.milestones[0].title)
    };
    let commented = head.replace('\n', "\n// ");
    match lang {
        "c" => format!("/* {} */\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n\nint main(int argc, char **argv)\n{{\n    (void)argc;\n    (void)argv;\n    /* your code */\n    return 0;\n}}\n", head.replace("*/", "* /")),
        "cpp" => format!("// {commented}\n#include <iostream>\n#include <string>\n#include <vector>\n\nint main(int argc, char** argv)\n{{\n    std::vector<std::string> args(argv + 1, argv + argc);\n    // your code\n    return 0;\n}}\n"),
        _ => format!("// {commented}\n\nfn main() {{\n    let args: Vec<String> = std::env::args().skip(1).collect();\n    // your code\n    let _ = args;\n}}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_all_well_formed() {
        assert_eq!(TRACKS.len(), 8);
        for t in TRACKS.iter() {
            assert!(!t.milestones.is_empty() && t.milestones.iter().all(|m| !m.tests.is_empty()), "{}", t.id);
            assert!(t.langs().iter().all(|l| t.solution(l).is_some()), "{}", t.id);
            assert!(t.port.as_ref().is_none_or(|l| given(&t.id, &format!("original.{l}")).is_some()), "{}", t.id);
        }
    }

    #[test]
    fn long_texts_come_in_pieces() {
        let t: Test = toml::from_str("name = \"x\"\nrun = [{ stdin = [{ repeat = \"{i%10}:{i} \", times = 12 }, \"end\"] }, { stdin = [{ repeat = \"{5000-i} \", times = 2 }] }, { stdin = [{ repeat = \"[\", times = 3 }] }]").unwrap();
        let typed: Vec<String> = t.run.iter().map(|r| r.stdin.as_ref().unwrap().text()).collect();
        assert_eq!(typed, ["0:0 1:1 2:2 3:3 4:4 5:5 6:6 7:7 8:8 9:9 0:10 1:11 end", "5000 4999 ", "[[["]);
        assert_eq!(command("jq", &toml::from_str::<Run>("args = [\"-l\", \"it's\", \"\"]\nstdin = \"a\\n\"").unwrap()), r#"jq -l 'it'\''s' ''   (typed: "a\n")"#);
    }
}
