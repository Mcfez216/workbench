//! The editor itself: draws a `Text`, takes the keys and the mouse, and has
//! what goes around it: margins, finding, completion, hints. Only the lines
//! you see are in the page. text.rs, vim.rs and emacs.rs do the editing;
//! lsp.rs asks clangd and rust-analyzer.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::rc::{Rc, Weak};

use js_sys::Function;
use serde_json::Value;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{ClipboardEvent, Event, HtmlElement, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, MouseEvent, Node, ResizeObserver};

use crate::app::{self, Choice};
use crate::banned;
use crate::dom::{El, button, callback, div, document, el, later, on_window, span, window};
use crate::emacs::Emacs;
use crate::lsp;
use crate::snippets::{self, Fields, Snippet};
use crate::syntax::{self, Kind, Lang};
use crate::text::{Edit, Find, Finder, Pos, Sel, Step, Text, To, at, from_utf16, utf16};
use crate::vim::{Ask, Mode, Place, Vim};

#[derive(Clone, PartialEq, Debug)]
pub struct Problem {
    pub from: Pos,
    pub to: Pos,
    /// error, warning, info
    pub severity: String,
    pub message: String,
    pub source: String,
}

/// One line of the profiler's answer
#[derive(Clone, PartialEq)]
struct Heat {
    own: f64,
    all: f64,
    tip: String,
}

enum Keys {
    Standard,
    Vim(Box<Vim>),
    Emacs(Box<Emacs>),
}

#[derive(Clone, Copy, PartialEq)]
enum Reveal {
    Near,
    Center,
    Top,
    Bottom,
}

/// One of the list you pick from
#[derive(Clone, Default)]
pub struct Offer {
    pub label: String,
    pub detail: String,
    pub kind: &'static str,
    pub info: String,
    /// What typing is compared with
    pub filter: String,
    pub sort: String,
    pub insert: Snippet,
    /// What it replaces, if the server says so
    pub place: Option<(Pos, Pos)>,
    pub more: Vec<Edit>,
    /// The server's own words, to ask it more
    pub raw: Value,
    pub ours: bool,
}
struct Offers {
    from: Pos,
    list: Vec<Offer>,
    shown: Vec<usize>,
    at: usize,
    unfinished: bool,
    el: El,
}

pub struct State {
    pub text: Text,
    /// How each line begins, as far as they're known
    states: Vec<syntax::State>,
    known: usize,
    /// How high each line is, without what's below it
    high: Vec<f64>,
    tops: Vec<f64>,
    tops_ok: bool,
    keys: Keys,
    read_only: bool,
    wrap: bool,
    numbers: bool,
    banned: bool,
    snippets: bool,
    trailing: bool,
    /// Lines with something to say, from 0
    breakpoints: Vec<usize>,
    can_break: bool,
    exec: Option<usize>,
    runtime: BTreeMap<usize, String>,
    coverage: BTreeMap<usize, u64>,
    profile: BTreeMap<usize, Heat>,
    marked: Vec<usize>,
    pub problems: Vec<Problem>,
    /// First and last line; what's between isn't shown
    folds: Vec<(usize, usize)>,
    look: Option<Find>,
    fields: Option<Fields>,
    offers: Option<Offers>,
    reveal: Option<Reveal>,
    /// The editor's cell
    wide: f64,
    line_high: f64,
    /// Which lines are drawn, and what they look like
    rows: Vec<Row>,
    gutter_html: String,
    layers: (String, String),
    seen: (usize, usize),
    longest: usize,
}
struct Row {
    line: usize,
    message: bool,
    class: String,
    html: String,
    el: El,
}

#[derive(Default)]
struct Heard {
    change: Option<Function>,
    select: Option<Function>,
    breakpoints: Option<Function>,
}

pub struct Editor {
    me: Weak<Editor>,
    pub root: El,
    scroller: El,
    inner: El,
    gutters: El,
    body: El,
    below: El,
    content: El,
    above: El,
    input: HtmlTextAreaElement,
    panel: El,
    pub st: RefCell<State>,
    drawing: Cell<bool>,
    heard: RefCell<Heard>,
    pub file: String,
    pub server: RefCell<Option<Rc<lsp::File>>>,
    /// Goes up when what a server is asked is no longer wanted
    turn: Cell<u32>,
    tip: RefCell<Option<El>>,
    hint: RefCell<Option<El>>,
    hover: Cell<u32>,
    drag: Cell<Option<Drag>>,
    mouse: Cell<(f64, f64)>,
    composing: Cell<bool>,
    escaped: Cell<bool>,
    watch: RefCell<Option<ResizeObserver>>,
    told: Cell<(u64, Pos)>,
}
#[derive(Clone, Copy)]
struct Drag {
    /// 1 letters, 2 words, 3 lines
    much: u8,
    first: (Pos, Pos),
    block: bool,
    adds: bool,
}

thread_local! {
    static ALL: RefCell<Vec<Weak<Editor>>> = const { RefCell::new(vec![]) };
    /// The last text we copied: were they whole lines, were there several?
    static COPIED: RefCell<(String, bool, Vec<String>)> = const { RefCell::new((String::new(), false, vec![])) };
}

pub fn of_file(file: &str) -> Option<Rc<Editor>> {
    ALL.with(|a| a.borrow().iter().filter_map(Weak::upgrade).find(|e| e.file == file))
}

fn escape(text: &str) -> String {
    let mut s = String::new();
    syntax::escape(&mut s, text);
    s
}
fn next_frame(f: impl FnOnce() + 'static) {
    let _ = window().request_animation_frame(Closure::once_into_js(f).unchecked_ref::<Function>());
}

pub fn lang_of(file: &str) -> Lang {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let ext = base.rsplit_once('.').map_or(String::new(), |e| e.1.to_lowercase());
    match app::file_language(file).as_deref() {
        Some("cpp") => return Lang::Cpp,
        Some("c") => return Lang::C,
        Some("rust") => return Lang::Rust,
        _ => {}
    }
    match (base, ext.as_str()) {
        ("CMakeLists.txt", _) | (_, "cmake") => Lang::Cmake,
        ("Makefile" | "makefile" | "GNUmakefile" | "GNUMakefile", _) | (_, "mk") => Lang::Make,
        (".bashrc" | ".bash_profile" | ".profile", _) | (_, "sh" | "bash" | "zsh") => Lang::Shell,
        (_, "md" | "markdown") => Lang::Markdown,
        (_, "patch" | "diff" | "eml") => Lang::Diff,
        (".gitconfig", _) | (_, "ini" | "conf" | "config" | "cfg" | "toml") => Lang::Config,
        (".clangd" | ".clang-format" | ".clang-tidy", _) | (_, "yaml" | "yml") => Lang::Yaml,
        (_, "lua") => Lang::Lua,
        (_, "ps1" | "psm1") => Lang::PowerShell,
        (_, "py") => Lang::Python,
        (_, "el" | "lisp") => Lang::Lisp,
        (_, "json") => Lang::Json,
        _ => Lang::Text,
    }
}
fn is_code(l: Lang) -> bool {
    matches!(l, Lang::C | Lang::Cpp | Lang::Rust)
}

/// A range of a line that looks different
struct Mark {
    from: usize,
    to: usize,
    class: &'static str,
    tip: String,
}

/// The unsafe functions called in this line of C
fn banned_in(line: &str) -> Vec<(usize, usize, String, &'static str)> {
    let mut out = vec![];
    if !line.contains('(') {
        return out;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(start) = line[from..].find(word).map(|n| n + from) {
        let end = line[start..].find(|c| !word(c)).map_or(line.len(), |n| n + start);
        if let Some(why) = banned::why(&line[start..end])
            && line[end..].trim_start().starts_with('(')
        {
            out.push((start, end, line[start..end].to_string(), why));
        }
        from = end;
    }
    out
}

/// The line as HTML: its colours, with the marks in them
fn html(line: &str, tokens: &[(usize, Kind)], marks: &[Mark]) -> String {
    let mut out = String::with_capacity(line.len() * 2);
    let mut cuts: Vec<usize> = marks.iter().flat_map(|m| [m.from, m.to]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut cut = 0;
    let mut from = 0;
    let end = [(line.len(), Kind::Plain)];
    for (to, kind) in tokens.iter().chain(&end) {
        while from < *to {
            while cuts.get(cut).is_some_and(|c| *c <= from) {
                cut += 1;
            }
            let stop = cuts.get(cut).map_or(*to, |c| *to.min(c));
            let mut class = kind.class().to_string();
            let mut tip = "";
            for m in marks.iter().filter(|m| m.from <= from && stop <= m.to) {
                if !class.is_empty() {
                    class.push(' ');
                }
                class += m.class;
                if !m.tip.is_empty() {
                    tip = &m.tip;
                }
            }
            let text = visible(&line[from..stop]);
            if class.is_empty() {
                out += &escape(&text);
            } else {
                let _ = write!(out, "<span class=\"{class}\"");
                if !tip.is_empty() {
                    let _ = write!(out, " title=\"{}\"", escape(tip).replace('"', "&quot;"));
                }
                let _ = write!(out, ">{}</span>", escape(&text));
            }
            from = stop;
        }
    }
    if out.is_empty() { "<br>".into() } else { out }
}
/// Characters you'd never see get a picture, as long as they were
fn visible(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' => '\t',
            '\0'..='\x1f' => char::from_u32(0x2400 + c as u32).unwrap_or(c),
            '\x7f' => '␡',
            '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{ad}' => '•',
            c => c,
        })
        .collect()
}

fn percent(n: f64) -> String {
    if n >= 10.0 { format!("{n:.0}%") } else { format!("{n:.1}%") }
}
fn heat(own: f64) -> usize {
    if own >= 25.0 {
        3
    } else if own >= 8.0 {
        2
    } else {
        usize::from(own >= 1.0)
    }
}

/// `:` commands of the app, how much of the name is enough, and what they run;
/// the vault's cpp-path.lua has the same
const COMMANDS: &[(&str, usize, &str)] = &[
    ("write", 1, "file.save"),
    ("quit", 1, "file.close"),
    ("wq", 2, "file.save file.close"),
    ("xit", 1, "file.save file.close"),
    ("wall", 2, "file.saveAll"),
    ("make", 3, "build.build"),
    ("CMakeConfigure", 6, "build.configure"),
    ("CMakeBuild", 6, "build.build"),
    ("CTestAll", 6, "test.all"),
    ("CTestHere", 6, "test.here"),
    ("Format", 4, "edit.format"),
    ("Judge", 3, "judge.open"),
    ("A", 1, "edit.otherFile"),
];
const MAPS: &[(&str, &str)] = &[("\\cc", ":CMakeConfigure<CR>"), ("\\cb", ":CMakeBuild<CR>"), ("\\ct", ":CTestAll<CR>"), ("\\cf", ":CTestHere<CR>")];

impl State {
    fn vim(&self) -> Option<&Vim> {
        if let Keys::Vim(v) = &self.keys { Some(v) } else { None }
    }

    /// What's selected, as it shows
    fn selection(&self) -> Vec<Sel> {
        match self.vim() {
            Some(v) if !matches!(v.mode, Mode::Insert | Mode::Replace | Mode::Normal) => v.selection(&self.text),
            _ => self.text.sels.iter().filter(|s| !s.is_empty()).copied().collect(),
        }
    }

    fn hidden(&self, line: usize) -> bool {
        self.folds.iter().any(|(a, b)| *a < line && line <= *b)
    }

    fn state(&mut self, line: usize) -> syntax::State {
        self.known = self.known.min(self.text.touched);
        self.text.touched = usize::MAX;
        self.states.resize(self.text.count() + 1, syntax::State::Code);
        while self.known < line {
            self.states[self.known + 1] = syntax::line(self.text.lang, &self.states[self.known], self.text.line(self.known)).1;
            self.known += 1;
        }
        self.states[line].clone()
    }

    fn tops(&mut self) {
        if self.tops_ok {
            return;
        }
        self.tops_ok = true;
        self.high.resize(self.text.count(), self.line_high);
        self.tops.clear();
        let mut y = 0.0;
        for n in 0..self.high.len() {
            self.tops.push(y);
            if !self.hidden(n) {
                y += self.high[n] + if self.runtime.contains_key(&n) { self.line_high } else { 0.0 };
            }
        }
        self.tops.push(y);
        let long = (0..self.text.count()).max_by_key(|n| self.text.line(*n).len()).unwrap_or(0);
        self.longest = self.text.column(at(long, self.text.line(long).len()));
    }
    fn line_at_y(&self, y: f64) -> usize {
        let n = self.tops.partition_point(|t| *t <= y).saturating_sub(1).min(self.text.count() - 1);
        // folded lines are where the next one is
        (0..=n).rev().find(|n| !self.hidden(*n)).unwrap_or(0)
    }

    /// Everything that hangs on a line goes with it
    fn follow(&mut self, edits: &[Edit]) {
        for e in edits {
            let added = e.text.matches('\n').count();
            let removed = e.to.line - e.from.line;
            if self.high.len() > e.to.line && (added != removed || self.wrap) {
                self.high.splice(e.from.line..=e.to.line, std::iter::repeat_n(self.line_high, added + 1));
            }
            let line = |n: usize| e.moves(at(n, 0), true).line;
            for b in &mut self.breakpoints {
                *b = line(*b);
            }
            self.breakpoints.sort_unstable();
            self.breakpoints.dedup();
            let touched = e.from.line..=e.from.line + added;
            self.runtime = std::mem::take(&mut self.runtime).into_iter().map(|(n, m)| (line(n), m)).filter(|(n, _)| !touched.contains(n)).collect();
            self.folds = self.folds.iter().map(|(a, b)| (line(*a), line(*b))).filter(|(a, b)| a < b && !(e.from.line > *a && e.from.line <= *b)).collect();
            for p in &mut self.problems {
                (p.from, p.to) = (e.moves(p.from, false), e.moves(p.to, false));
            }
        }
        if !edits.is_empty() {
            self.tops_ok = false;
            self.exec = None;
            self.coverage.clear();
            self.profile.clear();
            self.marked.clear();
            if let Some(f) = &mut self.fields {
                f.moved(edits);
            }
        }
        // a folded place you go to opens
        let heads: Vec<usize> = self.text.sels.iter().map(|s| s.head.line).collect();
        let before = self.folds.len();
        self.folds.retain(|(a, b)| !heads.iter().any(|h| a < h && h <= b));
        if self.folds.len() != before {
            self.tops_ok = false;
        }
        if self.fields.as_ref().is_some_and(|f| !f.holds(self.text.head())) {
            self.fields = None;
        }
    }

