//! CMake and CTest, the way the course uses them: the build folder is build/
//! next to the top CMakeLists.txt, Debug by default, so the sanitizers are on.
//!
//! What's in a project comes from CMake itself: an empty file in
//! build/.cmake/api/v1/query asks it to describe every target when it
//! configures (its "File API"), so nothing here guesses at CMakeLists.txt.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};

use super::{Builder, OrAnswer, Params, Ready, Summary, joined, now, single, told};
use crate::files::{by_name, by_number, failed};
use crate::paths::{name, text, tidy};
use crate::roots::cache_value;
use crate::run::Stream;
use crate::system;

/// What's in a project
pub struct Model {
    /// Which description this came from
    from: (PathBuf, SystemTime),
    targets: Vec<Target>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub name: String,
    /// executable or library
    #[serde(rename = "type")]
    of: &'static str,
    dir: PathBuf,
    dir_rel: String,
    sources: Vec<PathBuf>,
    /// The program it makes
    pub artifact: Option<PathBuf>,
    kind: &'static str,
}

pub fn build_dir(root: &Path) -> PathBuf {
    root.join("build")
}
pub fn is_configured(root: &Path) -> bool {
    build_dir(root).join("CMakeCache.txt").exists()
}

/// CMake's description of the project: the newest index file
fn index(root: &Path) -> Option<PathBuf> {
    let dir = build_dir(root).join(".cmake/api/v1/reply");
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| name(p).starts_with("index-") && name(p).ends_with(".json")).max()
}

fn classify(name: &str, dir: &str) -> &'static str {
    let last = dir.rsplit(['/', '\\']).next().unwrap_or_default();
    match () {
        () if name.ends_with("_stub_tests") => "stub",
        () if name.ends_with("_solution_tests") => "solution",
        () if name.ends_with("_test") || name.ends_with("_tests") || matches!(last, "test" | "tests") => "tests",
        () if matches!(last, "example" | "examples") => "example",
        () if last == "cp" => "cp",
        () => "program",
    }
}

fn read_model(index: &Path, changed: SystemTime) -> Option<Model> {
    let dir = index.parent()?;
    let read = |file: &str| -> Option<Value> { serde_json::from_str(&fs::read_to_string(dir.join(file)).ok()?).ok() };
    let code = read(read(&name(index))?["objects"].as_array()?.iter().find(|o| o["kind"] == "codemodel")?["jsonFile"].as_str()?)?;
    let folder = |k: &str| code["paths"][k].as_str().map(|p| tidy(Path::new(p)));
    let (src, build) = (folder("source")?, folder("build")?);
    let one = |t: &Value| -> Option<Target> {
        let t = read(t["jsonFile"].as_str()?)?;
        let of = match t["type"].as_str()? {
            "EXECUTABLE" => "executable",
            "STATIC_LIBRARY" | "SHARED_LIBRARY" => "library",
            _ => return None,
        };
        let dir = tidy(&src.join(t["paths"]["source"].as_str()?));
        // something CMake fetched, not yours (Catch2)
        if dir.starts_with(&build) {
            return None;
        }
        let sources = t["sources"].as_array().into_iter().flatten().filter(|s| s["isGenerated"] != true).filter_map(|s| Some(tidy(&src.join(s["path"].as_str()?)))).collect();
        let (name, dir_rel) = (t["name"].as_str()?.to_string(), text(dir.strip_prefix(&src).unwrap_or(&dir)));
        let kind = if of == "executable" { classify(&name, &dir_rel) } else { "library" };
        Some(Target { of, sources, artifact: t["artifacts"][0]["path"].as_str().map(|a| tidy(&build.join(a))), kind, name, dir, dir_rel })
    };
    let mut targets: Vec<Target> = code["configurations"][0]["targets"].as_array().into_iter().flatten().filter_map(one).collect();
    targets.sort_by(|a, b| by_name(&a.dir_rel, &b.dir_rel).then_with(|| by_number(&a.name, &b.name)));
    Some(Model { from: (index.into(), changed), targets })
}

