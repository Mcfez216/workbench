//! Rust: a .rs file on its own (rustc), or a Cargo project. The same keys as
//! for C and C++ do the same things.
//!
//! A debug build is Rust's own checking mode: every index and every overflow
//! is checked, and a mistake stops the program with a "panic" that names the
//! line. The Problems list picks those up like a sanitizer's report.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use regex::Regex;
use serde_json::{Value, json};

use super::cmake::label;
use super::single::Single;
use super::{Builder, OrAnswer, Params, Ready, Summary, asm, exe, is_rust, joined, need, now, or_answer, q, sandbox_dir, sandbox_file, told, write};
use crate::files::{by_name, by_number};
use crate::paths::{name, text, tidy};
use crate::roots;
use crate::run::{Capture, Stream, Streamed};
use crate::system::{self, which};

const EDITIONS: &[&str] = &["2018", "2021", "2024"];

/// What `cargo metadata` says
pub struct Metadata {
    target_dir: PathBuf,
    /// Every program the project makes
    programs: Vec<Program>,
}
#[derive(Clone)]
struct Program {
    name: String,
    src: PathBuf,
    /// Its package's folder
    dir: PathBuf,
}

/// Is this a Rust thing at all?
pub fn context(p: &Params) -> Value {
    let Some(start) = p.file.as_deref().or(p.dir.as_deref()) else { return Value::Null };
    let rust = p.file.as_deref().is_none_or(|f| is_rust(f) || f.ends_with("Cargo.toml"));
    match (roots::cargo(start), &p.file) {
        (Some(root), _) if rust => json!({ "kind": "cargo", "root": root }),
        (_, Some(file)) if is_rust(file) => json!({ "kind": "file", "file": file }),
        _ => Value::Null,
    }
}

pub fn tools() -> Value {
    ["rustc", "cargo", "rust-analyzer", "clippy-driver", "rustfmt", "rust-gdb"].iter().map(|n| (n.to_string(), Value::from(which(n).is_some()))).collect::<serde_json::Map<_, _>>().into()
}

fn gdb() -> String {
    // gdb with Rust's pretty printers
    if which("rust-gdb").is_some() { "rust-gdb".into() } else { system::gdb() }
}

fn quiet_panics() -> HashMap<String, String> {
    HashMap::from([("RUST_BACKTRACE".into(), "0".into())])
}

impl Builder {
    pub fn edition(&self) -> String {
        let set = &self.config.get()["build"]["rustEdition"];
        let set = set.as_str().map(String::from).unwrap_or_else(|| set.to_string());
        if EDITIONS.contains(&set.as_str()) { set } else { "2024".into() }
    }

    // ---- one file -----------------------------------------------------------

    pub(super) async fn rustc(&self, file: &Path) -> Result<Single, String> {
        need("rustc")?;
        let out = exe(file.with_extension(""));
        let args = ["--edition", &self.edition(), "--color=never", "-g", "-o", &text(&out), &text(file)].map(String::from).to_vec();
        let r = self.tool(Stream::new("rustc", args, file.parent().unwrap_or(file)).title(format!("rustc {}", name(file))).source("rustc")).await;
        Ok(Single { answer: joined([told(&r), json!({ "kind": "single", "lang": "rust", "exe": out })]), ok: r.code == 0, problems: r.problems, output: r.output.unwrap_or_default(), exe: out, flags: vec![], note: String::new() })
    }

    pub(super) async fn run_rust_file(&self, file: &Path, args: &str) -> Result<Value, String> {
        let s = self.rustc(file).await?;
        if !s.ok {
            return Ok(joined([json!({ "ok": false }), s.answer]));
        }
        let command = format!("./{} {args}", q(name(&s.exe)));
        let terminal = self.run_program(file.parent().unwrap_or(file), command.trim(), format!("run: {}", name(file)), quiet_panics(), &[]).await?;
        Ok(joined([json!({ "ok": true }), s.answer, json!({ "terminal": terminal, "target": name(&file.with_extension("")) })]))
    }