    fn draw_line(&mut self, n: usize, matching: &[Pos], same: Option<&Finder>, look: Option<&Finder>) -> (String, String) {
        let state = self.state(n);
        let line = self.text.line(n);
        let tokens = if line.len() > 20_000 { vec![] } else { syntax::line(self.text.lang, &state, line).0 };
        let mut marks: Vec<Mark> = vec![];
        let mut mark = |from: usize, to: usize, class: &'static str, tip: &str| marks.push(Mark { from, to, class, tip: tip.into() });
        if let Some(f) = look {
            let s = self.text.sels[self.text.main];
            for r in f.in_line(line) {
                let here = at(n, r.start) == s.from() && at(n, r.end) == s.to();
                mark(r.start, r.end, if here { "ed-searchMatch ed-searchMatch-selected" } else { "ed-searchMatch" }, "");
            }
        } else if let Some(f) = same {
            for r in f.in_line(line) {
                if !self.text.sels.iter().any(|s| s.from() == at(n, r.start)) {
                    mark(r.start, r.end, "ed-selectionMatch", "");
                }
            }
        }
        for p in matching.iter().filter(|p| p.line == n) {
            mark(p.col, p.col + 1, "ed-matchingBracket", "");
        }
        let cursor_here = self.text.sels.iter().any(|s| s.head.line == n && s.head.col == line.len());
        let end = line.trim_end_matches([' ', '\t']).len();
        if self.trailing && end < line.len() && !(cursor_here && end == 0) {
            mark(end, line.len(), "ed-trailingSpace", "");
        }
        if is_code(self.text.lang) && line.contains('\t') {
            for (i, _) in line.match_indices('\t') {
                mark(i, i + 1, "ed-hardTab", "");
            }
        }
        for (from, to, _, _) in if self.banned { banned_in(line) } else { vec![] } {
            let kind = tokens.iter().find(|t| t.0 > from).map(|t| t.1);
            if !matches!(kind, Some(Kind::Comment | Kind::String)) {
                mark(from, to, "ed-banned", "");
            }
        }
        for p in self.problems.iter().filter(|p| p.from.line <= n && n <= p.to.line) {
            let from = if p.from.line == n { p.from.col.min(line.len()) } else { 0 };
            let mut to = if p.to.line == n { p.to.col.min(line.len()) } else { line.len() };
            if from == to {
                to = self.text.right(at(n, from)).col.max(from);
            }
            if from < to {
                mark(from, to, match p.severity.as_str() { "error" => "ed-lintRange-error", "warning" => "ed-lintRange-warning", _ => "ed-lintRange-info" }, "");
            }
        }
        let mut html = html(line, &tokens, &marks);
        if self.folds.iter().any(|f| f.0 == n) {
            html += "<span class=\"ed-foldPlaceholder\" title=\"Show it\">…</span>";
        }
        let mut class = String::from("ed-line");
        if self.runtime.contains_key(&n) {
            class += " ed-runtimeLine";
        }
        if self.exec == Some(n) {
            class += " ed-execLine";
        }
        if self.marked.contains(&n) {
            class += " ed-marked";
        }
        if self.coverage.get(&n) == Some(&0) {
            class += " ed-cov-missLine";
        }
        if let Some(h) = self.profile.get(&n).map(|h| heat(h.own)).filter(|h| *h > 0) {
            let _ = write!(class, " ed-prof-heat{h}");
        }
        if !self.read_only && self.text.sels.iter().any(|s| s.head.line == n) {
            class += " ed-activeLine";
        }
        (class, html)
    }

    fn draw_gutters(&self, lines: &[usize]) -> String {
        let mut out = String::new();
        let mut column = |class: &str, cell: &dyn Fn(usize) -> String| {
            let _ = write!(out, "<div class=\"ed-gutter {class}\" style=\"padding-top:{}px\">", lines.first().map_or(0.0, |n| self.tops[*n]));
            for (i, n) in lines.iter().enumerate() {
                let next = lines.get(i + 1).map_or(self.tops[*n] + self.high[*n] + if self.runtime.contains_key(n) { self.line_high } else { 0.0 }, |m| self.tops[*m]);
                let here = !self.read_only && self.text.sels.iter().any(|s| s.head.line == *n);
                let _ = write!(out, "<div class=\"ed-gutterElement{}\" style=\"height:{}px\">{}</div>", if here { " ed-activeLineGutter" } else { "" }, next - self.tops[*n], cell(*n));
            }
            out += "</div>";
        };
        if self.can_break {
            column("ed-bp-gutter", &|n| {
                let mut s = String::new();
                if self.breakpoints.contains(&n) {
                    s += "<span class=\"ed-bp-dot\" title=\"Breakpoint (click to remove)\">●</span>";
                }
                if self.exec == Some(n) {
                    s += "<span class=\"ed-exec-arrow\" title=\"The debugger is paused here\">▶</span>";
                }
                s
            });
        }
        if !self.problems.is_empty() {
            column("ed-gutter-lint", &|n| {
                let here: Vec<&Problem> = self.problems.iter().filter(|p| p.from.line == n).collect();
                let Some(worst) = ["error", "warning", "info"].into_iter().find(|s| here.iter().any(|p| p.severity == *s)) else { return String::new() };
                let text = here.iter().map(|p| p.message.as_str()).collect::<Vec<_>>().join("\n");
                format!("<span class=\"ed-lint-marker-{worst}\" title=\"{}\">{}</span>", escape(&text).replace('"', "&quot;"), match worst { "error" => "●", "warning" => "▲", _ => "■" })
            });
        }
        if self.numbers {
            column("ed-lineNumbers", &|n| (n + 1).to_string());
        }
        if !self.read_only {
            column("ed-foldGutter", &|n| {
                if self.folds.iter().any(|f| f.0 == n) {
                    "<span title=\"Show it\">›</span>".into()
                } else if self.text.fold(n).is_some() {
                    "<span title=\"Fold it\">⌄</span>".into()
                } else {
                    String::new()
                }
            });
        }
        if !self.coverage.is_empty() {
            column("ed-cov-gutter", &|n| match self.coverage.get(&n) {
                None => String::new(),
                Some(0) => "<span class=\"ed-cov-miss\" title=\"never ran\">0</span>".into(),
                Some(c) => format!("<span class=\"ed-cov-hit\" title=\"ran {c} time{}\">{}</span>", if *c == 1 { "" } else { "s" }, if *c > 999 { "1k+".into() } else { c.to_string() }),
            });
        }
        if !self.profile.is_empty() {
            column("ed-prof-gutter", &|n| match self.profile.get(&n) {
                Some(h) if h.own >= 0.5 => format!("<span class=\"ed-prof-own heat-{}\" title=\"{}\">{}</span>", heat(h.own), escape(&h.tip).replace('"', "&quot;"), percent(h.own)),
                Some(h) if h.all >= 0.5 => format!("<span class=\"ed-prof-all\" title=\"{}\">({})</span>", escape(&h.tip).replace('"', "&quot;"), percent(h.all)),
                _ => String::new(),
            });
        }
        out
    }
}

/// The text node and the place in it, `units` UTF-16 units into the line
fn node_at(line: &Node, units: u32) -> Option<(Node, u32)> {
    fn go(node: &Node, left: &mut u32) -> Option<(Node, u32)> {
        let mut kid = node.first_child();
        while let Some(k) = kid {
            if k.node_type() == Node::TEXT_NODE {
                let n = k.node_value().map_or(0, |v| v.encode_utf16().count() as u32);
                if *left < n {
                    return Some((k, *left));
                }
                *left -= n;
            } else if let Some(found) = go(&k, left) {
                return Some(found);
            }
            kid = k.next_sibling();
        }
        None
    }
    go(line, &mut units.clone())
}

#[derive(Clone, Copy, Debug)]
struct Box4 {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
/// Where the character at `col` is on the screen
fn char_box(row: &El, text: &str, col: usize) -> Option<Box4> {
    let units = utf16(text, col) as u32;
    let wide = text[col..].chars().next()?.len_utf16() as u32;
    let (node, n) = node_at(row, units)?;
    let r = document().create_range().ok()?;
    r.set_start(&node, n).ok()?;
    r.set_end(&node, n + wide).ok()?;
    let b = r.get_bounding_client_rect();
    Some(Box4 { left: b.left(), top: b.top(), right: b.right(), bottom: b.bottom() })
}

impl Editor {
    pub fn new(parent: &El, file: &str, text: &str, read_only: bool) -> Rc<Editor> {
        let lang = lang_of(file);
        let root = div("ed-editor");
        if is_code(lang) && !read_only {
            let _ = root.class_list().add_1("cpp-ruler");
        }
        let (scroller, inner, gutters, body) = (div("ed-scroller"), div("ed-inner"), div("ed-gutters").attr("aria-hidden", "true"), div("ed-body"));
        let (below, content, above) = (div("ed-layer"), div("ed-content"), div("ed-layer ed-cursorLayer"));
        let input = el("textarea").class("ed-input").attr("autocapitalize", "off").attr("autocomplete", "off").attr("autocorrect", "off").attr("spellcheck", "false").attr("rows", "1");
        let input = input.attr("aria-label", &format!("Editor: {file}")).attr("aria-multiline", "true");
        if read_only {
            let _ = input.set_attribute("readonly", "");
        }
        body.add((&below, &content, &above, &input));
        inner.add((&gutters, &body));
        scroller.add(&inner);
        let panel = div("ed-panels");
        panel.set_hidden(true);
        root.add((&scroller, &panel));
        parent.add(&root);
        let e = Rc::new_cyclic(|me| Editor {
            me: me.clone(),
            root,
            scroller,
            inner,
            gutters,
            body,
            below,
            content,
            above,
            input: input.is(),
            panel,
            st: RefCell::new(State {
                text: Text::new(text, lang),
                states: vec![],
                known: 0,
                high: vec![],
                tops: vec![],
                tops_ok: false,
                keys: Keys::Standard,
                read_only,
                wrap: false,
                numbers: !read_only,
                banned: false,
                snippets: true,
                trailing: !read_only,
                breakpoints: vec![],
                can_break: false,
                exec: None,
                runtime: BTreeMap::new(),
                coverage: BTreeMap::new(),
                profile: BTreeMap::new(),
                marked: vec![],
                problems: vec![],
                folds: vec![],
                look: None,
                fields: None,
                offers: None,
                reveal: None,
                wide: 0.0,
                line_high: 0.0,
                rows: vec![],
                gutter_html: String::new(),
                layers: Default::default(),
                seen: (0, 0),
                longest: 0,
            }),
            drawing: Cell::new(false),
            heard: RefCell::default(),
            file: file.into(),
            server: RefCell::new(None),
            turn: Cell::new(0),
            tip: RefCell::new(None),
            hint: RefCell::new(None),
            hover: Cell::new(0),
            drag: Cell::new(None),
            mouse: Cell::new((0.0, 0.0)),
            composing: Cell::new(false),
            escaped: Cell::new(false),
            watch: RefCell::new(None),
            told: Cell::new((0, Pos::default())),
        });
        e.listen();
        ALL.with(|a| {
            let mut a = a.borrow_mut();
            a.retain(|w| w.upgrade().is_some());
            a.push(Rc::downgrade(&e));
        });
        e.fit();
        e
    }

    fn rc(&self) -> Rc<Editor> {
        self.me.upgrade().expect("it's being used")
    }

    pub fn close(&self) {
        if let Some(w) = self.watch.borrow_mut().take() {
            w.disconnect();
        }
        if let Some(s) = self.server.borrow_mut().take() {
            s.close();
        }
        self.close_offers();
        self.close_tips();
        self.root.remove();
        ALL.with(|a| a.borrow_mut().retain(|w| w.upgrade().is_some_and(|e| !std::ptr::eq(&*e, self))));
    }

    // ---- drawing

    /// The size of a character, when it may have changed
    fn fit(&self) {
        if self.scroller.client_height() < 5 {
            return;
        }
        let ruler = span("ed-ruler", &"0".repeat(64));
        self.content.add(&ruler);
        let r = ruler.get_bounding_client_rect();
        ruler.remove();
        if r.width() < 1.0 {
            return;
        }
        let mut s = self.st.borrow_mut();
        let cell = (r.width() / 64.0, r.height().round());
        if cell != (s.wide, s.line_high) {
            (s.wide, s.line_high) = cell;
            let _ = self.root.style().set_property("--lh", &format!("{}px", cell.1));
            s.high.clear();
            s.tops_ok = false;
        } else if s.wrap {
            s.high.clear();
            s.tops_ok = false;
        }
        drop(s);
        self.draw_soon();
    }

    pub fn draw_soon(&self) {
        if !self.drawing.replace(true) {
            let me = self.me.clone();
            next_frame(move || {
                if let Some(me) = me.upgrade() {
                    me.drawing.set(false);
                    me.draw();
                }
            });
        }
    }

