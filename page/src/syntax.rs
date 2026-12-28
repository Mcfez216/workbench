//! Which part of the code is what: keywords, strings, comments... A line at a
//! time, so the editor only looks again at what you changed; what goes on in
//! the next line (a comment, a string) is in `State`.

use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    Cmake,
    Shell,
    Make,
    Markdown,
    Diff,
    Config,
    Yaml,
    Lua,
    PowerShell,
    Python,
    Lisp,
    Json,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Plain,
    Keyword,
    Type,
    String,
    Number,
    Comment,
    Meta,
    Function,
    Variable,
    Operator,
    Punct,
    Constant,
    Heading,
    Link,
    Strong,
    Emphasis,
    Mono,
    Inserted,
    Deleted,
    Changed,
}
use Kind::*;

impl Kind {
    /// The class it has in app.css
    pub fn class(self) -> &'static str {
        match self {
            Plain => "",
            Keyword => "tok-keyword",
            Type => "tok-type",
            String => "tok-string",
            Number => "tok-number",
            Comment => "tok-comment",
            Meta => "tok-meta",
            Function => "tok-function",
            Variable => "tok-variable",
            Operator => "tok-operator",
            Punct => "tok-punct",
            Constant => "tok-constant",
            Heading => "tok-heading",
            Link => "tok-link",
            Strong => "tok-strong",
            Emphasis => "tok-emphasis",
            Mono => "tok-mono",
            Inserted => "tok-inserted",
            Deleted => "tok-deleted",
            Changed => "tok-changed",
        }
    }
}

/// How the line before ended
#[derive(Clone, PartialEq, Debug, Default)]
pub enum State {
    #[default]
    Code,
    /// In a /* comment */, how deep (Rust's go inside each other)
    Comment(u16),
    /// In a string that ends with this
    String(std::string::String, Escapes),
    /// `#define` with a \ at its end
    Directive,
    /// In a ``` block of Markdown: the fence, its language, and how that ended
    Fence(std::string::String, Lang, Box<State>),
}

/// Does \ mean something in it?
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Escapes {
    Yes,
    No,
}

pub fn by_name(name: &str) -> Option<Lang> {
    Some(match name.to_lowercase().as_str() {
        "c" | "h" => Lang::C,
        "cpp" | "c++" | "cxx" | "cc" | "hpp" => Lang::Cpp,
        "rust" | "rs" => Lang::Rust,
        "bash" | "sh" | "shell" | "console" | "zsh" => Lang::Shell,
        "diff" | "patch" => Lang::Diff,
        "cmake" => Lang::Cmake,
        "make" | "makefile" => Lang::Make,
        "python" | "py" => Lang::Python,
        "yaml" | "yml" => Lang::Yaml,
        "toml" | "ini" | "conf" => Lang::Config,
        "json" => Lang::Json,
        "lua" => Lang::Lua,
        "powershell" | "ps1" => Lang::PowerShell,
        "lisp" | "elisp" | "el" => Lang::Lisp,
        "markdown" | "md" => Lang::Markdown,
        _ => return None,
    })
}

struct Words {
    keywords: &'static str,
    types: &'static str,
    constants: &'static str,
}

const C: Words = Words {
    keywords: " auto break case const continue default do else enum extern for goto if inline register restrict return sizeof static struct switch typedef typeof union volatile while _Alignas _Alignof _Atomic _Generic _Noreturn _Static_assert _Thread_local alignas alignof constexpr static_assert thread_local ",
    types: " void char short int long float double signed unsigned bool _Bool FILE ",
    constants: " NULL true false nullptr stdin stdout stderr EOF ",
};
const CPP: Words = Words {
    keywords: " alignas alignof and and_eq asm auto bitand bitor break case catch class co_await co_return co_yield compl concept const const_cast consteval constexpr constinit continue decltype default delete do dynamic_cast else enum explicit export extern final for friend goto if import inline module mutable namespace new noexcept not not_eq operator or or_eq override private protected public register reinterpret_cast requires return sizeof static static_assert static_cast struct switch template this thread_local throw try typedef typeid typename union using virtual volatile while xor xor_eq ",
    types: " void char char8_t char16_t char32_t wchar_t short int long float double signed unsigned bool std FILE ",
    constants: " NULL true false nullptr stdin stdout stderr EOF ",
};
const RUST: Words = Words {
    keywords: " as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self static struct super trait type union unsafe use where while yield gen ",
    types: " bool char str i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 Self ",
    constants: " true false ",
};
const SHELL: Words = Words { keywords: " if then else elif fi for while until do done case esac in function select time return exit break continue export local readonly declare unset shift source alias set trap eval exec ", types: "", constants: " true false " };
const LUA: Words = Words { keywords: " and break do else elseif end for function goto if in local not or repeat return then until while ", types: "", constants: " nil true false self " };
const PYTHON: Words = Words {
    keywords: " and as assert async await break class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield case ",
    types: " int float str bool list dict set tuple bytes object type ",
    constants: " None True False self cls ",
};
const POWERSHELL: Words = Words { keywords: " begin break catch class continue data do dynamicparam else elseif end enum exit filter finally for foreach from function if in param process return switch throw trap try until using while ", types: "", constants: "" };
const CMAKE: Words = Words { keywords: " if elseif else endif foreach endforeach while endwhile function endfunction macro endmacro return break continue block endblock ", types: "", constants: " ON OFF TRUE FALSE PUBLIC PRIVATE INTERFACE REQUIRED VERSION STATIC SHARED " };

