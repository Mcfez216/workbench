//! Starting things: a new project in C, C++ or Rust (ready to build, test and
//! debug), new files, a class or a module as a pair of files, and a test for a
//! function. And switching between a header and its source.
//!
//! What they start as is in `new/<language>/<kind>/`; each project gets the
//! files in `new/<language>/common/` as well. In all of them @ID@ is the name,
//! @UPPER@ the same in capitals and @LIBRARY x@ one from new/libraries.toml.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::build::write;
use crate::config::Config;
use crate::files::failed;
use crate::included::{NEW, file as included};
use crate::libraries;
use crate::paths::{abs, name, text};
use crate::roots;
use crate::rpc::{Answer, answer};

pub const METHODS: [&str; 5] = ["project.create", "project.newFile", "project.newPair", "project.testFor", "files.counterpart"];

pub fn call(method: &str, params: &str, config: &Arc<Config>) -> Answer {
    let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
    let given = |key: &str| p[key].as_str().unwrap_or_default();
    answer(match method {
        "project.create" => create(&p, config)?,
        "project.newFile" => new_file(&abs(given("file"))?, given("kind"), given("lang"), config)?,
        "project.newPair" => new_pair(&abs(given("dir"))?, given("name"), given("lang"))?,
        "project.testFor" => test_for(&abs(given("file"))?, given("func"), given("signature"))?,
        _ => json!({ "file": counterpart(&abs(given("file"))?) }),
    })
}

/// A name for code: what isn't a letter, a digit or _ becomes _
fn ident(given: &str) -> Result<String, String> {
    let mut id = String::new();
    for c in given.trim().chars() {
        let ok = c.is_ascii_alphanumeric() || c == '_';
        if ok || !id.ends_with('\0') {
            id.push(if ok { c } else { '\0' });
        }
    }
    let id = id.replace('\0', "_");
    match id.chars().next() {
        None => Err(format!("\"{given}\" can't be a name in code: use letters, digits and _")),
        Some(c) if c.is_ascii_digit() => Ok(format!("_{id}")),
        Some(_) => Ok(id),
    }
}

/// The name in capitals, for include guards
fn upper(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_uppercase().chars() {
        let ok = c.is_ascii_uppercase() || c.is_ascii_digit();
        if ok || !out.ends_with('_') {
            out.push(if ok { c } else { '_' });
        }
    }
    out
}

/// A Rust package's name
fn package(given: &str) -> Result<String, String> {
    let mut pkg = String::new();
    for c in given.trim().to_lowercase().chars() {
        let ok = c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
        if ok || !pkg.ends_with('-') {
            pkg.push(if ok { c } else { '-' });
        }
    }
    let pkg = pkg.trim_matches('-').to_string();
    if pkg.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
        return Ok(pkg);
    }
    Err(format!("\"{given}\" can't be a Rust package name: use small letters, digits, - and _"))
}

fn language(lang: &str) -> &'static str {
    match lang {
        "c" => "c",
        "rust" => "rust",
        _ => "cpp",
    }
}

fn create(p: &Value, config: &Config) -> Result<Value, String> {
    let given = |key: &str, or: &'static str| p[key].as_str().unwrap_or(or).to_string();
    let (named, lang, kind) = (given("name", ""), given("lang", "cpp"), given("kind", "console"));
    let (lang, id) = (language(&lang), ident(&named)?);
    let root = abs(&given("dir", ""))?.join(&id);
    if fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some()) {
        return Err(format!("{} already exists and isn't empty", text(&root)));
    }
    let pkg = if lang == "rust" { package(&named)? } else { id.clone() };
    let edition = Some(config.text("/build/rustEdition")).filter(|e| !e.is_empty()).unwrap_or("2024".into());
    let krate = if lang == "rust" { pkg.replace('-', "_") } else { id };
    let fill = |s: &str| {
        let s = s.replace("@ID@", &krate).replace("@PACKAGE@", &pkg).replace("@UPPER@", &krate.to_uppercase()).replace("@EDITION@", &edition);
        libraries::filled(&s, &krate)
    };
    let files: BTreeMap<String, String> = files_of(lang, &kind)?.into_iter().map(|(f, text)| (fill(f), fill(text))).collect();
    for (f, text) in &files {
        let file = root.join(f);
        let dir = file.parent().unwrap_or(&root);
        fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
        write(&file, text)?;
    }
    let git = p["git"].as_bool().unwrap_or(true) && std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).output().is_ok_and(|o| o.status.success());
    let main = match (lang, kind.as_str()) {
        ("rust", "library") => "lib.rs",
        ("rust", _) => "main.rs",
        ("c", _) => "main.c",
        _ => "main.cpp",
    };
    Ok(json!({ "root": root, "main": root.join("src").join(main), "files": files.keys().collect::<Vec<_>>(), "git": git }))
}