    pub(super) async fn rust_file_ready(&self, file: &Path) -> OrAnswer<Ready> {
        let s = self.rustc(file).await?;
        if !s.ok {
            return Ok(Err(joined([json!({ "ok": false }), s.answer])));
        }
        Ok(Ok(ready(s.exe, file.parent().unwrap_or(file).into(), name(&file.with_extension("")), s.answer)))
    }

    // ---- Cargo --------------------------------------------------------------

    pub(super) fn cargo(&self, root: &Path, args: &[&str]) -> Result<Stream, String> {
        need("cargo")?;
        let title = format!("cargo {}", args.join(" "));
        let args = args.iter().copied().chain(["--color=never"]).map(String::from).collect();
        Ok(Stream::new("cargo", args, root).title(title).source("cargo"))
    }

    async fn metadata(&self, root: &Path) -> Option<Arc<Metadata>> {
        let changed = fs::metadata(root.join("Cargo.toml")).and_then(|m| m.modified()).ok()?;
        if let Some((_, known)) = self.crates.lock().unwrap().get(root).filter(|(when, _)| *when == changed) {
            return Some(known.clone());
        }
        let args = ["metadata", "--no-deps", "--format-version", "1", "--offline"].map(String::from).to_vec();
        let r = self.runs.capture(Capture::new("cargo", args, root).keep(32 << 20)).await;
        let m: Value = serde_json::from_str(&r.out).ok()?;
        let programs = m["packages"].as_array()?.iter().flat_map(|p| {
            let dir = p["manifest_path"].as_str().and_then(|m| Path::new(m).parent()).map(tidy).unwrap_or_default();
            let is_program = |t: &&Value| t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin"));
            p["targets"].as_array().into_iter().flatten().filter(is_program).filter_map(move |t| Some(Program { name: t["name"].as_str()?.into(), src: tidy(Path::new(t["src_path"].as_str()?)), dir: dir.clone() }))
        });
        let known = Arc::new(Metadata { target_dir: tidy(Path::new(m["target_directory"].as_str()?)), programs: programs.collect() });
        self.crates.lock().unwrap().insert(root.into(), (changed, known.clone()));
        Some(known)
    }

    /// The program to run: the one you picked, the one this file is, or its
    /// package's only one. (its name, where Cargo puts it)
    pub(super) async fn program(&self, root: &Path, p: &Params) -> OrAnswer<(String, PathBuf)> {
        let known = self.metadata(root).await;
        let all: &[Program] = known.as_ref().map_or(&[], |m| &m.programs);
        let found = p.target.clone().filter(|t| !t.is_empty()).or_else(|| {
            let is_it = p.file.as_deref().and_then(|f| all.iter().find(|x| x.src == f));
            let mine: Vec<_> = all.iter().filter(|x| p.file.as_deref().is_none_or(|f| f.starts_with(&x.dir))).collect();
            is_it.or(if let [only] = mine[..] { Some(only) } else { None }).map(|x| x.name.clone())
        });
        Ok(match (found, &known) {
            (Some(name), Some(m)) => {
                let program = exe(m.target_dir.join("debug").join(&name));
                Ok((name, program))
            }
            _ if all.is_empty() => Err(json!({ "ok": false, "root": root, "code": 1, "problems": [], "message": "This Cargo project has no program to run (it's a library: F7 runs its tests)" })),
            _ => {
                let choices: Vec<_> = all.iter().map(|x| json!({ "name": x.name, "kind": "program", "dirRel": within(root, &x.dir) })).collect();
                Err(json!({ "ok": false, "needTarget": true, "root": root, "choices": choices }))
            }
        })
    }

    pub(super) async fn cargo_build(&self, root: &Path, program: Option<&str>) -> Result<Value, String> {
        let mut args = vec!["build"];
        args.extend(program.iter().flat_map(|p| ["--bin", p]));
        let r = self.tool(self.cargo(root, &args)?).await;
        Ok(joined([json!({ "kind": "cargo", "root": root, "target": program }), told(&r)]))
    }

