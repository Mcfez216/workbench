//! The tutorial: a first-run checklist that walks through every part of the
//! app using the vault's own lessons, plus the keyboard reference and About.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::Date;
use serde_json::{Value, json};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::app::{self, Tab};
use crate::dom::{El, button, choices, div, el, p, span};
use crate::welcome_data::{STEPS, Step};

const INTRO: &str = "Everything for learning and writing C, C++ and Rust in one window: an editor that knows all three (clangd and rust-analyzer), CMake, Cargo and their tests, gdb, Valgrind and the sanitizers, clang-tidy, cppcheck and clippy, a sandbox for each language with an assembly view, a judge for competitive programming, a terminal, git, your vaults' guides and flashcards, IRC, mail and music. Work down the list; tick each one off when you have done it.";

async fn fill(tab: El) {
    let page = div("page");
    tab.add(&page);
    let done: Vec<String> = serde_json::from_value(app::remembered("welcome.done", json!([])).await).unwrap_or_default();
    let done = Rc::new(RefCell::new(done));
    page.add(div("md").kid((
        el("h1").kid("McFez's HomeBrew Development Environment"),
        p("MHDE").class("muted"),
        p(INTRO),
        p("F10 opens the menus, Ctrl+Shift+P finds any command by name. Every function key is on the bar at the bottom.").class("muted"),
    )));
    page.add(el("ol").class("steps md").kid(STEPS.iter().map(|s| step(s, &done)).collect::<Vec<_>>()));
}

fn step(s: &'static Step, done: &Rc<RefCell<Vec<String>>>) -> El {
    let li = el("li").class("step");
    let tick = el("button").attr("type", "button").tip("Tick this off");
    let (row, mark) = (li.clone(), tick.clone());
    let show = move |on: bool| {
        row.set_class_name(if on { "step done" } else { "step" });
        mark.set_text_content(Some(if on { "[X]" } else { "[ ]" }));
        let _ = mark.set_attribute("aria-pressed", if on { "true" } else { "false" });
    };
    show(done.borrow().iter().any(|d| d == s.id));
    let done = done.clone();
    let tick = tick.click(move || {
        let mut done = done.borrow_mut();
        let was = done.len();
        done.retain(|d| d != s.id);
        let on = done.len() == was;
        if on {
            done.push(s.id.into());
        }
        show(on);
        app::remember("welcome.done", &json!(*done));
    });
    li.add((el("h3").kid((tick, s.title)), p(s.body)));
    if s.id == "look" {
        look(&li);
    }
    if !s.actions.is_empty() {
        let buttons = s.actions.iter().map(|&(label, id, arg)| button("btn", label).click(move || if arg.is_empty() { app::run(id) } else { app::run_with(id, arg) }));
        li.add(div("row").kid(buttons.collect::<Vec<_>>()));
    }
    li
}

/// The themes, the colours and the fonts, to try there and then
fn look(li: &El) {
    let looks = app::looks();
    let list = |key: &str| looks[key].as_array().into_iter().flatten().map(|t| (text(t, 0), text(t, 1))).collect::<Vec<_>>();
    let themes = list("themes");
    let named: Vec<(String, &str)> = themes.iter().map(|(id, name)| (id.clone(), &**name)).collect();
    li.add(choices("Theme", &named, &looks["now"].as_str().unwrap_or("").to_string(), |id: String| app::run_with("theme.set", &id)).class("row"));
    let small = |label: &str, command: &'static str, arg: String| button("btn small", label).click(move || app::run_with(command, &arg));
    let row = div("row").kid(list("palettes").into_iter().map(|(id, name)| small(&name, "look.palette", id)).collect::<Vec<_>>());
    row.add((small("Smooth font", "look.font", "modern".into()), small("VGA font", "look.font", "vga".into())));
    li.add(row);
}

fn text(v: &Value, i: usize) -> String {
    v[i].as_str().unwrap_or("").into()
}

fn keys(tab: &El) {
    let commands = app::commands();
    let mut rows: Vec<(&str, &Vec<Value>)> = commands.as_array().into_iter().flatten().filter_map(|c| Some((c["title"].as_str()?, c["allKeys"].as_array().filter(|k| !k.is_empty())?))).collect();
    rows.sort_by_key(|r| r.0.to_lowercase());
    let table = el("table").class("keys-table");
    for (title, keys) in rows {
        let cell = el("td");
        for (i, k) in keys.iter().filter_map(Value::as_str).enumerate() {
            cell.add(((i > 0).then_some(" "), span("kbd", k)));
        }
        table.add(el("tr").kid((cell, el("td").kid(title))));
    }
    tab.add(div("page").kid(div("md").kid((
        (el("h1").kid("Keyboard"),
        p("Ctrl+Shift+P finds any command by name, with its key. With Vim or Emacs keys on, those keys go to the editor and terminal first; F-keys and Ctrl+Shift combinations always reach the app. With Vim keys, the same commands as the vault's cpp-path.lua: :CMakeConfigure :CMakeBuild :CTestAll :CTestHere (or \\cc \\cb \\ct \\cf), plus :w :q :wq :make :Format :Judge, :A (header ↔ source), gd and gr. With Emacs keys: C-x C-s save, C-x C-f open, M-. definition, M-? references, C-c o header ↔ source, C-c c build, C-c r run, C-c t tests.")),
        table,
        el("h2").kid("In the mail tab"),
        p("j/k move · Enter read · q back · Space page down · r reply · g reply all · L reply to list · m new · A git am · c folder · $ refresh"),
        el("h2").kid("In IRC"),
        p("/join #chan · /part · /msg nick text · /me · /nick · /topic · /whois · /ns (NickServ) · /raw · /close · Tab completes nicks · Up/Down history · Alt+1..9 buffers"),
    ))));
}

async fn about() -> Result<(), String> {
    let info = app::call("app.info", json!({})).await?;
    let made = info["build"]["commit"].as_str().map(|c| {
        let when = Date::new(&JsValue::from(info["build"]["date"].as_f64().unwrap_or(0.0) * 1000.0));
        p(&format!("Made from {}, {}", c.get(..7).unwrap_or(c), String::from(when.to_date_string()))).class("muted")
    });
    let body = el("div").kid((
        p(&format!("McFez's HomeBrew Development Environment (MHDE) {}: C, C++ and Rust", info["version"].as_str().unwrap_or(""))),
        p("Made for the CPP-Path vault (and any other vaults you add), from the same parts as the Kernel Path Workbench. GPL-2.0; the VGA font is drawn from the Linux kernel's font_8x16.c."),
        p(&format!("Settings: {}", info["configFile"].as_str().unwrap_or(""))).class("muted"),
        made,
    ));
    app::say("About", body).await;
    Ok(())
}

pub fn init() {
    app::command("help.welcome", "Start here (tutorial)", &[], false, || async {
        app::open_tab(Tab { id: "welcome", kind: "welcome", title: "Start here", again: Some("help.welcome") }, |tab| spawn_local(fill(tab)), || {});
        Ok(())
    });
    app::command("help.keys", "Keyboard shortcuts", &["Ctrl+Shift+?"], false, || async {
        app::open_tab(Tab { id: "keys", kind: "keys", title: "Keys", again: None }, |tab| keys(&tab), || {});
        Ok(())
    });
    app::command("help.about", "About", &[], false, about);
}
