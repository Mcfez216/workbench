//! The ownership view (backend/src/build/ownership.rs): every variable of a
//! Rust function gets a line down its side, for as long as it owns its value.
//! Where the line ends in an arrow the value moved, a striped line is lent
//! out, and each step says in words what happened. It's what the compiler
//! itself decided, not a guess. When the borrow checker says no, its own notes
//! on the lines instead.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlButtonElement, HtmlInputElement};

use crate::app::{self, Tab};
use crate::dom::{El, button, div, el, p, span};

/// What happens to a value on a line, and its sign. When a line has several,
/// the first of these is the one to show.
const SIGNS: [(&str, &str); 9] = [("moved", "→"), ("partly", "→"), ("dropped", "×"), ("replaced", "~"), ("created", "●"), ("cloned", "+"), ("exclusive", "&"), ("borrowed", "&"), ("copied", "=")];
const COLOURS: [&str; 6] = ["--syn-keyword", "--syn-string", "--syn-function", "--syn-number", "--syn-type", "--syn-preproc"];

fn has(state: &str) -> &'static str {
    match state {
        "owned" => "has its value",
        "moved" => "its value has moved away",
        "partly" => "part of its value has moved away",
        "maybe" => "may have its value or not: it depends which way the program went",
        _ => "not in use",
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}
fn number(v: &Value, key: &str) -> usize {
    v[key].as_u64().unwrap_or(0) as usize
}

/// What's true on a line: the last change at or before it
fn state_at(v: &Value, line: usize) -> Option<&Value> {
    if line < number(v, "line") {
        return None;
    }
    v["states"].as_object()?.iter().filter_map(|(n, s)| Some((n.parse::<usize>().ok()?, s))).filter(|(n, _)| *n <= line).max_by_key(|(n, _)| *n).map(|(_, s)| s)
}

/// `code` in the text
fn words(text: &str) -> Vec<El> {
    text.split('`').enumerate().map(|(i, part)| el(if i % 2 == 1 { "code" } else { "span" }).kid(part)).collect()
}

/// How wide the code's column is, in characters
fn width(lines: &[&str], most: usize) -> usize {
    lines.iter().map(|l| l.chars().count() + 2).max().unwrap_or(0).clamp(24, most)
}

fn code(lines: &[&str], n: usize) -> El {
    let line = lines.get(n - 1).filter(|l| !l.is_empty()).unwrap_or(&" ");
    el("code").class("own-code").html(&app::highlight(line, "rust"))
}

struct View {
    /// None is the sandbox
    file: RefCell<Option<String>>,
    sandbox: RefCell<Option<app::Sandbox>>,
    result: RefCell<Value>,
    hide_copies: Cell<bool>,
    /// Follow only this one: the function and which variable of it
    only: RefCell<Option<(String, usize)>>,
    label: El,
    again: El,
    status: El,
    body: El,
}
thread_local!(static OPEN: RefCell<Option<Rc<View>>> = const { RefCell::new(None) });

impl View {
    fn new() -> Rc<View> {
        Rc::new(View {
            file: RefCell::default(),
            sandbox: RefCell::default(),
            result: RefCell::default(),
            hide_copies: Cell::new(false),
            only: RefCell::default(),
            label: span("sb-file", ""),
            again: button("btn primary", "Look again"),
            status: div("viz-status muted small").attr("aria-live", "polite"),
            body: div("own-body"),
        })
    }

    fn build(self: &Rc<Self>, tab: &El) {
        let (me, hide) = (self.clone(), el("input").attr("type", "checkbox"));
        self.again.clone().click(move || spawn_local(me.clone().look()));
        let (me, tick) = (self.clone(), hide.is::<HtmlInputElement>());
        let hide = hide.on("change", move |_: Event| {
            me.hide_copies.set(tick.checked());
            me.draw();
        });
        tab.add((div("toolbar").kid((&self.label, &self.again, el("label").class("small").kid((hide, " Hide numbers and other copied types")))), &self.status, &self.body));
    }