impl Model {
    fn programs(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| t.of == "executable")
    }

    /// The program a file belongs to: one that compiles it, or else something
    /// in the same folder (for a header). The closest to the file wins, so a
    /// project's test file means the part you're writing, not the solution.
    fn program_for(&self, file: &Path) -> Option<&Target> {
        let compiles: Vec<_> = self.programs().filter(|t| t.sources.iter().any(|s| s == file)).collect();
        let near = || self.programs().filter(|t| t.sources.iter().any(|s| s.parent() == file.parent())).collect();
        let depth = |t: &Target| if file.starts_with(&t.dir) { t.dir.components().count() } else { 0 };
        let found = if compiles.is_empty() { near() } else { compiles };
        found.into_iter().min_by(|a, b| depth(b).cmp(&depth(a)).then_with(|| by_name(&a.name, &b.name)))
    }

    /// Projects of the course: a stub for you to finish (its tests fail until
    /// you do, so ctest leaves them out), and a solution for the same tests
    fn projects(&self) -> Vec<Value> {
        let is_test = |s: &Path| name(s).starts_with("test_") || name(s).ends_with("Test.cpp");
        let mut found: Vec<Value> = vec![];
        for t in &self.targets {
            let part = |which: &'static str| t.name.strip_suffix(&format!("_{which}_tests")).map(|id| (id, which));
            let Some((id, which)) = part("stub").or_else(|| part("solution")) else { continue };
            let i = found.iter().position(|p| p["id"] == id).unwrap_or_else(|| {
                found.push(json!({ "id": id, "label": label(id, 'p') }));
                found.len() - 1
            });
            let mut files: Vec<PathBuf> = t.sources.iter().filter(|s| !is_test(s) && s.starts_with(&t.dir)).cloned().collect();
            if files.is_empty() {
                // headers only: the ones next to the tests
                let dir = t.sources.first().and_then(|s| s.parent()).unwrap_or(&t.dir);
                files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| super::is_header(p)).collect();
                files.sort();
                if which == "solution" {
                    let other = |f: &PathBuf| f.iter().map(|c| if c == "projects" { "solutions".as_ref() } else { c }).collect::<PathBuf>();
                    files = files.iter().map(other).filter(|f| f.exists()).collect();
                }
            }
            let p = &mut found[i];
            p[which] = t.name.clone().into();
            p[format!("{which}Files")] = json!(files);
            if which == "stub" {
                p["tests"] = json!(t.sources.iter().filter(|s| is_test(s)).collect::<Vec<_>>());
                p["artifact"] = json!(t.artifact);
            }
        }
        found.retain(|p| p["stub"].is_string());
        found.sort_by(|a, b| by_number(a["id"].as_str().unwrap_or_default(), b["id"].as_str().unwrap_or_default()));
        found
    }
}

