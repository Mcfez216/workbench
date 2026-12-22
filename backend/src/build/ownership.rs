//! The ownership view: who owns each value of a Rust file, line by line, as
//! the compiler sees it (see mir.rs). When it doesn't compile because of
//! ownership, the compiler's own notes on those lines instead.
//!
//! A stable compiler only says this much when it's told that it may
//! (RUSTC_BOOTSTRAP). That's for this file alone: nothing you build or run is
//! compiled that way.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::{Builder, Params, is_rust, mir, need, sandbox_file, write};
use crate::files::failed;
use crate::paths::{data_dir, text, tidy};
use crate::roots;
use crate::run::Capture;

/// Every step kept, with where it is
const SAY: [&str; 2] = ["-Zmir-include-spans=yes", "-Zmir-opt-level=0"];
/// Moves, borrows and lifetimes
const ABOUT_OWNERSHIP: [&str; 19] = [
    "E0381", "E0382", "E0384", "E0499", "E0502", "E0503", "E0505", "E0506", "E0507", "E0508", "E0509", "E0515", "E0594", "E0596", "E0597", "E0713", "E0716", "E0373", "E0521",
];

impl Builder {
    pub(super) async fn ownership(&self, p: &Params) -> Result<Value, String> {
        need("rustc")?;
        let file = if p.source.is_empty() {
            p.file.clone().filter(|f| is_rust(f)).ok_or("Open a .rs file first: ownership is Rust's")?
        } else {
            let file = sandbox_file("rust")?;
            write(&file, &p.source)?;
            file
        };
        let source = fs::read_to_string(&file).map_err(failed("open", &file))?;
        let root = if p.source.is_empty() { roots::cargo(&file) } else { None };
        let said = match &root {
            Some(root) => self.cargo_mir(root, &file, &source).await?,
            None => self.file_mir(&file, p).await?,
        };
        let base = root.as_deref().unwrap_or(file.parent().unwrap_or(&file));
        match said {
            Ok(mir) => {
                let (file2, base2, source2) = (file.clone(), base.to_path_buf(), source.clone());
                let stories = tokio::task::spawn_blocking(move || mir::functions(&mir, &file2, &base2, &source2).iter().map(|f| f.story(&source2)).collect::<Vec<_>>()).await;
                let mut stories = stories.map_err(|e| e.to_string())?;
                stories.sort_by_key(|s| (s.line, s.end));
                Ok(json!({ "ok": true, "file": file, "source": source, "functions": stories }))
            }
            Err(errors) => {
                let about = errors.iter().any(|e| e["code"].as_str().is_some_and(|c| ABOUT_OWNERSHIP.contains(&c)));
                let here = |e: &Value| tidy(&base.join(e["file"].as_str().unwrap_or_default()));
                let problems: Vec<_> = errors
                    .iter()
                    .map(|e| json!({ "file": here(e), "line": e["line"], "col": e["col"], "severity": "error", "message": e["message"], "code": e["code"], "source": "rustc" }))
                    .collect();
                let mine: Vec<_> = errors.iter().filter(|e| here(e) == file).collect();
                Ok(json!({ "ok": false, "file": file, "source": source, "ownership": about, "errors": mine, "problems": problems }))
            }
        }
    }

    /// A file on its own: what the compiler says of it, or its errors
    async fn file_mir(&self, file: &Path, p: &Params) -> Result<Result<String, Vec<Value>>, String> {
        let dir = data_dir().join("ownership");
        fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
        let out = dir.join("file.mir");
        let edition = p.std.clone().filter(|_| !p.source.is_empty()).unwrap_or_else(|| self.edition());
        for kind in ["bin", "lib"] {
            let _ = fs::remove_file(&out);
            let emit = format!("mir={}", text(&out));
            let args = ["--edition", &edition, "--crate-name", "ownership", "--crate-type", kind, "--error-format=json", "--cap-lints=allow", SAY[0], SAY[1], "--emit", &emit, &text(file)];
            let run = Capture::new("rustc", args.map(String::from).to_vec(), file.parent().unwrap_or(file)).env("RUSTC_BOOTSTRAP", "ownership").limit(60_000.0);
            let r = self.runs.capture(run).await;
            if r.code == Some(0) {
                return Ok(Ok(fs::read_to_string(&out).map_err(failed("open", &out))?));
            }
            let errors = errors(r.err.lines().filter_map(|l| serde_json::from_str(l).ok()));
            // no main: a library
            if kind == "bin" && errors.iter().any(|e| e["code"] == "E0601") {
                continue;
            }
            return if errors.is_empty() { Err(couldnt(&r.err)) } else { Ok(Err(errors)) };
        }
        Err("rustc says nothing about this file".into())
    }

