//! The judge, for Phase 5 and Codeforces or LeetCode practice: compile a
//! solution once with -O2 (what judges use), give it each sample input, time
//! it, and compare what it prints.
//!
//! AC accepted, WA wrong answer, TLE over the time limit, OLE printed too
//! much, RE crashed; RAN when there's no answer to compare with.
//!
//! A file's samples are kept in the data folder, not next to your code.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Learn, first_chars, load, path, same, save, sha1, signal_name};
use crate::build::single::Compile;
use crate::build::{exe, write};
use crate::files::failed;
use crate::paths::{data_dir, expand, name, text};
use crate::run::{Capture, Captured, Stream};

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Case {
    input: String,
    expected: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Cases {
    file: String,
    cases: Vec<Case>,
    #[serde(skip_serializing_if = "Option::is_none")]
    time_limit_ms: Option<f64>,
}

fn cases_file(file: &Path) -> PathBuf {
    data_dir().join("cp-cases").join(format!("{}-{}.json", name(file), sha1(&text(file))))
}

impl Learn {
    pub(super) async fn judge(&self, method: &str, p: &Value) -> Result<Value, String> {
        let file = || path(p, "file").ok_or("Which file?");
        match method {
            "cp.cases" => {
                let file = file()?;
                let c = self.cases(&file);
                Ok(json!({ "file": file, "cases": c.cases, "timeLimitMs": c.time_limit_ms }))
            }
            "cp.saveCases" => self.save_cases(&file()?, p).map(|_| true.into()),
            "cp.judge" => self.verdicts(p).await,
            "cp.newProblem" => self.new_problem(p),
            _ => Err(format!("Unknown method {method}")),
        }
    }

    fn usual_limit(&self) -> f64 {
        self.builder.config.get()["judge"]["timeLimitMs"].as_f64().filter(|t| *t > 0.0).unwrap_or(2000.0)
    }

    fn cases(&self, file: &Path) -> Cases {
        let at = cases_file(file);
        let mut c: Cases = load(&at);
        if !at.exists() {
            c.cases.push(Case::default());
        }
        c.time_limit_ms = c.time_limit_ms.or(Some(self.usual_limit()));
        c
    }

    fn save_cases(&self, file: &Path, p: &Value) -> Result<Vec<Case>, String> {
        let text_of = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let all = p["cases"].as_array().into_iter().flatten().take(100);
        let cases: Vec<Case> = all.map(|c| Case { input: text_of(&c["input"]), expected: text_of(&c["expected"]) }).collect();
        save(&cases_file(file), &Cases { file: text(file), cases: cases.clone(), time_limit_ms: limit(p) })?;
        Ok(cases)
    }

    async fn verdicts(&self, p: &Value) -> Result<Value, String> {
        let known = |f: &PathBuf| f.extension().is_some_and(|e| ["cpp", "cc", "cxx", "c", "rs"].iter().any(|k| e == *k));
        let file = path(p, "file").filter(known).ok_or("Open the .c, .cpp or .rs file you want to judge")?;
        let cases = if p["cases"].is_array() { self.save_cases(&file, p)? } else { self.cases(&file).cases };
        let limit = limit(p).unwrap_or_else(|| self.usual_limit()).clamp(100.0, 60_000.0);

        let bin = data_dir().join("cp-bin");
        fs::create_dir_all(&bin).map_err(failed("mkdir", &bin))?;
        let (out, dir) = (exe(bin.join(name(&file.with_extension("")))), file.parent().unwrap_or(&file));
        let b = &self.builder;
        let (ok, problems, note) = if file.extension().is_some_and(|e| e == "rs") {
            // -O: overflow isn't checked, as on the judges
            let args = ["--edition", &b.edition(), "--color=never", "-O", "-o", &text(&out), &text(&file)].map(String::from).to_vec();
            let r = b.tool(Stream::new("rustc", args, dir).title(format!("judge: rustc -O {}", name(&file))).source("rustc")).await;
            (r.code == 0, r.problems, String::new())
        } else {
            let set = b.config.get()["judge"]["flags"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect::<Vec<_>>();
            let flags = if set.is_empty() { vec!["-O2".into(), "-Wall".into()] } else { set };
            let tc = b.toolchain(file.extension().is_some_and(|e| e == "c"), None, None);
            let title = format!("judge: compile {}", name(&file));
            let s = b.compile(Compile { files: std::slice::from_ref(&file), dir, tc, flags, more: &[], out: out.clone(), title, quiet: false }).await?;
            (s.ok, s.problems, s.note)
        };
        if !ok {
            return Ok(json!({ "compiled": false, "problems": problems, "results": [] }));
        }

        let mut results = vec![];
        for case in &cases {
            let run = Capture::new(&text(&out), vec![], &bin).env("ASAN_OPTIONS", "detect_leaks=0").input(case.input.clone()).limit(limit).keep(4 << 20).stop_when_full();
            let r = b.runs.capture(run).await;
            let said = r.error.as_ref().unwrap_or(&r.err);
            results.push(json!({
                "verdict": verdict(&r, &case.expected), "ms": r.ms.round() as u64, "output": first_chars(&r.out, 64 * 1024),
                "stderr": first_chars(said, 8 * 1024), "code": r.code, "signal": r.signal.map(signal_name),
            }));
        }
        let mut answer = json!({ "compiled": true, "problems": problems, "results": results, "timeLimitMs": limit });
        if !note.is_empty() {
            answer["note"] = note.into();
        }
        Ok(answer)
    }

    /// A copy of the course's template.cpp (or .c, .rs) to start from
    fn new_problem(&self, p: &Value) -> Result<Value, String> {
        let given = p["name"].as_str().unwrap_or_default().trim();
        let ending = [(".cpp", "cpp"), (".c", "c"), (".rs", "rust")].into_iter().find(|(e, _)| given.ends_with(e));
        let (given, by_name) = ending.map_or((given, None), |(e, lang)| (&given[..given.len() - e.len()], Some(lang)));
        let set = self.builder.config.text("/language");
        let (ext, usual) = match p["lang"].as_str().filter(|l| !l.is_empty()).or(by_name).unwrap_or(&set) {
            "c" => ("c", include_str!("../../learn/new/problem.c")),
            "rust" => ("rs", include_str!("../../learn/new/problem.rs")),
            _ => ("cpp", include_str!("../../learn/new/problem.cpp")),
        };
        let mut safe = String::new();
        for c in given.chars() {
            let ok = c.is_ascii_alphanumeric() || "_.-".contains(c);
            if ok || !safe.ends_with('_') {
                safe.push(if ok { c } else { '_' });
            }
        }
        if safe.is_empty() {
            return Err("Give the problem a name, for example cf-1850A".into());
        }
        let cp = expand(&self.builder.config.text("/workspace")).join("cp");
        let file = cp.join("problems").join(format!("{safe}.{ext}"));
        if file.exists() {
            return Err(format!("{} already exists", text(&file)));
        }
        let template = format!("template.{ext}");
        let vaults = self.builder.config.vaults();
        let from = std::iter::once(cp.join(&template)).chain(vaults.iter().map(|v| v.path.join("_code").join("cp").join(&template))).find(|t| t.exists());
        let dir = cp.join("problems");
        fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
        let start = match &from {
            Some(f) => fs::read_to_string(f).map_err(failed("open", f))?,
            None => usual.into(),
        };
        write(&file, &start)?;
        Ok(json!({ "file": file, "from": from }))
    }
}

/// The time limit you typed: a number, perhaps as text
fn limit(p: &Value) -> Option<f64> {
    let t = &p["timeLimitMs"];
    t.as_f64().or_else(|| t.as_str()?.trim().parse().ok()).filter(|t| *t > 0.0)
}

fn verdict(r: &Captured, expected: &str) -> &'static str {
    match () {
        () if r.timed_out => "TLE",
        () if r.too_much => "OLE",
        () if r.code != Some(0) => "RE",
        () if expected.trim().is_empty() => "RAN",
        () if same(&r.out, expected) => "AC",
        () => "WA",
    }
}
