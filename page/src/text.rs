//! The text you're editing: its lines, where the cursors are, undo, and what
//! the editing keys do to them. Nothing here knows about the browser;
//! editor.rs shows it.

use std::ops::Range;

use crate::syntax::Lang;

/// A line and a byte in it, both from 0
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}
pub fn at(line: usize, col: usize) -> Pos {
    Pos { line, col }
}

/// From where you started to where the cursor is
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Sel {
    pub anchor: Pos,
    pub head: Pos,
}
impl Sel {
    pub fn caret(p: Pos) -> Sel {
        Sel { anchor: p, head: p }
    }
    pub fn from(&self) -> Pos {
        self.anchor.min(self.head)
    }
    pub fn to(&self) -> Pos {
        self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// `text` in place of what's between
#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    pub from: Pos,
    pub to: Pos,
    pub text: String,
}
impl Edit {
    pub fn new(from: Pos, to: Pos, text: impl Into<String>) -> Edit {
        Edit { from, to, text: text.into() }
    }
    /// Where the new text ends
    fn end(&self) -> Pos {
        match self.text.rfind('\n') {
            Some(n) => at(self.from.line + self.text.matches('\n').count(), self.text.len() - n - 1),
            None => at(self.from.line, self.from.col + self.text.len()),
        }
    }
    /// Where something at `p` is afterwards. What's inserted right there
    /// comes before it if `after`.
    pub fn moves(&self, p: Pos, after: bool) -> Pos {
        if p < self.from || p == self.from && !(after && self.from == self.to) && !(after && p == self.to) {
            return p;
        }
        let end = self.end();
        if p < self.to {
            return if after { end } else { self.from };
        }
        if p.line == self.to.line { at(end.line, end.col + p.col - self.to.col) } else { at(p.line + end.line - self.to.line, p.col) }
    }
}

/// Typing joins the undo step before it if that was typing too
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Typing,
    Deleting,
    Alone,
}

#[derive(Debug)]
struct Undo {
    /// What brings it back, in the order to do it
    edits: Vec<Edit>,
    before: Vec<Sel>,
    kind: Step,
    was: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Indent {
    pub tabs: bool,
    pub size: usize,
    pub tab_size: usize,
}

pub struct Text {
    lines: Vec<String>,
    /// Never empty, in order, not overlapping
    pub sels: Vec<Sel>,
    /// The one you moved last
    pub main: usize,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    /// Goes up with every change
    pub version: u64,
    /// What this very text is called: undo brings the old name back
    name: u64,
    names: u64,
    saved: u64,
    /// For up and down: the column you'd like
    goal: Option<Vec<usize>>,
    /// What changed since somebody last took it
    changes: Vec<Edit>,
    /// The first line whose colours may be different
    pub touched: usize,
    pub lang: Lang,
    pub indent: Indent,
    /// The brackets that closed themselves: typing them goes over
    closers: Vec<Pos>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Space,
    Word,
    Other,
}
fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}
/// Accents and joiners belong to the letter before
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{20d0}'..='\u{20ff}')
}