    /// In a project: the part of it (library or program) that has the file.
    /// In a folder of its own in target/, so your build needn't start over.
    async fn cargo_mir(&self, root: &Path, file: &Path, source: &str) -> Result<Result<String, Vec<Value>>, String> {
        need("cargo")?;
        let args = ["metadata", "--no-deps", "--format-version", "1", "--offline"].map(String::from).to_vec();
        let r = self.runs.capture(Capture::new("cargo", args, root).keep(32 << 20)).await;
        let about: Value = serde_json::from_str(&r.out).map_err(|_| couldnt(&r.err))?;
        let target_dir = Path::new(about["target_directory"].as_str().unwrap_or_default()).join("ownership");
        let mut parts = vec![];
        for package in about["packages"].as_array().into_iter().flatten() {
            let dir = package["manifest_path"].as_str().and_then(|m| Path::new(m).parent()).map(tidy).unwrap_or_default();
            if !file.starts_with(&dir) {
                continue;
            }
            for t in package["targets"].as_array().into_iter().flatten() {
                let src = tidy(Path::new(t["src_path"].as_str().unwrap_or_default()));
                let kind = t["kind"][0].as_str().unwrap_or_default();
                let (which, order) = match kind {
                    "bin" => ("--bin", 2),
                    "example" => ("--example", 3),
                    "test" => ("--test", 3),
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" => ("--lib", 1),
                    _ => continue,
                };
                let order = if src == file { 0 } else { order };
                // tests/x.rs and examples/x.rs are only themselves
                if order < 3 && (order == 0 || src.parent().is_some_and(|d| file.starts_with(d))) {
                    parts.push((order, dir.components().count(), package["name"].as_str().unwrap_or_default().to_string(), which, t["name"].as_str().unwrap_or_default().to_string()));
                }
            }
        }
        // the innermost package
        let deepest = parts.iter().map(|p| p.1).max();
        parts.retain(|p| Some(p.1) == deepest);
        parts.sort();
        let mut first = None;
        for (_, _, package, which, name) in parts {
            let krate = name.replace('-', "_");
            let out = target_dir.join(format!("{krate}{which}.mir"));
            fs::create_dir_all(&target_dir).map_err(failed("mkdir", &target_dir))?;
            let mut args = ["rustc", "--message-format=json", "--target-dir", &text(&target_dir), "-p", &package, which].map(String::from).to_vec();
            args.extend((which != "--lib").then(|| name.clone()));
            args.extend(["--", SAY[0], SAY[1], "--emit", &format!("mir={}", text(&out))].map(String::from));
            // the libraries it uses may take a while, the first time
            let r = self.runs.capture(Capture::new("cargo", args, root).env("RUSTC_BOOTSTRAP", &krate).limit(300_000.0).keep(32 << 20)).await;
            if r.code != Some(0) {
                let errors = errors(r.out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|mut m| m["message"].take()));
                return if errors.is_empty() { Err(couldnt(&r.err)) } else { Ok(Err(errors)) };
            }
            let said = fs::read_to_string(&out).map_err(failed("open", &out))?;
            if !mir::functions(&said, file, root, source).is_empty() {
                return Ok(Ok(said));
            }
            first.get_or_insert(said);
        }
        first.map(Ok).ok_or("Cargo doesn't build this file: is there a `mod` line for it?".into())
    }
}

fn couldnt(said: &str) -> String {
    let line = said.lines().map(str::trim).filter(|l| !l.is_empty()).find(|l| l.starts_with("error")).or(said.lines().next()).unwrap_or("it didn't say why");
    if line.contains("unknown unstable option") {
        return "Your Rust is too old for the ownership view: `rustup update` gets a newer one".into();
    }
    format!("The compiler couldn't look at it: {line}")
}