/// p01_text_stats: "P01 text stats"
pub fn label(id: &str, letter: char) -> String {
    let rest = id.strip_prefix(letter).filter(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    rest.map_or(id.to_string(), |r| format!("{}{r}", letter.to_ascii_uppercase())).replace('_', " ")
}

impl Builder {
    pub(super) fn build_type(&self) -> String {
        Some(self.config.text("/build/buildType")).filter(|t| !t.is_empty()).unwrap_or("Debug".into())
    }

    fn model(&self, root: &Path) -> Option<Arc<Model>> {
        let index = index(root)?;
        let from = (index.clone(), fs::metadata(&index).and_then(|m| m.modified()).ok()?);
        let mut models = self.models.lock().unwrap();
        if let Some(m) = models.get(root).filter(|m| m.from == from) {
            return Some(m.clone());
        }
        let m = Arc::new(read_model(&index, from.1)?);
        models.insert(root.into(), m.clone());
        Some(m)
    }

    /// The programs a project has built, as far as we know without asking CMake
    pub fn cmake_programs(&self, root: &Path) -> Vec<(String, PathBuf)> {
        self.model(root).iter().flat_map(|m| m.programs()).filter_map(|t| Some((t.name.clone(), t.artifact.clone()?))).collect()
    }

    pub(super) async fn configure(&self, root: &Path, fresh: bool) -> Result<Value, String> {
        let build = build_dir(root);
        let query = build.join(".cmake/api/v1/query");
        fs::create_dir_all(&query).map_err(failed("mkdir", &query))?;
        super::write(&query.join("codemodel-v2"), "")?;
        let mut args = vec!["-S".into(), text(root), "-B".into(), text(&build), format!("-DCMAKE_BUILD_TYPE={}", self.build_type()), "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON".into()];
        args.extend(fresh.then(|| "--fresh".into()));
        // Windows: CMake would look for Visual Studio. A build folder keeps
        // what it was made with, so this is only for the first time.
        if system::windows() && (fresh || !is_configured(root)) {
            let (cpp, c) = (self.toolchain(false, None, None), self.toolchain(true, None, None));
            args.extend(["-G".into(), "Ninja".into(), format!("-DCMAKE_C_COMPILER={}", c.cc), format!("-DCMAKE_CXX_COMPILER={}", cpp.cc)]);
        }
        let title = if fresh { "CMake: fresh configure" } else { "CMake: configure" };
        let r = self.tool(Stream::new("cmake", args, root).title(title).source("cmake")).await;
        if r.code == 0 {
            self.windows.event("cmake.changed", json!({ "root": root }));
        }
        Ok(joined([json!({ "kind": "configure", "root": root }), told(&r)]))
    }

    /// Configure if it never was, or if the build type in Settings has changed
    /// since. The error is a configure that failed.
    async fn configured(&self, root: &Path) -> OrAnswer<()> {
        if !is_configured(root) || cache_value(&build_dir(root), "CMAKE_BUILD_TYPE") != Some(self.build_type()) || index(root).is_none() {
            let r = self.configure(root, false).await?;
            if r["code"] != 0 {
                return Ok(Err(r));
            }
        }
        Ok(Ok(()))
    }

    pub(super) async fn cmake_build(&self, root: &Path, target: Option<&str>) -> Result<Value, String> {
        let target = target.filter(|t| !t.is_empty());
        super::or_answer!(self.configured(root).await?);
        let build = build_dir(root);
        let mut args = vec!["--build".into(), text(&build), "-j".into(), self.jobs()];
        args.extend(target.iter().flat_map(|t| ["--target".into(), t.to_string()]));
        let title = target.map_or("build all".into(), |t| format!("build {t}"));
        let r = self.tool(Stream::new("cmake", args, &build).title(title)).await;
        if r.code == 0 {
            self.windows.event("cmake.changed", json!({ "root": root }));
        }
        Ok(joined([json!({ "kind": "cmake", "root": root, "target": target }), told(&r)]))
    }

    pub(super) async fn cmake_targets(&self, root: &Path) -> Result<Value, String> {
        if !is_configured(root) {
            return Ok(json!({ "root": root, "configured": false, "targets": [] }));
        }
        if index(root).is_none() && self.configure(root, false).await?["code"] != 0 {
            return Ok(json!({ "root": root, "configured": false, "targets": [], "error": "CMake configure failed" }));
        }
        let build = build_dir(root);
        let model = self.model(root);
        Ok(json!({ "root": root, "configured": true, "build": build, "buildType": cache_value(&build, "CMAKE_BUILD_TYPE"), "targets": model.as_ref().map_or(&[][..], |m| &m.targets) }))
    }

    /// The program you mean: the one you picked, or the one this file is in
    pub(super) async fn cmake_target(&self, root: &Path, p: &Params) -> OrAnswer<Target> {
        if let Err(failed) = self.configured(root).await? {
            return Ok(Err(joined([json!({ "ok": false }), failed])));
        }
        let model = self.model(root);
        let found = model.as_ref().and_then(|m| match p.target.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => m.programs().find(|x| x.name == t),
            None => m.program_for(p.file.as_deref()?),
        });
        Ok(found.cloned().ok_or_else(|| {
            let choices: Vec<_> = model.iter().flat_map(|m| m.programs()).map(|t| json!({ "name": t.name, "kind": t.kind, "dirRel": t.dir_rel })).collect();
            json!({ "ok": false, "needTarget": true, "root": root, "choices": choices })
        }))
    }

    pub(super) async fn cmake_ready(&self, root: &Path, p: &Params) -> OrAnswer<Ready> {
        let t = match self.cmake_target(root, p).await? {
            Ok(t) => t,
            Err(answer) => return Ok(Err(answer)),
        };
        let build = self.cmake_build(root, Some(&t.name)).await?;
        if build["code"] != 0 {
            return Ok(Err(joined([json!({ "ok": false }), build])));
        }
        let lang = if p.file.as_deref().is_some_and(single::is_c) { "c" } else { "cpp" };
        let exe = t.artifact.ok_or("CMake doesn't say where that program is")?;
        Ok(Ok(Ready { exe, cwd: root.into(), gdb: system::gdb(), main_break: "main".into(), target: t.name, lang, build }))
    }

    // ---- CTest --------------------------------------------------------------

    pub(super) async fn ctest_list(&self, root: &Path) -> Result<Value, String> {
        if !is_configured(root) {
            return Ok(json!({ "root": root, "tests": [], "configured": false }));
        }
        let build = build_dir(root);
        let args = vec!["--test-dir".into(), text(&build), "--show-only=json-v1".into()];
        let output = self.tool(Stream::new("ctest", args, root).title("ctest list").quiet()).await.output.unwrap_or_default();
        let Some(info) = output.find('{').and_then(|i| serde_json::from_str::<Value>(&output[i..]).ok()) else {
            return Ok(json!({ "root": root, "tests": [], "configured": true, "error": output.trim().chars().take(400).collect::<String>() }));
        };
        let model = self.model(root);
        let one = |(i, t): (usize, &Value)| {
            let test = t["name"].as_str().unwrap_or_default();
            let program = t["command"][0].as_str().map(|c| tidy(&build.join(c)));
            let target = model.as_ref().and_then(|m| m.targets.iter().find(|t| t.artifact.is_some() && t.artifact == program));
            // no command: CMake couldn't find the program, because it isn't built
            let not_built = test.ends_with("_NOT_BUILT") || !program.is_some_and(|p| p.exists());
            json!({ "index": i + 1, "name": test, "target": target.map(|t| &t.name), "notBuilt": not_built })
        };
        Ok(json!({ "root": root, "configured": true, "tests": info["tests"].as_array().into_iter().flatten().enumerate().map(one).collect::<Vec<_>>() }))
    }

    pub(super) async fn ctest_run(&self, root: &Path, picked: Option<Vec<u64>>, build_first: bool) -> Result<Value, String> {
        static SUMMARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9]+)% tests passed, ([0-9]+) tests? failed out of ([0-9]+)").unwrap());
        if build_first {
            let b = self.cmake_build(root, None).await?;
            if b["code"] != 0 {
                return Ok(joined([json!({ "ok": false }), b, json!({ "results": [] })]));
            }
        }
        let build = build_dir(root);
        let mut args = vec!["--test-dir".into(), text(&build), "--output-on-failure".into(), "--timeout".into(), "60".into(), "-j".into(), self.jobs()];
        if let Some(n) = &picked {
            args.extend(["-I".into(), format!("0,0,0,{}", n.iter().map(u64::to_string).collect::<Vec<_>>().join(","))]);
        }
        self.windows.event("ctest.start", json!({ "root": root, "indexes": picked }));
        let title = if picked.is_some_and(|p| p.len() == 1) { "ctest: one test" } else { "ctest" };
        // each result as it lands
        let results = Mutex::new(vec![]);
        let heard = |lines: &[String]| {
            for r in lines.iter().filter_map(|l| ctest_line(l)) {
                self.windows.event("ctest.result", joined([json!({ "root": root }), r.clone()]));
                results.lock().unwrap().push(r);
            }
        };
        let r = self.runs.stream(Stream::new("ctest", args, &build).title(title).lines(), &self.windows, heard).await;
        let number = |s: &str| s.parse::<u64>().unwrap_or(0);
        let summary = SUMMARY.captures(r.output.as_deref().unwrap_or_default()).map(|m| json!({ "percent": number(&m[1]), "failed": number(&m[2]), "total": number(&m[3]) }));
        let results = results.into_inner().unwrap();
        self.windows.event("ctest.done", json!({ "root": root, "ok": r.code == 0, "summary": summary, "count": results.len() }));
        Ok(joined([json!({ "ok": r.code == 0, "root": root }), told(&r), json!({ "results": results, "summary": summary })]))
    }

    /// The TEST_CASE with that name
    pub(super) fn ctest_locate(&self, root: &Path, test: &str, target: Option<&str>) -> Value {
        let Some(model) = self.model(root) else { return Value::Null };
        let wanted = json!(test.strip_prefix("Scenario: ").unwrap_or(test)).to_string();
        let targets = model.targets.iter().filter(|t| target.is_none_or(|n| t.name == n));
        let found = targets.flat_map(|t| &t.sources).find_map(|s| {
            let text = String::from_utf8_lossy(&fs::read(s).ok()?).into_owned();
            let at = text.find(&wanted)?;
            Some(json!({ "file": s, "line": text[..at].matches('\n').count() + 1 }))
        });
        found.unwrap_or_default()
    }

    // ---- projects -----------------------------------------------------------

    pub(super) async fn cmake_projects(&self, root: &Path) -> Result<Value, String> {
        let configured = self.cmake_targets(root).await?["configured"] == true;
        let projects = if configured { self.model(root).map(|m| m.projects()) } else { None };
        Ok(json!({ "root": root, "configured": configured, "projects": projects.unwrap_or_default() }))
    }

    /// Build your half of a project, and run its tests: how far along you are
    pub(super) async fn cmake_project_run(&self, root: &Path, p: &Params) -> Result<Value, String> {
        let list = self.cmake_projects(root).await?;
        let project = list["projects"].as_array().into_iter().flatten().find(|x| x["id"] == p.id.as_str()).ok_or(format!("No project {}", p.id))?;
        let b = self.cmake_build(root, project["stub"].as_str()).await?;
        if b["code"] != 0 {
            return Ok(joined([json!({ "ok": false, "built": false }), b]));
        }
        let (label, test) = (project["label"].as_str().unwrap_or_default(), p.test_name.as_deref().filter(|t| !t.is_empty()));
        // Catch2 reads these characters in a name as something else
        let quoted = |t: &str| t.chars().flat_map(|c| matches!(c, '\\' | ',' | '[' | ']' | '*').then_some('\\').into_iter().chain([c])).collect::<String>();
        let title = test.map_or(format!("{label}: tests"), |t| format!("{label}: \"{t}\""));
        let run = Stream::new(project["artifact"].as_str().unwrap_or_default(), test.map(quoted).into_iter().collect(), root);
        let r = self.tool(run.title(title).source("test").limit(30_000.0)).await;
        let summary = catch_summary(r.output.as_deref().unwrap_or_default());
        Ok(json!({ "ok": r.code == 0, "built": true, "id": p.id, "code": r.code, "problems": r.problems, "summary": summary, "testName": test, "at": now() }))
    }
}