pub fn utf16(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].encode_utf16().count()
}
pub fn from_utf16(s: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum To {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    /// So many lines
    Lines(isize),
    /// The first letter, or the very start if you're there
    LineStart,
    LineEnd,
    Start,
    End,
    Bracket,
}

impl Text {
    pub fn new(text: &str, lang: Lang) -> Text {
        let tabs = lang == Lang::Make;
        let size = if matches!(lang, Lang::Yaml | Lang::Lua | Lang::Lisp | Lang::Json) { 2 } else { 4 };
        Text {
            lines: split(text),
            sels: vec![Sel::default()],
            main: 0,
            undo: vec![],
            redo: vec![],
            version: 0,
            name: 0,
            names: 0,
            saved: 0,
            goal: None,
            changes: vec![],
            touched: 0,
            lang,
            indent: Indent { tabs, size, tab_size: if tabs { 8 } else { 4 } },
            closers: vec![],
        }
    }

    pub fn count(&self) -> usize {
        self.lines.len()
    }
    pub fn line(&self, n: usize) -> &str {
        self.lines.get(n).map_or("", String::as_str)
    }
    pub fn all(&self) -> String {
        self.lines.join("\n")
    }
    pub fn end(&self) -> Pos {
        at(self.lines.len() - 1, self.lines[self.lines.len() - 1].len())
    }
    pub fn head(&self) -> Pos {
        self.sels[self.main].head
    }
    pub fn between(&self, from: Pos, to: Pos) -> String {
        if from.line == to.line {
            return self.line(from.line)[from.col..to.col].into();
        }
        let mut s = self.line(from.line)[from.col..].to_string();
        for n in from.line + 1..to.line {
            s.push('\n');
            s.push_str(self.line(n));
        }
        s.push('\n');
        s.push_str(&self.line(to.line)[..to.col]);
        s
    }
    /// Somewhere that exists, not inside a letter
    pub fn clamp(&self, p: Pos) -> Pos {
        if p.line >= self.lines.len() {
            return self.end();
        }
        let l = self.line(p.line);
        let mut col = p.col.min(l.len());
        while !l.is_char_boundary(col) {
            col -= 1;
        }
        at(p.line, col)
    }

    pub fn is_saved(&self) -> bool {
        self.name == self.saved
    }
    pub fn save(&mut self) {
        self.saved = self.name;
    }
    pub fn unsave(&mut self) {
        self.saved = u64::MAX;
    }
    pub fn take_changes(&mut self) -> Vec<Edit> {
        std::mem::take(&mut self.changes)
    }

    // ---- changing it

    /// One edit. The answer undoes it.
    fn change(&mut self, e: Edit) -> Edit {
        let old = self.between(e.from, e.to);
        let end = e.end();
        let tail = self.lines[e.to.line].split_off(e.to.col);
        if e.from.line == e.to.line && !e.text.contains('\n') {
            let l = &mut self.lines[e.from.line];
            l.truncate(e.from.col);
            l.push_str(&e.text);
            l.push_str(&tail);
        } else {
            let mut new = split(&e.text);
            new[0].insert_str(0, &self.lines[e.from.line][..e.from.col]);
            if let Some(last) = new.last_mut() {
                last.push_str(&tail);
            }
            self.lines.splice(e.from.line..=e.to.line, new);
        }
        self.touched = self.touched.min(e.from.line);
        self.version += 1;
        let back = Edit { from: e.from, to: end, text: old };
        self.changes.push(e);
        back
    }

    /// Edits that don't overlap, all counted in the text as it is now. The
    /// cursors move along, unless you say where they go.
    pub fn edit(&mut self, mut edits: Vec<Edit>, sels: Option<Vec<Sel>>, kind: Step) {
        edits.retain(|e| e.from != e.to || !e.text.is_empty());
        if edits.is_empty() {
            if let Some(s) = sels {
                self.select(s);
            }
            return;
        }
        edits.sort_by_key(|e| (e.from, e.to));
        // two cursors may both want what's between them
        for n in 1..edits.len() {
            let end = edits[n - 1].to;
            edits[n].from = edits[n].from.max(end);
            edits[n].to = edits[n].to.max(end);
        }
        let before = self.sels.clone();
        let was = self.name;
        let mut back = vec![];
        for e in edits.into_iter().rev() {
            for s in &mut self.sels {
                let caret = s.is_empty();
                let forward = s.head >= s.anchor;
                *s = Sel { anchor: e.moves(s.anchor, caret || !forward), head: e.moves(s.head, caret || forward) };
            }
            for c in &mut self.closers {
                *c = e.moves(*c, true);
            }
            back.push(self.change(e));
        }
        back.reverse();
        self.names += 1;
        self.name = self.names;
        self.redo.clear();
        self.goal = None;
        let joins = kind != Step::Alone && self.undo.last().is_some_and(|u| u.kind == kind);
        if joins && let Some(u) = self.undo.last_mut() {
            // the newest is undone first
            back.append(&mut u.edits);
            u.edits = back;
        } else {
            self.undo.push(Undo { edits: back, before, kind, was });
            if self.undo.len() > 5000 {
                self.undo.remove(0);
            }
        }
        if let Some(s) = sels {
            self.sels = s;
        }
        self.tidy();
    }

    /// The next change is an undo step of its own
    pub fn pause(&mut self) {
        if let Some(u) = self.undo.last_mut() {
            u.kind = Step::Alone;
        }
    }
    /// How many steps there are, to join those after it into one
    pub fn steps(&self) -> usize {
        self.undo.len()
    }
    pub fn join_since(&mut self, steps: usize) {
        while self.undo.len() > steps + 1 {
            let Some(mut last) = self.undo.pop() else { break };
            if let Some(u) = self.undo.last_mut() {
                last.edits.append(&mut u.edits);
                u.edits = last.edits;
                u.kind = Step::Alone;
            }
        }
    }

    fn go_back(&mut self, redo: bool) -> bool {
        let Some(u) = (if redo { self.redo.pop() } else { self.undo.pop() }) else { return false };
        let (now, name) = (self.sels.clone(), self.name);
        let mut back = vec![];
        for e in u.edits {
            back.push(self.change(e));
        }
        back.reverse();
        let other = Undo { edits: back, before: now, kind: Step::Alone, was: name };
        self.name = u.was;
        self.closers.clear();
        self.goal = None;
        if redo { self.undo.push(other) } else { self.redo.push(other) }
        self.sels = u.before;
        self.tidy();
        true
    }
    pub fn undo(&mut self) -> bool {
        self.go_back(false)
    }
    pub fn redo(&mut self) -> bool {
        self.go_back(true)
    }

    /// All of it anew: from the disk, a formatter. Only what's different
    /// changes, so the cursor stays with its code.
    pub fn replace_all(&mut self, text: &str) {
        let new = split(text);
        let (old, n) = (self.lines.len(), new.len());
        let same = self.lines.iter().zip(&new).take_while(|(a, b)| a == b).count();
        if same == old && same == n {
            return;
        }
        let same_end = self.lines.iter().rev().zip(new.iter().rev()).take(old.min(n) - same.min(old.min(n))).take_while(|(a, b)| a == b).count();
        let (from, to, text) = if same_end > 0 {
            let mut t = new[same..n - same_end].join("\n");
            if n - same_end > same {
                t.push('\n');
            }
            (at(same, 0), at(old - same_end, 0), t)
        } else if same > 0 {
            let end = at(same - 1, self.lines[same - 1].len());
            (end, self.end(), new[same..].iter().fold(String::new(), |s, l| s + "\n" + l))
        } else {
            (at(0, 0), self.end(), new.join("\n"))
        };
        self.edit(vec![Edit::new(from, to, text)], None, Step::Alone);
    }

    // ---- the cursors

    pub fn select(&mut self, sels: Vec<Sel>) {
        if !sels.is_empty() {
            self.main = sels.len() - 1;
            self.sels = sels;
            self.goal = None;
            self.closers.retain(|c| self.sels.iter().any(|s| s.head.line == c.line && s.head <= *c));
            self.tidy();
            self.pause();
        }
    }
    pub fn go(&mut self, p: Pos) {
        self.select(vec![Sel::caret(p)]);
    }

    /// Where up or down gets you: in the column you started from
    pub fn goal_in(&self, line: usize) -> Pos {
        self.at_column(line, self.goal.as_ref().and_then(|g| g.first().copied()).unwrap_or_else(|| self.column(self.head())))
    }
    /// Moves the cursors, and remembers which column they'd like
    pub fn keep_goal(&mut self, sels: Vec<Sel>) {
        let goal = self.goal.take().unwrap_or_else(|| vec![self.column(self.head())]);
        self.select(sels);
        self.goal = Some(goal);
    }

    fn tidy(&mut self) {
        let main = self.sels[self.main.min(self.sels.len() - 1)];
        let mut list: Vec<Sel> = self.sels.iter().map(|s| Sel { anchor: self.clamp(s.anchor), head: self.clamp(s.head) }).collect();
        list.sort_by_key(|s| (s.from(), s.to()));
        let mut out: Vec<Sel> = vec![];
        for s in list {
            match out.last_mut() {
                Some(l) if s.from() < l.to() || s.from() == l.to() && (s.is_empty() || l.is_empty()) => {
                    let (from, to) = (l.from(), l.to().max(s.to()));
                    *l = if l.head < l.anchor || s.head < s.anchor { Sel { anchor: to, head: from } } else { Sel { anchor: from, head: to } };
                }
                _ => out.push(s),
            }
        }
        let head = self.clamp(main.head);
        self.main = out.iter().position(|s| s.from() <= head && head <= s.to()).unwrap_or(out.len() - 1);
        self.sels = out;
    }

    pub fn left(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return if p.line == 0 { p } else { at(p.line - 1, self.line(p.line - 1).len()) };
        }
        let mut col = p.col;
        for (n, c) in self.line(p.line)[..p.col].char_indices().rev() {
            col = n;
            if !joins(c) {
                break;
            }
        }
        at(p.line, col)
    }
    pub fn right(&self, p: Pos) -> Pos {
        let l = self.line(p.line);
        if p.col >= l.len() {
            return if p.line + 1 < self.lines.len() { at(p.line + 1, 0) } else { p };
        }
        let more = l[p.col..].char_indices().skip(1).find(|(_, c)| !joins(*c)).map_or(l.len() - p.col, |c| c.0);
        at(p.line, p.col + more)
    }
    fn word_left(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return self.left(p);
        }
        let mut kind = None;
        let mut col = 0;
        for (n, c) in self.line(p.line)[..p.col].char_indices().rev() {
            let k = class(c);
            if kind.is_some_and(|was| was != k) {
                col = n + c.len_utf8();
                break;
            }
            if k != Class::Space {
                kind = Some(k);
            }
        }
        at(p.line, col)
    }
    fn word_right(&self, p: Pos) -> Pos {
        let l = self.line(p.line);
        if p.col >= l.len() {
            return self.right(p);
        }
        let mut kind = None;
        for (n, c) in l[p.col..].char_indices() {
            let k = class(c);
            if kind.is_some_and(|was| was != k) {
                return at(p.line, p.col + n);
            }
            if k != Class::Space {
                kind = Some(k);
            }
        }
        at(p.line, l.len())
    }

    /// How wide the line is up to there, tabs counted
    pub fn column(&self, p: Pos) -> usize {
        column(&self.line(p.line)[..p.col], self.indent.tab_size)
    }
    pub fn at_column(&self, line: usize, col: usize) -> Pos {
        at(line, from_column(self.line(line), col, self.indent.tab_size))
    }

    pub fn target(&self, p: Pos, to: To, goal: usize) -> Pos {
        let lines = |n: isize| {
            let line = p.line as isize + n;
            if line < 0 {
                at(0, 0)
            } else if line >= self.lines.len() as isize {
                self.end()
            } else {
                self.at_column(line as usize, goal)
            }
        };
        match to {
            To::Left => self.left(p),
            To::Right => self.right(p),
            To::WordLeft => self.word_left(p),
            To::WordRight => self.word_right(p),
            To::Up => lines(-1),
            To::Down => lines(1),
            To::Lines(n) => {
                let to = lines(n);
                if to == at(0, 0) { self.at_column(0, goal) } else { to }
            }
            To::LineStart => {
                let l = self.line(p.line);
                let first = l.len() - l.trim_start().len();
                at(p.line, if p.col == first { 0 } else { first })
            }
            To::LineEnd => at(p.line, self.line(p.line).len()),
            To::Start => at(0, 0),
            To::End => self.end(),
            To::Bracket => self.bracket_at(p).map_or(p, |(_, b)| b),
        }
    }

    /// `select`: the anchor stays
    pub fn go_to(&mut self, to: To, select: bool) {
        let vertical = matches!(to, To::Up | To::Down | To::Lines(_));
        let goals = self.goal.take().filter(|g| vertical && g.len() == self.sels.len()).unwrap_or_else(|| self.sels.iter().map(|s| self.column(s.head)).collect());
        let main = self.main;
        let sels: Vec<Sel> = self
            .sels
            .iter()
            .zip(&goals)
            .map(|(s, goal)| {
                // an arrow leaves a selection at its end
                let head = match to {
                    To::Left if !select && !s.is_empty() => s.from(),
                    To::Right if !select && !s.is_empty() => s.to(),
                    _ => self.target(s.head, to, *goal),
                };
                Sel { anchor: if select { s.anchor } else { head }, head }
            })
            .collect();
        self.select(sels);
        self.main = main.min(self.sels.len() - 1);
        if vertical && goals.len() == self.sels.len() {
            self.goal = Some(goals);
        }
    }

    pub fn word_at(&self, p: Pos) -> Option<Range<usize>> {
        let l = self.line(p.line);
        let start = l[..p.col].char_indices().rev().take_while(|(_, c)| class(*c) == Class::Word).last().map_or(p.col, |c| c.0);
        let end = p.col + l[p.col..].find(|c| class(c) != Class::Word).unwrap_or(l.len() - p.col);
        (start < end).then_some(start..end)
    }
    /// A double click there
    pub fn whole_word(&self, p: Pos) -> Sel {
        if let Some(w) = self.word_at(p) {
            return Sel { anchor: at(p.line, w.start), head: at(p.line, w.end) };
        }
        let l = self.line(p.line);
        let kind = l[p.col..].chars().next().or(l[..p.col].chars().next_back()).map(class);
        let same = |c: char| Some(class(c)) == kind;
        let start = l[..p.col].char_indices().rev().take_while(|(_, c)| same(*c)).last().map_or(p.col, |c| c.0);
        let end = p.col + l[p.col..].find(|c| !same(c)).unwrap_or(l.len() - p.col);
        Sel { anchor: at(p.line, start), head: at(p.line, end) }
    }

    /// The lines the cursors are on, each once
    fn blocks(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        for s in &self.sels {
            let (from, to) = (s.from(), s.to());
            let last = if to.col == 0 && to.line > from.line { to.line } else { to.line + 1 };
            match out.last_mut() {
                Some(r) if r.end >= from.line => r.end = r.end.max(last),
                _ => out.push(from.line..last),
            }
        }
        out
    }

    // ---- typing

    /// In place of what's selected. `each`: one for every cursor.
    pub fn insert(&mut self, texts: &[String], kind: Step) {
        let edits = self.sels.iter().enumerate().map(|(n, s)| Edit::new(s.from(), s.to(), texts[n % texts.len()].clone())).collect();
        self.edit(edits, None, kind);
        self.collapse();
    }
    fn collapse(&mut self) {
        for s in &mut self.sels {
            s.anchor = s.head.max(s.anchor);
            s.head = s.anchor;
        }
        self.tidy();
    }

    fn is_code(&self) -> bool {
        matches!(self.lang, Lang::C | Lang::Cpp | Lang::Rust)
    }

    /// A character from the keyboard: brackets close, a } finds its place
    pub fn type_in(&mut self, text: &str) {
        let mut chars = text.chars();
        let one = chars.next().filter(|_| chars.next().is_none());
        let kind = if text.chars().all(char::is_whitespace) { Step::Alone } else { Step::Typing };
        if kind == Step::Alone {
            self.pause();
        }
        let Some(c) = one else { return self.insert(&[text.into()], Step::Typing) };
        let close = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '"' => Some('"'),
            '\'' if self.lang != Lang::Rust && !matches!(self.lang, Lang::Markdown | Lang::Text | Lang::Lisp | Lang::Diff) => Some('\''),
            '`' if self.lang == Lang::Markdown => Some('`'),
            _ => None,
        };
        // over the one that's there
        if ")]}\"'`".contains(c) && self.sels.iter().all(|s| s.is_empty() && self.closers.contains(&s.head) && self.line(s.head.line)[s.head.col..].starts_with(c)) {
            let heads: Vec<Pos> = self.sels.iter().map(|s| s.head).collect();
            self.closers.retain(|p| !heads.contains(p));
            let to = heads.iter().map(|p| Sel::caret(at(p.line, p.col + c.len_utf8()))).collect();
            self.sels = to;
            self.tidy();
            return;
        }
        if let Some(close) = close {
            if self.sels.iter().any(|s| !s.is_empty()) {
                let mut edits = vec![];
                for s in &self.sels {
                    edits.push(Edit::new(s.from(), s.from(), c));
                    edits.push(Edit::new(s.to(), s.to(), close));
                }
                let n = c.len_utf8();
                let sels = self
                    .sels
                    .iter()
                    .map(|s| {
                        let same = |p: Pos| at(p.line, p.col + if p.line == s.from().line { n } else { 0 });
                        Sel { anchor: same(s.anchor), head: same(s.head) }
                    })
                    .collect::<Vec<_>>();
                // more than one on a line would have to be counted together
                return if sels.len() == 1 { self.edit(edits, Some(sels), Step::Alone) } else { self.edit(edits, None, Step::Alone) };
            }
            let fits = self.sels.iter().all(|s| {
                let l = self.line(s.head.line);
                let next = l[s.head.col..].chars().next();
                let before = l[..s.head.col].chars().next_back();
                let quote = close == c;
                next.is_none_or(|n| n.is_whitespace() || ")]};:,>".contains(n)) && !(quote && before.is_some_and(|b| class(b) == Class::Word || b == c || b == '\\'))
            });
            if fits {
                self.insert(&[format!("{c}{close}")], Step::Typing);
                for s in &mut self.sels {
                    s.head.col -= close.len_utf8();
                    s.anchor = s.head;
                    self.closers.push(s.head);
                }
                return;
            }
        }
        self.insert(&[c.to_string()], kind);
        if c == '}' && (self.is_code() || self.lang == Lang::Json) || c == ')' && self.lang == Lang::Cmake {
            self.settle(c);
        }
        if c == ':' && matches!(self.lang, Lang::C | Lang::Cpp) {
            let p = self.head();
            let l = self.line(p.line).trim();
            if self.sels.len() == 1 && (l.starts_with("case ") && !l.contains("::") || ["default:", "public:", "private:", "protected:"].contains(&l)) {
                self.indent_line(p.line);
            }
        }
    }

    /// A closing bracket alone on its line goes under the line that opened it
    fn settle(&mut self, c: char) {
        let heads: Vec<Pos> = self.sels.iter().map(|s| s.head).collect();
        let mut edits = vec![];
        for p in heads {
            let l = self.line(p.line);
            if l[..p.col].trim() != c.to_string() {
                continue;
            }
            let bracket = at(p.line, p.col - 1);
            if let Some((_, open)) = self.matching(bracket) {
                let o = self.line(open.line);
                let want = o[..o.len() - o.trim_start().len()].to_string();
                edits.push(Edit::new(at(p.line, 0), bracket, want));
            }
        }
        self.edit(edits, None, Step::Typing);
    }

    pub fn unit(&self) -> String {
        if self.indent.tabs { "\t".into() } else { " ".repeat(self.indent.size) }
    }
    pub fn spaces(&self, wide: usize) -> String {
        if self.indent.tabs { "\t".repeat(wide / self.indent.tab_size) + &" ".repeat(wide % self.indent.tab_size) } else { " ".repeat(wide) }
    }
    pub fn indent_of(&self, line: usize) -> usize {
        let l = self.line(line);
        column(&l[..l.len() - l.trim_start().len()], self.indent.tab_size)
    }

    /// How far in a line belongs, from those above it
    pub fn wanted(&self, line: usize) -> usize {
        let Some(above) = (0..line).rev().find(|n| !self.line(*n).trim().is_empty() && !(self.is_code() && self.line(*n).starts_with('#') && self.lang != Lang::Rust)) else { return 0 };
        let size = if self.indent.tabs { self.indent.tab_size } else { self.indent.size };
        let mut wide = self.indent_of(above);
        let code = strip(self.line(above), self.lang);
        let code = code.trim();
        let here = self.line(line).trim_start();
        let opens = match self.lang {
            Lang::Python => code.ends_with([':', '(', '[', '{']),
            Lang::Yaml => code.ends_with(':'),
            Lang::Shell => code.ends_with('{') || code == "then" || code == "do" || code.ends_with(" then") || code.ends_with(" do") || code == "else",
            Lang::Lua => ["then", "do", "else", "{", "("].iter().any(|w| code.ends_with(w)) || code.contains("function") && code.ends_with(')'),
            Lang::Make => code.ends_with(':') || code.contains(": "),
            _ => code.ends_with(['{', '(', '[']),
        };
        if opens && !(self.lang == Lang::Cpp && code.starts_with("namespace")) {
            wide += size;
        } else if matches!(self.lang, Lang::C | Lang::Cpp) {
            let label = |l: &str| (l.starts_with("case ") || l.starts_with("default")) && l.ends_with(':');
            let access = ["public:", "private:", "protected:"].contains(&code);
            let control = |l: &str| ["if (", "if(", "for (", "for(", "while (", "while(", "else if ("].iter().any(|w| l.starts_with(w)) && l.ends_with(')') || l == "else" || l == "do";
            if label(code) || access || control(code) && !here.starts_with('{') {
                wide += size;
            } else if above > 0 {
                // after the one line of an `if` without { }: back out
                let before = strip(self.line(above - 1), self.lang);
                if control(before.trim()) && !code.starts_with('{') {
                    wide = self.indent_of(above - 1);
                }
            }
            if label(here.split("//").next().unwrap_or("").trim_end()) && !label(code) && !code.ends_with('{') {
                wide = wide.saturating_sub(size);
            }
            if ["public:", "private:", "protected:"].contains(&here.trim_end()) {
                wide = wide.saturating_sub(size);
            }
        }
        if here.starts_with(['}', ')', ']']) {
            wide = match self.matching(at(line, self.line(line).len() - here.len())) {
                Some((_, open)) => self.indent_of(open.line),
                None => wide.saturating_sub(size),
            };
        }
        wide
    }

    pub fn indent_line(&mut self, line: usize) {
        let l = self.line(line);
        let old = l.len() - l.trim_start().len();
        let want = self.spaces(self.wanted(line));
        if l[..old] != want {
            self.edit(vec![Edit::new(at(line, 0), at(line, old), want)], None, Step::Typing);
        }
    }
    /// Those lines, one after the other: each looks at the one above
    pub fn indent_lines(&mut self, lines: Range<usize>) {
        let steps = self.steps();
        self.pause();
        for n in lines {
            if self.line(n).trim().is_empty() {
                let end = self.line(n).len();
                self.edit(vec![Edit::new(at(n, 0), at(n, end), "")], None, Step::Alone);
            } else {
                self.indent_line(n);
            }
        }
        self.join_since(steps);
    }

    pub fn new_line(&mut self) {
        self.pause();
        let mut edits = vec![];
        let mut backs = vec![];
        for s in &self.sels {
            let (from, to) = (s.from(), s.to());
            let before = &self.line(from.line)[..from.col];
            let after = &self.line(to.line)[to.col..];
            let mut indent = before[..before.len() - before.trim_start().len()].to_string();
            if self.lang != Lang::Text {
                // what the line below would want, if this one ended here
                let mut small = Text::new("", self.lang);
                small.indent = self.indent;
                let first = from.line.saturating_sub(3);
                small.lines = self.lines[first..from.line].to_vec();
                small.lines.push(before.into());
                small.lines.push(String::new());
                let n = small.lines.len() - 1;
                if !before.trim().is_empty() {
                    indent = small.spaces(small.wanted(n));
                } else if from.col == 0 {
                    indent.clear();
                }
            }
            if self.lang == Lang::Markdown || matches!(self.lang, Lang::Cpp | Lang::C | Lang::Rust) {
                indent.push_str(&carry_on(before.trim_start(), self.lang));
            }
            let between = before.ends_with(['{', '(', '[']) && after.trim_start().starts_with(['}', ')', ']']);
            let mut text = format!("\n{indent}");
            if between {
                let l = self.line(from.line);
                let outer = &l[..l.len() - l.trim_start().len()];
                text += &format!("\n{outer}");
                backs.push(outer.len() + 1);
            } else {
                backs.push(0);
            }
            let skip = after.len() - after.trim_start_matches([' ', '\t']).len();
            // blanks left at the end of the old line go
            let start = if before.trim().is_empty() { 0 } else { before.trim_end_matches([' ', '\t']).len() };
            edits.push(Edit::new(at(from.line, start), at(to.line, to.col + skip), text));
        }
        self.edit(edits, None, Step::Alone);
        self.collapse();
        if backs.len() == self.sels.len() {
            for (s, back) in self.sels.iter_mut().zip(backs) {
                if back > 0 {
                    let line = s.head.line - 1;
                    s.head = at(line, self.lines[line].len());
                    s.anchor = s.head;
                }
            }
        }
    }

    // ---- deleting

    pub fn delete(&mut self, to: To) {
        let pair = to == To::Left
            && self.sels.iter().all(|s| {
                let (before, after) = self.line(s.head.line).split_at(s.head.col);
                let both = (before.chars().next_back(), after.chars().next());
                s.is_empty() && self.closers.contains(&s.head) && [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')].iter().any(|p| both == (Some(p.0), Some(p.1)))
            });
        let mut edits: Vec<Edit> = self
            .sels
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    return Edit::new(s.from(), s.to(), "");
                }
                let p = s.head;
                let mut q = match to {
                    To::LineStart if p.col > 0 => at(p.line, 0),
                    To::LineStart => self.left(p),
                    To::LineEnd if p.col == self.line(p.line).len() => self.right(p),
                    _ => self.target(p, to, 0),
                };
                // blanks at the start go back a step at a time
                let before = &self.line(p.line)[..p.col];
                if to == To::Left && !self.indent.tabs && p.col > 1 && before.bytes().all(|b| b == b' ') {
                    q = at(p.line, (p.col - 1) / self.indent.size * self.indent.size);
                }
                let end = if pair { at(p.line, p.col + 1) } else { p };
                Edit::new(p.min(q), end.max(q), "")
            })
            .collect();
        edits.sort_by_key(|e| e.from);
        let mut n = 1;
        while n < edits.len() {
            if edits[n].from < edits[n - 1].to {
                edits[n - 1].to = edits[n - 1].to.max(edits[n].to);
                edits.remove(n);
            } else {
                n += 1;
            }
        }
        let kind = if self.sels.iter().any(|s| !s.is_empty()) { Step::Alone } else { Step::Deleting };
        self.edit(edits, None, kind);
        self.collapse();
    }

    /// What copying takes: the lines, if nothing's selected
    pub fn copy(&self) -> (Vec<String>, bool) {
        if self.sels.iter().all(Sel::is_empty) {
            return (self.blocks().into_iter().map(|b| self.lines[b].join("\n") + "\n").collect(), true);
        }
        (self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.between(s.from(), s.to())).collect(), false)
    }
    pub fn cut(&mut self) {
        if self.sels.iter().all(Sel::is_empty) { self.delete_lines() } else { self.insert(&[String::new()], Step::Alone) }
    }
    pub fn delete_lines(&mut self) {
        let last = self.lines.len();
        let edits = self
            .blocks()
            .into_iter()
            .map(|b| {
                if b.end < last {
                    Edit::new(at(b.start, 0), at(b.end, 0), "")
                } else if b.start > 0 {
                    Edit::new(at(b.start - 1, self.line(b.start - 1).len()), self.end(), "")
                } else {
                    Edit::new(at(0, 0), self.end(), "")
                }
            })
            .collect();
        self.edit(edits, None, Step::Alone);
        self.collapse();
    }

    // ---- whole lines

    pub fn indent_more(&mut self) {
        let unit = self.unit();
        let edits = self.blocks().into_iter().flatten().filter(|n| !self.line(*n).is_empty()).map(|n| Edit::new(at(n, 0), at(n, 0), unit.clone())).collect();
        self.edit(edits, None, Step::Alone);
    }
    pub fn indent_less(&mut self) {
        let size = if self.indent.tabs { self.indent.tab_size } else { self.indent.size };
        let edits = self
            .blocks()
            .into_iter()
            .flatten()
            .map(|n| {
                let old = self.line(n).len() - self.line(n).trim_start().len();
                Edit::new(at(n, 0), at(n, old), self.spaces(self.indent_of(n).saturating_sub(size)))
            })
            .collect();
        self.edit(edits, None, Step::Alone);
    }
    pub fn tab(&mut self) {
        if self.sels.iter().any(|s| !s.is_empty()) {
            return self.indent_more();
        }
        let texts: Vec<String> = self
            .sels
            .iter()
            .map(|s| if self.indent.tabs { "\t".into() } else { " ".repeat(self.indent.size - self.column(s.head) % self.indent.size) })
            .collect();
        self.insert(&texts, Step::Typing);
    }

    pub fn toggle_comment(&mut self) {
        let mark = match self.lang {
            Lang::C | Lang::Cpp | Lang::Rust | Lang::Json => "//",
            Lang::Lua => "--",
            Lang::Lisp => ";;",
            Lang::Markdown | Lang::Text | Lang::Diff => return,
            _ => "#",
        };
        let lines: Vec<usize> = self.blocks().into_iter().flatten().filter(|n| !self.line(*n).trim().is_empty()).collect();
        let on = lines.iter().all(|n| self.line(*n).trim_start().starts_with(mark));
        let left = lines.iter().map(|n| self.line(*n).len() - self.line(*n).trim_start().len()).min().unwrap_or(0);
        let edits = lines
            .into_iter()
            .map(|n| {
                if on {
                    let l = self.line(n);
                    let start = l.len() - l.trim_start().len();
                    let space = usize::from(l[start + mark.len()..].starts_with(' '));
                    Edit::new(at(n, start), at(n, start + mark.len() + space), "")
                } else {
                    Edit::new(at(n, left), at(n, left), format!("{mark} "))
                }
            })
            .collect();
        self.edit(edits, None, Step::Alone);
    }

    pub fn move_lines(&mut self, down: bool) {
        let blocks = self.blocks();
        let last = self.lines.len();
        if blocks.iter().any(|b| if down { b.end >= last } else { b.start == 0 }) {
            return;
        }
        let mut edits = vec![];
        for b in &blocks {
            let block = self.lines[b.clone()].join("\n");
            let (from, to, text) = if down { (b.start, b.end, format!("{}\n{block}", self.line(b.end))) } else { (b.start - 1, b.end - 1, format!("{block}\n{}", self.line(b.start - 1))) };
            edits.push(Edit::new(at(from, 0), at(to, self.line(to).len()), text));
        }
        let shift = |p: Pos| at(if down { p.line + 1 } else { p.line - 1 }, p.col);
        let sels = self.sels.iter().map(|s| Sel { anchor: shift(s.anchor), head: shift(s.head) }).collect();
        self.edit(edits, Some(sels), Step::Alone);
    }
    pub fn copy_lines(&mut self, down: bool) {
        let mut edits = vec![];
        let mut shifts = vec![];
        let mut more = 0;
        for b in self.blocks() {
            let block = self.lines[b.clone()].join("\n");
            edits.push(Edit::new(at(b.start, 0), at(b.start, 0), format!("{block}\n")));
            if down {
                more += b.len();
            }
            shifts.push((b.clone(), more));
            if !down {
                more += b.len();
            }
        }
        let shift = |p: Pos| at(p.line + shifts.iter().rev().find(|(b, _)| b.start <= p.line).map_or(0, |s| s.1), p.col);
        let sels = self.sels.iter().map(|s| Sel { anchor: shift(s.anchor), head: shift(s.head) }).collect();
        self.edit(edits, Some(sels), Step::Alone);
    }
    /// An empty line below, wherever you are in this one
    pub fn open_line(&mut self) {
        self.go_to(To::LineEnd, false);
        self.new_line();
    }

    // ---- more cursors

    pub fn add_cursor(&mut self, down: bool) {
        let main = self.head();
        let edge = if down { self.sels.last() } else { self.sels.first() }.map_or(main, |s| s.head);
        let to = self.target(edge, if down { To::Down } else { To::Up }, self.column(main));
        if to.line != edge.line {
            let mut sels = self.sels.clone();
            sels.push(Sel::caret(to));
            self.select(sels);
        }
    }
    /// The word here, then the next one like it, and the next
    pub fn select_next(&mut self) {
        if self.sels.iter().any(Sel::is_empty) {
            let sels = self.sels.iter().map(|s| if s.is_empty() { self.word_at(s.head).map_or(*s, |w| Sel { anchor: at(s.head.line, w.start), head: at(s.head.line, w.end) }) } else { *s }).collect();
            return self.select(sels);
        }
        let s = self.sels[self.main];
        let what = self.between(s.from(), s.to());
        let find = Find { what, case: true, ..Find::default() };
        let start = self.sels[self.main].to();
        if let Some((from, to)) = self.find_next(&find, start).filter(|(f, _)| !self.sels.iter().any(|s| s.from() == *f)) {
            let mut sels = self.sels.clone();
            sels.push(Sel { anchor: from, head: to });
            self.select(sels);
        }
    }

    // ---- brackets

    /// Which bracket goes with the one right here? True if it opens.
    pub fn matching(&self, p: Pos) -> Option<(bool, Pos)> {
        let c = self.line(p.line)[p.col..].chars().next()?;
        const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
        let (open, close) = PAIRS.into_iter().find(|(a, b)| *a == c || *b == c)?;
        let forward = c == open;
        let mut deep = 0;
        // far enough for any function; a whole big file would take too long
        const FAR: usize = 5000;
        let step = |deep: &mut i32, x: char| {
            if x == open {
                *deep += 1;
            } else if x == close {
                *deep -= 1;
            }
            *deep == 0 && (x == open || x == close)
        };
        if forward {
            for n in p.line..self.lines.len().min(p.line + FAR) {
                let start = if n == p.line { p.col } else { 0 };
                let code = strip(self.line(n), self.lang);
                for (i, x) in code.char_indices().filter(|(i, _)| *i >= start) {
                    if step(&mut deep, x) {
                        return Some((true, at(n, i)));
                    }
                }
            }
        } else {
            for n in (p.line.saturating_sub(FAR)..=p.line).rev() {
                let end = if n == p.line { p.col + 1 } else { usize::MAX };
                let code = strip(self.line(n), self.lang);
                for (i, x) in code.char_indices().rev().filter(|(i, _)| *i < end) {
                    if step(&mut deep, x) {
                        return Some((false, at(n, i)));
                    }
                }
            }
        }
        None
    }
    /// The bracket after the cursor, or before it, and its other half
    pub fn bracket_at(&self, p: Pos) -> Option<(Pos, Pos)> {
        let near = |q: Pos| self.matching(q).map(|(_, m)| (q, m));
        near(p).or_else(|| (p.col > 0).then(|| self.left(p)).and_then(near))
    }

    /// What folds away from this line: up to which one
    pub fn fold(&self, line: usize) -> Option<usize> {
        let l = self.line(line);
        if self.lang == Lang::Markdown {
            let level = |l: &str| Some(l.bytes().take_while(|b| *b == b'#').count()).filter(|n| *n > 0 && l[*n..].starts_with(' '));
            let mine = level(l)?;
            let next = (line + 1..self.lines.len()).find(|n| level(self.line(*n)).is_some_and(|k| k <= mine)).unwrap_or(self.lines.len());
            return (next > line + 1).then_some(next - 1);
        }
        if matches!(self.lang, Lang::Python | Lang::Yaml) {
            let mine = self.indent_of(line);
            if l.trim().is_empty() {
                return None;
            }
            let last = (line + 1..self.lines.len()).take_while(|n| self.line(*n).trim().is_empty() || self.indent_of(*n) > mine).filter(|n| !self.line(*n).trim().is_empty()).last();
            return last;
        }
        let code = strip(l, self.lang);
        let mut open = vec![];
        for (i, c) in code.char_indices() {
            match c {
                '{' | '(' | '[' => open.push(i),
                '}' | ')' | ']' => drop(open.pop()),
                _ => {}
            }
        }
        let (_, end) = self.matching(at(line, *open.first()?))?;
        (end.line > line + 1).then(|| end.line - 1)
    }
}