    fn says(&self, text: &str) {
        self.status.set_text_content(Some(text));
    }

    async fn look(self: Rc<Self>) {
        let busy = self.again.is::<HtmlButtonElement>();
        busy.set_disabled(true);
        self.says("Asking the compiler...");
        let file = self.file.borrow().clone();
        let asked = if let Some(f) = &file {
            app::run_and_wait("file.saveAll").await;
            json!({ "file": f })
        } else {
            if let Some(now) = app::sandbox().filter(|sb| sb.lang == "rust") {
                self.sandbox.replace(Some(now));
            }
            self.sandbox.borrow().as_ref().map_or(Value::Null, |sb| json!({ "source": sb.source, "std": sb.std }))
        };
        match app::call("rust.ownership", asked).await {
            Ok(r) => {
                if r["ok"] != true && file.is_some() {
                    app::finish_run(&json!({ "code": 1, "problems": r["problems"] }), "", Some("Ownership: it doesn't compile"));
                }
                self.result.replace(r);
                self.draw();
            }
            Err(e) => {
                self.body.clear();
                self.says(&e);
            }
        }
        busy.set_disabled(false);
    }

    fn draw(self: &Rc<Self>) {
        self.body.clear();
        let r = self.result.borrow();
        if r.is_null() {
            return;
        }
        let lines: Vec<&str> = text(&r, "source").split('\n').collect();
        if r["ok"] != true {
            self.says(if app::truthy(&r["ownership"]) { "The compiler says no, and this is about ownership: read its notes from top to bottom." } else { "It doesn't compile yet, and not because of ownership. Fix this first:" });
            let errors = list(&r, "errors");
            self.body.add(errors.iter().map(|e| self.error(e, &lines)).collect::<Vec<_>>());
            if errors.is_empty() {
                self.body.add(p("The error is in another file: see Problems.").class("pad muted"));
            }
            return;
        }
        let functions: Vec<El> = list(&r, "functions").iter().filter_map(|f| self.function(f, &lines)).collect();
        self.says(if functions.is_empty() { "Nothing here has variables of its own to follow." } else { "Follow a line down: that's how long a variable has its value. Click a name to follow only that one." });
        if !functions.is_empty() {
            self.body.add(legend());
        }
        self.body.add(functions);
    }

    fn function(self: &Rc<Self>, f: &Value, lines: &[&str]) -> Option<El> {
        let name = text(f, "name");
        let hidden = |v: &Value| self.hide_copies.get() && v["kind"] == "copy";
        let shown: Vec<(usize, &Value)> = list(f, "variables").iter().enumerate().filter(|(_, v)| !hidden(v)).collect();
        let first = shown.iter().map(|(_, v)| number(v, "line")).min()?;
        let only = self.only.borrow().as_ref().filter(|o| o.0 == name).map(|o| o.1);
        let dim = |i: usize| if only.is_some_and(|o| o != i) { " dim" } else { "" };
        let colour = |i: usize| format!("--c:var({})", COLOURS[i % COLOURS.len()]);
        let (from, to) = (number(f, "line"), number(f, "end"));
        let part = lines.get(from.saturating_sub(1)..to.min(lines.len())).unwrap_or(&[]);
        let fn_box = el("section").class("own-fn").attr("style", &format!("--lanes:{};--code:{}ch", shown.len(), width(part, 64)));
        fn_box.add(el("h3").class("own-title").kid(name));
        let names = el("span").class("own-lanes");
        for &(i, v) in &shown {
            let kind = match text(v, "kind") {
                "owner" => "owns its value",
                "copy" => "a type that's copied, never moved",
                "shared" => "a reference: may look",
                _ => "a reference: may change what it points at",
            };
            let (me, this) = (self.clone(), name.to_string());
            let on = only == Some(i);
            let b = button(&format!("own-name{}{}", if on { " on" } else { "" }, dim(i)), text(v, "name")).attr("style", &colour(i)).attr("aria-pressed", if on { "true" } else { "false" });
            names.add(b.tip(&format!("{}: {} ({kind}). Click to follow only this one.", text(v, "name"), text(v, "type"))).click(move || {
                me.only.replace((!on).then(|| (this.clone(), i)));
                me.draw();
            }));
        }
        fn_box.add(div("own-row own-names").kid((el("span"), names, el("span"), el("span"))));
        for n in from.min(first).max(1)..=to {
            let here = |i: usize| list(f, "events").iter().filter(move |e| number(e, "line") == n && number(e, "variable") == i);
            let lanes = el("span").class("own-lanes");
            for &(i, v) in &shown {
                lanes.add(lane(v, state_at(v, n), SIGNS.iter().find(|(k, _)| here(i).any(|e| e["kind"] == *k)), dim(i)).attr("style", &colour(i)));
            }
            let followed = |e: &&Value| number(e, "line") == n && shown.iter().any(|s| s.0 == number(e, "variable")) && only.is_none_or(|o| o == number(e, "variable"));
            let notes: Vec<El> = list(f, "events").iter().filter(followed).map(|e| el("span").class(&format!("own-note is-{}", text(e, "kind"))).attr("style", &colour(number(e, "variable"))).kid(words(text(e, "text")))).collect();
            let class = if notes.is_empty() { "own-row" } else { "own-row has-events" };
            fn_box.add(self.row(class, n).tip("Click to go to this line").kid((span("own-no muted", &n.to_string()), lanes, code(lines, n), el("span").class("own-notes").kid(notes))));
        }
        Some(fn_box)
    }

