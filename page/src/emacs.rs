//! Emacs keys, with those of the vault's init.el. Like vim.rs it works on a
//! `Text` and asks its editor for the rest.

use crate::text::{Edit, Pos, Sel, Step, Text, To, at};
use crate::vim::{Ask, Place};

#[derive(Default)]
pub struct Emacs {
    /// `C-x` so far
    prefix: String,
    /// C-u
    arg: Option<usize>,
    digits: bool,
    /// C-Space: moving selects
    marking: bool,
    marks: Vec<Pos>,
    kills: Vec<String>,
    /// Which of them C-y put in last, and where
    yanked: Option<(usize, Pos, Pos)>,
    /// One C-k after the other adds to the same kill
    killing: bool,
    middle: u8,
    asks: Vec<Ask>,
    /// How many lines you see
    pub page: usize,
}

const RUN: [(&str, &str); 24] = [
    ("C-x C-s", "file.save"),
    ("C-x C-f", "file.quickOpen"),
    ("C-x k", "file.close"),
    ("C-x C-c", "file.close"),
    ("C-x b", "file.quickOpen"),
    ("C-x o", "view.focusside"),
    ("C-x 3", "view.split"),
    ("C-x 1", "view.unsplit"),
    ("M-.", "edit.definition"),
    ("M-?", "edit.references"),
    ("C-c m", "build.build"),
    ("C-c c", "build.build"),
    ("C-c r", "build.run"),
    ("C-c t", "test.all"),
    ("C-c o", "edit.otherFile"),
    ("C-c f", "edit.format"),
    ("C-x `", "build.nextProblem"),
    ("M-g n", "build.nextProblem"),
    ("M-g M-n", "build.nextProblem"),
    ("C-s", "edit.find"),
    ("C-r", "edit.find"),
    ("M-%", "edit.replace"),
    ("M-g g", "edit.gotoLine"),
    ("M-g M-g", "edit.gotoLine"),
];

