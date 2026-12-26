//! The reference: the C library, C++ standard library and Rust essentials,
//! built in (no browser, no rabbit hole), each with its pitfall and a
//! security note. The full manual page opens in a tab too; cppreference is
//! one click further for everything else.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::json;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlInputElement};

use crate::app::{self, Cursor, Tab};
use crate::dom::{El, button, choices, div, el, in_url, link, p, span};
use crate::reference_data::{REF, Row};

fn label(lang: &str) -> &'static str {
    match lang {
        "c" => "C",
        "cpp" => "C++",
        _ => "Rust",
    }
}

/// `prefer`: the language to look in first (a Rust file looks up Rust's Vec,
/// not C++'s vector)
fn lookup(word: &str, prefer: &str) -> Option<&'static Row> {
    let w = word.trim();
    let w = w.strip_prefix("std::").unwrap_or(w);
    let w = w.strip_suffix('!').unwrap_or(w).to_lowercase();
    if w.is_empty() {
        return None;
    }
    let hits: Vec<_> = REF
        .iter()
        .filter(|e| {
            let n = e.0.to_lowercase();
            let n = n.strip_suffix('!').unwrap_or(&n);
            n == w || n.strip_prefix("std::") == Some(&w) || n.strip_prefix('&') == Some(&w) || (e.1 == "rust" && n.rsplit("::").next() == Some(&w))
        })
        .collect();
    hits.iter().find(|e| e.1 == prefer).or(hits.first()).copied()
}

/// The word you're in, or what you selected
fn word_at(c: &Cursor) -> String {
    if !c.selected.is_empty() {
        return c.selected.clone();
    }
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let (mut start, mut at, mut now) = (0, 0, String::new());
    for ch in c.line.chars().chain([' ']) {
        if if now.is_empty() { ch.is_ascii_alphabetic() || ch == '_' } else { word(ch) || ch == ':' } {
            if now.is_empty() {
                start = at;
            }
            now.push(ch);
        } else {
            if !now.is_empty() && (start..=at).contains(&c.col) {
                return now;
            }
            now.clear();
        }
        at += ch.len_utf16();
    }
    String::new()
}

fn cppreference(name: &str) -> String {
    format!("https://en.cppreference.com/mwiki/index.php?search={}", in_url(name))
}

struct View {
    search: El,
    list: El,
    detail: El,
    only: Cell<&'static str>,
    chosen: Cell<Option<&'static Row>>,
}
thread_local!(static OPEN: RefCell<Option<Rc<View>>> = const { RefCell::new(None) });

impl View {
    fn new() -> Rc<View> {
        let search = el("input").class("field").attr("type", "search").attr("placeholder", "printf, malloc, vector, unique_ptr, Vec, Option...").attr("aria-label", "Look up");
        Rc::new(View { search, list: div("ref-list"), detail: div("ref-detail page"), only: Cell::new("all"), chosen: Cell::new(None) })
    }

    fn typed(&self) -> String {
        self.search.is::<HtmlInputElement>().value()
    }

    fn build(self: Rc<Self>, tab: El) {
        let me = self.clone();
        let which = choices("", &[("all", "All"), ("c", "C"), ("cpp", "C++"), ("rust", "Rust")], &"all", move |only| {
            me.only.set(only);
            me.draw();
        });
        let me = self.clone();
        let search = self.search.clone().on("input", move |_: Event| {
            me.draw();
            if let Some(hit) = lookup(&me.typed(), prefer()) {
                me.show(hit);
            }
        });
        tab.add((
            div("toolbar").kid((search, which, div("grow"), span("muted small", "Ctrl+Shift+H looks up the word under the cursor"))),
            div("ref-body").kid((&self.list, &self.detail)),
        ));
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        let q = self.typed().trim().to_lowercase();
        let q = q.strip_prefix("std::").unwrap_or(&q);
        self.list.clear();
        let mut none = true;
        for e in REF.iter().filter(|e| ["all", e.1].contains(&self.only.get()) && (e.0.to_lowercase().contains(q) || e.4.to_lowercase().contains(q))) {
            none = false;
            let me = self.clone();
            let chosen = self.chosen.get().is_some_and(|c| std::ptr::eq(c, e));
            let row = el("button").attr("type", "button").class(if chosen { "list-row sel" } else { "list-row" }).kid((span("grow", e.0), span("muted", label(e.1))));
            self.list.add(row.click(move || me.show(e)));
        }
        if none {
            self.list.add((p("Not in the built-in list.").class("muted pad"), div("pad").kid(more(q))));
        }
    }

