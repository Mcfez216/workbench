//! Code coverage: which lines ran.
//!
//! - a file on its own is built with --coverage in a folder of its own, and
//!   run once with the input you give it
//! - a CMake project gets a second build folder, build-coverage/, so yours
//!   isn't touched; ctest runs the tests there: what they reach, and what not
//!
//! Then gcov counts. gcc's reads gcc's data; clang's is `llvm-cov gcov`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::{Learn, path, sha1};
use crate::build::exe;
use crate::files::{by_name, failed};
use crate::paths::{data_dir, name, text, tidy};
use crate::roots;
use crate::run::Stream;
use crate::system::which;

/// How often each line of each file ran
type Counts = BTreeMap<PathBuf, BTreeMap<u32, u64>>;

fn gcov(cc: &str) -> Result<(&'static str, &'static [&'static str]), String> {
    match () {
        () if !name(Path::new(cc)).contains("clang") => which("gcov").map(|_| ("gcov", &[][..])).ok_or("gcov isn't installed (it comes with gcc)".into()),
        () if which("llvm-cov").is_some() => Ok(("llvm-cov", &["gcov"])),
        () => Err("Coverage with clang needs llvm-cov (it comes with LLVM): install it, or choose gcc in Settings".into()),
    }
}

/// `  count:  line:text`, where line 0 says which file it is. ##### never ran,
/// and - isn't code. A header has counts from several places: they're added.
fn read_gcov(said: &str, dir: &Path, into: &mut Counts) {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([^:]+):\s*([0-9]+):(.*)$").unwrap());
    let mut file = None;
    for m in said.lines().filter_map(|l| LINE.captures(l)) {
        let (count, line) = (m[1].trim(), m[2].parse().unwrap_or(0));
        if line == 0 {
            if let Some(source) = m[3].strip_prefix("Source:") {
                let source = tidy(&dir.join(source.trim()));
                into.entry(source.clone()).or_default();
                file = Some(source);
            }
        } else if let Some(lines) = file.as_ref().and_then(|f| into.get_mut(f)).filter(|_| count != "-") {
            let digits: String = count.chars().take_while(char::is_ascii_digit).collect();
            *lines.entry(line).or_default() += digits.parse().unwrap_or(0);
        }
    }
}

fn percent(covered: usize, total: usize) -> Option<u32> {
    (total > 0).then(|| (100.0 * covered as f64 / total as f64).round() as u32)
}

/// The least covered first
fn summary(counts: &Counts, keep: impl Fn(&Path) -> bool) -> Value {
    let mut files: Vec<_> = counts.iter().filter(|(f, _)| keep(f)).map(|(f, lines)| (f, lines, lines.values().filter(|n| **n > 0).count())).collect();
    files.sort_by(|a, b| percent(a.2, a.1.len()).unwrap_or(100).cmp(&percent(b.2, b.1.len()).unwrap_or(100)).then_with(|| by_name(&text(a.0), &text(b.0))));
    let total = files.iter().map(|f| f.1.len()).sum();
    let covered = files.iter().map(|f| f.2).sum();
    let each: Vec<_> = files.iter().map(|(f, lines, n)| json!({ "file": f, "total": lines.len(), "covered": n, "percent": percent(*n, lines.len()).unwrap_or(100), "lines": lines })).collect();
    json!({ "files": each, "total": total, "covered": covered, "percent": percent(covered, total).unwrap_or(0) })
}

/// Every .gcda file: what running the program left behind
fn data_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if name(&p) != "_deps" {
                data_files(&p, found);
            }
        } else if p.extension().is_some_and(|e| e == "gcda") {
            found.push(p);
        }
    }
}

impl Learn {
    pub(super) async fn coverage(&self, p: &Value) -> Result<Value, String> {
        let file = path(p, "file");
        let result = match (path(p, "root").or_else(|| roots::cmake(file.as_deref()?)), file) {
            (Some(root), _) => self.project_coverage(&root).await?,
            (None, Some(file)) if file.extension().is_some_and(|e| ["c", "cc", "cpp", "cxx"].iter().any(|k| e.eq_ignore_ascii_case(k))) => {
                self.file_coverage(&file, p["input"].as_str().unwrap_or_default(), p["args"].as_str().unwrap_or_default()).await?
            }
            _ => return Err("Coverage works on a .c or .cpp file, or a CMake project".into()),
        };
        if result["ok"] == true {
            self.builder.windows.event("coverage.result", &result);
        }
        Ok(result)
    }