    pub(super) async fn cargo_run(&self, root: &Path, p: &Params) -> Result<Value, String> {
        let (target, program) = or_answer!(self.program(root, p).await?);
        let built = self.cargo_build(root, Some(&target)).await?;
        if built["code"] != 0 {
            return Ok(joined([json!({ "ok": false }), built]));
        }
        let command = format!("{} {}", q(&program), p.args());
        let terminal = self.run_program(root, command.trim(), format!("run: {target}"), quiet_panics(), &[]).await?;
        Ok(joined([json!({ "ok": true }), built, json!({ "target": target, "terminal": terminal })]))
    }

    pub(super) async fn cargo_ready(&self, root: &Path, p: &Params) -> OrAnswer<Ready> {
        let (target, program) = match self.program(root, p).await? {
            Ok(found) => found,
            Err(answer) => return Ok(Err(answer)),
        };
        let built = self.cargo_build(root, Some(&target)).await?;
        if built["code"] != 0 {
            return Ok(Err(joined([json!({ "ok": false }), built])));
        }
        Ok(Ok(ready(program, root.into(), target, built)))
    }

    pub(super) async fn cargo_targets(&self, root: &Path) -> Result<Value, String> {
        let known = self.metadata(root).await;
        let one = |x: &Program| json!({ "name": x.name, "type": "executable", "kind": "program", "dirRel": within(root, &x.dir), "sources": [x.src] });
        Ok(json!({ "root": root, "configured": true, "cargo": true, "targets": known.iter().flat_map(|m| &m.programs).map(one).collect::<Vec<_>>() }))
    }

    // ---- tests --------------------------------------------------------------

    pub(super) async fn cargo_tests(&self, root: &Path) -> Result<Value, String> {
        let built = self.tool(self.cargo(root, &["test", "--no-run", "--quiet"])?.quiet()).await;
        if built.code != 0 {
            return Ok(json!({ "root": root, "configured": true, "tests": [], "problems": built.problems, "error": "It doesn't build yet: F9 shows why" }));
        }
        let listed = self.tool(self.cargo(root, &["test", "--quiet", "--", "--list", "--format", "terse"])?.quiet()).await;
        let mut names: Vec<String> = vec![];
        for line in listed.output.unwrap_or_default().lines() {
            if let Some(n) = line.strip_suffix(": test").filter(|n| !n.contains(' ') && !names.iter().any(|x| x == n)) {
                names.push(n.into());
            }
        }
        let tests: Vec<_> = names.iter().enumerate().map(|(i, n)| json!({ "index": i + 1, "name": n, "target": null, "notBuilt": false })).collect();
        Ok(json!({ "root": root, "configured": true, "tests": tests, "kind": "cargo" }))
    }

