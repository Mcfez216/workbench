//! Vim keys: normal, insert, replace and the visual modes, operators with
//! their motions and text objects, registers, macros, marks, `.` and `:`.
//! It works on a `Text`, and asks its editor for the rest.

use std::collections::HashMap;

use crate::text::{Edit, Find, Pos, Sel, Step, Text, To, at};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
    Visual,
    Lines,
    Block,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Replace => "REPLACE",
            Mode::Visual => "VISUAL",
            Mode::Lines => "VISUAL LINE",
            Mode::Block => "VISUAL BLOCK",
        }
    }
    fn visual(self) -> bool {
        matches!(self, Mode::Visual | Mode::Lines | Mode::Block)
    }
}

/// What the editor has to do
#[derive(Clone, PartialEq, Debug)]
pub enum Ask {
    /// The current line goes there: top, middle or bottom
    Put(Place),
    /// So many lines, the cursor stays if it can
    Scroll(isize),
    /// za, zo, zc; zR and zM are all of them
    Fold(char),
    /// An app command: `:w` is file.save
    Run(&'static str),
    Say(String),
    Copy(String),
    /// The clipboard goes in here: before the cursor?
    Paste(bool),
    /// These are to be marked, or none
    Look(Option<Find>),
    Wrap(bool),
    Numbers(bool),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Register {
    text: String,
    lines: bool,
    block: bool,
}

/// How far an operator reaches
#[derive(Clone, Copy, PartialEq, Debug)]
enum Reach {
    /// Up to there
    Short,
    /// And with it
    Long,
    Lines,
}

pub struct Vim {
    pub mode: Mode,
    /// Keys so far of a command that isn't finished
    pub keys: Vec<String>,
    /// `:`, `/` or `?` and what's typed after it
    pub line: Option<String>,
    past: Vec<String>,
    past_at: usize,
    /// Where visual mode began
    anchor: Pos,
    /// $ in block mode
    to_ends: bool,
    registers: HashMap<char, Register>,
    marks: HashMap<char, Pos>,
    jumps: Vec<Pos>,
    find: Option<(char, bool, bool)>,
    search: Option<(Find, bool)>,
    /// The keys of the last change, for `.`
    last: Vec<String>,
    /// Those of the one that's being made
    doing: Vec<String>,
    /// Keys nobody types: `.` or a macro
    playing: u32,
    recording: Option<(char, Vec<String>)>,
    last_macro: char,
    last_visual: Option<(Mode, Pos, Pos)>,
    /// Insert mode does what you typed so often
    times: usize,
    steps: usize,
    /// Rows of the block that get what's typed
    asks: Vec<Ask>,
    /// The first and last line you see
    pub seen: (usize, usize),
    pub maps: Vec<(&'static str, &'static str)>,
    /// `:` commands of the app: name, how much of it is enough, what it runs
    pub commands: Vec<(&'static str, usize, &'static str)>,
}

impl Default for Vim {
    fn default() -> Self {
        Vim {
            mode: Mode::Normal,
            keys: vec![],
            line: None,
            past: vec![],
            past_at: 0,
            anchor: Pos::default(),
            to_ends: false,
            registers: HashMap::new(),
            marks: HashMap::new(),
            jumps: vec![],
            find: None,
            search: None,
            last: vec![],
            doing: vec![],
            playing: 0,
            recording: None,
            last_macro: '@',
            last_visual: None,
            times: 1,
            steps: 0,
            asks: vec![],
            seen: (0, 20),
            maps: vec![],
            commands: vec![],
        }
    }
}

/// `dw<Esc>` as single keys
pub fn keys(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let special = rest.strip_prefix('<').and_then(|r| r.find('>')).filter(|n| *n > 1 && rest[1..=*n].chars().all(|c| c.is_ascii_graphic()));
        let n = special.map_or(c.len_utf8(), |n| n + 2);
        out.push(rest[..n].to_string());
        rest = &rest[n..];
    }
    out
}

fn big(c: char) -> u8 {
    u8::from(!c.is_whitespace())
}
fn small(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// The text one character at a time, over the ends of lines
struct Walk<'a>(&'a Text, Pos);
impl Walk<'_> {
    fn char(&self) -> char {
        self.0.line(self.1.line)[self.1.col..].chars().next().unwrap_or('\n')
    }
    fn next(&mut self) -> bool {
        let was = self.1;
        self.1 = self.0.right(was);
        self.1 != was
    }
    fn back(&mut self) -> bool {
        let was = self.1;
        self.1 = self.0.left(was);
        self.1 != was
    }
    fn on_empty(&self) -> bool {
        self.0.line(self.1.line).is_empty()
    }
}

fn word_forward(t: &Text, p: Pos, kind: fn(char) -> u8) -> Pos {
    let mut w = Walk(t, p);
    let k = kind(w.char());
    while k != 0 && kind(w.char()) == k && w.char() != '\n' && w.next() {}
    while kind(w.char()) == 0 {
        if !w.next() || w.on_empty() {
            break;
        }
    }
    w.1
}
fn word_back(t: &Text, p: Pos, kind: fn(char) -> u8) -> Pos {
    let mut w = Walk(t, p);
    if !w.back() {
        return p;
    }
    while kind(w.char()) == 0 && !w.on_empty() && w.back() {}
    let k = kind(w.char());
    loop {
        let here = w.1;
        if here.col == 0 || !w.back() || kind(w.char()) != k {
            return here;
        }
    }
}
fn word_end(t: &Text, p: Pos, kind: fn(char) -> u8) -> Pos {
    let mut w = Walk(t, p);
    w.next();
    while kind(w.char()) == 0 && w.next() {}
    let k = kind(w.char());
    loop {
        let here = w.1;
        if !w.next() || kind(w.char()) != k || w.1.line != here.line {
            return here;
        }
    }
}
fn end_back(t: &Text, p: Pos, kind: fn(char) -> u8) -> Pos {
    let mut w = Walk(t, p);
    let k = kind(w.char());
    while kind(w.char()) == k && k != 0 && w.back() {}
    while kind(w.char()) == 0 && w.back() {}
    w.1
}