/// What a kind of project is made of
fn files_of(lang: &str, kind: &str) -> Result<BTreeMap<&'static str, &'static str>, String> {
    let of = |folder: &str| NEW.iter().filter_map(|(f, text)| Some((f.strip_prefix(folder)?.strip_prefix('/')?, *text))).collect::<Vec<_>>();
    let mut own = of(&format!("{lang}/{kind}"));
    if own.is_empty() {
        let label = match kind {
            "cli" => "Command-line tool",
            "game" => "Game window",
            "web" => "Web server",
            "bench" => "Benchmarks",
            "makefile" => "Makefile project",
            _ => "",
        };
        if !label.is_empty() {
            let langs: Vec<_> = [("c", "C"), ("cpp", "C++"), ("rust", "Rust")].iter().filter(|(l, _)| !of(&format!("{l}/{kind}")).is_empty()).map(|(_, name)| *name).collect();
            return Err(format!("{label}: {} only", langs.join(" or ")));
        }
        own = of(&format!("{lang}/console"));
    }
    Ok(of(&format!("{lang}/common")).into_iter().chain(own).collect())
}

fn new_file(file: &Path, kind: &str, lang: &str, config: &Config) -> Result<Value, String> {
    let ending = file.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let set = config.text("/language");
    let lang = match ending.as_str() {
        "rs" => "rust",
        _ if !lang.is_empty() => lang,
        "c" => "c",
        "h" => &set,
        _ => "cpp",
    };
    let starts_as = match (language(lang), kind) {
        ("c", "main") => "c/console/src/main.c",
        ("cpp", "main") => "cpp/console/src/main.cpp",
        ("rust", "main") => "rust/console/src/main.rs",
        ("c", "header") => "c/file/header.h",
        ("cpp", "header") => "cpp/file/header.hpp",
        ("rust", _) => "rust/file/source.rs",
        _ => "",
    };
    if file.exists() {
        return Err(format!("{} already exists", name(file)));
    }
    let base = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let guard = format!("{}_", upper(&name(file)));
    let start = included(NEW, starts_as).unwrap_or_default().replace("@UPPER@_H_", &guard).replace("@ID@", &base).replace("@PACKAGE@", &base);
    make(file, &start)?;
    Ok(json!({ "file": file }))
}

/// A class (C++) or a module (C): the header and the source together
fn new_pair(dir: &Path, given: &str, lang: &str) -> Result<Value, String> {
    let (id, endings) = (ident(given)?, if lang == "c" { ["h", "c"] } else { ["hpp", "cpp"] });
    let files = endings.map(|e| dir.join(format!("{id}.{e}")));
    if let Some(there) = files.iter().find(|f| f.exists()) {
        return Err(format!("{} already exists", name(there)));
    }
    for (file, e) in files.iter().zip(endings) {
        let starts_as = included(NEW, &format!("{}/pair/@ID@.{e}", endings[1])).unwrap_or_default();
        make(file, &starts_as.replace("@UPPER@", &upper(&id)).replace("@ID@", &id))?;
    }
    Ok(json!({ "files": files }))
}

/// A file that must not be there yet
fn make(file: &Path, text: &str) -> Result<(), String> {
    let dir = file.parent().unwrap_or(file);
    fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
    let mut f = fs::File::create_new(file).map_err(failed("open", file))?;
    std::io::Write::write_all(&mut f, text.as_bytes()).map_err(failed("write", file))
}

// ---- header and source --------------------------------------------------

const HEADERS: &[&str] = &["h", "hpp", "hh", "hxx", "inl"];
const SOURCES: &[&str] = &["c", "cpp", "cc", "cxx"];

/// foo.cpp -> foo.hpp or foo.h: next to it, in include/ and src/ folders up to
/// the top of the project, then anywhere in it
fn counterpart(f: &Path) -> Option<PathBuf> {
    let ending = f.extension()?.to_string_lossy().into_owned();
    let want = if HEADERS.contains(&ending.as_str()) { SOURCES } else { SOURCES.contains(&ending.as_str()).then_some(HEADERS)? };
    let base = f.file_stem()?.to_string_lossy();
    let names: Vec<String> = want.iter().map(|e| format!("{base}.{e}")).collect();
    let dir = f.parent()?;
    let root = roots::cmake(f).or_else(|| dir.parent().map(Path::to_path_buf)).unwrap_or(dir.into());
    let near = dir.ancestors().take_while(|d| d.starts_with(&root)).flat_map(|d| ["include", "src", "source", "lib"].map(|sub| d.join(sub)));
    let beside = std::iter::once(dir.to_path_buf()).chain(near).find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.exists()));
    beside.or_else(|| look_for(&names, &root, 0, &mut 0))
}

fn look_for(names: &[String], dir: &Path, depth: u32, seen: &mut u32) -> Option<PathBuf> {
    if depth > 6 || *seen > 5000 {
        return None;
    }
    let mut here: Vec<_> = fs::read_dir(dir).ok()?.flatten().collect();
    *seen += here.len() as u32;
    here.sort_by_key(fs::DirEntry::file_name);
    let named = |e: &fs::DirEntry| e.file_name().to_string_lossy().into_owned();
    let is_dir = |e: &fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir());
    if let Some(e) = here.iter().find(|e| !is_dir(e) && names.contains(&named(e))) {
        return Some(e.path());
    }
    let inside = |e: &&fs::DirEntry| is_dir(e) && !named(e).starts_with('.') && !["build", "node_modules", "_deps"].contains(&named(e).as_str());
    here.iter().filter(inside).find_map(|e| look_for(names, &e.path(), depth + 1, seen))
}