    pub(super) async fn cargo_test(&self, root: &Path, picked: Option<Vec<u64>>) -> Result<Value, String> {
        static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^test (\S+) \.\.\. (ok|FAILED|ignored)").unwrap());
        let listed = self.cargo_tests(root).await?;
        let known: Vec<&str> = listed["tests"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
        let mut args = vec!["test"];
        if let Some(picked) = &picked {
            let names: Vec<&str> = picked.iter().filter_map(|i| known.get((*i as usize).checked_sub(1)?).copied()).collect();
            match names[..] {
                [one] => args.extend([one, "--", "--exact"]),
                _ => args.extend(["--"].into_iter().chain(names).chain(["--exact"])),
            }
        }
        self.windows.event("ctest.start", json!({ "root": root, "indexes": picked }));
        let (started, results) = (Instant::now(), Mutex::new(vec![]));
        let heard = |lines: &[String]| {
            for m in lines.iter().filter_map(|l| LINE.captures(l)) {
                let status = match &m[2] {
                    "ok" => "passed",
                    "ignored" => "notrun",
                    _ => "failed",
                };
                let mut results = results.lock().unwrap();
                let index = known.iter().position(|n| *n == &m[1]).unwrap_or(results.len()) + 1;
                let r = json!({ "index": index, "name": m[1], "status": status, "detail": m[2], "seconds": started.elapsed().as_secs_f64() });
                self.windows.event("ctest.result", joined([json!({ "root": root }), r.clone()]));
                results.push(r);
            }
        };
        let r = self.runs.stream(self.cargo(root, &args)?.title("cargo test").lines(), &self.windows, heard).await;
        let results = results.into_inner().unwrap();
        let (total, failed) = (results.len(), results.iter().filter(|r| r["status"] == "failed").count());
        let summary = (total > 0).then(|| json!({ "percent": (100.0 * (total - failed) as f64 / total as f64).round() as u32, "failed": failed, "total": total }));
        self.windows.event("ctest.done", json!({ "root": root, "ok": r.code == 0, "summary": summary, "count": total }));
        Ok(joined([json!({ "ok": r.code == 0, "root": root }), told(&r), json!({ "results": results, "summary": summary })]))
    }

    /// Your half of a project of the course, against its tests
    pub(super) async fn cargo_project_run(&self, root: &Path, p: &Params) -> Result<Value, String> {
        let list = projects(root);
        let project = list["projects"].as_array().into_iter().flatten().find(|x| x["id"] == p.id.as_str()).ok_or(format!("No project {}", p.id))?;
        let (home, label, test) = (project["home"].as_str().unwrap_or_default(), project["label"].as_str().unwrap_or_default(), p.test_name.as_deref().filter(|t| !t.is_empty()));
        let mut args = vec!["test", "-p", &p.id];
        args.extend(test.iter().flat_map(|t| ["--", t, "--exact"]));
        let r: Streamed = self.tool(self.cargo(Path::new(home), &args)?.title(format!("{label}: {}", test.unwrap_or("tests"))).limit(120_000.0)).await;
        let summary = libtest_summary(r.output.as_deref().unwrap_or_default());
        // it didn't even get to the tests: it doesn't compile
        if summary.is_none() && r.code != 0 {
            return Ok(json!({ "ok": false, "built": false, "id": p.id, "code": r.code, "problems": r.problems, "summary": null }));
        }
        Ok(json!({ "ok": r.code == 0, "built": true, "id": p.id, "code": r.code, "problems": r.problems, "summary": summary, "testName": test, "at": now() }))
    }

    // ---- clippy, rustfmt, explain -------------------------------------------

    pub(super) async fn clippy(&self, file: &Path) -> Result<Value, String> {
        let r = if let Some(root) = roots::cargo(file) {
            self.tool(self.cargo(&root, &["clippy", "--all-targets"])?.title("clippy")).await
        } else {
            need("clippy-driver")?;
            let out = std::env::temp_dir().join(format!("mhde-clippy-{}", std::process::id()));
            let args = ["--edition", &self.edition(), "--color=never", "--emit=metadata", "-o", &text(&out), &text(file)].map(String::from).to_vec();
            let r = self.tool(Stream::new("clippy-driver", args, file.parent().unwrap_or(file)).title(format!("clippy {}", name(file))).source("clippy")).await;
            let _ = fs::remove_file(&out);
            r
        };
        Ok(joined([told(&r), json!({ "source": "clippy" })]))
    }

    pub(super) async fn rustfmt(&self, source: &str) -> Result<String, String> {
        need("rustfmt")?;
        let args = ["--edition", &self.edition(), "--emit", "stdout", "--quiet"].map(String::from).to_vec();
        let r = self.runs.capture(Capture::new("rustfmt", args, Path::new(".")).input(source.into())).await;
        if r.code == Some(0) {
            return Ok(r.out);
        }
        let why = r.err.trim().lines().take(6).collect::<Vec<_>>().join("\n");
        Err(if why.is_empty() { "rustfmt couldn't format it".into() } else { why })
    }

    /// rustc's own long explanation of an error (E0382), as Markdown
    pub(super) async fn explain(&self, code: &Value) -> Result<Value, String> {
        let code = code.as_str().filter(|c| c.len() == 5 && c.starts_with('E') && c[1..].bytes().all(|b| b.is_ascii_digit())).ok_or("Not a Rust error code")?;
        need("rustc")?;
        let r = self.runs.capture(Capture::new("rustc", vec!["--explain".into(), code.into()], Path::new("."))).await;
        if r.code != Some(0) {
            return Err(format!("rustc doesn't know {code}"));
        }
        Ok(json!({ "code": code, "text": r.out }))
    }

    // ---- the sandbox --------------------------------------------------------

    fn sandbox_edition(&self, p: &Params) -> String {
        p.std.clone().filter(|s| EDITIONS.contains(&s.as_str())).unwrap_or_else(|| self.edition())
    }

    pub(super) async fn rust_sandbox_run(&self, p: &Params) -> Result<Value, String> {
        need("rustc")?;
        if p.tool.as_deref() == Some("valgrind") {
            return Err("Valgrind is for C and C++. Rust checks memory while it compiles, and a debug build checks every index and overflow while it runs.".into());
        }
        let (dir, file, edition) = (sandbox_dir()?, sandbox_file("rust")?, self.sandbox_edition(p));
        write(&file, &p.source)?;
        let program = exe(dir.join("scratch-rs"));
        let args = ["--edition", &edition, "--color=never", "-g", "-o", &text(&program), &text(&file)].map(String::from).to_vec();
        let r = self.tool(Stream::new("rustc", args, &dir).title(format!("sandbox: rustc --edition {edition}")).source("rustc")).await;
        let answer = joined([told(&r), json!({ "ok": r.code == 0, "file": file, "lang": "rust" })]);
        if r.code != 0 {
            return Ok(answer);
        }
        let terminal = self.run_program(&dir, &format!("./{}", name(&program)), "sandbox: scratch.rs".into(), quiet_panics(), &[]).await?;
        Ok(joined([answer, json!({ "terminal": terminal })]))
    }

    pub(super) async fn rust_sandbox_asm(&self, p: &Params) -> Result<Value, String> {
        static HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"::h[0-9a-f]{16}\b|\[[0-9a-f]{8,16}\]").unwrap());
        need("rustc")?;
        let (dir, edition) = (sandbox_dir()?, self.sandbox_edition(p));
        let (file, out) = (dir.join("scratch-asm.rs"), dir.join("scratch-asm.s"));
        write(&file, &p.source)?;
        let level = p.opt.as_deref().and_then(|o| o.strip_prefix("-O")).filter(|o| ["0", "1", "2", "3", "s"].contains(o)).unwrap_or("1");
        let (level, emit) = (format!("opt-level={level}"), format!("asm={}", text(&out)));
        let args = ["--edition", &edition, "--color=never", "--crate-type", "bin", "-C", &level, "-g", "-C", "llvm-args=-x86-asm-syntax=intel", "--emit", &emit, &text(&file)].map(String::from).to_vec();
        let r = self.tool(Stream::new("rustc", args, &dir).title(format!("asm: rustc -C {level}")).quiet()).await;
        if r.code != 0 {
            return Ok(json!({ "ok": false, "problems": r.problems, "text": r.output, "lines": [] }));
        }
        let text = fs::read_to_string(&out).map_err(crate::files::failed("open", &out))?;
        let text = HASH.replace_all(&self.demangled(text).await, "").into_owned();
        // only your own functions, not what runs around main
        let (mut lines, mut mine) = (vec![], false);
        for mut l in asm::readable(&text, &name(&file)) {
            if l.label && !l.text.starts_with(".L") {
                mine = l.text.starts_with("scratch_asm::") || l.text.starts_with("<scratch_asm::");
                l.text = l.text.replace("scratch_asm::", "");
            }
            if mine {
                lines.push(l);
            }
        }
        Ok(json!({ "ok": true, "problems": r.problems, "lines": lines, "flags": format!("rustc --edition {edition} -C {level}") }))
    }
}