    fn draw(&self) {
        let view = f64::from(self.scroller.client_height());
        let mut s = self.st.borrow_mut();
        let s = &mut *s;
        if view < 5.0 || s.line_high == 0.0 {
            // another tab is in front: nothing old stays behind
            self.draw_lines(s, &[]);
            s.gutter_html.clear();
            self.gutters.clear();
            return;
        }
        // once is enough, unless lines turn out higher than we thought
        for round in 0..5 {
            s.tops();
            let total = s.tops[s.text.count()];
            // the last line can go up to the middle
            let _ = self.inner.style().set_property("height", &format!("{}px", total + if s.read_only { 8.0 } else { view / 2.0 }));
            let wide = if s.wrap { "0".into() } else { format!("{}px", (s.longest as f64 + 3.0) * s.wide) };
            let _ = self.body.style().set_property("min-width", &wide);
            if let Some(r) = s.reveal {
                let line = s.text.head().line;
                let (top, bottom) = (s.tops[line], s.tops[line] + s.high[line]);
                let now = f64::from(self.scroller.scroll_top());
                let margin = (s.line_high * 2.0).min(view / 4.0);
                let to = match r {
                    Reveal::Center => Some((top + bottom - view) / 2.0),
                    Reveal::Top => Some(top),
                    Reveal::Bottom => Some(bottom - view),
                    Reveal::Near if top - margin < now => Some(top - margin),
                    Reveal::Near if bottom + margin > now + view => Some(bottom + margin - view),
                    Reveal::Near => None,
                };
                if let Some(to) = to {
                    self.scroller.set_scroll_top(to.max(0.0).round() as i32);
                }
            }
            let top = f64::from(self.scroller.scroll_top());
            s.seen = (s.line_at_y(top + 1.0), s.line_at_y(top + view - 1.0));
            let lines: Vec<usize> = (s.line_at_y(top - 400.0)..=s.line_at_y(top + view + 400.0)).filter(|n| !s.hidden(*n)).collect();
            self.draw_lines(s, &lines);
            if s.wrap {
                let mut grew = 0.0;
                let mut different = false;
                for r in s.rows.iter().filter(|r| !r.message) {
                    let high = r.el.get_bounding_client_rect().height();
                    if (high - s.high[r.line]).abs() > 0.5 {
                        if s.tops[r.line] + s.high[r.line] <= top {
                            grew += high - s.high[r.line];
                        }
                        s.high[r.line] = high;
                        different = true;
                    }
                }
                if different && round < 4 {
                    s.tops_ok = false;
                    if grew != 0.0 && s.reveal.is_none() {
                        self.scroller.set_scroll_top((top + grew).round() as i32);
                    }
                    continue;
                }
            }
            let gutters = s.draw_gutters(&lines);
            if gutters != s.gutter_html {
                self.gutters.set_inner_html(&gutters);
                s.gutter_html = gutters;
            }
            break;
        }
        // left and right
        if s.reveal.take().is_some() && !s.wrap {
            let x = s.text.column(s.text.head()) as f64 * s.wide;
            let (left, room) = (f64::from(self.scroller.scroll_left()), f64::from(self.scroller.client_width() - self.gutters.offset_width()));
            if x < left + 2.0 * s.wide {
                self.scroller.set_scroll_left((x - 8.0 * s.wide).max(0.0) as i32);
            } else if x > left + room - 4.0 * s.wide {
                self.scroller.set_scroll_left((x - room + 8.0 * s.wide) as i32);
            }
        }
        self.draw_layers(s);
        self.place_offers(s);
    }

    fn draw_lines(&self, s: &mut State, lines: &[usize]) {
        let head = s.text.head();
        let matching: Vec<Pos> = if s.read_only { None } else { s.text.bracket_at(head) }.map_or(vec![], |(a, b)| vec![a, b]);
        let look = s.look.as_ref().and_then(|f| Finder::new(f).ok());
        let sel = s.text.sels[s.text.main];
        let same = (sel.from().line == sel.to().line && !sel.is_empty() && sel.to().col - sel.from().col < 200)
            .then(|| s.text.between(sel.from(), sel.to()))
            .filter(|t| t.trim().len() > 1)
            .and_then(|what| Finder::new(&Find { what, case: true, ..Find::default() }).ok());
        let mut old = std::mem::take(&mut s.rows);
        let mut rows = Vec::with_capacity(lines.len());
        for n in lines {
            let (class, html) = s.draw_line(*n, &matching, same.as_ref(), look.as_ref());
            let message = s.runtime.get(n).map(|m| format!("▲ {}", escape(m)));
            for (message, class, html) in [Some((false, class, html)), message.map(|m| (true, "ed-runtimeMsg".to_string(), m))].into_iter().flatten() {
                let mut row = match old.iter().position(|r| r.line == *n && r.message == message) {
                    Some(i) => old.swap_remove(i),
                    None => Row { line: *n, message, class: String::new(), html: String::new(), el: div("") },
                };
                if row.class != class {
                    row.el.set_class_name(&class);
                    row.class = class;
                }
                if row.html != html {
                    row.el.set_inner_html(&html);
                    row.html = html;
                }
                rows.push(row);
            }
        }
        for r in old {
            r.el.remove();
        }
        let mut next = self.content.first_child();
        for r in &rows {
            let node: &Node = r.el.unchecked_ref();
            if next.as_ref() == Some(node) {
                next = node.next_sibling();
            } else {
                let _ = self.content.insert_before(node, next.as_ref());
            }
        }
        s.rows = rows;
        let _ = self.content.style().set_property("padding-top", &format!("{}px", lines.first().map_or(0.0, |n| s.tops[*n])));
    }

    /// Where a place in the text is on the screen; its line has to be drawn
    fn spot(&self, s: &State, p: Pos) -> Option<Box4> {
        let row = s.rows.iter().find(|r| r.line == p.line && !r.message)?;
        let text = s.text.line(p.line);
        if p.col < text.len() {
            return char_box(&row.el, text, p.col);
        }
        if p.col > 0 {
            let b = char_box(&row.el, text, s.text.left(p).col)?;
            return Some(Box4 { left: b.right, right: b.right + s.wide, ..b });
        }
        let b = row.el.get_bounding_client_rect();
        Some(Box4 { left: b.left() + 6.0, right: b.left() + 6.0 + s.wide, top: b.top(), bottom: b.top() + s.line_high })
    }

    fn draw_layers(&self, s: &mut State) {
        let origin = self.body.get_bounding_client_rect();
        let mut below = String::new();
        if !s.read_only {
            for r in s.rows.iter().filter(|r| !r.message && s.text.sels.iter().any(|x| x.head.line == r.line)) {
                let b = r.el.get_bounding_client_rect();
                let _ = write!(below, "<div class=\"ed-activeLineBack\" style=\"top:{:.1}px;height:{:.1}px\"></div>", b.top() - origin.top(), b.height());
            }
        }
        let selection = s.selection();
        let (first, last) = (s.rows.first().map_or(0, |r| r.line), s.rows.last().map_or(0, |r| r.line));
        for sel in &selection {
            for n in sel.from().line.max(first)..=sel.to().line.min(last) {
                let Some(row) = s.rows.iter().find(|r| r.line == n && !r.message) else { continue };
                let text = s.text.line(n);
                let from = if n == sel.from().line { sel.from().col } else { 0 };
                let to = if n == sel.to().line { sel.to().col } else { text.len() };
                let mut rects: Vec<(f64, f64, f64, f64)> = vec![];
                if from < to
                    && let (Some((a, i)), Some((b, j))) = (node_at(&row.el, utf16(text, from) as u32), node_at(&row.el, utf16(text, s.text.left(at(n, to)).col) as u32))
                    && let Ok(r) = document().create_range()
                    && r.set_start(&a, i).is_ok()
                {
                    let wide = text[..to].chars().next_back().map_or(1, char::len_utf16) as u32;
                    let _ = r.set_end(&b, j + wide);
                    if let Some(list) = r.get_client_rects() {
                        for i in 0..list.length() {
                            if let Some(b) = list.item(i) {
                                // one for every row it's wrapped into
                                match rects.last_mut() {
                                    Some(l) if (l.1 - b.top()).abs() < s.line_high / 2.0 => l.2 = l.2.max(b.right()),
                                    _ => rects.push((b.left(), b.top(), b.right(), b.bottom())),
                                }
                            }
                        }
                    }
                }
                if n < sel.to().line {
                    // the end of the line is selected too
                    match rects.last_mut() {
                        Some(l) => l.2 += s.wide,
                        None => {
                            if let Some(b) = self.spot(s, at(n, to)) {
                                rects.push((b.left, b.top, b.left + s.wide, b.bottom));
                            }
                        }
                    }
                }
                for (l, t, r, b) in rects {
                    let middle = (t + b) / 2.0 - origin.top();
                    let _ = write!(below, "<div class=\"ed-selectionBackground\" style=\"left:{:.1}px;top:{:.1}px;width:{:.1}px;height:{}px\"></div>", l - origin.left(), middle - s.line_high / 2.0, r - l, s.line_high);
                }
            }
        }
        let fat = s.vim().is_some_and(|v| !matches!(v.mode, Mode::Insert));
        let mut above = String::new();
        for (i, sel) in s.text.sels.iter().enumerate() {
            let Some(b) = self.spot(s, sel.head) else { continue };
            let (x, y) = (b.left - origin.left(), (b.top + b.bottom) / 2.0 - origin.top() - s.line_high / 2.0);
            if fat {
                let c = s.text.line(sel.head.line)[sel.head.col..].chars().next().filter(|c| *c != '\t').unwrap_or(' ');
                let _ = write!(above, "<div class=\"ed-fat-cursor\" style=\"left:{x:.1}px;top:{y:.1}px;min-width:{:.1}px;height:{}px\">{}</div>", s.wide, s.line_high, escape(&visible(&c.to_string())));
            } else {
                let _ = write!(above, "<div class=\"ed-cursor\" style=\"left:{x:.1}px;top:{y:.1}px;height:{}px\"></div>", s.line_high);
            }
            if i == s.text.main {
                let style = self.input.style();
                let _ = style.set_property("left", &format!("{x}px"));
                let _ = style.set_property("top", &format!("{y}px"));
            }
        }
        if s.read_only {
            above.clear();
        }
        if below != s.layers.0 {
            self.below.set_inner_html(&below);
            s.layers.0 = below;
        }
        if above != s.layers.1 {
            self.above.set_inner_html(&above);
            s.layers.1 = above;
        }
    }

    // ---- changing things

    /// Every change goes through here: what's around the text follows, those
    /// who want to know hear of it, and it's drawn
    pub fn act<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let (r, changed, moved, lines) = {
            let mut s = self.st.borrow_mut();
            let before = s.breakpoints.clone();
            let r = f(&mut s);
            let edits = s.text.take_changes();
            s.follow(&edits);
            let told = (s.text.version, s.text.head());
            let was = self.told.replace(told);
            let lines = (s.breakpoints != before).then(|| s.breakpoints.clone());
            (r, !edits.is_empty(), was != told, lines)
        };
        if changed {
            self.close_tips();
            if let Some(s) = &*self.server.borrow() {
                s.changed(&self.rc());
            }
        }
        if let Some(lines) = lines {
            self.tell_breakpoints(&lines, false);
        }
        if changed || moved {
            let heard = self.heard.borrow();
            let (change, select) = (heard.change.clone(), heard.select.clone());
            drop(heard);
            if changed && let Some(f) = change {
                let _ = f.call0(&JsValue::NULL);
            }
            if let Some(f) = select {
                let _ = f.call1(&JsValue::NULL, &changed.into());
            }
        }
        self.draw_soon();
        r
    }
    fn tell_breakpoints(&self, lines: &[usize], clicked: bool) {
        let f = self.heard.borrow().breakpoints.clone();
        if let Some(f) = f {
            let list: js_sys::Array = lines.iter().map(|n| JsValue::from(*n as u32 + 1)).collect();
            let _ = f.call2(&JsValue::NULL, &list, &clicked.into());
        }
    }
    /// A change you made: the cursor stays in sight
    fn edit(&self, f: impl FnOnce(&mut State)) {
        self.act(|s| {
            f(s);
            s.reveal = Some(Reveal::Near);
        });
    }
    /// Only if it may be changed
    fn change(&self, f: impl FnOnce(&mut Text)) {
        self.edit(|s| {
            if !s.read_only {
                f(&mut s.text);
            }
        });
    }

    pub fn text(&self) -> String {
        self.st.borrow().text.all()
    }
    pub fn go_to(&self, p: Pos) {
        self.act(|s| {
            let p = s.text.clamp(p);
            s.text.go(p);
            s.reveal = Some(Reveal::Center);
        });
        self.focus();
    }
    pub fn focus(&self) {
        let options = web_sys::FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = self.input.focus_with_options(&options);
    }
    pub fn set_problems(&self, problems: Vec<Problem>) {
        self.act(|s| s.problems = problems);
    }
    pub fn apply(&self, edits: Vec<Edit>) {
        self.act(|s| {
            s.text.pause();
            s.text.edit(edits, None, Step::Alone);
        });
    }

    // ---- keys

    fn key(&self, e: &KeyboardEvent) {
        if e.is_composing() || e.key_code() == 229 {
            return;
        }
        let (key, code) = (e.key(), e.code());
        if ["Control", "Shift", "Alt", "Meta", "AltGraph", "CapsLock"].contains(&key.as_str()) {
            return;
        }
        let (ctrl, alt, shift) = (e.ctrl_key() || e.meta_key(), e.alt_key(), e.shift_key());
        let one = key.chars().count() == 1;
        // AltGr writes characters, and Windows says it's Ctrl and Alt
        if e.get_modifier_state("AltGraph") && one {
            return;
        }
        let used = self.offers_key(&key, ctrl, alt, shift) || self.fields_key(&key, ctrl || alt, shift) || self.own_key(&key, &code, ctrl, alt, shift, one);
        if used {
            e.prevent_default();
            e.stop_propagation();
        }
        self.escaped.set(key == "Escape");
        self.close_tip();
    }

