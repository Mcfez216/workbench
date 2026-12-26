//! The Stop button: whatever is running (a build, tests, your program in its
//! terminal, the debugger), one click ends it. Your own shells are left
//! alone. The backend asks first, as Ctrl+C does, and after two seconds it
//! insists.

use std::cell::RefCell;
use std::collections::HashSet;

use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlElement;

use crate::app::{self, Status};
use crate::dom::document;

#[derive(Default)]
struct Running {
    /// Builds and tools: what the backend calls them, and their titles
    runs: Vec<(String, String)>,
    /// Your programs' terminals
    programs: Vec<(String, String)>,
    debugging: bool,
    /// The programs you stopped: said so when they end
    asked: HashSet<String>,
}

thread_local!(static RUNNING: RefCell<Running> = RefCell::default());

impl Running {
    fn names(&self) -> Vec<String> {
        self.runs.iter().chain(&self.programs).map(|(_, title)| title.clone()).chain(self.debugging.then(|| "the debugger".into())).collect()
    }
}

/// A name for the backend's ids, which are numbers or text
fn id(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from)
}

/// "run: spin" is spin
fn program(title: &Value) -> String {
    let t = title.as_str().unwrap_or("");
    t.split_once(": ").filter(|(kind, _)| !kind.contains(':')).map_or(t, |(_, name)| name).into()
}

fn add(list: &mut Vec<(String, String)>, id: String, title: String) {
    list.retain(|(i, _)| *i != id);
    list.push((id, title));
}

fn change(f: impl FnOnce(&mut Running)) {
    let what = RUNNING.with_borrow_mut(|r| {
        f(r);
        r.names()
    });
    let Some(b) = document().query_selector(".toolbar-main [data-cmd=\"build.stop\"]").ok().flatten() else { return };
    let _ = b.toggle_attribute_with_force("disabled", what.is_empty());
    let _ = b.class_list().toggle_with_force("running", !what.is_empty());
    let tip = if what.is_empty() { "Stop: nothing is running (Ctrl+F2)".into() } else { format!("Stop {} (Ctrl+F2)", what.join(", ")) };
    b.unchecked_ref::<HtmlElement>().set_title(&tip);
}

async fn stop() -> Result<(), String> {
    let (what, builds, programs, debugging) = RUNNING.with_borrow_mut(|r| {
        r.asked = r.programs.iter().map(|p| p.0.clone()).collect();
        (r.names(), !r.runs.is_empty(), r.asked.clone(), r.debugging)
    });
    if what.is_empty() {
        app::toast("Nothing is running", "info", 3500);
        return Ok(());
    }
    // all of them asked at once
    if builds {
        app::send("build.cancel", json!({}));
    }
    for id in programs {
        app::send("pty.stop", json!({ "id": id }));
    }
    if debugging {
        app::send("dbg.stop", json!({}));
    }
    app::toast(&format!("Stopping {}", what.join(", ")), "info", 3500);
    Ok(())
}

pub fn init() {
    app::on("build.start", |d| {
        let title = d["title"].as_str().or(d["command"].as_str()).unwrap_or("").to_string();
        change(|r| add(&mut r.runs, id(&d["runId"]), title));
    });
    app::on("build.done", |d| change(|r| r.runs.retain(|(i, _)| *i != id(&d["runId"]))));
    app::on("pty.opened", |d| {
        if d["program"] == true {
            change(|r| add(&mut r.programs, id(&d["id"]), program(&d["title"])));
        }
    });
    for ended in ["pty.over", "pty.exit", "pty.closed"] {
        app::on(ended, |d| {
            let which = id(&d["id"]);
            let mut stopped = None;
            change(|r| {
                if r.asked.remove(&which) {
                    stopped = Some(r.programs.iter().find(|p| p.0 == which).map_or_else(|| "it".into(), |p| p.1.clone()));
                }
                r.programs.retain(|p| p.0 != which);
            });
            if let Some(name) = stopped {
                app::status("build", &format!("Stopped {name}"), Status { order: 30, panel: Some("terminal"), ..Default::default() });
            }
        });
    }
    app::on("dbg.started", |_| change(|r| r.debugging = true));
    app::on("dbg.ended", |_| change(|r| r.debugging = false));
    app::command("build.stop", "Stop what's running (a build, a program, the debugger)", &["Ctrl+F2"], true, stop);
    change(|_| {});
    // what was running before the window was reloaded
    spawn_local(async {
        for r in app::call("build.running", json!({})).await.iter().flat_map(|l| l.as_array()).flatten() {
            change(|now| add(&mut now.runs, id(&r["runId"]), r["title"].as_str().unwrap_or("").into()));
        }
        for t in app::call("pty.list", json!({})).await.iter().flat_map(|l| l.as_array()).flatten().filter(|t| t["program"] == true) {
            change(|now| add(&mut now.programs, id(&t["id"]), program(&t["title"])));
        }
        if app::call("dbg.state", json!({})).await.is_ok_and(|s| s["active"] == true) {
            change(|now| now.debugging = true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_programs() {
        for (title, name) in [("run: spin", "spin"), ("spin", "spin"), ("gdb: a: b", "a: b")] {
            assert_eq!(program(&json!(title)), name);
        }
        assert_eq!((id(&json!("7")), id(&json!(7))), ("7".into(), "7".into()));
    }
}
