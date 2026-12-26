//! Add a library (backend/src/libraries.rs): crates for Rust, CMake-downloaded
//! libraries for C and C++. File → Add a library..., or the palette.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Event, HtmlInputElement};

use crate::app::{self, Close, Dialog};
use crate::dom::{El, button, div, el, later, p, span, window};

const CANCEL: &[(&str, &str)] = &[("Cancel", "")];

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn folder(root: &str) -> &str {
    root.rsplit(['/', '\\']).next().unwrap_or(root)
}

fn row(c: &Value) -> El {
    let version = text(c, "version");
    let name = el("span").class("lib-name").kid((text(c, "name"), (!version.is_empty()).then(|| span("muted", &format!(" {version}")))));
    el("button").attr("type", "button").class("list-row pick lib-row").kid((name, span("muted small lib-about", text(c, "about"))))
}

fn example(code: &str, lang: &str) -> El {
    let copied = code.to_string();
    let copy = button("", "Copy").click(move || {
        let writing = window().navigator().clipboard().write_text(&copied);
        spawn_local(async move {
            if JsFuture::from(writing).await.is_ok() {
                app::toast("Copied", "ok", 1500);
            }
        });
    });
    div("cmp-side").kid((div("code-tools").kid((span("code-lang", "Example"), copy)), el("pre").class("cmp-code").html(&app::highlight(code, lang))))
}

async fn add_crate(root: &str, c: &Value) -> Result<(), String> {
    let (name, add) = (text(c, "name"), &c["add"]);
    app::start_run(&format!("cargo add {}", add.as_str().unwrap_or(name)));
    let r = app::call("libs.addCrate", json!({ "root": root, "add": add })).await?;
    let result = json!({ "code": r["code"], "problems": r["problems"].as_array().cloned().unwrap_or_default() });
    app::finish_run(&result, &format!("Added {name}: the next build downloads it"), Some(&format!("cargo add {name} didn't work: see the Build panel")));
    if r["ok"] != true {
        app::show_panel("build");
    }
    Ok(())
}

struct Crates {
    list: El,
    usual: Vec<Value>,
    picked: RefCell<Option<Value>>,
    close: Close,
    /// Which search it is: an older one's answer isn't shown
    turn: Cell<u32>,
}

impl Crates {
    fn show(self: &Rc<Self>, crates: &[Value], note: &str) {
        self.list.clear();
        if !note.is_empty() {
            self.list.add(p(note).class("muted small"));
        }
        for c in crates {
            let (me, c1) = (self.clone(), c.clone());
            self.list.add(row(c).click(move || {
                me.picked.replace(Some(c1.clone()));
                me.close.with("picked");
            }));
        }
    }

    fn search(self: &Rc<Self>, q: String) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        if q.is_empty() {
            return self.show(&self.usual, "The ones everybody uses. Search for anything else.");
        }
        let me = self.clone();
        later(400, move || {
            if me.turn.get() != turn {
                return;
            }
            me.show(&[], "Searching crates.io…");
            spawn_local(async move {
                let found = app::call("libs.searchCrates", json!({ "q": q })).await;
                if me.turn.get() != turn {
                    return;
                }
                match found {
                    Ok(r) => {
                        let crates = r["crates"].as_array().map_or(&[][..], Vec::as_slice);
                        me.show(crates, if crates.is_empty() { "Nothing found." } else { "" });
                    }
                    Err(e) => me.show(&[], &e),
                }
            });
        });
    }
}