    /// Vim's or Emacs', else the usual
    fn own_key(&self, key: &str, code: &str, ctrl: bool, alt: bool, shift: bool, one: bool) -> bool {
        let named = match key {
            "Escape" => "<Esc>",
            "Enter" => "<CR>",
            "Backspace" => "<BS>",
            "Tab" => "<Tab>",
            " " => "<Space>",
            "Delete" => "<Del>",
            "ArrowUp" => "<Up>",
            "ArrowDown" => "<Down>",
            "ArrowLeft" => "<Left>",
            "ArrowRight" => "<Right>",
            "Home" => "<Home>",
            "End" => "<End>",
            "PageUp" => "<PageUp>",
            "PageDown" => "<PageDown>",
            "Insert" => "<Insert>",
            _ => "",
        };
        // Ctrl+С on a Russian keyboard is Ctrl+C
        let latin = code.strip_prefix("Key").filter(|_| one && !key.is_ascii()).map(|c| if shift { c.to_string() } else { c.to_lowercase() });
        enum Which {
            Vim(String),
            Emacs(String),
        }
        let which = {
            let s = self.st.borrow();
            match &s.keys {
                Keys::Standard => None,
                Keys::Vim(v) => {
                    let commands = !matches!(v.mode, Mode::Insert | Mode::Replace) && v.line.is_none();
                    let plain = match &latin {
                        Some(l) if (commands && v.keys.is_empty()) || ctrl => l.clone(),
                        _ => key.to_string(),
                    };
                    if ctrl && !alt && one && !shift && key != " " {
                        Some(format!("<C-{}>", plain.to_lowercase()))
                    } else if ctrl && !named.is_empty() {
                        (commands && ["<Left>", "<Right>"].contains(&named)).then(|| format!("<C-{}>", &named[1..named.len() - 1]))
                    } else if alt || ctrl {
                        None
                    } else if !named.is_empty() {
                        // a space you type comes with the other letters
                        (named != "<Space>" || commands || v.line.is_some()).then(|| named.to_string())
                    } else {
                        (one && (commands || v.line.is_some())).then_some(plain)
                    }
                    .map(Which::Vim)
                }
                Keys::Emacs(m) => {
                    let base = latin.clone().filter(|_| ctrl || alt || !m.waiting().is_empty()).unwrap_or_else(|| if named.is_empty() { key.to_string() } else { named.to_string() });
                    let base = if (ctrl || alt) && base == "<Space>" { "Space".into() } else { base };
                    let base = if ctrl && base.chars().count() == 1 { base.to_lowercase() } else { base };
                    if ctrl || alt || !named.is_empty() && named != "<Space>" || !m.waiting().is_empty() || one && key.as_bytes()[0].is_ascii_digit() {
                        // Shift with an arrow selects, as everywhere
                        (!(shift && named.len() > 3 && !ctrl && !alt)).then(|| Which::Emacs(format!("{}{}{base}", if ctrl { "C-" } else { "" }, if alt { "M-" } else { "" })))
                    } else {
                        None
                    }
                }
            }
        };
        let used = match which {
            Some(Which::Vim(k)) => self.vim_key(&k),
            Some(Which::Emacs(k)) => self.emacs_key(&k),
            None => false,
        };
        if used {
            return true;
        }
        let key = if ctrl { latin.unwrap_or_else(|| key.to_string()) } else { key.to_string() };
        self.usual_key(&key, code, ctrl, alt, shift)
    }

    fn vim_key(&self, key: &str) -> bool {
        let mut asks = vec![];
        let used = self.act(|s| {
            let State { text, keys: Keys::Vim(v), seen, reveal, read_only, .. } = s else { return false };
            if *read_only {
                return false;
            }
            v.seen = *seen;
            let was = (text.version, text.head(), v.mode);
            let used = v.key(key, text);
            asks = v.take_asks();
            if was != (text.version, text.head(), v.mode) {
                *reveal = Some(Reveal::Near);
            }
            used
        });
        self.show_mode();
        self.vim_line();
        self.do_asks(asks);
        used
    }
    fn emacs_key(&self, key: &str) -> bool {
        let mut asks = vec![];
        let used = self.act(|s| {
            let State { text, keys: Keys::Emacs(m), seen, reveal, read_only, .. } = s else { return false };
            if *read_only {
                return false;
            }
            m.page = seen.1 - seen.0;
            let used = m.key(key, text);
            asks = m.take_asks();
            if used {
                *reveal = Some(Reveal::Near);
            }
            used
        });
        self.show_mode();
        self.do_asks(asks);
        used
    }

    fn do_asks(&self, asks: Vec<Ask>) {
        let mut runs = vec![];
        for a in asks {
            match a {
                Ask::Run(id) => {
                    if !self.run(id) {
                        runs.push(id);
                    }
                }
                Ask::Say(text) => app::toast(&text, "info", 3000),
                Ask::Copy(text) => copy_text(text),
                Ask::Paste(before) => {
                    let me = self.rc();
                    spawn_local(async move {
                        let text = JsFuture::from(window().navigator().clipboard().read_text()).await.ok().and_then(|t| t.as_string());
                        let text = text.map(|t| t.replace("\r\n", "\n"));
                        me.edit(|s| match &mut s.keys {
                            Keys::Vim(v) => v.put_text(text.as_deref().unwrap_or(""), before, &mut s.text),
                            Keys::Emacs(m) => m.put_text(text.as_deref(), &mut s.text),
                            Keys::Standard => {}
                        });
                    });
                }
                Ask::Look(f) => self.act(|s| s.look = f),
                Ask::Wrap(on) => self.set_wrap(on),
                Ask::Numbers(on) => self.act(|s| s.numbers = on),
                Ask::Put(p) => self.act(|s| s.reveal = Some(match p { Place::Top => Reveal::Top, Place::Middle => Reveal::Center, Place::Bottom => Reveal::Bottom })),
                Ask::Scroll(lines) => {
                    let by = self.st.borrow().line_high * lines as f64;
                    self.scroller.set_scroll_top(self.scroller.scroll_top() + by as i32);
                    self.keep_in_view();
                }
                Ask::Fold(how) => self.fold(how),
            }
        }
        if !runs.is_empty() {
            spawn_local(async move {
                // `:wq` closes when it's saved
                for id in runs {
                    app::run_and_wait(id).await;
                }
            });
        }
    }
    /// After Ctrl+E the cursor goes along
    fn keep_in_view(&self) {
        let (top, view) = (f64::from(self.scroller.scroll_top()), f64::from(self.scroller.client_height()));
        self.act(|s| {
            s.tops();
            let (first, last) = (s.line_at_y(top + s.line_high - 1.0), s.line_at_y(top + view - s.line_high));
            let line = s.text.head().line;
            if line < first || line > last {
                let to = s.text.goal_in(line.clamp(first, last.max(first)));
                s.text.keep_goal(vec![Sel::caret(to)]);
            }
        });
    }

    fn usual_key(&self, key: &str, code: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
        let go = |to: To| {
            self.edit(|s| s.text.go_to(to, shift));
            true
        };
        let change = |f: &dyn Fn(&mut Text)| {
            self.change(f);
            true
        };
        let page = || {
            let s = self.st.borrow();
            (s.seen.1 - s.seen.0).max(2) as isize - 1
        };
        let lower = key.to_lowercase();
        match (lower.as_str(), ctrl, alt, shift) {
            ("arrowleft", false, false, _) => go(To::Left),
            ("arrowright", false, false, _) => go(To::Right),
            ("arrowup", false, false, _) => go(To::Up),
            ("arrowdown", false, false, _) => go(To::Down),
            ("arrowleft", true, false, _) => go(To::WordLeft),
            ("arrowright", true, false, _) => go(To::WordRight),
            ("home", false, false, _) => go(To::LineStart),
            ("end", false, false, _) => go(To::LineEnd),
            ("home", true, false, _) => go(To::Start),
            ("end", true, false, _) => go(To::End),
            ("pageup", false, false, _) => go(To::Lines(-page())),
            ("pagedown", false, false, _) => go(To::Lines(page())),
            ("arrowup" | "arrowdown", true, false, false) => {
                let by = self.st.borrow().line_high as i32;
                self.scroller.set_scroll_top(self.scroller.scroll_top() + if key == "ArrowUp" { -by } else { by });
                true
            }
            ("arrowup" | "arrowdown", false, true, _) => change(&|t| if shift { t.copy_lines(key == "ArrowDown") } else { t.move_lines(key == "ArrowDown") }),
            ("arrowup" | "arrowdown", true, true, false) => change(&|t| t.add_cursor(key == "ArrowDown")),
            ("backspace", false, false, _) => change(&|t| t.delete(To::Left)),
            ("delete", false, false, false) => change(&|t| t.delete(To::Right)),
            ("backspace", true, false, false) => change(&|t| t.delete(To::WordLeft)),
            ("delete", true, false, false) => change(&|t| t.delete(To::WordRight)),
            ("backspace", true, false, true) => change(&|t| t.delete(To::LineStart)),
            ("delete", true, false, true) => change(&|t| t.delete(To::LineEnd)),
            ("enter", false, false, _) => change(&Text::new_line),
            ("enter", true, false, false) => change(&Text::open_line),
            ("tab", false, false, _) => {
                // Escape, then Tab: out of the editor, for whoever has no mouse
                if self.escaped.get() && matches!(self.st.borrow().keys, Keys::Standard) || self.st.borrow().read_only {
                    return false;
                }
                change(&|t| if shift { t.indent_less() } else { t.tab() })
            }
            ("escape", false, false, _) => {
                self.close_tips();
                self.act(|s| {
                    s.fields = None;
                    let last = s.text.sels[s.text.main];
                    if s.text.sels.len() > 1 {
                        s.text.select(vec![last]);
                    }
                });
                if !self.panel.hidden() {
                    self.close_panel();
                }
                true
            }
            ("a", true, false, false) => {
                self.act(|s| s.text.select(vec![Sel { anchor: at(0, 0), head: s.text.end() }]));
                true
            }
            ("z", true, false, false) => change(&|t| _ = t.undo()),
            ("y", true, false, false) | ("z", true, false, true) => change(&|t| _ = t.redo()),
            ("d", true, false, false) => change(&Text::select_next),
            ("l", true, false, true) => change(&|t| {
                t.select_next();
                for _ in 0..1000 {
                    let n = t.sels.len();
                    t.select_next();
                    if t.sels.len() == n {
                        break;
                    }
                }
            }),
            ("l", _, _, false) if ctrl != alt => {
                self.act(|s| {
                    let sel = s.text.sels[s.text.main];
                    let end = s.text.clamp(at(sel.to().line + 1, 0));
                    s.text.select(vec![Sel { anchor: at(sel.from().line, 0), head: end }]);
                });
                true
            }
            ("k", true, false, true) => change(&Text::delete_lines),
            ("/", true, false, _) => change(&Text::toggle_comment),
            (" ", true, false, false) => {
                self.complete(true, None);
                true
            }
            (" ", true, false, true) => {
                self.ask_hint();
                true
            }
            ("f3", false, false, _) => self.run(if shift { "edit.findPrevious" } else { "edit.findNext" }),
            ("f8", false, false, _) => self.next_problem(!shift),
            ("f12", false, false, false) => self.run("edit.definition"),
            ("f12", false, false, true) => self.run("edit.references"),
            _ => match (code, ctrl, alt, shift) {
                ("BracketLeft", true, false, false) => change(&Text::indent_less),
                ("BracketRight", true, false, false) => change(&Text::indent_more),
                ("Slash", true, false, false) => change(&Text::toggle_comment),
                ("Backslash", true, true, _) => change(&|t| {
                    let s = t.sels[t.main];
                    t.indent_lines(s.from().line..s.to().line + 1);
                }),
                ("Backslash", true, false, true) => go(To::Bracket),
                ("BracketLeft" | "BracketRight", true, _, _) => {
                    let close = code == "BracketLeft";
                    self.fold(match (close, alt) { (true, true) => 'M', (false, true) => 'R', (true, _) => 'c', _ => 'o' });
                    true
                }
                _ => false,
            },
        }
    }

    /// Commands that are the editor's own. False: it isn't one.
    pub fn run(&self, id: &str) -> bool {
        match id {
            "edit.find" => self.find_panel(false),
            "edit.replace" => self.find_panel(true),
            "edit.findNext" => self.find_next(true),
            "edit.findPrevious" => self.find_next(false),
            "edit.gotoLine" => self.ask_line(),
            "edit.definition" => lsp::definition(self.rc()),
            "edit.references" => lsp::references(self.rc()),
            "edit.rename" => lsp::rename(self.rc()),
            "edit.comment" => self.change(Text::toggle_comment),
            "edit.undo" => self.change(|t| _ = t.undo()),
            "edit.redo" => self.change(|t| _ = t.redo()),
            _ => return false,
        }
        true
    }

    fn next_problem(&self, forward: bool) -> bool {
        let to = {
            let s = self.st.borrow();
            let h = s.text.head();
            let mut list: Vec<Pos> = s.problems.iter().map(|p| p.from).collect();
            list.sort_unstable();
            if forward { list.iter().find(|p| **p > h).or(list.first()) } else { list.iter().rev().find(|p| **p < h).or(list.last()) }.copied()
        };
        let Some(p) = to else { return false };
        self.go_to(p);
        let me = self.rc();
        later(60, move || me.show_tip(p));
        true
    }

    pub fn fold(&self, how: char) {
        self.act(|s| {
            let line = s.text.head().line;
            let folded = s.folds.iter().position(|f| f.0 == line);
            match how {
                'R' => s.folds.clear(),
                'M' => {
                    let mut n = 0;
                    while n < s.text.count() {
                        match s.text.fold(n) {
                            Some(end) => {
                                s.folds.push((n, end));
                                n = end;
                            }
                            None => n += 1,
                        }
                    }
                    let folds = s.folds.clone();
                    if let Some((a, _)) = folds.iter().find(|(a, b)| *a < line && line <= *b) {
                        s.text.go(at(*a, 0));
                    }
                }
                'o' => {
                    folded.map(|n| s.folds.remove(n));
                }
                'a' if folded.is_some() => {
                    folded.map(|n| s.folds.remove(n));
                }
                _ => {
                    // this line's, or the block it's in
                    let from = (0..=line).rev().find(|n| s.text.fold(*n).is_some_and(|end| line <= end + 1));
                    if let Some(from) = from
                        && let Some(end) = s.text.fold(from)
                    {
                        s.folds.push((from, end));
                        s.text.go(at(from, s.text.line(from).len()));
                    }
                }
            }
            s.tops_ok = false;
        });
    }

    fn show_mode(&self) {
        let s = self.st.borrow();
        let text = match &s.keys {
            Keys::Standard => String::new(),
            Keys::Vim(v) => format!(" {}{} ", v.mode.name(), if v.keys.is_empty() || v.line.is_some() { String::new() } else { format!(" {}", v.keys.concat()) }),
            Keys::Emacs(m) => format!(" EMACS{} ", if m.waiting().is_empty() { String::new() } else { format!(" {}-", m.waiting()) }),
        };
        drop(s);
        app::status("mode", &text, app::Status { left: true, order: 1, class: "mode", ..Default::default() });
    }

