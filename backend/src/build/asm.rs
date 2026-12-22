//! A compiler's assembly, made readable: directives, debug sections and labels
//! nobody jumps to are left out, and each instruction knows which line of the
//! source it came from (from the `.loc` lines that -g leaves behind).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

#[derive(Serialize, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// The line in the source; 0: none, or in some other file
    pub src: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub label: bool,
}

pub fn readable(asm: &str, source: &str) -> Vec<Line> {
    static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*\.file\s+([0-9]+)\s+"([^"]*)"(?:\s+"([^"]*)")?"#).unwrap());
    static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\.(section|text|data|bss)\b\s*([^,\s]*)").unwrap());
    static LOCAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.L[A-Za-z0-9_]+").unwrap());
    static LOC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\.loc\s+([0-9]+)\s+([0-9]+)").unwrap());
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+#.*$").unwrap());
    let directive = |l: &str| l.trim_start().strip_prefix('.').map(|d| d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_string());
    let label = |l: &str| (!l.starts_with([' ', '\t', '#'])).then(|| l.trim_end().strip_suffix(':')).flatten().filter(|n| !n.is_empty()).map(String::from);

    let lines: Vec<&str> = asm.lines().collect();
    // the numbers the source has in .loc lines
    let file = |l: &&str| {
        let m = FILE.captures(l)?;
        let path = m.get(3).or(m.get(2))?.as_str();
        (path.rsplit(['/', '\\']).next()? == source).then(|| m[1].to_string())
    };
    let mine: HashSet<String> = lines.iter().filter_map(file).collect();

    // Only code and data are worth reading
    let mut on = true;
    let kept: Vec<&str> = lines
        .into_iter()
        .filter(|l| {
            if let Some(s) = SECTION.captures(l) {
                on = &s[1] != "section" || [".text", ".rodata", ".data", ".bss"].iter().any(|k| s[2].starts_with(k));
                return false;
            }
            // which line comes next counts wherever it is
            LOC.is_match(l) || (on && !matches!(directive(l).as_deref(), Some("pushsection" | "popsection" | "previous")))
        })
        .collect();
    let data = |l: &str| matches!(directive(l).as_deref(), Some("string" | "ascii" | "long" | "quad" | "word" | "byte" | "zero" | "value"));
    let uses = kept.iter().filter(|l| label(l).is_none() && (directive(l).is_none() || data(l)));
    let used: HashSet<&str> = uses.flat_map(|l| LOCAL.find_iter(l).map(|m| m.as_str())).collect();

    let (mut out, mut src) = (vec![], 0);
    for l in kept {
        if let Some(m) = LOC.captures(l) {
            src = if mine.contains(&m[1]) { m[2].parse().unwrap_or(0) } else { 0 };
        } else if l.trim().is_empty() || l.trim_start().starts_with('#') {
        } else if let Some(name) = label(l) {
            if !name.starts_with(".L") || used.contains(name.as_str()) {
                out.push(Line { text: name + ":", src: 0, label: true });
            }
        } else {
            match directive(l).as_deref() {
                Some("string" | "ascii") => out.push(Line { text: format!("        {}", l.trim().replace('\t', " ")), src: 0, label: false }),
                Some(_) => {}
                None => out.push(Line { text: format!("        {}", COMMENT.replace(l.trim(), "").replace('\t', " ")), src, label: false }),
            }
        }
    }
    out
}
