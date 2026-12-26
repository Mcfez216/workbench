//! The command palette (Ctrl+Shift+P, or F10 then type): every command the
//! menus and keys know, found by typing part of its name. Each row shows the
//! menu it lives in and its key, so the palette also teaches the shortcuts.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::{Value, json};
use web_sys::{Event, HtmlInputElement, KeyboardEvent, ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::app::{self, Close, Dialog};
use crate::dom::{El, div, el, later, span};

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    title: String,
    menu: String,
    keys: String,
    id: String,
    args: Value,
}

/// Commands that only make sense with an argument come in through the menus
/// (Theme ▸ Turbo C++ is theme.set('turbo')); everything else is listed bare.
fn entries(menus: &Value, commands: &Value) -> Vec<Entry> {
    struct Walk<'a> {
        commands: &'a [Value],
        seen: HashSet<String>,
        out: Vec<Entry>,
    }
    fn text(v: &Value) -> String {
        v.as_str().unwrap_or("").into()
    }
    impl Walk<'_> {
        fn add(&mut self, c: &Value, label: Option<&str>, menu: &str, args: Value) {
            if self.seen.insert(format!("{}{args}", c["id"])) && c["enabled"] == true {
                self.out.push(Entry { title: label.map_or_else(|| text(&c["title"]), String::from), menu: menu.into(), keys: text(&c["keys"]), id: text(&c["id"]), args });
            }
        }
        fn menu(&mut self, items: &Value, trail: &str) {
            for it in items.as_array().into_iter().flatten().filter(|it| it["sep"] != true) {
                if it["submenu"].is_array() {
                    self.menu(&it["submenu"], &format!("{trail} › {}", it["label"].as_str().unwrap_or("")));
                } else if let Some(c) = self.commands.iter().find(|c| c["id"] == it["cmd"]) {
                    let args = if it["args"].is_array() { it["args"].clone() } else { json!([]) };
                    self.add(c, it["label"].as_str(), trail, args);
                }
            }
        }
    }
    let commands = commands.as_array().map_or(&[][..], Vec::as_slice);
    let mut w = Walk { commands, seen: HashSet::new(), out: vec![] };
    for m in menus.as_array().into_iter().flatten() {
        w.menu(&m["items"], m["label"].as_str().unwrap_or(""));
    }
    for c in commands.iter().filter(|c| c["needsArgs"] != true) {
        w.add(c, None, "", json!([]));
    }
    w.out
}

/// Every word you type has to appear; earlier, whole-word and title matches win
fn score(e: &Entry, words: &[&str]) -> Option<f64> {
    let title = e.title.to_lowercase();
    let all = format!("{title} {} {}", e.menu.to_lowercase(), e.keys.to_lowercase());
    let mut s = 0.0;
    for w in words {
        let at = all.find(w)?;
        let letter = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let starts_word = title.match_indices(w).any(|(i, _)| title[..i].chars().next_back().is_some_and(letter) != w.starts_with(letter));
        s += if title.contains(w) { 10.0 } else { 2.0 };
        s += if title.starts_with(w) { 6.0 } else { 0.0 } + if starts_word { 4.0 } else { 0.0 };
        s -= all[..at].chars().count() as f64 * 0.01;
    }
    Some(s)
}

struct Palette {
    all: Vec<Entry>,
    shown: RefCell<Vec<Entry>>,
    chosen: Cell<usize>,
    input: El,
    list: El,
    close: Close,
}

// The last six you used, newest first
thread_local!(static RECENT: RefCell<Vec<String>> = const { RefCell::new(vec![]) });

impl Palette {
    fn draw(self: &Rc<Self>) {
        let typed = self.input.is::<HtmlInputElement>().value().to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let mut shown: Vec<Entry> = if words.is_empty() {
            let mut top: Vec<Entry> = RECENT.with_borrow(|r| r.iter().filter_map(|t| self.all.iter().find(|e| e.title == *t)).cloned().collect());
            let mut rest: Vec<Entry> = self.all.iter().filter(|e| !top.contains(e)).cloned().collect();
            rest.sort_by_cached_key(|e| e.title.to_lowercase());
            top.append(&mut rest);
            top
        } else {
            let mut found: Vec<_> = self.all.iter().filter_map(|e| Some((score(e, &words)?, e))).collect();
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            found.into_iter().map(|f| f.1.clone()).collect()
        };
        shown.truncate(80);
        self.list.clear();
        if shown.is_empty() {
            self.list.add(div("muted pad").kid("No command matches."));
        }
        for (i, e) in shown.iter().enumerate() {
            let row = el("button").attr("type", "button").attr("role", "option").class("palette-row").kid((span("pr-title", &e.title), span("pr-where", &e.menu), (!e.keys.is_empty()).then(|| span("kbd", &e.keys))));
            let (me, over) = (self.clone(), self.clone());
            self.list.add(row.click(move || me.pick(i)).on("mousemove", move |_: Event| {
                if over.chosen.replace(i) != i {
                    over.mark();
                }
            }));
        }
        self.chosen.set(self.chosen.get().min(shown.len().saturating_sub(1)));
        self.shown.replace(shown);
        self.mark();
    }

