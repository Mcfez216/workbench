//! Terminals in the bottom panel. The programs run in the backend, so they
//! survive reloading the window; screen.rs keeps what they show, and this
//! draws it, and sends them the keys, the mouse and what you paste.

use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;

use js_sys::Function;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{ClipboardEvent, Event, HtmlTextAreaElement, KeyboardEvent, MouseEvent, ResizeObserver, WheelEvent};

use crate::app::{self, Choice};
use crate::dom::{El, button, callback, div, document, el, later, on_window, span, window};
use crate::screen::{self, BLINK, BOLD, Click, Color, DIM, HIDDEN, Held, INVERSE, ITALIC, Line, Mouse, STRIKE, Screen, Shape, Style, UNDERLINE};

/// A line's number, counted from the very first one, and a column
type Place = (usize, usize);

struct Term {
    id: String,
    title: RefCell<String>,
    alive: Cell<bool>,
    screen: RefCell<Screen>,
    tab: El,
    label: El,
    /// What scrolls; as high as all the lines; and the ones you see
    el: El,
    all: El,
    seen: El,
    /// Where typing goes, invisible, at the cursor: input methods open there
    input: HtmlTextAreaElement,
    rows: RefCell<Vec<(El, String)>>,
    /// A character's width and height
    cell: Cell<(f64, f64)>,
    /// What the program was told
    size: Cell<(usize, usize)>,
    /// At the bottom, and staying there
    follows: Cell<bool>,
    waiting: Cell<bool>,
    /// Where the selection began, and where it is now
    selected: Cell<Option<(Place, Place)>>,
    /// The button the program knows is down
    pressed: Cell<Option<u8>>,
    mouse_at: Cell<(usize, usize)>,
    wheel: Cell<f64>,
}

#[derive(Default)]
struct Terminals {
    parts: RefCell<Option<Parts>>,
    list: RefCell<Vec<Rc<Term>>>,
    active: RefCell<Option<String>>,
    /// One is being started: don't start another when the panel first shows
    opening: Cell<bool>,
    /// Selecting with the mouse: how much at a time, and where it is
    drag: RefCell<Option<(Rc<Term>, u8)>>,
    mouse: Cell<(f64, f64)>,
    looks: RefCell<Looks>,
}
struct Parts {
    tabs: El,
    host: El,
    none: El,
}
#[derive(Default)]
struct Looks {
    vars: String,
    colors: [(u8, u8, u8); 2],
    cursor: String,
}

thread_local!(static ALL: Terminals = Terminals::default());

fn find(id: &str) -> Option<Rc<Term>> {
    ALL.with(|a| a.list.borrow().iter().find(|t| t.id == id).cloned())
}
fn active() -> Option<Rc<Term>> {
    let id = ALL.with(|a| a.active.borrow().clone())?;
    find(&id)
}
fn next_frame(f: impl FnOnce() + 'static) {
    let _ = window().request_animation_frame(Closure::once_into_js(f).unchecked_ref::<Function>());
}

// ---- one row

