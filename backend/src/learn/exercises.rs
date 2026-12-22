//! Exercises: one small step at a time. Your file is in
//! ~/workbench-exercises/<id>/, yours to keep; it's compiled with a test
//! program ([`super::harness`]) for the steps you've reached, with the
//! sanitizers on, and you hear exactly which check failed, and why.
//!
//! How far you are, what you wrote for the "explain it" steps, and a log of
//! each day for the progress map are in the data folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::harness::{self, Fail, Step as StepResult};
use super::{Learn, data, load, now, parsed, same, save};
use crate::build::single::{Compile, sanitizer_flags};
use crate::build::{exe, run_env, write};
use crate::files::failed;
use crate::paths::{expand, text};
use crate::parse::Problem;
use crate::run::Stream;
use crate::system;

/// What the window gets of it: not the answers
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Exercise {
    pub id: String,
    /// c, cpp or rust
    pub lang: String,
    /// functions, program or ctf (learn/exercises.toml says what they are)
    kind: String,
    track: String,
    topic: String,
    pub file: String,
    title: String,
    intro: String,
    #[serde(default)]
    starter: String,
    /// What the test program needs to know about your functions
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decls: Option<String>,
    /// Others in the folder
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
    pub steps: Vec<Step>,
    #[serde(skip_serializing, default)]
    solution: String,
    /// One per step, where the last one's wouldn't do for the first
    #[serde(skip_serializing, default)]
    solutions: Vec<String>,
    /// "thread": the data race lab
    #[serde(skip_serializing_if = "Option::is_none")]
    sanitize: Option<String>,
    // a program to take apart
    #[serde(skip_serializing, default)]
    source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    build: Vec<String>,
    #[serde(skip_serializing, default)]
    flag_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    show_source: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub title: String,
    brief: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hints: Option<Vec<String>>,
    /// tests, reflect (a question for you) or flag
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(skip_serializing, default)]
    pub test: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cases: Option<Vec<Case>>,
    #[serde(skip_serializing, default)]
    answer: String,
}

#[derive(Deserialize, Serialize)]
struct Case {
    input: String,
    #[serde(skip_serializing)]
    expected: String,
}

static EXERCISES: LazyLock<Vec<Exercise>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        exercise: Vec<Exercise>,
    }
    let files = [
        include_str!("../../learn/exercises.toml"),
        include_str!("../../learn/exercises-rust.toml"),
        include_str!("../../learn/exercises-rust-more.toml"),
        include_str!("../../learn/exercises-more.toml"),
    ];
    let mut all: Vec<Exercise> = files.iter().flat_map(|f| parsed::<File>(f).exercise).collect();
    for ex in &mut all {
        for s in ex.steps.iter_mut().filter(|s| s.kind.is_empty()) {
            s.kind = if ex.kind == "ctf" { "flag" } else { "tests" }.into();
        }
    }
    all
});

#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
struct Progress {
    exercises: BTreeMap<String, Reached>,
    days: BTreeMap<String, Day>,
    /// Today's exercise
    #[serde(skip_serializing_if = "Option::is_none")]
    today: Option<Today>,
}

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(default)]
struct Reached {
    /// The step you're on
    step: usize,
    done: bool,
    attempts: u32,
    /// What you wrote, by step
    reflections: BTreeMap<String, String>,
    updated: Option<i64>,
}
impl Reached {
    fn started(&self) -> bool {
        !self.done && (self.step > 0 || self.attempts > 0)
    }
}

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct Day {
    steps: u32,
    checks: u32,
    passed_checks: u32,
    minutes: u32,
}

#[derive(Deserialize, Serialize, Clone)]
struct Today {
    date: String,
    id: String,
    reason: String,
    redo: bool,
    picked: i64,
}