impl Words {
    fn kind(&self, word: &str) -> Option<Kind> {
        let has = |list: &str| list.match_indices(word).any(|(i, _)| i > 0 && list.as_bytes()[i - 1] == b' ' && list.as_bytes().get(i + word.len()) == Some(&b' '));
        if has(self.keywords) {
            Some(Keyword)
        } else if has(self.types) {
            Some(Type)
        } else if has(self.constants) {
            Some(Constant)
        } else {
            None
        }
    }
}

/// A line, and where we are in it
struct Reader<'a> {
    line: &'a str,
    at: usize,
    /// (up to here, what)
    parts: Vec<(usize, Kind)>,
}

fn starts(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}
fn goes_on(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.line[self.at..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn done(&self) -> bool {
        self.at >= self.line.len()
    }
    fn mark(&mut self, bytes: usize, kind: Kind) {
        if bytes == 0 {
            return;
        }
        self.at += bytes;
        match self.parts.last_mut() {
            Some(last) if last.1 == kind => last.0 = self.at,
            _ => self.parts.push((self.at, kind)),
        }
    }
    fn mark_rest(&mut self, kind: Kind) {
        self.mark(self.rest().len(), kind);
    }
    fn mark_while(&mut self, kind: Kind, f: impl Fn(char) -> bool) {
        self.mark(self.rest().find(|c| !f(c)).unwrap_or(self.rest().len()), kind);
    }
    fn space(&mut self) {
        self.mark_while(Plain, char::is_whitespace);
    }
    fn word(&self) -> &'a str {
        let r = self.rest();
        &r[..r.find(|c| !goes_on(c)).unwrap_or(r.len())]
    }
    fn number(&mut self) {
        let r = self.rest().as_bytes();
        let mut n = 1;
        while n < r.len() {
            let ok = match r[n] {
                b'.' => r.get(n + 1).is_some_and(u8::is_ascii_digit) || !r.get(n + 1).is_some_and(|c| *c == b'.' || c.is_ascii_alphabetic() || *c == b'_'),
                b'\'' => r.get(n + 1).is_some_and(u8::is_ascii_alphanumeric),
                b'+' | b'-' => matches!(r[n - 1], b'e' | b'E' | b'p' | b'P') && !(r[0] == b'0' && r.get(1).is_some_and(|c| *c | 32 == b'x') && r[n - 1] | 32 == b'e'),
                c => c.is_ascii_alphanumeric() || c == b'_',
            };
            if !ok {
                break;
            }
            n += 1;
        }
        self.mark(n, Number);
    }
    /// Up to and with the end of a string. False: it goes on.
    fn string(&mut self, end: &str, escapes: Escapes, extra: usize) -> bool {
        let r = self.rest();
        let mut n = extra;
        while n < r.len() {
            if r[n..].starts_with(end) {
                self.mark(n + end.len(), String);
                return true;
            }
            let c = r[n..].chars().next().map_or(1, char::len_utf8);
            n += c;
            if escapes == Escapes::Yes && &r[n - c..n] == "\\" {
                n += r[n..].chars().next().map_or(0, char::len_utf8);
            }
        }
        self.mark_rest(String);
        false
    }
}

const OPERATORS: &str = "+-*/%=<>!&|^~?:.@$";

