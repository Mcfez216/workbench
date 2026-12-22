//! What the Rust compiler knows about who owns what, read from the form it
//! works on itself (MIR, `rustc --emit=mir`). There every value has a place
//! (_1, _2, …), and each step says where it is in your file:
//!
//! ```text
//! let _2: std::string::String;     // in scope 1 at a.rs:13:9: 13:10
//! debug t => _2;                   // in scope 2 at a.rs:13:9: 13:10
//! _2 = move _1;                    // scope 1 at a.rs:13:13: 13:14
//! drop(_2) -> [return: bb4, unwind continue]; // scope 0 at a.rs:20:1: 20:2
//! ```
//!
//! [`functions`] reads that, and [`Function::story`] says it in words, with
//! what each variable has on each line.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

type Local = u32;

/// A piece of your file
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Span {
    line: u32,
    col: u32,
    end_line: u32,
    end_col: u32,
}

/// One step of a function
#[derive(Debug)]
struct Step {
    /// None: in someone else's macro (println!)
    at: Option<Span>,
    /// What it's stored in, and if that's all of it
    into: Option<(Local, bool)>,
    /// The rest of it, without what's in quotes
    does: String,
    uses: Vec<Use>,
    kind: Kind,
}
impl Step {
    /// The line it's on, if it says something about that line. The end of an
    /// `if` has the position of all of it, for one.
    fn line(&self) -> Option<u32> {
        self.at.filter(|a| a.line == a.end_line || self.kind == Kind::Call || !self.uses.is_empty()).map(|a| a.line)
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Plain,
    Call,
    Live,
    Dead,
    Drop,
}

/// A place that's read
#[derive(Debug)]
struct Use {
    local: Local,
    how: How,
    /// Not a part of it
    whole: bool,
    /// What it points at, not it
    through: bool,
}
#[derive(Debug, PartialEq, Clone, Copy)]
enum How {
    Move,
    Copy,
    Borrow,
    BorrowMut,
    Look,
}

#[derive(Debug, Default)]
struct Block {
    steps: Vec<Step>,
    next: Vec<usize>,
    /// What happens after a panic
    cleanup: bool,
}

struct Variable {
    name: String,
    of: String,
    local: Local,
    at: Span,
    argument: bool,
}

pub struct Function {
    name: String,
    variables: Vec<Variable>,
    types: HashMap<Local, String>,
    /// Signatures of what it calls, by block
    signatures: HashMap<usize, String>,
    blocks: Vec<Block>,
}

/// Each function that has something in `file`
pub fn functions(mir: &str, file: &Path, root: &Path, source: &str) -> Vec<Function> {
    let mut all = vec![];
    let mut lines = mir.lines();
    while let Some(l) = lines.next() {
        if let Some(head) = l.strip_prefix("fn ").filter(|h| h.ends_with('{')) {
            let body: Vec<&str> = lines.by_ref().take_while(|l| *l != "}").collect();
            all.extend(read(head, &body, file, root, source));
        }
    }
    all
}

/// `…; // in scope 1 at src/a.rs:13:9: 13:10`: (the step, its place if that's
/// in `file`)
fn placed<'a>(line: &'a str, file: &Path, root: &Path) -> (&'a str, Option<Span>) {
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?);?\s*//.* scope [0-9]+ at (.+?):([0-9]+):([0-9]+): ([0-9]+):([0-9]+)$").unwrap());
    let Some(m) = AT.captures(line) else {
        // or nowhere: "at no-location"
        return (line.split("// scope ").next().unwrap_or(line).trim().trim_end_matches(';'), None);
    };
    let n = |i: usize| m[i].parse().unwrap_or(0);
    let mine = crate::paths::tidy(&root.join(&m[2])) == file;
    (m.get(1).unwrap().as_str().trim(), mine.then(|| Span { line: n(3), col: n(4), end_line: n(5), end_col: n(6) }))
}

/// The text there, when it's on one line. (rustc counts characters.)
fn text_at(source: &[&str], at: Span) -> String {
    let line = source.get(at.line as usize - 1).copied().unwrap_or_default();
    let end = if at.line == at.end_line { at.end_col as usize } else { usize::MAX };
    line.chars().skip(at.col as usize - 1).take(end.saturating_sub(at.col as usize)).collect()
}

