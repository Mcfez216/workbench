//! Compiler explorer, side by side: the sandbox's code compiled two ways
//! (gcc against clang, -O0 against -O2...), with how many instructions each
//! function became. Watch a loop vanish at -O2, or see two compilers pick
//! different instructions for the same line. Sandbox → Compare.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlSelectElement};

use crate::app::{self, Tab};
use crate::dom::{El, button, div, el, select, span};

const LEVELS: [&str; 5] = ["-O0", "-O1", "-O2", "-O3", "-Os"];

fn compilers(lang: &str) -> [&'static str; 2] {
    if lang == "c" { ["gcc", "clang"] } else { ["g++", "clang++"] }
}

struct Asked {
    page: El,
    lang: String,
    source: String,
    /// Compiler and level
    sides: [(String, String); 2],
    /// Which drawing it is: a slow answer to an older question isn't shown
    turn: u32,
}
type Shared = Rc<RefCell<Asked>>;

fn text(line: &Value) -> &str {
    line["text"].as_str().unwrap_or("")
}

/// Instructions per function, from the filtered listing
fn per_function(lines: &[Value]) -> Vec<(String, u32)> {
    let mut found: Vec<(String, u32)> = vec![];
    let mut now = None;
    for l in lines {
        let (whole, t) = (text(l), text(l).trim());
        let label = whole.trim_end().strip_suffix(':').is_some_and(|n| !n.is_empty() && !n.contains(':') && !n.starts_with(['.', ' ', '\t']));
        if l["label"] == true || label {
            if !t.starts_with(".L") {
                let name = t.strip_suffix(':').unwrap_or(t);
                now = Some(found.iter().position(|f| f.0 == name).unwrap_or_else(|| {
                    found.push((name.into(), 0));
                    found.len() - 1
                }));
            }
        } else if let Some(i) = now
            && !t.is_empty()
            && !t.starts_with(['.', ';'])
        {
            found[i].1 += 1;
        }
    }
    found
}

async fn open() -> Result<(), String> {
    thread_local!(static LAST: RefCell<Option<Shared>> = const { RefCell::new(None) });
    let Some(app::Sandbox { lang, source, .. }) = app::sandbox() else {
        app::toast("Open the sandbox (F4) and write some code first", "error", 3500);
        return Ok(());
    };
    if lang == "rust" {
        app::toast("Compare is for C and C++ (Rust: switch the optimisation level in the sandbox's Assembly view)", "info", 7000);
        return Ok(());
    }
    let first = compilers(&lang)[0];
    let before = LAST.take().filter(|_| app::is_open("asm-compare"));
    let state = before.unwrap_or_else(|| Rc::new(RefCell::new(Asked { page: div("asmcmp"), lang: String::new(), source: String::new(), sides: Default::default(), turn: 0 })));
    {
        let mut s = state.borrow_mut();
        if !compilers(&lang).contains(&&*s.sides[0].0) {
            s.sides = [(first.into(), "-O0".into()), (first.into(), "-O2".into())];
        }
        (s.lang, s.source) = (lang, source);
    }
    let page = state.borrow().page.clone();
    app::open_tab(Tab { id: "asm-compare", kind: "asm-compare", title: "Compare: assembly", again: None }, move |tab| tab.add(page), || {});
    LAST.set(Some(state.clone()));
    draw(state).await;
    Ok(())
}

async fn compiled(lang: &str, source: &str, (compiler, level): &(String, String)) -> Value {
    let std = if lang == "c" { "c17" } else { "c++20" };
    app::call("sandbox.asm", json!({ "source": source, "compiler": compiler, "std": std, "opt": level, "lang": lang }))
        .await
        .unwrap_or_else(|e| json!({ "ok": false, "problems": [{ "severity": "error", "message": e }] }))
}