/// One line: its parts (each up to a byte, and what it is), and how it ends
pub fn line(lang: Lang, state: &State, text: &str) -> (Vec<(usize, Kind)>, State) {
    let mut r = Reader { line: text, at: 0, parts: vec![] };
    let after = match lang {
        Lang::C | Lang::Cpp | Lang::Rust => code(lang, state, &mut r),
        Lang::Markdown => markdown(state, &mut r),
        Lang::Diff => {
            let kind = match text.as_bytes().first() {
                _ if text.starts_with("+++") || text.starts_with("---") || text.starts_with("diff ") || text.starts_with("index ") => Meta,
                Some(b'+') => Inserted,
                Some(b'-') => Deleted,
                Some(b'@') => Changed,
                _ => Plain,
            };
            r.mark_rest(kind);
            State::Code
        }
        Lang::Text => {
            r.mark_rest(Plain);
            State::Code
        }
        _ => script(lang, state, &mut r),
    };
    (r.parts, after)
}

fn comment(r: &mut Reader, mut deep: u16, nested: bool) -> State {
    while deep > 0 {
        let s = r.rest();
        let end = s.find("*/");
        match s.find("/*").filter(|n| nested && end.is_none_or(|e| *n < e)) {
            Some(n) => {
                deep += 1;
                r.mark(n + 2, Comment);
            }
            None => match end {
                Some(e) => {
                    deep -= 1;
                    r.mark(e + 2, Comment);
                }
                None => {
                    r.mark_rest(Comment);
                    return State::Comment(deep);
                }
            },
        }
    }
    State::Code
}

fn code(lang: Lang, state: &State, r: &mut Reader) -> State {
    let rust = lang == Lang::Rust;
    let words = match lang {
        Lang::C => &C,
        Lang::Rust => &RUST,
        _ => &CPP,
    };
    let mut directive = false;
    match state {
        State::Comment(deep) => {
            if let State::Comment(d) = comment(r, *deep, rust) {
                return State::Comment(d);
            }
        }
        State::String(end, escapes) => {
            if !r.string(end, *escapes, 0) {
                return state.clone();
            }
        }
        State::Directive => directive = true,
        _ => {}
    }
    if !rust && !directive && r.at == 0 {
        r.space();
        if r.peek() == Some('#') {
            directive = true;
            let s = r.rest();
            let gap = 1 + s[1..].len() - s[1..].trim_start().len();
            let name = s[gap..].find(|c| !goes_on(c)).map_or(s.len(), |n| gap + n);
            let include = &s[gap..name] == "include";
            r.mark(name, Meta);
            if include {
                r.space();
                if r.peek() == Some('<') {
                    let n = r.rest().find('>').map_or(r.rest().len(), |n| n + 1);
                    r.mark(n, String);
                }
            }
        }
    }
    while let Some(c) = r.peek() {
        let s = r.rest();
        if c.is_whitespace() {
            r.space();
        } else if s.starts_with("//") {
            r.mark_rest(Comment);
        } else if s.starts_with("/*") {
            r.mark(2, Comment);
            if let State::Comment(d) = comment(r, 1, rust) {
                return State::Comment(d);
            }
        } else if let Some((skip, end, escapes)) = string_start(s, rust) {
            if !r.string(&end, escapes, skip) {
                // C's end with the line, unless it says so
                let goes_on = rust || escapes == Escapes::No || s.ends_with('\\');
                return if goes_on { State::String(end, escapes) } else { State::Code };
            }
            // C++: "10"s
            if !rust && r.peek().is_some_and(starts) {
                r.mark(r.word().len(), String);
            }
        } else if c == '\'' {
            let n = quoted(s, rust);
            r.mark(n.unsigned_abs(), if n < 0 { Constant } else { String });
        } else if c.is_ascii_digit() || c == '.' && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
            // Rust: tuple.0.1, 0..n
            r.number();
        } else if starts(c) {
            let word = r.word();
            let kind = words.kind(word).unwrap_or_else(|| name(lang, word, &s[word.len()..], &r.line[..r.at]));
            if rust && kind == Meta {
                r.mark(word.len() + 1, Meta);
            } else {
                r.mark(word.len(), kind);
            }
        } else if rust && (s.starts_with("#[") || s.starts_with("#![")) {
            // the whole attribute, brackets in it too
            let mut deep = 0;
            let end = s.char_indices().find(|(_, c)| {
                deep += match c { '[' => 1, ']' => -1, _ => 0 };
                *c == ']' && deep == 0
            });
            r.mark(end.map_or(s.len(), |(n, _)| n + 1), Meta);
        } else if directive && c == '\\' && s.len() == 1 {
            r.mark(1, Meta);
            return State::Directive;
        } else {
            r.mark(c.len_utf8(), if OPERATORS.contains(c) { Operator } else { Punct });
        }
    }
    State::Code
}