fn ready(exe: PathBuf, cwd: PathBuf, target: String, build: Value) -> Ready {
    // "main" alone is the runtime's, which comes first
    Ready { exe, cwd, gdb: gdb(), main_break: format!("{}::main", target.replace('-', "_")), target, lang: "rust", build }
}

/// The way from one folder to another: app, ../app, or . for the same one
fn within(root: &Path, dir: &Path) -> String {
    let same = root.components().zip(dir.components()).take_while(|(a, b)| a == b).count();
    let up = root.components().skip(same).map(|_| std::path::Component::ParentDir);
    let rel = text(&up.chain(dir.components().skip(same)).collect::<PathBuf>());
    if rel.is_empty() { ".".into() } else { rel }
}

/// `test result: ok. 3 passed; 0 failed`, added up over every test program
fn libtest_summary(output: &str) -> Option<Summary> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^test result: \w+\. ([0-9]+) passed; ([0-9]+) failed").unwrap());
    let number = |s: &str| s.parse::<u64>().unwrap_or(0);
    let add = |sum: Option<Summary>, (p, f): (u64, u64)| {
        let s = sum.unwrap_or(Summary { total: 0, passed: 0, failed: 0 });
        Some(Summary { total: s.total + p + f, passed: s.passed + p, failed: s.failed + f })
    };
    LINE.captures_iter(output).map(|m| (number(&m[1]), number(&m[2]))).fold(None, add)
}