impl Vim {
    pub fn with(commands: &[(&'static str, usize, &'static str)], maps: &[(&'static str, &'static str)]) -> Vim {
        Vim { commands: commands.to_vec(), maps: maps.to_vec(), ..Vim::default() }
    }
    /// `a`, `<Esc>`, `<C-d>`, `<Up>`. False: the editor's own keys may have it.
    pub fn key(&mut self, key: &str, t: &mut Text) -> bool {
        if let Some((_, list)) = &mut self.recording
            && self.playing == 0
        {
            list.push(key.into());
        }
        if self.line.is_some() {
            self.command_key(key, t);
            return true;
        }
        let used = match self.mode {
            Mode::Insert | Mode::Replace => self.insert_key(key, t),
            _ => {
                self.keys.push(key.into());
                self.command(t)
            }
        };
        self.settle(t);
        used
    }
    pub fn play(&mut self, keys: &[String], t: &mut Text) {
        if self.playing > 20 {
            return;
        }
        self.playing += 1;
        for k in keys {
            if !self.key(k, t) && matches!(self.mode, Mode::Insert | Mode::Replace) {
                match k.as_str() {
                    "<CR>" => t.new_line(),
                    "<BS>" => t.delete(To::Left),
                    "<Tab>" => t.tab(),
                    "<Space>" => t.type_in(" "),
                    "<Left>" => t.go_to(To::Left, false),
                    "<Right>" => t.go_to(To::Right, false),
                    "<Up>" => t.go_to(To::Up, false),
                    "<Down>" => t.go_to(To::Down, false),
                    k if k.chars().count() == 1 => t.type_in(k),
                    _ => {}
                }
            }
        }
        self.playing -= 1;
    }
    /// You picked something from the list in place of what you'd typed: `.`
    /// types it too
    pub fn instead(&mut self, typed: &str, new: &str) {
        if self.playing == 0 {
            self.doing.extend(typed.chars().map(|_| "<BS>".to_string()));
            self.doing.extend(new.chars().map(|c| match c {
                ' ' => "<Space>".into(),
                '\n' => "<CR>".into(),
                '\t' => "<Tab>".into(),
                c => c.to_string(),
            }));
        }
    }
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }
    /// The mouse put the cursor somewhere, or selected something
    pub fn clicked(&mut self, t: &mut Text) {
        self.keys.clear();
        if matches!(self.mode, Mode::Insert | Mode::Replace) {
            return;
        }
        let s = t.sels[t.main];
        if s.is_empty() {
            self.mode = Mode::Normal;
        } else {
            self.mode = Mode::Visual;
            self.anchor = if s.anchor <= s.head { s.anchor } else { t.left(s.anchor) };
            let head = if s.anchor <= s.head { t.left(s.head) } else { s.head };
            t.go(head);
        }
        self.settle(t);
    }
    /// Text that's to be put in, from the clipboard
    pub fn put_text(&mut self, text: &str, before: bool, t: &mut Text) {
        let lines = text.ends_with('\n');
        self.put(t, &Register { text: text.strip_suffix('\n').unwrap_or(text).into(), lines, block: false }, before, 1);
        self.settle(t);
    }

    /// In normal mode the cursor is on a character, never after the last. The
    /// visual ones show from the first to the last.
    fn settle(&mut self, t: &mut Text) {
        let on = |t: &Text, p: Pos| if p.col > 0 && p.col >= t.line(p.line).len() { t.left(at(p.line, t.line(p.line).len())) } else { t.clamp(p) };
        match self.mode {
            Mode::Normal => {
                let sels: Vec<Sel> = t.sels.iter().map(|s| Sel::caret(on(t, s.head))).collect();
                if sels != t.sels {
                    t.keep_goal(sels);
                }
            }
            Mode::Visual | Mode::Lines | Mode::Block => self.anchor = t.clamp(self.anchor),
            _ => {}
        }
    }
    /// What the editor shows as selected; the cursor is where it is
    pub fn selection(&self, t: &Text) -> Vec<Sel> {
        let (a, h) = (self.anchor, t.head());
        match self.mode {
            Mode::Visual => vec![Sel { anchor: a.min(h), head: t.right(a.max(h)).min(at(a.max(h).line, usize::MAX)) }],
            Mode::Lines => vec![Sel { anchor: at(a.line.min(h.line), 0), head: at(a.line.max(h.line), t.line(a.line.max(h.line)).len()) }],
            Mode::Block => self.block(t),
            _ => vec![],
        }
    }
    fn block(&self, t: &Text) -> Vec<Sel> {
        let (a, h) = (self.anchor, t.head());
        let (x, y) = (t.column(a), t.column(h));
        let (left, right) = (x.min(y), x.max(y) + 1);
        (a.line.min(h.line)..=a.line.max(h.line))
            .map(|n| Sel { anchor: t.at_column(n, left), head: if self.to_ends { at(n, t.line(n).len()) } else { t.at_column(n, right) } })
            .collect()
    }

    fn set_mode(&mut self, mode: Mode, t: &mut Text) {
        if self.mode.visual() && !mode.visual() {
            self.last_visual = Some((self.mode, self.anchor, t.head()));
        }
        if !self.mode.visual() && mode.visual() {
            self.anchor = t.head();
            self.to_ends = false;
        }
        self.mode = mode;
    }

    // ---- insert mode

    fn start_insert(&mut self, mode: Mode, times: usize, steps: usize, t: &mut Text) {
        self.set_mode(mode, t);
        self.times = times;
        self.steps = steps;
        t.pause();
    }

    fn insert_key(&mut self, key: &str, t: &mut Text) -> bool {
        if self.playing == 0 {
            self.doing.push(key.into());
        }
        match key {
            "<Esc>" | "<C-[>" | "<C-c>" => {
                let typed: Vec<String> = self.doing.iter().rposition(|k| k == "\0").map_or(vec![], |n| self.doing[n + 1..].to_vec());
                let times = std::mem::replace(&mut self.times, 1);
                if times > 1 && self.playing == 0 {
                    let typed = &typed[..typed.len().saturating_sub(1)];
                    for _ in 1..times.min(1000) {
                        self.play(typed, t);
                    }
                }
                // an indent you didn't use goes
                let p = t.head();
                if t.line(p.line).trim().is_empty() && p.col == t.line(p.line).len() && p.col > 0 && t.sels.len() == 1 {
                    t.edit(vec![Edit::new(at(p.line, 0), p, "")], None, Step::Typing);
                }
                let sels = if t.sels.len() > 1 { vec![t.sels[0]] } else { t.sels.clone() };
                t.select(sels.iter().map(|s| Sel::caret(if s.head.col > 0 { t.left(s.head) } else { s.head })).collect());
                t.join_since(self.steps);
                self.mode = Mode::Normal;
                if self.playing == 0 {
                    self.last = std::mem::take(&mut self.doing);
                }
                self.marks.insert('^', t.head());
            }
            "<C-w>" => t.delete(To::WordLeft),
            "<C-u>" => t.delete(To::LineStart),
            "<C-h>" => t.delete(To::Left),
            "<C-t>" => t.indent_more(),
            "<C-d>" => t.indent_less(),
            "<C-j>" | "<C-m>" => t.new_line(),
            k if self.mode == Mode::Replace && k.chars().count() == 1 => {
                let p = t.head();
                let end = if p.col < t.line(p.line).len() { t.right(p) } else { p };
                t.edit(vec![Edit::new(p, end, k)], None, Step::Typing);
                t.go(at(p.line, p.col + k.len()));
            }
            _ => return false,
        }
        true
    }

    // ---- : / ?

    fn command_key(&mut self, key: &str, t: &mut Text) {
        let line = self.line.get_or_insert_default();
        match key {
            "<Esc>" | "<C-[>" | "<C-c>" => {
                self.line = None;
                self.keys.clear();
            }
            "<BS>" | "<C-h>" => {
                line.pop();
                if line.is_empty() {
                    self.line = None;
                }
            }
            "<C-u>" => line.truncate(1),
            "<C-w>" => {
                let n = line.trim_end().rfind(|c: char| !c.is_alphanumeric()).map_or(1, |n| n + 1);
                line.truncate(n.max(1));
            }
            "<Up>" | "<Down>" => {
                let kind = line.chars().next();
                let list: Vec<&String> = self.past.iter().filter(|p| p.chars().next() == kind).collect();
                let n = if key == "<Up>" { (self.past_at + 1).min(list.len()) } else { self.past_at.saturating_sub(1) };
                self.past_at = n;
                *line = if n == 0 { kind.into_iter().collect() } else { list[list.len() - n].clone() };
            }
            "<CR>" => {
                let line = self.line.take().unwrap_or_default();
                self.past_at = 0;
                self.past.retain(|p| *p != line);
                self.past.push(line.clone());
                if let Some(what) = line.strip_prefix(':') {
                    let visual = self.mode.visual();
                    if visual {
                        self.set_mode(Mode::Normal, t);
                    }
                    self.ex(what, t);
                    self.keys.clear();
                    self.settle(t);
                } else {
                    // the search is a motion: the command goes on with it
                    self.keys.pop();
                    self.keys.push(line);
                    self.command(t);
                    self.settle(t);
                }
            }
            k => match k {
                "<Space>" => line.push(' '),
                "<Tab>" => {}
                k if k.chars().count() == 1 => line.push_str(k),
                _ => {}
            },
        }
        if let Some(l) = &self.line
            && let Some(what) = l.strip_prefix(['/', '?'])
        {
            self.asks.push(Ask::Look(Some(search_for(what)).filter(|f| !f.what.is_empty())));
        }
    }

    // ---- commands

    /// The keys so far: is it a command already?
    fn command(&mut self, t: &mut Text) -> bool {
        let k: Vec<String> = self.keys.clone();
        if let Some(first) = k.first()
            && self.mode == Mode::Normal
        {
            let so_far: String = k.concat();
            if let Some((_, to)) = self.maps.iter().find(|m| m.0 == so_far) {
                let to = keys(to);
                self.keys.clear();
                self.play(&to, t);
                return true;
            }
            if first == "\\" && self.maps.iter().any(|m| m.0.starts_with(&so_far)) {
                return true;
            }
        }
        let steps = t.steps();
        match self.run(&k, t) {
            Run::More => return true,
            Run::Unknown => {
                self.keys.clear();
                // Ctrl+S and such are the editor's
                return !(k.len() == 1 && k[0].len() > 1 && k[0] != "<Esc>");
            }
            Run::Done => {}
            Run::Changed => {
                if !matches!(self.mode, Mode::Insert | Mode::Replace) {
                    t.join_since(steps);
                    if self.playing == 0 {
                        self.last = k.clone();
                    }
                } else if self.playing == 0 {
                    self.doing = k.clone();
                    self.doing.push("\0".into());
                }
            }
        }
        self.keys.clear();
        true
    }

    fn register(&self, name: char) -> Register {
        self.registers.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default()
    }
    fn keep(&mut self, name: Option<char>, r: Register, yank: bool) {
        match name {
            Some('_') => return,
            Some('+' | '*') => self.asks.push(Ask::Copy(if r.lines { r.text.clone() + "\n" } else { r.text.clone() })),
            Some(c) if c.is_ascii_uppercase() => {
                let old = self.registers.entry(c.to_ascii_lowercase()).or_default();
                let lines = old.lines || r.lines;
                old.text = if old.text.is_empty() { r.text.clone() } else { format!("{}{}{}", old.text, if lines { "\n" } else { "" }, r.text) };
                old.lines = lines;
            }
            Some(c) => {
                self.registers.insert(c, r.clone());
            }
            None if yank => {
                self.registers.insert('0', r.clone());
            }
            None if !r.text.contains('\n') && !r.lines => {
                self.registers.insert('-', r.clone());
            }
            None => {
                for n in (1..9u8).rev() {
                    if let Some(old) = self.registers.get(&char::from(b'0' + n)).cloned() {
                        self.registers.insert(char::from(b'1' + n), old);
                    }
                }
                self.registers.insert('1', r.clone());
            }
        }
        self.registers.insert('"', r);
    }

    fn run(&mut self, all: &[String], t: &mut Text) -> Run {
        let mut n = 0;
        let mut register = None;
        let mut count: Option<usize> = None;
        // "a3 or 3"a
        loop {
            match all.get(n).map(String::as_str) {
                None => return Run::More,
                Some("\"") => {
                    let Some(name) = all.get(n + 1) else { return Run::More };
                    register = name.chars().next().filter(|_| name.chars().count() == 1);
                    n += 2;
                }
                Some(d) if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && (d != "0" || count.is_some()) => {
                    count = Some((count.unwrap_or(0) * 10 + usize::from(d.as_bytes()[0] - b'0')).min(100_000));
                    n += 1;
                }
                _ => break,
            }
        }
        let times = count.unwrap_or(1);
        let k = &all[n..];
        let first = k[0].as_str();
        let second = k.get(1).map(String::as_str);
        let visual = self.mode.visual();
        let p = t.head();
        let steps = t.steps();
        let line_end = |t: &Text, line: usize| at(line, t.line(line).len());

        if visual {
            match first {
                "<Esc>" | "<C-[>" | "<C-c>" => {
                    self.set_mode(Mode::Normal, t);
                    return Run::Done;
                }
                "v" | "V" | "<C-v>" | "<C-q>" => {
                    let to = match first { "v" => Mode::Visual, "V" => Mode::Lines, _ => Mode::Block };
                    let to = if to == self.mode { Mode::Normal } else { to };
                    self.set_mode(to, t);
                    return Run::Done;
                }
                "o" | "O" => {
                    let a = std::mem::replace(&mut self.anchor, p);
                    t.go(a);
                    return Run::Done;
                }
                "$" if self.mode == Mode::Block => self.to_ends = true,
                "i" | "a" if self.mode != Mode::Block => {
                    let Some(what) = second else { return Run::More };
                    if let Some((from, to, reach)) = object(t, p, first == "a", what, times) {
                        self.anchor = from;
                        if reach == Reach::Lines {
                            self.mode = Mode::Lines;
                        }
                        t.go(if reach == Reach::Short && to > from { t.left(to) } else { to });
                    }
                    return Run::Done;
                }
                "I" | "A" => {
                    let sels: Vec<Sel> = if self.mode == Mode::Block {
                        let long = |s: &Sel| self.to_ends || t.column(s.anchor) == t.column(self.block(t)[0].anchor).max(t.column(s.anchor));
                        self.block(t).iter().filter(|s| long(s) && (first == "I" && s.anchor.col < t.line(s.anchor.line).len() || first == "A" || s.anchor.col < t.line(s.anchor.line).len())).map(|s| Sel::caret(if first == "I" { s.anchor } else { s.head })).collect()
                    } else {
                        let s = self.selection(t)[0];
                        vec![Sel::caret(if first == "I" { s.from() } else { s.to() })]
                    };
                    self.start_insert(Mode::Insert, 1, steps, t);
                    t.select(sels);
                    return Run::Changed;
                }
                _ => {}
            }
            let two = if first == "g" { second.map(|s| format!("g{s}")) } else { None };
            if first == "g" && two.is_none() {
                return Run::More;
            }
            let op = match two.as_deref().unwrap_or(first) {
                "d" | "x" | "<Del>" | "X" | "D" => "d",
                "c" | "s" | "S" | "C" | "R" => "c",
                "y" | "Y" => "y",
                "<" => "<",
                ">" => ">",
                "=" => "=",
                "u" | "gu" => "gu",
                "U" | "gU" => "gU",
                "~" | "g~" => "g~",
                "gc" => "gc",
                "J" => "J",
                "gJ" => "gJ",
                "p" | "P" => "p",
                "r" => match second {
                    Some(_) => "r",
                    None => return Run::More,
                },
                ":" => {
                    let (a, b) = (self.anchor.line.min(p.line), self.anchor.line.max(p.line));
                    self.marks.insert('<', at(a, 0));
                    self.marks.insert('>', at(b, 0));
                    self.line = Some(":'<,'>".into());
                    return Run::Done;
                }
                _ => "",
            };
            if !op.is_empty() {
                let whole = matches!(first, "X" | "D" | "S" | "C" | "R" | "Y") && self.mode != Mode::Block;
                let mode = if whole { Mode::Lines } else { self.mode };
                let (a, b) = (self.anchor.min(p), self.anchor.max(p));
                let block = if mode == Mode::Block { self.block(t) } else { vec![] };
                self.set_mode(Mode::Normal, t);
                if op == "p" {
                    let r = self.register(register.unwrap_or('"'));
                    self.operate(t, "d", a, b, if mode == Mode::Lines { Reach::Lines } else { Reach::Long }, None, "", times, steps);
                    let end = t.head();
                    let before = mode != Mode::Lines && a.col < t.line(a.line).len() || mode == Mode::Lines && a.line < t.count() && end.line == a.line;
                    self.put(t, &r, before, times);
                    return Run::Changed;
                }
                if !block.is_empty() && !matches!(op, "<" | ">" | "=" | "J" | "gJ" | "gc") {
                    return self.operate_block(t, op, block, register, second.unwrap_or(""), steps);
                }
                return self.operate(t, op, a, b, if mode == Mode::Lines { Reach::Lines } else { Reach::Long }, register, second.unwrap_or(""), times, steps);
            }
        }

        // operators and what they work on
        let op_len = match (first, second) {
            ("d" | "c" | "y" | "<" | ">" | "=", _) if !visual => 1,
            ("g", Some("u" | "U" | "~" | "c")) if !visual => 2,
            _ => 0,
        };
        if op_len > 0 {
            let op = k[..op_len].concat();
            let mut m = op_len;
            let mut inner: Option<usize> = None;
            while let Some(d) = k.get(m).filter(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && (*d != "0" || inner.is_some())) {
                inner = Some((inner.unwrap_or(0) * 10 + usize::from(d.as_bytes()[0] - b'0')).min(100_000));
                m += 1;
            }
            let count = match (count, inner) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
            };
            let times = count.unwrap_or(1);
            let Some(what) = k.get(m) else { return Run::More };
            // dd, gcc, gUU
            if *what == k[op_len - 1] || op_len == 2 && *what == "g" && k.get(m + 1) == Some(&k[1]) {
                let last = (p.line + times - 1).min(t.count() - 1);
                return self.operate(t, &op, p, at(last, 0), Reach::Lines, register, "", 1, steps);
            }
            if op_len == 2 && what == "g" && k.len() == m + 1 {
                return Run::More;
            }
            if what == "i" || what == "a" {
                let Some(kind) = k.get(m + 1) else { return Run::More };
                return match object(t, p, what == "a", kind, times) {
                    Some((a, b, reach)) => self.operate(t, &op, a, b, reach, register, "", 1, steps),
                    None => Run::Unknown,
                };
            }
            // cw is ce
            let mut rest = k[m..].to_vec();
            if op == "c" && (rest[0] == "w" || rest[0] == "W") && Walk(t, p).char().is_alphanumeric() | !Walk(t, p).char().is_whitespace() {
                rest[0] = if rest[0] == "w" { "e" } else { "E" }.into();
                let kind = if rest[0] == "e" { small } else { big };
                // at the end of a word already: only that letter
                let next = Walk(t, t.right(p)).char();
                if times == 1 && (kind(next) != kind(Walk(t, p).char()) || t.right(p).line != p.line) {
                    return self.operate(t, "c", p, p, Reach::Long, register, "", 1, steps);
                }
            }
            return match self.motion(t, &rest, count, true) {
                Go::More => Run::More,
                Go::No => Run::Unknown,
                Go::To(to, reach) => {
                    let (a, mut b) = (p.min(to), p.max(to));
                    let mut reach = reach;
                    // dw on the last word of a line stays on it
                    if reach == Reach::Short && b.line > a.line && (rest[0] == "w" || rest[0] == "W") {
                        let up = b.line - 1;
                        if t.line(b.line)[..b.col].trim().is_empty() {
                            b = line_end(t, up);
                        }
                    }
                    if reach == Reach::Short && b.col == 0 && b.line > a.line && ["}", "{", ")", "("].contains(&rest[0].as_str()) {
                        b = line_end(t, b.line - 1);
                        if t.line(a.line)[..a.col].trim().is_empty() && op != "c" {
                            reach = Reach::Lines;
                        }
                    }
                    self.operate(t, &op, a, b, reach, register, "", 1, steps)
                }
            };
        }

        // moving
        match self.motion(t, k, count, false) {
            Go::More => return Run::More,
            Go::To(to, _) => {
                let vertical = matches!(first, "j" | "k" | "<Up>" | "<Down>" | "<C-n>" | "<C-p>");
                if self.mode == Mode::Block && !vertical && first != "$" {
                    self.to_ends = false;
                }
                if matches!(first, "G" | "%" | "n" | "N" | "*" | "#" | "'" | "`" | "{" | "}" | "(" | ")" | "H" | "L" | "M") || first.starts_with(['/', '?']) && first.len() > 1 || first == "g" && second == Some("g") {
                    self.jumps.push(p);
                    self.marks.insert('\'', p);
                    self.marks.insert('`', p);
                }
                if vertical {
                    t.keep_goal(vec![Sel::caret(to)]);
                } else {
                    t.go(to);
                }
                return Run::Done;
            }
            Go::No => {}
        }

        let insert = |me: &mut Vim, t: &mut Text, to: Pos| {
            t.go(to);
            me.start_insert(Mode::Insert, times, steps, t);
            Run::Changed
        };
        match first {
            "<Esc>" | "<C-[>" | "<C-c>" => {
                t.go(p);
                Run::Done
            }
            "i" | "<Insert>" => insert(self, t, p),
            "a" => {
                let to = if p.col < t.line(p.line).len() { t.right(p) } else { p };
                insert(self, t, to)
            }
            "I" => {
                let l = t.line(p.line);
                let to = at(p.line, l.len() - l.trim_start().len());
                insert(self, t, to)
            }
            "A" => {
                let to = line_end(t, p.line);
                insert(self, t, to)
            }
            "o" => {
                t.go(line_end(t, p.line));
                t.new_line();
                self.start_insert(Mode::Insert, times, steps, t);
                Run::Changed
            }
            "O" => {
                let wide = if p.line == 0 { t.indent_of(0) } else { t.indent_of(p.line).max(if t.line(p.line).trim().is_empty() { t.wanted(p.line) } else { 0 }) };
                let indent = t.spaces(wide);
                let to = at(p.line, indent.len());
                t.edit(vec![Edit::new(at(p.line, 0), at(p.line, 0), indent + "\n")], None, Step::Alone);
                insert(self, t, to)
            }
            "R" => {
                self.start_insert(Mode::Replace, times, steps, t);
                Run::Changed
            }
            "v" | "V" | "<C-v>" | "<C-q>" => {
                self.set_mode(match first { "v" => Mode::Visual, "V" => Mode::Lines, _ => Mode::Block }, t);
                Run::Done
            }
            "x" | "<Del>" | "s" | "X" | "D" | "C" => {
                let end = line_end(t, p.line);
                let mut to = p;
                for _ in 0..times {
                    to = match first {
                        "X" => if to.col > 0 { t.left(to) } else { to },
                        "D" | "C" => end,
                        _ => if to < end { t.right(to) } else { to },
                    };
                }
                let op = if first == "s" || first == "C" { "c" } else { "d" };
                if (first == "D" || first == "C") && times > 1 {
                    to = line_end(t, (p.line + times - 1).min(t.count() - 1));
                }
                self.operate(t, op, p.min(to), p.max(to), Reach::Short, register, "", 1, steps)
            }
            "S" | "Y" => {
                let last = (p.line + times - 1).min(t.count() - 1);
                self.operate(t, if first == "S" { "c" } else { "y" }, p, at(last, 0), Reach::Lines, register, "", 1, steps)
            }
            "J" => self.operate(t, "J", p, at((p.line + times.max(2) - 1).min(t.count() - 1), 0), Reach::Lines, None, "", 1, steps),
            "~" => {
                let mut to = p;
                for _ in 0..times {
                    if to.col < t.line(to.line).len() {
                        to = t.right(to);
                    }
                }
                let run = self.operate(t, "g~", p, to, Reach::Short, None, "", 1, steps);
                t.go(to);
                run
            }
            "r" => {
                let Some(with) = second else { return Run::More };
                let with = match with { "<CR>" => "\n", "<Space>" => " ", w if w.chars().count() == 1 => w, _ => return Run::Done };
                let mut to = p;
                for _ in 0..times {
                    if to.col >= t.line(to.line).len() {
                        return Run::Unknown;
                    }
                    to = t.right(to);
                }
                let text = if with == "\n" { with.to_string() } else { with.repeat(times) };
                let end = p.col + text.len() - with.len();
                t.edit(vec![Edit::new(p, to, text)], None, Step::Alone);
                t.go(if with == "\n" { at(p.line + 1, 0) } else { at(p.line, end) });
                Run::Changed
            }
            "p" | "P" => {
                if matches!(register, Some('+' | '*')) {
                    self.asks.push(Ask::Paste(first == "P"));
                    return Run::Done;
                }
                let r = self.register(register.unwrap_or('"'));
                self.put(t, &r, first == "P", times);
                Run::Changed
            }
            "u" | "<C-r>" => {
                for _ in 0..times {
                    if !(if first == "u" { t.undo() } else { t.redo() }) {
                        self.asks.push(Ask::Say(if first == "u" { "Already at the oldest change" } else { "Already at the newest change" }.into()));
                        break;
                    }
                }
                let from = t.sels[0].from();
                t.go(from);
                Run::Done
            }
            "." => {
                let last = self.last.clone();
                let done: Vec<String> = last.iter().filter(|k| *k != "\0").cloned().collect();
                self.keys.clear();
                for _ in 0..times {
                    self.play(&done, t);
                }
                t.join_since(steps);
                Run::Done
            }
            "q" => {
                if let Some((name, mut keys)) = self.recording.take() {
                    keys.pop();
                    self.registers.insert(name, Register { text: keys.concat(), lines: false, block: false });
                    return Run::Done;
                }
                let Some(name) = second else { return Run::More };
                self.recording = name.chars().next().map(|c| (c, vec![]));
                Run::Done
            }
            "@" => {
                let Some(name) = second.and_then(|s| s.chars().next()) else { return Run::More };
                let name = if name == '@' { self.last_macro } else { name };
                self.last_macro = name;
                let macro_ = keys(&self.register(name).text);
                self.keys.clear();
                for _ in 0..times {
                    self.play(&macro_, t);
                }
                Run::Done
            }
            "m" => {
                let Some(name) = second.and_then(|s| s.chars().next()) else { return Run::More };
                self.marks.insert(name, p);
                Run::Done
            }
            ":" => {
                self.line = Some(if count.is_some() { format!(":.,.+{}", times - 1) } else { ":".into() });
                Run::Done
            }
            "&" => {
                self.ex("&&", t);
                Run::Changed
            }
            "<C-a>" | "<C-x>" => self.add(t, p, if first == "<C-a>" { times as i64 } else { -(times as i64) }),
            "<C-o>" => {
                if let Some(to) = self.jumps.pop() {
                    t.go(to);
                }
                Run::Done
            }
            "<C-e>" | "<C-y>" => {
                self.asks.push(Ask::Scroll(if first == "<C-e>" { times as isize } else { -(times as isize) }));
                Run::Done
            }
            "z" => {
                let Some(what) = second else { return Run::More };
                match what {
                    "z" | "." => self.asks.push(Ask::Put(Place::Middle)),
                    "t" | "<CR>" => self.asks.push(Ask::Put(Place::Top)),
                    "b" | "-" => self.asks.push(Ask::Put(Place::Bottom)),
                    "a" | "o" | "c" | "R" | "M" => self.asks.push(Ask::Fold(what.chars().next().unwrap_or('a'))),
                    _ => return Run::Unknown,
                }
                Run::Done
            }
            "Z" => match second {
                None => Run::More,
                Some("Z") => {
                    self.ex("wq", t);
                    Run::Done
                }
                Some("Q") => {
                    self.ex("q", t);
                    Run::Done
                }
                _ => Run::Unknown,
            },
            "g" => match second {
                None => Run::More,
                Some("d") => self.app("edit.definition"),
                Some("r") => self.app("edit.references"),
                Some("i") => {
                    let to = self.marks.get(&'^').copied().unwrap_or(p);
                    let to = if to.col < t.line(to.line).len() { t.right(to) } else { to };
                    insert(self, t, to)
                }
                Some("v") => {
                    if let Some((mode, a, h)) = self.last_visual {
                        self.mode = mode;
                        self.anchor = a;
                        t.go(h);
                    }
                    Run::Done
                }
                Some("J") => self.operate(t, "gJ", p, at((p.line + times.max(2) - 1).min(t.count() - 1), 0), Reach::Lines, None, "", 1, steps),
                Some("a") => Run::Done,
                _ => Run::Unknown,
            },
            _ => Run::Unknown,
        }
    }

    fn app(&mut self, what: &'static str) -> Run {
        self.asks.push(Ask::Run(what));
        Run::Done
    }

    /// Ctrl+A: the number here, or the next on this line
    fn add(&mut self, t: &mut Text, p: Pos, by: i64) -> Run {
        let l = t.line(p.line);
        let b = l.as_bytes();
        let mut start = p.col;
        while start > 0 && b.get(start).is_some_and(u8::is_ascii_digit) && b[start - 1].is_ascii_digit() {
            start -= 1;
        }
        let Some(from) = (start..b.len()).find(|n| b[*n].is_ascii_digit()) else { return Run::Unknown };
        let to = (from..b.len()).find(|n| !b[*n].is_ascii_digit()).unwrap_or(b.len());
        let from = if from > 0 && b[from - 1] == b'-' { from - 1 } else { from };
        let Ok(n) = l[from..to].parse::<i64>() else { return Run::Unknown };
        let new = n.saturating_add(by).to_string();
        let end = from + new.len() - 1;
        t.edit(vec![Edit::new(at(p.line, from), at(p.line, to), new)], None, Step::Alone);
        t.go(at(p.line, end));
        Run::Changed
    }

    #[allow(clippy::too_many_arguments)] // it's what Vim's grammar has
    fn operate(&mut self, t: &mut Text, op: &str, a: Pos, b: Pos, reach: Reach, register: Option<char>, arg: &str, times: usize, steps: usize) -> Run {
        let lines = reach == Reach::Lines;
        let b_line = b.line.min(t.count() - 1);
        let (from, to) = match reach {
            Reach::Short => (a, b),
            Reach::Long => (a, if b.col < t.line(b.line).len() { t.right(b) } else { b }),
            Reach::Lines => (at(a.line, 0), at(b_line, t.line(b_line).len())),
        };
        let taken = Register { text: t.between(from, to), lines, block: false };
        match op {
            "y" => {
                let back = if lines { at(a.line.min(t.head().line), t.head().col) } else { from };
                self.keep(register, taken, true);
                t.go(back);
                return Run::Done;
            }
            "d" if lines => {
                self.keep(register, taken, false);
                let (cut_from, cut_to) = if to.line + 1 < t.count() { (from, at(to.line + 1, 0)) } else if from.line > 0 { (at(from.line - 1, t.line(from.line - 1).len()), to) } else { (from, to) };
                t.edit(vec![Edit::new(cut_from, cut_to, "")], None, Step::Alone);
                let line = from.line.min(t.count() - 1);
                let l = t.line(line);
                t.go(at(line, l.len() - l.trim_start().len()));
            }
            "d" => {
                self.keep(register, taken, false);
                t.edit(vec![Edit::new(from, to, "")], Some(vec![Sel::caret(from)]), Step::Alone);
            }
            "c" => {
                self.keep(register, taken, false);
                let l = t.line(from.line);
                let from = if lines { at(from.line, l.len() - l.trim_start().len()) } else { from };
                t.edit(vec![Edit::new(from, to.max(from), "")], None, Step::Alone);
                t.go(from);
                self.start_insert(Mode::Insert, 1, steps, t);
            }
            "<" | ">" => {
                t.select(vec![Sel { anchor: at(from.line, 0), head: at(to.line, t.line(to.line).len()) }]);
                for _ in 0..times {
                    if op == ">" { t.indent_more() } else { t.indent_less() }
                }
                let l = t.line(from.line);
                t.go(at(from.line, l.len() - l.trim_start().len()));
            }
            "=" => {
                t.indent_lines(from.line..to.line + 1);
                let l = t.line(from.line);
                t.go(at(from.line, l.len() - l.trim_start().len()));
            }
            "gc" => {
                t.select(vec![Sel { anchor: at(from.line, 0), head: at(to.line, t.line(to.line).len()) }]);
                t.toggle_comment();
                t.go(from);
            }
            "gu" | "gU" | "g~" | "r" => {
                let new = letters(&taken.text, op, arg);
                t.edit(vec![Edit::new(from, to, new)], None, Step::Alone);
                t.go(if lines { a } else { from });
            }
            "J" | "gJ" => {
                let last = if b_line == a.line { (a.line + 1).min(t.count() - 1) } else { b_line };
                let mut edits = vec![];
                let mut end = at(a.line, t.line(a.line).len());
                for n in a.line..last {
                    let (l, next) = (t.line(n), t.line(n + 1));
                    let start = next.len() - next.trim_start().len();
                    let blank = op == "J" && !l.ends_with([' ', '\t']) && !next[start..].starts_with(')') && start < next.len() && !l.is_empty();
                    let skip = if op == "J" { start } else { 0 };
                    if n == last - 1 {
                        end = at(a.line, edits.iter().map(|e: &Edit| e.text.len()).sum::<usize>() + (a.line..=n).map(|m| t.line(m).len() - if m > a.line && op == "J" { t.line(m).len() - t.line(m).trim_start().len() } else { 0 }).sum::<usize>());
                    }
                    edits.push(Edit::new(at(n, l.len()), at(n + 1, skip), if blank { " " } else { "" }));
                }
                t.edit(edits, None, Step::Alone);
                t.go(end);
            }
            _ => return Run::Unknown,
        }
        Run::Changed
    }

    fn operate_block(&mut self, t: &mut Text, op: &str, block: Vec<Sel>, register: Option<char>, arg: &str, steps: usize) -> Run {
        let text: Vec<String> = block.iter().map(|s| t.between(s.anchor, s.head)).collect();
        let first = block[0].anchor;
        match op {
            "y" | "d" | "c" => {
                self.keep(register, Register { text: text.join("\n"), lines: false, block: true }, op == "y");
                t.go(first);
                if op == "y" {
                    return Run::Done;
                }
                t.edit(block.iter().map(|s| Edit::new(s.anchor, s.head, "")).collect(), None, Step::Alone);
                if op == "c" {
                    let wide = t.column(first);
                    self.start_insert(Mode::Insert, 1, steps, t);
                    let rows: Vec<Sel> = block.iter().map(|s| Sel::caret(s.anchor)).filter(|s| t.column(s.head) == wide).collect();
                    t.select(rows);
                } else {
                    t.go(first);
                }
            }
            _ => {
                t.edit(block.iter().zip(&text).map(|(s, x)| Edit::new(s.anchor, s.head, letters(x, op, arg))).collect(), None, Step::Alone);
                t.go(first);
            }
        }
        Run::Changed
    }

    fn put(&mut self, t: &mut Text, r: &Register, before: bool, times: usize) {
        let p = t.head();
        if r.text.is_empty() && !r.lines {
            return;
        }
        if r.block {
            let start = if before || t.line(p.line).is_empty() { p } else { t.right(p) };
            let col = t.column(start);
            let rows: Vec<&str> = r.text.split('\n').collect();
            let wide = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
            let missing = (p.line + rows.len()).saturating_sub(t.count());
            let mut edits = vec![];
            for (n, row) in rows.iter().enumerate().take(rows.len() - missing) {
                let line = p.line + n;
                let to = t.at_column(line, col);
                let pad = " ".repeat(col.saturating_sub(t.column(to)));
                let fill = if to.col < t.line(line).len() { " ".repeat(wide - row.chars().count()) } else { String::new() };
                edits.push(Edit::new(to, to, pad + &format!("{row}{fill}").repeat(times)));
            }
            if missing > 0 {
                let more: String = rows[rows.len() - missing..].iter().map(|r| format!("\n{}{r}", " ".repeat(col))).collect();
                match edits.last_mut().filter(|e| e.from == t.end()) {
                    Some(e) => e.text += &more,
                    None => edits.push(Edit::new(t.end(), t.end(), more)),
                }
            }
            t.edit(edits, None, Step::Alone);
            t.go(start);
            return;
        }
        let text = vec![r.text.clone(); times.min(10_000)].join(if r.lines { "\n" } else { "" });
        if r.lines {
            let line = if before {
                t.edit(vec![Edit::new(at(p.line, 0), at(p.line, 0), text + "\n")], None, Step::Alone);
                p.line
            } else {
                let end = at(p.line, t.line(p.line).len());
                t.edit(vec![Edit::new(end, end, format!("\n{text}"))], None, Step::Alone);
                p.line + 1
            };
            let l = t.line(line);
            t.go(at(line, l.len() - l.trim_start().len()));
        } else {
            let to = if before || t.line(p.line).is_empty() { p } else { t.right(p) };
            let e = Edit::new(to, to, text.clone());
            let end = e.moves(to, true);
            t.edit(vec![e], None, Step::Alone);
            t.go(if text.contains('\n') { to } else { t.left(end) });
        }
    }

    // ---- motions

    fn motion(&mut self, t: &Text, k: &[String], count: Option<usize>, operator: bool) -> Go {
        let times = count.unwrap_or(1);
        let p = t.head();
        let first = k[0].as_str();
        let second = k.get(1).map(String::as_str);
        let last_line = t.count() - 1;
        let first_letter = |line: usize| {
            let l = t.line(line);
            at(line, l.len() - l.trim_start().len())
        };
        let again = |f: &dyn Fn(Pos) -> Pos| (0..times).fold(p, |p, _| f(p));
        let on_goal = |line: usize| t.goal_in(line);
        let letter = |key: &str| match key {
            "<Space>" => Some(' '),
            "<Tab>" => Some('\t'),
            k => k.chars().next().filter(|_| k.chars().count() == 1),
        };
        use Reach::{Lines, Long, Short};
        let (to, reach) = match first {
            "h" | "<Left>" | "<BS>" | "<C-h>" => (again(&|p| if p.col > 0 || first == "<BS>" { t.left(p) } else { p }), Short),
            "l" | "<Right>" | "<Space>" => (again(&|p| if p.col < t.line(p.line).len() || first == "<Space>" { t.right(p) } else { p }), Short),
            "j" | "<Down>" | "<C-n>" | "<C-j>" => (on_goal((p.line + times).min(last_line)), Lines),
            "k" | "<Up>" | "<C-p>" => (on_goal(p.line.saturating_sub(times)), Lines),
            "+" | "<CR>" => (first_letter((p.line + times).min(last_line)), Lines),
            "-" => (first_letter(p.line.saturating_sub(times)), Lines),
            "_" => (first_letter((p.line + times - 1).min(last_line)), Lines),
            "w" => (again(&|p| word_forward(t, p, small)), Short),
            "W" => (again(&|p| word_forward(t, p, big)), Short),
            "b" | "<C-Left>" => (again(&|p| word_back(t, p, small)), Short),
            "B" => (again(&|p| word_back(t, p, big)), Short),
            "e" => (again(&|p| word_end(t, p, small)), Long),
            "E" => (again(&|p| word_end(t, p, big)), Long),
            "<C-Right>" => (again(&|p| word_forward(t, p, small)), Short),
            "0" | "<Home>" => (at(p.line, 0), Short),
            "^" => (first_letter(p.line), Short),
            "$" | "<End>" => {
                let line = (p.line + times - 1).min(last_line);
                (at(line, t.line(line).len()), Short)
            }
            "|" => (t.at_column(p.line, times - 1), Short),
            "G" => (first_letter(count.map_or(last_line, |c| (c - 1).min(last_line))), Lines),
            "H" => (first_letter((self.seen.0 + times - 1).min(last_line)), Lines),
            "L" => (first_letter(self.seen.1.saturating_sub(times - 1).min(last_line)), Lines),
            "M" => (first_letter((self.seen.0 + self.seen.1) / 2), Lines),
            "<C-d>" | "<C-u>" | "<C-f>" | "<C-b>" | "<PageDown>" | "<PageUp>" if !operator => {
                let page = (self.seen.1 - self.seen.0).max(2);
                let n = if matches!(first, "<C-d>" | "<C-u>") { page / 2 } else { page } * times;
                let down = matches!(first, "<C-d>" | "<C-f>" | "<PageDown>");
                self.asks.push(Ask::Scroll(if down { n as isize } else { -(n as isize) }));
                (on_goal(if down { (p.line + n).min(last_line) } else { p.line.saturating_sub(n) }), Lines)
            }
            "}" | "{" => {
                let mut line = p.line;
                for _ in 0..times {
                    let blank = |n: usize| t.line(n).is_empty();
                    if first == "}" {
                        while line < last_line && blank(line) {
                            line += 1;
                        }
                        while line < last_line && !blank(line) {
                            line += 1;
                        }
                    } else {
                        while line > 0 && blank(line) {
                            line -= 1;
                        }
                        while line > 0 && !blank(line) {
                            line -= 1;
                        }
                    }
                }
                let end = first == "}" && line == last_line && !t.line(line).is_empty();
                (at(line, if end { t.line(line).len() } else { 0 }), Short)
            }
            ")" | "(" => {
                let stops = |p: Pos| {
                    let mut w = Walk(t, p);
                    w.back() && w.char().is_whitespace() && { while w.char().is_whitespace() && w.back() {} ".!?".contains(w.char()) } || p.col == 0 && (p.line == 0 || t.line(p.line - 1).is_empty() != t.line(p.line).is_empty())
                };
                let mut to = p;
                for _ in 0..times {
                    let mut w = Walk(t, to);
                    while (if first == ")" { w.next() } else { w.back() }) && !(stops(w.1) && !w.char().is_whitespace() || w.on_empty()) {}
                    to = w.1;
                }
                (to, Short)
            }
            "%" => {
                if let Some(c) = count {
                    return Go::To(first_letter((c * t.count()).div_ceil(100).clamp(1, t.count()) - 1), Lines);
                }
                let l = t.line(p.line);
                let Some(n) = l[p.col..].find(['(', ')', '[', ']', '{', '}']) else { return Go::No };
                match t.matching(at(p.line, p.col + n)) {
                    Some((_, to)) => (to, Long),
                    None => return Go::No,
                }
            }
            "f" | "F" | "t" | "T" => {
                let Some(c) = second else { return Go::More };
                let Some(c) = letter(c) else { return Go::No };
                let (forward, till) = (first == "f" || first == "t", first == "t" || first == "T");
                self.find = Some((c, forward, till));
                match find_letter(t, p, c, forward, till, times, false) {
                    Some(to) => (to, if forward { Long } else { Short }),
                    None => return Go::No,
                }
            }
            ";" | "," => {
                let Some((c, forward, till)) = self.find else { return Go::No };
                let forward = forward == (first == ";");
                match find_letter(t, p, c, forward, till, times, true) {
                    Some(to) => (to, if forward { Long } else { Short }),
                    None => return Go::No,
                }
            }
            "'" | "`" => {
                let Some(name) = second.and_then(|s| s.chars().next()) else { return Go::More };
                let Some(to) = self.marks.get(&name) else { return Go::No };
                if first == "'" { (first_letter(to.line.min(last_line)), Lines) } else { (t.clamp(*to), Short) }
            }
            "/" | "?" => {
                self.line = Some(first.into());
                return Go::More;
            }
            s if s.len() > 1 && s.starts_with(['/', '?']) => {
                let back = s.starts_with('?');
                let what = &s[1..];
                if !what.is_empty() {
                    self.search = Some((search_for(what), back));
                }
                return self.search_go(t, p, times, false);
            }
            "n" | "N" => return self.search_go(t, p, times, first == "N"),
            "*" | "#" => {
                let l = t.line(p.line);
                let start = (p.col..l.len()).find(|n| l.is_char_boundary(*n) && l[*n..].starts_with(|c| small(c) == 1));
                let Some(w) = start.and_then(|n| t.word_at(at(p.line, n))) else { return Go::No };
                self.search = Some((Find { what: l[w.clone()].into(), case: true, word: true, regexp: false }, first == "#"));
                return self.search_go(t, at(p.line, w.start), times, false);
            }
            "g" => match second {
                None => return Go::More,
                Some("g") => (first_letter(times.min(t.count()) - 1), Lines),
                Some("e") => (again(&|p| end_back(t, p, small)), Long),
                Some("E") => (again(&|p| end_back(t, p, big)), Long),
                Some("_") => {
                    let l = t.line(p.line);
                    let end = at(p.line, l.trim_end().len());
                    (if end.col > 0 { t.left(end) } else { end }, Long)
                }
                Some("j") => (on_goal((p.line + times).min(last_line)), Lines),
                Some("k") => (on_goal(p.line.saturating_sub(times)), Lines),
                Some("0" | "^") => (first_letter(p.line), Short),
                Some("$") => (at(p.line, t.line(p.line).len()), Short),
                _ => return Go::No,
            },
            "[" | "]" => {
                let Some(what) = second else { return Go::More };
                let (open, close) = match what { "{" | "}" => ('{', '}'), "(" | ")" => ('(', ')'), "[" | "]" => ('{', '}'), _ => return Go::No };
                if what == "[" || what == "]" {
                    // [[ and ]]: a { at the start of a line
                    let mut lines: Box<dyn Iterator<Item = usize>> = if first == "]" { Box::new(p.line + 1..t.count()) } else { Box::new((0..p.line).rev()) };
                    let to = lines.find(|n| t.line(*n).starts_with(['{', '}']) && t.line(*n).starts_with('{') || t.line(*n).ends_with('{') && !t.line(*n).starts_with([' ', '\t']));
                    return Go::To(at(to.unwrap_or(if first == "]" { last_line } else { 0 }), 0), Short);
                }
                match around(t, p, open, close) {
                    Some((a, b)) => (if first == "[" { a } else { b }, if first == "[" { Short } else { Long }),
                    None => return Go::No,
                }
            }
            _ => return Go::No,
        };
        if operator && to == p && !matches!(first, "0" | "^" | "$" | "_" | "G" | "g" | "e" | "E" | "f" | "t" | "%" | "l" | "w" | "W" | ";") && reach != Lines {
            return Go::No;
        }
        Go::To(to, reach)
    }

    fn search_go(&mut self, t: &Text, p: Pos, times: usize, turn: bool) -> Go {
        let Some((find, back)) = self.search.clone() else { return Go::No };
        self.asks.push(Ask::Look(Some(find.clone())));
        let mut to = p;
        for _ in 0..times {
            let found = if back != turn { t.find_before(&find, to) } else { t.find_next(&find, t.right(to)) };
            match found {
                Some((from, _)) => to = from,
                None => {
                    self.asks.push(Ask::Say(format!("Not found: {}", find.what)));
                    return Go::No;
                }
            }
        }
        Go::To(to, Reach::Short)
    }

    // ---- :

    fn ex(&mut self, line: &str, t: &mut Text) {
        let line = line.trim();
        let (range, rest) = self.range(line, t);
        let rest = rest.trim_start();
        let p = t.head();
        let steps = t.steps();
        if rest.is_empty() {
            if let Some((_, line)) = range {
                self.jumps.push(p);
                let l = t.line(line);
                t.go(at(line, l.len() - l.trim_start().len()));
            }
            return;
        }
        let name_len = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let (name, arg) = rest.split_at(name_len);
        let bang = arg.starts_with('!');
        let arg = arg.trim_start_matches('!').trim();
        let (from, to) = range.unwrap_or((p.line, p.line));
        if let Some((_, _, run)) = self.commands.iter().find(|c| c.0.starts_with(name) && name.len() >= c.1) {
            for r in run.split(' ') {
                // the app's commands are written down once, so they live on
                self.asks.push(Ask::Run(r));
            }
            return;
        }
        match name {
            "s" | "substitute" | "" if name.is_empty() && !rest.starts_with('&') => self.unknown(rest),
            "s" | "substitute" | "" => self.substitute(rest.trim_start_matches(|c: char| c.is_ascii_alphabetic()), from, to, t),
            "d" | "delete" | "y" | "yank" | "j" | "join" => {
                let op = match name { "d" | "delete" => "d", "y" | "yank" => "y", _ => "J" };
                self.operate(t, op, at(from, 0), at(to, 0), Reach::Lines, arg.chars().next(), "", 1, steps);
            }
            "norm" | "normal" => {
                let keys = keys(arg);
                let mut line = from;
                let mut last = to;
                while line <= last && line < t.count() {
                    let count = t.count();
                    t.go(at(line, 0));
                    self.keys.clear();
                    self.play(&keys, t);
                    if matches!(self.mode, Mode::Insert | Mode::Replace) || self.mode.visual() {
                        self.play(&["<Esc>".into()], t);
                    }
                    last = (last + t.count()).saturating_sub(count);
                    line = line + 1 + t.count().saturating_sub(count);
                }
                t.join_since(steps);
            }
            "g" | "global" | "v" | "vglobal" => {
                let Some(sep) = arg.chars().next() else { return self.unknown(rest) };
                let mut parts = arg[sep.len_utf8()..].splitn(2, sep);
                let (what, command) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").to_string());
                let Ok(finder) = crate::text::Finder::new(&search_for(what)) else { return self.unknown(rest) };
                let keep = name.starts_with('v') || bang;
                let (from, to) = range.unwrap_or((0, t.count() - 1));
                let lines: Vec<usize> = (from..=to.min(t.count() - 1)).filter(|n| finder.in_line(t.line(*n)).is_empty() == keep).collect();
                let mut shift = 0isize;
                for n in lines {
                    let count = t.count() as isize;
                    let line = (n as isize + shift).max(0) as usize;
                    t.go(at(line, 0));
                    self.ex(&command, t);
                    shift += t.count() as isize - count;
                }
                t.join_since(steps);
            }
            "sort" | "sor" => {
                let (from, to) = range.unwrap_or((0, t.count() - 1));
                let mut lines: Vec<String> = (from..=to).map(|n| t.line(n).to_string()).collect();
                if arg.contains('n') {
                    lines.sort_by_key(|l| l.trim_start_matches(|c: char| !c.is_ascii_digit()).split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<u64>().ok()));
                } else {
                    lines.sort();
                }
                if bang {
                    lines.reverse();
                }
                if arg.contains('u') {
                    lines.dedup();
                }
                t.edit(vec![Edit::new(at(from, 0), at(to, t.line(to).len()), lines.join("\n"))], None, Step::Alone);
                t.go(at(from, 0));
            }
            "noh" | "nohlsearch" => self.asks.push(Ask::Look(None)),
            "u" | "undo" => drop(t.undo()),
            "red" | "redo" => drop(t.redo()),
            "set" | "se" => match arg {
                "wrap" | "nowrap" => self.asks.push(Ask::Wrap(arg == "wrap")),
                "nu" | "number" | "nonu" | "nonumber" => self.asks.push(Ask::Numbers(!arg.starts_with("no"))),
                "hls" | "hlsearch" => {}
                "nohls" | "nohlsearch" => self.asks.push(Ask::Look(None)),
                _ => self.asks.push(Ask::Say(format!("This Vim has no option {arg}"))),
            },
            "reg" | "registers" => {
                let mut list: Vec<_> = self.registers.iter().filter(|r| !r.1.text.is_empty()).collect();
                list.sort_by_key(|r| r.0);
                let text = list.iter().map(|(n, r)| format!("\"{n}  {}", r.text.chars().take(60).collect::<String>().replace('\n', "⏎"))).collect::<Vec<_>>().join("\n");
                self.asks.push(Ask::Say(text));
            }
            _ => self.unknown(rest),
        }
    }
    fn unknown(&mut self, what: &str) {
        self.asks.push(Ask::Say(format!("Not a command here: {what}")));
    }

    /// `%`, `3,5`, `.,$`, `'<,'>`: from 0, and what's after it
    fn range<'a>(&self, line: &'a str, t: &Text) -> (Option<(usize, usize)>, &'a str) {
        let last = t.count() - 1;
        if let Some(rest) = line.strip_prefix('%') {
            return (Some((0, last)), rest);
        }
        let mut rest = line;
        let mut one = || {
            let mut n = None;
            if let Some(r) = rest.strip_prefix('.') {
                (n, rest) = (Some(t.head().line), r);
            } else if let Some(r) = rest.strip_prefix('$') {
                (n, rest) = (Some(last), r);
            } else if let Some(r) = rest.strip_prefix('\'') {
                let name = r.chars().next()?;
                (n, rest) = (Some(self.marks.get(&name)?.line), &r[name.len_utf8()..]);
            } else {
                let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                if digits > 0 {
                    n = Some(rest[..digits].parse::<usize>().ok()?.saturating_sub(1));
                    rest = &rest[digits..];
                }
            }
            while rest.starts_with(['+', '-']) {
                let plus = rest.starts_with('+');
                let r = &rest[1..];
                let digits = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
                let by = r[..digits].parse().unwrap_or(1);
                let from = n.unwrap_or(t.head().line);
                n = Some(if plus { from.saturating_add(by) } else { from.saturating_sub(by) });
                rest = &r[digits..];
            }
            n
        };
        let Some(a) = one() else { return (None, line) };
        let mut b = a;
        if rest.starts_with(',') {
            rest = &rest[1..];
            let mut two = || {
                let r = Vim { marks: self.marks.clone(), ..Vim::default() }.range(rest, t);
                rest = r.1;
                r.0.map(|r| r.0)
            };
            b = two().unwrap_or(t.head().line);
        }
        let (a, b) = (a.min(last), b.min(last));
        (Some((a.min(b), a.max(b))), rest)
    }

    fn substitute(&mut self, rest: &str, from: usize, to: usize, t: &mut Text) {
        let (what, with, flags) = if rest.is_empty() || rest.starts_with('&') {
            let old = self.register('&').text;
            let (a, b) = old.split_once('\u{0}').unwrap_or(("", ""));
            (a.to_string(), b.to_string(), if rest.starts_with("&&") { "g" } else { "" }.to_string())
        } else {
            let Some(sep) = rest.chars().next() else { return };
            let mut parts = vec![String::new()];
            let mut chars = rest[sep.len_utf8()..].chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\\' && chars.peek() == Some(&sep) {
                    if let Some(last) = parts.last_mut() {
                        last.push(sep);
                    }
                    chars.next();
                } else if c == '\\' && chars.peek().is_some() {
                    if let (Some(last), Some(n)) = (parts.last_mut(), chars.next()) {
                        last.push(c);
                        last.push(n);
                    }
                } else if c == sep && parts.len() < 3 {
                    parts.push(String::new());
                } else if let Some(last) = parts.last_mut() {
                    last.push(c);
                }
            }
            parts.resize(3, String::new());
            (parts.remove(0), parts.remove(0), parts.remove(0))
        };
        self.registers.insert('&', Register { text: format!("{what}\u{0}{with}"), lines: false, block: false });
        let mut find = if what.is_empty() { self.search.clone().map_or(Find::default(), |s| s.0) } else { search_for(&what) };
        if flags.contains('i') {
            find.case = false;
        }
        find.regexp = true;
        // Vim's & and \1 are $0 and $1 here
        let mut new = String::new();
        let mut chars = with.chars();
        while let Some(c) = chars.next() {
            match c {
                '&' => new.push_str("${0}"),
                '$' => new.push_str("$$"),
                '\\' => match chars.next() {
                    Some(d) if d.is_ascii_digit() => new.push_str(&format!("${{{d}}}")),
                    Some('r' | 'n') => new.push('\n'),
                    Some('t') => new.push('\t'),
                    Some(c) => new.push(c),
                    None => {}
                },
                c => new.push(c),
            }
        }
        let all = flags.contains('g');
        let mut edits: Vec<Edit> = vec![];
        let Ok(finder) = crate::text::Finder::new(&find) else { return self.unknown(&what) };
        for n in from..=to {
            for m in finder.even_empty(t.line(n)).into_iter().take(if all { usize::MAX } else { 1 }) {
                let (a, b) = (at(n, m.start), at(n, m.end));
                edits.push(Edit::new(a, b, t.replacement(&find, (a, b), &new)));
            }
        }
        self.search = Some((find.clone(), false));
        let Some(last) = edits.last().map(|e| e.from.line) else {
            self.asks.push(Ask::Say(format!("Not found: {what}")));
            return;
        };
        let n = edits.len();
        t.edit(edits, None, Step::Alone);
        t.go(at(last.min(t.count() - 1), 0));
        if n > 1 {
            self.asks.push(Ask::Say(format!("{n} replaced")));
        }
    }
}

