//! The judge (Phase 5): sample cases for a competitive-programming solution,
//! run the way Codeforces would run them. Paste the sample input and expected
//! output from the problem page, F8, and every case comes back AC (accepted),
//! WA (wrong answer), TLE (too slow), RE (crashed) or RAN (no expected output
//! to compare with).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlButtonElement, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::app::{self, Tab};
use crate::dom::{El, button, div, el, later, link_to, p, span};

fn verdict(v: &str) -> &'static str {
    match v {
        "AC" => "Accepted",
        "WA" => "Wrong answer",
        "TLE" => "Time limit exceeded",
        "RE" => "Runtime error",
        "OLE" => "Too much output",
        _ => "Ran (nothing to compare with)",
    }
}

fn first_difference(out: &str, expected: &str) -> String {
    let (mut a, mut b) = (out.split_whitespace(), expected.split_whitespace());
    let quoted = |t: Option<&str>, none: &str| t.map_or_else(|| none.into(), |t| json!(t).to_string());
    for i in 1.. {
        match (a.next(), b.next()) {
            (None, None) => break,
            (x, y) if x == y => {}
            (x, y) => return format!("token {i}: got {}, expected {}", quoted(x, "nothing"), quoted(y, "nothing more")),
        }
    }
    String::new()
}

struct Judge {
    file: RefCell<Option<String>>,
    /// Input and expected output
    cases: RefCell<Vec<(String, String)>>,
    name: El,
    limit: El,
    run: El,
    summary: El,
    list: El,
    /// Typing saves half a second after the last key
    typed: Cell<u32>,
}
thread_local!(static OPEN: RefCell<Option<Rc<Judge>>> = const { RefCell::new(None) });

fn one_empty() -> Vec<(String, String)> {
    vec![Default::default()]
}

impl Judge {
    fn new() -> Rc<Judge> {
        Rc::new(Judge {
            file: RefCell::default(),
            cases: RefCell::default(),
            name: span("grow judge-file", ""),
            limit: el("input").class("field").attr("type", "number").attr("min", "100").attr("step", "100").attr("style", "width: 8ch").tip("Time limit per case, in milliseconds"),
            run: button("btn primary", "Run all").tip("Compile with -O2 and run every case (F8, or Ctrl+Enter)"),
            summary: div("judge-summary"),
            list: div("judge-cases"),
            typed: Cell::new(0),
        })
    }

    fn build(self: &Rc<Self>, tab: &El) {
        let me = || self.clone();
        let (run, add, keys, limit) = (me(), me(), me(), me());
        self.run.clone().click(move || run.start());
        let add = button("btn", "Add case").click(move || {
            add.cases.borrow_mut().push(Default::default());
            add.save();
            add.draw(&[]);
            if let Some(input) = add.list.find(".judge-case:last-child textarea") {
                let _ = input.focus();
            }
        });
        let this = me();
        let current = button("btn", "Use current file").tip("Judge the file you have open instead").click(move || match app::cursor() {
            Some(c) => spawn_local(this.clone().load_or_say(Some(c.file))),
            None => app::toast("Open the solution file in a tab first", "info", 3500),
        });
        let new = button("btn", "New problem...").tip("A new solution file from cp/template.cpp (or template.c, in C)").click(|| app::run("judge.new"));
        self.limit.clone().on("change", move |_: Event| limit.save());
        tab.add(div("page judge").kid((
            div("toolbar").kid((&self.name, el("label").class("muted").kid(("limit ", &self.limit, " ms")), &self.run, add, current, new)),
            &self.summary,
            &self.list,
            p("Output is compared token by token, the way judges do it: spacing and line breaks don't matter, numbers with a decimal point may differ by 1e-6. Compiled with -O2 and no sanitizers (gcc for .c files, g++ for .cpp, rustc -O for .rs), like a judge; run it with Ctrl+F9 to get the sanitizers (or, in Rust, the debug build's checks).").class("muted small"),
        )));
        tab.clone().on("keydown", move |e: KeyboardEvent| {
            if e.key() == "Enter" && e.ctrl_key() {
                e.prevent_default();
                keys.start();
            }
        });
    }

    fn time_limit(&self) -> f64 {
        self.limit.is::<HtmlInputElement>().value().parse().unwrap_or(0.0)
    }

    fn all_cases(&self) -> Value {
        self.cases.borrow().iter().map(|(input, expected)| json!({ "input": input, "expected": expected })).collect()
    }

    fn save(self: &Rc<Self>) {
        let (turn, me) = (self.typed.get() + 1, self.clone());
        self.typed.set(turn);
        // for the file it's about now, even if you go on to another
        let file = self.file.borrow().clone();
        later(500, move || {
            if me.typed.get() == turn && file.is_some() && *me.file.borrow() == file {
                app::send("cp.saveCases", json!({ "file": file, "cases": me.all_cases(), "timeLimitMs": me.time_limit() }));
            }
        });
    }

