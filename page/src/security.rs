//! The Security menu: how a program is protected (and the same program built
//! three ways, to see what each flag changes), a look inside a binary,
//! fuzzing with libFuzzer, clang-tidy's secure-coding checks, and the
//! functions that can't be used safely.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlInputElement};

use crate::app::{self, Close, Dialog, Status, Tab};
use crate::dom::{El, button, div, el, link_to, p, span};

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}
fn kilobytes(v: &Value) -> String {
    format!("{:.1} KB", v["size"].as_f64().unwrap_or(0.0) / 1024.0)
}
fn row(cells: impl IntoIterator<Item = El>) -> El {
    el("tr").kid(cells.into_iter().collect::<Vec<_>>())
}
fn cell(text: &str) -> El {
    el("td").kid(text)
}
fn heads(names: &[&str]) -> El {
    row(names.iter().map(|n| el("th").kid(*n)))
}
fn file_here() -> Option<String> {
    app::cursor().map(|c| c.file).filter(|f| !f.is_empty())
}
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// ---- which program?

async fn pick_program(title: &str) -> Result<Option<String>, String> {
    let file = file_here();
    let r = app::call("security.binaries", json!({ "file": file })).await?;
    let (close, rows) = (Close::default(), div("pick-list"));
    for b in list(&r, "binaries") {
        let (path, close) = (text(b, "path").to_string(), close.clone());
        let row = el("button").attr("type", "button").class("list-row pick").kid((span("grow", text(b, "label")), span("muted path", &app::path_text(&path))));
        rows.add(row.click(move || close.with(format!("={path}"))));
    }
    if list(&r, "binaries").is_empty() {
        rows.add(p("No built programs found near this file. Build one (F9), run the sandbox, or choose another file.").class("muted"));
    }
    let answer = Dialog { title, width: "52em", buttons: &[("Cancel", ""), ("Another file...", "other")], main: None }.show(rows, close).await.unwrap_or_default();
    if let Some(path) = answer.strip_prefix('=') {
        return Ok(Some(path.into()));
    }
    if answer != "other" {
        return Ok(None);
    }
    let usual = file.map_or_else(|| "~/".into(), |f| f.rsplit_once('.').filter(|(_, ext)| !ext.contains('/')).map_or(f.clone(), |(stem, _)| stem.into()));
    let Some(typed) = app::prompt(title, "Path to the program", &usual, "", "").await.filter(|t| !t.is_empty()) else { return Ok(None) };
    match typed.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with('/')) {
        Some(rest) => Ok(Some(format!("{}{rest}", text(&app::call("app.info", json!({})).await?, "home")))),
        None => Ok(Some(typed)),
    }
}

// ---- hardening

fn mark(on: &Value) -> El {
    if on == true { span("sec-on", "✓") } else { span("sec-off", "✗") }
}

/// The Hardening tab, empty
fn hardening_page() -> El {
    thread_local!(static PAGE: RefCell<Option<El>> = const { RefCell::new(None) });
    let page = PAGE.take().filter(|_| app::is_open("hardening")).unwrap_or_else(|| div("page"));
    PAGE.set(Some(page.clone()));
    let mine = page.clone();
    app::open_tab(Tab { id: "hardening", kind: "hardening", title: "Hardening", again: None }, move |tab| tab.add(mine), || {});
    page.clear();
    page
}

async fn hardening() -> Result<(), String> {
    let Some(exe) = pick_program("Which program?").await? else { return Ok(()) };
    let r = app::call("security.checksec", json!({ "exe": exe })).await?;
    let table = el("table").class("sec-table").kid(heads(&["", "Protection", "Here", "What it stops", "How to turn it on"]));
    for x in list(&r, "items") {
        let sign = if x["id"] == "symbols" || x["id"] == "sanitizers" { span("muted", "·") } else { mark(&x["on"]) };
        table.add(row([el("td").kid(sign), cell(text(x, "name")), cell(text(x, "state")), cell(text(x, "what")), el("td").kid(el("code").kid(text(x, "how")))]));
    }
    hardening_page().add((
        div("md").kid((
            el("h1").kid("How is it protected?"),
            p(&app::path_text(text(&r, "exe"))).class("muted path"),
            p("Each line is a protection the compiler and linker can build in. None of them fixes a bug: they make a bug much harder to turn into an attack."),
        )),
        table,
        div("row").attr("style", "margin-top: 1em").kid((
            button("btn", "Another program...").click(|| app::run("security.hardening")),
            button("btn primary", "Build the sandbox program three ways and compare").click(|| app::run("security.compare")),
        )),
    ));
    Ok(())
}

