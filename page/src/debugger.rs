//! The visual debugger, in the window: the Debug panel (buttons, variables,
//! the call stack, watches, breakpoints), the keys while debugging, and the
//! editor following the line the program is paused on.
//!
//!   Ctrl+Shift+D   start (builds first); with no breakpoints it pauses at main
//!   F5             continue to the next breakpoint
//!   F10            step over (run this line, stop at the next)
//!   F11            step into (go into the function this line calls)
//!   Shift+F11      step out (finish this function, stop where it was called)
//!   Ctrl+F10       run to the cursor's line
//!   Shift+F5       stop
//!   Ctrl+F8        add or remove a breakpoint on this line (or click the margin)
//!
//! While debugging, F5, F10 and F11 belong to the debugger; when it stops,
//! they're the terminal, the menu and nothing again.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlInputElement, KeyboardEvent};

use crate::app::{self, Status};
use crate::dom::{El, button, div, el, on_window, p, span};
use crate::editor;

struct Session {
    running: bool,
    /// Where it stopped, as the backend tells it
    paused: Value,
}

#[derive(Default)]
struct Debugger {
    /// By file, in the order you made them
    breakpoints: Vec<(String, Vec<u32>)>,
    watches: Vec<String>,
    session: Option<Session>,
    /// At the last stop, to show what changed
    values: HashMap<String, String>,
    changed: HashSet<String>,
    panel: Option<El>,
    starting: bool,
}
thread_local! {
    static D: RefCell<Debugger> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut Debugger) -> T) -> T {
    D.with(|d| f(&mut d.borrow_mut()))
}
fn is_active() -> bool {
    with(|d| d.session.is_some())
}
fn is_paused() -> bool {
    with(|d| d.session.as_ref().is_some_and(|s| !s.running && !s.paused.is_null()))
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn base(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or("")
}
fn error(e: String) {
    app::toast(&e, "error", 6000);
}

// ---- breakpoints

fn all_breakpoints() -> Value {
    with(|d| Value::Object(d.breakpoints.iter().map(|(f, l)| (f.clone(), json!(l))).collect::<Map<_, _>>()))
}
fn of_file(file: &str) -> Option<Vec<u32>> {
    with(|d| d.breakpoints.iter().find(|b| b.0 == file).map(|b| b.1.clone()))
}
fn breakpoints_are(file: &str, lines: Vec<u32>) {
    app::send("dbg.setBreakpoints", json!({ "file": file, "lines": lines }));
    with(|d| match d.breakpoints.iter().position(|b| b.0 == file) {
        Some(n) if lines.is_empty() => drop(d.breakpoints.remove(n)),
        Some(n) => d.breakpoints[n].1 = lines,
        None if lines.is_empty() => {}
        None => d.breakpoints.push((file.into(), lines)),
    });
    app::remember("debug.breakpoints", &all_breakpoints());
    draw();
}
fn change_breakpoints(file: &str, lines: Vec<u32>) {
    for v in editor::views_of(file) {
        v.set_breakpoints(lines.clone());
    }
    breakpoints_are(file, lines);
}
fn nowhere() {
    for v in editor::files() {
        v.set_exec(None);
    }
}

// ---- what you can do

async fn start() -> Result<(), String> {
    let Some(view) = editor::active() else {
        app::toast("Open the .c, .cpp or .rs file you want to debug", "error", 3500);
        return Ok(());
    };
    if with(|d| std::mem::replace(&mut d.starting, true)) {
        return Ok(());
    }
    let r = app::with_target("dbg.start", json!({ "line": view.line(), "breakpoints": all_breakpoints() })).await;
    with(|d| d.starting = false);
    if r?["ok"] == true {
        app::show_panel("debug");
        draw();
    }
    Ok(())
}
async fn go_on(how: &'static str) -> Result<(), String> {
    if is_paused() {
        app::call("dbg.resume", json!({ "how": how })).await?;
    }
    Ok(())
}
async fn to_cursor() -> Result<(), String> {
    if let Some(view) = editor::active().filter(|_| is_paused()) {
        app::call("dbg.runTo", json!({ "file": view.file(), "line": view.line() })).await?;
    }
    Ok(())
}
fn watch(change: impl FnOnce(&mut Vec<String>)) {
    let list = with(|d| {
        change(&mut d.watches);
        json!(d.watches)
    });
    app::remember("debug.watches", &list);
    spawn_local(async move {
        let _ = app::call("dbg.setWatches", json!({ "list": list })).await;
        draw();
    });
}
fn add_watch(what: &str) {
    let what = what.trim().to_string();
    if !what.is_empty() && with(|d| !d.watches.contains(&what)) {
        watch(|w| w.push(what));
    }
}

// ---- the panel

fn act<F: Future<Output = Result<(), String>> + 'static>(label: &str, tip: &str, on: bool, run: impl Fn() -> F + 'static) -> El {
    button("btn small dbg-btn", label).tip(tip).off(!on).click(move || {
        let doing = run();
        spawn_local(async move { doing.await.unwrap_or_else(error) });
    })
}
async fn ask(method: &str) -> Result<(), String> {
    app::call(method, json!({})).await.map(drop)
}
fn title(what: &str, more: &str) -> El {
    let t = div("dbg-title").kid(what);
    if more.is_empty() { t } else { t.kid(span("muted small", more)) }
}
fn small(label: &str, tip: &str, f: impl FnMut() + 'static) -> El {
    button("link small", label).tip(tip).click(f)
}