    fn mark(&self) {
        let (mut row, mut i) = (self.list.first_element_child(), 0);
        while let Some(r) = row {
            let chosen = i == self.chosen.get();
            let _ = r.class_list().toggle_with_force("sel", chosen);
            let _ = r.set_attribute("aria-selected", if chosen { "true" } else { "false" });
            (row, i) = (r.next_element_sibling(), i + 1);
        }
    }

    fn pick(&self, i: usize) {
        let Some(e) = self.shown.borrow().get(i).cloned() else { return };
        RECENT.with_borrow_mut(|r| {
            r.retain(|t| *t != e.title);
            r.insert(0, e.title.clone());
            r.truncate(6);
        });
        self.close.with("done");
        later(0, move || app::run_menu(&e.id, &e.args));
    }

    fn key(&self, e: &KeyboardEvent) {
        let (now, last) = (self.chosen.get(), self.shown.borrow().len().saturating_sub(1));
        let to = match e.key().as_str() {
            "ArrowDown" => (now + 1).min(last),
            "ArrowUp" => now.saturating_sub(1),
            "PageDown" => (now + 10).min(last),
            "PageUp" => now.saturating_sub(10),
            "Enter" => {
                e.prevent_default();
                return self.pick(now);
            }
            _ => return,
        };
        e.prevent_default();
        self.chosen.set(to);
        self.mark();
        if let Some(row) = self.list.find(".sel") {
            let near = ScrollIntoViewOptions::new();
            near.set_block(ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&near);
        }
    }
}

async fn open() -> Result<(), String> {
    let input = el("input").class("field").attr("type", "text").attr("placeholder", "Type a command: build, run, theme, vault, C...").attr("spellcheck", "false").attr("aria-label", "Command");
    let list = div("palette-list").attr("role", "listbox");
    let p = Rc::new(Palette { all: entries(&app::menus(), &app::commands()), shown: RefCell::default(), chosen: Cell::new(0), input: input.clone(), list: list.clone(), close: Close::default() });
    p.draw();
    let (typed, keys) = (p.clone(), p.clone());
    let input = input
        .on("input", move |_: Event| {
            typed.chosen.set(0);
            typed.draw();
        })
        .on("keydown", move |e: KeyboardEvent| keys.key(&e));
    Dialog { title: "Commands", width: "min(90vw, 76ch)", buttons: &[], main: None }.show(div("no-enter palette").kid((input, list)), p.close.clone()).await;
    Ok(())
}

pub fn init() {
    app::command("app.palette", "Command palette...", &["Ctrl+Shift+P"], false, open);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_listed_and_first() {
        let command = |id: &str, title: &str, keys: &str| json!({ "id": id, "title": title, "keys": keys, "needsArgs": id == "theme.set", "enabled": id != "off" });
        let commands = json!([command("theme.set", "Theme", ""), command("build", "Build", "F9"), command("rebuild", "Clean and rebuild", ""), command("off", "Off", "")]);
        let menus = json!([{ "label": "Build", "items": [{ "cmd": "build", "label": "Build it" }, { "sep": true }, { "cmd": "gone" }, { "cmd": "off" }] },
            { "label": "Options", "items": [{ "label": "Theme", "submenu": [{ "cmd": "theme.set", "args": ["turbo"], "label": "Turbo C++" }] }] }]);
        let all = entries(&menus, &commands);
        let shown: Vec<_> = all.iter().map(|e| (&*e.title, &*e.menu, e.args.to_string())).collect();
        assert_eq!(shown, [("Build it", "Build", "[]".into()), ("Turbo C++", "Options › Theme", "[\"turbo\"]".into()), ("Clean and rebuild", "", "[]".into())]);
        let points = |i: usize, w: &[&str]| score(&all[i], w);
        assert!(points(0, &["build"]) > points(2, &["build"]) && points(2, &["build"]).is_some());
        assert!(points(1, &["theme", "c++"]).is_some() && points(1, &["theme", "zzz"]).is_none());
    }
}