pub fn split(text: &str) -> Vec<String> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

pub fn column(s: &str, tab: usize) -> usize {
    s.chars().filter(|c| !joins(*c)).fold(0, |n, c| if c == '\t' { n + tab - n % tab } else { n + unicode_width::UnicodeWidthChar::width(c).unwrap_or(1) })
}
pub fn from_column(s: &str, col: usize, tab: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        let next = if c == '\t' { n + tab - n % tab } else { n + unicode_width::UnicodeWidthChar::width(c).unwrap_or(1) };
        if next > col {
            return i;
        }
        n = next;
    }
    s.len()
}

/// The next line of a comment or a list begins like this one
fn carry_on(before: &str, lang: Lang) -> String {
    if lang == Lang::Markdown {
        for m in ["- [ ] ", "- [x] ", "- ", "* ", "+ ", "> "] {
            if let Some(rest) = before.strip_prefix(m) {
                return if rest.trim().is_empty() { String::new() } else { m.replace('x', " ") };
            }
        }
        return match before.split_once(". ") {
            Some((n, rest)) if !rest.is_empty() => n.parse::<u32>().map_or(String::new(), |n| format!("{}. ", n + 1)),
            _ => String::new(),
        };
    }
    if before.starts_with("/*") && !before.contains("*/") {
        return " * ".into();
    }
    if before.starts_with("* ") && !before.contains("*/") {
        return "* ".into();
    }
    ["/// ", "//! "].into_iter().find(|m| before.starts_with(m)).map_or(String::new(), Into::into)
}