async fn compare() -> Result<(), String> {
    let Some(sb) = app::sandbox() else {
        app::run_and_wait("sandbox.open").await;
        app::toast("Here's the sandbox: put a program in it, then compare again.", "info", 6000);
        return Ok(());
    };
    app::start_run("Hardening: three builds");
    let r = app::call("security.compare", json!({ "source": sb.source, "lang": sb.lang })).await.inspect_err(|_| app::status("build", "", Status::default()))?;
    app::finish_run(&json!({ "code": 0, "problems": [] }), "Hardening: built three ways", None);
    let variants = list(&r, "variants");
    let ok: Vec<&Value> = variants.iter().filter(|v| v["ok"] == true).collect();
    let states = |v: &Value| list(v, "checks").iter().map(|c| c["state"].clone()).collect::<Vec<_>>();
    let same = ok.len() == 3 && states(ok[1]) == states(ok[2]);
    let each = |f: &dyn Fn(&Value) -> El| variants.iter().map(f).collect::<Vec<_>>();
    let table = el("table").class("sec-table").kid(el("tr").kid((el("th").kid("Protection"), each(&|v| el("th").kid(text(v, "label"))))));
    for (i, c) in ok.first().map_or(&[][..], |v| list(v, "checks")).iter().enumerate().filter(|(_, c)| c["id"] != "sanitizers") {
        let result = |v: &Value| if v["ok"] == true { el("td").kid((mark(&v["checks"][i]["on"]), " ", text(&v["checks"][i], "state"))) } else { cell("build failed") };
        table.add(el("tr").kid((cell(text(c, "name")).tip(text(c, "what")), each(&result))));
    }
    table.add(el("tr").kid((cell("Size"), each(&|v| cell(&if v["ok"] == true { kilobytes(v) } else { String::new() })))));
    let flags = |v: &Value| list(v, "flags").iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
    table.add(el("tr").kid((cell("Flags"), each(&|v| el("td").kid(el("code").class("small").kid(flags(v)))))));
    let look: Vec<El> = ok
        .iter()
        .map(|v| {
            let exe = text(v, "exe").to_string();
            button("btn small", &format!("Inspect: {}", text(v, "label"))).click(move || inspect_program(exe.clone()))
        })
        .collect();
    hardening_page().add((
        div("md").kid((
            el("h1").kid("The same program, three ways"),
            p(&format!("The sandbox program, built with {}: everything switched off, the compiler's own defaults, and fully hardened.", text(&r, "compiler"))),
            same.then(|| p("Your compiler's defaults are already hardened (Ubuntu and Fedora build this way out of the box). The \"everything off\" column is what a program from an old compiler, or built carelessly, looks like.").class("muted")),
        )),
        table,
        p("Try it: put \"Break it: stack buffer overflow\" in the C sandbox, compare, then run each program from the binary inspector's folder. The canary turns a silent overwrite into \"stack smashing detected\".").class("muted small"),
        div("row").kid(look),
    ));
    Ok(())
}

// ---- the binary inspector

const VIEWS: [(&str, &str); 5] = [("overview", "Overview"), ("sections", "Sections"), ("symbols", "Symbols"), ("strings", "Strings"), ("disasm", "Disassembly")];

struct Inspector {
    exe: RefCell<String>,
    view: Cell<&'static str>,
    data: RefCell<Value>,
    /// You may click another view before this one's answer is here
    turn: Cell<u32>,
    bar: El,
    filter: El,
    name: El,
    body: El,
}