enum Run {
    More,
    Unknown,
    Done,
    /// `.` does it again
    Changed,
}
enum Go {
    More,
    No,
    To(Pos, Reach),
}

/// Small letters find big ones too, unless you type a big one. Vim's \< and
/// \( as everyone else writes them.
fn search_for(what: &str) -> Find {
    let mut out = String::new();
    let mut chars = what.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('<' | '>') => out.push_str("\\b"),
                Some(c @ ('(' | ')' | '|' | '+' | '?' | '{' | '}')) => out.push(c),
                Some('v' | 'V' | 'c' | 'C') => {}
                Some(c) => {
                    out.push('\\');
                    out.push(c);
                }
                None => {}
            },
            '(' | ')' | '|' | '+' | '?' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    Find { case: what.contains(char::is_uppercase), what: out, word: false, regexp: true }
}

fn letters(text: &str, op: &str, arg: &str) -> String {
    match op {
        "gu" => text.to_lowercase(),
        "gU" => text.to_uppercase(),
        "r" => {
            let with = if arg == "<Space>" { " " } else { arg };
            text.chars().map(|c| if c == '\n' { "\n" } else { with }).collect()
        }
        _ => text.chars().flat_map(|c| if c.is_uppercase() { c.to_lowercase().collect::<Vec<_>>() } else { c.to_uppercase().collect() }).collect(),
    }
}