/// The line with its strings and comments blanked out, as long as it was
pub fn strip(line: &str, lang: Lang) -> String {
    use crate::syntax::{Kind, State, line as parts};
    if !line.contains(['"', '\'', '/', '#', '-', ';']) {
        return line.into();
    }
    let mut out = String::with_capacity(line.len());
    let mut from = 0;
    for (to, kind) in parts(lang, &State::Code, line).0 {
        match kind {
            Kind::Comment | Kind::String if lang != Lang::Text => out.extend(std::iter::repeat_n(' ', to - from)),
            _ => out.push_str(&line[from..to]),
        }
        from = to;
    }
    out
}

// ---- finding

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Find {
    pub what: String,
    pub case: bool,
    pub word: bool,
    pub regexp: bool,
}

/// Compiled once for a whole search
pub struct Finder {
    regex: Option<regex_lite::Regex>,
    word: bool,
}
impl Finder {
    /// Err: it isn't a regular expression
    pub fn new(f: &Find) -> Result<Finder, String> {
        if f.what.is_empty() {
            return Ok(Finder { regex: None, word: false });
        }
        let what = if f.regexp { f.what.clone() } else { regex_lite::escape(&f.what) };
        let flags = if f.case { "" } else { "(?i)" };
        regex_lite::Regex::new(&format!("{flags}{what}")).map(|r| Finder { regex: Some(r), word: f.word }).map_err(|e| e.to_string())
    }
    /// Those in this line
    pub fn in_line(&self, line: &str) -> Vec<Range<usize>> {
        let Some(r) = &self.regex else { return vec![] };
        let edge = |n: usize| {
            let word = |c: Option<char>| c.is_some_and(|c| class(c) == Class::Word);
            word(line[..n].chars().next_back()) != word(line[n..].chars().next())
        };
        r.find_iter(line).map(|m| m.range()).filter(|m| !m.is_empty() && (!self.word || edge(m.start) && edge(m.end))).collect()
    }
    /// `$` finds the end of the line, which is nothing at all
    pub fn even_empty(&self, line: &str) -> Vec<Range<usize>> {
        self.regex.iter().flat_map(|r| r.find_iter(line).map(|m| m.range())).collect()
    }
}