async fn draw(state: Shared) {
    let (page, lang, source, sides, turn) = {
        let mut s = state.borrow_mut();
        s.turn += 1;
        (s.page.clone(), s.lang.clone(), s.source.clone(), s.sides.clone(), s.turn)
    };
    let again = state.clone();
    let head = div("asmcmp-head").kid((
        el("strong").kid("The sandbox's code, compiled two ways"),
        button("btn small", "Take the sandbox's code again").click(move || {
            if let Some(sb) = app::sandbox() {
                again.borrow_mut().source = sb.source;
            }
            spawn_local(draw(again.clone()));
        }),
        span("muted small", "Try: -O0 against -O2 (a loop folds into its answer), or gcc against clang at -O2."),
    ));
    page.clear();
    page.add(&head);
    let results = [compiled(&lang, &source, &sides[0]).await, compiled(&lang, &source, &sides[1]).await];
    if state.borrow().turn != turn {
        return;
    }
    let grid = div("asmcmp-grid");
    for (i, r) in results.iter().enumerate() {
        let pick = |options: &[&str], value: &str, tip, set: fn(&mut (String, String), String)| {
            let (state, menu) = (state.clone(), select(options, value, tip));
            let me = menu.clone();
            menu.on("change", move |_: Event| {
                set(&mut state.borrow_mut().sides[i], me.is::<HtmlSelectElement>().value());
                spawn_local(draw(state.clone()));
            })
        };
        let lines = r["lines"].as_array().filter(|_| r["ok"] == true).map_or(&[][..], Vec::as_slice);
        let (listing, note) = if r["ok"] == true {
            let count = lines.iter().filter(|l| l["label"] != true && !text(l).trim().is_empty() && !text(l).trim().starts_with('.')).count();
            (lines.iter().map(text).collect::<Vec<_>>().join("\n"), format!("{count} instructions"))
        } else {
            let mut said = String::from("; doesn't compile");
            for p in r["problems"].as_array().into_iter().flatten().filter(|p| p["severity"] == "error") {
                let line = p["line"].as_u64().map_or(String::new(), |l| format!("line {l}: "));
                said += &format!("\n; {line}{}", p["message"].as_str().unwrap_or(""));
            }
            (said, "compile errors".into())
        };
        grid.add(div("asmcmp-side").kid((
            div("asmcmp-tools").kid((pick(&compilers(&lang), &sides[i].0, "Compiler", |s, v| s.0 = v), pick(&LEVELS, &sides[i].1, "Optimisation", |s, v| s.1 = v), span("muted small", &note))),
            el("pre").class("asmcmp-code").kid(listing),
        )));
    }
    page.add((grid, div("asmcmp-summary").kid(results.iter().all(|r| r["ok"] == true).then(|| table(&results, &sides)))));
}

/// Per function, where the two differ most
fn table(results: &[Value; 2], sides: &[(String, String); 2]) -> El {
    let [a, b] = [0, 1].map(|i| per_function(results[i]["lines"].as_array().map_or(&[], Vec::as_slice)));
    let in_ = |list: &[(String, u32)], name: &str| list.iter().find(|f| f.0 == name).map(|f| f.1);
    let mut rows: Vec<_> = a.iter().map(|(name, n)| (name.clone(), Some(*n), in_(&b, name))).collect();
    rows.extend(b.iter().filter(|(name, _)| in_(&a, name).is_none()).map(|(name, n)| (name.clone(), None, Some(*n))));
    rows.sort_by_key(|(_, x, y)| std::cmp::Reverse(x.unwrap_or(0).abs_diff(y.unwrap_or(0))));
    let label = |s: &(String, String)| el("th").kid(format!("{} {}", s.0, s.1));
    let count = |n: Option<u32>| el("td").kid(n.map_or_else(|| "gone (inlined or removed)".into(), |n| n.to_string()));
    let t = el("table").class("asmcmp-table").kid(el("tr").kid((el("th").kid("Function"), label(&sides[0]), label(&sides[1]))));
    for (name, x, y) in rows.into_iter().take(20) {
        t.add(el("tr").kid((el("td").kid(name), count(x), count(y))));
    }
    t
}

pub fn init() {
    app::command("sandbox.compare", "Sandbox: compare the assembly two ways (compilers, -O levels)", &[], false, open);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_per_function() {
        let lines: Vec<Value> = ["main:", "\tpush rbp", "\t.cfi_startproc", ".L2:", "\tret", "sum(int, int):", "\tadd eax, 1", "", "; note"].iter().map(|t| json!({ "text": t })).collect();
        assert_eq!(per_function(&lines), [("main".into(), 2), ("sum(int, int)".into(), 1)]);
    }
}