fn find_letter(t: &Text, p: Pos, c: char, forward: bool, till: bool, times: usize, again: bool) -> Option<Pos> {
    let l = t.line(p.line);
    let mut n = p.col;
    for i in 0..times {
        // `;` after `t`: not the one it's in front of
        let skip = till && again && i == 0;
        if forward {
            let mut from = t.right(at(p.line, n)).col;
            if t.right(at(p.line, n)).line != p.line {
                return None;
            }
            if skip && l[from..].starts_with(c) {
                from += c.len_utf8();
            }
            n = from + l[from..].find(c)?;
        } else {
            let mut to = n;
            if skip && l[..to].ends_with(c) {
                to -= c.len_utf8();
            }
            n = l[..to].rfind(c)?;
        }
    }
    Some(match (till, forward) {
        (false, _) => at(p.line, n),
        (true, true) => t.left(at(p.line, n)),
        (true, false) => at(p.line, n + c.len_utf8()),
    })
}

/// The pair we're in
fn around(t: &Text, p: Pos, open: char, close: char) -> Option<(Pos, Pos)> {
    let here = Walk(t, p).char();
    if here == open || here == close {
        let (opens, other) = t.matching(p)?;
        return Some(if opens { (p, other) } else { (other, p) });
    }
    let mut deep = 0;
    for n in (0..=p.line).rev() {
        let code = crate::text::strip(t.line(n), t.lang);
        let end = if n == p.line { p.col } else { code.len() };
        for (i, c) in code[..end.min(code.len())].char_indices().rev() {
            if c == close {
                deep += 1;
            } else if c == open {
                if deep == 0 {
                    return t.matching(at(n, i)).map(|m| (at(n, i), m.1));
                }
                deep -= 1;
            }
        }
    }
    None
}

