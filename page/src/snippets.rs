//! Snippets: type the word, pick it from the list, and Tab goes from one
//! `${field}` to the next. A field that's there twice is typed twice. The
//! completions of a language server come in the same form.

use std::ops::Range;

use crate::syntax::Lang;
use crate::text::{Edit, Pos, Sel, Step, Text, at};

type Row = (&'static str, &'static str, &'static str);

const COMMON: &[Row] = &[
    ("for", "counted loop", "for (${int} ${i} = 0; ${i} < ${n}; ++${i}) {\n\t${}\n}"),
    ("while", "loop", "while (${condition}) {\n\t${}\n}"),
    ("do", "do ... while", "do {\n\t${}\n} while (${condition});"),
    ("if", "if", "if (${condition}) {\n\t${}\n}"),
    ("ife", "if ... else", "if (${condition}) {\n\t${}\n} else {\n\t\n}"),
    ("switch", "switch", "switch (${value}) {\ncase ${0}:\n\t${}\n\tbreak;\ndefault:\n\tbreak;\n}"),
    ("struct", "struct", "struct ${Name} {\n\t${}\n};"),
    ("#inc", "#include <...>", "#include <${header}>"),
    ("#incl", "#include \"...\"", "#include \"${header}\""),
];
const FOR_C: &[Row] = &[
    ("main", "int main(void)", "int main(void) {\n\t${}\n\treturn 0;\n}"),
    ("mainargs", "int main(int argc, char *argv[])", "int main(int argc, char *argv[]) {\n\t${}\n\treturn 0;\n}"),
    ("printf", "printf(\"...\\n\", ...)", "printf(\"${%d}\\n\", ${value});"),
    ("scanf", "scanf with a check", "if (scanf(\"${%d}\", &${value}) != 1) {\n\t${}\n}"),
    ("malloc", "malloc with a check", "${int} *${p} = malloc(${n} * sizeof *${p});\nif (${p} == NULL) {\n\t${}\n}"),
    ("typedef", "typedef struct", "typedef struct ${Name} {\n\t${}\n} ${Name};"),
    ("guard", "include guard", "#ifndef ${NAME}_H\n#define ${NAME}_H\n\n${}\n\n#endif /* ${NAME}_H */"),
    ("fori", "for over an array", "for (size_t ${i} = 0; ${i} < sizeof ${arr} / sizeof ${arr}[0]; ++${i}) {\n\t${}\n}"),
];
const FOR_CPP: &[Row] = &[
    ("main", "int main()", "int main() {\n\t${}\n\treturn 0;\n}"),
    ("mainargs", "int main(int argc, char* argv[])", "int main(int argc, char* argv[]) {\n\t${}\n\treturn 0;\n}"),
    ("cout", "std::cout << ... << '\\n'", "std::cout << ${value} << '\\n';"),
    ("cin", "std::cin >> ...", "std::cin >> ${value};"),
    ("forr", "range-for", "for (const auto& ${x} : ${container}) {\n\t${}\n}"),
    ("class", "class", "class ${Name} {\npublic:\n\t${Name}() = default;\n\t${}\nprivate:\n};"),
    ("ns", "namespace", "namespace ${name} {\n\n${}\n\n}  // namespace ${name}"),
    ("lambda", "[&](...) { ... }", "[${&}](${auto x}) { ${return x;} }"),
    ("uptr", "std::make_unique", "auto ${p} = std::make_unique<${T}>(${});"),
    ("vec", "std::vector", "std::vector<${int}> ${v}${};"),
    ("try", "try ... catch", "try {\n\t${}\n} catch (const std::exception& e) {\n\tstd::cerr << e.what() << '\\n';\n}"),
    ("ruleof5", "rule of five", "${T}(const ${T}&) = default;\n${T}& operator=(const ${T}&) = default;\n${T}(${T}&&) noexcept = default;\n${T}& operator=(${T}&&) noexcept = default;\n~${T}() = default;"),
];
const FOR_RUST: &[Row] = &[
    ("main", "fn main()", "fn main() {\n\t${}\n}"),
    ("fn", "fn name(...) -> T", "fn ${name}(${x: i32}) -> ${i32} {\n\t${}\n}"),
    ("println", "println!(\"{}\", ...)", "println!(\"${{}}\", ${value});"),
    ("let", "let x = ...", "let ${x} = ${value};"),
    ("letm", "let mut x = ...", "let mut ${x} = ${value};"),
    ("if", "if", "if ${condition} {\n\t${}\n}"),
    ("ife", "if ... else", "if ${condition} {\n\t${}\n} else {\n\t\n}"),
    ("for", "for x in ...", "for ${x} in ${items} {\n\t${}\n}"),
    ("fori", "for i in 0..n", "for ${i} in 0..${n} {\n\t${}\n}"),
    ("while", "while", "while ${condition} {\n\t${}\n}"),
    ("loop", "loop", "loop {\n\t${}\n}"),
    ("match", "match", "match ${value} {\n\t${pattern} => ${},\n\t_ => {}\n}"),
    ("iflet", "if let Some(x) = ...", "if let Some(${x}) = ${value} {\n\t${}\n}"),
    ("struct", "struct", "#[derive(Debug)]\nstruct ${Name} {\n\t${field}: ${Type},\n}"),
    ("enum", "enum", "#[derive(Debug)]\nenum ${Name} {\n\t${A},\n\t${B},\n}"),
    ("impl", "impl", "impl ${Name} {\n\tfn ${new}(${}) -> Self {\n\t\t\n\t}\n}"),
    ("trait", "trait", "trait ${Name} {\n\tfn ${method}(&self)${};\n}"),
    ("test", "#[test] fn", "#[test]\nfn ${it_works}() {\n\tassert_eq!(${}, ${});\n}"),
    ("tests", "#[cfg(test)] mod tests", "#[cfg(test)]\nmod tests {\n\tuse super::*;\n\n\t#[test]\n\tfn ${it_works}() {\n\t\t${}\n\t}\n}"),
    ("vec", "vec![...]", "let ${v}: Vec<${i32}> = vec![${}];"),
    ("result", "fn ... -> Result", "fn ${name}(${}) -> Result<${T}, ${String}> {\n\t\n\tOk(${})\n}"),
    ("readline", "read a line from stdin", "let mut ${line} = String::new();\nstd::io::stdin().read_line(&mut ${line}).expect(\"couldn't read input\");"),
];

pub fn for_lang(lang: Lang) -> Vec<&'static Row> {
    match lang {
        Lang::C => COMMON.iter().chain(FOR_C).collect(),
        Lang::Cpp => COMMON.iter().chain(FOR_CPP).collect(),
        Lang::Rust => FOR_RUST.iter().collect(),
        _ => vec![],
    }
}

