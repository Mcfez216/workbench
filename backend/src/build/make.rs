//! Makefile projects: many C projects, and most course work, use plain make.
//!
//! make doesn't say which program it made, so: the programs in the project's
//! folder, bin/, build/ and out/. With more than one, the window asks once.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;
use serde_json::{Value, json};

use super::{Builder, OrAnswer, Params, Ready, joined, or_answer, q, single, told};
use crate::paths::{home, text};
use crate::run::Stream;
use crate::system::{self, install_hint, which};

pub fn makefile(dir: &Path) -> Option<PathBuf> {
    ["GNUmakefile", "makefile", "Makefile"].iter().map(|n| dir.join(n)).find(|f| f.exists())
}

/// The nearest folder with a Makefile, looking no further up than your home
pub fn root(start: &Path) -> Option<PathBuf> {
    let (dir, home) = (if start.is_dir() { start } else { start.parent()? }, home());
    for d in dir.ancestors() {
        if makefile(d).is_some() {
            return Some(d.into());
        }
        if d == home {
            break;
        }
    }
    None
}

/// OpenBSD's own make is another kind: GNU's is gmake there
fn command() -> Result<&'static str, String> {
    let candidates: &[&str] = match () {
        () if system::NAME.ends_with("bsd") => &["gmake", "make"],
        () if system::windows() => &["make", "mingw32-make"],
        () => &["make"],
    };
    candidates.iter().find(|c| which(c).is_some()).copied().ok_or_else(|| format!("make isn't installed ({})", install_hint("make")))
}

/// `test` or `check`, if the Makefile has one
fn test_target(root: &Path) -> Option<String> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^([A-Za-z0-9_][A-Za-z0-9_./-]*)\s*:(?:[^=]|$)").unwrap());
    let text = fs::read(makefile(root)?).ok()?;
    TARGET.captures_iter(&String::from_utf8_lossy(&text)).map(|m| m[1].to_string()).find(|t| t == "test" || t == "check")
}

pub struct Program {
    /// Inside the project
    pub name: String,
    pub path: PathBuf,
    changed: SystemTime,
}
impl Program {
    /// Its folder inside the project
    pub fn folder(&self) -> String {
        let dir = Path::new(&self.name).parent().map(text).unwrap_or_default();
        if dir.is_empty() { ".".into() } else { dir }
    }
}

/// The newest first
pub fn programs(root: &Path) -> Vec<Program> {
    let mut found = vec![];
    for dir in ["", "bin", "build", "out"].map(|d| if d.is_empty() { root.into() } else { root.join(d) }) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            let path = e.path();
            if is_program(&path) && let Ok(changed) = e.metadata().and_then(|m| m.modified()) {
                found.push(Program { name: text(path.strip_prefix(root).unwrap_or(&path)), path, changed });
            }
        }
    }
    found.sort_by_key(|p| std::cmp::Reverse(p.changed));
    found
}

/// By what's in it: a script or an object file isn't one
fn is_program(p: &Path) -> bool {
    let ending = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if system::windows() && ending != "exe" || ["sh", "py", "pl", "o", "a", "so", "d"].contains(&ending.as_str()) {
        return false;
    }
    #[cfg(unix)]
    if !fs::metadata(p).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0) {
        return false;
    }
    let mut head = [0; 4];
    fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && (head == *b"\x7fELF" || head.starts_with(b"MZ") || head == [0xcf, 0xfa, 0xed, 0xfe])
}

/// make test, shown in the Tests sidebar as one test
pub fn tests(root: &Path) -> Value {
    let one = |t: String| json!({ "index": 1, "name": format!("make {t}"), "target": null, "notBuilt": false });
    json!({ "root": root, "configured": true, "kind": "make", "tests": test_target(root).map(one).into_iter().collect::<Vec<_>>() })
}