    // ---- typing

    fn typed(&self) {
        let text = self.input.value();
        self.input.set_value("");
        if text.is_empty() || self.st.borrow().read_only {
            return;
        }
        let vim = self.st.borrow().vim().is_some();
        if vim {
            for c in text.chars() {
                let k = match c {
                    ' ' => "<Space>".into(),
                    '\n' => "<CR>".into(),
                    c => c.to_string(),
                };
                if !self.vim_key(&k) {
                    self.edit(|s| s.text.type_in(c.encode_utf8(&mut [0; 4])));
                }
            }
        } else {
            self.change(|t| t.type_in(&text));
        }
        let typing = self.st.borrow().vim().is_none_or(|v| v.mode == Mode::Insert);
        if let Some(c) = text.chars().next_back().filter(|_| typing) {
            self.after_typing(c);
        }
    }

    pub fn paste(&self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return;
        }
        let (lines, parts) = COPIED.with(|c| {
            let c = c.borrow();
            if c.0 == text { (c.1, c.2.clone()) } else { (false, vec![]) }
        });
        self.edit(|s| {
            if s.read_only {
                return;
            }
            let t = &mut s.text;
            t.pause();
            if lines && t.sels.iter().all(Sel::is_empty) {
                let edits = t.sels.iter().map(|s| Edit::new(at(s.head.line, 0), at(s.head.line, 0), text.clone())).collect();
                t.edit(edits, None, Step::Alone);
            } else if parts.len() > 1 && parts.len() == t.sels.len() {
                t.insert(&parts, Step::Alone);
            } else if t.sels.len() > 1 && text.trim_end_matches('\n').split('\n').count() == t.sels.len() {
                let rows: Vec<String> = text.trim_end_matches('\n').split('\n').map(Into::into).collect();
                t.insert(&rows, Step::Alone);
            } else {
                t.insert(&[text], Step::Alone);
            }
        });
        self.close_offers();
    }
    fn copied(&self) -> String {
        let s = self.st.borrow();
        let selected = s.selection();
        let (parts, lines) = if s.vim().is_some() && !selected.is_empty() { (selected.iter().map(|x| s.text.between(x.from(), x.to())).collect(), false) } else { s.text.copy() };
        let text = parts.join(if lines { "" } else { "\n" });
        COPIED.with(|c| *c.borrow_mut() = (text.clone(), lines, parts));
        text
    }

    // ---- the mouse

    fn place(&self, x: f64, y: f64) -> Pos {
        let s = self.st.borrow();
        let line = s.line_at_y(y - self.body.get_bounding_client_rect().top());
        let Some(row) = s.rows.iter().find(|r| r.line == line && !r.message) else { return at(line, 0) };
        let text = s.text.line(line);
        // is this place before character `n`?
        let starts: Vec<usize> = text.char_indices().map(|c| c.0).collect();
        let y = y.min(row.el.get_bounding_client_rect().bottom() - 2.0);
        let n = starts.partition_point(|n| char_box(&row.el, text, *n).is_some_and(|b| b.bottom <= y || b.top <= y && (b.left + b.right) / 2.0 < x));
        at(line, starts.get(n).copied().unwrap_or(text.len()))
    }

    fn mouse_down(&self, e: &MouseEvent) {
        let target: Option<HtmlElement> = e.target().and_then(|t| t.dyn_into().ok());
        if let Some(t) = &target
            && t.closest(".ed-foldPlaceholder").is_ok_and(|x| x.is_some())
        {
            e.prevent_default();
            let line = self.place(0.0, e.client_y().into()).line;
            self.act(|s| {
                s.folds.retain(|f| f.0 != line);
                s.tops_ok = false;
            });
            return;
        }
        // the scroll bars are the browser's
        let b = self.scroller.get_bounding_client_rect();
        if f64::from(e.client_x()) - b.left() > f64::from(self.scroller.client_width()) || f64::from(e.client_y()) - b.top() > f64::from(self.scroller.client_height()) {
            return;
        }
        self.close_offers();
        self.close_tips();
        let p = self.place(e.client_x().into(), e.client_y().into());
        if e.button() == 2 {
            // the menu is about what's under the mouse
            let inside = self.st.borrow().selection().iter().any(|s| s.from() <= p && p <= s.to());
            if !inside {
                self.act(|s| s.text.go(p));
            }
            e.prevent_default();
            return self.focus();
        }
        if e.button() == 1 {
            // the browser pastes what was selected last, where you are
            self.act(|s| s.text.go(p));
            return self.focus();
        }
        e.prevent_default();
        self.focus();
        let much = (e.detail().max(1) - 1) % 3 + 1;
        let adds = e.ctrl_key() || e.meta_key();
        let block = e.alt_key();
        let first = {
            let s = self.st.borrow();
            match much {
                2 => {
                    let w = s.text.whole_word(p);
                    (w.from(), w.to())
                }
                3 => (at(p.line, 0), s.text.clamp(at(p.line + 1, 0))),
                _ if e.shift_key() => (s.text.sels[s.text.main].anchor, s.text.sels[s.text.main].anchor),
                _ => (p, p),
            }
        };
        self.drag.set(Some(Drag { much: much as u8, first, block, adds }));
        self.act(|s| {
            if let Keys::Emacs(m) = &mut s.keys {
                m.clicked();
            }
            let new = if e.shift_key() { Sel { anchor: first.0, head: p } } else { Sel { anchor: first.0, head: first.1 } };
            if adds {
                let mut sels = s.text.sels.clone();
                // again on one takes it away
                match sels.iter().position(|x| x.is_empty() && x.head == p).filter(|_| sels.len() > 1) {
                    Some(n) => drop(sels.remove(n)),
                    None => sels.push(new),
                }
                s.text.select(sels);
            } else {
                s.text.select(vec![new]);
            }
        });
        DRAGGED.with(|d| *d.borrow_mut() = Some(self.me.clone()));
    }

    fn drag_to(&self, x: f64, y: f64) {
        let Some(d) = self.drag.get() else { return };
        self.mouse.set((x, y));
        let p = self.place(x, y);
        self.act(|s| {
            if d.block {
                let a = d.first.0;
                let (from, to) = (s.text.column(a), s.text.column(p));
                let rows = (a.line.min(p.line)..=a.line.max(p.line)).map(|n| Sel { anchor: s.text.at_column(n, from), head: s.text.at_column(n, to) });
                let rows: Vec<Sel> = rows.filter(|r| from == to || !r.is_empty()).collect();
                s.text.select(rows);
                return;
            }
            let (from, to) = match d.much {
                2 => {
                    let w = s.text.whole_word(p);
                    (w.from(), w.to())
                }
                3 => (at(p.line, 0), s.text.clamp(at(p.line + 1, 0))),
                _ => (p, p),
            };
            let new = if p < d.first.0 { Sel { anchor: d.first.1, head: from } } else { Sel { anchor: d.first.0, head: to.max(d.first.1) } };
            let mut sels = if d.adds { s.text.sels.clone() } else { vec![] };
            if d.adds {
                sels.retain(|x| x.anchor != d.first.0 && x.anchor != d.first.1);
            }
            sels.push(new);
            s.text.select(sels);
        });
    }
    /// Past the edge it goes on by itself
    fn drag_on(&self) {
        let b = self.scroller.get_bounding_client_rect();
        let (x, y) = self.mouse.get();
        let by = if y < b.top() { y - b.top() } else { (y - b.bottom()).max(0.0) };
        let side = if x < b.left() + 20.0 { x - b.left() - 20.0 } else { (x - b.right() + 20.0).max(0.0) };
        if self.drag.get().is_some() && (by != 0.0 || side != 0.0) && self.mouse.get() != (0.0, 0.0) {
            self.scroller.set_scroll_top(self.scroller.scroll_top() + (by / 2.0) as i32);
            self.scroller.set_scroll_left(self.scroller.scroll_left() + (side / 2.0) as i32);
            self.drag_to(x, y);
        }
    }
    fn dropped(&self) {
        self.drag.set(None);
        self.mouse.set((0.0, 0.0));
        self.act(|s| {
            if let Keys::Vim(v) = &mut s.keys {
                v.clicked(&mut s.text);
            }
        });
        if self.st.borrow().vim().is_some() {
            self.show_mode();
        }
    }

    fn menu(&self, x: i32, y: i32) {
        let s = self.st.borrow();
        let (code, writes, none) = (is_code(s.text.lang), !s.read_only, s.selection().is_empty());
        drop(s);
        let run = |id: &'static str| {
            let me = self.rc();
            move || _ = me.run(id)
        };
        let (a, b, c, d) = (self.rc(), self.rc(), self.rc(), self.rc());
        let mut list = vec![
            Choice::new("Cut", "Ctrl+X", move || {
                copy_text(a.copied());
                a.cut();
                a.focus();
            })
            .off(!writes),
            Choice::new("Copy", "Ctrl+C", move || copy_text(b.copied())).off(none && !writes),
            Choice::new("Paste", "Ctrl+V", move || {
                let me = c.clone();
                spawn_local(async move {
                    me.focus();
                    match JsFuture::from(window().navigator().clipboard().read_text()).await {
                        Ok(text) => me.paste(&text.as_string().unwrap_or_default()),
                        Err(_) => app::toast("This window may not read the clipboard by itself: press Ctrl+V", "info", 5000),
                    }
                });
            })
            .off(!writes),
            Choice::new("Select all", "Ctrl+A", move || {
                d.act(|s| s.text.select(vec![Sel { anchor: at(0, 0), head: s.text.end() }]));
                d.focus();
            }),
        ];
        if code && writes {
            list.extend([
                Choice::line(),
                Choice::new("Go to definition", "F12", run("edit.definition")),
                Choice::new("Find references", "Shift+F12", run("edit.references")),
                Choice::new("Rename", "Ctrl+Shift+R", run("edit.rename")),
                Choice::new("Format file", "Ctrl+Shift+O", || app::run("edit.format")),
                Choice::new("Comment on/off", "Ctrl+/", run("edit.comment")),
            ]);
        }
        if writes {
            list.extend([Choice::line(), Choice::new("Find", "Ctrl+F", run("edit.find")), Choice::new("Replace", "", run("edit.replace"))]);
        }
        app::popup_menu(list, x, y);
    }
    fn cut(&self) {
        self.change(Text::cut);
    }

    fn margin(&self, e: &MouseEvent) {
        let Some(t) = e.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) else { return };
        e.prevent_default();
        let line = {
            let s = self.st.borrow();
            s.line_at_y(f64::from(e.client_y()) - self.body.get_bounding_client_rect().top())
        };
        let on = |class: &str| t.closest(class).is_ok_and(|x| x.is_some());
        if on(".ed-bp-gutter") {
            self.toggle_breakpoint(line);
        } else if on(".ed-foldGutter") {
            self.act(|s| {
                match s.folds.iter().position(|f| f.0 == line) {
                    Some(n) => drop(s.folds.remove(n)),
                    None => {
                        if let Some(end) = s.text.fold(line) {
                            let h = s.text.head().line;
                            if line < h && h <= end {
                                s.text.go(at(line, s.text.line(line).len()));
                            }
                            s.folds.push((line, end));
                        }
                    }
                }
                s.tops_ok = false;
            });
        } else {
            self.act(|s| {
                let from = if e.shift_key() { s.text.sels[s.text.main].anchor } else { at(line, 0) };
                let end = s.text.clamp(at(line + 1, 0));
                s.text.select(vec![Sel { anchor: from, head: end }]);
            });
            self.focus();
        }
    }
    pub fn toggle_breakpoint(&self, line: usize) {
        let lines = {
            let mut s = self.st.borrow_mut();
            match s.breakpoints.iter().position(|b| *b == line) {
                Some(n) => drop(s.breakpoints.remove(n)),
                None => s.breakpoints.push(line),
            }
            s.breakpoints.sort_unstable();
            s.breakpoints.clone()
        };
        self.tell_breakpoints(&lines, true);
        self.draw_soon();
    }

    // ---- what to pick from

    fn after_typing(&self, c: char) {
        let word = c.is_alphanumeric() || c == '_' || c == '#';
        let server = self.server.borrow().clone();
        let trigger = server.as_ref().is_some_and(|s| s.triggers(c)) && {
            let s = self.st.borrow();
            let p = s.text.head();
            let before = &s.text.line(p.line)[..p.col];
            // `>` and `:` only after - and :
            match c {
                '>' => before.ends_with("->"),
                ':' => before.ends_with("::"),
                '<' | '"' | '/' => before.trim_start().starts_with("#"),
                ' ' => false,
                _ => true,
            }
        };
        if word || trigger {
            if !self.refilter() {
                self.complete(false, trigger.then_some(c));
            }
        } else {
            self.close_offers();
        }
        if "(,".contains(c) && server.is_some() {
            self.ask_hint();
        } else if c == ')' {
            self.close_hint();
        }
    }

    /// The word before the cursor
    fn word(s: &State) -> (Pos, String) {
        let p = s.text.head();
        let before = &s.text.line(p.line)[..p.col];
        let mut n = before.len() - before.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').map(char::len_utf8).sum::<usize>();
        if before[..n].ends_with('#') {
            n -= 1;
        }
        (at(p.line, n), before[n..].to_string())
    }

    fn complete(&self, asked: bool, trigger: Option<char>) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let (from, word, ours) = {
            let mut s = self.st.borrow_mut();
            if s.read_only || s.text.sels.len() > 1 {
                return;
            }
            let (from, word) = Self::word(&s);
            let state = s.state(from.line);
            let line = s.text.line(from.line);
            let kind = syntax::line(s.text.lang, &state, line).0.iter().find(|t| t.0 > from.col.saturating_sub(1)).map(|t| t.1);
            let quoted = matches!(kind, Some(Kind::Comment | Kind::String)) && from.col > 0;
            if quoted && !asked && trigger.is_none() {
                return;
            }
            let mut ours = vec![];
            if s.snippets && !quoted && trigger.is_none() {
                for (label, detail, template) in snippets::for_lang(s.text.lang) {
                    ours.push(Offer { label: (*label).into(), detail: (*detail).into(), filter: (*label).into(), kind: "snippet", insert: snippets::ours(template), sort: "~".into(), ours: true, ..Offer::default() });
                }
            }
            (from, word, ours)
        };
        if word.starts_with(|c: char| c.is_ascii_digit()) {
            return;
        }
        let me = self.rc();
        let Some(server) = self.server.borrow().clone() else {
            return self.offer(from, ours, false);
        };
        let quick = ours.clone();
        let slow = me.clone();
        later(400, move || {
            // it's thinking: what we know ourselves, for now
            if slow.turn.get() == turn {
                slow.offer(from, quick, true);
            }
        });
        spawn_local(async move {
            let answer = server.complete(&me, trigger).await;
            if me.turn.get() != turn {
                return;
            }
            me.turn.set(turn + 1);
            let (mut list, unfinished) = answer.unwrap_or_default();
            list.extend(ours);
            me.offer(from, list, unfinished);
        });
    }

    fn offer(&self, from: Pos, list: Vec<Offer>, unfinished: bool) {
        self.close_offers_only();
        if document().active_element().is_none_or(|e| e != **self.input.unchecked_ref::<HtmlElement>()) {
            return;
        }
        let el = div("ed-tooltip ed-tooltip-autocomplete").attr("role", "listbox");
        self.st.borrow_mut().offers = Some(Offers { from, list, shown: vec![], at: 0, unfinished, el });
        self.filter_offers();
    }

    /// You typed on: the same list, less of it. False: there's no list.
    fn refilter(&self) -> bool {
        let again = {
            let s = self.st.borrow();
            let Some(o) = &s.offers else { return false };
            let (from, _) = Self::word(&s);
            if from != o.from {
                drop(s);
                self.close_offers();
                return false;
            }
            o.unfinished
        };
        self.filter_offers();
        if again {
            self.complete(false, None);
        }
        self.st.borrow().offers.is_some()
    }

    fn filter_offers(&self) {
        let mut s = self.st.borrow_mut();
        let (_, word) = Self::word(&s);
        let Some(o) = &mut s.offers else { return };
        let mut found: Vec<(u32, usize)> = o.list.iter().enumerate().filter_map(|(n, x)| fits(&x.filter, &word).map(|f| (f, n))).collect();
        found.sort_by(|a, b| (a.0, &o.list[a.1].sort, &o.list[a.1].label).cmp(&(b.0, &o.list[b.1].sort, &o.list[b.1].label)));
        o.shown = found.into_iter().map(|f| f.1).take(200).collect();
        o.at = 0;
        // you've typed all of the only one there is
        let done = o.shown.is_empty() || o.shown.len() == 1 && o.list[o.shown[0]].insert.text == word;
        if done {
            drop(s);
            return self.close_offers_only();
        }
        self.show_offers(&mut s);
        self.place_offers(&s);
    }

    fn show_offers(&self, s: &mut State) {
        let Some(o) = &s.offers else { return };
        o.el.clear();
        let ul = el("ul");
        let mut chosen = None;
        for (i, n) in o.shown.iter().enumerate() {
            let x = &o.list[*n];
            let me = self.me.clone();
            let li = el("li").attr("role", "option").kid(span(&format!("ed-completionIcon {}", x.kind), icon(x.kind)).attr("aria-hidden", "true")).kid(span("ed-completionLabel", &x.label));
            let li = if x.detail.is_empty() { li } else { li.kid(span("ed-completionDetail", &x.detail)) };
            let li = li.on("mousedown", move |e: Event| {
                e.prevent_default();
                if let Some(me) = me.upgrade() {
                    if let Some(o) = &mut me.st.borrow_mut().offers {
                        o.at = i;
                    }
                    me.accept();
                }
            });
            if i == o.at {
                chosen = Some(li.clone().attr("aria-selected", "true"));
            }
            ul.add(li);
        }
        o.el.add(&ul);
        if !o.el.is_connected() {
            document().body().map(|b| b.append_child(&o.el));
        }
        if let Some(c) = chosen {
            let (top, high) = (c.offset_top(), c.offset_height());
            if top < ul.scroll_top() {
                ul.set_scroll_top(top);
            } else if top + high > ul.scroll_top() + ul.client_height() {
                ul.set_scroll_top(top + high - ul.client_height());
            }
        }
        let x = &o.list[o.shown[o.at]];
        if !x.info.is_empty() {
            let info = div("ed-completionInfo").html(&app::markdown(&x.info));
            o.el.add(&info);
            // beside the list; where there's no room, on its other side or under it
            let wide = window().inner_width().ok().and_then(|w| w.as_f64()).unwrap_or(0.0);
            let (list, own) = (o.el.get_bounding_client_rect(), info.get_bounding_client_rect());
            if own.right() > wide {
                let style = info.style();
                let _ = if own.width() < list.left() {
                    style.set_property("left", "auto").and_then(|()| style.set_property("right", "100%"))
                } else {
                    style.set_property("left", "-1px").and_then(|()| style.set_property("top", "100%")).and_then(|()| style.set_property("max-width", &format!("{:.0}px", wide - list.left() - 8.0)))
                };
            }
        } else if !x.raw.is_null() {
            // the server knows more about it
            let (me, raw, label) = (self.rc(), x.raw.clone(), x.label.clone());
            let Some(server) = self.server.borrow().clone() else { return };
            spawn_local(async move {
                let Some(more) = server.about(raw).await else { return };
                let mut s = me.st.borrow_mut();
                let Some(o) = &mut s.offers else { return };
                let Some(n) = o.shown.get(o.at).copied().filter(|n| o.list[*n].label == label) else { return };
                o.list[n].raw = Value::Null;
                if more.0.is_empty() {
                    o.list[n].more = more.1;
                    return;
                }
                o.list[n].info = more.0;
                o.list[n].more = more.1;
                me.show_offers(&mut s);
            });
        }
    }

    fn place_offers(&self, s: &State) {
        let Some(o) = &s.offers else { return };
        if let Some(b) = self.spot(s, o.from) {
            put(&o.el, b.left - 4.0, b.top, b.bottom, false);
        }
    }

    fn close_offers_only(&self) {
        if let Some(o) = self.st.borrow_mut().offers.take() {
            o.el.remove();
        }
    }
    fn close_offers(&self) {
        self.turn.set(self.turn.get() + 1);
        self.close_offers_only();
    }

    fn offers_key(&self, key: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
        let mut s = self.st.borrow_mut();
        let ctrl_np = ctrl && (key == "n" || key == "p") && s.vim().is_some();
        let Some(o) = &mut s.offers else { return false };
        if alt || shift || ctrl && !ctrl_np {
            return false;
        }
        let n = o.shown.len();
        let key = match key {
            "n" if ctrl_np => "ArrowDown",
            "p" if ctrl_np => "ArrowUp",
            k => k,
        };
        match key {
            "ArrowDown" => o.at = (o.at + 1) % n,
            "ArrowUp" => o.at = (o.at + n - 1) % n,
            "PageDown" => o.at = (o.at + 8).min(n - 1),
            "PageUp" => o.at = o.at.saturating_sub(8),
            "Enter" | "Tab" => {
                drop(s);
                self.accept();
                return true;
            }
            "Escape" => {
                let vim = s.vim().is_some();
                drop(s);
                self.close_offers();
                // Vim leaves insert mode with the same press, as Neovim does
                return !vim;
            }
            "Backspace" => {
                drop(s);
                let me = self.rc();
                later(0, move || {
                    let empty = Self::word(&me.st.borrow()).1.is_empty();
                    if empty {
                        me.close_offers();
                    } else {
                        me.refilter();
                    }
                });
                return false;
            }
            k => {
                if k.chars().count() != 1 {
                    drop(s);
                    self.close_offers();
                }
                return false;
            }
        }
        self.show_offers(&mut s);
        self.place_offers(&s);
        true
    }

    fn accept(&self) {
        let Some((x, from)) = self.st.borrow().offers.as_ref().and_then(|o| Some((o.list[*o.shown.get(o.at)?].clone(), o.from))) else { return };
        self.close_offers();
        let mut fields = None;
        self.edit(|s| {
            let head = s.text.head();
            let mut from = x.place.map_or(from, |p| if p.0.line == head.line { p.0 } else { from }).min(head);
            let steps = s.text.steps();
            // an #include at the top moves us down
            for e in x.more.iter().rev() {
                from = e.moves(from, true);
            }
            s.text.pause();
            s.text.edit(x.more.clone(), None, Step::Alone);
            let head = s.text.head();
            let typed = s.text.between(from, head);
            fields = snippets::insert(&mut s.text, from, head, &x.insert);
            s.text.join_since(steps);
            if let Keys::Vim(v) = &mut s.keys {
                v.instead(&typed, &x.insert.text);
            }
        });
        // only now: they're already where the changes put them
        self.st.borrow_mut().fields = fields;
        self.focus();
        if x.insert.text.ends_with(['.', '(']) || x.insert.stops.len() > 1 && x.insert.text.contains('(') && !x.ours {
            self.ask_hint();
        }
    }

    /// Tab in a snippet
    fn fields_key(&self, key: &str, held: bool, shift: bool) -> bool {
        if key != "Tab" || held || self.st.borrow().fields.is_none() {
            return false;
        }
        self.edit(|s| {
            if let Some(mut f) = s.fields.take()
                && f.go(!shift, &mut s.text)
            {
                s.fields = Some(f);
            }
        });
        true
    }

    // ---- hints

    fn close_tip(&self) {
        self.hover.set(self.hover.get() + 1);
        if let Some(t) = self.tip.borrow_mut().take() {
            t.remove();
        }
    }
    fn close_hint(&self) {
        if let Some(t) = self.hint.borrow_mut().take() {
            t.remove();
        }
    }
    fn close_tips(&self) {
        self.close_tip();
    }

    fn mouse_moved(&self, e: &MouseEvent) {
        let (x, y) = (f64::from(e.client_x()), f64::from(e.client_y()));
        if self.drag.get().is_some() || e.buttons() != 0 {
            return;
        }
        let turn = self.hover.get() + 1;
        self.hover.set(turn);
        let me = self.me.clone();
        later(350, move || {
            let Some(me) = me.upgrade().filter(|m| m.hover.get() == turn) else { return };
            let p = me.place(x, y);
            let on = {
                let s = me.st.borrow();
                me.spot(&s, p).is_some_and(|b| b.top <= y && y <= b.bottom && (b.left - x).abs() < 3.0 * s.wide)
            };
            if on {
                // the half letter to the right is still that letter
                let p = {
                    let s = me.st.borrow();
                    if me.spot(&s, p).is_some_and(|b| b.left > x) { s.text.left(p) } else { p }
                };
                me.show_tip(p);
            } else if let Some(t) = me.tip.borrow_mut().take() {
                t.remove();
            }
        });
    }

    /// What's known about what's there: problems, unsafe functions, and what
    /// the language server says
    fn show_tip(&self, p: Pos) {
        let body = div("ed-tooltip ed-tooltip-hover");
        let mut any = false;
        let word = {
            let s = self.st.borrow();
            for x in s.problems.iter().filter(|x| x.from <= p && p <= x.to) {
                any = true;
                body.add(div(&format!("ed-diagnostic ed-diagnostic-{}", x.severity)).kid(span("ed-diagnosticText", &x.message)).kid((!x.source.is_empty()).then(|| div("ed-diagnosticSource").kid(&x.source))));
            }
            if s.banned {
                for (from, to, name, why) in banned_in(s.text.line(p.line)) {
                    if (from..=to).contains(&p.col) {
                        any = true;
                        body.add(div("ed-banned-tip").kid(el("b").kid(format!("{name}: unsafe"))).kid(div("").kid(why)));
                    }
                }
            }
            s.text.word_at(p).map(|w| at(p.line, w.start))
        };
        let turn = self.hover.get();
        let show = {
            let me = self.rc();
            move |body: &El, from: Pos| {
                if me.hover.get() != turn {
                    return;
                }
                if let Some(old) = me.tip.borrow_mut().take() {
                    old.remove();
                }
                let s = me.st.borrow();
                if let Some(b) = me.spot(&s, from) {
                    document().body().map(|d| d.append_child(body));
                    put(body, b.left, b.top, b.bottom, true);
                    *me.tip.borrow_mut() = Some(body.clone());
                }
            }
        };
        if any {
            show(&body, word.unwrap_or(p));
        }
        let (Some(server), Some(word)) = (self.server.borrow().clone(), word) else { return };
        let me = self.rc();
        spawn_local(async move {
            if let Some(text) = server.hover(&me, p).await.filter(|t| !t.trim().is_empty()) {
                body.add(div("ed-lsp-documentation").html(&app::markdown(&text)));
                show(&body, word);
            }
        });
    }

    /// The parameters of the call you're writing
    fn ask_hint(&self) {
        let Some(server) = self.server.borrow().clone() else { return };
        let me = self.rc();
        spawn_local(async move {
            let Some((label, now, text)) = server.signature(&me).await else { return me.close_hint() };
            me.close_hint();
            let line = div("ed-lsp-signature");
            line.add((&label[..now.start], el("b").kid(&label[now.clone()]), &label[now.end..]));
            let body = div("ed-tooltip ed-signature").kid(line).kid((!text.is_empty()).then(|| div("ed-lsp-documentation").html(&app::markdown(&text))));
            let s = me.st.borrow();
            if let Some(b) = me.spot(&s, s.text.head()) {
                document().body().map(|d| d.append_child(&body));
                put(&body, b.left, b.top, b.bottom, true);
                *me.hint.borrow_mut() = Some(body);
            }
        });
    }

    // ---- finding

    fn close_panel(&self) {
        self.panel.set_hidden(true);
        self.panel.clear();
        self.act(|s| s.look = None);
        self.focus();
    }

    fn find_panel(&self, replace: bool) {
        let first = {
            let s = self.st.borrow();
            let sel = s.text.sels[s.text.main];
            let what = if sel.from().line == sel.to().line { s.text.between(sel.from(), sel.to()) } else { String::new() };
            if what.is_empty() { s.look.clone().map_or(String::new(), |f| f.what) } else { what }
        };
        self.panel.clear();
        self.panel.set_hidden(false);
        let field = |name: &str, value: &str| el("input").class("ed-textfield").attr("placeholder", name).attr("aria-label", name).attr("spellcheck", "false").attr("value", value);
        let (what, with) = (field("Find", &first), field("Replace", ""));
        let check = |name: &str| el("input").attr("type", "checkbox").attr("aria-label", name);
        let (case, regexp, word) = (check("match case"), check("regexp"), check("by word"));
        let count = span("ed-search-count", "");
        let read = {
            let (what, case, regexp, word) = (what.clone(), case.clone(), regexp.clone(), word.clone());
            move || Find { what: what.is::<HtmlInputElement>().value(), case: case.is::<HtmlInputElement>().checked(), regexp: regexp.is::<HtmlInputElement>().checked(), word: word.is::<HtmlInputElement>().checked() }
        };
        let look = {
            let (me, read, what, count) = (self.rc(), read.clone(), what.clone(), count.clone());
            move || {
                let f = read();
                let bad = Finder::new(&f).is_err();
                let _ = what.class_list().toggle_with_force("bad", bad);
                me.act(|s| {
                    let n = if bad || f.what.is_empty() { 0 } else { s.text.find_all(&f).len() };
                    count.set_text_content(Some(&if f.what.is_empty() { String::new() } else if bad { "not a regular expression".into() } else { format!("{n} found") }));
                    s.look = Some(f).filter(|f| !f.what.is_empty());
                });
            }
        };
        for x in [&what, &case, &regexp, &word] {
            let look = look.clone();
            drop(x.clone().on("input", move |_: Event| look()));
        }
        let press = |label: &str, f: &dyn Fn() -> Box<dyn Fn()>| {
            let f = f();
            button("ed-button", label).click(f)
        };
        let me = self.rc();
        let next = press("next", &|| { let me = me.clone(); Box::new(move || me.find_next(true)) });
        let previous = press("previous", &|| { let me = me.clone(); Box::new(move || me.find_next(false)) });
        let all = press("all", &|| {
            let (me, read) = (me.clone(), read.clone());
            Box::new(move || {
                me.act(|s| {
                    let sels: Vec<Sel> = s.text.find_all(&read()).iter().map(|m| Sel { anchor: m.0, head: m.1 }).collect();
                    s.text.select(sels);
                });
                me.focus();
            })
        });
        let one = {
            let (me, read, with, look) = (me.clone(), read.clone(), with.clone(), look.clone());
            move || {
                let f = read();
                let new = with.is::<HtmlInputElement>().value();
                me.change(|t| {
                    let sel = t.sels[t.main];
                    let m = (sel.from(), sel.to());
                    if t.find_all(&f).contains(&m) {
                        let text = t.replacement(&f, m, &new);
                        t.edit(vec![Edit::new(m.0, m.1, text)], None, Step::Alone);
                    }
                });
                me.find_next(true);
                look();
            }
        };
        let every = {
            let (me, read, with, look, count) = (me.clone(), read.clone(), with.clone(), look.clone(), count.clone());
            move || {
                let mut n = 0;
                me.change(|t| n = t.replace_found(&read(), &with.is::<HtmlInputElement>().value()));
                look();
                count.set_text_content(Some(&format!("{n} replaced")));
            }
        };
        let keys = |x: &El, enter: Box<dyn Fn(bool)>| {
            let me = me.clone();
            drop(x.clone().on("keydown", move |e: KeyboardEvent| match e.key().as_str() {
                "Enter" => {
                    e.prevent_default();
                    enter(e.shift_key());
                }
                "Escape" => {
                    e.prevent_default();
                    e.stop_propagation();
                    me.close_panel();
                }
                "F3" => {
                    e.prevent_default();
                    me.find_next(!e.shift_key());
                }
                _ => {}
            }));
        };
        let (a, b) = (me.clone(), one.clone());
        keys(&what, Box::new(move |back| a.find_next(!back)));
        keys(&with, Box::new(move |_| b()));
        for x in [&case, &regexp, &word] {
            keys(x, Box::new(|_| {}));
        }
        let label = |x: &El, name: &str| el("label").kid(x).kid(name);
        let row = div("ed-search").kid((&what, next, previous, all)).kid((label(&case, "match case"), label(&regexp, "regexp"), label(&word, "by word"), count));
        if !self.st.borrow().read_only {
            row.add((el("br"), &with, button("ed-button", "replace").click(one), button("ed-button", "replace all").click(every)));
        }
        let me = self.rc();
        row.add(button("ed-panel-close", "×").attr("aria-label", "close").click(move || me.close_panel()));
        self.panel.add(row);
        let to: HtmlInputElement = if replace && !first.is_empty() { with.is() } else { what.is() };
        let _ = to.focus();
        to.select();
        look();
    }

    fn find_next(&self, forward: bool) {
        let mut found = true;
        self.act(|s| {
            let Some(f) = s.look.clone() else {
                found = false;
                return;
            };
            let sel = s.text.sels[s.text.main];
            let m = if forward { s.text.find_next(&f, sel.to()) } else { s.text.find_before(&f, sel.from()) };
            if let Some((a, b)) = m {
                s.text.select(vec![Sel { anchor: a, head: b }]);
                s.reveal = Some(Reveal::Near);
            }
        });
        if !found {
            self.find_panel(false);
        }
    }

    fn ask_line(&self) {
        self.panel.clear();
        self.panel.set_hidden(false);
        let count = self.st.borrow().text.count();
        let input = el("input").class("ed-textfield").attr("aria-label", "Go to line").attr("placeholder", &format!("1 - {count}, or 12:5"));
        let me = self.rc();
        let i = input.clone();
        let input = input.on("keydown", move |e: KeyboardEvent| match e.key().as_str() {
            "Escape" => {
                e.prevent_default();
                e.stop_propagation();
                me.close_panel();
            }
            "Enter" => {
                e.prevent_default();
                let v = i.is::<HtmlInputElement>().value();
                let mut parts = v.trim().splitn(2, [':', ',']).map(|n| n.trim().parse::<isize>());
                let line = me.st.borrow().text.head().line as isize;
                let first = parts.next();
                me.close_panel();
                if let Some(Ok(n)) = first {
                    // +5 and -5 are from here
                    let to = if v.trim().starts_with(['+', '-']) { line + n } else { n - 1 };
                    let col = parts.next().and_then(Result::ok).unwrap_or(1).max(1) as usize - 1;
                    let to = me.st.borrow().text.at_column(to.clamp(0, count as isize - 1) as usize, col);
                    me.go_to(to);
                }
            }
            _ => {}
        });
        self.panel.add(div("ed-gotoLine").kid(el("label").kid("Go to line: ").kid(&input)));
        let _ = input.focus();
    }

    /// Vim's : and / at the bottom
    fn vim_line(&self) {
        let line = self.st.borrow().vim().and_then(|v| v.line.clone());
        let showing = self.panel.find(".ed-vim-line").is_some();
        match line {
            Some(l) => {
                self.panel.clear();
                self.panel.set_hidden(false);
                self.panel.add(div("ed-vim-line").kid(l).kid(span("ed-vim-caret", " ")));
            }
            None if showing => {
                self.panel.set_hidden(true);
                self.panel.clear();
            }
            None => {}
        }
    }

    // ---- settings

    pub fn set_wrap(&self, on: bool) {
        let _ = self.root.class_list().toggle_with_force("ed-wrap", on);
        self.act(|s| {
            s.wrap = on;
            s.high.clear();
            s.tops_ok = false;
        });
    }
    pub fn set_keys(&self, kind: &str) {
        self.act(|s| {
            s.keys = match kind {
                "vim" => Keys::Vim(Box::new(Vim::with(COMMANDS, MAPS))),
                "emacs" => Keys::Emacs(Box::default()),
                _ => Keys::Standard,
            };
        });
    }

    fn listen(&self) {
        let on = |to: &El, event: &str, f: fn(&Rc<Editor>, Event)| {
            let me = self.me.clone();
            drop(to.clone().on(event, move |e: Event| {
                if let Some(me) = me.upgrade() {
                    f(&me, e);
                }
            }));
        };
        let input = El(self.input.clone().unchecked_into());
        on(&input, "keydown", |t, e| t.key(e.unchecked_ref()));
        on(&input, "input", |t, e| {
            if !e.unchecked_ref::<web_sys::InputEvent>().is_composing() {
                t.typed();
            }
        });
        on(&input, "compositionstart", |t, _| {
            t.composing.set(true);
            let _ = t.input.class_list().add_1("composing");
        });
        on(&input, "compositionend", |t, _| {
            t.composing.set(false);
            let _ = t.input.class_list().remove_1("composing");
            // some browsers have one more `input` after this, some don't
            let me = t.clone();
            later(0, move || me.typed());
        });
        on(&input, "paste", |t, e| {
            e.prevent_default();
            let text = e.unchecked_ref::<ClipboardEvent>().clipboard_data().and_then(|d| d.get_data("text/plain").ok());
            t.paste(&text.unwrap_or_default());
        });
        for event in ["copy", "cut"] {
            on(&input, event, |t, e| {
                let text = t.copied();
                if let Some(d) = e.unchecked_ref::<ClipboardEvent>().clipboard_data() {
                    e.prevent_default();
                    let _ = d.set_data("text/plain", &text);
                    if e.type_() == "cut" {
                        t.cut();
                    }
                }
            });
        }
        on(&input, "focus", |t, _| {
            let _ = t.root.class_list().add_1("ed-focused");
            t.show_mode();
        });
        on(&input, "blur", |t, _| {
            let _ = t.root.class_list().remove_1("ed-focused");
            // a click in the list doesn't take the focus; anything else closes it
            t.close_offers();
            t.close_tips();
            t.close_hint();
        });
        on(&self.scroller, "mousedown", |t, e| {
            let e: &MouseEvent = e.unchecked_ref();
            let margin = e.target().and_then(|x| x.dyn_into::<HtmlElement>().ok()).is_some_and(|x| x.closest(".ed-gutters").is_ok_and(|x| x.is_some()));
            if margin { t.margin(e) } else { t.mouse_down(e) }
        });
        on(&self.scroller, "contextmenu", |t, e| {
            e.prevent_default();
            let e: &MouseEvent = e.unchecked_ref();
            t.menu(e.client_x(), e.client_y());
        });
        on(&self.body, "mousemove", |t, e| t.mouse_moved(e.unchecked_ref()));
        on(&self.panel, "keydown", |t, e| {
            if e.dyn_ref::<KeyboardEvent>().is_some_and(|k| k.key() == "Escape") {
                e.prevent_default();
                e.stop_propagation();
                t.close_panel();
            }
        });
        on(&self.body, "mouseleave", |t, _| {
            let turn = t.hover.get() + 1;
            t.hover.set(turn);
            // unless it went to the tip, to read it
            let me = t.clone();
            later(250, move || {
                let there = me.tip.borrow().as_ref().is_some_and(|t| t.matches(":hover").unwrap_or(false));
                if me.hover.get() == turn && !there {
                    me.close_tip();
                }
            });
        });
        on(&self.scroller, "scroll", |t, _| {
            t.close_tip();
            t.close_hint();
            t.draw_soon();
        });
        let me = self.me.clone();
        let watch = ResizeObserver::new(&callback(move |_: JsValue| {
            if let Some(me) = me.upgrade() {
                me.fit();
            }
        }));
        if let Ok(w) = watch {
            w.observe(&self.scroller);
            *self.watch.borrow_mut() = Some(w);
        }
    }
}