// ---- a test for a function ----------------------------------------------

/// tests/test_<function>.c or .cpp, with the CHECK the exercises use. In a
/// CMake project, also the lines that build and register it, linked with the
/// project's first library, or with the file itself.
fn test_for(f: &Path, func: &str, signature: &str) -> Result<Value, String> {
    static LIBRARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"add_library\(\s*([\w-]+)").unwrap());
    let func: String = func.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if func.is_empty() {
        return Err("Put the cursor inside the function to test".into());
    }
    let ending = f.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = if ["c", "h"].contains(&ending.as_str()) { "c" } else { "cpp" };
    let root = roots::cmake(f).or_else(|| f.parent().map(Path::to_path_buf)).unwrap_or_default();
    let named = format!("test_{func}");
    let out = root.join("tests").join(format!("{named}.{ext}"));
    if out.exists() {
        return Ok(json!({ "file": out, "existed": true }));
    }
    // from the top of the project, with / as CMake and #include want it
    let from_top = |p: &Path| text(p.strip_prefix(&root).unwrap_or(p)).replace('\\', "/");
    let header = if ["h", "hpp", "hh"].contains(&ending.as_str()) { Some(f.to_path_buf()) } else { counterpart(f) };
    let declared = match header {
        Some(h) => format!("#include \"{}\"", from(&root.join("tests"), &h)),
        None => format!("/* the function under test (or #include its header) */\n{}", declaration(signature, &func)),
    };
    let test = included(NEW, &format!("{ext}/test/test.{ext}")).unwrap_or_default();
    make(&out, &test.replace("@FUNCTION@", &func).replace("@DECLARATION@", &declared))?;

    let (lists, mut added) = (root.join("CMakeLists.txt"), None);
    if let Ok(cmake) = fs::read_to_string(&lists) {
        let there = Regex::new(&format!(r"add_executable\(\s*{named}\b")).is_ok_and(|r| r.is_match(&cmake));
        if !there {
            let library = LIBRARY.captures(&cmake).map(|m| m[1].to_string());
            let enable = if cmake.contains("enable_testing()") { "" } else { "enable_testing()\n" };
            let (source, link) = match library {
                Some(l) => (String::new(), format!("target_link_libraries({named} PRIVATE {l})\n")),
                None => (format!(" {}", from_top(f)), String::new()),
            };
            let more = format!("\n# {named}: made by the workbench\n{enable}add_executable({named} tests/{named}.{ext}{source})\n{link}add_test(NAME {named} COMMAND {named})\n");
            write(&lists, &(cmake + &more))?;
            added = Some(more);
        }
    }
    Ok(json!({ "file": out, "existed": false, "cmake": added }))
}

/// How a file in `dir` includes another
fn from(dir: &Path, file: &Path) -> String {
    let shared = dir.components().zip(file.components()).take_while(|(a, b)| a == b).count();
    let up = dir.components().skip(shared).map(|_| "..".to_string());
    up.chain(file.components().skip(shared).map(|c| c.as_os_str().to_string_lossy().into_owned())).collect::<Vec<_>>().join("/")
}

/// `int f(int x) {` as a declaration
pub fn declaration(signature: &str, func: &str) -> String {
    let s = signature.trim_end();
    match s.strip_suffix('{').unwrap_or(s).trim_end() {
        "" => format!("/* declare {func} here */"),
        s => format!("{s};"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(ident(" my  app! ").unwrap(), "my_app_");
        assert_eq!(ident("2d").unwrap(), "_2d");
        assert!(ident("  ").is_err());
        assert_eq!(package("My App!").unwrap(), "my-app");
        assert!(package("2d").is_err());
        assert_eq!(upper("a file.h"), "A_FILE_H");
        assert_eq!(declaration("int f(int x)  {\n", "f"), "int f(int x);");
    }

    #[test]
    fn every_kind_of_project_is_complete() {
        for (lang, main, kinds) in [("c", "src/main.c", "console library cli game bench makefile"), ("cpp", "src/main.cpp", "console library cli game web bench makefile"), ("rust", "src/main.rs", "console library cli game web bench")] {
            for kind in kinds.split(' ') {
                let files = files_of(lang, kind).unwrap();
                let builds = files.contains_key("CMakeLists.txt") || files.contains_key("Cargo.toml") || files.contains_key("Makefile");
                assert!(files.contains_key(main) && files.contains_key("README.md") && builds, "{lang}/{kind}");
            }
        }
        assert_eq!(files_of("c", "web").unwrap_err(), "Web server: C++ or Rust only");
        assert_eq!(files_of("rust", "makefile").unwrap_err(), "Makefile project: C or C++ only");
    }
}