    async fn counts(&self, dir: &Path, (cmd, first): (&str, &[&str])) -> Counts {
        let (mut found, mut counts) = (vec![], Counts::new());
        data_files(dir, &mut found);
        found.sort();
        for f in found {
            let dir = f.parent().unwrap_or(dir);
            let args = first.iter().map(|a| a.to_string()).chain(["-t".into(), name(&f)]).collect();
            let r = self.builder.tool(Stream::new(cmd, args, dir).title(format!("gcov {}", name(&f))).quiet()).await;
            read_gcov(&r.output.unwrap_or_default(), dir, &mut counts);
        }
        counts
    }

    async fn file_coverage(&self, file: &Path, input: &str, args: &str) -> Result<Value, String> {
        let b = &self.builder;
        let tc = b.toolchain(file.extension().is_some_and(|e| e.eq_ignore_ascii_case("c")), None, None);
        let tool = gcov(&tc.cc)?;
        let work = data_dir().join("coverage").join(sha1(&text(file)));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).map_err(failed("mkdir", &work))?;
        let program = exe(work.join("prog"));
        let mut flags = [&format!("-std={}", tc.std), "-O0", "-g", "--coverage", "-o", &text(&program), &text(file)].map(String::from).to_vec();
        flags.extend((tc.lang == "c").then(|| "-lm".into()));
        let c = b.tool(Stream::new(&tc.cc, flags, &work).title(format!("coverage: {} --coverage {}", tc.cc, name(file)))).await;
        if c.code != 0 {
            return Ok(json!({ "ok": false, "code": c.code, "problems": c.problems }));
        }
        let args = args.split_whitespace().map(String::from).collect();
        let run = Stream::new(&text(&program), args, file.parent().unwrap_or(file)).input(input.into()).limit(20_000.0);
        let run = b.tool(run.title(format!("coverage: running {}", name(file)))).await;
        let mut result = summary(&self.counts(&work, tool).await, |f| f == file);
        for (k, v) in [("ok", json!(true)), ("kind", json!("file")), ("exitCode", json!(run.code)), ("problems", json!(run.problems))] {
            result[k] = v;
        }
        Ok(result)
    }

    async fn project_coverage(&self, root: &Path) -> Result<Value, String> {
        let b = &self.builder;
        let tool = gcov(&b.toolchain(false, None, None).cc)?;
        let dir = root.join("build-coverage");
        let flags = "--coverage -O0 -g";
        let mut args = vec!["-S".into(), text(root), "-B".into(), text(&dir), "-DCMAKE_BUILD_TYPE=Debug".into(), format!("-DCMAKE_C_FLAGS={flags}"), format!("-DCMAKE_CXX_FLAGS={flags}")];
        args.extend(["-DCMAKE_EXE_LINKER_FLAGS=--coverage", "-DCMAKE_SHARED_LINKER_FLAGS=--coverage"].map(String::from));
        if which("ninja").is_some() {
            args.extend(["-G".into(), "Ninja".into()]);
        }
        for (args, title) in [(args, "coverage: configure build-coverage/"), (vec!["--build".into(), text(&dir)], "coverage: build")] {
            let r = b.tool(Stream::new("cmake", args, root).title(title)).await;
            if r.code != 0 {
                return Ok(json!({ "ok": false, "code": r.code, "problems": r.problems }));
            }
        }
        // last time's counts would be added to
        let mut old = vec![];
        data_files(&dir, &mut old);
        for f in old {
            fs::remove_file(&f).map_err(failed("unlink", &f))?;
        }
        let args = vec!["--test-dir".into(), text(&dir), "--output-on-failure".into()];
        let t = b.tool(Stream::new("ctest", args, root).title("coverage: ctest").source("test")).await;
        let yours = |f: &Path| f.strip_prefix(root).is_ok_and(|rel| !rel.parent().into_iter().flatten().any(|d| d.to_string_lossy().starts_with("build") || d == "_deps"));
        let mut result = summary(&self.counts(&dir, tool).await, yours);
        for (k, v) in [("ok", json!(true)), ("kind", json!("project")), ("root", json!(root)), ("testsFailed", json!(t.code != 0)), ("problems", json!(t.problems))] {
            result[k] = v;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gcov_counts_are_added_up() {
        let said = "        -:    0:Source:a.c\n        -:    0:Graph:a.gcno\n        -:    1:#include <x>\n        3:    2:int f() {\n    #####:    3:  g();\n       2*:    4:  h();\n    =====:    5:  k();\n";
        let mut counts = Counts::new();
        read_gcov(said, Path::new("/w"), &mut counts);
        read_gcov(said, Path::new("/w"), &mut counts);
        assert_eq!(counts[Path::new("/w/a.c")], BTreeMap::from([(2, 6), (3, 0), (4, 4), (5, 0)]));
        let s = summary(&counts, |_| true);
        assert_eq!((&s["percent"], &s["files"][0]["lines"]["2"]), (&json!(50), &json!(6)));
    }
}