impl Text {
    /// More than one line, which `in_line` can't see
    fn find_long(&self, what: &str) -> Vec<(Pos, Pos)> {
        let all = self.all();
        let mut out = vec![];
        let (mut line, mut start, mut done) = (0, 0, 0);
        for (n, _) in all.match_indices(what) {
            line += all[done..n].matches('\n').count();
            start = all[start..n].rfind('\n').map_or(start, |i| start + i + 1);
            done = n;
            let from = at(line, n - start);
            out.push((from, Edit::new(from, from, what).end()));
        }
        out
    }
    pub fn find_all(&self, f: &Find) -> Vec<(Pos, Pos)> {
        if f.what.contains('\n') && !f.regexp {
            return self.find_long(&f.what);
        }
        let Ok(finder) = Finder::new(f) else { return vec![] };
        self.lines.iter().enumerate().flat_map(|(n, l)| finder.in_line(l).into_iter().map(move |r| (at(n, r.start), at(n, r.end)))).collect()
    }
    /// From there on, and round again from the top
    pub fn find_next(&self, f: &Find, from: Pos) -> Option<(Pos, Pos)> {
        let all = self.find_all(f);
        all.iter().find(|m| m.0 >= from).or(all.first()).copied()
    }
    pub fn find_before(&self, f: &Find, from: Pos) -> Option<(Pos, Pos)> {
        let all = self.find_all(f);
        all.iter().rev().find(|m| m.1 <= from).or(all.last()).copied()
    }
    /// What the found text becomes: $1 is the first (group)
    pub fn replacement(&self, f: &Find, found: (Pos, Pos), with: &str) -> String {
        if !f.regexp {
            return with.into();
        }
        let line = self.line(found.0.line);
        let Ok(Finder { regex: Some(r), .. }) = Finder::new(f) else { return with.into() };
        let Some(c) = r.captures_at(line, found.0.col) else { return with.into() };
        let mut out = String::new();
        c.expand(&with.replace("\\n", "\n").replace("\\t", "\t"), &mut out);
        out
    }
    pub fn replace_found(&mut self, f: &Find, with: &str) -> usize {
        let edits: Vec<Edit> = self.find_all(f).into_iter().map(|m| Edit::new(m.0, m.1, self.replacement(f, m, with))).collect();
        let n = edits.len();
        self.edit(edits, None, Step::Alone);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// | is a cursor, [ ] around what's selected would be code: so < > are
    /// written ‹ ›, with the cursor at ›
    fn text(s: &str, lang: Lang) -> Text {
        let mut sels = vec![];
        let mut plain = String::new();
        let mut anchor = None;
        for c in s.chars() {
            let here = at(plain.matches('\n').count(), plain.len() - plain.rfind('\n').map_or(0, |n| n + 1));
            match c {
                '|' => sels.push(Sel::caret(here)),
                '‹' => anchor = Some(here),
                '›' => sels.push(Sel { anchor: anchor.take().unwrap(), head: here }),
                c => plain.push(c),
            }
        }
        let mut t = Text::new(&plain, lang);
        if !sels.is_empty() {
            t.select(sels);
        }
        t
    }
    fn show(t: &Text) -> String {
        let mut lines: Vec<String> = t.lines.clone();
        for s in t.sels.iter().rev() {
            if s.is_empty() {
                lines[s.head.line].insert(s.head.col, '|');
            } else {
                lines[s.to().line].insert(s.to().col, '›');
                lines[s.from().line].insert(s.from().col, '‹');
            }
        }
        lines.join("\n")
    }
    fn after(s: &str, lang: Lang, f: impl FnOnce(&mut Text)) -> String {
        let mut t = text(s, lang);
        let whole = t.all();
        f(&mut t);
        let shown = show(&t);
        // everything can be undone, and done again
        let now = t.all();
        while t.undo() {}
        assert_eq!(t.all(), whole, "undone");
        while t.redo() {}
        assert_eq!(t.all(), now, "done again");
        shown
    }
    fn typing(s: &str, lang: Lang, keys: &str) -> String {
        after(s, lang, |t| {
            for c in keys.chars() {
                match c {
                    '\n' => t.new_line(),
                    '⌫' => t.delete(To::Left),
                    c => t.type_in(c.encode_utf8(&mut [0; 4])),
                }
            }
        })
    }

    #[test]
    fn typing_code() {
        assert_eq!(typing("|", Lang::Cpp, "int main() {\nreturn 0;"), "int main() {\n    return 0;|\n}");
        assert_eq!(typing("|", Lang::Cpp, "f(\"a\")"), "f(\"a\")|");
        assert_eq!(typing("|", Lang::Cpp, "(⌫"), "|");
        assert_eq!(typing("|x", Lang::Cpp, "("), "(|x");
        assert_eq!(typing("{\n    a;\n    |", Lang::C, "}"), "{\n    a;\n}|");
        assert_eq!(typing("a ‹b› c", Lang::Cpp, "("), "a (‹b›) c");
        assert_eq!(typing("|", Lang::Rust, "&'a"), "&'a|");
        assert_eq!(typing("        |", Lang::C, "⌫"), "    |");
        assert_eq!(typing("if (a)|", Lang::C, "\nb;\nc;"), "if (a)\n    b;\nc;|");
        assert_eq!(typing("switch (x) {\n|\n}", Lang::C, "case 1:\nf();\n"), "switch (x) {\n    case 1:\n        f();\n        |\n}");
        assert_eq!(typing("/// one|", Lang::Rust, "\ntwo"), "/// one\n/// two|");
        assert_eq!(typing("- a|", Lang::Markdown, "\nb\n\n"), "- a\n- b\n-\n|");
        assert_eq!(typing("    a|b", Lang::C, "\n"), "    a\n    |b");
    }

    #[test]
    fn several_cursors() {
        assert_eq!(typing("a|\nb|", Lang::C, "xy"), "axy|\nbxy|");
        assert_eq!(after("fo|o foo foo", Lang::C, |t| for _ in 0..3 { t.select_next() }), "‹foo› ‹foo› ‹foo›");
        assert_eq!(after("‹foo› ‹foo›", Lang::C, |t| t.type_in("x")), "x| x|");
        assert_eq!(after("ab|\ncd\nef", Lang::C, |t| { t.add_cursor(true); t.add_cursor(true) }), "ab|\ncd|\nef|");
        assert_eq!(after("a|a\naa|", Lang::C, |t| t.go_to(To::Left, false)), "|aa\na|a");
        assert_eq!(after("a|b|", Lang::C, |t| t.delete(To::LineStart)), "|");
    }

    #[test]
    fn moving() {
        let go = |s: &str, to| after(s, Lang::C, |t| t.go_to(to, false));
        assert_eq!(go("foo_bar = b|az", To::WordLeft), "foo_bar = |baz");
        assert_eq!(go("foo_bar |= baz", To::WordLeft), "|foo_bar = baz");
        assert_eq!(go("|foo_bar = baz", To::WordRight), "foo_bar| = baz");
        assert_eq!(go("    a|", To::LineStart), "    |a");
        assert_eq!(go("    |a", To::LineStart), "|    a");
        assert_eq!(go("e\u{301}|x", To::Left), "|e\u{301}x");
        assert_eq!(after("abc|\n\nabc", Lang::C, |t| { t.go_to(To::Down, false); t.go_to(To::Down, false) }), "abc\n\nabc|", "it remembers the column");
        assert_eq!(after("\tx|\n12345678", Lang::C, |t| t.go_to(To::Down, false)), "\tx\n12345|678");
        assert_eq!(after("a|b\ncd", Lang::C, |t| t.go_to(To::Down, true)), "a‹b\nc›d");
        assert_eq!(go("f|(a, (b))", To::Bracket), "f(a, (b)|)");
        assert_eq!(go("f|(\")\", 1)", To::Bracket), "f(\")\", 1|)", "not the one in the string");
    }

    #[test]
    fn whole_lines() {
        assert_eq!(after("a\nb|\nc", Lang::C, |t| t.move_lines(false)), "b|\na\nc");
        assert_eq!(after("a|\nb\nc", Lang::C, |t| t.move_lines(true)), "b\na|\nc");
        assert_eq!(after("a|\nb", Lang::C, |t| t.copy_lines(true)), "a\na|\nb");
        assert_eq!(after("a|\nb", Lang::C, |t| t.copy_lines(false)), "a|\na\nb");
        assert_eq!(after("a\nb|\nc", Lang::C, Text::delete_lines), "a\n|c");
        assert_eq!(after("a\nb|", Lang::C, Text::delete_lines), "a|");
        assert_eq!(after("‹  a\n    b›", Lang::C, Text::toggle_comment), "‹  // a\n  //   b›");
        assert_eq!(after("  // a|\n", Lang::C, Text::toggle_comment), "  a|\n");
        assert_eq!(after("‹a\nb›", Lang::C, Text::indent_more), "‹    a\n    b›");
        assert_eq!(after("      a|", Lang::C, Text::indent_less), "  a|");
        assert_eq!(after("  |a", Lang::C, Text::tab), "    |a");
        assert_eq!(after("‹int f() {\nif (a) {\nb;\n}\n}›", Lang::C, |t| t.indent_lines(0..5)), "‹int f() {\n    if (a) {\n        b;\n    }\n}›");
    }

    #[test]
    fn undo() {
        let mut t = text("|", Lang::Text);
        for c in ["a", "b", " ", "c", "d"] {
            t.type_in(c);
        }
        t.save();
        t.undo();
        assert_eq!((t.all().as_str(), t.is_saved()), ("ab ", false));
        t.undo();
        assert_eq!(t.all(), "ab");
        t.redo();
        t.redo();
        assert_eq!((t.all().as_str(), t.is_saved()), ("ab cd", true));
        let steps = t.steps();
        t.type_in(" ");
        t.new_line();
        t.type_in("e");
        t.join_since(steps);
        t.undo();
        assert_eq!(t.all(), "ab cd");
        t.redo();
        assert_eq!(t.all(), "ab cd\ne");
    }

    #[test]
    fn replacing_it_all_changes_only_what_is_different() {
        let mut t = text("a\nb\nc|\nd", Lang::C);
        t.replace_all("a\nx\ny\nc\nd");
        assert_eq!(show(&t), "a\nx\ny\nc|\nd");
        assert_eq!(t.take_changes(), [Edit::new(at(1, 0), at(2, 0), "x\ny\n")]);
        for new in ["", "a", "a\nb", "z\nb", "b\nz\n", "\n", "a\na\na", "a\na"] {
            t.replace_all(new);
            assert_eq!(t.all(), new);
        }
    }

    #[test]
    fn finding() {
        let mut t = text("|Foo foo food\nfoo(1)", Lang::C);
        let f = |what: &str, case, word, regexp| Find { what: what.into(), case, word, regexp };
        let count = |t: &Text, f: Find| t.find_all(&f).len();
        assert_eq!([count(&t, f("foo", false, false, false)), count(&t, f("foo", true, false, false)), count(&t, f("foo", true, true, false)), count(&t, f("o+", true, false, true)), count(&t, f("(", true, false, false)), count(&t, f("(", true, false, true))], [4, 3, 2, 4, 1, 0]);
        assert_eq!(t.find_next(&f("foo", true, false, false), at(1, 1)), Some((at(0, 4), at(0, 7))), "round again");
        assert_eq!(t.find_all(&f("food\nfoo", true, false, false)), [(at(0, 8), at(1, 3))]);
        assert_eq!(t.replace_found(&f("(\\w+)\\((\\d)\\)", true, false, true), "$2:${1}"), 1);
        assert_eq!(t.line(1), "1:foo");
        assert_eq!(t.replace_found(&f("foo", false, false, false), "ab"), 4);
        assert_eq!(t.all(), "ab ab abd\n1:ab");
    }

    #[test]
    fn folding() {
        let t = text("int f() {\n  a;\n  b;\n}\nint g() { }\n", Lang::C);
        assert_eq!((t.fold(0), t.fold(1), t.fold(4)), (Some(2), None, None));
        let t = text("# A\ntext\n## B\nmore\n# C", Lang::Markdown);
        assert_eq!((t.fold(0), t.fold(2), t.fold(4)), (Some(3), Some(3), None));
    }

    #[test]
    fn units() {
        assert_eq!((utf16("a😀b", 5), from_utf16("a😀b", 3)), (3, 5));
        assert_eq!(column("\ta漢", 4), 7);
    }

    #[test]
    fn whatever_you_do_it_can_be_undone() {
        let mut seed = 5u32;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        for lang in [Lang::C, Lang::Rust, Lang::Markdown, Lang::Python, Lang::Make] {
            let first = "int f(a) {\n    if (é) {\n\tx = \"漢 {\";\n    }\n}\n\n// end";
            let mut t = Text::new(first, lang);
            for _ in 0..4000 {
                match random(24) {
                    0..=5 => t.type_in(["(", "}", "a", " ", "\"", "{", "é", "*", ":", "'"][random(10)]),
                    6 => t.new_line(),
                    7 => t.delete([To::Left, To::Right, To::WordLeft, To::WordRight, To::LineStart, To::LineEnd][random(6)]),
                    8..=12 => t.go_to([To::Left, To::Right, To::WordLeft, To::WordRight, To::Up, To::Down, To::LineStart, To::LineEnd, To::Bracket, To::Lines(3), To::Lines(-9)][random(11)], random(3) == 0),
                    13 => t.add_cursor(random(2) == 0),
                    14 => t.move_lines(random(2) == 0),
                    15 => t.copy_lines(random(2) == 0),
                    16 => t.toggle_comment(),
                    17 => if random(2) == 0 { t.indent_more() } else { t.indent_less() },
                    18 => drop(t.undo()),
                    19 => drop(t.redo()),
                    20 => t.tab(),
                    21 => t.select_next(),
                    22 => t.go(at(random(20), random(30))),
                    _ => if random(4) == 0 { t.delete_lines() } else { t.cut() },
                }
                if t.count() > 60 {
                    t.replace_all(first);
                }
                assert!(t.main < t.sels.len());
                for s in &t.sels {
                    assert!(t.clamp(s.head) == s.head && t.clamp(s.anchor) == s.anchor, "{:?}", t.sels);
                }
            }
            t.insert(&["end".into()], Step::Alone);
            let now = t.all();
            while t.undo() {}
            assert_eq!(t.all(), first);
            while t.redo() {}
            assert_eq!(t.all(), now);
        }
    }
}