fn variables(p: &Value, changed: &HashSet<String>) -> El {
    let col = div("dbg-col").kid(title("Variables", " (yellow: changed since the last stop)"));
    let list = p["locals"].as_array().map_or(&[][..], Vec::as_slice);
    if list.is_empty() {
        return col.kid(crate::dom::p(if p.is_null() { "The variables of the function you're paused in show here." } else { "No variables here." }).class("muted small pad"));
    }
    let table = el("table").class("dbg-vars");
    for v in list {
        let (name, kind, value) = (text(v, "name").to_string(), text(v, "type"), text(v, "value"));
        let row = el("tr").class(if changed.contains(&name) { "changed" } else { "" });
        let first = el("td").class("dbg-name").tip(kind).kid(name.as_str()).kid(app::truthy(&v["arg"]).then(|| span("muted small", " (parameter)")));
        let plus = small("+", "Watch it", move || add_watch(&name));
        table.add(row.kid((first, el("td").class("dbg-value").tip(&format!("{kind}\n{value}")).kid(value), el("td").class("dbg-type muted small").kid(kind), el("td").kid(plus))));
    }
    col.kid(table)
}

fn stack(at: &Value) -> El {
    let col = div("dbg-col").kid(title("Call stack", " (newest first; click one to look there)"));
    let Some(frames) = at["frames"].as_array() else { return col.kid(p("Which function called which, to get here.").class("muted small pad")) };
    let ul = el("ul").class("dbg-stack");
    for f in frames {
        let (file, line, level, library) = (text(f, "file").to_string(), f["line"].as_u64().unwrap_or(0), f["level"].clone(), app::truthy(&f["library"]));
        let place = if library { "(library)".into() } else { format!("{}:{line}", base(&file)) };
        let b = el("button").attr("type", "button").class("tree-row").tip(&file).kid((span("name", text(f, "func")), " ", span("muted small", &place)));
        let b = b.click(move || {
            if !library && !file.is_empty() {
                app::go_to(&file, Some(line as usize));
            }
            let level = level.clone();
            spawn_local(async move { app::call("dbg.selectFrame", json!({ "level": level })).await.map(drop).unwrap_or_else(error) });
        });
        ul.add(el("li").class(&format!("{}{}", if f["level"] == at["level"] { "sel " } else { "" }, if library { "lib" } else { "" })).kid(b));
    }
    col.kid(ul)
}

fn side(at: &Value, watches: Vec<String>, breakpoints: Vec<(String, Vec<u32>)>) -> El {
    let input = el("input").class("field").attr("type", "text").attr("placeholder", "Watch an expression: total * 2, v.size(), *p…").attr("spellcheck", "false");
    let i = input.is::<HtmlInputElement>();
    let input = input.on("keydown", move |e: KeyboardEvent| {
        if e.key() == "Enter" {
            add_watch(&i.value());
            i.set_value("");
        }
    });
    let list = el("ul").class("dbg-watches");
    for w in watches {
        let got = at["watches"].as_array().and_then(|l| l.iter().find(|x| x["expr"] == w.as_str()));
        let bad = got.map_or("", |g| text(g, "error"));
        let said = got.map_or("…", |g| if bad.is_empty() { text(g, "value") } else { bad });
        let row = el("li").kid((span("dbg-name", &w), " = ", span(if bad.is_empty() { "dbg-value" } else { "muted" }, said)));
        list.add(row.kid(small(" ×", "Stop watching", move || watch(|l| l.retain(|x| *x != w)))));
    }
    let points = el("ul").class("dbg-bps");
    if breakpoints.is_empty() {
        points.add(el("li").class("muted small").kid("None: click left of a line number, or Ctrl+F8."));
    }
    for (file, lines) in breakpoints {
        for n in lines {
            let (to, from) = (file.clone(), file.clone());
            let go = el("button").attr("type", "button").class("tree-row").tip(&file).kid(format!("● {}:{n}", base(&file)).as_str()).click(move || app::go_to(&to, Some(n as usize)));
            let away = small(" ×", "Remove", move || change_breakpoints(&from, of_file(&from).unwrap_or_default().into_iter().filter(|x| *x != n).collect()));
            points.add(el("li").kid((go, away)));
        }
    }
    div("dbg-col").kid((title("Watch", ""), input, list, title("Breakpoints", ""), points))
}