thread_local!(static DRAGGED: RefCell<Option<Weak<Editor>>> = const { RefCell::new(None) });

/// Once for the page: the mouse may leave the editor while it's down, and
/// new themes have other letters
pub fn init() {
    let dragged = || DRAGGED.with(|d| d.borrow().as_ref().and_then(Weak::upgrade));
    on_window("mousemove", move |e| {
        if let Some(ed) = dragged() {
            let e: &MouseEvent = e.unchecked_ref();
            if e.buttons() & 1 == 0 {
                DRAGGED.with(|d| d.borrow_mut().take());
                return ed.dropped();
            }
            ed.drag_to(e.client_x().into(), e.client_y().into());
        }
    });
    on_window("mouseup", move |_| {
        if let Some(ed) = dragged() {
            DRAGGED.with(|d| d.borrow_mut().take());
            ed.dropped();
        }
    });
    let tick = callback(move |_: JsValue| {
        if let Some(ed) = dragged() {
            ed.drag_on();
        }
    });
    let _ = window().set_interval_with_callback_and_timeout_and_arguments_0(&tick, 50);
    let again = || {
        later(50, || {
            ALL.with(|a| a.borrow().iter().filter_map(Weak::upgrade).for_each(|e| e.fit()));
        });
    };
    app::on_theme(again);
    app::when_fonts_are_ready(again);
}