impl Builder {
    pub(super) async fn make(&self, root: &Path, target: Option<&str>) -> Result<Value, String> {
        let make = command()?;
        let mut args = vec!["-j".into(), self.jobs()];
        args.extend(target.map(String::from));
        let title = target.map_or(make.into(), |t| format!("{make} {t}"));
        let r = self.tool(Stream::new(make, args, root).title(title)).await;
        Ok(joined([json!({ "kind": "make", "root": root, "target": target }), told(&r)]))
    }

    /// Build, and find the program to run: the one you picked, or the only one.
    /// (it, the build's answer)
    async fn make_program(&self, root: &Path, target: Option<&str>) -> OrAnswer<(Program, Value)> {
        let built = self.make(root, None).await?;
        if built["code"] != 0 {
            return Ok(Err(joined([json!({ "ok": false }), built])));
        }
        let mut all = programs(root);
        let picked = all.iter().position(|p| Some(p.name.as_str()) == target).or((all.len() == 1).then_some(0));
        Ok(match picked {
            Some(i) => Ok((all.swap_remove(i), built)),
            None if all.is_empty() => {
                let message = "make finished, but there's no program in the project folder, bin/ or build/ to run";
                Err(json!({ "ok": false, "code": 1, "problems": [{ "file": makefile(root), "line": 1, "col": 1, "severity": "error", "message": message, "source": "make" }] }))
            }
            None => {
                let choices: Vec<_> = all.iter().map(|p| json!({ "name": p.name, "kind": "program", "dirRel": p.folder() })).collect();
                Err(json!({ "ok": false, "needTarget": true, "root": root, "choices": choices }))
            }
        })
    }

    pub(super) async fn make_run(&self, root: &Path, p: &Params) -> Result<Value, String> {
        if let Some(tool) = p.tool.as_deref().filter(|t| !t.is_empty()) {
            let tool = if tool == "tsan" { "ThreadSanitizer" } else { "Valgrind" };
            return Err(format!("In a Makefile project, {tool} needs the Makefile's flags changed: run a single file or the sandbox with it instead"));
        }
        let (program, built) = or_answer!(self.make_program(root, p.target.as_deref()).await?);
        let command = format!("{} {}", q(&program.path), p.args());
        let terminal = self.run_program(root, command.trim(), format!("run: {}", program.name), HashMap::new(), &["-fsanitize=address".into()]).await?;
        Ok(joined([json!({ "ok": true }), built, json!({ "target": program.name, "terminal": terminal })]))
    }

    pub(super) async fn make_ready(&self, root: &Path, p: &Params) -> OrAnswer<Ready> {
        let lang = if p.file.as_deref().is_some_and(single::is_c) { "c" } else { "cpp" };
        Ok(self.make_program(root, p.target.as_deref()).await?.map(|(program, build)| Ready {
            exe: program.path,
            cwd: root.into(),
            gdb: system::gdb(),
            main_break: "main".into(),
            target: program.name,
            lang,
            build,
        }))
    }

    pub(super) async fn make_test(&self, root: &Path) -> Result<Value, String> {
        let t = test_target(root).ok_or("This Makefile has no test (or check) target: add one, and F7 runs it")?;
        self.windows.event("ctest.start", json!({ "root": root, "indexes": null }));
        let r = self.make(root, Some(&t)).await?;
        let ok = r["code"] == 0;
        let detail = if ok { "passed".into() } else { format!("exit {}", r["code"]) };
        let result = json!({ "index": 1, "name": format!("make {t}"), "status": if ok { "passed" } else { "failed" }, "detail": detail, "seconds": 0 });
        let summary = json!({ "percent": if ok { 100 } else { 0 }, "failed": if ok { 0 } else { 1 }, "total": 1 });
        self.windows.event("ctest.result", joined([json!({ "root": root }), result.clone()]));
        self.windows.event("ctest.done", json!({ "root": root, "ok": ok, "summary": summary }));
        Ok(joined([json!({ "ok": ok }), r, json!({ "results": [result], "summary": summary })]))
    }

    /// How many things to compile at once
    pub(super) fn jobs(&self) -> String {
        self.config.get()["build"]["jobs"].as_f64().filter(|j| *j >= 1.0).map_or(4, |j| j as u32).to_string()
    }
}