fn draw() {
    let Some((panel, on, running, at, changed, watches, breakpoints)) = with(|d| {
        let s = d.session.as_ref();
        Some((d.panel.clone()?, s.is_some(), s.is_some_and(|s| s.running), s.map_or(Value::Null, |s| s.paused.clone()), d.changed.clone(), d.watches.clone(), d.breakpoints.clone()))
    }) else {
        return;
    };
    let can = on && !running && !at.is_null();
    let state = if !on {
        "Not debugging. Click in the margin left of a line number to add a breakpoint, then Start.".into()
    } else if running {
        "Running… (if it waits for input, type in the program's terminal)".into()
    } else if at.is_null() {
        "Starting…".into()
    } else {
        let (func, line) = (text(&at, "func"), at["line"].as_u64().unwrap_or(0));
        format!("{} {}{}", text(&at, "reason"), if func.is_empty() { String::new() } else { format!("In {func}") }, if line == 0 { String::new() } else { format!(", line {line}") })
    };
    let first = if on { act("▶ Continue", "Run to the next breakpoint (F5)", can, || go_on("continue")) } else { act("▶ Start debugging", "Build and start (Ctrl+Shift+D)", true, start) };
    let bar = div("dbg-bar")
        .kid((
            first,
            act("⤼ Step over", "Run this line and stop at the next one (F10)", can, || go_on("next")),
            act("↓ Step into", "Go into the function this line calls (F11)", can, || go_on("step")),
            act("↑ Step out", "Finish this function and stop where it was called (Shift+F11)", can, || go_on("finish")),
            act("⇥ To cursor", "Run to the line the cursor is on (Ctrl+F10)", can, to_cursor),
            act("⏸ Pause", "Pause the running program", running, || ask("dbg.pause")),
            act("■ Stop", "Stop debugging (Shift+F5)", on, || ask("dbg.stop")),
        ))
        .kid(span(if !running && app::truthy(&at["crashed"]) { "dbg-state sev-error" } else { "dbg-state" }, &state));
    // the variables stay to be read while it runs on
    panel.clear();
    panel.add((bar, div("dbg-grid").kid((variables(&at, &changed), stack(&at), side(&at, watches, breakpoints)))));
}

// ---- what the backend tells

fn status(text: &str) {
    app::status("debug", text, Status { order: 20, left: true, title: "F5 continue · F10 step over · F11 step into · Shift+F11 step out · Shift+F5 stop", panel: Some("debug"), ..Status::default() });
}

fn paused(at: Value) {
    let func = text(&at, "func");
    status(&format!("Debugging: paused{}", if func.is_empty() { String::new() } else { format!(" in {func}") }));
    let values: HashMap<String, String> = at["locals"].as_array().into_iter().flatten().map(|v| (text(v, "name").into(), v["value"].to_string())).collect();
    with(|d| {
        d.changed = values.iter().filter(|(k, v)| d.values.get(*k).is_some_and(|old| old != *v)).map(|(k, _)| k.clone()).collect();
        d.values = values;
        d.session = Some(Session { running: false, paused: at.clone() });
    });
    nowhere();
    if let (Some(file), Some(line)) = (at["file"].as_str().filter(|f| !f.is_empty()).map(String::from), at["line"].as_u64().filter(|n| *n > 0)) {
        spawn_local(async move {
            app::go_to_now(&file, line as usize).await;
            // it may have gone on meanwhile
            if with(|d| d.session.as_ref().is_some_and(|s| !s.running && s.paused["file"] == file.as_str() && s.paused["line"] == line)) {
                for v in editor::views_of(&file) {
                    v.set_exec(Some(line as usize));
                }
            }
        });
    }
    if !app::panel_shows("debug") {
        app::show_panel("debug");
    }
    draw();
    if app::truthy(&at["crashed"]) {
        app::toast(text(&at, "reason"), "error", 10000);
    }
}

