//! Coverage (backend/src/learn/coverage.rs): which lines ran. In a CMake
//! project, what your tests reach (a separate build-coverage/ folder); for a
//! lone file, one run of the program. The Coverage panel lists the files,
//! least covered first; the editor marks each line (green: ran, with how
//! often; red: never).

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::app::{self, Status, s};
use crate::dom::{El, button, div, el, later, on_window, p, span};

#[derive(Default)]
struct Coverage {
    last: Value,
    panel: Option<El>,
}
thread_local!(static STATE: RefCell<Coverage> = RefCell::default());

fn n(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// What a run reads, as you typed it: \n is a new line, and it ends in one
pub fn as_input(typed: &str) -> String {
    let mut input = typed.replace("\\n", "\n");
    if !input.is_empty() && !input.ends_with('\n') {
        input.push('\n');
    }
    input
}

/// The marks in the editors that are open
fn mark() {
    let files = STATE.with_borrow(|st| st.last["files"].as_array().into_iter().flatten().map(|f| (f["file"].as_str().unwrap_or("").to_string(), f["lines"].clone())).collect::<serde_json::Map<_, _>>());
    app::mark_coverage(&files.into());
}

fn draw() {
    STATE.with_borrow(|st| {
        let Some(panel) = &st.panel else { return };
        panel.clear();
        if st.last.is_null() {
            panel.add((
                p("Coverage shows which lines of your code ran. In a CMake project it runs your tests (F7's tests) in a separate build-coverage/ folder: the red lines are what no test reaches. For a single file, it runs the program once. Build → Coverage, or the button:").class("pad muted"),
                div("pad").kid(button("btn", "Run with coverage").click(|| app::run("coverage.run"))),
            ));
            return;
        }
        let how = if st.last["kind"] == "project" { "running the tests" } else { "one run of the program" };
        panel.add(div("cov-head").kid((
            span("cov-total", &format!("{}% of lines ran", st.last["percent"])),
            span("muted small", &format!(" ({} of {}, {how})", n(&st.last, "covered"), n(&st.last, "total"))),
            app::truthy(&st.last["testsFailed"]).then(|| span("sev-error small", "  Some tests failed: see Problems.")),
            span("grow", ""),
            button("btn small", "Run again").click(|| app::run("coverage.run")),
            button("btn small", "Clear").click(|| app::run("coverage.clear")),
        )));
        let list = div("cov-list");
        let files = st.last["files"].as_array().map_or(&[][..], Vec::as_slice);
        for f in files {
            let file = f["file"].as_str().unwrap_or("").to_string();
            let (folder, name) = file.rsplit_once('/').unwrap_or(("", &file));
            let never = n(f, "total").saturating_sub(n(f, "covered"));
            let row = el("button").attr("type", "button").class("list-row cov-row").tip(&file).kid((
                el("span").class("cov-bar").kid(span("cov-fill", "").attr("style", &format!("width:{}%", f["percent"]))),
                span("cov-pct", &format!("{}%", f["percent"])),
                el("span").kid(name),
                span("muted small grow path", &app::path_text(folder)),
                span("muted small", &format!("{never} line{} never ran", s(never))),
            ));
            list.add(row.click(move || app::go_to(&file, None)));
        }
        if files.is_empty() {
            list.add(p("No lines of your own code were measured.").class("pad muted"));
        }
        panel.add(list);
    });
}

fn clear() {
    STATE.with_borrow_mut(|st| st.last = Value::Null);
    mark();
    draw();
    app::status("coverage", "", Status::default());
}

fn measured(file: &str) -> bool {
    file.rsplit_once('.').is_some_and(|(_, ext)| ["c", "cc", "cpp", "cxx", "h", "hh", "hpp", "hxx"].contains(&&*ext.to_lowercase()))
}

async fn run() -> Result<(), String> {
    let Some(file) = app::cursor().map(|c| c.file).filter(|f| measured(f)) else {
        app::toast("Open a .c or .cpp file (in a CMake project, coverage runs its tests)", "error", 6000);
        return Ok(());
    };
    app::run_and_wait("file.saveAll").await;
    let root = app::call("cmake.root", json!({ "file": file })).await?;
    let project = !root["root"].is_null();
    let mut input = String::new();
    if !project || root["kind"] == "cargo" {
        let key = format!("coverage.input:{file}");
        let before = app::remembered(&key, json!("")).await;
        let hint = "Remembered for this file. Run it again with different input to reach other lines.";
        let Some(typed) = app::prompt("Coverage: one run of the program", "What it reads on standard input (leave empty if nothing)", before.as_str().unwrap_or(""), "", hint).await else { return Ok(()) };
        app::remember(&key, &json!(typed));
        input = as_input(&typed);
    }
    app::start_run(if project { "Coverage: building build-coverage/ and running the tests" } else { "Coverage: building and running" });
    let r = match app::call("coverage.run", json!({ "file": file, "input": input })).await {
        Ok(r) => r,
        Err(e) => {
            app::finish_run(&json!({ "code": 1, "problems": [] }), "", Some(&e));
            app::toast(&e, "error", 8000);
            return Ok(());
        }
    };
    if r["ok"] != true {
        app::finish_run(&r, "", Some("Coverage: it doesn't build"));
        return Ok(());
    }
    let percent = r["percent"].to_string();
    let problems = r["problems"].as_array().cloned().unwrap_or_default();
    app::finish_run(&json!({ "code": 0, "problems": problems }), &format!("Coverage: {percent}% of lines ran"), None);
    STATE.with_borrow_mut(|st| st.last = r);
    mark();
    draw();
    app::show_panel("coverage");
    let title = "Lines that ran. Click for the Coverage panel.";
    app::status("coverage", &format!("Coverage {percent}%"), Status { order: 25, left: true, title, panel: Some("coverage"), ..Default::default() });
    Ok(())
}

pub fn init() {
    app::add_panel("coverage", "Coverage", |tab| {
        let panel = div("coverage");
        tab.add(&panel);
        STATE.with_borrow_mut(|st| st.panel = Some(panel));
        draw();
    });
    on_window("cpw-editor-opened", |_| later(0, mark));
    app::command("coverage.run", "Coverage: which lines ran (tests in a CMake project, one run for a file)", &[], false, run);
    app::command("coverage.clear", "Coverage: clear the marks", &[], false, || async {
        clear();
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_run_reads() {
        assert_eq!([as_input(""), as_input("1 2"), as_input("1\\n2\\n")], ["", "1 2\n", "1\n2\n"]);
        assert!(measured("/a/b.CPP") && measured("x.h") && !measured("x.rs") && !measured("c"));
    }
}
