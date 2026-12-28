//! What's in a file: functions, structs, classes, enums, namespaces, macros...
//! read from the text itself, so it's there without a language server.

use serde_json::{Value, json};

use crate::syntax::{self, Kind, Lang, State};
use crate::text::Text;

#[derive(Debug, PartialEq, Clone)]
pub struct Item {
    pub kind: &'static str,
    pub name: String,
    pub detail: String,
    /// All of it up to its {
    pub signature: String,
    pub line: usize,
    pub end: usize,
    pub depth: usize,
}
impl Item {
    pub fn json(&self) -> Value {
        let icon = match self.kind {
            "function" => "ƒ",
            "struct" => "S",
            "class" => "C",
            "union" => "U",
            "enum" => "E",
            "namespace" => "N",
            "typedef" => "T",
            "trait" => "R",
            "impl" => "I",
            _ => "#",
        };
        json!({ "kind": self.kind, "icon": icon, "name": self.name, "detail": self.detail, "line": self.line + 1, "end": self.end + 1, "depth": self.depth })
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
/// Is it in there as a word? Where does what comes after it begin?
fn after(text: &str, what: &str) -> Option<usize> {
    text.match_indices(what).find(|(n, _)| !text[..*n].ends_with(word) && !text[n + what.len()..].starts_with(word)).map(|(n, _)| n + what.len())
}
fn first_word(s: &str) -> &str {
    let s = s.trim_start();
    &s[..s.find(|c| !word(c)).unwrap_or(s.len())]
}
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn short(params: &str) -> String {
    let p = squeeze(params);
    if p.chars().count() > 40 { p.chars().take(39).collect::<String>() + "…)" } else { p }
}
/// From the ( at `open` to its )
fn parens(s: &str, open: usize) -> &str {
    let mut deep = 0;
    for (n, c) in s[open..].char_indices() {
        deep += i32::from(c == '(') - i32::from(c == ')');
        if deep == 0 {
            return &s[open..=open + n];
        }
    }
    &s[open..]
}
/// Without template<...> at the start, and [[attributes]]
fn plain(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("template") {
            let mut deep = 0;
            match rest.char_indices().find(|(_, c)| {
                deep += i32::from(*c == '<') - i32::from(*c == '>');
                deep == 0 && *c == '>'
            }) {
                Some((n, _)) => s = &rest[n + 1..],
                None => return s,
            }
        } else if let Some(n) = s.strip_prefix("[[").and_then(|r| r.find("]]")) {
            s = &s[n + 4..];
        } else {
            return s;
        }
    }
}

/// What a `{` begins, from what's before it
fn c_item(head: &str) -> Option<(&'static str, String, String)> {
    let h = plain(head);
    let typedef = h.starts_with("typedef");
    if let Some(n) = after(h, "namespace") {
        let name: String = h[n..].trim().into();
        return Some(("namespace", if name.is_empty() { "(anonymous)".into() } else { name }, String::new()));
    }
    let first = h.find('(');
    for kind in ["enum", "struct", "class", "union"] {
        let Some(n) = after(h, kind).filter(|n| first.is_none_or(|f| *n < f)) else { continue };
        if first.is_some_and(|f| !h[n..f].contains("alignas") && !h[n..f].contains("__attribute__")) || h.contains('=') {
            break; // struct P make(void) {  or  struct P p = {
        }
        let rest = h[n..].trim_start();
        let rest = rest.strip_prefix("class ").or(rest.strip_prefix("struct ")).unwrap_or(rest);
        let name = rest.split([':', '{']).next().unwrap_or("").trim().trim_end_matches("final").trim();
        // Shape::Inner has its own ::
        let name = if let Some(m) = rest.find("::") { rest[..m + 2].to_string() + first_word(&rest[m + 2..]) } else { name.to_string() };
        return Some((if typedef { "typedef" } else { kind }, if name.is_empty() { "(anonymous)".into() } else { name }, String::new()));
    }
    let (name, open) = function_name(h)?;
    Some(("function", name, short(parens(h, open))))
}
fn function_name(h: &str) -> Option<(String, usize)> {
    let operator = after(h, "operator");
    let open = match operator {
        // operator()( and operator+(
        Some(n) => {
            let skip = if h[n..].trim_start().starts_with("()") { h[n..].find(')')? + 1 } else { 0 };
            n + skip + h[n + skip..].find('(')?
        }
        None => h.find('(')?,
    };
    let before = h[..open].trim_end();
    if operator.is_none() && before.contains('=') {
        return None;
    }
    let name = match operator {
        Some(n) => {
            let start = h[..n].rfind(|c: char| !word(c) && c != ':').map_or(0, |i| i + 1);
            before[start..].to_string()
        }
        None => {
            let start = before.rfind(|c: char| !word(c) && c != ':' && c != '~').map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
            before[start..].to_string()
        }
    };
    let bad = ["if", "for", "while", "switch", "catch", "return", "sizeof", "do", "else", "alignas", "decltype", "requires", "extern"];
    (!name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && !bad.contains(&name.as_str())).then_some((name, open))
}

fn rust_item(head: &str) -> Option<(&'static str, String, String)> {
    let mut h = head.trim();
    while let Some(rest) = h.strip_prefix('#') {
        h = rest[rest.find(']')? + 1..].trim_start();
    }
    if h.contains('=') && !h.contains("fn ") {
        return None;
    }
    for (word, kind) in [("fn", "function"), ("struct", "struct"), ("enum", "enum"), ("union", "union"), ("trait", "trait"), ("impl", "impl"), ("mod", "namespace"), ("macro_rules", "macro")] {
        let Some(n) = after(h, word) else { continue };
        let before = h[..n - word.len()].trim();
        if !before.split_whitespace().all(|w| w.starts_with("pub") || w.ends_with(')') || ["async", "const", "unsafe", "extern", "default"].contains(&w) || w.starts_with('"')) {
            continue;
        }
        let rest = h[n..].trim_start().trim_start_matches('!');
        if kind == "impl" {
            // without its <T>
            let mut deep = 0;
            let from = if rest.starts_with('<') { rest.find(|c| { deep += i32::from(c == '<') - i32::from(c == '>'); deep == 0 }).map_or(0, |n| n + 1) } else { 0 };
            return Some((kind, squeeze(rest[from..].split(" where").next().unwrap_or("")), String::new()));
        }
        let detail = if kind == "function" { rest.find('(').map_or(String::new(), |o| short(parens(rest, o))) } else { String::new() };
        return Some((kind, first_word(rest).into(), detail));
    }
    None
}

pub fn of(t: &Text) -> Vec<Item> {
    let rust = t.lang == Lang::Rust;
    if !rust && !matches!(t.lang, Lang::C | Lang::Cpp) {
        return vec![];
    }
    let mut out: Vec<Item> = vec![];
    let mut state = State::Code;
    // what a statement has so far, and the line it began on
    let mut head = String::new();
    let mut begun = 0;
    // for each { we're in: the item it began, and whether to look inside
    let mut open: Vec<(Option<usize>, bool)> = vec![];
    for n in 0..t.count() {
        let line = t.line(n);
        let was_code = state == State::Code;
        let (tokens, next) = syntax::line(t.lang, &state, line);
        let directive = !rust && (matches!(state, State::Directive) || was_code && line.trim_start().starts_with('#'));
        if directive {
            if was_code && open.iter().all(|o| o.1) {
                let rest = line.trim_start()[1..].trim_start();
                if let Some(d) = rest.strip_prefix("define").filter(|d| d.starts_with([' ', '\t'])) {
                    let name = first_word(d);
                    let more = &d[d.find(name).unwrap_or(0) + name.len()..];
                    let detail = if more.starts_with('(') { short(parens(more, 0)) } else { String::new() };
                    if !name.is_empty() {
                        out.push(Item { kind: "macro", name: name.into(), detail, signature: String::new(), line: n, end: n, depth: open.iter().filter(|o| o.0.is_some()).count() });
                    }
                }
            }
            state = next;
            continue;
        }
        let mut from = 0;
        for (to, kind) in tokens.into_iter().chain([(line.len(), Kind::Plain)]) {
            let text = &line[from..to];
            from = to;
            if kind == Kind::Comment {
                continue;
            }
            if kind == Kind::String {
                if !head.trim().is_empty() {
                    head.push_str("\"\"");
                }
                continue;
            }
            for c in text.chars() {
                let looking = open.iter().all(|o| o.1);
                match c {
                    '{' => {
                        let found = if looking { if rust { rust_item(&head) } else { c_item(&head) } } else { None };
                        let inside = match &found {
                            Some((kind, ..)) => !matches!(*kind, "function" | "enum" | "macro"),
                            None => looking && head.contains("extern"),
                        };
                        let item = found.map(|(kind, name, detail)| {
                            out.push(Item { kind, name, detail, signature: squeeze(&head), line: begun, end: n, depth: open.iter().filter(|o| o.0.is_some()).count() });
                            out.len() - 1
                        });
                        open.push((item, inside));
                        head.clear();
                    }
                    '}' => {
                        head.clear();
                        if let Some((Some(i), _)) = open.pop() {
                            out[i].end = n;
                            if out[i].kind == "typedef" {
                                // its name comes after the }
                                head = format!("typedef\u{0}{i}\u{0}");
                            }
                        }
                    }
                    ';' => {
                        if let Some((i, name)) = head.strip_prefix("typedef\u{0}").and_then(|r| r.split_once('\u{0}')) {
                            if let (Ok(i), false) = (i.parse::<usize>(), name.trim().is_empty()) {
                                out[i].name = name.trim().trim_start_matches('*').into();
                            }
                        } else if looking && !rust && head.trim_start().starts_with("typedef") {
                            let h = head.trim();
                            let name = match h.find("(*") {
                                Some(m) => first_word(&h[m + 2..]).to_string(),
                                None => h.split('[').next().unwrap_or("").rsplit(|c| !word(c)).next().unwrap_or("").to_string(),
                            };
                            out.push(Item { kind: "typedef", name, detail: String::new(), signature: squeeze(h), line: begun, end: n, depth: open.iter().filter(|o| o.0.is_some()).count() });
                        } else if looking && rust && head.trim_start().trim_start_matches("pub ").starts_with("struct ") {
                            out.extend(rust_item(&head).map(|(kind, name, detail)| Item { kind, name, detail, signature: squeeze(&head), line: begun, end: n, depth: open.iter().filter(|o| o.0.is_some()).count() }));
                        }
                        head.clear();
                    }
                    // public:
                    ':' if ["public", "private", "protected"].contains(&head.trim()) => head.clear(),
                    c => {
                        if head.trim().is_empty() && !c.is_whitespace() {
                            begun = n;
                            head.clear();
                        }
                        head.push(c);
                    }
                }
            }
        }
        head.push(' ');
        state = next;
    }
    let last = t.count() - 1;
    for (i, _) in open {
        if let Some(i) = i {
            out[i].end = last;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(code: &str, lang: Lang) -> Vec<String> {
        of(&Text::new(code, lang)).iter().map(|i| format!("{}{} {}{} {}-{}", "  ".repeat(i.depth), i.kind, i.name, i.detail, i.line + 1, i.end + 1)).collect()
    }

    #[test]
    fn c() {
        let code = "#include <a.h>\n#define MAX(a, b) ((a) > (b))\n#define N 3\nstruct P { int x; };\ntypedef struct { int a; } Q;\ntypedef unsigned long ulong_t;\ntypedef int (*fn_t)(int);\nstruct P p = { 1 };\nint a[] = { 1, 2 };\n/* int no() { */\nstatic int *make(void)\n{\n  if (x) { y(); }\n  return 0; // }\n}\nstruct P get(int a) { return p; }\nenum E { A, B };\n";
        assert_eq!(names(code, Lang::C), ["macro MAX(a, b) 2-2", "macro N 3-3", "struct P 4-4", "typedef Q 5-5", "typedef ulong_t 6-6", "typedef fn_t 7-7", "function make(void) 11-15", "function get(int a) 16-16", "enum E 17-17"]);
    }

    #[test]
    fn cpp() {
        let code = "namespace a::b {\ntemplate <typename T>\nclass Shape : public Base {\npublic:\n  Shape() : x{1} {}\n  virtual ~Shape() = default;\n  bool operator==(const Shape& o) const { return true; }\n  int operator()(int a) { return a; }\n  int area() const override {\n    auto f = [](int x) { return x; };\n  }\n};\n}\nint a::b::Shape::go(std::vector<int> v) noexcept { }\nenum class Color : int { Red };\nint main() {}\n";
        assert_eq!(names(code, Lang::Cpp)[..], ["namespace a::b 1-13", "  class Shape 2-12", "    function Shape() 5-5", "    function operator==(const Shape& o) 7-7", "    function operator()(int a) 8-8", "    function area() 9-11", "function a::b::Shape::go(std::vector<int> v) 14-14", "enum Color 15-15", "function main() 16-16"].map(String::from));
    }

    #[test]
    fn rust() {
        let code = "#[derive(Debug)]\npub struct A { x: i32 }\nstruct B(i32);\nimpl<T> Show for A<T> {\n    pub fn new(x: &'a str) -> Self { A { x } }\n}\nmod tests {\n    #[test]\n    fn works() { let s = \"}\"; }\n}\ntrait T {}\nmacro_rules! m { () => {} }\n";
        assert_eq!(names(code, Lang::Rust)[..], ["struct A 1-2", "struct B 3-3", "impl Show for A<T> 4-6", "  function new(x: &'a str) 5-5", "namespace tests 7-10", "  function works() 8-9", "trait T 11-11", "macro m 12-12"].map(String::from));
    }
}