    async fn load(self: Rc<Self>, file: Option<String>) -> Result<(), String> {
        self.file.replace(file.clone());
        self.summary.clear();
        self.name.clear();
        let mut cases = vec![];
        if let Some(f) = file {
            let there = f.clone();
            self.name.add(link_to(&app::path_text(&f), move || {
                let f = there.clone();
                spawn_local(async move { drop(app::open_file(&f).await) });
            }));
            app::remember("judge.last", &json!(f));
            let d = app::call("cp.cases", json!({ "file": f })).await?;
            if self.file.borrow().as_ref() != Some(&f) {
                return Ok(());
            }
            let text = |c: &Value, k: &str| c[k].as_str().unwrap_or("").to_string();
            cases = d["cases"].as_array().into_iter().flatten().map(|c| (text(c, "input"), text(c, "expected"))).collect();
            self.limit.is::<HtmlInputElement>().set_value(&d["timeLimitMs"].to_string());
        } else {
            self.name.add("No solution file: open one, or start a new problem.");
        }
        self.cases.replace(if cases.is_empty() { one_empty() } else { cases });
        self.draw(&[]);
        Ok(())
    }

    async fn load_or_say(self: Rc<Self>, file: Option<String>) {
        if let Err(e) = self.load(file).await {
            app::toast(&e, "error", 6000);
        }
    }

    fn start(self: &Rc<Self>) {
        let me = self.clone();
        spawn_local(async move {
            if let Err(e) = me.judge().await {
                app::finish_run(&json!({ "code": 1, "problems": [] }), "", Some("Judge: it didn't run"));
                app::toast(&e, "error", 6000);
            }
        });
    }

    async fn judge(self: Rc<Self>) -> Result<(), String> {
        let Some(file) = self.file.borrow().clone() else {
            app::toast("Open a solution file first", "info", 3500);
            return Ok(());
        };
        app::save_if_changed(&file).await?;
        app::start_run("Judge");
        let busy = self.run.is::<HtmlButtonElement>();
        busy.set_disabled(true);
        let r = app::call("cp.judge", json!({ "file": file, "cases": self.all_cases(), "timeLimitMs": self.time_limit() })).await;
        busy.set_disabled(false);
        let r = r?;
        self.summary.clear();
        if r["compiled"] != true {
            app::finish_run(&json!({ "code": 1, "problems": r["problems"] }), "", Some("Judge: compile error"));
            self.summary.add((span("verdict v-CE", "CE"), " Compile error: see Problems"));
            self.draw(&[]);
            return Ok(());
        }
        let results = r["results"].as_array().map_or(&[][..], Vec::as_slice);
        let count = |v: &str| results.iter().filter(|x| x["verdict"] == v).count();
        let (ac, judged) = (count("AC"), results.len() - count("RAN"));
        let title = if judged > 0 { format!("Judge: {ac}/{judged} accepted") } else { "Judge: ran".into() };
        app::finish_run(&json!({ "code": 0, "problems": r["problems"], "note": r["note"] }), &title, None);
        let worst = ["RE", "TLE", "OLE", "WA", "AC"].into_iter().find(|v| count(v) > 0).unwrap_or("RAN");
        let said = if judged > 0 { format!("{ac} of {judged} cases accepted") } else { "no expected output given".into() };
        let slowest = results.iter().filter_map(|x| x["ms"].as_u64()).max().unwrap_or(0);
        self.summary.add((span(&format!("verdict v-{worst}"), worst), format!(" {said} · slowest {slowest} ms of {}", r["timeLimitMs"])));
        self.draw(results);
        let near = ScrollIntoViewOptions::new();
        near.set_block(ScrollLogicalPosition::Nearest);
        self.summary.scroll_into_view_with_scroll_into_view_options(&near);
        Ok(())
    }

    fn draw(self: &Rc<Self>, results: &[Value]) {
        self.list.clear();
        for (i, (input, expected)) in self.cases.borrow().iter().enumerate() {
            self.list.add(self.card(i, input, expected, results.get(i)));
        }
    }

