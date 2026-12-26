//! The profiler (backend/src/build/profile.rs): your program runs once, built
//! to be fast, and the backend notes where it is about a thousand times a
//! second. The panel lists the slowest lines and functions; the editor marks
//! each line with its share of the time (web/src/profdeco.js).

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{Value, json};

use crate::app::{self, Status};
use crate::coverage::as_input;
use crate::dom::{El, button, div, el, later, on_window, p, span};

#[derive(Default)]
struct Profile {
    /// The backend's answer
    last: Value,
    /// The sandbox's language, if it was the sandbox
    sandbox: Option<String>,
    /// What's written on the lines the panel lists
    text: HashMap<(String, usize), String>,
    panel: Option<El>,
}
thread_local!(static STATE: RefCell<Profile> = RefCell::default());

fn f(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn time(ms: f64) -> String {
    if ms >= 1000.0 { format!("{:.1} s", ms / 1000.0) } else { format!("{ms:.0} ms") }
}

fn percent(n: f64) -> String {
    if n >= 10.0 { format!("{:.0}%", n.round()) } else { format!("{n:.1}%") }
}

fn heat(own: f64) -> u8 {
    u8::from(own >= 1.0) + u8::from(own >= 8.0) + u8::from(own >= 25.0)
}

/// "42% of the time is spent on this line; of that, in malloc (30%)"
fn describe(line: &Value) -> String {
    let (own, all) = (f(line, "own"), f(line, "all"));
    let mut parts = vec![];
    if own > 0.0 {
        parts.push(format!("{} of the time is spent on this line", percent(own)));
    }
    let calls: Vec<String> = list(line, "calls").iter().map(|c| format!("{} ({})", c[0].as_str().unwrap_or(""), percent(c[1].as_f64().unwrap_or(0.0)))).collect();
    if !calls.is_empty() {
        parts.push(format!("of that, in {}", calls.join(", ")));
    }
    if all - own >= 0.5 {
        parts.push(format!("{} with your functions it calls", percent(all)));
    }
    parts.join("; ")
}

/// File, line and numbers, for every line with at least half a percent
fn lines(r: &Value) -> Vec<(String, usize, Value)> {
    let of = |file: &Value| {
        let name = text(file, "file").to_string();
        file["lines"].as_object().cloned().unwrap_or_default().into_iter().filter_map(move |(n, l)| Some((name.clone(), n.parse().ok()?, l)))
    };
    list(r, "files").iter().flat_map(of).filter(|l| f(&l.2, "own") >= 0.5).collect()
}

fn mark() {
    let (files, sandbox) = STATE.with_borrow(|st| {
        let files = if st.last["few"] == true { &[] } else { list(&st.last, "files") };
        (files.iter().map(|f| (text(f, "file").to_string(), f["lines"].clone())).collect::<serde_json::Map<_, _>>(), st.sandbox.clone())
    });
    let first = STATE.with_borrow(|st| if st.last["few"] == true { Value::Null } else { st.last["files"][0]["lines"].clone() });
    app::mark_profile(&files.into(), sandbox.as_deref(), &first);
}

struct Row<'a> {
    numbers: &'a Value,
    title: String,
    code: bool,
    name: String,
    place: String,
    file: String,
    line: usize,
}

fn row(r: Row) -> El {
    let (own, all) = (f(r.numbers, "own"), f(r.numbers, "all"));
    let width = |class: &str, n: f64| span(class, "").attr("style", &format!("width:{n}%"));
    let row = el("button").attr("type", "button").class("list-row prof-row").tip(&r.title).kid((
        el("span").class(&format!("prof-bar heat-{}", heat(own))).kid((width("prof-all", all), width("prof-own", own))),
        span("cov-pct", &percent(own)),
        span(if r.code { "mono prof-code" } else { "" }, &r.name),
        span("muted small prof-where", &r.place),
    ));
    row.click(move || {
        if STATE.with_borrow(|st| st.sandbox.is_some()) { app::go_to_sandbox(r.line) } else { app::go_to(&r.file, Some(r.line)) }
    })
}