fn inspect_program(exe: String) {
    thread_local!(static OPEN: RefCell<Option<Rc<Inspector>>> = const { RefCell::new(None) });
    let me = OPEN.take().filter(|_| app::is_open("inspect")).unwrap_or_else(|| {
        Rc::new(Inspector {
            exe: RefCell::default(),
            view: Cell::new("overview"),
            data: RefCell::default(),
            turn: Cell::new(0),
            bar: div("choices").attr("role", "tablist"),
            filter: el("input").class("field").attr("type", "search").attr("placeholder", "Filter").attr("aria-label", "Filter"),
            name: span("muted path grow", ""),
            body: div("page inspect-body"),
        })
    });
    OPEN.set(Some(me.clone()));
    let new = me.clone();
    app::open_tab(Tab { id: "inspect", kind: "inspect", title: "Inspect", again: None }, move |tab| new.build(&tab), || {});
    me.name.set_text_content(Some(&app::path_text(&exe)));
    me.exe.replace(exe);
    me.show("overview", None);
}

impl Inspector {
    fn build(self: &Rc<Self>, tab: &El) {
        for (view, label) in VIEWS {
            let me = self.clone();
            self.bar.add(button("choice", label).attr("data-v", view).click(move || me.show(view, None)));
        }
        let (typed, folder) = (self.clone(), self.clone());
        let filter = self.filter.clone().on("input", move |_: Event| typed.draw());
        tab.add((
            div("toolbar").kid((
                &self.bar,
                filter,
                &self.name,
                button("btn small", "Another program...").click(|| app::run("security.inspect")),
                button("btn small", "Terminal there").click(move || app::run_with("term.new", folder.exe.borrow().rsplit_once('/').map_or("", |f| f.0))),
            )),
            &self.body,
        ));
    }

    fn show(self: &Rc<Self>, view: &'static str, symbol: Option<String>) {
        self.view.set(view);
        for (v, _) in VIEWS {
            if let Some(b) = self.bar.find(&format!("[data-v={v}]")) {
                let _ = b.set_attribute("aria-pressed", if v == view { "true" } else { "false" });
            }
        }
        self.body.clear();
        self.body.add(p("Reading...").class("muted"));
        self.data.replace(Value::Null);
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let me = self.clone();
        spawn_local(async move {
            let mut asked = json!({ "exe": *me.exe.borrow(), "what": view });
            if let Some(s) = symbol {
                asked["symbol"] = s.into();
            }
            let answer = app::call("security.inspect", asked).await;
            if me.turn.get() != turn {
                return;
            }
            match answer {
                Ok(d) => {
                    me.data.replace(d);
                    me.draw();
                }
                Err(e) => {
                    me.body.clear();
                    me.body.add(p(&e));
                }
            }
        });
    }

    fn draw(self: &Rc<Self>) {
        let d = self.data.borrow();
        if d.is_null() {
            return;
        }
        let filter = self.filter.is::<HtmlInputElement>().value().trim().to_lowercase();
        let keep = |s: &str| s.to_lowercase().contains(&filter);
        let rows = |key: &'static str| list(&d, "rows").iter().filter(move |r| keep(text(r, key)));
        let small = |s: &str| p(s).class("muted small");
        self.body.clear();
        match self.view.get() {
            "overview" => {
                let libs = list(&d, "libs").iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                let facts = [
                    ("Size", kilobytes(&d)),
                    ("Format", format!("{}, {}", text(&d, "class"), text(&d, "machine"))),
                    ("Type", text(&d, "type").into()),
                    ("Starts at", text(&d, "entry").into()),
                    ("Libraries", if libs.is_empty() { "none (static)".into() } else { libs }),
                ];
                self.body.add(div("md").kid((
                    el("h2").kid(file_name(text(&d, "exe"))),
                    el("table").class("keys-table").kid(facts.iter().map(|(k, v)| row([cell(k).class("muted"), cell(v)])).collect::<Vec<_>>()),
                    el("h3").kid("Protections"),
                    el("table").class("keys-table").kid(list(&d, "checksec").iter().map(|x| row([cell(text(x, "name")), cell(text(x, "state"))])).collect::<Vec<_>>()),
                    small("Sections: how the file is laid out. Symbols: the names in it (functions, globals). Strings: readable text inside (passwords hide here more often than you'd think). Disassembly: the machine code, as instructions."),
                )));
            }
            "sections" => {
                let table = el("table").class("sec-table mono").kid(heads(&["Name", "Type", "Address", "Size", "Flags"]));
                for r in rows("name") {
                    let size = r["size"].as_str().map_or_else(|| r["size"].to_string(), String::from);
                    table.add(row([cell(text(r, "name")), cell(text(r, "type")), cell(text(r, "addr")), cell(&size), cell(text(r, "flags")).tip("A alloc · W write · X execute")]));
                }
                self.body.add((table, small(".text is the code (flags AX: loaded, executable), .rodata constants and string literals, .data and .bss global variables, .got / .plt the tables used to call shared libraries.")));
            }
            "symbols" => {
                let table = el("table").class("sec-table mono").kid(heads(&["Address", "Kind", "Name"]));
                for r in rows("pretty") {
                    let (me, name) = (self.clone(), text(r, "name").to_string());
                    let shown = if text(r, "kind").contains("code") { el("td").kid(link_to(text(r, "pretty"), move || me.show("disasm", Some(name.clone())))) } else { cell(text(r, "pretty")) };
                    table.add(row([cell(text(r, "addr")), cell(text(r, "kind")), shown]));
                }
                self.body.add((small("Click a function to disassemble it."), table));
            }
            "strings" => {
                let table = el("table").class("sec-table mono").kid(heads(&["Offset", "Text"]));
                for r in rows("text").take(2000) {
                    let offset = r["offset"].as_str().map_or_else(|| r["offset"].to_string(), String::from);
                    table.add(row([cell(&offset), cell(text(r, "text"))]));
                }
                self.body.add(table);
            }
            _ => {
                let lines: Vec<&str> = text(&d, "text").split('\n').filter(|l| keep(l)).collect();
                let of = d["symbol"].as_str().map_or_else(|| "All the code (Symbols → click a function for just that one).".into(), |s| format!("{s}. Symbols → click another function."));
                self.body.add((small(&of), el("pre").class("disasm").kid(lines.join("\n"))));
            }
        }
    }
}