    /// A click goes to the line
    fn row(self: &Rc<Self>, class: &str, n: usize) -> El {
        let me = self.clone();
        div(class).attr("data-line", &n.to_string()).click(move || match &*me.file.borrow() {
            Some(f) => app::go_to(f, Some(n)),
            None => app::go_to_sandbox(n),
        })
    }

    fn error(self: &Rc<Self>, e: &Value, lines: &[&str]) -> El {
        let labels = list(e, "labels");
        let near: Vec<usize> = std::iter::once(number(e, "line")).chain(labels.iter().map(|l| number(l, "line"))).collect();
        let from = near.iter().min().map_or(1, |n| n.saturating_sub(2)).max(1);
        let to = near.iter().max().map_or(0, |n| n + 2).min(lines.len());
        let code_name = text(e, "code").to_string();
        let title = el("h3").class("own-title").kid((span("sev-error", if code_name.is_empty() { "error" } else { &code_name }), " ", words(text(e, "message"))));
        let error_box = el("section").class("own-fn own-error").attr("style", &format!("--code:{}ch", width(lines, 70))).kid(title);
        for n in from..=to {
            let away = near.iter().map(|x| x.abs_diff(n)).min().unwrap_or(0);
            if away > 2 {
                if away == 3 {
                    error_box.add(div("own-row muted").kid(span("own-no", "…")));
                }
                continue;
            }
            let notes: Vec<El> = labels.iter().filter(|l| number(l, "line") == n).map(|l| el("span").class(if l["primary"] == true { "own-note is-error" } else { "own-note" }).kid(words(text(l, "text")))).collect();
            let class = if notes.is_empty() { "own-row" } else { "own-row has-events" };
            error_box.add(self.row(class, n).kid((span("own-no muted", &n.to_string()), code(lines, n), el("span").class("own-notes").kid(notes))));
        }
        let more: Vec<El> = list(e, "more").iter().filter_map(Value::as_str).map(|m| el("li").kid(words(m))).collect();
        if !more.is_empty() {
            error_box.add(el("ul").class("own-more").kid(more));
        }
        if !code_name.is_empty() {
            error_box.add(div("pad").kid(button("btn small", &format!("What is {code_name}?")).click(move || {
                let code = code_name.clone();
                spawn_local(async move {
                    match app::call("rust.explain", json!({ "code": code })).await {
                        Ok(r) => app::message(&code, Some(text(&r, "text")).filter(|t| !t.is_empty()).unwrap_or("rustc has no more to say about this one.")),
                        Err(e) => app::toast(&e, "error", 6000),
                    }
                });
            })));
        }
        error_box
    }
}