/// How far in the string's text begins, what ends it, and if \ is special
fn string_start(s: &str, rust: bool) -> Option<(usize, std::string::String, Escapes)> {
    let quote = s.find('"').filter(|n| *n < 24)?;
    let before = &s[..quote];
    if rust {
        let hashes = before.trim_start_matches(['b', 'c', 'r']);
        if !hashes.bytes().all(|b| b == b'#') || !["", "b", "c", "r", "br", "cr"].contains(&&before[..before.len() - hashes.len()]) {
            return None;
        }
        let raw = before.contains('r');
        return (raw || hashes.is_empty()).then(|| (quote + 1, format!("\"{hashes}"), if raw { Escapes::No } else { Escapes::Yes }));
    }
    match before {
        "" | "L" | "u" | "U" | "u8" => Some((quote + 1, "\"".into(), Escapes::Yes)),
        "R" | "LR" | "uR" | "UR" | "u8R" => {
            let open = s[quote..].find('(').filter(|n| *n <= 17)?;
            let mark = &s[quote + 1..quote + open];
            Some((quote + open + 1, format!("){mark}\""), Escapes::No))
        }
        _ => None,
    }
}

/// 'a' and '\n', and Rust's lifetimes: those are negative
fn quoted(s: &str, rust: bool) -> isize {
    let mut chars = s.char_indices().skip(1);
    let first = chars.next().map(|c| c.1);
    if rust && first != Some('\\') {
        return match chars.next() {
            Some((n, '\'')) => n as isize + 1,
            _ => {
                let name = s[1..].find(|c| !goes_on(c)).unwrap_or(s.len() - 1);
                if name > 0 { -(name as isize + 1) } else { 1 }
            }
        };
    }
    let mut escaped = false;
    for (n, c) in s.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\'' => return n as isize + 1,
            _ => {}
        }
    }
    s.len() as isize
}

/// A name nobody reserved: is it a function, a type?
fn name(lang: Lang, word: &str, after: &str, before: &str) -> Kind {
    let next = after.trim_start();
    let shouts = word.len() > 1 && word.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_') && word.contains(char::is_alphabetic);
    let member = before.ends_with('.') || before.ends_with("->");
    if lang == Lang::Rust {
        return if after.starts_with('!') && !after.starts_with("!=") {
            Meta
        } else if shouts {
            Constant
        } else if word.starts_with(char::is_uppercase) {
            Type
        } else if next.starts_with('(') || after.starts_with("::<") && !member || before.trim_end().ends_with("fn") {
            Function
        } else if after.starts_with("::") {
            Type
        } else {
            Variable
        };
    }
    if next.starts_with('(') && !shouts {
        // Foo(1) makes one, foo(1) calls it
        return Function;
    }
    if shouts {
        return Constant;
    }
    if member {
        return Variable;
    }
    let declares = |s: &str| {
        let s = s.trim_start_matches(['*', '&', ' ']);
        s.starts_with(starts) && !["and", "or", "xor", "not_eq"].contains(&&s[..s.find(|c| !goes_on(c)).unwrap_or(s.len())])
    };
    let spaced = after.starts_with(' ') && next.starts_with(starts) && declares(next);
    let pointer = (next.starts_with('*') || next.starts_with('&')) && !next.starts_with("&&") && before.trim().chars().all(|c| goes_on(c) || c == ' ' || c == ':' || c == '(' || c == ',') && {
        // `a * b` is a sum, `T* p` and `T *p` aren't
        let stars = next.trim_start_matches(['*', '&']);
        after.starts_with(['*', '&']) != stars.starts_with(starts) && declares(stars)
    };
    let angled = after.strip_prefix('<').is_some_and(|inside| {
        let end = inside.find(|c: char| !(goes_on(c) || " :,*&<>".contains(c))).unwrap_or(inside.len());
        inside[..end].contains('>')
    });
    if after.starts_with("::") || word.ends_with("_t") || spaced || pointer || angled || ends_with_word(before, &["class", "struct", "enum", "union", "typename", "namespace", "concept", "new"]) || word.starts_with(char::is_uppercase) && word.contains(char::is_lowercase) && lang == Lang::Cpp {
        return Type;
    }
    Variable
}

fn ends_with_word(s: &str, words: &[&str]) -> bool {
    let s = s.trim_end();
    words.contains(&&s[s.rfind(|c| !goes_on(c)).map_or(0, |n| n + s[n..].chars().next().map_or(1, char::len_utf8))..])
}