/// "tests::adds_two" is `fn adds_two` in some .rs file of the project
pub fn locate_test(root: &Path, test: &str) -> Value {
    fn look(dir: &Path, re: &Regex) -> Option<Value> {
        let mut all: Vec<_> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| name(p) != "target" && !name(p).starts_with('.')).collect();
        all.sort();
        all.iter().find_map(|p| {
            if p.is_dir() {
                return look(p, re);
            }
            let text = fs::read_to_string(p).ok().filter(|_| is_rust(p))?;
            let line = text.lines().position(|l| re.is_match(l))?;
            Some(json!({ "file": p, "line": line + 1 }))
        })
    }
    let function: String = test.rsplit("::").next().unwrap_or_default().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    let re = Regex::new(&format!(r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+{function}\s*\(")).expect("only letters are put in it");
    look(root, &re).unwrap_or_default()
}

/// The Rust course's code is a Cargo workspace: projects/<id> is yours, with
/// todo!() where the work goes, and solutions/<id> is the finished one, run
/// against the same tests. Plain `cargo test` runs the solutions only.
pub fn projects(root: &Path) -> Value {
    let is_home = |d: &&Path| d.join("projects").exists() && fs::read_to_string(d.join("Cargo.toml")).is_ok_and(|t| t.lines().any(|l| l.trim() == "[workspace]"));
    let Some(home) = root.ancestors().take(4).find(is_home) else { return json!({ "root": root, "configured": true, "projects": [] }) };
    let sources = |dir: PathBuf| {
        let mut files: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_rust(p)).collect();
        files.sort_by(|a, b| (name(b) == "lib.rs").cmp(&(name(a) == "lib.rs")).then_with(|| by_name(&name(a), &name(b))));
        files
    };
    let is_project = |id: &String| {
        let numbered = id.strip_prefix('r').and_then(|r| r.split_once('_')).is_some_and(|(n, rest)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty());
        numbered && home.join("projects").join(id).join("Cargo.toml").exists()
    };
    let mut ids: Vec<String> = fs::read_dir(home.join("projects")).into_iter().flatten().flatten().map(|e| name(&e.path())).filter(is_project).collect();
    ids.sort_by(|a, b| by_number(a, b));
    let one = |id: &String| {
        let mine = home.join("projects").join(id);
        json!({
            "id": id, "kind": "cargo", "home": home, "label": label(id, 'r'), "stub": id,
            "stubFiles": sources(mine.join("src")), "tests": sources(mine.join("tests")), "solutionFiles": sources(home.join("solutions").join(id).join("src")),
        })
    };
    json!({ "root": root, "home": home, "configured": true, "projects": ids.iter().map(one).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_results_are_added_up() {
        assert_eq!(libtest_summary("test result: ok. 3 passed; 0 failed; 0 ignored\nx\ntest result: FAILED. 1 passed; 2 failed;"), Some(Summary { total: 6, passed: 4, failed: 2 }));
        assert_eq!(libtest_summary("error[E0382]"), None);
    }
}