fn copy_text(text: String) {
    if !text.is_empty() {
        spawn_local(async move {
            if JsFuture::from(window().navigator().clipboard().write_text(&text)).await.is_err() {
                app::toast("This window may not use the clipboard", "error", 4000);
            }
        });
    }
}

/// Next to a line: under it, or over it if there's more room (or it's better)
fn put(x: &El, left: f64, top: f64, bottom: f64, over: bool) {
    let (w, h) = (f64::from(x.offset_width()), f64::from(x.offset_height()));
    let (vw, vh) = (window().inner_width().ok().and_then(|n| n.as_f64()).unwrap_or(800.0), window().inner_height().ok().and_then(|n| n.as_f64()).unwrap_or(600.0));
    let up = if over { top - h >= 0.0 } else { bottom + h > vh && top > vh - bottom };
    let _ = x.style().set_property("left", &format!("{}px", left.min(vw - w - 4.0).max(0.0)));
    let _ = x.style().set_property("top", &format!("{}px", if up { top - h } else { bottom }.max(0.0)));
}

fn icon(kind: &str) -> &'static str {
    match kind {
        "function" => "ƒ",
        "class" => "○",
        "variable" => "𝑥",
        "constant" => "𝐶",
        "keyword" => "🔑\u{fe0e}",
        "snippet" => "▤",
        "namespace" => "▢",
        "file" => "□",
        _ => "·",
    }
}