/// The rest: # or -- comments, quoted strings, and a few words
fn script(lang: Lang, state: &State, r: &mut Reader) -> State {
    let none = Words { keywords: "", types: "", constants: " true false null yes no " };
    let words = match lang {
        Lang::Shell | Lang::Make => &SHELL,
        Lang::Lua => &LUA,
        Lang::Python => &PYTHON,
        Lang::PowerShell => &POWERSHELL,
        Lang::Cmake => &CMAKE,
        _ => &none,
    };
    if let State::String(end, escapes) = state {
        let start = r.at;
        let done = r.string(end, *escapes, 0);
        if end == "#>" || end == "]]--" {
            r.parts.last_mut().filter(|_| r.at > start).into_iter().for_each(|p| p.1 = Comment);
        }
        if !done {
            return state.clone();
        }
    }
    let start = r.at == 0;
    r.space();
    if start {
        let s = r.rest();
        match lang {
            Lang::Config if s.starts_with('[') => {
                r.mark(s.rfind(']').map_or(s.len(), |n| n + 1), Heading);
            }
            Lang::Config | Lang::Yaml => {
                if s.starts_with("- ") {
                    r.mark(2, Punct);
                }
                let s = r.rest();
                let sign = if lang == Lang::Yaml { ':' } else { '=' };
                if let Some(n) = s.find(sign).filter(|n| !s.starts_with(['#', ';', '"', '\'']) && s[..*n].chars().all(|c| goes_on(c) || "-./ ".contains(c)) && (sign == '=' || s[*n + 1..].is_empty() || s[*n + 1..].starts_with(' '))) {
                    r.mark(n, Type);
                }
            }
            Lang::Make => {
                if let Some(n) = s.find([':', '=']).filter(|_| r.at == 0 && !s.starts_with('#')) {
                    let kind = if s[n..].starts_with(":=") || s[n..].starts_with('=') { Variable } else { Function };
                    r.mark(s[..n].trim_end_matches(['?', '+', ' ']).len(), kind);
                }
            }
            _ => {}
        }
    }
    let mut first = true;
    while let Some(c) = r.peek() {
        let s = r.rest();
        let hash = c == '#' && (r.at == 0 || r.line[..r.at].ends_with([' ', '\t', '(', ';']));
        if c.is_whitespace() {
            r.space();
            continue;
        }
        let was_first = std::mem::replace(&mut first, false);
        match lang {
            Lang::Lua if s.starts_with("--[[") => {
                let n = s.find("]]").map(|n| n + 2);
                r.mark(n.unwrap_or(s.len()), Comment);
                if n.is_none() {
                    return State::String("]]".into(), Escapes::No);
                }
                continue;
            }
            Lang::PowerShell if s.starts_with("<#") => {
                let n = s.find("#>").map(|n| n + 2);
                r.mark(n.unwrap_or(s.len()), Comment);
                if n.is_none() {
                    return State::String("#>".into(), Escapes::No);
                }
                continue;
            }
            Lang::Lua if s.starts_with("--") => r.mark_rest(Comment),
            Lang::Lisp | Lang::Config if c == ';' => r.mark_rest(Comment),
            Lang::Lua | Lang::Lisp | Lang::Json => {}
            _ if hash => r.mark_rest(Comment),
            _ => {}
        }
        if r.done() {
            break;
        }
        let word_like = |c: char| goes_on(c) || c == '-' && matches!(lang, Lang::PowerShell | Lang::Lisp | Lang::Shell);
        if c == '"' || c == '\'' && !matches!(lang, Lang::Lisp | Lang::Json) || c == '`' && lang == Lang::Shell {
            let triple = &s[..3.min(s.len()) * usize::from(s.is_char_boundary(3.min(s.len())))];
            let end = if lang == Lang::Python && (triple == "\"\"\"" || triple == "'''") { triple.to_string() } else { c.to_string() };
            let escapes = if c == '\'' && matches!(lang, Lang::Shell | Lang::Make | Lang::PowerShell | Lang::Yaml) || lang == Lang::PowerShell { Escapes::No } else { Escapes::Yes };
            let from = r.at;
            if !r.string(&end, escapes, end.len()) {
                let more = end.len() == 3 || matches!(lang, Lang::Shell | Lang::PowerShell | Lang::Cmake | Lang::Lisp);
                return if more { State::String(end, escapes) } else { State::Code };
            }
            if lang == Lang::Json && r.rest().trim_start().starts_with(':') {
                let at = r.at;
                r.parts.pop();
                r.at = from;
                r.mark(at - from, Type);
            }
        } else if c == '$' {
            let inner = &s[1..];
            let n = match inner.chars().next() {
                Some('{') => inner.find('}').map_or(s.len(), |n| n + 2),
                Some('(') if lang == Lang::Make => inner.find(')').map_or(s.len(), |n| n + 2),
                Some(c) if goes_on(c) => 1 + inner.find(|c| !(goes_on(c) || c == ':' && lang == Lang::PowerShell)).unwrap_or(inner.len()),
                Some(c) if "@#?!*<^-$".contains(c) => 2,
                _ => 1,
            };
            r.mark(n, Variable);
        } else if c.is_ascii_digit() {
            r.number();
        } else if c == '@' && lang == Lang::Python {
            r.mark(1 + s[1..].find(|c| !(goes_on(c) || c == '.')).unwrap_or(s.len() - 1), Meta);
        } else if starts(c) || c == '-' && matches!(lang, Lang::Shell | Lang::PowerShell) && s[1..].starts_with(|c: char| c == '-' || starts(c)) {
            let word = &s[..s.find(|c| !word_like(c)).unwrap_or(s.len())];
            let next = s[word.len()..].trim_start();
            let known = if lang == Lang::PowerShell || lang == Lang::Cmake { words.kind(word).or_else(|| words.kind(&word.to_lowercase())) } else { words.kind(word) };
            let kind = match known {
                Some(k) => k,
                None if c == '-' => Constant,
                None if lang == Lang::Shell && s[word.len()..].starts_with('=') => Variable,
                None if lang == Lang::Shell && was_first => Function,
                None if lang == Lang::PowerShell && word.contains('-') => Function,
                None if lang == Lang::Lisp && r.line[..r.at].ends_with('(') => if word.starts_with("def") { Keyword } else { Function },
                None if next.starts_with('(') && !matches!(lang, Lang::Shell | Lang::Lisp | Lang::Yaml | Lang::Config) => Function,
                None if ends_with_word(&r.line[..r.at], &["def", "class", "function"]) => Function,
                None if matches!(lang, Lang::Yaml | Lang::Config) => String,
                None if lang == Lang::Shell => Plain,
                None => Variable,
            };
            r.mark(word.len(), kind);
        } else {
            let kind = if ";|&(".contains(c) { Punct } else if OPERATORS.contains(c) { Operator } else { Punct };
            // a new command starts
            first = matches!(lang, Lang::Shell | Lang::Make) && ";|&(".contains(c);
            r.mark(c.len_utf8(), kind);
        }
    }
    State::Code
}

