//! Outline, in the sidebar: what's in the file you're editing (functions,
//! structs, classes, enums, namespaces, typedefs, macros), read by outline.rs,
//! so it works with or without clangd. Click to jump there; the entry the
//! cursor is in is highlighted.

use std::cell::{Cell, RefCell};

use web_sys::{Event, HtmlInputElement};

use crate::app;
use crate::dom::{El, div, el, later, on_window, p, span};
use crate::editor::{self, CodeView};
use crate::outline::Item;

#[derive(Default)]
struct Side {
    /// The filter and the list, once it's been looked at
    drawn: RefCell<Option<(El, El)>>,
    items: RefCell<Vec<Item>>,
    of: RefCell<Option<String>>,
    turn: Cell<u32>,
}
thread_local! {
    static SIDE: &'static Side = Box::leak(Box::default());
}

fn code() -> Option<CodeView> {
    editor::active().filter(CodeView::is_code)
}

impl Side {
    fn draw(&'static self) {
        let drawn = self.drawn.borrow();
        let Some((filter, list)) = &*drawn else { return };
        list.clear();
        let Some(view) = code() else {
            list.add(p("Open a C, C++ or Rust file to see what's in it.").class("muted pad"));
            return;
        };
        let wanted = filter.is::<HtmlInputElement>().value().trim().to_lowercase();
        let items = self.items.borrow();
        let shown: Vec<&Item> = items.iter().filter(|i| i.name.to_lowercase().contains(&wanted) || i.kind.starts_with(&wanted)).collect();
        if shown.is_empty() {
            list.add(p(if items.is_empty() { "No functions or types in this file yet." } else { "Nothing matches." }).class("muted pad"));
        }
        let line = view.line() - 1;
        let here = shown.iter().rposition(|i| i.line <= line && line <= i.end);
        for (n, i) in shown.iter().enumerate() {
            let at = i.line + 1;
            list.add(
                el("button")
                    .attr("type", "button")
                    .class(if Some(n) == here { "tree-row outline-row sel" } else { "tree-row outline-row" })
                    .attr("style", &format!("padding-left:{}ch", 1 + i.depth * 2))
                    .tip(&format!("{} {}{} · line {at}", i.kind, i.name, i.detail))
                    .kid((span(&format!("ol-icon ol-{}", i.kind), i.icon()).attr("aria-hidden", "true"), span("name", &i.name), span("ol-detail", &i.detail), span("ol-line", &at.to_string())))
                    .click(move || {
                        if let Some(v) = code() {
                            v.go_to(at, None);
                        }
                    }),
            );
        }
    }

    /// Reads the file again, a moment after the last change
    fn read(&'static self) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        later(250, move || {
            if self.turn.get() == turn {
                *self.items.borrow_mut() = code().map_or(vec![], |v| v.items());
                *self.of.borrow_mut() = app::active_tab();
                self.draw();
            }
        });
    }

    fn seen(&self) -> bool {
        self.drawn.borrow().is_some() && app::side_shows("outline")
    }
}

/// Where it comes in the sidebar is when this is called
pub fn init() {
    let side = SIDE.with(|s| *s);
    app::add_side(
        "outline",
        "Outline (this file)",
        "Outline",
        "view.outline",
        move |root| {
            let filter = el("input").class("field").attr("type", "search").attr("placeholder", "Filter: name, or function / struct / macro").attr("aria-label", "Filter the outline").on("input", move |_: Event| side.draw());
            let list = div("outline");
            root.add((div("side-title").kid(span("", "Outline")), div("pad").kid(&filter), &list));
            *side.drawn.borrow_mut() = Some((filter, list));
        },
        move || side.read(),
    );
    // follow the editor: another tab, an edit, the cursor moving
    app::on_tab(move || {
        if side.seen() {
            side.read();
        }
    });
    on_window("cpw-editor-update", move |e| {
        if side.seen() {
            if app::get(&app::get(&e, "detail"), "docChanged").is_truthy() || *side.of.borrow() != app::active_tab() { side.read() } else { side.draw() }
        }
    });
    app::command("view.outline", "Outline of this file", &["Ctrl+Shift+B"], false, || async {
        app::show_side("outline");
        Ok(())
    });
}