/// How well what you typed fits: less is better
fn fits(name: &str, typed: &str) -> Option<u32> {
    if typed.is_empty() {
        return Some(0);
    }
    if name.starts_with(typed) {
        return Some(if name.len() == typed.len() { 0 } else { 1 });
    }
    let (n, t) = (name.to_lowercase(), typed.to_lowercase());
    if n.starts_with(&t) {
        return Some(2);
    }
    if n.contains(&t) {
        return Some(3);
    }
    // the letters in order, the first at the start of a word
    let mut left = t.chars().peekable();
    let mut last = '_';
    let mut started = false;
    for c in name.chars() {
        let begins = last == '_' || last.is_lowercase() && c.is_uppercase();
        if left.peek() == Some(&c.to_lowercase().next().unwrap_or(c)) && (started || begins) {
            started = true;
            left.next();
        }
        last = c;
    }
    left.peek().is_none().then_some(4)
}

// ---- for the half of the page that's still JavaScript

#[wasm_bindgen]
pub struct CodeView(Rc<Editor>);

/// For the rest of page/
impl CodeView {
    pub fn file(&self) -> String {
        self.0.file.clone()
    }
    pub fn is_code(&self) -> bool {
        is_code(self.0.st.borrow().text.lang)
    }
    pub fn items(&self) -> Vec<crate::outline::Item> {
        crate::outline::of(&self.0.st.borrow().text)
    }
}
/// The files that are open, each in its tab
pub fn files() -> Vec<CodeView> {
    ALL.with(|a| a.borrow().iter().filter_map(Weak::upgrade).filter(|e| e.file.contains('/')).map(CodeView).collect())
}
pub fn views_of(file: &str) -> Vec<CodeView> {
    files().into_iter().filter(|v| v.0.file == file).collect()
}
/// The one in front, if it's a file
pub fn active() -> Option<CodeView> {
    views_of(app::active_tab()?.strip_prefix("file:")?).pop()
}
/// Only to look at
pub fn reader(parent: &El, file: &str) -> CodeView {
    let e = Editor::new(parent, file, "", true);
    e.set_wrap(true);
    CodeView(e)
}

#[wasm_bindgen]
impl CodeView {
    /// `more`: { readOnly, wrap, keys, snippets, banned, breakpoints,
    /// onChange(), onSelect(changed), onBreakpoints(lines, clicked) }
    #[wasm_bindgen(constructor)]
    pub fn new(parent: HtmlElement, file: &str, text: &str, more: &JsValue) -> CodeView {
        let yes = |name: &str| app::get(more, name).is_truthy();
        let e = Editor::new(&El(parent), file, text, yes("readOnly"));
        {
            let mut s = e.st.borrow_mut();
            let lang = s.text.lang;
            s.snippets = yes("snippets");
            s.banned = yes("banned") && matches!(lang, Lang::C | Lang::Cpp);
            s.can_break = yes("breakpoints");
        }
        let f = |name: &str| app::get(more, name).dyn_into::<Function>().ok();
        *e.heard.borrow_mut() = Heard { change: f("onChange"), select: f("onSelect"), breakpoints: f("onBreakpoints") };
        e.set_keys(&app::get(more, "keys").as_string().unwrap_or_default());
        e.set_wrap(yes("wrap"));
        CodeView(e)
    }
    pub fn close(&self) {
        self.0.close();
    }
    pub fn focus(&self) {
        self.0.focus();
        self.0.fit();
    }
    pub fn text(&self) -> String {
        self.0.text()
    }
    /// Only what's different changes, so the cursor stays with its code
    #[wasm_bindgen(js_name = setText)]
    pub fn set_text(&self, text: &str) {
        self.0.act(|s| s.text.replace_all(text));
    }
    /// Counted from 1
    #[wasm_bindgen(getter)]
    pub fn line(&self) -> usize {
        self.0.st.borrow().text.head().line + 1
    }
    /// Counted from 1, a tab up to 8
    #[wasm_bindgen(getter)]
    pub fn col(&self) -> usize {
        let s = self.0.st.borrow();
        let p = s.text.head();
        crate::text::column(&s.text.line(p.line)[..p.col], 8) + 1
    }
    /// In the line, as JavaScript counts
    #[wasm_bindgen(getter)]
    pub fn offset(&self) -> usize {
        let s = self.0.st.borrow();
        let p = s.text.head();
        utf16(s.text.line(p.line), p.col)
    }
    #[wasm_bindgen(getter)]
    pub fn lines(&self) -> usize {
        self.0.st.borrow().text.count()
    }
    #[wasm_bindgen(js_name = lineText)]
    pub fn line_text(&self, line: usize) -> String {
        self.0.st.borrow().text.line(line.wrapping_sub(1)).into()
    }
    #[wasm_bindgen(getter)]
    pub fn selected(&self) -> String {
        let s = self.0.st.borrow();
        s.selection().first().map_or(String::new(), |x| s.text.between(x.from(), s.text.clamp(x.to())))
    }
    #[wasm_bindgen(js_name = goTo)]
    pub fn go_to(&self, line: usize, col: Option<usize>) {
        let to = {
            let s = self.0.st.borrow();
            let line = line.max(1).min(s.text.count()) - 1;
            at(line, crate::text::from_column(s.text.line(line), col.unwrap_or(1).max(1) - 1, 8))
        };
        self.0.go_to(to);
    }
    /// After the last time that's in the text
    #[wasm_bindgen(js_name = goAfter)]
    pub fn go_after(&self, what: &str) {
        let to = {
            let s = self.0.st.borrow();
            s.text.find_all(&Find { what: what.into(), case: true, ..Find::default() }).last().map(|m| m.1)
        };
        if let Some(p) = to {
            self.0.go_to(p);
        }
    }
    /// Without the focus going there
    #[wasm_bindgen(js_name = scrollTo)]
    pub fn scroll_to(&self, line: usize) {
        self.0.act(|s| {
            let p = s.text.clamp(at(line.max(1) - 1, 0));
            s.text.go(p);
            s.reveal = Some(Reveal::Center);
        });
    }
    /// These lines stand out
    pub fn mark(&self, lines: Vec<u32>) {
        self.0.act(|s| s.marked = lines.iter().map(|n| n.saturating_sub(1) as usize).collect());
    }
    #[wasm_bindgen(getter)]
    pub fn saved(&self) -> bool {
        self.0.st.borrow().text.is_saved()
    }
    #[wasm_bindgen(js_name = markSaved)]
    pub fn mark_saved(&self) {
        self.0.st.borrow_mut().text.save();
    }
    /// It didn't work out
    #[wasm_bindgen(js_name = notSaved)]
    pub fn not_saved(&self) {
        self.0.st.borrow_mut().text.unsave();
    }
    #[wasm_bindgen(js_name = setKeys)]
    pub fn set_keys(&self, kind: &str) {
        self.0.set_keys(kind);
        self.0.show_mode();
    }
    #[wasm_bindgen(js_name = setWrap)]
    pub fn set_wrap(&self, on: bool) {
        self.0.set_wrap(on);
    }
    pub fn run(&self, id: &str) -> bool {
        self.0.run(id)
    }
    /// What went wrong when it ran: [{ line, message }]
    #[wasm_bindgen(js_name = markRuntime)]
    pub fn mark_runtime(&self, marks: &JsValue) {
        let marks = app::from_js(marks);
        self.0.act(|s| {
            s.runtime.clear();
            for m in marks.as_array().into_iter().flatten() {
                if let Some(n) = m["line"].as_u64().filter(|n| *n > 0 && *n as usize <= s.text.count()) {
                    s.runtime.entry(n as usize - 1).or_insert_with(|| m["message"].as_str().unwrap_or("").into());
                }
            }
            s.tops_ok = false;
        });
    }
    /// [{ line, severity, message, source }]
    #[wasm_bindgen(js_name = markProblems)]
    pub fn mark_problems(&self, problems: &JsValue) {
        let list = {
            let s = self.0.st.borrow();
            app::from_js(problems)
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    let n = (p["line"].as_u64().filter(|n| *n > 0)? as usize).min(s.text.count()) - 1;
                    let l = s.text.line(n);
                    let text = |k: &str| p[k].as_str().unwrap_or("").to_string();
                    Some(Problem { from: at(n, l.len() - l.trim_start().len()), to: at(n, l.len()), severity: text("severity"), message: text("message"), source: text("source") })
                })
                .collect()
        };
        self.0.set_problems(list);
    }
    #[wasm_bindgen(js_name = toggleBreakpoint)]
    pub fn toggle_breakpoint(&self) {
        let line = self.0.st.borrow().text.head().line;
        self.0.toggle_breakpoint(line);
    }
    #[wasm_bindgen(js_name = setBreakpoints)]
    pub fn set_breakpoints(&self, lines: Vec<u32>) {
        let mut s = self.0.st.borrow_mut();
        let count = s.text.count();
        s.breakpoints = lines.iter().map(|n| *n as usize).filter(|n| (1..=count).contains(n)).map(|n| n - 1).collect();
        s.breakpoints.sort_unstable();
        s.breakpoints.dedup();
        drop(s);
        self.0.draw_soon();
    }
    /// The debugger is paused there
    #[wasm_bindgen(js_name = setExec)]
    pub fn set_exec(&self, line: Option<usize>) {
        self.0.act(|s| s.exec = line.filter(|n| *n > 0).map(|n| n - 1));
    }
    /// { line: how often it ran }
    #[wasm_bindgen(js_name = setCoverage)]
    pub fn set_coverage(&self, lines: &JsValue) {
        let lines = app::from_js(lines);
        self.0.act(|s| s.coverage = by_line(&lines).filter_map(|(n, v)| Some((n, v.as_f64()? as u64))).collect());
    }
    /// { line: { own, all, calls } }
    #[wasm_bindgen(js_name = setProfile)]
    pub fn set_profile(&self, lines: &JsValue) {
        let lines = app::from_js(lines);
        self.0.act(|s| {
            s.profile = by_line(&lines)
                .map(|(n, v)| {
                    let (own, all) = (v["own"].as_f64().unwrap_or(0.0), v["all"].as_f64().unwrap_or(0.0));
                    (n, Heat { own, all, tip: describe(v, own, all) })
                })
                .filter(|(_, h)| h.all >= 0.5)
                .collect();
        });
    }
    /// clangd or rust-analyzer looks after it from now on
    #[wasm_bindgen(js_name = useServer)]
    pub fn use_server(&self, root: &str, server: &str, language: &str) {
        lsp::attach(&self.0, root, server, language);
    }
    /// Through the server. False: it can't.
    #[wasm_bindgen(js_name = formatWithServer)]
    pub async fn format_with_server(&self) -> bool {
        let e = self.0.clone();
        lsp::format(e).await
    }
    /// The function the cursor is in: { name, signature }
    #[wasm_bindgen(js_name = functionHere)]
    pub fn function_here(&self) -> JsValue {
        let s = self.0.st.borrow();
        let line = s.text.head().line;
        let list = crate::outline::of(&s.text);
        match list.iter().rev().find(|i| i.kind == "function" && i.line <= line && line <= i.end) {
            Some(i) => app::to_js(&serde_json::json!({ "name": i.name, "signature": i.signature })),
            None => JsValue::NULL,
        }
    }
}

fn by_line(v: &Value) -> impl Iterator<Item = (usize, &Value)> {
    v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.parse::<usize>().ok()?.checked_sub(1)?, v)))
}

/// "42% of the time is spent on this line, mostly in malloc"
fn describe(v: &Value, own: f64, all: f64) -> String {
    let mut parts = vec![];
    if own > 0.0 {
        parts.push(format!("{} of the time is spent on this line", percent(own)));
    }
    let calls: Vec<String> = v["calls"].as_array().into_iter().flatten().filter_map(|c| Some(format!("{} ({})", c[0].as_str()?, percent(c[1].as_f64()?)))).collect();
    if !calls.is_empty() {
        parts.push(format!("of that, in {}", calls.join(", ")));
    }
    if all - own >= 0.5 {
        parts.push(format!("{} with your functions it calls", percent(all)));
    }
    parts.join("; ")
}

/// For lsp.rs: its positions count UTF-16
pub fn from_server(t: &Text, v: &Value) -> Pos {
    let line = (v["line"].as_u64().unwrap_or(0) as usize).min(t.count());
    if line >= t.count() {
        return t.end();
    }
    at(line, from_utf16(t.line(line), v["character"].as_u64().unwrap_or(0) as usize))
}
pub fn to_server(t: &Text, p: Pos) -> Value {
    serde_json::json!({ "line": p.line, "character": utf16(t.line(p.line), p.col) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_and_colours() {
        let (tokens, _) = syntax::line(Lang::C, &syntax::State::Code, "int a<b;");
        let mark = |from, to| Mark { from, to, class: "x", tip: "a \"b\"".into() };
        let h = html("int a<b;", &tokens, &[mark(1, 5)]);
        assert!(h.starts_with("<span class=\"tok-type\">i</span><span class=\"tok-type x\" title=\"a &quot;b&quot;\">nt</span>"), "{h}");
        assert!(h.contains("&lt;"), "{h}");
        assert_eq!(html("", &[], &[]), "<br>");
        assert_eq!(html("a\x1b", &[], &[]), "a␛");
    }

    #[test]
    fn unsafe_functions() {
        assert_eq!(banned_in("  gets (x); my_gets(y); gets;"), [(2, 6, "gets".into(), banned::why("gets").unwrap())]);
    }

    #[test]
    fn typing_finds_names() {
        assert!(fits("push_back", "push") < fits("Push", "push"));
        assert_eq!(fits("push_back", "pb"), Some(4));
        assert_eq!(fits("getElementById", "ebi"), Some(4));
        assert_eq!(fits("abc", "x"), None);
    }
}