fn markdown(state: &State, r: &mut Reader) -> State {
    if let State::Fence(fence, lang, inner) = state {
        let t = r.line.trim_start();
        if t.starts_with(fence.as_str()) && t.trim_end().chars().all(|c| fence.starts_with(c)) {
            r.mark_rest(Mono);
            return State::Code;
        }
        let (parts, after) = line(*lang, inner, r.line);
        r.parts = parts;
        return State::Fence(fence.clone(), *lang, Box::new(after));
    }
    let t = r.line.trim_start();
    let indent = r.line.len() - t.len();
    if let Some(mark) = ["```", "~~~"].into_iter().find(|m| t.starts_with(m)) {
        let c = mark.chars().next().unwrap_or('`');
        let n = t.find(|x| x != c).unwrap_or(t.len());
        let info = t[n..].trim();
        if !info.contains('`') {
            r.mark_rest(Mono);
            let name = info.split([' ', '{', ',']).next().unwrap_or("");
            return State::Fence(t[..n].into(), by_name(name).unwrap_or(Lang::Text), Box::default());
        }
    }
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && t[hashes..].starts_with([' ', '\t']) || t.len() == hashes && hashes > 0 {
        r.mark_rest(Heading);
        return State::Code;
    }
    r.mark(indent, Plain);
    if t.starts_with('>') {
        r.mark(1, Comment);
    } else if t.len() > 2 && t.chars().all(|c| "-*_ ".contains(c)) {
        r.mark_rest(Punct);
    } else if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        r.mark(1, Punct);
        r.space();
        if ["[ ] ", "[x] ", "[X] "].iter().any(|b| r.rest().starts_with(b)) {
            r.mark(3, Constant);
        }
    } else if let Some(n) = t.find(". ").filter(|n| *n > 0 && t[..*n].bytes().all(|b| b.is_ascii_digit())) {
        r.mark(n + 1, Punct);
    }
    while let Some(c) = r.peek() {
        let s = r.rest();
        let until = |open: &str| s[open.len()..].find(open).filter(|n| *n > 0 && !s[open.len()..].starts_with(' ')).map(|n| n + 2 * open.len());
        let found = match c {
            '\\' => Some((1 + s[1..].chars().next().map_or(0, char::len_utf8), Plain)),
            '`' => {
                let n = s.bytes().take_while(|b| *b == b'`').count();
                s[n..].find(&s[..n]).map(|e| (e + 2 * n, Mono))
            }
            '*' | '_' if s.starts_with("**") || s.starts_with("__") => until(&s[..2]).map(|n| (n, Strong)),
            '*' => until("*").map(|n| (n, Emphasis)),
            '_' if !r.line[..r.at].ends_with(goes_on) => until("_").map(|n| (n, Emphasis)),
            '[' if s.starts_with("[[") => s.find("]]").map(|n| (n + 2, Link)),
            '[' => s.find("](").and_then(|m| s[m..].find(')').map(|n| (m + n + 1, Link))),
            'h' if s.starts_with("http://") || s.starts_with("https://") => Some((s.find([' ', ')', '>']).unwrap_or(s.len()), Link)),
            _ => None,
        };
        let (n, kind) = found.unwrap_or((c.len_utf8(), Plain));
        r.mark(n, kind);
    }
    State::Code
}

