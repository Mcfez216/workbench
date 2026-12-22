//! "Add a library". For Rust, crates from crates.io with `cargo add`. For C
//! and C++, a few well-known ones that CMake downloads and builds itself: a
//! marked block at the end of CMakeLists.txt, and a small example to start
//! from. What's on offer is in new/libraries.toml.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::build::{Builder, write};
use crate::files::failed;
use crate::paths::{expand, home};
use crate::rpc::{Answer, answer};
use crate::run::{Capture, Stream};

#[derive(Deserialize)]
struct Library {
    id: String,
    name: String,
    langs: Vec<String>,
    version: String,
    about: String,
    example: String,
    /// The CMake target your program links with
    link: String,
    /// Where it comes from: a git repository (at the tag `version`)...
    repo: Option<String>,
    commit: Option<String>,
    /// ...or an archive, and its SHA-256
    url: Option<String>,
    hash: Option<String>,
    /// More CMake, before it's fetched
    options: Option<String>,
    include: Option<String>,
    /// What to install first
    needs: Option<String>,
}

#[derive(Deserialize)]
struct Offered {
    library: Vec<Library>,
    #[serde(rename = "crate")]
    crates: Vec<Crate>,
}
#[derive(Deserialize)]
struct Crate {
    name: String,
    about: String,
    add: String,
}

static OFFERED: LazyLock<Offered> = LazyLock::new(|| toml::from_str(include_str!("../new/libraries.toml")).unwrap_or_else(|e| panic!("new/libraries.toml: {e}")));

pub async fn call(method: &str, params: &str, builder: &Builder) -> Answer {
    let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
    let given = |key: &str| p[key].as_str().unwrap_or_default();
    answer(match method {
        "libs.list" => list(given("lang")),
        "libs.addCmake" => add_cmake(&expand(given("root")), given("id"), given("target"), builder)?,
        "libs.searchCrates" => search(given("q").trim(), builder).await?,
        "libs.addCrate" => add_crate(&expand(given("root")), given("add"), builder).await?,
        _ => return Err(format!("Unknown method {method}")),
    })
}

fn list(lang: &str) -> Value {
    if lang == "rust" {
        return json!({ "kind": "crates", "crates": OFFERED.crates.iter().map(|c| json!({ "name": c.name, "about": c.about, "add": c.add })).collect::<Vec<_>>() });
    }
    let lang = if lang == "c" { "c" } else { "cpp" };
    let one = |l: &Library| {
        let mut v = json!({ "id": l.id, "name": l.name, "version": l.version, "about": l.about, "example": l.example });
        if let Some(needs) = &l.needs {
            v["needs"] = needs.clone().into();
        }
        v
    };
    json!({ "kind": "cmake", "recipes": OFFERED.library.iter().filter(|l| l.langs.iter().any(|x| x == lang)).map(one).collect::<Vec<_>>() })
}

/// The block for CMakeLists.txt
fn block(l: &Library, target: &str) -> String {
    let (id, version) = (&l.id, &l.version);
    let mut lines = vec![String::new(), format!("# --- {} {version} (added by MHDE): {}", l.name, l.about.replace('\n', " "))];
    lines.push("# CMake downloads and builds it the first time you build (that needs the internet).\ninclude(FetchContent)".into());
    lines.extend(l.options.clone());
    lines.push(match (&l.url, &l.repo) {
        (Some(url), _) => format!("FetchContent_Declare({id} URL {url}\n    URL_HASH SHA256={} DOWNLOAD_EXTRACT_TIMESTAMP TRUE)", l.hash.as_deref().unwrap_or_default()),
        (None, repo) => {
            let commit = l.commit.as_deref().unwrap_or_default();
            format!("FetchContent_Declare({id} GIT_REPOSITORY {}\n    GIT_TAG {version} GIT_SHALLOW TRUE)   # {version} is commit {}", repo.as_deref().unwrap_or_default(), commit.get(..12).unwrap_or(commit))
        }
    });
    lines.push(format!("FetchContent_MakeAvailable({id})\ntarget_link_libraries({target} PRIVATE {})", l.link));
    lines.extend(l.include.as_ref().map(|i| format!("target_include_directories({target} PRIVATE {i})")));
    lines.push(format!("# --- end of {}\n", l.name));
    lines.join("\n")
}