fn read(head: &str, body: &[&str], file: &Path, root: &Path, source: &str) -> Option<Function> {
    static DECLARED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^let (?:mut )?_([0-9]+): (.*)$").unwrap());
    static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^debug (\S+) => _([0-9]+)$").unwrap());
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^bb([0-9]+)( \(cleanup\))?: \{$").unwrap());
    static ARGUMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b_([0-9]+): ").unwrap());
    let source: Vec<&str> = source.lines().collect();
    let mut f = Function { name: head[..head.find("(_").or(head.find("()"))?].into(), variables: vec![], types: HashMap::new(), signatures: HashMap::new(), blocks: vec![] };
    // the arguments' types: from each _1: to the next
    let arguments = &head[f.name.len() + 1..head.rfind(") -> ").unwrap_or(head.len())];
    let starts: Vec<_> = ARGUMENT.captures_iter(arguments).map(|m| (m[1].parse().unwrap_or(0), m.get(0).unwrap())).collect();
    for (i, (local, m)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(arguments.len(), |n| n.1.start());
        f.types.insert(*local, arguments[m.end()..end].trim_end_matches([',', ' ']).into());
    }
    let mut block = None;
    for line in body {
        let trimmed = line.trim();
        if let Some(sig) = trimmed.strip_prefix("// + const_: Const { ty: ") {
            if let Some(b) = block
                && sig.contains("fn(")
            {
                f.signatures.insert(b, sig.into());
            }
            continue;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        if let Some(m) = BLOCK.captures(trimmed) {
            let n: usize = m[1].parse().ok()?;
            f.blocks.resize_with(f.blocks.len().max(n + 1), Block::default);
            f.blocks[n].cleanup = m.get(2).is_some();
            block = Some(n);
            continue;
        }
        let (step, at) = placed(line, file, root);
        if let Some(b) = block {
            if !step.is_empty() && step != "}" {
                let b = &mut f.blocks[b];
                if let Some((_, to)) = without_quotes(step).rsplit_once(" -> ") {
                    b.next = targets(to);
                }
                b.steps.extend(one_step(step, at));
            }
        } else if let Some(m) = DECLARED.captures(step) {
            f.types.insert(m[1].parse().ok()?, m[2].into());
        } else if let (Some(m), Some(at)) = (NAMED.captures(step), at) {
            // not one the compiler or a macro made up: its name is there
            let there = text_at(&source, at);
            let local = m[2].parse().ok()?;
            if there.ends_with(&m[1]) && !f.variables.iter().any(|v| v.local == local) {
                f.variables.push(Variable { name: m[1].into(), of: String::new(), local, at, argument: starts.iter().any(|s| s.0 == local) });
            }
        }
    }
    // what follows a panic isn't shown, and `unreachable` is never reached
    let cleanup: Vec<bool> = f.blocks.iter().map(|b| b.cleanup || b.steps.last().is_some_and(|s| s.does == "unreachable")).collect();
    for b in &mut f.blocks {
        b.next.retain(|n| cleanup.get(*n) == Some(&false));
    }
    f.variables.retain(|v| f.types.contains_key(&v.local));
    for v in &mut f.variables {
        v.of = short_type(&f.types[&v.local]);
    }
    f.variables.sort_by_key(|v| (v.at, v.local));
    (!f.variables.is_empty()).then_some(f)
}

fn targets(to: &str) -> Vec<usize> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bbb([0-9]+)\b").unwrap());
    BLOCK.captures_iter(to).filter_map(|m| m[1].parse().ok()).collect()
}

fn without_quotes(s: &str) -> String {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""(?:\\.|[^"\\])*"|'(?:\\[^']+|[^'\\])'"#).unwrap());
    QUOTED.replace_all(s, "\"\"").into_owned()
}

fn one_step(step: &str, at: Option<Span>) -> Option<Step> {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\b(move|copy) |(&(?:mut |raw mut |raw const |fake shallow |fake )?))?([(*]*)_([0-9]+)\b").unwrap());
    static STORED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([(*]*)_([0-9]+)\b(.*?) = (.*)$").unwrap());
    let step = without_quotes(step);
    let only = |of: &str| step.strip_prefix(of).and_then(|r| r.split(')').next()?.trim_start_matches('_').parse().ok());
    let plain = |local, kind| Some(Step { at, into: Some((local, true)), does: String::new(), uses: vec![], kind });
    if let Some(l) = only("StorageLive(") {
        return plain(l, Kind::Live);
    }
    if let Some(l) = only("StorageDead(") {
        return plain(l, Kind::Dead);
    }
    if let Some(what) = step.strip_prefix("drop(") {
        let m = PLACE.captures(what)?;
        return Some(Step { at, into: Some((m[4].parse().ok()?, m[3].is_empty())), does: String::new(), uses: vec![], kind: Kind::Drop });
    }
    let (into, does) = match STORED.captures(&step) {
        Some(m) => (Some((m[2].parse().ok()?, m[1].is_empty() && m[3].is_empty())), m[4].to_string()),
        None => (None, step.clone()),
    };
    let kind = if into.is_some() && does.contains(" -> ") { Kind::Call } else { Kind::Plain };
    let does = if kind == Kind::Call { does.rsplit_once(" -> ").map(|d| d.0.to_string()).unwrap_or(does) } else { does };
    let uses = PLACE.captures_iter(&does).filter_map(|m| {
        let how = match (m.get(1).map(|m| m.as_str()), m.get(2).map(|m| m.as_str().trim())) {
            (Some("move"), _) => How::Move,
            (Some(_), _) => How::Copy,
            (_, Some("&mut" | "&raw mut")) => How::BorrowMut,
            (_, Some("&" | "&raw const")) => How::Borrow,
            _ => How::Look,
        };
        Some(Use { local: m[4].parse().ok()?, how, whole: m[3].is_empty(), through: m[3].contains('*') })
    });
    let uses = uses.collect();
    Some(Step { at, into, does, uses, kind })
}

/// std::vec::Vec<std::string::String> is Vec<String> to you
fn short_type(t: &str) -> String {
    static PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:[A-Za-z_][A-Za-z0-9_]*::)+").unwrap());
    static CLOSURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{closure@[^}]*\}").unwrap());
    CLOSURE.replace_all(&PATH.replace_all(t, ""), "closure").into_owned()
}

/// `<Vec<i32> as Deref>::deref(move _1)`: deref. The last name before what's
/// in the brackets.
fn called(does: &str) -> String {
    let (mut depth, mut name, mut before, mut next) = (0, String::new(), ' ', false);
    for c in does.chars() {
        match c {
            '<' => depth += 1,
            '>' if before != '-' => depth -= 1,
            '(' if depth == 0 => break,
            ' ' | '{' if depth == 0 => break,
            // drop::<String>(…): what's in the <> isn't the next name
            ':' if depth == 0 => next = true,
            c if depth == 0 => {
                if std::mem::take(&mut next) {
                    name.clear();
                }
                name.push(c);
            }
            _ => {}
        }
        before = c;
    }
    name
}

// ---- in words ---------------------------------------------------------------

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Story {
    pub name: String,
    pub line: u32,
    pub end: u32,
    pub variables: Vec<Lane>,
    pub events: Vec<Event>,
}

/// A variable, line by line
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Lane {
    pub name: String,
    #[serde(rename = "type")]
    of: String,
    /// owner, copy, shared (a &) or exclusive (a &mut)
    pub kind: &'static str,
    line: u32,
    /// Where that changes. Only these: a line that isn't here is like the one
    /// before.
    pub states: BTreeMap<u32, State>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct State {
    /// owned, moved, partly, maybe (it depends on the way there), or "" when
    /// it isn't in use
    pub has: &'static str,
    /// shared, exclusive, or "": what the variables in `by` have
    #[serde(skip_serializing_if = "str::is_empty")]
    pub lent: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    pub line: u32,
    pub col: u32,
    /// Its place in `variables`
    pub variable: usize,
    /// created, moved, partly, borrowed, exclusive, copied, cloned, replaced, dropped
    pub kind: &'static str,
    pub text: String,
}

/// What a variable has, as bits: which are possible there
const NONE: u8 = 1;
const OWNED: u8 = 2;
const MOVED: u8 = 4;
const PARTLY: u8 = 8;

/// Where a value or a borrow goes
enum To {
    Variable(String),
    /// A struct, a tuple, a closure…: its variable
    Within(String),
    Function(String),
    /// A closure that's given to it
    Closure(String),
    Macro,
    ForLoop,
    Caller,
    Somewhere,
}

impl Function {
    fn steps(&self) -> impl Iterator<Item = &Step> {
        self.blocks.iter().filter(|b| !b.cleanup).flat_map(|b| &b.steps)
    }
    fn variable(&self, local: Local) -> Option<(usize, &Variable)> {
        self.variables.iter().enumerate().find(|(_, v)| v.local == local)
    }

    /// owner, copy, shared or exclusive
    fn kind(&self, v: &Variable) -> &'static str {
        let t = &self.types[&v.local];
        if t.starts_with("&mut ") || t.starts_with('&') && t.split_once(' ').is_some_and(|(a, b)| a.starts_with("&'") && b.starts_with("mut ")) {
            return "exclusive";
        }
        if t.starts_with('&') {
            return "shared";
        }
        // cleaning up after a panic counts: a value that's always given away
        // is dropped only there
        let steps = || self.blocks.iter().flat_map(|b| &b.steps);
        let owns = steps().any(|s| s.kind == Kind::Drop && s.into.is_some_and(|i| i.0 == v.local) || s.uses.iter().any(|u| u.local == v.local && u.how == How::Move));
        if owns { "owner" } else { "copy" }
    }

    pub fn story(&self, source: &str) -> Story {
        let source: Vec<&str> = source.lines().collect();
        let kinds: Vec<_> = self.variables.iter().map(|v| self.kind(v)).collect();
        let mut events = self.events(&source, &kinds);
        events.sort();
        events.dedup_by(|b, a| (a.line, a.variable, a.kind, &a.text) == (b.line, b.variable, b.kind, &b.text));
        let states = self.states(&kinds);
        let ends = self.steps().filter_map(|s| s.at).flat_map(|s| [s.line, s.end_line]);
        let all: Vec<u32> = ends.chain(self.variables.iter().map(|v| v.at.line)).collect();
        let lanes = self.variables.iter().zip(&kinds).zip(states).map(|((v, kind), states)| Lane { name: v.name.clone(), of: v.of.clone(), kind, line: v.at.line, states });
        Story { name: self.title(&source), line: all.iter().copied().min().unwrap_or(1), end: all.iter().copied().max().unwrap_or(1), variables: lanes.collect(), events }
    }

    /// Shelf::add, and not <impl at src/a.rs:5:1: 5:10>::add
    fn title(&self, source: &[&str]) -> String {
        static IMPL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<impl at [^>]*?:([0-9]+):[0-9]+: [^>]*>::").unwrap());
        let whose = |m: &regex::Captures| {
            let line = m[1].parse::<usize>().ok().and_then(|n| source.get(n - 1)).copied().unwrap_or_default().trim_end_matches(['{', ' ']);
            // impl Trait for Type, impl<T> Type<T>
            let of = line.rsplit_once(" for ").map(|l| l.1).or(line.split_once(' ').map(|l| l.1)).unwrap_or_default();
            format!("{}::", of.split(['<', ' ']).next().unwrap_or_default())
        };
        let name = IMPL.replace(&self.name, whose).into_owned();
        match name.split_once("::{closure#") {
            Some((of, _)) => format!("a closure in {of}"),
            None => name,
        }
    }

    /// Where what's put in a temporary place ends up. `at`: the step that put
    /// it there.
    fn follow(&self, step: &Step, source: &[&str], mut within: bool, mut closure: bool, depth: u32) -> To {
        let Some((into, _)) = step.into else { return To::Somewhere };
        if let Some((_, v)) = self.variable(into) {
            return if within { To::Within(v.name.clone()) } else { To::Variable(v.name.clone()) };
        }
        if into == 0 {
            return To::Caller;
        }
        let next = self.steps().find(|s| !std::ptr::eq(*s, step) && s.kind != Kind::Drop && s.uses.iter().any(|u| u.local == into));
        let Some(next) = next.filter(|_| depth < 12) else { return To::Somewhere };
        let Some(at) = next.at else { return To::Macro };
        if next.kind == Kind::Call {
            let name = called(&next.does);
            let written = text_at(source, at);
            let on_more_lines = at.line != at.end_line;
            return match name.as_str() {
                "into_iter" if !written.contains("into_iter") && !on_more_lines => To::ForLoop,
                n if n.starts_with("new_") && next.does.contains("fmt::rt::Argument") => To::Macro,
                // the compiler's own doing: `&s` for a &str, and such
                "deref" | "deref_mut" | "index" | "index_mut" if !written.contains("deref") => self.follow(next, source, within, closure, depth + 1),
                _ if closure => To::Closure(name),
                n if written.contains(n) || on_more_lines => To::Function(name),
                _ => To::Somewhere,
            };
        }
        let moved = ["move ", "copy ", "&"].iter().any(|p| next.does.starts_with(p));
        within |= !moved;
        closure |= next.does.starts_with("{closure");
        self.follow(next, source, within, closure, depth + 1)
    }

    fn events(&self, source: &[&str], kinds: &[&'static str]) -> Vec<Event> {
        let mut events = vec![];
        let borrowed = self.borrowed_from();
        let mut say = |at: Span, variable: usize, kind: &'static str, text: String| events.push(Event { line: at.line, col: at.col, variable, kind, text });
        let mut created = HashSet::new();
        for (i, v) in self.variables.iter().enumerate().filter(|(_, v)| v.argument) {
            created.insert(v.local);
            let text = match kinds[i] {
                "shared" => format!("{} is lent by the caller, to look at", q(&v.name)),
                "exclusive" => format!("{} is lent by the caller, who lets this function change it", q(&v.name)),
                "owner" => format!("{} comes from the caller: this function owns it now", q(&v.name)),
                _ => format!("{} is a copy of what the caller has", q(&v.name)),
            };
            say(v.at, i, "created", text);
        }
        for (b, block) in self.blocks.iter().enumerate().filter(|(_, b)| !b.cleanup) {
            for step in &block.steps {
                let Some(at) = step.at else { continue };
                if step.kind == Kind::Drop {
                    let Some((i, v)) = step.into.and_then(|(l, whole)| self.variable(l).filter(|_| whole || !self.types[&l].starts_with('&'))) else { continue };
                    let whole = step.into.is_some_and(|i| i.1);
                    // `x = new` drops what x had
                    let replaced = block.next.iter().any(|n| self.blocks[*n].steps.iter().take(4).any(|s| s.kind == Kind::Plain && s.into == Some((v.local, true))));
                    let name = q(&v.name);
                    let text = match (replaced, whole, self.sometimes(b)) {
                        (true, ..) => format!("The value {name} had is dropped, and the new one takes its place"),
                        (_, false, _) => format!("What's left of {name} is dropped here"),
                        (_, _, true) => format!("{name} is dropped here if it still has its value"),
                        _ => format!("{name} is dropped here: what it owned is freed"),
                    };
                    say(at, i, if replaced { "replaced" } else { "dropped" }, text);
                    continue;
                }
                if matches!(step.kind, Kind::Live | Kind::Dead) {
                    continue;
                }
                for u in &step.uses {
                    let Some((i, v)) = self.variable(u.local) else { continue };
                    if u.through {
                        if let (How::BorrowMut, "exclusive", To::Function(n)) = (u.how, kinds[i], self.follow(step, source, false, false, 0)) {
                            say(at, i, "exclusive", format!("{} changes what {} points at", q(&format!("{n}()")), q(&v.name)));
                        }
                        continue;
                    }
                    self.used(step, u, i, v, kinds[i], source, at, &mut say);
                }
                if let Some((i, v)) = step.into.filter(|i| i.1).and_then(|(l, _)| self.variable(l)) {
                    let first = created.insert(v.local);
                    let (name, of) = (q(&v.name), &v.of);
                    let from = borrowed.get(&v.local).map(|b| b.iter().map(|b| q(&self.variables[b.0].name)).collect::<Vec<_>>().join(" and ")).unwrap_or_default();
                    let text = match (kinds[i], first) {
                        ("owner", true) => format!("{name} gets a value, and owns it ({} {of})", if of.starts_with(['A', 'E', 'I', 'O']) { "an" } else { "a" }),
                        ("owner", false) => format!("{name} gets its value here"),
                        ("shared", _) if from.is_empty() => format!("{name} is a reference ({of}): it owns nothing"),
                        ("shared", _) => format!("{name} borrows {from}, to look at"),
                        ("exclusive", _) if from.is_empty() => format!("{name} is a reference that may change what it points at"),
                        ("exclusive", _) => format!("{name} borrows {from}, and may change it"),
                        (_, true) => format!("{name} gets a value ({of}). This type is copied, not moved"),
                        _ => continue,
                    };
                    let at = if first { v.at } else { at };
                    say(at, i, "created", text);
                }
            }
        }
        events
    }

    /// A step that does something with a variable
    #[allow(clippy::too_many_arguments)]
    fn used(&self, step: &Step, u: &Use, i: usize, v: &Variable, kind: &str, source: &[&str], at: Span, say: &mut impl FnMut(Span, usize, &'static str, String)) {
        let name = q(&v.name);
        let direct = ["move ", "copy ", "&"].iter().any(|p| step.does.starts_with(p));
        let to = || match step.kind {
            Kind::Call => To::Function(called(&step.does)),
            _ => self.follow(step, source, !direct, step.does.starts_with("{closure"), 0),
        };
        match u.how {
            How::Move if kind == "owner" => {
                let inside = !u.whole && step.does.contains(" as ");
                let what = if inside { format!("What's inside {name}") } else if u.whole { name.clone() } else { Some(text_at(source, at)).filter(|t| t.starts_with(&v.name)).map_or(format!("A part of {name}"), |t| q(&t)) };
                let went = match to() {
                    To::Variable(n) => format!("moves to {}", q(&n)),
                    To::Within(n) => format!("moves into {}", q(&n)),
                    To::Function(n) if n == "drop" => "is given to `drop()`, which frees it".into(),
                    To::Function(n) => format!("moves into {}, which owns it now", q(&format!("{n}()"))),
                    To::ForLoop => "moves into the `for` loop, which uses it up".into(),
                    To::Caller => "goes back to the caller, who owns it now".into(),
                    To::Closure(n) => format!("moves into the closure for {}, which owns it now", q(&format!("{n}()"))),
                    To::Macro => format!("moves into {}, which takes it", macro_at(source, at)),
                    To::Somewhere => "moves away here".into(),
                };
                let after = match (u.whole, to()) {
                    (_, To::Caller) => String::new(),
                    (true, _) => format!(". {name} can't be used after this"),
                    _ if inside => format!(". {name} as a whole can't be used after this"),
                    (false, _) => format!(". The rest of {name} can still be used, but not {name} as a whole"),
                };
                say(at, i, if u.whole { "moved" } else { "partly" }, format!("{what} {went}{after}"));
            }
            How::Copy if kind == "copy" && u.whole => {
                if let To::Variable(n) = to() {
                    say(at, i, "copied", format!("{name} is copied to {}: both can be used", q(&n)));
                }
            }
            How::Borrow | How::BorrowMut if kind == "owner" || kind == "copy" => {
                let change = u.how == How::BorrowMut;
                let does = if change { "borrows it, and may change it" } else { "borrows it, to look at" };
                let text = match to() {
                    To::Function(n) if n == "clone" && v.of.contains("Rc<") || n == "clone" && v.of.contains("Arc<") => return say(at, i, "cloned", format!("{name} gets one more owner: `clone()` counts one up, and copies nothing")),
                    To::Function(n) if n == "clone" => return say(at, i, "cloned", format!("{name} is cloned: a second value, and {name} keeps its own")),
                    To::Function(n) => format!("{} {does}", q(&format!("{n}()"))),
                    To::Closure(n) => format!("The closure for {} {does}", q(&format!("{n}()"))),
                    To::Variable(n) | To::Within(n) if change => format!("{name} is lent to {0}, which may change it: hands off {name} until {0} is done", q(&n)),
                    To::Variable(n) | To::Within(n) => format!("{name} is lent to {}: it can be read, not changed or moved", q(&n)),
                    // numbers printed: not worth a word
                    To::Macro if kind == "copy" => return,
                    To::Macro => format!("{} borrows it, to print or look at", macro_at(source, at)),
                    To::ForLoop => format!("The `for` loop {does}"),
                    _ => format!("{name} is borrowed for a moment{}", if change { ", to change it" } else { "" }),
                };
                say(at, i, if change { "exclusive" } else { "borrowed" }, text);
            }
            _ => {}
        }
    }

    /// Only reached when a note the compiler keeps says so: is the value still
    /// there? (A bool that's only ever set to true or false.)
    fn sometimes(&self, block: usize) -> bool {
        let mut before = self.blocks.iter().enumerate().filter(|(_, b)| !b.cleanup && b.next.contains(&block));
        before.any(|(_, b)| {
            let Some(asked) = b.steps.last().filter(|s| s.does.starts_with("switchInt(copy")).and_then(|s| s.uses.first()) else { return false };
            let mut set = self.steps().filter(|s| s.kind == Kind::Plain && s.into == Some((asked.local, true))).peekable();
            set.peek().is_some() && set.all(|s| s.does == "const true" || s.does == "const false")
        })
    }

    /// Which variables each place has something borrowed from: (its number, to
    /// change it). What a function gives back is borrowed from what went in
    /// with the same lifetime.
    fn borrowed_from(&self) -> HashMap<Local, BTreeSet<(usize, bool)>> {
        let mut known: HashMap<Local, BTreeSet<(usize, bool)>> = HashMap::new();
        loop {
            let before: usize = known.values().map(BTreeSet::len).sum();
            for (b, block) in self.blocks.iter().enumerate().filter(|(_, b)| !b.cleanup) {
                for s in block.steps.iter().filter(|s| matches!(s.kind, Kind::Plain | Kind::Call)) {
                    let Some((into, _)) = s.into else { continue };
                    if !self.types.get(&into).is_some_and(|t| t.contains('&') || t.contains('\'')) {
                        continue;
                    }
                    let linked = (s.kind == Kind::Call).then(|| linked(self.signatures.get(&b)?)).flatten();
                    let mut found = BTreeSet::new();
                    for (n, u) in s.uses.iter().enumerate() {
                        if linked.as_ref().is_some_and(|l| l.get(n) == Some(&false)) {
                            continue;
                        }
                        match (self.variable(u.local), u.how) {
                            (Some((i, _)), How::Borrow | How::BorrowMut) if !u.through => {
                                found.insert((i, u.how == How::BorrowMut));
                            }
                            _ => found.extend(known.get(&u.local).into_iter().flatten()),
                        }
                    }
                    if !found.is_empty() {
                        known.entry(into).or_default().extend(found);
                    }
                }
            }
            if known.values().map(BTreeSet::len).sum::<usize>() == before {
                return known;
            }
        }
    }

    /// Follow every way through the function, to where nothing new comes
    fn states(&self, kinds: &[&'static str]) -> Vec<BTreeMap<u32, State>> {
        let n = self.variables.len();
        let start: Vec<u8> = self.variables.iter().map(|v| if v.argument { OWNED } else { NONE }).collect();
        let change = |state: &mut Vec<u8>, s: &Step| {
            for u in s.uses.iter().filter(|u| u.how == How::Move && !u.through) {
                if let Some((i, _)) = self.variable(u.local) {
                    state[i] = if u.whole { MOVED } else { PARTLY };
                }
            }
            if let Some((i, _)) = s.into.filter(|i| i.1).and_then(|(l, _)| self.variable(l)) {
                state[i] = if matches!(s.kind, Kind::Plain | Kind::Call) { OWNED } else { NONE };
            }
        };
        let mut entry: Vec<Option<Vec<u8>>> = vec![None; self.blocks.len()];
        let mut todo = vec![0];
        if let Some(first) = entry.first_mut() {
            *first = Some(start);
        }
        while let Some(b) = todo.pop() {
            let Some(mut state) = entry.get(b).cloned().flatten() else { continue };
            for s in &self.blocks[b].steps {
                change(&mut state, s);
            }
            for next in &self.blocks[b].next {
                let old = entry[*next].get_or_insert_with(|| vec![0; n]);
                let new: Vec<u8> = old.iter().zip(&state).map(|(a, b)| a | b).collect();
                if *old != new {
                    *old = new;
                    todo.push(*next);
                }
            }
        }
        // the other way: what will still be read
        let read = |s: &Step| -> Vec<Local> {
            let part = s.into.filter(|i| !i.1 && s.kind != Kind::Drop).map(|i| i.0);
            s.uses.iter().map(|u| u.local).chain(part).collect()
        };
        let back = |live: &mut HashSet<Local>, s: &Step| {
            if let Some((l, true)) = s.into.filter(|_| s.kind != Kind::Drop) {
                live.remove(&l);
            }
            live.extend(read(s));
        };
        let mut needed: Vec<HashSet<Local>> = vec![HashSet::new(); self.blocks.len()];
        loop {
            let mut changed = false;
            for b in (0..self.blocks.len()).rev().filter(|b| !self.blocks[*b].cleanup) {
                let mut live: HashSet<Local> = self.blocks[b].next.iter().flat_map(|n| needed[*n].iter().copied()).collect();
                for s in self.blocks[b].steps.iter().rev() {
                    back(&mut live, s);
                }
                if live.len() != needed[b].len() {
                    needed[b] = live;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // where it goes from one line to another: what's true then
        let loans = self.borrowed_from();
        let lines = self.lines();
        let first_lines = self.first_lines(&lines);
        let mut has: Vec<BTreeMap<u32, u8>> = vec![BTreeMap::new(); n];
        let mut lent: Vec<BTreeMap<u32, BTreeSet<(String, bool)>>> = vec![BTreeMap::new(); n];
        let mut seen: BTreeSet<u32> = BTreeSet::new();
        for (b, block) in self.blocks.iter().enumerate() {
            let Some(mut state) = entry[b].clone() else { continue };
            // what's needed after each step
            let mut live: HashSet<Local> = block.next.iter().flat_map(|n| needed[*n].iter().copied()).collect();
            let mut after = vec![HashSet::new(); block.steps.len()];
            for (i, s) in block.steps.iter().enumerate().rev() {
                after[i] = live.clone();
                back(&mut live, s);
            }
            for (i, s) in block.steps.iter().enumerate() {
                change(&mut state, s);
                let Some(line) = lines[b][i] else { continue };
                let next: BTreeSet<u32> = match lines[b].get(i + 1).copied().flatten() {
                    Some(l) => BTreeSet::from([l]),
                    None => block.next.iter().flat_map(|n| first_lines[*n].iter().copied()).collect(),
                };
                let on: Vec<u32> = next.into_iter().filter(|l| *l != line).collect();
                let last = block.next.is_empty() && i + 1 == block.steps.len();
                if on.is_empty() && !last {
                    continue;
                }
                seen.insert(line);
                for (v, var) in self.variables.iter().enumerate() {
                    let reference = matches!(kinds[v], "shared" | "exclusive");
                    if reference {
                        // a reference counts until it's used for the last time
                        let used = after[i].contains(&var.local) && state[v] & OWNED != 0;
                        for l in on.iter().chain([&line]).filter(|_| used) {
                            *has[v].entry(*l).or_default() |= OWNED;
                        }
                    } else {
                        *has[v].entry(line).or_default() |= state[v];
                    }
                }
                for holder in &after[i] {
                    for (v, change) in loans.get(holder).into_iter().flatten() {
                        let by = self.variable(*holder).map(|h| h.1.name.clone()).unwrap_or_default();
                        if self.variable(*holder).is_none_or(|h| h.0 != *v) {
                            for l in on.iter().chain([&line]) {
                                lent[*v].entry(*l).or_default().insert((by.clone(), *change));
                            }
                        }
                    }
                }
            }
        }
        (0..n).map(|v| self.by_line(v, kinds[v], &seen, &has[v], &lent[v])).collect()
    }

    fn by_line(&self, v: usize, kind: &str, seen: &BTreeSet<u32>, has: &BTreeMap<u32, u8>, lent: &BTreeMap<u32, BTreeSet<(String, bool)>>) -> BTreeMap<u32, State> {
        let mut states: BTreeMap<u32, State> = BTreeMap::new();
        let from = self.variables[v].at.line;
        for line in seen.iter().chain(has.keys()).chain([&from]).copied().collect::<BTreeSet<u32>>() {
            let bits = has.get(&line).copied().unwrap_or(if line == from { OWNED } else { NONE });
            let bits = if line == from && bits == NONE { OWNED } else { bits & !NONE };
            let mut state = State {
                has: match bits {
                    _ if line < from => "",
                    0 => "",
                    OWNED => "owned",
                    MOVED => "moved",
                    b if b & OWNED == 0 => "partly",
                    b if b & MOVED == 0 && b & PARTLY != 0 => "partly",
                    _ => "maybe",
                },
                ..State::default()
            };
            if let Some(by) = lent.get(&line).filter(|_| !matches!(state.has, "" | "moved") && matches!(kind, "owner" | "copy")) {
                state.lent = if by.iter().any(|b| b.1) { "exclusive" } else { "shared" };
                state.by = by.iter().map(|b| b.0.clone()).filter(|n| !n.is_empty()).collect::<BTreeSet<_>>().into_iter().collect();
            }
            states.insert(line, state);
        }
        states
    }

    /// Every step's line. What's inside println! has the line before it.
    fn lines(&self) -> Vec<Vec<Option<u32>>> {
        let mut all: Vec<Vec<Option<u32>>> = vec![vec![]; self.blocks.len()];
        let mut todo = vec![(0, None)];
        let mut seen = HashSet::from([0]);
        while let Some((b, mut line)) = todo.pop() {
            let Some(block) = self.blocks.get(b) else { continue };
            for s in &block.steps {
                line = s.line().or(line);
                all[b].push(line);
            }
            todo.extend(block.next.iter().filter(|n| seen.insert(**n)).map(|n| (*n, line)));
        }
        all
    }

    /// The lines a block can start with, through blocks that have none
    fn first_lines(&self, lines: &[Vec<Option<u32>>]) -> Vec<BTreeSet<u32>> {
        let mut all: Vec<BTreeSet<u32>> = lines.iter().map(|b| b.iter().find_map(|l| *l).into_iter().collect()).collect();
        let own: Vec<bool> = all.iter().map(|l| !l.is_empty()).collect();
        loop {
            let mut changed = false;
            for b in 0..all.len() {
                if !own[b] {
                    let more: BTreeSet<u32> = self.blocks[b].next.iter().flat_map(|n| all[*n].iter().copied()).collect();
                    changed |= more != all[b];
                    all[b] = more;
                }
            }
            if !changed {
                return all;
            }
        }
    }
}

fn q(s: &str) -> String {
    format!("`{s}`")
}

/// The macro that's being used there: println!
fn macro_at(source: &[&str], at: Span) -> String {
    static MACRO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([a-z_][a-z0-9_]*!)").unwrap());
    let here: String = source.get(at.line as usize - 1).copied().unwrap_or_default().chars().take(at.col as usize).collect();
    let before = source[..at.line as usize - 1].iter().rev().take(8).map(|l| l.to_string());
    let found = [here].into_iter().chain(before).find_map(|l| MACRO.find_iter(&l).last().map(|m| m.as_str().to_string()));
    found.map_or("A macro".into(), |m| q(&m))
}

/// `for<'a, 'b> fn(&'a str, &'b str) -> &'a str {…}`: which arguments what it
/// gives back may point into. None when it doesn't say.
fn linked(signature: &str) -> Option<Vec<bool>> {
    static LIFETIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"'[a-z][a-z0-9_]*\b").unwrap());
    let inside = &signature[signature.find("fn(")? + 3..];
    let (mut depth, mut from, mut arguments, mut end, mut before) = (0, 0, vec![], None, ' ');
    for (i, c) in inside.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' if depth == 0 => {
                end = Some(i);
                break;
            }
            '>' if before == '-' => {}
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                arguments.push(&inside[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        before = c;
    }
    arguments.push(&inside[from..end?]);
    let back = inside[end? + 1..].split(" {").next()?;
    let of = |s: &str| LIFETIME.find_iter(s).map(|m| m.as_str().to_string()).collect::<HashSet<_>>();
    let back = of(back);
    (!back.is_empty()).then(|| arguments.iter().map(|a| !of(a).is_disjoint(&back)).collect())
}