pub fn escape(html: &mut std::string::String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            c => html.push(c),
        }
    }
}

/// Code outside the editor: guides, mail, cards. A language nobody here knows
/// comes back plain.
pub fn html(code: &str, lang: &str) -> std::string::String {
    let mut html = std::string::String::with_capacity(code.len() * 2);
    let lang = by_name(lang).unwrap_or(Lang::Text);
    let mut state = State::default();
    for (n, text) in code.split('\n').enumerate() {
        if n > 0 {
            html.push('\n');
        }
        let (parts, after) = line(lang, &state, text);
        state = after;
        let mut from = 0;
        for (to, kind) in parts {
            if kind == Plain {
                escape(&mut html, &text[from..to]);
            } else {
                let _ = write!(html, "<span class=\"{}\">", kind.class());
                escape(&mut html, &text[from..to]);
                html.push_str("</span>");
            }
            from = to;
        }
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `word:kind` for all that isn't blank
    fn read(lang: Lang, code: &str) -> std::string::String {
        let (mut state, mut out) = (State::default(), vec![]);
        for l in code.split('\n') {
            let (parts, after) = line(lang, &state, l);
            state = after;
            let mut from = 0;
            for (to, kind) in parts {
                let t = l[from..to].trim();
                if !t.is_empty() {
                    out.push(format!("{t}:{}", if kind == Plain { "plain" } else { &kind.class()[4..] }));
                }
                from = to;
            }
            assert_eq!(from, l.len(), "all of the line has a kind: {l}");
        }
        out.join(" ")
    }

    #[test]
    fn cpp() {
        assert_eq!(read(Lang::Cpp, "#include <vector>  // v"), "#include:meta <vector>:string // v:comment");
        assert_eq!(read(Lang::Cpp, "std::vector<int> v = make(1'000, 0x1F, 'a');"), "std:type :::operator vector:type <:operator int:type >:operator v:variable =:operator make:function (:punct 1'000:number ,:punct 0x1F:number ,:punct 'a':string );:punct");
        assert_eq!(read(Lang::Cpp, "R\"x(a\n\")b)x\" c"), "R\"x(a:string \")b)x\":string c:variable");
        assert_eq!(read(Lang::Cpp, "a /* b\n c */ return"), "a:variable /* b:comment c */:comment return:keyword");
        assert_eq!(read(Lang::Cpp, "size_t n = a * b;"), "size_t:type n:variable =:operator a:variable *:operator b:variable ;:punct");
        assert_eq!(read(Lang::Cpp, "node* p"), "node:type *:operator p:variable");
        assert_eq!(read(Lang::Cpp, "\"open\nint"), "\"open:string int:type");
    }

    #[test]
    fn c() {
        assert_eq!(read(Lang::C, "#define MAX \\\n  10"), "#define:meta MAX:constant \\:meta 10:number");
        assert_eq!(read(Lang::C, "printf(\"%d\\n\\\"\", x);"), "printf:function (:punct \"%d\\n\\\"\":string ,:punct x:variable );:punct");
    }

    #[test]
    fn rust() {
        assert_eq!(read(Lang::Rust, "fn f<'a>(s: &'a str) -> char { 'x' }"), "fn:keyword f:function <:operator 'a:constant >:operator (:punct s:variable :&:operator 'a:constant str:type ):punct ->:operator char:type {:punct 'x':string }:punct".replace(" :&:operator", " ::operator &:operator"));
        assert_eq!(read(Lang::Rust, "/* a /* b */ c\n*/ println!(\"{x}\")"), "/* a /* b */ c:comment */:comment println!:meta (:punct \"{x}\":string ):punct");
        assert_eq!(read(Lang::Rust, "#[derive(Debug)] r#\"a\"b\"# '\\'' 0..n"), "#[derive(Debug)]:meta r#\"a\"b\"#:string '\\'':string 0:number ..:operator n:variable");
        assert_eq!(read(Lang::Rust, "\"a\nb\" MAX Vec::new()"), "\"a:string b\":string MAX:constant Vec:type :::operator new:function ():punct");
    }

    #[test]
    fn the_others() {
        assert_eq!(read(Lang::Shell, "cd ~/x && FOO=1 make -j4 # go"), "cd:function ~/:operator x:plain &&:punct FOO:variable =:operator 1:number make:plain -j4:constant # go:comment");
        assert_eq!(read(Lang::Python, "def f(x):\n  \"\"\"a\n  b\"\"\"\n  return None"), "def:keyword f:function (:punct x:variable ):punct ::operator \"\"\"a:string b\"\"\":string return:keyword None:constant");
        assert_eq!(read(Lang::Json, "{\"a\": \"b\", \"c\": 1}"), "{:punct \"a\":type ::operator \"b\":string ,:punct \"c\":type ::operator 1:number }:punct");
        assert_eq!(read(Lang::Diff, "@@ -1 +1 @@\n-a\n+b"), "@@ -1 +1 @@:changed -a:deleted +b:inserted");
        assert_eq!(read(Lang::Config, "[a]\nkey = 1 # c"), "[a]:heading key:type =:operator 1:number # c:comment");
        assert_eq!(read(Lang::Cmake, "add_library(x STATIC a.c) # y"), "add_library:function (:punct x:variable STATIC:constant a:variable .:operator c:variable ):punct # y:comment");
        assert_eq!(read(Lang::Lua, "local x = nil -- y"), "local:keyword x:variable =:operator nil:constant -- y:comment");
        assert_eq!(read(Lang::Lisp, "(defun f (x) ; c"), "(:punct defun:keyword f:variable (:punct x:function ):punct ; c:comment");
        assert_eq!(read(Lang::Yaml, "- a: b"), "-:punct a:type ::operator b:string");
        assert_eq!(read(Lang::Make, "all: x\n\t$(CC) -o"), "all:function ::operator x:variable $(CC):variable -:operator o:variable");
        assert_eq!(read(Lang::PowerShell, "Get-Item $x -Path 'a'"), "Get-Item:function $x:variable -Path:constant 'a':string");
    }

    #[test]
    fn markdown_with_code_in_it() {
        assert_eq!(read(Lang::Markdown, "# Hi\n- [x] a **b** `c` [d](e)"), "# Hi:heading -:punct [x]:constant a:plain **b**:strong `c`:mono [d](e):link");
        assert_eq!(read(Lang::Markdown, "```c\nint x;\n```\nint"), "```c:mono int:type x:variable ;:punct ```:mono int:plain");
    }

    #[test]
    fn nothing_falls_over() {
        let bits = ["\"", "'", "/*", "*/", "//", "#", "[[", "]]", "`", "```", "\\", "é", "漢", "r#", "R\"(", "$", "{", "}", "<", ">", "1", "a", " ", "\n", "--", "<#", "&", "*", "_", ":", "=", "(", "@", "0x", ".", ";", "-"];
        let mut seed = 3u32;
        for lang in [Lang::C, Lang::Cpp, Lang::Rust, Lang::Cmake, Lang::Shell, Lang::Make, Lang::Markdown, Lang::Diff, Lang::Config, Lang::Yaml, Lang::Lua, Lang::PowerShell, Lang::Python, Lang::Lisp, Lang::Json, Lang::Text] {
            for _ in 0..3000 {
                let mut code = std::string::String::new();
                for _ in 0..12 {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    code.push_str(bits[(seed >> 8) as usize % bits.len()]);
                }
                read(lang, &code);
            }
        }
    }
}