/// A new project's text, with each `@LIBRARY id@` line as that one's block
pub fn filled(s: &str, target: &str) -> String {
    OFFERED.library.iter().fold(s.to_string(), |s, l| s.replace(&format!("\n@LIBRARY {}@\n", l.id), &block(l, target)))
}

/// The programs a CMakeLists.txt makes, then the libraries
fn targets(cmake: &str) -> Vec<String> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*add_(executable|library)\s*\(\s*([A-Za-z0-9_.+-]+)").unwrap());
    let of = |kind: &str| TARGET.captures_iter(cmake).filter(|m| &m[1] == kind).map(|m| m[2].to_string()).collect::<Vec<_>>();
    [of("executable"), of("library")].concat()
}

fn add_cmake(root: &Path, id: &str, target: &str, builder: &Builder) -> Result<Value, String> {
    let l = OFFERED.library.iter().find(|l| l.id == id).ok_or(format!("No library {id}"))?;
    let file = root.join("CMakeLists.txt");
    let cmake = std::fs::read_to_string(&file).map_err(failed("open", &file))?;
    if cmake.contains(&format!("# --- {} ", l.name)) {
        return Ok(json!({ "already": true, "file": file, "example": l.example }));
    }
    let targets = targets(&cmake);
    let target = match (target, targets.as_slice()) {
        ("", [only]) => only,
        ("", _) => return Ok(json!({ "needTarget": true, "choices": targets })),
        (given, _) => given,
    };
    write(&file, &format!("{}\n{}", cmake.trim_end_matches('\n'), block(l, target)))?;
    builder.windows.event("cmake.changed", json!({ "root": root }));
    Ok(json!({ "ok": true, "file": file, "target": target, "name": l.name, "example": l.example, "needs": l.needs }))
}

async fn search(q: &str, builder: &Builder) -> Result<Value, String> {
    static FOUND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^([A-Za-z0-9_-]+) = "([^"]+)"[ \t]*(?:#[ \t]*(.*))?$"#).unwrap());
    let fine = (1..=64).contains(&q.len()) && q.chars().all(|c| c.is_ascii_alphanumeric() || "_ -".contains(c));
    if !fine {
        return Ok(json!({ "crates": [] }));
    }
    // (after --: it could start with a -)
    let args = ["search", "--limit", "15", "--color=never", "--", q].map(String::from).to_vec();
    let r = builder.runs.capture(Capture::new("cargo", args, &home()).limit(120_000.0)).await;
    if r.code != Some(0) {
        let said = r.error.unwrap_or(if r.err.trim().is_empty() { r.out } else { r.err });
        return Err(format!("cargo search didn't work: {}", said.trim().lines().last().unwrap_or_default()));
    }
    let one = |m: regex::Captures| json!({ "name": m[1], "version": m[2], "about": m.get(3).map_or("", |a| a.as_str().trim()), "add": m[1] });
    Ok(json!({ "crates": FOUND.captures_iter(&r.out).map(one).collect::<Vec<_>>() }))
}

async fn add_crate(root: &Path, add: &str, builder: &Builder) -> Result<Value, String> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(--features|[A-Za-z0-9_][A-Za-z0-9_-]*(@[A-Za-z0-9_.^~=<>*-]+)?)$").unwrap());
    let words: Vec<String> = add.split_whitespace().map(String::from).collect();
    if words.is_empty() || !words.iter().all(|w| WORD.is_match(w)) {
        return Err("That isn't a crate name".into());
    }
    let title = format!("cargo add {}", words.join(" "));
    let args = [vec!["add".into()], words, vec!["--color=never".into()]].concat();
    let r = builder.tool(Stream::new("cargo", args, root).title(title).source("cargo")).await;
    builder.windows.event("cmake.changed", json!({ "root": root }));
    let output = r.output.unwrap_or_default();
    let from = output.chars().count().saturating_sub(3000);
    Ok(json!({ "ok": r.code == 0, "code": r.code, "problems": r.problems, "output": output.chars().skip(from).collect::<String>() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_can_all_be_added() {
        for l in &OFFERED.library {
            let b = block(l, "app");
            assert!(b.contains("target_link_libraries(app PRIVATE") && (l.repo.is_some() && l.commit.is_some() || l.url.is_some() && l.hash.is_some()), "{}", l.id);
        }
        assert!(filled("a\n@LIBRARY raylib@\n", "x").contains("# --- end of raylib\n"));
        assert_eq!(targets("add_library(l a.c)\n  add_executable( app a.c)\n# add_executable(no)"), ["app", "l"]);
    }
}