/// ```text
/// 12/60 Test #12: FixedStack push and pop ..........   Passed    0.01 sec
///  3/60 Test  #3: splitWords handles spaces .......***Failed    0.02 sec
/// ```
fn ctest_line(line: &str) -> Option<Value> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[0-9]+/[0-9]+\s+Test\s+#([0-9]+):\s+(.+?)\s+\.+\s*\**\s*(Exception: \S+|[A-Za-z][A-Za-z0-9_ ]*?)\s+([0-9.]+)\s+sec").unwrap());
    let m = LINE.captures(line)?;
    let status = match &m[3] {
        "Passed" => "passed",
        "Not Run" => "notrun",
        _ => "failed",
    };
    Some(json!({ "index": m[1].parse::<u64>().ok()?, "name": m[2], "status": status, "detail": m[3], "seconds": m[4].parse::<f64>().ok()? }))
}

/// Catch2's last words
fn catch_summary(text: &str) -> Option<Summary> {
    static ALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"All tests passed \([0-9]+ assertions? in ([0-9]+) test cases?\)").unwrap());
    static SOME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"test cases:\s*([0-9]+)\s*\|(?:\s*([0-9]+) passed\s*\|)?\s*([0-9]+) failed").unwrap());
    let number = |m: Option<regex::Match>| m.and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    if let Some(m) = ALL.captures(text) {
        return Some(Summary { total: number(m.get(1)), passed: number(m.get(1)), failed: 0 });
    }
    SOME.captures(text).map(|m| Summary { total: number(m.get(1)), passed: number(m.get(2)), failed: number(m.get(3)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ctest_and_catch2_say() {
        let r = ctest_line(" 3/60 Test  #3: splitWords handles ... spaces .......***Failed    0.02 sec").unwrap();
        assert_eq!(r, json!({ "index": 3, "name": "splitWords handles ... spaces", "status": "failed", "detail": "Failed", "seconds": 0.02 }));
        assert_eq!(ctest_line("1/2 Test #1: a_NOT_BUILT .....***Not Run   0.00 sec").unwrap()["status"], "notrun");
        assert_eq!(ctest_line("1/2 Test #1: a ....***Exception: SegFault  0.1 sec").unwrap()["detail"], "Exception: SegFault");
        assert_eq!(ctest_line("Total Test time (real) = 0.1 sec"), None);
        assert_eq!(catch_summary("test cases: 5 | 3 passed | 2 failed"), Some(Summary { total: 5, passed: 3, failed: 2 }));
        assert_eq!(catch_summary("test cases: 2 | 2 failed\n"), Some(Summary { total: 2, passed: 0, failed: 2 }));
        assert_eq!(catch_summary("All tests passed (1 assertion in 1 test case)"), Some(Summary { total: 1, passed: 1, failed: 0 }));
    }

    #[test]
    fn kinds_of_targets() {
        assert_eq!(["p01_x_stub_tests", "p01_x_solution_tests", "a_test", "a"].map(|n| classify(n, "")), ["stub", "solution", "tests", "program"]);
        assert_eq!(["a/tests", "examples", "x/cp", "tests/x"].map(|d| classify("a", d)), ["tests", "example", "cp", "program"]);
        assert_eq!(label("p01_text_stats", 'p'), "P01 text stats");
        assert_eq!(label("parser", 'p'), "parser");
    }
}
