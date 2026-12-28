//! The memory view: step through a program and see its memory as boxes and
//! arrows. Each function call is a box on the stack (newest on top) with its
//! variables; memory from malloc / new sits on the heap; every pointer is an
//! arrow to what it points at. ← and → (or the slider) move through the run,
//! backwards too. What changed since the step before is highlighted.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, ResizeObserver};

use crate::app::{self, Tab};
use crate::dom::{El, button, callback, div, document, el, later, span};
use crate::editor::{self, CodeView};

const C_EXAMPLE: &str = r#"#include <stdio.h>
#include <stdlib.h>

static void bump(int *x) {
    *x += 1;
}

int main(void) {
    int a[3] = {1, 2, 3};
    int *p = &a[1];
    int *h = malloc(sizeof *h);
    *h = 42;
    bump(p);
    printf("%d %d\n", a[1], *h);
    free(h);
    return 0;
}
"#;
const CPP_EXAMPLE: &str = r"#include <iostream>
#include <memory>
#include <vector>

int main() {
    std::vector<int> v{1, 2};
    v.push_back(3);
    auto p = std::make_unique<int>(7);
    int* raw = p.get();
    std::cout << *raw << '\n';
    return 0;
}
";

struct View {
    root: El,
    code: CodeView,
    run: El,
    slider: El,
    count: El,
    input: El,
    said: El,
    stack: El,
    heap: El,
    arrows: Element,
    memory: El,
    output: El,
    program: RefCell<(String, String)>,
    steps: RefCell<Vec<Value>>,
    end: RefCell<String>,
    at: Cell<usize>,
    watch: RefCell<Option<ResizeObserver>>,
}
thread_local! {
    static VIEW: RefCell<Option<Rc<View>>> = const { RefCell::new(None) };
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn short(v: &Value) -> String {
    let s = match v {
        Value::Null => "?".into(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    if s.chars().count() > 120 { s.chars().take(117).chain("...".chars()).collect() } else { s }
}
/// The end of an address on the stack is what differs
fn address(a: &str) -> String {
    if a.len() > 9 && a.starts_with("0x7ff") { format!("…{}", &a[a.len() - 4..]) } else { a.into() }
}
/// Has it a main()?
pub fn is_program(source: &str) -> bool {
    source.match_indices("main").any(|(n, _)| !source[..n].ends_with(|c: char| c.is_alphanumeric() || c == '_') && source[n + 4..].trim_start().starts_with('('))
}

impl View {
    fn build(root: El) -> Rc<View> {
        let step = |label: &str, tip: &str, by: isize| {
            button("btn", label).tip(tip).click(move || {
                if let Some(v) = view() {
                    v.go(v.at.get().saturating_add_signed(by));
                }
            })
        };
        let run = button("btn primary", "Run it").tip("Compile (-O0 -g) and record every line under gdb").click(|| {
            if let Some(v) = view() {
                spawn_local(v.record());
            }
        });
        let slider = el("input").attr("type", "range").attr("min", "0").attr("max", "0").attr("value", "0").class("viz-slider").attr("aria-label", "Step");
        let s = slider.is::<HtmlInputElement>();
        let slider = slider.on("input", move |_: Event| {
            if let Some(v) = view() {
                v.go(s.value().parse().unwrap_or(0));
            }
        });
        let input = el("textarea").class("field mono").attr("rows", "2").attr("placeholder", "Input for the program (what you would type), if it reads any").attr("spellcheck", "false");
        let (count, said, host, stack, heap, output) = (span("muted", ""), div("viz-status muted small"), div("viz-code"), div("viz-stack"), div("viz-heap"), el("pre").class("viz-out output"));
        let arrows = document().create_element_ns(Some("http://www.w3.org/2000/svg"), "svg").expect("an svg");
        let _ = arrows.set_attribute("class", "viz-arrows");
        let col = |title: &str, what: &El| div("viz-col").kid((div("viz-col-title").kid(title), what));
        let memory = div("viz-mem").kid((col("Stack (function calls)", &stack), col("Heap (malloc / new)", &heap)));
        let _ = memory.append_child(&arrows);
        let small = |t: &str| div("muted small").kid(t);
        root.add((
            div("toolbar").kid((&run, step("◄", "Step back (←)", -1), &slider, step("►", "Step forward (→)", 1), &count, span("grow", ""), span("muted small", "← → step · Home / End"))),
            div("viz-body").kid((div("viz-left").kid((&host, div("viz-io").kid((small("Input"), &input, small("Output"), &output)))), div("viz-right").kid((&said, &memory)))),
        ));
        root.set_tab_index(-1);
        let root = root.on("keydown", |e: KeyboardEvent| {
            let typing = e.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|t| t.closest("textarea, input").is_ok_and(|x| x.is_some()));
            let Some(v) = view().filter(|_| !typing) else { return };
            let to = match e.key().as_str() {
                "ArrowLeft" => v.at.get().saturating_sub(1),
                "ArrowRight" => v.at.get() + 1,
                "Home" => 0,
                "End" => usize::MAX,
                _ => return,
            };
            e.prevent_default();
            v.go(to);
        });
        let code = editor::reader(&host, "memory.cpp");
        let v = Rc::new(View {
            root,
            code,
            run,
            slider,
            count,
            input,
            said,
            stack,
            heap,
            arrows,
            memory,
            output,
            program: RefCell::default(),
            steps: RefCell::default(),
            end: RefCell::default(),
            at: Cell::new(0),
            watch: RefCell::default(),
        });
        if let Ok(w) = ResizeObserver::new(&callback(|_: JsValue| {
            if let Some(v) = view() {
                v.draw_arrows();
            }
        })) {
            w.observe(&v.memory);
            *v.watch.borrow_mut() = Some(w);
        }
        v
    }

    fn close(&self) {
        if let Some(w) = self.watch.borrow_mut().take() {
            w.disconnect();
        }
        self.code.close();
    }

    async fn record(self: Rc<Self>) {
        self.run.clone().off(true);
        self.said.set_text_content(Some("Running it under gdb, one line at a time..."));
        self.stack.clear();
        self.heap.clear();
        self.arrows.set_inner_html("");
        let (source, lang) = self.program.borrow().clone();
        let r = app::call("memviz.trace", json!({ "source": source, "lang": lang, "input": self.input.is::<HtmlTextAreaElement>().value() })).await;
        self.run.clone().off(false);
        let r = match r {
            Ok(r) => r,
            Err(e) => return self.said.set_text_content(Some(&e)),
        };
        if r["compiled"] != true {
            self.said.set_text_content(Some("It doesn't compile yet: see Problems."));
            app::finish_run(&json!({ "code": 1, "problems": r["problems"] }), "", Some("Memory view: compile errors"));
            return;
        }
        let steps = r["steps"].as_array().cloned().unwrap_or_default();
        let _ = self.slider.set_attribute("max", &steps.len().saturating_sub(1).to_string());
        if steps.is_empty() {
            return self.said.set_text_content(Some(&format!("Nothing to show ({}).", text(&r, "end"))));
        }
        *self.end.borrow_mut() = text(&r, "end").into();
        *self.steps.borrow_mut() = steps;
        self.go(0);
        let _ = self.root.focus();
    }

    fn go(&self, to: usize) {
        let steps = self.steps.borrow();
        if steps.is_empty() {
            return;
        }
        let at = to.min(steps.len() - 1);
        self.at.set(at);
        let (step, line) = (&steps[at], steps[at]["line"].as_u64().unwrap_or(0));
        self.slider.is::<HtmlInputElement>().set_value(&at.to_string());
        self.count.set_text_content(Some(&format!("step {} of {}", at + 1, steps.len())));
        if line > 0 {
            self.code.scroll_to(line as usize);
            self.code.mark(vec![line as u32]);
        }
        let said = match text(step, "note") {
            "" if at + 1 == steps.len() => format!("Last step: the program {}.", self.end.borrow()),
            "" => format!("About to run line {line}."),
            note => note.into(),
        };
        self.said.set_text_content(Some(&said));
        self.output.set_text_content(Some(text(step, "stdout")));

        self.stack.clear();
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let mut before = HashMap::new();
        for f in at.checked_sub(1).map_or(vec![], |n| list(&steps[n]["frames"])) {
            for v in list(&f["vars"]) {
                before.insert(format!("{}:{}:{}", f["func"], f["level"], v["name"]), v["value"].clone());
            }
        }
        for (n, f) in list(&step["frames"]).iter().enumerate() {
            let head = div("viz-frame-title").kid(format!("{}()", text(f, "func")).as_str()).kid(span("muted", &format!(" line {}", f["line"])));
            let frame = div(if n == 0 { "viz-frame top" } else { "viz-frame" }).kid(head);
            let vars = list(&f["vars"]);
            if vars.is_empty() {
                frame.add(div("muted small viz-empty").kid("no variables"));
            }
            for v in &vars {
                let changed = before.get(&format!("{}:{}:{}", f["func"], f["level"], v["name"])).is_some_and(|old| *old != v["value"]);
                let (name, id) = (text(v, "name"), format!("{}:{}", f["level"], text(v, "name")));
                let addr = text(v, "addr");
                let row = div(if changed { "viz-var changed" } else { "viz-var" }).attr("data-var", &id).tip(&format!("{} {name} at {} ({} bytes)", text(v, "type"), if addr.is_empty() { "?" } else { addr }, v["size"]));
                let value = if v["ptr"].is_null() { span("viz-val", &short(&v["value"])) } else { pointer(v, &id) };
                frame.add(row.kid((span("viz-name", name), span("viz-type muted", text(v, "type")), value, span("viz-addr muted", &address(addr)))));
            }
            self.stack.add(frame);
        }

        self.heap.clear();
        let blocks = list(&step["heap"]);
        if blocks.is_empty() {
            self.heap.add(div("muted small viz-empty").kid("nothing allocated (that a pointer points at)"));
        }
        for b in &blocks {
            let (kind, addr) = (text(b, "type"), text(b, "addr"));
            let head = div("viz-frame-title").kid(if kind.is_empty() { "memory" } else { kind }).kid(span("muted", &format!(" {addr}")));
            self.heap.add(div("viz-block").attr("data-heap", addr).tip(&format!("{kind} at {addr}")).kid((head, div("viz-val").kid(short(&b["value"]).as_str()))));
        }
        later(20, || {
            if let Some(v) = view() {
                v.draw_arrows();
            }
        });
    }

    /// From each pointer's dot to what it points at
    fn draw_arrows(&self) {
        let mem = &self.memory;
        let _ = self.arrows.set_attribute("width", &mem.scroll_width().to_string());
        let _ = self.arrows.set_attribute("height", &mem.scroll_height().to_string());
        let mut svg = String::from(r#"<defs><marker id="viz-head" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="currentColor"></path></marker></defs>"#);
        let base = mem.get_bounding_client_rect();
        let (left, top) = (base.left() - f64::from(mem.scroll_left()), base.top() - f64::from(mem.scroll_top()));
        let all = |what: &str| -> Vec<Element> {
            let found = mem.query_selector_all(what).ok();
            found.into_iter().flat_map(|l| (0..l.length()).filter_map(move |n| l.item(n))).filter_map(|n| n.dyn_into().ok()).collect()
        };
        let (vars, blocks) = (all("[data-var]"), all("[data-heap]"));
        for dot in all(".viz-dot") {
            let to = dot.get_attribute("data-to").unwrap_or_default();
            let Some((kind, id)) = to.split_once(':') else { continue };
            let heap = kind == "heap";
            let (list, name) = if heap { (&blocks, "data-heap") } else { (&vars, "data-var") };
            let Some(target) = list.iter().find(|e| e.get_attribute(name).as_deref() == Some(id)) else { continue };
            let (a, b) = (dot.get_bounding_client_rect(), target.get_bounding_client_rect());
            let (x1, y1) = (a.left() + a.width() / 2.0 - left, a.top() + a.height() / 2.0 - top);
            let (x2, y2) = (if heap { b.left() - 2.0 } else { b.right() + 2.0 } - left, b.top() + b.height() / 2.0 - top);
            let bend = if heap { (x2 - x1) / 2.0 } else { (y2 - y1).abs() / 3.0 + 30.0 }.max(40.0);
            let _ = write!(svg, r#"<path class="viz-arrow" marker-end="url(#viz-head)" d="M{x1:.1},{y1:.1} C{:.1},{y1:.1} {:.1},{y2:.1} {x2:.1},{y2:.1}"></path>"#, x1 + bend, if heap { x2 - bend } else { x2 + bend });
        }
        self.arrows.set_inner_html(&svg);
    }
}

fn pointer(v: &Value, id: &str) -> El {
    if app::truthy(&v["isNull"]) {
        return span("viz-val ptr", "⊘ NULL");
    }
    let t = &v["target"];
    let to = match text(t, "kind") {
        "" => String::new(),
        "var" => format!("var:{}:{}", t["level"], text(t, "name")),
        _ => format!("heap:{}", text(t, "addr")),
    };
    let inside = t["offset"].as_i64().filter(|n| *n != 0 && t["kind"] == "var").map_or(String::new(), |n| format!(" {} + {n} bytes", text(t, "name")));
    span("viz-val ptr", "").kid((span("viz-dot", "●").attr("data-from", id).attr("data-to", &to), span("muted small", &inside)))
}

fn view() -> Option<Rc<View>> {
    VIEW.with(|v| v.borrow().clone())
}

fn open(source: &str, lang: &str, title: &str) {
    app::open_tab(Tab { id: "memviz", kind: "memviz", title: "Memory view", again: None }, |root| drop(VIEW.with(|v| v.replace(Some(View::build(root))))), || {});
    app::on_close("memviz", || {
        if let Some(v) = VIEW.with(RefCell::take) {
            v.close();
        }
    });
    let Some(v) = view() else { return };
    *v.program.borrow_mut() = (source.into(), lang.into());
    v.steps.borrow_mut().clear();
    v.code.set_text(source);
    v.said.set_text_content(Some(&format!("{title}: press Run it.")));
    spawn_local(v.record());
}

fn lang_of(file: &str) -> &'static str {
    if file.ends_with(".c") { "c" } else { "cpp" }
}
fn name_of(lang: &str) -> &'static str {
    if lang == "c" { "the C sandbox" } else { "the C++ sandbox" }
}

/// What to show: the file you're in if it's a program, else the sandbox
async fn open_for(file: Option<String>) -> Result<(), String> {
    if let Some(file) = file {
        let r = app::call("files.read", json!({ "file": file })).await?;
        if is_program(text(&r, "text")) {
            open(text(&r, "text"), lang_of(&file), file.rsplit('/').next().unwrap_or(""));
        } else {
            app::toast("The memory view runs a whole program: this file has no main(). Try the sandbox (F4), or an exercise's test.", "info", 7000);
        }
        return Ok(());
    }
    let sandbox = app::sandbox();
    if let Some(s) = sandbox.as_ref().filter(|_| app::active_tab().as_deref() == Some("sandbox")) {
        if s.lang == "rust" {
            app::toast("The memory view is for C and C++. In Rust, the borrow checker does this job while compiling: the vault's ownership notes draw the same boxes and arrows.", "info", 9000);
        } else {
            open(&s.source, &s.lang, name_of(&s.lang));
        }
        return Ok(());
    }
    if let Some(e) = editor::active()
        && [".c", ".cpp", ".cc", ".cxx"].iter().any(|x| e.file().ends_with(x))
        && is_program(&e.text())
    {
        let file = e.file();
        open(&e.text(), lang_of(&file), file.rsplit('/').next().unwrap_or(""));
    } else if let Some(s) = sandbox.filter(|s| s.lang != "rust") {
        open(&s.source, &s.lang, "the sandbox");
    } else {
        let lang = if app::language() == "c" { "c" } else { "cpp" };
        open(if lang == "c" { C_EXAMPLE } else { CPP_EXAMPLE }, lang, "an example");
    }
    Ok(())
}

pub fn init() {
    app::command("memviz.open", "Visualise memory (step through a program)", &[], false, || open_for(None));
    app::command_with("memviz.file", "Visualise memory for a file", &[], open_for);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert!(is_program("int main (void)") && is_program(CPP_EXAMPLE));
        assert!(!is_program("int domain(void); // main"));
        assert_eq!(address("0x7ffe12345678"), "…5678");
        assert_eq!(address("0x55d0"), "0x55d0");
        assert_eq!(short(&json!(null)), "?");
        assert_eq!(short(&json!("я".repeat(200))).chars().count(), 120);
    }
}