pub fn init() {
    app::add_panel("debug", "Debug", |root| {
        let panel = div("dbg");
        root.add(&panel);
        with(|d| d.panel = Some(panel));
        draw();
    });
    spawn_local(async {
        let saved = app::remembered("debug.breakpoints", json!({})).await;
        for (file, lines) in saved.as_object().into_iter().flatten() {
            let lines: Vec<u32> = lines.as_array().into_iter().flatten().filter_map(|n| Some(n.as_u64()? as u32)).collect();
            if lines.is_empty() || of_file(file).is_some() {
                continue;
            }
            for v in editor::views_of(file) {
                v.set_breakpoints(lines.clone());
            }
            app::send("dbg.setBreakpoints", json!({ "file": file, "lines": lines }));
            with(|d| d.breakpoints.push((file.clone(), lines)));
        }
        let watches = app::remembered("debug.watches", json!([])).await;
        let watches: Vec<String> = watches.as_array().into_iter().flatten().filter_map(|w| w.as_str().map(String::from)).collect();
        app::send("dbg.setWatches", json!({ "list": watches }));
        with(|d| d.watches = watches);
        // a session from before a reload
        if let Ok(s) = app::call("dbg.state", json!({})).await
            && s["active"] == true
        {
            with(|d| d.session = Some(Session { running: s["running"] == true, paused: Value::Null }));
            if !s["paused"].is_null() {
                paused(s["paused"].clone());
            }
        }
        draw();
    });

    on_window("cpw-breakpoints", |e| {
        let d = app::from_js(&app::get(&e, "detail"));
        breakpoints_are(text(&d, "file"), d["lines"].as_array().into_iter().flatten().filter_map(|n| Some(n.as_u64()? as u32)).collect());
    });
    on_window("cpw-editor-opened", |e| {
        let Some(file) = app::get(&app::get(&e, "detail"), "file").as_string() else { return };
        let exec = with(|d| d.session.as_ref().filter(|s| !s.running && s.paused["file"] == file.as_str()).and_then(|s| s.paused["line"].as_u64()));
        for v in editor::views_of(&file) {
            if let Some(lines) = of_file(&file) {
                v.set_breakpoints(lines);
            }
            if let Some(n) = exec {
                v.set_exec(Some(n as usize));
            }
        }
    });

    app::on("dbg.started", |d| {
        with(|s| {
            s.session = Some(Session { running: true, paused: Value::Null });
            s.values.clear();
            s.changed.clear();
        });
        status(&format!("Debugging {}", text(&d, "target")));
        draw();
    });
    app::on("dbg.running", |_| {
        if with(|d| d.session.as_mut().map(|s| s.running = true).is_some()) {
            nowhere();
            status("Debugging: running…");
            draw();
        }
    });
    app::on("dbg.paused", paused);
    app::on("dbg.ended", |d| {
        with(|s| s.session = None);
        nowhere();
        app::status("debug", "", Status::default());
        let said = text(&d, "message");
        if !said.is_empty() {
            app::toast(said, if d["code"].as_i64().unwrap_or(0) == 0 { "info" } else { "error" }, 6000);
        }
        draw();
    });
    app::on("dbg.error", |d| app::toast(&format!("Debugger: {}", text(&d, "message")), "error", 8000));

    app::command("debug.start", "Debug: start (builds, then stops at your breakpoints or at main)", &["Ctrl+Shift+D"], false, start);
    app::command_when("debug.continue", "Debug: continue", "F5", is_paused, || go_on("continue"));
    app::command_when("debug.next", "Debug: step over", "F10", is_active, || go_on("next"));
    app::command_when("debug.step", "Debug: step into", "F11", is_active, || go_on("step"));
    app::command_when("debug.finish", "Debug: step out", "Shift+F11", is_active, || go_on("finish"));
    app::command_when("debug.toCursor", "Debug: run to the cursor", "Ctrl+F10", is_paused, to_cursor);
    app::command_when("debug.stop", "Debug: stop", "Shift+F5", is_active, || ask("dbg.stop"));
    app::command("debug.toggle", "Add or remove a breakpoint on this line", &["Ctrl+F8"], false, || async {
        if let Some(v) = editor::active() {
            v.toggle_breakpoint();
        }
        Ok(())
    });
    app::command("debug.clearAll", "Remove every breakpoint", &[], false, || async {
        for (file, _) in with(|d| d.breakpoints.clone()) {
            change_breakpoints(&file, vec![]);
        }
        Ok(())
    });
    app::command("debug.panel", "Debug panel", &[], false, || async {
        app::show_panel("debug");
        Ok(())
    });
}