/// What's wrong, with a note for each place it has to do with
fn errors(messages: impl Iterator<Item = Value>) -> Vec<Value> {
    let one = |m: Value| {
        if m["level"] != "error" || m["spans"].as_array().is_none_or(Vec::is_empty) {
            return None;
        }
        // inside println!: the line that has the println!
        fn yours(mut span: &Value) -> &Value {
            while span["expansion"]["span"].is_object() && span["file_name"].as_str().is_some_and(|f| f.starts_with('/') && f.contains("/library/") || f.starts_with('<')) {
                span = &span["expansion"]["span"];
            }
            span
        }
        let spans = m["spans"].as_array()?;
        let main = yours(spans.iter().find(|s| s["is_primary"] == true).unwrap_or(&spans[0]));
        let mut labels: Vec<_> = spans
            .iter()
            .filter(|s| s["label"].is_string())
            .map(|s| (yours(s), s["label"].clone(), s["is_primary"].clone()))
            .filter(|(s, ..)| s["file_name"] == main["file_name"])
            .map(|(s, label, primary)| json!({ "line": s["line_start"], "col": s["column_start"], "text": label, "primary": primary }))
            .collect();
        labels.sort_by_key(|l| (l["line"].as_u64(), l["col"].as_u64()));
        let mut seen: HashMap<String, ()> = HashMap::new();
        let more: Vec<_> = m["children"].as_array().into_iter().flatten().filter(|c| c["level"] != "failure-note").filter_map(|c| c["message"].as_str()).filter(|t| seen.insert(t.to_string(), ()).is_none()).map(String::from).collect();
        Some(json!({ "code": m["code"]["code"], "message": m["message"], "file": main["file_name"], "line": main["line_start"], "col": main["column_start"], "labels": labels, "more": more }))
    };
    messages.filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir::{Event, Story};

    /// Compiled for real, as `ownership` does it
    fn stories(source: &str) -> Vec<Story> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("mhde-mir-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        fs::create_dir_all(&dir).unwrap();
        let (file, out) = (dir.join("a.rs"), dir.join("a.mir"));
        fs::write(&file, source).unwrap();
        let args = ["--edition", "2024", "--crate-name", "ownership", "--cap-lints=allow", SAY[0], SAY[1], "--emit", &format!("mir={}", text(&out)), &text(&file)].map(String::from);
        let r = std::process::Command::new("rustc").args(args).env("RUSTC_BOOTSTRAP", "ownership").output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let said = fs::read_to_string(&out).unwrap();
        let all = mir::functions(&said, &file, &dir, source).iter().map(|f| f.story(source)).collect();
        fs::remove_dir_all(&dir).unwrap();
        all
    }
    fn events<'a>(s: &'a Story, name: &str) -> Vec<(u32, &'a str, &'a str)> {
        let v = s.variables.iter().position(|v| v.name == name).unwrap_or_else(|| panic!("no {name}: {s:#?}"));
        s.events.iter().filter(|e: &&Event| e.variable == v).map(|e| (e.line, e.kind, e.text.as_str())).collect()
    }
    /// What it has on each line, filled in between
    fn has(s: &Story, name: &str, lines: std::ops::RangeInclusive<u32>) -> Vec<String> {
        let v = s.variables.iter().find(|v| v.name == name).unwrap();
        lines.map(|l| v.states.range(..=l).next_back().map_or(String::new(), |(_, s)| format!("{}{}{}", s.has, if s.lent.is_empty() { "" } else { " " }, s.lent))).collect()
    }

    #[test]
    fn a_move_a_borrow_and_a_drop() {
        let all = stories(
            "fn main() {\n    let s = String::from(\"hello\");\n    let t = s;\n    let r = &t;\n    println!(\"{}\", r.len());\n    let n = 5;\n    let k = n;\n    println!(\"{t} {n} {k}\");\n}\n",
        );
        let s = &all[0];
        assert_eq!((s.name.as_str(), s.line, s.end), ("main", 1, 9));
        assert_eq!(s.variables.iter().map(|v| (v.name.as_str(), v.kind)).collect::<Vec<_>>(), [("s", "owner"), ("t", "owner"), ("r", "shared"), ("n", "copy"), ("k", "copy")]);
        assert_eq!(events(s, "s"), [(2, "created", "`s` gets a value, and owns it (a String)"), (3, "moved", "`s` moves to `t`. `s` can't be used after this")]);
        let t = events(s, "t");
        assert_eq!((t[1], t[3]), ((4, "borrowed", "`t` is lent to `r`: it can be read, not changed or moved"), (9, "dropped", "`t` is dropped here: what it owned is freed")), "{t:?}");
        assert_eq!(t[2].2, "`println!` borrows it, to print or look at");
        assert!(events(s, "n").contains(&(7, "copied", "`n` is copied to `k`: both can be used")));
        assert_eq!(has(s, "s", 2..=5), ["owned", "moved", "moved", "moved"]);
        // the borrow is over after r's last use, not at the end of the block
        assert_eq!(has(s, "t", 3..=6), ["owned", "owned shared", "owned shared", "owned"]);
        assert_eq!(has(s, "r", 3..=6), ["", "owned", "owned", ""]);
    }

    #[test]
    fn it_depends_which_way_it_went() {
        let all = stories("fn f(s: String, give: bool) {\n    if give {\n        drop(s);\n    } else {\n        println!(\"{s}\");\n    }\n    println!(\"end\");\n}\nfn main() {\n    f(String::new(), true);\n}\n");
        let s = all.iter().find(|s| s.name == "f").unwrap();
        assert_eq!(has(s, "s", 2..=7), ["owned", "moved", "moved", "owned", "maybe", "maybe"]);
        let e = events(s, "s");
        assert_eq!(e[0].2, "`s` comes from the caller: this function owns it now");
        assert_eq!(e[1].2, "`s` is given to `drop()`, which frees it. `s` can't be used after this");
        assert_eq!(e.last().unwrap(), &(8, "dropped", "`s` is dropped here if it still has its value"));
        // main has no variables of its own
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn parts_loops_closures_and_replacing() {
        let source = "struct Shelf {\n    books: Vec<String>,\n    name: String,\n}\nimpl Shelf {\n    fn first(&self) -> &String {\n        &self.books[0]\n    }\n    fn add(&mut self, b: String) {\n        self.books.push(b);\n    }\n}\nfn main() {\n    let mut shelf = Shelf { books: vec![], name: String::from(\"top\") };\n    let dune = String::from(\"Dune\");\n    shelf.add(dune);\n    let b = shelf.first();\n    println!(\"{b}\");\n    let books = shelf.books;\n    for x in &books {\n        println!(\"{x}\");\n    }\n    for y in books {\n        println!(\"{y}\");\n    }\n    let mut a = String::from(\"a\");\n    a = String::from(\"b\");\n    let f = move || println!(\"{a}\");\n    f();\n}\n";
        let all = stories(source);
        let main = all.iter().find(|s| s.name == "main").unwrap();
        let add = all.iter().find(|s| s.name == "Shelf::add").unwrap();
        assert_eq!(events(add, "b")[1].2, "`b` moves into `push()`, which owns it now. `b` can't be used after this");
        assert_eq!(events(add, "self")[0].2, "`self` is lent by the caller, who lets this function change it");
        assert_eq!(events(main, "dune")[1].2, "`dune` moves into `add()`, which owns it now. `dune` can't be used after this");
        let shelf = events(main, "shelf");
        assert!(shelf.contains(&(16, "exclusive", "`add()` borrows it, and may change it")), "{shelf:#?}");
        assert!(shelf.contains(&(19, "partly", "`shelf.books` moves to `books`. The rest of `shelf` can still be used, but not `shelf` as a whole")), "{shelf:#?}");
        assert!(shelf.contains(&(30, "dropped", "What's left of `shelf` is dropped here")), "{shelf:#?}");
        // b came out of shelf: that's still borrowed on 18
        assert_eq!(has(main, "shelf", 16..=20), ["owned", "owned shared", "owned shared", "partly", "partly"]);
        let books = events(main, "books");
        assert!(books.contains(&(20, "borrowed", "The `for` loop borrows it, to look at")), "{books:#?}");
        assert!(books.contains(&(23, "moved", "`books` moves into the `for` loop, which uses it up. `books` can't be used after this")), "{books:#?}");
        // line 22 too: the loop may go round again
        assert_eq!(has(main, "books", 19..=24), ["owned", "owned shared", "owned shared", "owned shared", "moved", "moved"]);
        let a = events(main, "a");
        assert!(a.contains(&(27, "replaced", "The value `a` had is dropped, and the new one takes its place")), "{a:#?}");
        assert!(a.contains(&(28, "moved", "`a` moves into `f`. `a` can't be used after this")), "{a:#?}");
    }

    #[test]
    fn what_the_compiler_says_is_wrong() {
        let said = r#"{"level":"error","message":"borrow of moved value: `s`","code":{"code":"E0382"},"spans":[{"file_name":"a.rs","line_start":4,"column_start":16,"is_primary":true,"label":"value borrowed here after move","expansion":null},{"file_name":"a.rs","line_start":3,"column_start":13,"is_primary":false,"label":"value moved here","expansion":null}],"children":[{"level":"help","message":"consider cloning the value","spans":[]}]}"#;
        let e = errors([serde_json::from_str(said).unwrap(), json!({ "level": "error", "message": "aborting", "spans": [] })].into_iter());
        assert_eq!(e.len(), 1);
        assert_eq!((&e[0]["line"], &e[0]["labels"][0]["text"], &e[0]["more"][0]), (&json!(4), &json!("value moved here"), &json!("consider cloning the value")));
    }
}