/// One variable's line, beside one line of code
fn lane(v: &Value, state: Option<&Value>, sign: Option<&(&str, &str)>, dim: &str) -> El {
    let reference = v["kind"] == "shared" || v["kind"] == "exclusive";
    let (now, lent) = state.map_or(("", ""), |s| (text(s, "has"), text(s, "lent")));
    let mut class = format!("own-lane {now}");
    if reference && !now.is_empty() {
        class += " ref";
    }
    if !lent.is_empty() {
        class += &format!(" lent-{lent}");
    }
    if let Some((kind, _)) = sign {
        class += &format!(" at-{kind}");
    }
    let to: Vec<&str> = state.map_or(&[][..], |s| list(s, "by")).iter().filter_map(Value::as_str).collect();
    let mut by = String::new();
    if !lent.is_empty() {
        by = format!(", lent{}{}", if to.is_empty() { String::new() } else { format!(" to {}", to.join(" and ")) }, if lent == "exclusive" { ", which may change it" } else { "" });
    }
    let tip = match state {
        None => "not there yet".into(),
        Some(_) if reference && now.is_empty() => format!("not used after this{by}"),
        Some(_) => format!("{}{by}", has(now)),
    };
    el("span").class(&(class + dim)).tip(&format!("{}: {tip}", text(v, "name"))).kid(sign.map(|(_, sign)| el("b").kid(*sign)))
}

fn legend() -> El {
    let items = [("owned", "owns it"), ("owned lent-shared", "lent out (&): look, don't change"), ("owned lent-exclusive", "lent out (&mut): hands off"), ("maybe", "depends on the way there"), ("ref", "a borrowed reference in use")];
    let keys: Vec<El> = items.iter().map(|(class, what)| el("span").class("own-key").kid((span(&format!("own-lane {class}"), ""), *what))).collect();
    div("own-legend muted small").kid((keys, el("span").kid("● gets a value  → moves  & borrowed  = copied  + cloned  ~ replaced  × dropped")))
}

async fn open() -> Result<(), String> {
    let on_sandbox = app::active_tab().as_deref() == Some("sandbox");
    let sandbox = app::sandbox().filter(|sb| on_sandbox && sb.lang == "rust");
    let file = app::cursor().map(|c| c.file).filter(|f| !on_sandbox && f.to_lowercase().ends_with(".rs"));
    if sandbox.is_none() && file.is_none() {
        app::toast("Ownership is Rust's: open a .rs file, or the sandbox in Rust", "error", 6000);
        return Ok(());
    }
    let view = OPEN.take().filter(|_| app::is_open("ownership")).unwrap_or_else(View::new);
    OPEN.set(Some(view.clone()));
    let new = view.clone();
    app::open_tab(Tab { id: "ownership", kind: "ownership", title: "Ownership", again: None }, move |tab| new.build(&tab), || {});
    view.label.set_text_content(Some(file.as_ref().map_or("scratch.rs", |f| f.rsplit('/').next().unwrap_or(f))));
    view.file.replace(file);
    view.sandbox.replace(sandbox);
    view.only.replace(None);
    view.look().await;
    Ok(())
}

pub fn init() {
    app::command("ownership.open", "Rust ownership: who owns each value, line by line", &["Ctrl+Alt+O"], false, open);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_down_the_lines() {
        // as text, 10 comes before 9
        let v = json!({ "line": 2, "states": { "2": { "has": "owned" }, "9": { "has": "moved" }, "10": { "has": "" } } });
        let at = |n| state_at(&v, n).map(|s| text(s, "has").to_string());
        assert_eq!([at(1), at(2), at(8), at(9), at(12)], [None, Some("owned".into()), Some("owned".into()), Some("moved".into()), Some(String::new())]);
        assert_eq!([width(&["a"], 64), width(&["é".repeat(30).as_str()], 64), width(&["x".repeat(99).as_str()], 64)], [24, 32, 64]);
    }
}