impl Emacs {
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }
    /// For the status line
    pub fn waiting(&self) -> &str {
        &self.prefix
    }
    pub fn clicked(&mut self) {
        self.marking = false;
        self.prefix.clear();
        self.arg = None;
    }

    /// `C-x`, `M-f`, `C-M-\`, `<Esc>`. False: it's for typing, or the editor's
    pub fn key(&mut self, key: &str, t: &mut Text) -> bool {
        let whole = if self.prefix.is_empty() { key.to_string() } else { format!("{} {key}", self.prefix) };
        self.prefix.clear();
        if ["C-x", "C-c", "M-g", "<Esc>"].contains(&whole.as_str()) {
            self.prefix = whole;
            return true;
        }
        // Escape, then the key, is Alt with it
        if let Some(k) = whole.strip_prefix("<Esc> ") {
            return k != "<Esc>" && self.key(&format!("M-{k}"), t);
        }
        if whole == "C-u" {
            self.arg = Some(self.arg.map_or(4, |n| n * 4));
            return true;
        }
        if let (Some(n), Some(d)) = (self.arg, whole.parse::<usize>().ok().filter(|d| *d < 10)) {
            // the first digit replaces the 4
            self.arg = Some(if self.digits { (n * 10 + d).min(10_000) } else { d });
            self.digits = true;
            return true;
        }
        self.digits = false;
        let times = self.arg.take().unwrap_or(1);
        let was_killing = std::mem::take(&mut self.killing);
        let yanked = self.yanked.take();
        if whole != "C-l" {
            self.middle = 0;
        }
        if let Some((_, what)) = RUN.iter().find(|r| r.0 == whole) {
            self.asks.push(Ask::Run(what));
            return true;
        }
        let to = match whole.as_str() {
            "C-f" | "<Right>" => Some(To::Right),
            "C-b" | "<Left>" => Some(To::Left),
            "C-n" | "<Down>" => Some(To::Down),
            "C-p" | "<Up>" => Some(To::Up),
            "C-a" | "<Home>" => Some(To::LineStart),
            "C-e" | "<End>" => Some(To::LineEnd),
            "M-f" | "C-<Right>" | "M-<Right>" => Some(To::WordRight),
            "M-b" | "C-<Left>" | "M-<Left>" => Some(To::WordLeft),
            "M-<" | "C-<Home>" => Some(To::Start),
            "M->" | "C-<End>" => Some(To::End),
            "C-v" | "<PageDown>" => Some(To::Lines(self.page.max(3) as isize - 2)),
            "M-v" | "<PageUp>" => Some(To::Lines(2 - self.page.max(3) as isize)),
            "C-M-f" | "C-M-n" | "C-M-b" | "C-M-p" => Some(To::Bracket),
            "M-m" => {
                let p = t.head();
                let l = t.line(p.line);
                let first = at(p.line, l.len() - l.trim_start().len());
                self.go(t, first);
                return true;
            }
            _ => None,
        };
        if let Some(to) = to {
            if matches!(to, To::Start | To::End) && !self.marking {
                self.marks.push(t.head());
            }
            for _ in 0..times {
                t.go_to(to, self.marking);
            }
            return true;
        }
        let p = t.head();
        match whole.as_str() {
            "C-Space" | "C-@" => {
                self.marks.push(p);
                self.marking = true;
                t.go(p);
                self.say("Mark set");
            }
            "C-g" | "<Esc> <Esc>" => {
                self.marking = false;
                t.go(p);
                self.asks.push(Ask::Look(None));
            }
            "C-x C-x" => {
                if let Some(m) = self.marks.last_mut() {
                    let to = std::mem::replace(m, p);
                    self.marking = true;
                    t.select(vec![Sel { anchor: p, head: to }]);
                }
            }
            "C-x h" => {
                self.marking = true;
                self.marks.push(t.end());
                t.select(vec![Sel { anchor: t.end(), head: at(0, 0) }]);
            }
            "M-h" => {
                let blank = |n: usize| t.line(n).trim().is_empty();
                let from = (0..p.line).rev().find(|n| blank(*n)).map_or(0, |n| n + 1);
                let to = (p.line..t.count()).find(|n| *n > p.line && blank(*n)).map_or(t.end(), |n| at(n, 0));
                self.marking = true;
                t.select(vec![Sel { anchor: to, head: at(from, 0) }]);
            }
            "M-{" | "M-}" => {
                let blank = |n: &usize| t.line(*n).trim().is_empty();
                let to = if whole == "M-}" { (p.line + 1..t.count()).find(blank).map_or(t.end(), |n| at(n, 0)) } else { at((0..p.line).rev().find(blank).unwrap_or(0), 0) };
                self.go(t, to);
            }
            "C-w" | "M-w" => {
                let s = t.sels[t.main];
                let s = if s.is_empty() { self.marks.last().map_or(s, |m| Sel { anchor: t.clamp(*m), head: p }) } else { s };
                self.kill(t.between(s.from(), s.to()), false, false);
                self.marking = false;
                if whole == "C-w" {
                    t.edit(vec![Edit::new(s.from(), s.to(), "")], None, Step::Alone);
                    t.go(s.from());
                } else {
                    t.go(p);
                }
            }
            "C-k" | "M-d" | "M-<Del>" | "C-<Del>" | "M-<BS>" | "C-<BS>" => {
                let mut to = p;
                for _ in 0..times {
                    to = match whole.as_str() {
                        "C-k" => {
                            let end = at(to.line, t.line(to.line).len());
                            // blanks after the cursor don't count: the line end goes too
                            if t.line(to.line)[to.col..].trim().is_empty() { t.right(end) } else { end }
                        }
                        "M-<BS>" | "C-<BS>" => t.target(to, To::WordLeft, 0),
                        _ => t.target(to, To::WordRight, 0),
                    };
                }
                let (from, end) = (p.min(to), p.max(to));
                self.kill(t.between(from, end), was_killing, to < p);
                self.killing = true;
                t.edit(vec![Edit::new(from, end, "")], None, Step::Alone);
                t.go(from);
            }
            "C-y" => {
                self.marks.push(p);
                self.marking = false;
                // the clipboard may be newer than our own: the editor knows
                self.asks.push(Ask::Paste(false));
            }
            "M-y" => {
                let Some((n, from, to)) = yanked.filter(|_| !self.kills.is_empty()) else { return true };
                let n = if n == 0 { self.kills.len() - 1 } else { n - 1 };
                let e = Edit::new(from, to, self.kills[n].clone());
                let end = Edit::new(from, from, self.kills[n].clone()).moves(from, true);
                t.edit(vec![e], None, Step::Alone);
                t.go(end);
                self.yanked = Some((n, from, end));
            }
            "C-d" | "<Del>" => {
                for _ in 0..times {
                    t.delete(To::Right);
                }
                self.marking = false;
            }
            "C-h" | "<BS>" => {
                for _ in 0..times {
                    t.delete(To::Left);
                }
                self.marking = false;
            }
            "C-/" | "C-_" | "C-x u" | "C-z" => {
                for _ in 0..times {
                    if !t.undo() {
                        self.say("No further undo information");
                        break;
                    }
                }
                self.marking = false;
            }
            "C-?" | "C-M-_" | "M-_" => {
                t.redo();
            }
            "C-o" => {
                t.edit(vec![Edit::new(p, p, "\n")], None, Step::Alone);
                t.go(p);
            }
            "C-j" | "C-m" => t.new_line(),
            "C-t" => {
                // the two letters around the cursor change places
                let mid = if p.col == t.line(p.line).len() { t.left(p) } else { p };
                let (a, b) = (t.left(mid), t.right(mid));
                if a.line == b.line && a < mid && mid < b {
                    let new = t.between(mid, b) + &t.between(a, mid);
                    t.edit(vec![Edit::new(a, b, new)], None, Step::Alone);
                    t.go(b);
                }
            }
            "M-t" => {
                let end = t.target(p, To::WordRight, 0);
                let mid = t.target(end, To::WordLeft, 0);
                let start = t.target(mid, To::WordLeft, 0);
                let first_end = t.target(start, To::WordRight, 0);
                if start < first_end && first_end <= mid && mid < end {
                    let new = t.between(mid, end) + &t.between(first_end, mid) + &t.between(start, first_end);
                    t.edit(vec![Edit::new(start, end, new)], None, Step::Alone);
                    t.go(end);
                }
            }
            "M-u" | "M-l" | "M-c" => {
                let end = t.target(p, To::WordRight, 0);
                let old = t.between(p, end);
                let new = match whole.as_str() {
                    "M-u" => old.to_uppercase(),
                    "M-l" => old.to_lowercase(),
                    _ => {
                        let mut first = true;
                        old.chars().flat_map(|c| if c.is_alphabetic() && std::mem::take(&mut first) { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }).collect()
                    }
                };
                let e = Edit::new(p, end, new);
                let to = Edit::new(p, p, e.text.clone()).moves(p, true);
                t.edit(vec![e], None, Step::Alone);
                t.go(to);
            }
            "M-;" => t.toggle_comment(),
            "M-^" if p.line > 0 => {
                let l = t.line(p.line);
                let start = l.len() - l.trim_start().len();
                let above = at(p.line - 1, t.line(p.line - 1).trim_end().len());
                let space = if above.col == 0 || start == l.len() || l[start..].starts_with(')') { "" } else { " " };
                t.edit(vec![Edit::new(above, at(p.line, start), space)], None, Step::Alone);
                t.go(above);
            }
            "M-\\" | "M-Space" => {
                let l = t.line(p.line);
                let from = l[..p.col].trim_end().len();
                let to = l.len() - l[p.col..].trim_start().len();
                let text = if whole == "M-Space" { " " } else { "" };
                t.edit(vec![Edit::new(at(p.line, from), at(p.line, to), text)], None, Step::Alone);
                t.go(at(p.line, from + text.len()));
            }
            "C-M-\\" => {
                let s = t.sels[t.main];
                t.indent_lines(s.from().line..s.to().line + 1);
            }
            "C-l" => {
                self.asks.push(Ask::Put([Place::Middle, Place::Top, Place::Bottom][usize::from(self.middle % 3)]));
                self.middle += 1;
            }
            "M-x" => self.asks.push(Ask::Run("app.palette")),
            "C-x C-u" | "C-x C-l" => {
                let s = t.sels[t.main];
                let old = t.between(s.from(), s.to());
                t.edit(vec![Edit::new(s.from(), s.to(), if whole == "C-x C-u" { old.to_uppercase() } else { old.to_lowercase() })], None, Step::Alone);
            }
            k if k.contains(' ') && k != "<Space>" => self.say(&format!("{k} does nothing here")),
            _ => {
                if key.chars().count() == 1 || key == "<Space>" || key == "<CR>" {
                    self.marking = false;
                }
                return false;
            }
        }
        true
    }

    fn go(&mut self, t: &mut Text, to: Pos) {
        let s = t.sels[t.main];
        t.select(vec![Sel { anchor: if self.marking { s.anchor } else { to }, head: to }]);
    }
    fn say(&mut self, what: &str) {
        self.asks.push(Ask::Say(what.into()));
    }
    fn kill(&mut self, text: String, more: bool, before: bool) {
        match self.kills.last_mut().filter(|_| more) {
            Some(last) if before => last.insert_str(0, &text),
            Some(last) => last.push_str(&text),
            None => self.kills.push(text),
        }
        if self.kills.len() > 60 {
            self.kills.remove(0);
        }
        if let Some(k) = self.kills.last() {
            self.asks.push(Ask::Copy(k.clone()));
        }
    }
    /// C-y, now that we know what the clipboard has: nothing if it can't be read
    pub fn put_text(&mut self, clipboard: Option<&str>, t: &mut Text) {
        if let Some(c) = clipboard.filter(|c| !c.is_empty() && self.kills.last().is_none_or(|k| k != c)) {
            self.kills.push(c.into());
        }
        let Some(text) = self.kills.last().cloned() else { return };
        let from = t.sels[t.main].from();
        t.insert(&[text], Step::Alone);
        self.yanked = Some((self.kills.len() - 1, from, t.head()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::Lang;

    fn em(s: &str, keys: &str) -> String {
        let n = s.find('|').unwrap();
        let mut t = Text::new(&s.replacen('|', "", 1), Lang::Cpp);
        t.go(at(s[..n].matches('\n').count(), n - s[..n].rfind('\n').map_or(0, |i| i + 1)));
        let mut e = Emacs { page: 10, ..Emacs::default() };
        for k in keys.split(' ') {
            if !e.key(k, &mut t) {
                t.type_in(k);
            }
            for a in e.take_asks() {
                if let Ask::Paste(_) = a {
                    e.put_text(None, &mut t);
                }
            }
        }
        let p = t.head();
        let mut lines: Vec<String> = t.all().split('\n').map(Into::into).collect();
        lines[p.line].insert(p.col, '|');
        lines.join("\n")
    }

    #[test]
    fn keys() {
        for (s, k, want) in [
            ("|ab cd", "C-f C-f C-d", "ab|cd"),
            ("|ab cd", "M-f x", "abx| cd"),
            ("|ab cd\nef", "C-k C-k C-y", "ab cd\n|ef"),
            ("|ab cd\nef", "C-k C-n C-e C-y", "\nefab cd|"),
            ("|ab cd ef", "M-d M-d C-e C-y", " efab cd|"),
            ("|ab cd ef", "M-d C-f M-d C-y M-y", " ab| ef"),
            ("|ab cd", "C-Space M-f C-w C-e C-y", " cdab|"),
            ("|ab cd", "C-Space M-f M-w C-e C-y", "ab cdab|"),
            ("a|b", "C-t", "ba|"),
            ("|ab cd", "M-u M-c", "AB Cd|"),
            ("a\n  |b", "M-^", "a| b"),
            ("a  |  b", "M-\\", "a|b"),
            ("|abcdef", "C-u C-f", "abcd|ef"),
            ("|abcdef", "C-u 3 C-f", "abc|def"),
            ("a|b", "C-o", "a|\nb"),
            ("|ab", "x C-/", "|ab"),
            ("|one two", "M-f M-t", "two one|"),
            ("|ab cd", "<Esc> f", "ab| cd"),
        ] {
            assert_eq!(em(s, k), want, "{s:?} {k}");
        }
    }

    #[test]
    fn the_app() {
        let (mut e, mut t) = (Emacs::default(), Text::new("a", Lang::C));
        for k in ["C-x", "C-s", "C-c", "m", "M-.", "C-x", "q"] {
            assert!(e.key(k, &mut t));
        }
        assert_eq!(e.take_asks(), [Ask::Run("file.save"), Ask::Run("build.build"), Ask::Run("edit.definition"), Ask::Say("C-x q does nothing here".into())]);
        assert!(!e.key("q", &mut t));
        assert_eq!(t.all(), "a");
    }
}