    fn show(self: &Rc<Self>, e: &'static Row) {
        self.chosen.set(Some(e));
        let &(name, lang, header, signature, what, pitfall, security) = e;
        let from = if header.starts_with('(') { header.into() } else if lang == "rust" { format!("use {header};") } else { format!("#include <{header}>") };
        let note = |kind: &str, title: &str, text: &str| (!text.is_empty()).then(|| div("callout").attr("data-callout", kind).kid((div("callout-title").kid(title), div("callout-body").kid(text))));
        let manual = lang == "c" && name.chars().all(|c| c.is_ascii_lowercase() || c == '_');
        let docs = if lang == "rust" {
            let plain = name.replace(['!', '&', '?'], "");
            link("btn", &format!("https://doc.rust-lang.org/std/?search={}", in_url(plain.rsplit("::").next().unwrap_or(""))), "Rust docs ↗")
        } else {
            link("btn", &cppreference(name), "cppreference ↗")
        };
        self.detail.clear();
        self.detail.add(div("md").kid((
            (el("h1").kid(name), p(&format!("{} · {from}", label(lang))).class("muted")),
            el("pre").class("ref-sig").kid(signature),
            p(what),
            note("", "Watch out", pitfall),
            note("warning", "Security", security),
            div("row").kid((manual.then(|| button("btn", &format!("man 3 {name}")).click(move || manual_page(format!("3 {name}")))), docs)),
        )));
        self.draw();
    }
}

fn more(q: &str) -> El {
    let name = q.strip_prefix("std::").unwrap_or(q).to_string();
    div("row").kid((button("btn small", &format!("man {}", if q.is_empty() { "..." } else { q })).click(move || manual_page(name.clone())), link("btn small", &cppreference(q), "cppreference ↗")))
}

fn prefer() -> &'static str {
    if app::cursor().is_some_and(|c| c.file.to_lowercase().ends_with(".rs")) {
        return "rust";
    }
    match app::language().as_str() {
        "c" => "c",
        "rust" => "rust",
        _ => "cpp",
    }
}

fn open(word: Option<String>) {
    let first = prefer();
    let view = OPEN.take().filter(|_| app::is_open("reference")).unwrap_or_else(View::new);
    OPEN.set(Some(view.clone()));
    let new = view.clone();
    app::open_tab(Tab { id: "reference", kind: "reference", title: "Reference", again: Some("help.reference") }, move |tab| new.build(tab), || {});
    if let Some(word) = word {
        view.search.is::<HtmlInputElement>().set_value(&word);
        view.draw();
        if let Some(hit) = lookup(&word, first) {
            view.show(hit);
        } else {
            view.detail.clear();
            view.detail.add((p(&format!("\"{word}\" isn't in the built-in reference.")), more(&word)));
        }
    }
    view.search.focus_soon();
}

/// A manual page, inside the app
fn manual_page(page: String) {
    spawn_local(async move {
        match app::call("man.page", json!({ "page": page })).await {
            Ok(r) => {
                let (name, text) = (r["page"].as_str().unwrap_or(&page).to_string(), r["text"].as_str().unwrap_or("").to_string());
                app::open_tab(Tab { id: &format!("man:{name}"), kind: "man", title: &format!("man {name}"), again: None }, move |tab| tab.add(el("pre").class("page man-page").kid(text)), || {});
            }
            Err(e) => app::toast(&e, "error", 8000),
        }
    });
}

pub fn init() {
    app::command("help.reference", "Reference (C, C++ and Rust)", &[], false, || async {
        open(None);
        Ok(())
    });
    // the word under the cursor, here first
    app::command("help.cppref", "Look it up", &["Ctrl+Shift+H"], false, || async {
        open(Some(app::cursor().map(|c| word_at(&c)).unwrap_or_default()));
        Ok(())
    });
    app::command("help.man", "man page...", &[], false, || async {
        let usual = if app::language() == "c" { "3 printf" } else { "gdb" };
        let page = app::prompt("man page", "Which page?", usual, "", "For example: 3 printf · 3 malloc · gdb · gcc · valgrind. Opens in a tab.").await;
        if let Some(page) = page.filter(|p| !p.is_empty()) {
            manual_page(page);
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_you_mean() {
        let name = |w, prefer| lookup(w, prefer).map(|e| (e.0, e.1));
        assert_eq!(name("printf", "cpp"), Some(("printf", "c")));
        assert_eq!(name("Vec", "rust").map(|e| e.1), Some("rust"));
        assert_eq!(name("std::vector", "cpp").map(|e| e.1), Some("cpp"));
        assert_eq!((name("", "c"), name("nothing_like_it", "c")), (None, None));
        assert!(REF.iter().all(|e| ["c", "cpp", "rust"].contains(&e.1) && !e.3.is_empty() && !e.4.is_empty()));
    }

    #[test]
    fn the_word_under_the_cursor() {
        let at = |line: &str, col| word_at(&Cursor { file: String::new(), selected: String::new(), line: line.into(), col });
        assert_eq!(at("  x = std::sort(v);", 8), "std::sort");
        assert_eq!((at("a + bc", 6), at("a + bc", 2)), ("bc".into(), String::new()));
        // é is one unit for the browser, and the smile two
        assert_eq!(at("\"é😀\" + strlen(s)", 9), "strlen");
    }
}