/// The text, and the places Tab goes to: each is one or more ranges
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snippet {
    pub text: String,
    pub stops: Vec<Vec<Range<usize>>>,
}

/// `${name}` as in our lists: in order, the same name is the same field
pub fn ours(template: &str) -> Snippet {
    let mut s = Snippet::default();
    let mut names: Vec<&str> = vec![];
    let mut rest = template;
    while let Some(n) = rest.find("${") {
        s.text.push_str(&rest[..n]);
        // `{}` may be the name
        let mut deep = 0;
        let end = rest[n + 1..].find(|c| {
            deep += i32::from(c == '{') - i32::from(c == '}');
            deep == 0
        });
        let Some(end) = end.map(|e| n + 1 + e) else { break };
        let name = &rest[n + 2..end];
        let from = s.text.len();
        s.text.push_str(name);
        let range = from..s.text.len();
        match names.iter().position(|x| *x == name).filter(|_| !name.is_empty()) {
            Some(i) => s.stops[i].push(range),
            None => {
                names.push(name);
                s.stops.push(vec![range]);
            }
        }
        rest = &rest[end + 1..];
    }
    s.text.push_str(rest);
    s
}

/// The language server's: $1, ${1:name}, ${1|a,b|}, $0 is last
pub fn theirs(template: &str) -> Snippet {
    fn read(chars: &mut std::iter::Peekable<std::str::Chars>, inside: bool, text: &mut String, stops: &mut Vec<(u32, Range<usize>)>) {
        while let Some(c) = chars.next() {
            match c {
                '\\' => text.extend(chars.next()),
                '}' if inside => return,
                '$' => {
                    let braces = chars.next_if_eq(&'{').is_some();
                    let mut name = String::new();
                    while let Some(d) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                        name.push(d);
                    }
                    let from = text.len();
                    if braces {
                        match chars.next() {
                            Some(':') => read(chars, true, text, stops),
                            Some('|') => {
                                let list: String = chars.by_ref().take_while(|c| *c != '|').collect();
                                chars.next();
                                text.push_str(list.split(',').next().unwrap_or(""));
                            }
                            _ => {}
                        }
                    }
                    if let Ok(n) = name.parse() {
                        stops.push((n, from..text.len()));
                    } else if name.is_empty() && !braces {
                        text.push('$');
                    }
                }
                c => text.push(c),
            }
        }
    }
    let (mut text, mut found) = (String::new(), vec![]);
    read(&mut template.chars().peekable(), false, &mut text, &mut found);
    found.sort_by_key(|f| if f.0 == 0 { u32::MAX } else { f.0 });
    let mut stops: Vec<Vec<Range<usize>>> = vec![];
    let mut last = None;
    for (n, r) in found {
        match stops.last_mut().filter(|_| last == Some(n)) {
            Some(s) => s.push(r),
            None => stops.push(vec![r]),
        }
        last = Some(n);
    }
    Snippet { text, stops }
}