fn draw() {
    STATE.with_borrow(|st| {
        let Some(panel) = &st.panel else { return };
        panel.clear();
        let r = &st.last;
        if r.is_null() {
            panel.add((
                p("The profiler shows where the time goes. It builds your program the way you'd ship it (optimised, no sanitizers), runs it once and looks where it is about a thousand times a second: a line that's often there is a line that takes long. Measure before you make something faster: it's rarely the line you'd guess. In a loop, take the \"for\" and the lines in it together: the processor sometimes puts a slow step down to the line next to it.").class("pad muted"),
                div("pad").kid(button("btn", "Run the profiler").click(|| app::run("profile.run"))),
            ));
            return;
        }
        let (target, cpu) = (text(r, "target"), f(r, "cpuMs"));
        let again = button("btn small", "Run again").click(|| app::run("profile.run"));
        let drop = button("btn small", "Clear").click(|| app::run("profile.clear"));
        if r["few"] == true {
            let used = if cpu > 0.0 { format!("It used {} of processor time.", time(cpu)) } else { "It used hardly any processor time.".into() };
            panel.add((
                div("cov-head").kid((span("cov-total", &format!("{target}: too quick to measure")), span("grow", ""), again, drop)),
                p(&format!("{used} Time spent waiting (for input, a file, a sleep) doesn't count. Give it more to do: a bigger input, or the slow part in a loop. A second or so is plenty.")).class("pad muted"),
            ));
            return;
        }
        let ended = if app::truthy(&r["tooLong"]) { ", stopped after 20 s" } else if app::truthy(&r["stopped"]) { ", until you stopped it" } else { "" };
        let elsewhere = if f(r, "elsewhere") >= 1.0 { format!("; {} outside your code", percent(f(r, "elsewhere"))) } else { String::new() };
        panel.add(div("cov-head").kid((span("cov-total", &format!("{target}: {}", time(cpu))), span("muted small", &format!("processor time, {} looks at it{ended}{elsewhere}", r["samples"])), span("grow", ""), again, drop)));
        let mut slow = lines(r);
        slow.sort_by(|a, b| f(&b.2, "own").total_cmp(&f(&a.2, "own")));
        slow.truncate(40);
        let line_rows: Vec<El> = slow
            .into_iter()
            .map(|(file, line, numbers)| {
                let code = st.text.get(&(file.clone(), line)).map(|t| t.trim()).filter(|t| !t.is_empty()).map_or_else(|| format!("line {line}"), String::from);
                let calls = numbers["calls"][0][0].as_str().map_or(String::new(), |c| format!(", in {c}"));
                let place = format!("{}:{line}{calls}", file.rsplit('/').next().unwrap_or(""));
                row(Row { numbers: &numbers, title: describe(&numbers), code: true, name: code, place, file, line })
            })
            .collect();
        let functions: Vec<El> = list(r, "functions")
            .iter()
            .filter(|x| f(x, "all") >= 0.5)
            .map(|x| {
                let (name, own, all) = (text(x, "name").to_string(), f(x, "own"), f(x, "all"));
                let place = if all - own >= 0.5 { format!("{} with what it calls", percent(all)) } else { String::new() };
                let title = format!("{name}: {} of the time in it, {} with your functions it calls", percent(own), percent(all));
                row(Row { numbers: x, title, code: false, name, place, file: text(x, "file").into(), line: f(x, "line") as usize })
            })
            .collect();
        let column = |title: &str, rows: Vec<El>| div("prof-col").kid((div("pane-title").kid(title), rows));
        panel.add(div("prof-cols").kid((column("Slowest lines", line_rows), column("Slowest functions", functions))));
    });
}