async fn rust(root: &str) -> Result<(), String> {
    let usual = app::call("libs.list", json!({ "lang": "rust" })).await?["crates"].as_array().cloned().unwrap_or_default();
    let crates = Rc::new(Crates { list: div("pick-list lib-list"), usual, picked: RefCell::default(), close: Close::default(), turn: Cell::new(0) });
    crates.search(String::new());
    let search = el("input").class("field").attr("type", "search").attr("placeholder", "Search crates.io: json, http, random, sqlite...").attr("spellcheck", "false");
    let (me, field) = (crates.clone(), search.clone());
    let search = search.on("input", move |_: Event| me.search(field.is::<HtmlInputElement>().value().trim().into()));
    let into = format!("Into {}'s Cargo.toml, with cargo add. The next build downloads it.", folder(root));
    let body = el("div").kid((p(&into).class("small"), search, &crates.list));
    Dialog { title: "Add a crate", width: "56em", buttons: CANCEL, main: None }.show(body, crates.close.clone()).await;
    let picked = crates.picked.take();
    match picked {
        Some(c) => add_crate(root, &c).await,
        None => Ok(()),
    }
}

async fn cmake(root: &str, lang: &str) -> Result<(), String> {
    let recipes = app::call("libs.list", json!({ "lang": lang })).await?["recipes"].as_array().cloned().unwrap_or_default();
    let (close, list) = (Close::default(), div("pick-list lib-list"));
    for (i, r) in recipes.iter().enumerate() {
        let close = close.clone();
        list.add(row(r).click(move || close.with(i.to_string())));
    }
    let into = format!("Into {}'s CMakeLists.txt: a pinned version CMake downloads and builds itself on the next build (that needs the internet once). No package manager to install.", folder(root));
    let title = format!("Add a library ({})", if lang == "c" { "C" } else { "C++" });
    let answer = Dialog { title: &title, width: "56em", buttons: CANCEL, main: None }.show(el("div").kid((p(&into).class("small"), list)), close).await;
    let Some(picked) = answer.and_then(|a| recipes.get(a.parse::<usize>().ok()?)) else { return Ok(()) };
    let name = text(picked, "name");
    let mut r = app::call("libs.addCmake", json!({ "root": root, "id": picked["id"] })).await?;
    if r["needTarget"] == true {
        let targets: Vec<(String, String)> = r["choices"].as_array().into_iter().flatten().filter_map(|c| Some((c.as_str()?.into(), String::new()))).collect();
        let Some(i) = app::pick(&format!("Which program uses {name}?"), &targets).await else { return Ok(()) };
        r = app::call("libs.addCmake", json!({ "root": root, "id": picked["id"], "target": targets[i].0 })).await?;
    }
    let already = r["already"] == true;
    let (title, said) = if already {
        (format!("{name} is already there"), "It was added before.".into())
    } else {
        let end = "F9 downloads and builds it the first time (Alt+F9 if CMake needs to configure again).";
        (format!("Added {name}"), format!("At the end of CMakeLists.txt, linked to {}. {end}", text(&r, "target")))
    };
    let needs = text(picked, "needs");
    let body = el("div").kid((p(&said), (!needs.is_empty()).then(|| p(needs).class("small")), p("To try it:").class("small"), example(text(picked, "example"), lang)));
    if app::ask(&title, "60em", body, &[("Open CMakeLists.txt", "open"), ("OK", "ok")]).await.as_deref() == Some("open") {
        app::open_file(text(&r, "file")).await?;
    }
    Ok(())
}

async fn add() -> Result<(), String> {
    let file = app::cursor().map(|c| c.file).filter(|f| !f.is_empty());
    let asked = match &file {
        Some(f) => json!({ "file": f }),
        None => json!({ "dir": app::call("config.get", json!({})).await?["workspace"] }),
    };
    let place = app::call("cmake.root", asked).await?;
    let lang = file.and_then(|f| app::file_language(&f)).unwrap_or_else(app::language);
    match place["root"].as_str() {
        None => app::toast("Open a file in a CMake or Cargo project first (File → New project makes one)", "error", 7000),
        Some(root) if place["kind"] == "cargo" => rust(root).await?,
        Some(root) => cmake(root, if lang == "c" { "c" } else { "cpp" }).await?,
    }
    Ok(())
}

pub fn init() {
    app::command("project.addLibrary", "Add a library to this project...", &[], false, add);
}
