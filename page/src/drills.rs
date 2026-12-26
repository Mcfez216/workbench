//! "Predict the output": read a short program, write what you think it
//! prints, then it's compiled and run for real. Wrong guesses are the
//! interesting ones: each comes with why. Unseen and missed drills come
//! first; your score is kept (Learn → Predict the output).

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::Date;
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlTextAreaElement};

use crate::app::{self, Tab};
use crate::dom::{El, button, choices, div, el, p, span};

struct Drills {
    page: El,
    all: Vec<Value>,
    /// By id: { right, tries, at }
    progress: Value,
    only: &'static str,
    now: Option<Value>,
}
type Shared = Rc<RefCell<Drills>>;

/// Unseen first, then the ones you got wrong, then the rest (oldest first)
fn next(all: &[Value], progress: &Value, only: &str, after: &str) -> Option<Value> {
    let mut pool: Vec<_> = all.iter().filter(|d| only == "all" || d["lang"] == only).collect();
    pool.sort_by_key(|d| {
        let seen = &progress[d["id"].as_str().unwrap_or("")];
        let rank = if seen.is_null() { 0 } else if seen["right"] == true { 2 } else { 1 };
        (rank, seen["at"].as_f64().unwrap_or(0.0) as u64)
    });
    pool.iter().find(|d| d["id"] != after).or(pool.first()).map(|d| (*d).clone())
}

impl Drills {
    fn go_on(&mut self, after: &str) {
        self.now = next(&self.all, &self.progress, self.only, after);
    }
}

async fn fill(tab: El) {
    let all = match app::call("drills.list", json!({})).await {
        Ok(all) => all.as_array().cloned().unwrap_or_default(),
        Err(e) => return app::toast(&e, "error", 6000),
    };
    let progress = app::remembered("drills.progress", json!({})).await;
    let only = match app::language().as_str() {
        "c" => "c",
        "cpp" => "cpp",
        _ => "all",
    };
    let page = div("page drills");
    tab.add(&page);
    let mut d = Drills { page, all, progress, only, now: None };
    d.go_on("");
    draw(&Rc::new(RefCell::new(d)), None);
}

/// With what came of your guess, if you made one
fn draw(state: &Shared, result: Option<(Value, String)>) {
    let s = state.borrow();
    let page = &s.page;
    page.clear();
    let seen = s.progress.as_object().map_or(0, |o| o.len());
    let right = s.progress.as_object().map_or(0, |o| o.values().filter(|p| p["right"] == true).count());
    let again = state.clone();
    let which = choices("Which", &[("all", "Both"), ("c", "C"), ("cpp", "C++")], &s.only, move |only| {
        let mut d = again.borrow_mut();
        d.only = only;
        d.go_on("");
        drop(d);
        draw(&again, None);
    });
    let score = if seen > 0 { format!("{right} of {seen} right so far · {} in all", s.all.len()) } else { format!("{} short programs. Read one, write what it prints, then see.", s.all.len()) };
    page.add(div("drills-head").kid((el("h1").kid("Predict the output"), which, span("muted small", &score))));
    let Some(d) = &s.now else { return };
    let text = |k: &str| d[k].as_str().unwrap_or("").to_string();
    let (id, code, lang) = (text("id"), text("code"), text("lang"));
    let listing = el("pre").class("cmp-code drill-code").html(&app::highlight(&code, &lang));
    let name = if lang == "c" { "C" } else { "C++" };
    page.add(div("drill").kid((
        div("code-tools").kid((span("code-lang", &format!("{name} · {}", text("topic"))), button("", "Open in the sandbox").click(move || app::sandbox_with(&code, &lang)))),
        listing,
    )));
    let guess = el("textarea").class("field drill-guess").attr("rows", "2").attr("spellcheck", "false").attr("placeholder", "What does it print? (exactly; spaces at the ends of lines don't matter)");
    if let Some((_, said)) = &result {
        guess.is::<HtmlTextAreaElement>().set_value(said);
    }
    let (again, after) = (state.clone(), id.clone());
    let skip = button("btn", if result.is_some() { "Next one" } else { "Skip" }).click(move || {
        again.borrow_mut().go_on(&after);
        draw(&again, None);
    });
    let check = result.is_none().then(|| {
        let b = button("btn primary", "Run it and see");
        let (state, me, guess) = (state.clone(), b.clone(), guess.clone());
        b.click(move || {
            me.is::<HtmlButtonElement>().set_disabled(true);
            me.set_text_content(Some("Compiling and running…"));
            spawn_local(run(state.clone(), id.clone(), guess.is::<HtmlTextAreaElement>().value()));
        })
    });
    page.add(div("drill-answer").kid((&guess, div("row").kid((check, skip)))));
    if let Some((r, said)) = &result {
        let ok = r["right"] == true;
        let shown = |s: &str| el("pre").kid(if s.is_empty() { "(nothing)" } else { s });
        page.add(div(if ok { "ex-result ok" } else { "ex-result" }).kid((
            div("ex-result-head").kid(if ok { "✓ Right" } else if r["ok"] == true { "✗ Not quite" } else { "It didn't compile here" }),
            div("tr-cols").kid((el("div").kid((div("muted small").kid("You said"), shown(said))), el("div").kid((div("muted small").kid("It printed"), shown(r["output"].as_str().unwrap_or("")))))),
            p(r["explain"].as_str().unwrap_or("")),
        )));
    }
    guess.focus_soon();
}

async fn run(state: Shared, id: String, guess: String) {
    match app::call("drills.run", json!({ "id": id, "guess": guess })).await {
        Ok(r) => {
            {
                let mut s = state.borrow_mut();
                let tries = s.progress[&id]["tries"].as_u64().unwrap_or(0) + 1;
                s.progress[&id] = json!({ "right": r["right"] == true, "tries": tries, "at": Date::now() });
                app::remember("drills.progress", &s.progress);
            }
            draw(&state, Some((r, guess)));
        }
        Err(e) => {
            app::toast(&e, "error", 6000);
            draw(&state, None);
        }
    }
}

pub fn init() {
    app::command("learn.drills", "Predict the output (C and C++ drills)", &[], false, || async {
        app::open_tab(Tab { id: "drills", kind: "drills", title: "Predict the output", again: Some("learn.drills") }, |tab| spawn_local(fill(tab)), || {});
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_comes_next() {
        let all: Vec<_> = [("a", "c"), ("b", "c"), ("d", "cpp"), ("e", "c")].iter().map(|(id, lang)| json!({ "id": id, "lang": lang })).collect();
        let progress = json!({ "a": { "right": true, "at": 5 }, "b": { "right": false, "at": 9 } });
        let id = |only, after| next(&all, &progress, only, after).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!((id("all", ""), id("c", ""), id("c", "e")), ("d".into(), "e".into(), "b".into()));
        assert_eq!(next(&[], &progress, "c", ""), None);
        assert_eq!(next(&all[..1], &progress, "c", "a").unwrap()["id"], "a", "the only one there is");
    }
}