    fn card(self: &Rc<Self>, i: usize, input: &str, expected: &str, result: Option<&Value>) -> El {
        let field = |hint: &str, value: &str, set: fn(&mut (String, String), String)| {
            let t = el("textarea").class("field mono").attr("rows", "5").attr("spellcheck", "false").attr("placeholder", hint);
            let (area, me) = (t.is::<HtmlTextAreaElement>(), self.clone());
            area.set_value(value);
            t.on("input", move |_: Event| {
                if let Some(c) = me.cases.borrow_mut().get_mut(i) {
                    set(c, area.value());
                }
                me.save();
            })
        };
        let me = self.clone();
        let remove = button("btn small", "×").tip("Remove this case").click(move || {
            {
                let mut cases = me.cases.borrow_mut();
                cases.remove(i);
                if cases.is_empty() {
                    *cases = one_empty();
                }
            }
            me.save();
            me.draw(&[]);
        });
        let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
        let how = result.map(|r| text(r, "verdict"));
        let badge = how.as_ref().map(|v| (span(&format!("verdict v-{v}"), v).tip(verdict(v)), span("muted", &format!("{} ms", result.map_or(0, |r| r["ms"].as_u64().unwrap_or(0))))));
        let why = match (result, how.as_deref()) {
            (Some(r), Some("WA")) => span("muted small grow", &first_difference(&text(r, "output"), expected)),
            _ => span("grow", ""),
        };
        let labelled = |name: &str, field: El| el("label").class("stack").kid((span("muted small", name), field));
        let output = result.map(|r| {
            let ended = r["signal"].as_str().map_or_else(|| r["code"].to_string(), String::from);
            let title = if how.as_deref() == Some("RE") { format!("Output (exit {ended})") } else { "Output".into() };
            let (out, err) = (text(r, "output"), text(r, "stderr"));
            let errors = (!err.is_empty()).then(|| (span("muted small", "stderr"), el("pre").class("output o-err").kid(err)));
            div("judge-out").kid((span("muted small", &title), el("pre").class("output").kid(if out.is_empty() { "(nothing)".into() } else { out }), errors))
        });
        div(&how.as_ref().map_or_else(|| "judge-case".into(), |v| format!("judge-case v-{v}"))).kid((
            div("judge-head").kid((el("b").kid(format!("Case {}", i + 1)), badge, why, remove)),
            div("judge-io").kid((
                labelled("Input", field("Input (paste the sample input)", input, |c, v| c.0 = v)),
                labelled("Expected", field("Expected output", expected, |c, v| c.1 = v)),
            )),
            output,
        ))
    }
}

fn solution(file: &str) -> bool {
    file.rsplit_once('.').is_some_and(|(_, ext)| ["cpp", "cc", "cxx", "c", "rs"].contains(&ext))
}

/// For this file; else the one you're in, or the one you judged last
async fn open(file: Option<String>) -> Result<(), String> {
    let file = match file.or_else(|| app::cursor().map(|c| c.file).filter(|f| solution(f))) {
        Some(f) => Some(f),
        None => app::remembered("judge.last", Value::Null).await.as_str().map(String::from),
    };
    let before = OPEN.take().filter(|_| app::is_open("judge"));
    let new = before.is_none();
    let judge = before.unwrap_or_else(Judge::new);
    OPEN.set(Some(judge.clone()));
    let drawn = judge.clone();
    app::open_tab(Tab { id: "judge", kind: "judge", title: "Judge", again: Some("judge.open") }, move |tab| drawn.build(&tab), || {});
    if new || (file.is_some() && *judge.file.borrow() != file) {
        judge.load(file).await?;
    }
    Ok(())
}

async fn new_problem() -> Result<(), String> {
    let lang = app::language();
    let (label, ext) = match lang.as_str() {
        "c" => ("C", "c"),
        "rust" => ("Rust", "rs"),
        _ => ("C++", "cpp"),
    };
    let what = format!("A name for it (the file is cp/problems/<name>.{ext} in your workspace)");
    let name = app::prompt(&format!("New {label} problem"), &what, "", "cf-1850A", "Switch C / C++ / Rust on the toolbar (Ctrl+Shift+J) for another language.").await;
    let Some(name) = name.filter(|n| !n.is_empty()) else { return Ok(()) };
    let r = app::call("cp.newProblem", json!({ "name": name, "lang": lang })).await?;
    let file = r["file"].as_str().unwrap_or("");
    app::open_file(file).await?;
    open(Some(file.into())).await?;
    let from = r["from"].as_str().map(|f| f.rsplitn(3, '/').take(2).collect::<Vec<_>>());
    app::toast(&from.map_or_else(|| "Started from a built-in template".into(), |f| format!("Started from {}", f.into_iter().rev().collect::<Vec<_>>().join("/"))), "ok", 3500);
    Ok(())
}

pub fn init() {
    app::command("judge.open", "Judge: test a solution against sample cases", &["F8"], false, || async {
        let there = OPEN.with_borrow(Clone::clone).filter(|_| app::active_tab().as_deref() == Some("judge"));
        match there {
            Some(j) => j.start(),
            None => open(None).await?,
        }
        Ok(())
    });
    app::command("judge.new", "Judge: new problem from the template...", &[], false, new_problem);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_it_goes_wrong() {
        assert_eq!(first_difference("1 2\n3", "1  2 3\n"), "");
        assert_eq!(first_difference("1 x", "1 2"), "token 2: got \"x\", expected \"2\"");
        assert_eq!(first_difference("1", "1 2"), "token 2: got nothing, expected \"2\"");
        assert_eq!(first_difference("1 2", "1"), "token 2: got \"2\", expected nothing more");
    }

    #[test]
    fn solutions() {
        assert!(solution("/a/b.cpp") && solution("x.rs") && !solution("notes.md") && !solution("Makefile"));
    }
}