// ---- fuzzing

async fn fuzz() -> Result<(), String> {
    if let Some(sb) = app::sandbox().filter(|_| app::active_tab().as_deref() == Some("sandbox")) {
        return fuzz_run(json!({ "source": sb.source, "lang": sb.lang })).await;
    }
    let Some(file) = file_here().filter(|f| f.rsplit_once('.').is_some_and(|(_, ext)| ["c", "cpp", "cc", "cxx"].contains(&ext))) else {
        app::toast("Open a C or C++ file (or the sandbox) to fuzz", "info", 3500);
        return Ok(());
    };
    app::save_if_changed(&file).await?;
    if text(&app::call("files.read", json!({ "file": file })).await?, "text").contains("LLVMFuzzerTestOneInput") {
        return fuzz_run(json!({ "file": file })).await;
    }
    let none = p(&format!("{} has no fuzz target yet: a small function libFuzzer calls with its generated inputs.", file_name(&file)));
    let f = app::function_here();
    if f.is_null() {
        app::ask("Fuzz", "46em", el("div").kid((none, p("Put the cursor inside the function you want to fuzz, then try again.").class("muted"))), &[("OK", "ok")]).await;
        return Ok(());
    }
    let name = text(&f, "name");
    let body = el("div").kid((none, el("p").kid(("Make one that calls ", el("code").kid(name), "?"))));
    if app::ask("Fuzz", "46em", body, &[("Cancel", "no"), (&format!("Make fuzz_{name}"), "yes")]).await.as_deref() != Some("yes") {
        return Ok(());
    }
    let r = app::call("security.fuzzTemplate", json!({ "file": file, "func": name, "signature": f["signature"] })).await?;
    app::open_file(text(&r, "file")).await?;
    let made = if app::truthy(&r["existed"]) { "Already there" } else { "Made" };
    app::toast(&format!("{made}: {}. Fill in the TODO if there is one, then Security → Fuzz this file.", file_name(text(&r, "file"))), "ok", 9000);
    Ok(())
}

async fn seconds() -> u64 {
    app::remembered("fuzz.seconds", json!(30)).await.as_u64().unwrap_or(30)
}

async fn fuzz_run(mut what: Value) -> Result<(), String> {
    let asked = seconds().await;
    what["seconds"] = asked.into();
    app::start_run("Fuzz: building with clang");
    let r = app::call("security.fuzz", what).await.inspect_err(|_| app::status("build", "", Status::default()))?;
    let secs = r["seconds"].as_u64().unwrap_or(asked);
    app::finish_run(&r, &format!("Fuzzing for {secs} s"), Some("Fuzz target doesn't build"));
    if r["ok"] == true {
        app::show_panel("terminal");
        app::toast(&format!("Fuzzing for {secs} seconds. A crash lands in Problems; Security → Fuzz crashes shows the input that did it."), "ok", 8000);
    }
    Ok(())
}