impl Progress {
    fn today(&mut self) -> &mut Day {
        self.days.entry(date()).or_default()
    }
    fn of(&mut self, ex: &Exercise) -> &mut Reached {
        self.exercises.entry(ex.id.clone()).or_default()
    }
    /// On to the next step
    fn advance(&mut self, ex: &Exercise, to: usize) {
        let r = self.of(ex);
        r.step = to.min(ex.steps.len());
        r.done |= r.step == ex.steps.len();
        self.today().steps += 1;
    }
}

fn date() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

/// How a check went
struct Checked {
    compiled: bool,
    problems: Vec<Problem>,
    results: Vec<StepResult>,
    output: Option<String>,
}

fn find(p: &Value) -> Result<&'static Exercise, String> {
    let id = p["id"].as_str().unwrap_or_default();
    EXERCISES.iter().find(|e| e.id == id).ok_or(format!("No exercise {id}"))
}

fn tail(s: &str, n: usize) -> String {
    let skip = s.chars().count().saturating_sub(n);
    s.chars().skip(skip).collect()
}

impl Learn {
    pub(super) async fn exercises(&self, method: &str, p: &Value) -> Result<Value, String> {
        match method {
            "exercises.list" => Ok(self.list()),
            "exercises.open" => self.open_exercise(find(p)?).await,
            "exercises.check" => self.check(find(p)?).await,
            "exercises.reflect" => self.reflect(p),
            "exercises.flag" => self.flag(p),
            "exercises.solution" => {
                let ex = find(p).ok().filter(|e| e.kind != "ctf").ok_or("No solution to show")?;
                let own = p["step"].as_u64().and_then(|s| ex.solutions.get(s as usize));
                let whole = Some(&ex.solution).filter(|s| !s.is_empty()).or(ex.solutions.last());
                Ok(json!({ "text": own.or(whole) }))
            }
            "exercises.reset" => self.reset(find(p)?),
            "exercises.today" => self.today(),
            "progress.summary" => Ok(self.summary()),
            "progress.minutes" => {
                let minutes = p["minutes"].as_f64().unwrap_or(0.0).round().clamp(0.0, 600.0) as u32;
                self.change(|all| all.today().minutes += minutes)?;
                Ok(true.into())
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    /// Read the progress file, change something, and write it
    fn change<T>(&self, f: impl FnOnce(&mut Progress) -> T) -> Result<T, String> {
        let _turn = self.progress.lock().unwrap();
        let file = data("exercises", "progress.json");
        let mut p: Progress = load(&file);
        let result = f(&mut p);
        save(&file, &p)?;
        Ok(result)
    }

    /// Something you did, and that the lists in the window should show
    fn did<T>(&self, ex: &Exercise, f: impl FnOnce(&mut Progress) -> T) -> Result<(T, Reached), String> {
        let done = self.change(|p| {
            let result = f(p);
            let r = p.of(ex);
            r.updated = Some(now());
            (result, r.clone())
        })?;
        self.builder.windows.event("exercises.changed", json!({ "id": ex.id }));
        Ok(done)
    }

    fn dir(&self, ex: &Exercise) -> PathBuf {
        let set = self.builder.config.text("/exercisesDir");
        expand(if set.is_empty() { "~/workbench-exercises" } else { &set }).join(&ex.id)
    }

    fn list(&self) -> Value {
        let p: Progress = load(&data("exercises", "progress.json"));
        let one = |ex: &Exercise| {
            let r = p.exercises.get(&ex.id).cloned().unwrap_or_default();
            json!({
                "id": ex.id, "title": ex.title, "track": ex.track, "topic": ex.topic, "lang": ex.lang, "kind": ex.kind, "steps": ex.steps.len(),
                "step": r.step, "done": r.done, "attempts": r.attempts, "updated": r.updated, "dir": self.dir(ex),
            })
        };
        EXERCISES.iter().map(one).collect()
    }

    /// Make its folder: the files that come with it always, yours only if it
    /// isn't there
    async fn open_exercise(&self, ex: &'static Exercise) -> Result<Value, String> {
        let dir = self.dir(ex);
        fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
        for (name, text) in &ex.files {
            write(&dir.join(name), text)?;
        }
        let file = dir.join(&ex.file);
        let ctf = ex.kind == "ctf";
        if ctf {
            self.build_ctf(ex, &dir).await?;
        } else if !file.exists() {
            write(&file, &ex.starter)?;
        }
        let r = self.change(|p| {
            let r = p.of(ex);
            r.updated = r.updated.or(Some(now()));
            r.clone()
        })?;
        Ok(json!({ "exercise": ex, "dir": dir, "file": (!ctf).then_some(&file), "binary": ctf.then_some(&file), "progress": r }))
    }

    /// The program to take apart. You don't get its source, except where
    /// reading it is the point.
    async fn build_ctf(&self, ex: &Exercise, dir: &Path) -> Result<(), String> {
        let work = work_dir(dir)?;
        let source = work.join(format!("{}.c", ex.file));
        if ex.show_source == Some(true) {
            write(&dir.join(format!("{}.c", ex.file)), &ex.source)?;
        }
        let program = exe(dir.join(&ex.file));
        if program.exists() {
            return Ok(());
        }
        write(&source, &ex.source)?;
        let args = [ex.build.clone(), vec!["-o".into(), text(&program), text(&source)]].concat();
        let r = self.builder.tool(Stream::new(&self.builder.toolchain(true, None, None).cc, args, dir).title(format!("build {}", ex.file)).quiet()).await;
        let _ = fs::remove_file(&source);
        if r.code != 0 {
            return Err(format!("Couldn't build {}: {}", ex.file, super::first_chars(&r.output.unwrap_or_default(), 400)));
        }
        Ok(())
    }

    async fn check(&self, ex: &'static Exercise) -> Result<Value, String> {
        if ex.kind == "ctf" {
            return Err("This one is checked by entering the flag".into());
        }
        let before = self.change(|p| p.of(ex).clone())?;
        let current = before.step.min(ex.steps.len() - 1);
        if ex.steps[current].kind == "reflect" && !before.done {
            return Ok(json!({ "ok": false, "reflect": true, "step": current, "progress": before }));
        }
        let dir = self.dir(ex);
        let r = match (ex.kind.as_str(), ex.lang.as_str()) {
            ("program", _) => self.check_program(ex, &dir, current).await?,
            (_, "rust") => self.check_rust(ex, &dir, if before.done { ex.steps.len() - 1 } else { current }).await?,
            _ => self.check_functions(ex, &dir, if before.done { ex.steps.len() - 1 } else { current }).await?,
        };
        let all_passed = r.results.iter().all(|s| s.passed);
        // the step you're on, and the ones before it still work: on to the next
        let advanced = r.compiled && !before.done && all_passed && r.results.iter().any(|s| s.step == current);
        let ((), progress) = self.did(ex, |p| {
            p.of(ex).attempts += 1;
            p.today().checks += 1;
            if advanced {
                p.advance(ex, current + 1);
            }
            if !r.results.is_empty() && all_passed {
                p.today().passed_checks += 1;
            }
        })?;
        let mut answer = json!({ "compiled": r.compiled, "problems": r.problems, "results": r.results, "advanced": advanced, "progress": progress, "file": dir.join(&ex.file) });
        if let Some(output) = r.output {
            answer["output"] = output.into();
        }
        Ok(answer)
    }

    async fn check_functions(&self, ex: &Exercise, dir: &Path, upto: usize) -> Result<Checked, String> {
        let (work, steps, b) = (work_dir(dir)?, harness::steps(ex, upto), &self.builder);
        let tests = work.join(if ex.lang == "cpp" { "tests.cpp" } else { "tests.c" });
        write(&tests, &harness::c(ex, &steps))?;
        let tc = b.toolchain(ex.lang == "c", None, None);
        // the data race lab needs ThreadSanitizer instead, where there is one
        let race = ex.sanitize.as_deref() == Some("thread");
        let tsan = race && !system::windows() && !system::NAME.ends_with("bsd");
        let san = if tsan { ["-g", "-O1", "-fsanitize=thread"].map(String::from).to_vec() } else { checked_flags(&tc.cc)? };
        let flags = [["-Wall", "-Wextra", "-Wno-unused-parameter"].map(String::from).to_vec(), san.clone(), vec!["-I".into(), text(dir)]].concat();
        let (files, more): (_, &[&str]) = ([dir.join(&ex.file), tests], if race { &["-pthread"] } else { &[] });
        let c = b.compile(Compile { files: &files, dir, tc, flags, more, out: exe(work.join("tests")), title: format!("exercise: {}", ex.title), quiet: false }).await?;
        if !c.ok {
            return Ok(not_compiled(yours(c.problems, dir), &steps));
        }
        let run = Stream::new(&text(&c.exe), vec![], dir).title(format!("exercise: tests up to step {}", upto + 1)).source("test").limit(20_000.0);
        let run = if tsan { run.env("TSAN_OPTIONS", "halt_on_error=1 exitcode=66") } else { with_run_env(run, &san) };
        let r = b.tool(run).await;
        let output = r.output.unwrap_or_default();
        let results = harness::read_c(&output, &steps, r.code);
        Ok(Checked { compiled: true, problems: with_running(yours(c.problems, dir), yours(r.problems, dir)), results, output: Some(tail(&output, 8000)) })
    }

    async fn check_rust(&self, ex: &Exercise, dir: &Path, upto: usize) -> Result<Checked, String> {
        let (work, steps, b) = (work_dir(dir)?, harness::steps(ex, upto), &self.builder);
        let (tests, program) = (work.join("tests.rs"), exe(work.join("tests")));
        write(&tests, &harness::rust(ex, &steps))?;
        let args = ["--edition", &b.edition(), "--color=never", "--test", "-g", "-o", &text(&program), &text(&tests)].map(String::from).to_vec();
        let c = b.tool(Stream::new("rustc", args, dir).title(format!("exercise: {}", ex.title)).source("rustc")).await;
        if c.code != 0 {
            // (one only in the exercise's own tests is better than none at all)
            let mine = yours(c.problems.clone(), dir);
            return Ok(not_compiled(if mine.is_empty() { c.problems } else { mine }, &steps));
        }
        let args = ["--test-threads=1", "--color=never"].map(String::from).to_vec();
        let run = Stream::new(&text(&program), args, dir).title(format!("exercise: tests up to step {}", upto + 1)).source("test");
        let r = b.tool(run.env("RUST_BACKTRACE", "0").limit(10_000.0)).await;
        let output = r.output.unwrap_or_default();
        let results = harness::read_rust(&output, &steps);
        Ok(Checked { compiled: true, problems: with_running(yours(c.problems, dir), yours(r.problems, dir)), results, output: Some(tail(&output, 8000)) })
    }

    /// A whole program: each input, and what it should print
    async fn check_program(&self, ex: &Exercise, dir: &Path, step: usize) -> Result<Checked, String> {
        let (work, file, b) = (work_dir(dir)?, dir.join(&ex.file), &self.builder);
        let (out, title, rust) = (exe(work.join("program")), format!("exercise: {}", ex.title), ex.lang == "rust");
        let mut san = vec![];
        let (ok, mut problems) = if rust {
            let args = ["--edition", &b.edition(), "--color=never", "-g", "-o", &text(&out), &text(&file)].map(String::from).to_vec();
            let r = b.tool(Stream::new("rustc", args, dir).title(title).source("rustc")).await;
            (r.code == 0, r.problems)
        } else {
            let tc = b.toolchain(ex.lang == "c", None, None);
            san = checked_flags(&tc.cc)?;
            let flags = [["-Wall", "-Wextra"].map(String::from).to_vec(), san.clone()].concat();
            let c = b.compile(Compile { files: &[file], dir, tc, flags, more: &[], out: out.clone(), title, quiet: false }).await?;
            (c.ok, c.problems)
        };
        if !ok {
            return Ok(not_compiled(problems, &[step]));
        }
        let mut fails = vec![];
        for case in ex.steps[step].cases.iter().flatten() {
            let run = Stream::new(&text(&out), vec![], dir).input(case.input.clone()).quiet().limit(5000.0);
            let r = b.tool(if rust { run.env("RUST_BACKTRACE", "0") } else { with_run_env(run, &san) }).await;
            problems.extend(r.problems.into_iter().map(Problem::while_running));
            let output = r.output.unwrap_or_default();
            let printed: String = output.lines().filter(|l| !l.starts_with("[stopped after")).collect::<Vec<_>>().join("\n");
            let check = format!("with input {}", json!(case.input));
            if r.code != 0 {
                let known = ["ERROR: AddressSanitizer", "runtime error", "panicked at"].iter().any(|k| output.contains(k));
                let why = if known { format!(" ({})", harness::why_it_crashed(&output)) } else { String::new() };
                fails.push(Fail::new(check, format!("the program stopped with exit code {}{why}", r.code)));
            } else if !same(&printed, &case.expected) {
                fails.push(Fail::new(check, format!("printed {}, expected {}", json!(super::first_chars(&output, 200)), json!(case.expected))));
            }
        }
        Ok(Checked { compiled: true, problems, results: vec![StepResult { step, passed: fails.is_empty(), fails }], output: None })
    }

    // ---- questions, flags, starting again -----------------------------------

    fn reflect(&self, p: &Value) -> Result<Value, String> {
        let at = p["step"].as_u64().unwrap_or(u64::MAX) as usize;
        let (ex, step) = find(p).ok().and_then(|ex| Some((ex, ex.steps.get(at).filter(|s| s.kind == "reflect")?))).ok_or("Not a question step")?;
        let text = p["text"].as_str().unwrap_or_default().trim();
        if text.chars().count() < 15 {
            return Err("Write a sentence or two first: it's for you, nobody marks it".into());
        }
        let ((), progress) = self.did(ex, |all| {
            all.of(ex).reflections.insert(at.to_string(), text.into());
            if all.of(ex).step == at {
                all.advance(ex, at + 1);
            }
        })?;
        Ok(json!({ "answer": step.answer, "progress": progress }))
    }

    /// The flags are kept as SHA-256s, so they aren't there to be read
    fn flag(&self, p: &Value) -> Result<Value, String> {
        let ex = find(p).ok().filter(|e| e.kind == "ctf").ok_or("Not a capture-the-flag exercise")?;
        let hash: String = Sha256::digest(p["flag"].as_str().unwrap_or_default().trim()).iter().map(|b| format!("{b:02x}")).collect();
        let ok = hash == ex.flag_hash;
        let ((), progress) = self.did(ex, |all| {
            all.of(ex).attempts += 1;
            all.today().checks += 1;
            if ok && !all.of(ex).done {
                all.advance(ex, ex.steps.len());
                all.today().passed_checks += 1;
            }
        })?;
        Ok(json!({ "ok": ok, "progress": progress }))
    }

    fn reset(&self, ex: &Exercise) -> Result<Value, String> {
        let file = self.dir(ex).join(&ex.file);
        let mut backup = None;
        if ex.kind != "ctf" && file.exists() {
            let to = PathBuf::from(format!("{}.{}.bak", text(&file), now()));
            fs::rename(&file, &to).map_err(failed("rename", &file))?;
            write(&file, &ex.starter)?;
            backup = Some(to);
        }
        self.did(ex, |p| *p.of(ex) = Reached::default())?;
        Ok(json!({ "backup": backup }))
    }

    // ---- the progress map, and today's exercise -----------------------------

    fn summary(&self) -> Value {
        let p: Progress = load(&data("exercises", "progress.json"));
        let (mut topics, mut totals): (Vec<Value>, _) = (vec![], (0, 0));
        for ex in EXERCISES.iter() {
            let r = p.exercises.get(&ex.id).cloned().unwrap_or_default();
            let i = topics.iter().position(|t| t["track"] == ex.track && t["topic"] == ex.topic).unwrap_or_else(|| {
                topics.push(json!({ "track": ex.track, "topic": ex.topic, "exercises": [], "done": 0, "started": 0 }));
                topics.len() - 1
            });
            let (done, started) = (r.done as u32, r.started() as u32);
            totals = (totals.0 + done, totals.1 + started);
            let t = &mut topics[i];
            t["done"] = json!(t["done"].as_u64().unwrap_or(0) as u32 + done);
            t["started"] = json!(t["started"].as_u64().unwrap_or(0) as u32 + started);
            if let Some(list) = t["exercises"].as_array_mut() {
                list.push(json!({ "id": ex.id, "title": ex.title, "step": r.step, "steps": ex.steps.len(), "done": r.done }));
            }
        }
        json!({ "topics": topics, "days": p.days, "totals": { "done": totals.0, "started": totals.1, "all": EXERCISES.len() } })
    }

    /// One a day, the same all day: one you started and left; or one you
    /// finished a while ago, again from memory (what you redo after a gap is
    /// what sticks); or a new one in your language. Never a streak: a missed
    /// day is fine.
    fn today(&self) -> Result<Value, String> {
        let lang = self.builder.config.text("/language");
        self.change(|p| {
            let title = |id: &str| EXERCISES.iter().find(|e| e.id == id).map(|e| &e.title);
            if let Some(t) = p.today.as_ref().filter(|t| t.date == date())
                && let Some(title) = title(&t.id)
            {
                let done = p.exercises.get(&t.id).is_some_and(|r| r.done && r.updated.unwrap_or(0) >= t.picked);
                return json!({ "date": t.date, "id": t.id, "reason": t.reason, "redo": t.redo, "picked": t.picked, "done": done, "title": title });
            }
            let (ex, reason, redo) = pick(p, if lang.is_empty() { "cpp" } else { &lang });
            let t = Today { date: date(), id: ex.id.clone(), reason, redo, picked: now() };
            let mut answer = json!(t);
            p.today = Some(t);
            answer["done"] = false.into();
            answer["title"] = ex.title.clone().into();
            answer
        })
    }
}

fn pick(p: &Progress, lang: &str) -> (&'static Exercise, String, bool) {
    let nothing = Reached::default();
    let of = |e: &Exercise| p.exercises.get(&e.id).unwrap_or(&nothing);
    let updated = |e: &Exercise| of(e).updated.unwrap_or(0);
    let days = |e: &Exercise| (now() - updated(e)) as f64 / 86_400_000.0;
    let all = || EXERCISES.iter().filter(|e| e.kind != "ctf");
    if let Some(e) = all().filter(|e| of(e).started()).min_by_key(|e| std::cmp::Reverse(updated(e))) {
        return (e, format!("You started this one {} day(s) ago: finish it.", days(e).round().max(0.0)), false);
    }
    if let Some(e) = all().filter(|e| of(e).done && days(e) >= 7.0).min_by_key(|e| updated(e)) {
        let when = days(e).round();
        return (e, format!("You finished this {when} days ago. Do it again from memory: what you redo after a gap is what sticks. (Your old file is kept as a backup.)"), true);
    }
    let new = || all().filter(|e| !of(e).done);
    if let Some(e) = new().find(|e| e.lang == lang).or_else(|| new().next()) {
        let named = match lang {
            "c" => " in C",
            "rust" => " in Rust",
            _ => " in C++",
        };
        return (e, format!("Next up{}: something new.", if e.lang == lang { named } else { "" }), false);
    }
    let any = getrandom::u32().unwrap_or(0) as usize % all().count();
    (all().nth(any).expect("it's less than how many there are"), "You've done them all. Pick this one up again from memory.".into(), true)
}

/// Where the test programs are built
fn work_dir(dir: &Path) -> Result<PathBuf, String> {
    let work = dir.join(".check");
    fs::create_dir_all(&work).map_err(failed("mkdir", &work))?;
    Ok(work)
}

pub(super) fn checked_flags(cc: &str) -> Result<Vec<String>, String> {
    let flags = ["-g", "-O0", "-fsanitize=address,undefined", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer"];
    sanitizer_flags(flags.map(String::from).to_vec(), cc)
}

/// What the sanitizers should do about what they find
pub(super) fn sanitizer_env(flags: &[String]) -> Vec<(&'static str, &'static str)> {
    [("ASAN_OPTIONS", "detect_leaks=1:abort_on_error=0"), ("UBSAN_OPTIONS", "print_stacktrace=1:halt_on_error=1")].into_iter().chain(run_env(flags)).collect()
}
fn with_run_env(run: Stream, flags: &[String]) -> Stream {
    sanitizer_env(flags).into_iter().fold(run, |run, (k, v)| run.env(k, v))
}

/// Without the ones in the test program, which is ours
fn yours(problems: Vec<Problem>, dir: &Path) -> Vec<Problem> {
    let in_yours = |p: &Problem| p.file.is_empty() || Path::new(&p.file).strip_prefix(dir).is_ok_and(|f| !f.starts_with(".check"));
    problems.into_iter().filter(in_yours).collect()
}
fn with_running(mut building: Vec<Problem>, running: Vec<Problem>) -> Vec<Problem> {
    building.extend(running.into_iter().map(Problem::while_running));
    building
}
fn not_compiled(problems: Vec<Problem>, steps: &[usize]) -> Checked {
    Checked { compiled: false, problems, results: steps.iter().map(|s| StepResult { step: *s, passed: false, fails: vec![] }).collect(), output: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_all_well_formed() {
        assert!(EXERCISES.len() >= 55);
        for ex in EXERCISES.iter() {
            assert!(!ex.steps.is_empty(), "{}", ex.id);
            for s in &ex.steps {
                let has = match s.kind.as_str() {
                    "tests" => !s.test.is_empty() || s.cases.is_some(),
                    "reflect" => !s.answer.is_empty(),
                    _ => ex.flag_hash.len() == 64,
                };
                assert!(has, "{}: {}", ex.id, s.title);
            }
            // what the window gets doesn't give anything away
            let shown = json!(ex);
            assert!(["solution", "solutions", "source", "flagHash"].iter().all(|k| shown.get(k).is_none()), "{}", ex.id);
            assert!(shown["steps"].as_array().unwrap().iter().all(|s| s.get("answer").is_none() && s.get("test").is_none()), "{}", ex.id);
        }
    }

    #[test]
    fn picks_what_you_left_then_what_you_forgot_then_something_new() {
        let mut p = Progress::default();
        let day = 86_400_000;
        assert_eq!(pick(&p, "rust").0.lang, "rust");
        let reached = |step, done, days: i64| Reached { step, done, attempts: 1, updated: Some(now() - days * day), ..Default::default() };
        p.exercises.insert("c-memory".into(), reached(4, true, 3));
        assert!(pick(&p, "c").1.starts_with("Next up in C"));
        p.exercises.insert("c-memory".into(), reached(4, true, 9));
        assert_eq!((pick(&p, "c").0.id.as_str(), pick(&p, "c").2), ("c-memory", true));
        p.exercises.insert("rs-closures".into(), reached(1, false, 2));
        assert_eq!(pick(&p, "c").1, "You started this one 2 day(s) ago: finish it.");
    }
}