/// iw, a", i(, ap...
fn object(t: &Text, p: Pos, all: bool, what: &str, times: usize) -> Option<(Pos, Pos, Reach)> {
    let l = t.line(p.line);
    match what {
        "w" | "W" => {
            let kind = if what == "w" { small } else { big };
            let k = kind(l[p.col..].chars().next()?);
            let from = l[..p.col].char_indices().rev().take_while(|(_, c)| kind(*c) == k).last().map_or(p.col, |c| c.0);
            let run = |from: usize| l[from..].chars().next().map_or(from, |first| from + l[from..].find(|c| kind(c) != kind(first)).unwrap_or(l.len() - from));
            let mut to = run(p.col);
            for _ in 1..times {
                to = run(to);
                if all {
                    to = run(to);
                }
            }
            let mut from = from;
            if all {
                let more = run(to);
                if k == 0 || l[to..].starts_with(char::is_whitespace) {
                    to = more;
                } else {
                    from = l[..from].trim_end().len();
                }
            }
            Some((at(p.line, from), at(p.line, to), Reach::Short))
        }
        "\"" | "'" | "`" => {
            let q = what.as_bytes()[0];
            let mut marks = vec![];
            let mut skip = false;
            for (n, b) in l.bytes().enumerate() {
                if skip {
                    skip = false;
                } else if b == b'\\' {
                    skip = true;
                } else if b == q {
                    marks.push(n);
                }
            }
            let (a, b) = marks.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).find(|(_, b)| *b >= p.col)?;
            if !all {
                return Some((at(p.line, a + 1), at(p.line, b), Reach::Short));
            }
            let end = b + 1 + l[b + 1..].len() - l[b + 1..].trim_start().len();
            let a = if end == b + 1 { l[..a].trim_end().len() } else { a };
            Some((at(p.line, a), at(p.line, end), Reach::Short))
        }
        "(" | ")" | "b" | "{" | "}" | "B" | "[" | "]" | "<" | ">" => {
            let (open, close) = match what {
                "(" | ")" | "b" => ('(', ')'),
                "[" | "]" => ('[', ']'),
                "<" | ">" => {
                    let a = l[..=p.col.min(l.len().saturating_sub(1))].rfind('<')?;
                    let b = p.col.max(a) + l[p.col.max(a)..].find('>')?;
                    return Some(if all { (at(p.line, a), at(p.line, b + 1), Reach::Short) } else { (at(p.line, a + 1), at(p.line, b), Reach::Short) });
                }
                _ => ('{', '}'),
            };
            let (mut a, mut b) = around(t, p, open, close)?;
            for _ in 1..times {
                (a, b) = around(t, t.left(a), open, close)?;
            }
            if all {
                return Some((a, t.right(b), Reach::Short));
            }
            let inside = t.right(a);
            // { on its own line: the lines between
            if a.line < b.line && t.line(a.line)[a.col + 1..].trim().is_empty() && t.line(b.line)[..b.col].trim().is_empty() {
                return if a.line + 1 < b.line { Some((at(a.line + 1, 0), at(b.line - 1, 0), Reach::Lines)) } else { None };
            }
            Some((at(a.line, a.col + 1).min(inside.max(at(a.line, a.col + 1))), b, Reach::Short))
        }
        "p" => {
            let blank = |n: usize| t.line(n).trim().is_empty();
            let kind = blank(p.line);
            let from = (0..=p.line).rev().take_while(|n| blank(*n) == kind).last()?;
            let mut to = (p.line..t.count()).take_while(|n| blank(*n) == kind).last()?;
            if all {
                to = (to + 1..t.count()).take_while(|n| blank(*n) != kind).last().unwrap_or(to);
            }
            Some((at(from, 0), at(to, 0), Reach::Lines))
        }
        "t" => {
            // the tag around us
            let whole = t.all();
            let offset: usize = (0..p.line).map(|n| t.line(n).len() + 1).sum::<usize>() + p.col;
            let place = |n: usize| at(whole[..n].matches('\n').count(), n - whole[..n].rfind('\n').map_or(0, |i| i + 1));
            let mut open: Vec<(usize, usize, &str)> = vec![];
            let mut from = 0;
            while let Some(a) = whole[from..].find('<').map(|n| n + from) {
                let b = a + whole[a..].find('>')?;
                let tag = &whole[a + 1..b];
                if let Some(name) = tag.strip_prefix('/') {
                    while let Some((x, y, n)) = open.pop() {
                        if n == name.trim() {
                            if x <= offset && offset <= b {
                                return Some(if all { (place(x), place(b + 1), Reach::Short) } else { (place(y), place(a), Reach::Short) });
                            }
                            break;
                        }
                    }
                } else if !tag.ends_with('/') && tag.starts_with(char::is_alphabetic) {
                    open.push((a, b + 1, tag.split([' ', '\n']).next().unwrap_or("")));
                }
                from = b + 1;
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::Lang;

    fn text(s: &str) -> Text {
        let n = s.find('|').unwrap_or(0);
        let mut t = Text::new(&s.replacen('|', "", 1), Lang::C);
        t.go(at(s[..n].matches('\n').count(), n - s[..n].rfind('\n').map_or(0, |i| i + 1)));
        t
    }
    fn show(t: &Text) -> String {
        let mut lines: Vec<String> = (0..t.count()).map(|n| t.line(n).to_string()).collect();
        let p = t.head();
        lines[p.line].insert(p.col, '|');
        lines.join("\n")
    }
    /// The keys, as they'd be typed
    fn vi(s: &str, typed: &str) -> String {
        let mut t = text(s);
        let mut v = Vim::default();
        run(&mut v, &mut t, typed);
        let now = show(&t);
        let whole = t.all();
        while t.undo() {}
        assert_eq!(t.all(), s.replacen('|', "", 1));
        while t.redo() {}
        if !typed.ends_with('u') {
            assert_eq!(t.all(), whole);
        }
        now
    }
    fn run(v: &mut Vim, t: &mut Text, typed: &str) {
        for k in keys(typed) {
            if !v.key(&k, t) && matches!(v.mode, Mode::Insert | Mode::Replace) {
                match k.as_str() {
                    "<CR>" => t.new_line(),
                    "<BS>" => t.delete(To::Left),
                    k => t.type_in(k),
                }
            }
        }
    }

    #[test]
    fn motions() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|foo.bar baz", "w", "foo|.bar baz"),
            ("|foo.bar baz", "W", "foo.bar |baz"),
            ("|foo.bar baz", "3w", "foo.bar |baz"),
            ("|a\n\nb", "w", "a\n|\nb"),
            ("foo ba|r", "b", "foo |bar"),
            ("|foo bar", "e", "fo|o bar"),
            ("fo|o bar", "e", "foo ba|r"),
            ("foo bar |baz", "ge", "foo ba|r baz"),
            ("ab|c", "0", "|abc"),
            ("  a|b", "^", "  |ab"),
            ("a|bc", "$", "ab|c"),
            ("|a,b,c", "f,", "a|,b,c"),
            ("|a,b,c", "f,;", "a,b|,c"),
            ("|a,b,c", "2t,", "a,|b,c"),
            ("a,b,|c", "F,", "a,b|,c"),
            ("a|\nb\nc", "G", "a\nb\n|c"),
            ("a\nb\n|c", "2G", "a\n|b\nc"),
            ("|abc\nd\nefg", "$jj", "abc\nd\nef|g"),
            ("ab|c\nd\nefg", "jj", "abc\nd\nef|g"),
            ("|f(a, b)", "%", "f(a, b|)"),
            ("|a\nb\n\nc", "}", "a\nb\n|\nc"),
            ("|foo x foo x", "*", "foo x |foo x"),
            ("|foo x foo x", "/x<CR>n", "foo x foo |x"),
            ("|foo x foo x", "/x<CR>N", "foo x foo |x"),
            ("|a b", "ll", "a |b"),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn operators() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|foo bar baz", "dw", "|bar baz"),
            ("foo |bar\nbaz", "dw", "foo| \nbaz"),
            ("|foo bar baz", "2dw", "|baz"),
            ("|foo bar baz", "d2w", "|baz"),
            ("foo b|ar baz", "diw", "foo | baz"),
            ("foo b|ar baz", "daw", "foo |baz"),
            ("|foo bar", "cwnew<Esc>", "ne|w bar"),
            ("foo b|ar baz", "ciwx<Esc>", "foo |x baz"),
            ("a\n|b\nc", "dd", "a\n|c"),
            ("a\nb\n|c", "dd", "a\n|b"),
            ("|a\nb\nc", "2dd", "|c"),
            ("|a\nb\nc", "dj", "|c"),
            ("a\nb\n|c", "dgg", "|"),
            ("|a\nb", "yyp", "a\n|a\nb"),
            ("|a\nb", "yyjP", "a\n|a\nb"),
            ("|a\nb", "ddp", "b\n|a"),
            ("|a\nb", "yy3p", "a\n|a\na\na\nb"),
            ("f(a|, b)", "di(", "f(|)"),
            ("f(a|, b)", "da(", "|f"),
            ("f(\"a|b\") x", "ci\"z<Esc>", "f(\"|z\") x"),
            ("a |bc", "x", "a |c"),
            ("ab|c", "X", "a|c"),
            ("a |bc d", "D", "a| "),
            ("a |bc d", "Cz<Esc>", "a |z"),
            ("|abc", "xp", "b|ac"),
            ("a|bc", "rx", "a|xc"),
            ("|abcd", "3rx", "xx|xd"),
            ("|a\n  b\nc", "J", "a| b\nc"),
            ("|a\n  b\nc", "3J", "a b| c"),
            ("|abC", "~~~", "AB|c"),
            ("|foo bar", "gUiw", "|FOO bar"),
            ("|FOO bar", "guu", "|foo bar"),
            ("|a\nb", ">j", "    |a\n    b"),
            ("|a\nb", "gcc", "|// a\nb"),
            ("x |1 y 9", "3<C-a>", "x |4 y 9"),
            ("|a 9", "<C-a>", "a 1|0"),
            ("|a, b, c", "dt,", "|, b, c"),
            ("|a, b, c", "df,", "| b, c"),
            ("|int f() {\na;\n}", "=G", "|int f() {\n    a;\n}"),
            ("{\n  |a;\n  b;\n}", "di{", "{\n|}"),
            ("a <b>x|y</b>", "dit", "a <b>|</b>"),
            ("|a\nb\n\nc", "dap", "|c"),
            ("|foo x foo", "dfo", "|o x foo"),
            ("|a b c", "wyiwbP", "|ba b c"),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn inserting() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|b", "ia<Esc>", "|ab"),
            ("|a", "ab<Esc>", "a|b"),
            ("  |a", "Ix<Esc>", "  |xa"),
            ("|a", "Ab<Esc>", "a|b"),
            ("|a", "ob<Esc>", "a\n|b"),
            ("  |a", "Ob<Esc>", "  |b\n  a"),
            ("|x", "3iab<Esc>", "abaab|bx".replace("abaab|b", "ababa|b").as_str()),
            ("|abc", "Rxy<Esc>", "x|yc"),
            ("|a b", "iab cd<C-w>e<Esc>", "ab |ea b"),
            ("|{", "A<CR>a;<Esc>", "{\n    a|;"),
            ("a|b", "a<Esc>gix<Esc>", "ab|x"),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn again() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|a b c d", "dw.", "|c d"),
            ("|a b c d", "cwx<Esc>w.", "x |x c d"),
            ("|a\nb", "Ax<Esc>j.", "ax\nb|x"),
            ("|a\nb\nc", "dd.", "|c"),
            ("|a b", "ix<Esc>u", "|a b"),
            ("|a b c", "dwu", "|a b c"),
            ("|a b c", "dwu<C-r>", "|b c"),
            ("|a\na\na", "qqAx<Esc>jq2@q", "ax\nax\na|x"),
            ("|a b c", "xx..", "| c".replace("| c", "|c").as_str()),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn visual() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|foo bar", "ved", "| bar"),
            ("|foo bar", "vey$p", "foo ba|foo".replace("ba|foo", "barfo|o").as_str()),
            ("a\n|b\nc\nd", "Vjd", "a\n|d"),
            ("|abc\nabc", "<C-v>jd", "|bc\nbc"),
            ("|abc\nabc", "<C-v>jIx<Esc>", "|xabc\nxabc"),
            ("|abc\na", "<C-v>j$Ax<Esc>", "abc|x\nax"),
            ("|abc\nabc", "<C-v>jlcx<Esc>", "|xc\nxc"),
            ("f(a|b)", "vi(d", "f(|)"),
            ("|foo", "viwUgvu", "|foo"),
            ("|foo", "vlrx", "|xxo"),
            ("|a\nb", "Vj>", "    |a\n    b"),
            ("a |b c", "yiwwviwp", "a b |b"),
            ("|a b\nc d", "<C-v>jyP", "|aa b\ncc d"),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn the_command_line() {
        let mut wrong = vec![];
        for (s, k, want) in [
            ("|a\nb\nc", ":3<CR>", "a\nb\n|c"),
            ("|foo foo\nfoo", ":s/foo/x<CR>", "|x foo\nfoo"),
            ("|foo foo\nfoo", ":%s/foo/x/g<CR>", "x x\n|x"),
            ("|a1 b2", ":s/\\(\\w\\)\\(\\d\\)/\\2\\1/g<CR>", "|1a 2b"),
            ("|a\nb\nc", ":2,3d<CR>", "|a"),
            ("|a\nb\nc", ":g/b/d<CR>", "a\n|c"),
            ("|a\nb", ":%norm Ax<CR>", "ax\nb|x"),
            ("|b\na", ":sort<CR>", "|a\nb"),
            ("|a\nb\nc", "Vj:s/$/;/<CR>", "a;\n|b;\nc"),
            ("|a b c", "d/c<CR>", "|c"),
            ("|a\nb\nc", "Vj:d<CR>", "|c"),
        ] {
            let got = vi(s, k);
            if got != want {
                wrong.push(format!("{s:?} {k}: {got:?}, not {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        let (mut v, mut t) = (Vim { commands: vec![("write", 1, "file.save"), ("wq", 2, "file.save file.close")], maps: vec![("\\cb", ":w<CR>")], ..Vim::default() }, text("|a"));
        run(&mut v, &mut t, ":w<CR>:wq<CR>\\cb:zz<CR>gd");
        assert_eq!(v.take_asks(), [Ask::Run("file.save"), Ask::Run("file.save"), Ask::Run("file.close"), Ask::Run("file.save"), Ask::Say("Not a command here: zz".into()), Ask::Run("edit.definition")]);
    }

    #[test]
    fn registers() {
        assert_eq!(vi("|a b", "\"xyiww\"yyiw\"xP"), "a |ab");
        assert_eq!(vi("|a\nb", "yyjdd\"0p"), "a\n|a");
        let (mut v, mut t) = (Vim::default(), text("|a b"));
        run(&mut v, &mut t, "\"+yiw\"+p");
        assert_eq!(v.take_asks(), [Ask::Copy("a".into()), Ask::Paste(false)]);
        v.put_text("zz", false, &mut t);
        assert_eq!(show(&t), "az|z b");
    }

    #[test]
    fn nothing_falls_over() {
        let all: Vec<&str> = "d c y > < = g i a w W b e ( ) { } [ ] \" ' ` % $ 0 ^ j k h l x X p P o O I A v V <C-v> <Esc> <Esc> <Esc> . u <C-r> J ~ r R f t ; , G H L M n N * # 2 3 5 q @ m z : / <CR> s S D C Y <C-a> <C-d> <BS> t <Space> é U + - _ | &".split(' ').collect();
        let mut seed = 11u32;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        let first = "int f(a) {\n    if (é) {\n\tx = \"漢 {\";\n    }\n}\n\n// end 12 <b>x</b>";
        let (mut v, mut t) = (Vim::default(), Text::new(first, Lang::C));
        for _ in 0..40_000 {
            let k = all[random(all.len())];
            if !v.key(k, &mut t) && matches!(v.mode, Mode::Insert | Mode::Replace) {
                if k.chars().count() == 1 { t.type_in(k) } else { t.delete(To::Left) }
            }
            v.selection(&t);
            v.take_asks();
            if t.count() > 40 || t.all().len() > 2000 {
                t.replace_all(first);
                v.registers.clear();
            }
        }
    }
}