async fn crashes() -> Result<(), String> {
    let sandbox = app::sandbox().filter(|_| app::active_tab().as_deref() == Some("sandbox"));
    let asked = match (sandbox, file_here()) {
        (Some(sb), _) => json!({ "source": "", "lang": sb.lang }),
        (None, Some(f)) => json!({ "file": f }),
        _ => {
            app::toast("Open the fuzz target (or the sandbox) first", "info", 3500);
            return Ok(());
        }
    };
    let r = app::call("security.crashes", asked).await?;
    let found = list(&r, "crashes");
    if found.is_empty() {
        app::toast("No crashes found (yet). Fuzz for longer, or the code is solid against what it tried.", "ok", 6000);
        return Ok(());
    }
    let body = el("div");
    for c in found.iter().take(10) {
        let short: String = text(c, "name").chars().take(14).collect();
        let again = json!({ "cwd": r["dir"], "command": format!("'{}' '{}'", text(&r, "exe"), text(c, "file")), "title": format!("fuzz: replay {short}") });
        let replay = button("btn small", "Run it again").click(move || {
            let again = again.clone();
            spawn_local(async move {
                match app::call("build.runProgram", again).await {
                    Ok(_) => app::show_panel("terminal"),
                    Err(e) => app::toast(&e, "error", 6000),
                }
            });
        });
        body.add(div("crash").kid((div("row").kid((el("b").kid(text(c, "kind")), span("muted", &format!("{} bytes", c["size"])), span("grow", ""), replay)), el("pre").class("hexdump").kid(text(c, "hex")))));
    }
    app::ask(&format!("Inputs that crashed it ({})", found.len()), "min(92vw, 90ch)", body, &[("OK", "ok")]).await;
    Ok(())
}

// ---- secure coding

async fn cert() -> Result<(), String> {
    let Some(file) = file_here() else {
        app::toast("Open a C or C++ file first", "info", 3500);
        return Ok(());
    };
    app::save_if_changed(&file).await?;
    app::start_run("clang-tidy: secure coding (CERT)");
    let mut r = app::call("security.cert", json!({ "file": file })).await.inspect_err(|_| app::status("build", "", Status::default()))?;
    let found = list(&r, "problems").len();
    r["code"] = u8::from(found > 0).into();
    app::finish_run(&r, "CERT checks: nothing found", Some(&format!("CERT checks: {found} finding{}", app::s(found as u64))));
    if found > 0 {
        app::show_panel("problems");
    }
    Ok(())
}

pub fn init() {
    app::command("security.hardening", "Hardening: how is this program protected?", &[], false, hardening);
    app::command("security.compare", "Hardening: build the sandbox three ways", &[], false, compare);
    app::command("security.inspect", "Inspect a binary (sections, symbols, strings, disassembly)", &[], false, || async {
        if let Some(exe) = pick_program("Inspect which program?").await? {
            inspect_program(exe);
        }
        Ok(())
    });
    app::command("security.fuzz", "Fuzz this file (libFuzzer)", &[], false, fuzz);
    app::command("security.fuzzSeconds", "Fuzz: how long...", &[], false, || async {
        let typed = app::prompt("Fuzz for", "Seconds per run", &seconds().await.to_string(), "", "").await;
        if let Some(n) = typed.and_then(|t| t.trim().parse::<f64>().ok()).filter(|n| *n > 0.0) {
            app::remember("fuzz.seconds", &json!(n.round().clamp(1.0, 600.0) as u64));
        }
        Ok(())
    });
    app::command("security.crashes", "Fuzz crashes: the inputs that did it", &[], false, crashes);
    app::command("security.cert", "Secure-coding check (clang-tidy CERT rules)", &[], false, cert);
    app::command("security.banned", "Unsafe functions: what they are", &[], false, || async {
        let table = el("table").class("sec-table");
        for (name, why) in app::banned().as_object().into_iter().flatten() {
            table.add(row([el("td").kid(el("code").kid(name)), cell(why.as_str().unwrap_or(""))]));
        }
        app::ask("Functions to avoid", "60em", table, &[("OK", "ok")]).await;
        Ok(())
    });
}