fn can_profile(file: &str) -> bool {
    file.rsplit_once('.').is_some_and(|(_, ext)| ["c", "cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "rs"].contains(&&*ext.to_lowercase()))
}

async fn run() -> Result<(), String> {
    let sandbox = app::sandbox().filter(|_| app::active_tab().as_deref() == Some("sandbox"));
    let file = app::cursor().map(|c| c.file).filter(|f| can_profile(f));
    let what = match (&sandbox, &file) {
        (Some(sb), _) => format!("sandbox.{}", sb.lang),
        (None, Some(f)) => f.clone(),
        _ => {
            app::toast("Open a .c, .cpp or .rs file (or the sandbox) to profile", "error", 6000);
            return Ok(());
        }
    };
    let key = format!("profile.input:{what}");
    let before = app::remembered(&key, json!("")).await;
    let hint = "Remembered for this file. Give it enough to do: a second or so says the most.";
    let Some(typed) = app::prompt("Profiler: one run of the program", "What it reads on standard input (leave empty if nothing)", before.as_str().unwrap_or(""), "", hint).await else { return Ok(()) };
    app::remember(&key, &json!(typed));
    let input = as_input(&typed);
    let got = if let Some(sb) = &sandbox {
        app::start_run("Profiler: building with optimisation on, and running");
        app::call("profile.run", json!({ "source": sb.source, "lang": sb.lang, "compiler": sb.compiler, "std": sb.std, "input": input })).await.inspect(|r| {
            let build = if r["build"].is_object() { &r["build"] } else { r };
            let mut result = build.clone();
            result["problems"] = list(r, "problems").into();
            result["stopped"] = (r["ok"] != true && app::truthy(&build["stopped"])).into();
            app::finish_run(&result, "Profiled", Some("Profiler: it doesn't build"));
        })
    } else {
        app::with_target("profile.run", json!({ "input": input })).await
    };
    let r = match got {
        Ok(r) => r,
        Err(e) => {
            app::finish_run(&json!({ "code": 1, "problems": [] }), "", Some("Profiler: see the message"));
            app::toast(&e, "error", 9000);
            return Ok(());
        }
    };
    if r["ok"] != true {
        return Ok(());
    }
    let mut written: HashMap<(String, usize), String> = HashMap::new();
    let mut sources: HashMap<String, Vec<String>> = HashMap::new();
    for (file, line, _) in lines(&r) {
        if !sources.contains_key(&file) {
            let source = match &sandbox {
                Some(sb) => sb.source.clone(),
                None => app::call("files.read", json!({ "file": file })).await.map_or(String::new(), |x| text(&x, "text").into()),
            };
            sources.insert(file.clone(), source.lines().map(String::from).collect());
        }
        if let Some(l) = sources[&file].get(line.wrapping_sub(1)) {
            written.insert((file, line), l.clone());
        }
    }
    let top = &r["functions"][0];
    let slowest = if r["few"] == true || top.is_null() { String::new() } else { format!("Slowest: {} {}", text(top, "name"), percent(f(top, "own"))) };
    STATE.with_borrow_mut(|st| (st.last, st.sandbox, st.text) = (r, sandbox.map(|sb| sb.lang), written));
    mark();
    draw();
    app::show_panel("profiler");
    app::status("profile", &slowest, Status { order: 26, left: true, title: "Click for the Profiler panel", panel: Some("profiler"), ..Default::default() });
    Ok(())
}

pub fn init() {
    app::add_panel("profiler", "Profiler", |tab| {
        let panel = div("coverage");
        tab.add(&panel);
        STATE.with_borrow_mut(|st| st.panel = Some(panel));
        draw();
    });
    on_window("cpw-editor-opened", |_| later(0, mark));
    app::command("profile.run", "Profiler: which lines take the time", &["Alt+F10"], false, run);
    app::command("profile.clear", "Profiler: clear the marks", &[], false, || async {
        STATE.with_borrow_mut(|st| (st.last, st.sandbox) = (Value::Null, None));
        mark();
        draw();
        app::status("profile", "", Status::default());
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_words() {
        assert_eq!([percent(42.4), percent(9.96), percent(0.5)], ["42%", "10.0%", "0.5%"]);
        assert_eq!([time(1500.0), time(80.2)], ["1.5 s", "80 ms"]);
        assert_eq!([heat(0.9), heat(1.0), heat(8.0), heat(25.0)], [0, 1, 2, 3]);
        assert_eq!(describe(&json!({ "own": 42.0, "all": 60.0, "calls": [["malloc", 30.0]] })), "42% of the time is spent on this line; of that, in malloc (30%); 60% with your functions it calls");
    }

    #[test]
    fn slow_lines() {
        let r = json!({ "files": [{ "file": "/a.c", "lines": { "3": { "own": 50.0 }, "9": { "own": 0.2 } } }] });
        assert_eq!(lines(&r).iter().map(|l| (&*l.0, l.1)).collect::<Vec<_>>(), [("/a.c", 3)]);
    }
}