fn color(c: Color, usual: &str) -> String {
    match c {
        Color::Usual => usual.into(),
        Color::Index(n @ 0..16) => format!("var(--a{n})"),
        Color::Index(n @ 16..232) => {
            let (n, step) = (n - 16, |v: u8| if v == 0 { 0 } else { 55 + v * 40 });
            format!("#{:02x}{:02x}{:02x}", step(n / 36), step(n / 6 % 6), step(n % 6))
        }
        Color::Index(n) => {
            let v = 8 + (n - 232) * 10;
            format!("#{v:02x}{v:02x}{v:02x}")
        }
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

fn css(s: Style) -> String {
    let on = |flag| s.flags & flag != 0;
    // bold has always meant bright as well
    let fg = match s.fg {
        Color::Index(n @ 0..8) if on(BOLD) => Color::Index(n + 8),
        c => c,
    };
    let (mut front, mut back) = (color(fg, "var(--term-fg)"), color(s.bg, "var(--term-bg)"));
    let mut css = String::new();
    if on(INVERSE) {
        std::mem::swap(&mut front, &mut back);
    }
    if on(DIM) {
        front = format!("color-mix(in srgb,{front} 55%,{back})");
    }
    if on(HIDDEN) {
        front = "transparent".into();
    }
    if on(INVERSE | DIM | HIDDEN) || s.fg != Color::Usual {
        let _ = write!(css, "color:{front};");
    }
    if on(INVERSE) || s.bg != Color::Usual {
        let _ = write!(css, "background:{back};");
    }
    if on(BOLD) {
        css += "font-weight:bold;";
    }
    if on(ITALIC) {
        css += "font-style:italic;";
    }
    match (on(UNDERLINE), on(STRIKE)) {
        (true, true) => css += "text-decoration:underline line-through;",
        (true, false) => css += "text-decoration:underline;",
        (false, true) => css += "text-decoration:line-through;",
        _ => {}
    }
    css
}

/// Letters of one look go together. Anything that isn't plain ASCII may come
/// from another font, so each of those gets a box of the right width.
fn row_html(line: Option<&Line>, cols: usize, cursor: Option<(usize, &str)>, selected: (usize, usize)) -> String {
    let empty = Line::default();
    let line = line.unwrap_or(&empty);
    let end = line.len().max(cursor.map_or(0, |c| c.0 + 1)).max(selected.1).min(cols);
    let mut html = String::new();
    let mut open: Option<(Style, String)> = None;
    for col in 0..end {
        let cell = line.get(col);
        if cell.width == 0 {
            continue;
        }
        let mut class = String::new();
        if (selected.0..selected.1).contains(&col) {
            class += "sel ";
        }
        if let Some((_, kind)) = cursor.filter(|c| (col..col + usize::from(cell.width)).contains(&c.0)) {
            class += kind;
        }
        if cell.style.flags & BLINK != 0 {
            class += " blinks";
        }
        let plain = cell.ch.is_ascii() && cell.more.is_none();
        if !plain {
            class += if cell.width == 2 { " w2" } else { " w1" };
        }
        let same = plain && open.as_ref().is_some_and(|(s, c)| *s == cell.style && *c == class);
        if !same {
            if open.take().is_some() {
                html += "</span>";
            }
            // the cursor's own colours, which come and go
            let style = if class.contains("block") { String::new() } else { css(cell.style) };
            if !style.is_empty() || !class.is_empty() {
                let _ = write!(html, "<span class=\"{}\" style=\"{style}\">", class.trim());
                open = Some((cell.style, class));
            }
        }
        match cell.ch {
            '<' => html += "&lt;",
            '&' => html += "&amp;",
            c => html.push(c),
        }
        for c in cell.more.as_deref().unwrap_or("").chars() {
            html.push(c);
        }
        if !plain {
            html += "</span>";
            open = None;
        }
    }
    if open.is_some() {
        html += "</span>";
    }
    html
}

// ---- a terminal

fn held(ctrl: bool, alt: bool, shift: bool) -> Held {
    Held { ctrl, alt, shift }
}

impl Term {
    fn send(&self, data: &str) {
        app::send("pty.write", json!({ "id": self.id, "data": data }));
    }
    /// You did something: back to the bottom, where it shows
    fn typed(self: &Rc<Self>, data: &str) {
        self.send(data);
        self.follows.set(true);
        self.selected.set(None);
        self.draw_soon();
    }
    fn paste(self: &Rc<Self>, text: &str) {
        if !text.is_empty() {
            let text = screen::pasted(text, &self.screen.borrow().modes);
            self.typed(&text);
        }
    }

    fn print(self: &Rc<Self>, text: &str) -> String {
        let answers = {
            let mut s = self.screen.borrow_mut();
            let was = s.full_screen;
            let answers = s.print(text);
            if was != s.full_screen {
                self.selected.set(None);
            }
            answers
        };
        self.draw_soon();
        answers
    }

    fn draw_soon(self: &Rc<Self>) {
        if !self.waiting.replace(true) {
            let me = self.clone();
            next_frame(move || {
                me.waiting.set(false);
                // half a picture: the rest comes in a moment, or never
                if me.screen.borrow().modes.drawing {
                    later(100, move || me.draw());
                } else {
                    me.draw();
                }
            });
        }
    }

    fn top(&self) -> usize {
        let s = self.screen.borrow();
        let row = (f64::from(self.el.scroll_top()) / self.cell.get().1).round() as usize;
        row.min(s.above())
    }

    fn draw(&self) {
        let (width, height) = self.cell.get();
        if height == 0.0 || self.el.client_height() == 0 {
            return;
        }
        let s = self.screen.borrow();
        let _ = self.all.style().set_property("height", &format!("{}px", s.above() as f64 * height + f64::from(self.el.client_height())));
        if self.follows.get() {
            self.el.set_scroll_top((s.above() as f64 * height).ceil() as i32);
        }
        let top = self.top();
        let (row, col) = s.cursor();
        let focused = document().active_element().is_some_and(|e| e == **self.input.unchecked_ref::<web_sys::HtmlElement>());
        let cursor = ALL.with(|a| {
            let looks = a.looks.borrow();
            let usual = match looks.cursor.as_str() {
                "underline" => Shape::Underline,
                "bar" => Shape::Bar,
                _ => Shape::Block,
            };
            match (focused, s.modes.shape.unwrap_or(usual)) {
                (false, _) => "cur away",
                (_, Shape::Block) => "cur block",
                (_, Shape::Underline) => "cur under",
                (_, Shape::Bar) => "cur bar",
            }
        });
        let mut rows = self.rows.borrow_mut();
        while rows.len() > s.rows {
            if let Some((row, _)) = rows.pop() {
                row.remove();
            }
        }
        while rows.len() < s.rows {
            let row = div("vt-row");
            self.seen.add(&row);
            rows.push((row, String::new()));
        }
        for (n, (row_el, was)) in rows.iter_mut().enumerate() {
            let at = top + n;
            let here = (s.modes.cursor && at == s.above() + row).then_some((col, cursor));
            let html = row_html(s.line(at), s.cols, here, self.selected_in(at + s.gone(), s.cols));
            if html != *was {
                row_el.set_inner_html(&html);
                *was = html;
            }
        }
        let style = self.input.style();
        let _ = style.set_property("left", &format!("{}px", col as f64 * width));
        let _ = style.set_property("top", &format!("{}px", (s.above() + row).saturating_sub(top).min(s.rows - 1) as f64 * height));
    }

    /// As many rows and columns as there's room for
    fn fit(self: &Rc<Self>) {
        let (wide, high) = (self.el.client_width(), self.el.client_height());
        if wide < 20 || high < 5 {
            return;
        }
        let ruler = span("vt-ruler", &"W".repeat(64));
        self.el.add(&ruler);
        let r = ruler.get_bounding_client_rect();
        ruler.remove();
        let cell = (r.width() / 64.0, r.height().ceil());
        if cell.0 <= 0.0 || cell.1 <= 0.0 {
            return;
        }
        if cell != self.cell.replace(cell) {
            let style = self.el.style();
            let _ = style.set_property("--cw", &format!("{}px", cell.0));
            let _ = style.set_property("--ch", &format!("{}px", cell.1));
        }
        let size = (((f64::from(high) / cell.1) as usize).max(1), ((f64::from(wide) / cell.0) as usize).max(2));
        if size != self.size.replace(size) {
            self.screen.borrow_mut().resize(size.0, size.1);
            self.selected.set(None);
            app::send("pty.resize", json!({ "id": self.id, "rows": size.0, "cols": size.1 }));
        }
        self.draw();
    }

    fn set_label(&self) {
        let title = self.title.borrow();
        self.label.set_text_content(Some(&if self.alive.get() { title.clone() } else { format!("{title} (ended)") }));
    }

    // ---- selecting

    /// Between these, in order
    fn range(&self) -> Option<(Place, Place)> {
        let (a, b) = self.selected.get()?;
        let gone = self.screen.borrow().gone();
        let (from, to) = (a.min(b), a.max(b));
        // its first lines may have been thrown away since
        (to.0 >= gone && from != to).then_some((from.max((gone, 0)), to))
    }
    fn selected_in(&self, line: usize, cols: usize) -> (usize, usize) {
        match self.selected.get().map(|(a, b)| (a.min(b), a.max(b))) {
            Some((from, to)) if from != to && (from.0..=to.0).contains(&line) => (if line == from.0 { from.1 } else { 0 }, if line == to.0 { to.1 } else { cols }),
            _ => (0, 0),
        }
    }
    fn selection(&self) -> String {
        let Some((from, to)) = self.range() else { return String::new() };
        let s = self.screen.borrow();
        s.text((from.0 - s.gone(), from.1), (to.0 - s.gone(), to.1))
    }
    fn copy(&self) {
        let text = self.selection();
        if !text.is_empty() {
            spawn_local(async move {
                if JsFuture::from(window().navigator().clipboard().write_text(&text)).await.is_err() {
                    app::toast("This window may not use the clipboard", "error", 4000);
                }
            });
        }
    }

    /// Which character is there? The column can be halfway to the next.
    fn at(&self, x: f64, y: f64, between: bool) -> (usize, usize) {
        let r = self.seen.get_bounding_client_rect();
        let (width, height) = self.cell.get();
        let s = self.screen.borrow();
        let row = ((y - r.top()) / height).max(0.0) as usize;
        let col = (x - r.left()) / width;
        let col = if between { col.round().max(0.0) as usize } else { (col.max(0.0) as usize).min(s.cols - 1) };
        (row.min(s.rows - 1), col.min(s.cols))
    }
    fn place(&self, x: f64, y: f64, between: bool) -> Place {
        let (row, col) = self.at(x, y, between);
        (self.top() + row + self.screen.borrow().gone(), col)
    }

    /// The word there, or the whole line, wrapped parts too
    fn whole(&self, (line, col): Place, much: u8) -> (Place, Place) {
        let s = self.screen.borrow();
        let n = line.saturating_sub(s.gone());
        if much > 2 {
            let goes_on = |n: usize| s.line(n).is_some_and(|l| l.wrapped);
            let first = (0..=n).rev().find(|n| !goes_on(*n)).unwrap_or(0);
            let last = (n..s.count()).find(|n| !goes_on(n + 1)).unwrap_or(n);
            return ((first + s.gone(), 0), (last + s.gone(), s.cols));
        }
        let Some(l) = s.line(n) else { return ((line, col), (line, col)) };
        let stops = |c: usize| " ()[]{}',\"`<>|".contains(l.get(c).ch) && l.get(c).width > 0;
        if stops(col) {
            return ((line, col), (line, col + 1));
        }
        let from = (0..=col).rev().take_while(|c| !stops(*c)).last().unwrap_or(col);
        let to = (col..s.cols).take_while(|c| !stops(*c)).last().unwrap_or(col);
        ((line, from), (line, to + 1))
    }

    fn drag_to(self: &Rc<Self>, much: u8, x: f64, y: f64) {
        let Some((from, _)) = self.selected.get() else { return };
        let now = if much == 1 {
            (from, self.place(x, y, true))
        } else {
            let (a, b) = self.selected.get().unwrap_or_default();
            let (c, d) = self.whole(self.place(x, y, false), much);
            // the end it began at stays
            if c < a.min(b) { (a.max(b), c) } else { (a.min(b), d) }
        };
        self.selected.set(Some(now));
        self.draw_soon();
    }

    // ---- the mouse

    /// Does the program want it? Shift keeps it for you.
    fn mouse_is_its(&self, e: &MouseEvent) -> bool {
        !e.shift_key() && self.screen.borrow().modes.mouse != Mouse::Off
    }
    fn tell(&self, what: Click, e: &MouseEvent) {
        let (row, col) = self.at(e.client_x().into(), e.client_y().into(), false);
        if matches!(what, Click::Move(_)) && self.mouse_at.get() == (row, col) {
            return;
        }
        self.mouse_at.set((row, col));
        let said = screen::click(what, row, col, held(e.ctrl_key(), e.alt_key(), e.shift_key()), &self.screen.borrow().modes);
        if let Some(said) = said {
            self.send(&said);
        }
    }

    fn mouse_down(self: &Rc<Self>, e: &MouseEvent) {
        let button = e.button() as u8;
        if self.mouse_is_its(e) {
            e.prevent_default();
            let _ = self.input.focus();
            self.pressed.set(Some(button));
            self.tell(Click::Down(button), e);
            return;
        }
        if button == 1 {
            // Linux pastes what's selected into whatever is under the mouse:
            // for a moment that's where typing goes
            let r = self.seen.get_bounding_client_rect();
            let style = self.input.style();
            let _ = style.set_property("left", &format!("{}px", f64::from(e.client_x()) - r.left() - 10.0));
            let _ = style.set_property("top", &format!("{}px", f64::from(e.client_y()) - r.top() - 10.0));
            let _ = self.input.class_list().add_1("under-mouse");
            let me = self.clone();
            later(300, move || {
                let _ = me.input.class_list().remove_1("under-mouse");
                me.draw();
            });
            return;
        }
        e.prevent_default();
        let _ = self.input.focus();
        if button != 0 {
            return;
        }
        let (x, y) = (e.client_x().into(), e.client_y().into());
        let much = e.detail().clamp(1, 3) as u8;
        match (much, self.selected.get()) {
            (1, Some((from, _))) if e.shift_key() => self.selected.set(Some((from, self.place(x, y, true)))),
            (1, _) => self.selected.set(Some((self.place(x, y, true), self.place(x, y, true)))),
            _ => self.selected.set(Some(self.whole(self.place(x, y, false), much))),
        }
        ALL.with(|a| {
            a.drag.replace(Some((self.clone(), much)));
            a.mouse.set((x, y));
        });
        self.draw_soon();
    }

    fn wheel(self: &Rc<Self>, e: &WheelEvent) {
        let its = self.mouse_is_its(e);
        {
            let s = self.screen.borrow();
            if e.ctrl_key() || !its && !(s.full_screen && s.modes.wheel_arrows) {
                return;
            }
        }
        e.prevent_default();
        let lines = match e.delta_mode() {
            WheelEvent::DOM_DELTA_PIXEL => e.delta_y() / self.cell.get().1.max(1.0),
            _ => e.delta_y(),
        };
        let all = self.wheel.get() + lines;
        self.wheel.set(all.fract());
        let (up, times) = (all < 0.0, all.abs() as usize);
        if its {
            // a notch is one turn of the wheel, however far that scrolls
            (0..times.div_ceil(3).min(10)).for_each(|_| self.tell(Click::Wheel(up), e));
        } else if let Some(k) = screen::key(if up { "ArrowUp" } else { "ArrowDown" }, "", Held::default(), &self.screen.borrow().modes) {
            self.send(&k.repeat(times.min(50)));
        }
    }

    fn menu(self: &Rc<Self>, x: i32, y: i32) {
        let me = || self.clone();
        let (a, b, c, d, e) = (me(), me(), me(), me(), me());
        app::popup_menu(
            vec![
                Choice::new("Copy", "Ctrl+Shift+C", move || a.copy()).off(self.selection().is_empty()),
                Choice::new("Paste", "Ctrl+Shift+V", move || {
                    let me = b.clone();
                    spawn_local(async move {
                        let _ = me.input.focus();
                        match JsFuture::from(window().navigator().clipboard().read_text()).await {
                            Ok(text) => me.paste(&text.as_string().unwrap_or_default()),
                            Err(_) => app::toast("This window may not read the clipboard by itself: press Ctrl+Shift+V", "info", 5000),
                        }
                    });
                }),
                Choice::new("Select all", "", move || {
                    let (from, to) = {
                        let s = c.screen.borrow();
                        ((s.gone(), 0), (s.gone() + s.count() - 1, s.cols))
                    };
                    c.selected.set(Some((from, to)));
                    c.draw_soon();
                }),
                Choice::line(),
                Choice::new("Clear", "", move || d.clear()),
                Choice::new("Close", "Ctrl+Shift+W", move || close(&e.id)),
            ],
            x,
            y,
        );
    }

    fn clear(self: &Rc<Self>) {
        self.screen.borrow_mut().clear();
        self.selected.set(None);
        self.follows.set(true);
        self.draw_soon();
    }

    // ---- the keyboard

    fn key(self: &Rc<Self>, e: &KeyboardEvent) {
        // an input method has it
        if e.is_composing() || e.key_code() == 229 || e.meta_key() {
            return;
        }
        let (key, code) = (e.key(), e.code());
        let held = held(e.ctrl_key(), e.alt_key(), e.shift_key());
        if held.ctrl && held.shift && !held.alt {
            match code.as_str() {
                "KeyC" => {
                    e.prevent_default();
                    return self.copy();
                }
                // the browser pastes
                "KeyV" => return,
                _ => {}
            }
        }
        match (key.as_str(), held) {
            ("Insert", Held { ctrl: true, shift: false, .. }) => {
                e.prevent_default();
                return self.copy();
            }
            ("Insert", Held { ctrl: false, shift: true, .. }) => return,
            ("PageUp" | "PageDown", Held { ctrl: false, alt: false, shift: true }) => {
                e.prevent_default();
                let page = self.el.client_height();
                return self.el.set_scroll_top(self.el.scroll_top() + if key == "PageUp" { -page } else { page });
            }
            _ => {}
        }
        // AltGr writes characters, and Windows says it's Ctrl and Alt
        if e.get_modifier_state("AltGraph") && key.chars().count() == 1 {
            return;
        }
        let sent = screen::key(&key, &code, held, &self.screen.borrow().modes);
        if let Some(sent) = sent {
            e.prevent_default();
            self.typed(&sent);
        }
    }

    /// Characters, from the keyboard or an input method
    fn take_input(self: &Rc<Self>) {
        let text = self.input.value();
        self.input.set_value("");
        if !text.is_empty() {
            self.typed(&text);
        }
    }

    fn listen(self: &Rc<Self>) {
        let on = |to: &El, event: &str, f: fn(&Rc<Term>, Event)| {
            let me = self.clone();
            drop(to.clone().on(event, move |e: Event| f(&me, e)));
        };
        let input = El(self.input.clone().unchecked_into());
        on(&input, "keydown", |t, e| t.key(e.unchecked_ref()));
        on(&input, "input", |t, e| {
            if !e.unchecked_ref::<web_sys::InputEvent>().is_composing() {
                t.take_input();
            }
        });
        on(&input, "compositionend", |t, _| {
            // some browsers have one more `input` after this, some don't
            let me = t.clone();
            later(0, move || me.take_input());
        });
        on(&input, "paste", |t, e| {
            e.prevent_default();
            let text = e.unchecked_ref::<ClipboardEvent>().clipboard_data().and_then(|d| d.get_data("text/plain").ok());
            t.paste(&text.unwrap_or_default());
        });
        on(&input, "copy", |t, e| {
            let text = t.selection();
            if let Some(d) = e.unchecked_ref::<ClipboardEvent>().clipboard_data().filter(|_| !text.is_empty()) {
                e.prevent_default();
                let _ = d.set_data("text/plain", &text);
            }
        });
        for (event, code) in [("focus", "\x1b[I"), ("blur", "\x1b[O")] {
            let me = self.clone();
            drop(input.clone().on(event, move |_: Event| {
                if me.screen.borrow().modes.focus {
                    me.send(code);
                }
                me.draw_soon();
            }));
        }
        on(&self.seen, "mousedown", |t, e| t.mouse_down(e.unchecked_ref()));
        on(&self.seen, "mousemove", |t, e| {
            let e: &MouseEvent = e.unchecked_ref();
            if t.mouse_is_its(e) {
                t.tell(Click::Move(t.pressed.get()), e);
            }
        });
        on(&self.el, "contextmenu", |t, e| {
            e.prevent_default();
            let e: &MouseEvent = e.unchecked_ref();
            if !t.mouse_is_its(e) {
                t.menu(e.client_x(), e.client_y());
            }
        });
        on(&self.el, "scroll", |t, _| {
            let (above, height) = (t.screen.borrow().above(), t.cell.get().1);
            t.follows.set(f64::from(t.el.scroll_top()) >= above as f64 * height - height / 2.0);
            t.draw_soon();
        });
        // the browser would rather promise nothing is prevented here
        let me = self.clone();
        let options = web_sys::AddEventListenerOptions::new();
        options.set_passive(false);
        let _ = self.el.add_event_listener_with_callback_and_add_event_listener_options("wheel", &callback(move |e: Event| me.wheel(e.unchecked_ref())), &options);
    }
}

// ---- all of them

fn make(id: &str, title: &str, replay: &str) -> Option<Rc<Term>> {
    let input = el("textarea").class("vt-input").attr("aria-label", &format!("Terminal: {title}")).attr("rows", "1").attr("autocapitalize", "off").attr("autocomplete", "off").attr("autocorrect", "off").attr("spellcheck", "false");
    let seen = div("vt-seen");
    let label = button("term-label", title).tip(&format!("{title} (right-click for more)"));
    let x = button("term-x", "×").tip("Close this terminal (Ctrl+Shift+W)").attr("aria-label", &format!("Close {title}"));
    let me = Rc::new(Term {
        id: id.into(),
        title: RefCell::new(title.into()),
        alive: Cell::new(true),
        screen: RefCell::new(Screen::new(24, 80)),
        tab: div("term-tab").kid((&label, &x)),
        label,
        el: div("vt"),
        all: div("vt-all"),
        seen: seen.kid(&input),
        input: input.is(),
        rows: RefCell::default(),
        cell: Cell::default(),
        size: Cell::default(),
        follows: Cell::new(true),
        waiting: Cell::new(false),
        selected: Cell::new(None),
        pressed: Cell::new(None),
        mouse_at: Cell::new((usize::MAX, 0)),
        wheel: Cell::new(0.0),
    });
    me.all.add(&me.seen);
    me.el.add(&me.all);
    ALL.with(|a| {
        me.screen.borrow_mut().colors = a.looks.borrow().colors;
        let parts = a.parts.borrow();
        let parts = parts.as_ref()?;
        parts.host.add(&me.el);
        let _ = parts.tabs.insert_before(&me.tab, parts.tabs.find(".term-new").as_deref().map(AsRef::as_ref));
        a.list.borrow_mut().push(me.clone());
        Some(())
    })?;
    me.listen();
    let (shown, closed, middle, menu) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
    drop(me.label.clone().click(move || activate(&shown)));
    drop(x.on("click", move |e: Event| {
        e.stop_propagation();
        close(&closed);
    }));
    drop(me.tab.clone().on("mousedown", move |e: MouseEvent| {
        if e.button() == 1 {
            e.prevent_default();
            close(&middle);
        }
    }));
    drop(me.tab.clone().on("contextmenu", move |e: MouseEvent| {
        e.prevent_default();
        tab_menu(&menu, e.client_x(), e.client_y());
    }));
    // the questions in it were answered the first time
    me.print(replay);
    activate(id);
    show_none();
    Some(me)
}

fn show_none() {
    ALL.with(|a| {
        if let Some(p) = &*a.parts.borrow() {
            p.none.set_hidden(!a.list.borrow().is_empty());
        }
    });
}

fn tab_menu(id: &str, x: i32, y: i32) {
    let Some(t) = find(id) else { return };
    let others: Vec<String> = ALL.with(|a| a.list.borrow().iter().map(|o| o.id.clone()).filter(|o| o != id).collect());
    let ended: Vec<String> = ALL.with(|a| a.list.borrow().iter().filter(|o| !o.alive.get()).map(|o| o.id.clone()).collect());
    let (me, renamed, cleared) = (id.to_string(), t.clone(), t);
    app::popup_menu(
        vec![
            Choice::new("Close", "Ctrl+Shift+W", move || close(&me)),
            Choice::new("Close the others", "", move || others.iter().for_each(|o| close(o))),
            Choice::new(&format!("Close ended terminals ({})", ended.len()), "", {
                let ended = ended.clone();
                move || ended.iter().for_each(|o| close(o))
            })
            .off(ended.is_empty()),
            Choice::line(),
            Choice::new("Rename...", "", move || {
                let t = renamed.clone();
                spawn_local(async move {
                    let now = t.title.borrow().clone();
                    if let Some(name) = app::prompt("Rename terminal", "Name", &now, "", "").await.filter(|n| !n.is_empty()) {
                        t.title.replace(name);
                        t.set_label();
                    }
                });
            }),
            Choice::new("Clear", "", move || cleared.clear()),
            Choice::new("New terminal", "Ctrl+Shift+T", || app::run("term.new")),
        ],
        x,
        y,
    );
}

fn activate(id: &str) {
    ALL.with(|a| {
        a.active.replace(Some(id.into()));
        for t in a.list.borrow().iter() {
            t.el.set_hidden(t.id != id);
            let _ = t.tab.class_list().toggle_with_force("active", t.id == id);
        }
    });
    show_active(true);
}

fn show_active(focus: bool) {
    next_frame(move || {
        if let Some(t) = active() {
            t.fit();
            if focus {
                let _ = t.input.focus();
            }
        }
    });
}

fn close(id: &str) {
    if find(id).is_some() {
        // gone from the window now, whatever the backend says
        remove(id);
        app::send("pty.close", json!({ "id": id }));
    }
}

fn remove(id: &str) {
    let Some(t) = find(id) else { return };
    t.el.remove();
    t.tab.remove();
    let next = ALL.with(|a| {
        a.list.borrow_mut().retain(|o| o.id != id);
        if a.active.borrow().as_deref() != Some(id) {
            return None;
        }
        a.active.replace(None);
        a.list.borrow().last().map(|t| t.id.clone())
    });
    if let Some(next) = next {
        activate(&next);
    }
    show_none();
}

async fn open(cwd: Option<String>) -> Result<(), String> {
    ALL.with(|a| a.opening.set(true));
    if !app::panel_shows("terminal") {
        app::show_panel("terminal");
    }
    let cwd = cwd.or_else(app::workspace).unwrap_or_else(|| "~".into());
    let r = app::call("pty.open", json!({ "cwd": cwd })).await;
    ALL.with(|a| a.opening.set(false));
    let r = r?;
    let id = r["id"].as_str().unwrap_or("");
    if find(id).is_none() {
        make(id, r["title"].as_str().unwrap_or(""), "");
    }
    activate(id);
    Ok(())
}

/// Commands go to a shell: not into a program you ran (Ctrl+F9), gdb or a man
/// page
fn is_shell(t: &Term) -> bool {
    let title = t.title.borrow();
    let program = ["run", "gdb", "sandbox"].iter().any(|p| title.strip_prefix(p).is_some_and(|rest| rest.starts_with([':', ' '])));
    t.alive.get() && !program && !title.starts_with("man ")
}

/// Into the terminal you're in if it's a shell, else the newest shell, else a
/// new one
pub async fn paste(text: String) {
    let shell = || active().filter(|t| is_shell(t)).or_else(|| ALL.with(|a| a.list.borrow().iter().rev().find(|t| is_shell(t)).cloned()));
    let mut to = shell();
    if to.is_none() {
        if let Err(e) = open(None).await {
            return app::toast(&e, "error", 6000);
        }
        app::sleep(400).await;
        to = shell();
    }
    let Some(t) = to else { return };
    app::show_panel("terminal");
    if active().is_none_or(|a| a.id != t.id) {
        activate(&t.id);
    }
    t.paste(&text);
    let _ = t.input.focus();
}

fn new_looks() {
    let look = app::terminal_look();
    let rgb = |v: &Value| {
        let hex = v.as_str().unwrap_or("").trim_start_matches('#');
        let part = |i: usize| if hex.len() == 3 { hex.get(i..i + 1).and_then(|h| u8::from_str_radix(h, 16).ok()).map(|n| n * 17) } else { hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()) };
        (part(0).unwrap_or(0), part(1).unwrap_or(0), part(2).unwrap_or(0))
    };
    let mut vars = String::new();
    for (n, c) in look["ansi"].as_array().into_iter().flatten().enumerate() {
        let _ = write!(vars, "--a{n}:{};", c.as_str().unwrap_or("inherit"));
    }
    for (name, key) in [("sel-bg", "selectedBg"), ("sel-fg", "selectedFg")] {
        if let Some(c) = look[key].as_str() {
            let _ = write!(vars, "--{name}:{c};");
        }
    }
    let colors = [rgb(&look["fg"]), rgb(&look["bg"])];
    let list = ALL.with(|a| {
        if let Some(p) = &*a.parts.borrow() {
            let _ = p.host.set_attribute("style", &vars);
        }
        a.looks.replace(Looks { vars, colors, cursor: look["cursor"].as_str().unwrap_or("").into() });
        a.list.borrow().clone()
    });
    for t in list {
        t.screen.borrow_mut().colors = colors;
        t.fit();
    }
}

fn build(panel: &El) {
    let new = button("term-new", "+").tip("New terminal (Ctrl+Shift+T)").click(|| app::run("term.new"));
    let none = div("term-empty muted").kid("No terminals open. Click + or press Ctrl+Shift+T for a new one.");
    let tabs = div("term-tabs").attr("role", "tablist").kid(new);
    let host = div("term-host").attr("style", &ALL.with(|a| a.looks.borrow().vars.clone())).kid(&none);
    panel.add((&tabs, &host));
    let resized = ResizeObserver::new(&callback(|_: JsValue| {
        if let Some(t) = active() {
            t.fit();
        }
    }));
    if let Ok(r) = resized {
        r.observe(&host);
    }
    ALL.with(|a| a.parts.replace(Some(Parts { tabs, host, none })));
    spawn_local(async {
        let list = app::call("pty.list", json!({})).await.unwrap_or_default();
        let list = list.as_array().map_or(&[][..], Vec::as_slice);
        for s in list {
            let id = s["id"].as_str().unwrap_or("");
            if find(id).is_some() {
                continue;
            }
            if let Some(t) = make(id, s["title"].as_str().unwrap_or(""), s["replay"].as_str().unwrap_or(""))
                && s["alive"] == false
            {
                t.alive.set(false);
                t.set_label();
            }
        }
        if list.is_empty() && ALL.with(|a| !a.opening.get() && a.list.borrow().is_empty()) {
            app::run("term.new");
        }
        show_none();
    });
}

/// While a button is down, the mouse can be anywhere
fn follow_the_mouse() {
    on_window("mousemove", |e| {
        let e: &MouseEvent = e.unchecked_ref();
        let at = (e.client_x().into(), e.client_y().into());
        ALL.with(|a| {
            a.mouse.set(at);
            if let Some((t, much)) = &*a.drag.borrow() {
                t.drag_to(*much, at.0, at.1);
            }
        });
    });
    on_window("mouseup", |e| {
        let e: &MouseEvent = e.unchecked_ref();
        if let Some((t, _)) = ALL.with(|a| a.drag.take()) {
            let text = t.selection();
            // Linux: what you select, the middle button pastes
            if !text.is_empty() && window().navigator().user_agent().is_ok_and(|a| a.contains("Linux")) {
                t.input.set_value(&text);
                t.input.select();
            }
        }
        let list = ALL.with(|a| a.list.borrow().clone());
        for t in list {
            if let Some(b) = t.pressed.take() {
                t.tell(Click::Up(b), e);
            }
        }
    });
    // held above or below, it scrolls
    let scroll = callback(|_: JsValue| {
        let Some((t, much)) = ALL.with(|a| a.drag.borrow().clone()) else { return };
        let (x, y) = ALL.with(|a| a.mouse.get());
        let r = t.el.get_bounding_client_rect();
        let by = if y < r.top() { -1 } else { i32::from(y > r.bottom()) };
        if by != 0 {
            t.el.set_scroll_top(t.el.scroll_top() + by * t.cell.get().1 as i32 * 2);
            t.drag_to(much, x, y);
        }
    });
    let _ = window().set_interval_with_callback_and_timeout_and_arguments_0(&scroll, 50);
}

pub fn init() {
    new_looks();
    app::add_panel_shown("terminal", "Terminal", |panel| build(&panel), show_active);
    app::on("pty.opened", |d| {
        let id = d["id"].as_str().unwrap_or("");
        if find(id).is_none() {
            make(id, d["title"].as_str().unwrap_or(""), "");
        }
    });
    app::on("pty.data", |d| {
        if let Some(t) = find(d["id"].as_str().unwrap_or("")) {
            let answers = t.print(d["data"].as_str().unwrap_or(""));
            if !answers.is_empty() {
                t.send(&answers);
            }
        }
    });
    app::on("pty.exit", |d| {
        if let Some(t) = find(d["id"].as_str().unwrap_or("")) {
            t.alive.set(false);
            t.set_label();
        }
    });
    app::on("pty.closed", |d| remove(d["id"].as_str().unwrap_or("")));
    app::on_theme(new_looks);
    app::when_fonts_are_ready(|| {
        if let Some(t) = active() {
            t.fit();
        }
    });
    follow_the_mouse();
    app::command("term.toggle", "Terminal", &["F5", "Ctrl+`"], false, || async {
        app::toggle_panel("terminal");
        Ok(())
    });
    app::command_with("term.new", "New terminal", &["Ctrl+Shift+T"], open);
    app::command("term.close", "Close terminal", &["Ctrl+Shift+W"], false, || async {
        if let Some(t) = active() {
            close(&t.id);
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(text: &str, cursor: Option<(usize, &str)>, selected: (usize, usize)) -> String {
        let mut s = Screen::new(1, 10);
        s.print(text);
        row_html(s.line(0), 10, cursor, selected)
    }

    #[test]
    fn rows() {
        assert_eq!(html("a<b & c  ", None, (0, 0)), "a&lt;b &amp; c");
        assert_eq!(html("a\x1b[31mbc\x1b[0md", None, (0, 0)), "a<span class=\"\" style=\"color:var(--a1);\">bc</span>d");
        assert_eq!(html("ab", Some((3, "cur block")), (0, 0)), "ab <span class=\"cur block\" style=\"\"> </span>");
        assert_eq!(html("abc", None, (1, 2)), "a<span class=\"sel\" style=\"\">b</span>c");
        assert_eq!(html("漢é", None, (0, 0)), "<span class=\"w2\" style=\"\">漢</span><span class=\"w1\" style=\"\">é</span>");
    }

    #[test]
    fn colours() {
        assert_eq!(color(Color::Index(208), ""), "#ff8700");
        assert_eq!(color(Color::Index(244), ""), "#808080");
        assert_eq!(css(Style { fg: Color::Index(1), flags: BOLD, ..Style::default() }), "color:var(--a9);font-weight:bold;");
        assert_eq!(css(Style { flags: INVERSE, ..Style::default() }), "color:var(--term-bg);background:var(--term-fg);");
    }
}