/// Fields that are being filled in: they move as you type
pub struct Fields {
    stops: Vec<Vec<(Pos, Pos)>>,
    pub now: usize,
}

/// Puts it in place of what's between, its lines indented like the first
pub fn insert(t: &mut Text, from: Pos, to: Pos, s: &Snippet) -> Option<Fields> {
    let l = t.line(from.line);
    let indent = l[..l.len() - l.trim_start().len()].to_string();
    let unit = t.unit();
    let mut text = String::new();
    // where each byte of the snippet ends up
    let mut places = Vec::with_capacity(s.text.len() + 1);
    let mut here = from;
    for c in s.text.chars() {
        places.extend(std::iter::repeat_n(here, c.len_utf8()));
        let new = match c {
            '\n' => format!("\n{indent}"),
            '\t' => unit.clone(),
            c => c.into(),
        };
        here = if c == '\n' { at(here.line + 1, indent.len()) } else { at(here.line, here.col + new.len()) };
        text += &new;
    }
    places.push(here);
    t.pause();
    t.edit(vec![Edit::new(from, to, text)], None, Step::Alone);
    let stops: Vec<Vec<(Pos, Pos)>> = s.stops.iter().map(|s| s.iter().map(|r| (places[r.start], places[r.end])).collect()).collect();
    if stops.is_empty() {
        t.go(here);
        return None;
    }
    let f = Fields { stops, now: 0 };
    f.show(t);
    // one empty place: nothing to go through
    (f.stops.len() > 1).then_some(f)
}

impl Fields {
    fn show(&self, t: &mut Text) {
        t.select(self.stops[self.now].iter().map(|(a, b)| Sel { anchor: *a, head: *b }).collect());
    }
    /// Tab, Shift+Tab. False: that was the last.
    pub fn go(&mut self, forward: bool, t: &mut Text) -> bool {
        if !forward {
            self.now = self.now.saturating_sub(1);
        } else if self.now + 1 < self.stops.len() {
            self.now += 1;
        } else {
            return false;
        }
        self.show(t);
        self.now + 1 < self.stops.len()
    }
    pub fn moved(&mut self, edits: &[Edit]) {
        for e in edits {
            for (a, b) in self.stops.iter_mut().flatten() {
                // what's typed at either end of a field is in it
                (*a, *b) = (e.moves(*a, false), e.moves(*b, true));
            }
        }
    }
    /// Still in the field?
    pub fn holds(&self, p: Pos) -> bool {
        self.stops[self.now].iter().any(|(a, b)| *a <= p && p <= *b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        let s = ours("for (${i} = 0; ${i} < ${n}; ++${i}) {\n\t${}\n}");
        assert_eq!(s.text, "for (i = 0; i < n; ++i) {\n\t\n}");
        assert_eq!(s.stops, [vec![5..6, 12..13, 21..22], vec![16..17], vec![27..27]]);
        assert_eq!(ours("println!(\"${{}}\", ${v});").text, "println!(\"{}\", v);");
        let s = theirs("f(${1:int ${2:a}}, $1)$0 \\$x ${3|one,two|}");
        assert_eq!(s.text, "f(int a, ) $x one");
        assert_eq!(s.stops, [vec![2..7, 9..9], vec![6..7], vec![14..17], vec![10..10]]);
        for lang in [Lang::C, Lang::Cpp, Lang::Rust] {
            for (_, _, t) in for_lang(lang) {
                let s = ours(t);
                assert!(!s.text.contains("${"), "{t}");
            }
        }
    }

    #[test]
    fn filling_them_in() {
        let mut t = Text::new("{\n    for\n}", Lang::C);
        let s = ours("for (${i} = 0; ${i} < ${n}; ++${i}) {\n\t${}\n}");
        let mut f = insert(&mut t, at(1, 4), at(1, 7), &s).unwrap();
        t.take_changes();
        t.type_in("j");
        t.type_in("k");
        f.moved(&t.take_changes());
        assert_eq!(t.line(1), "    for (jk = 0; jk < n; ++jk) {");
        assert!(f.go(true, &mut t));
        t.type_in("9");
        f.moved(&t.take_changes());
        assert!(!f.go(true, &mut t), "the last one");
        assert_eq!((t.all().as_str(), t.head()), ("{\n    for (jk = 0; jk < 9; ++jk) {\n        \n    }\n}", at(2, 8)));
        while t.undo() {}
        assert_eq!(t.all(), "{\n    for\n}");
    }
}
