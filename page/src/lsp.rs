//! clangd and rust-analyzer, from the editor's side: completion, errors as
//! you type, hints, definitions, references, renaming, formatting. The
//! backend runs them and passes the messages on.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::{Rc, Weak};

use js_sys::{Function, Promise};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::app::{self, Status};
use crate::dom::{in_url, later};
use crate::editor::{self, Editor, Offer, Problem, from_server, to_server};
use crate::snippets::{Snippet, theirs};
use crate::text::{Edit, Pos, Text};

/// One program, for one project
struct Client {
    root: String,
    server: String,
    ids: Cell<u64>,
    waiting: RefCell<HashMap<u64, Function>>,
    /// Said before it was ready to listen
    early: RefCell<Option<Vec<Value>>>,
    can: RefCell<Value>,
    gone: Cell<bool>,
}

/// One file it looks after
pub struct File {
    client: Rc<Client>,
    uri: String,
    version: Cell<i64>,
    /// The version of the text it has
    sent: Cell<u64>,
    editor: Weak<Editor>,
}

thread_local! {
    static CLIENTS: RefCell<Vec<Rc<Client>>> = const { RefCell::new(vec![]) };
    /// Servers that aren't installed: said once, not tried again
    static MISSING: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    static SESSION: String = format!("{:x}{:x}", (js_sys::Math::random() * 1e15) as u64, js_sys::Date::now() as u64);
    static BUSY: Cell<u32> = const { Cell::new(0) };
}
fn session() -> String {
    SESSION.with(Clone::clone)
}

/// Windows: C:/x/y.cpp is file:///C:/x/y.cpp, the drive kept as it is
fn uri(path: &str) -> String {
    let drive = path.as_bytes().get(1) == Some(&b':');
    let parts: Vec<String> = path.split('/').enumerate().map(|(n, p)| if n == 0 && drive { p.into() } else { in_url(p) }).collect();
    format!("file://{}{}", if drive { "/" } else { "" }, parts.join("/"))
}
fn path(uri: &str) -> String {
    let p = uri.strip_prefix("file://").unwrap_or(uri);
    let p = js_sys::decode_uri_component(p).map_or(p.to_string(), String::from);
    if p.as_bytes().get(2) == Some(&b':') { p[1..].into() } else { p }
}

pub fn init() {
    app::on("lsp.message", |d| {
        if d["session"].as_str() == Some(&session())
            && let Some(c) = client(&d)
            && let Some(m) = d["message"].as_str().and_then(|m| serde_json::from_str::<Value>(m).ok())
        {
            c.heard(&m);
        }
    });
    app::on("lsp.exit", |d| {
        if d["session"].as_str() != Some(&session()) {
            return;
        }
        if let Some(c) = client(&d) {
            c.end();
        }
        app::status("lsp", "", Status::default());
    });
}
fn client(d: &Value) -> Option<Rc<Client>> {
    let server = d["server"].as_str().unwrap_or("clangd");
    CLIENTS.with(|c| c.borrow().iter().find(|c| Some(c.root.as_str()) == d["root"].as_str() && c.server == server).cloned())
}

impl Client {
    fn get(root: &str, server: &str) -> Option<Rc<Client>> {
        if MISSING.with(|m| m.borrow().iter().any(|m| m == server)) {
            return None;
        }
        if let Some(c) = client(&json!({ "root": root, "server": server })) {
            return Some(c);
        }
        let c = Rc::new(Client { root: root.into(), server: server.into(), ids: Cell::new(1), waiting: RefCell::default(), early: RefCell::new(Some(vec![])), can: RefCell::new(Value::Null), gone: Cell::new(false) });
        CLIENTS.with(|all| all.borrow_mut().push(c.clone()));
        let me = c.clone();
        spawn_local(async move {
            if let Err(why) = app::call("lsp.start", json!({ "root": me.root, "session": session(), "server": me.server })).await {
                me.end();
                let missing = why.contains("not installed");
                if missing {
                    MISSING.with(|m| m.borrow_mut().push(me.server.clone()));
                }
                let text = if missing { why } else { format!("{}: {why}", me.server) };
                return app::toast(&text, if missing { "info" } else { "error" }, 9000);
            }
            let hello = json!({
                "processId": null, "rootUri": uri(&me.root), "clientInfo": { "name": "MHDE" },
                "workspaceFolders": [{ "uri": uri(&me.root), "name": me.root.rsplit('/').next() }],
                "capabilities": {
                    "general": { "positionEncodings": ["utf-16"] },
                    "workspace": { "workspaceEdit": { "documentChanges": true }, "didChangeConfiguration": {}, "configuration": true },
                    "textDocument": {
                        "synchronization": {},
                        "completion": { "contextSupport": true, "completionItem": {
                            "snippetSupport": true, "documentationFormat": ["markdown", "plaintext"], "labelDetailsSupport": true, "insertReplaceSupport": false,
                            "resolveSupport": { "properties": ["documentation", "additionalTextEdits", "detail"] } } },
                        "hover": { "contentFormat": ["markdown", "plaintext"] },
                        "signatureHelp": { "contextSupport": true, "signatureInformation": { "documentationFormat": ["markdown", "plaintext"], "activeParameterSupport": true, "parameterInformation": { "labelOffsetSupport": true } } },
                        "definition": { "linkSupport": true }, "references": {}, "rename": {}, "formatting": {},
                        "publishDiagnostics": { "versionSupport": true },
                    },
                    "window": { "workDoneProgress": true },
                },
            });
            let answer = me.ask_now("initialize", hello).await;
            if me.gone.get() {
                return;
            }
            *me.can.borrow_mut() = answer["capabilities"].clone();
            me.say_now(&json!({ "method": "initialized", "params": {} }));
            let early = me.early.borrow_mut().take().unwrap_or_default();
            for m in early {
                me.say_now(&m);
            }
            let title = format!("{} running for {}", me.server, me.root);
            app::status("lsp", &me.server, Status { order: 20, title: &title, ..Status::default() });
        });
        Some(c)
    }

    fn end(&self) {
        self.gone.set(true);
        CLIENTS.with(|all| all.borrow_mut().retain(|c| !std::ptr::eq(&**c, self)));
        for (_, f) in self.waiting.borrow_mut().drain() {
            let _ = f.call0(&JsValue::NULL);
        }
    }

    fn say_now(&self, message: &Value) {
        let mut m = message.clone();
        m["jsonrpc"] = "2.0".into();
        app::send("lsp.send", json!({ "root": self.root, "session": session(), "server": self.server, "message": m.to_string() }));
    }
    fn say(&self, message: Value) {
        if let Some(e) = &mut *self.early.borrow_mut() {
            return e.push(message);
        }
        self.say_now(&message);
    }
    fn notify(&self, method: &str, params: Value) {
        self.say(json!({ "method": method, "params": params }));
    }
    fn waiter(self: &Rc<Self>, method: &str) -> (u64, Promise) {
        let id = self.ids.replace(self.ids.get() + 1);
        let promise = Promise::new(&mut |answer, _| {
            self.waiting.borrow_mut().insert(id, answer);
        });
        // it's indexing, or the machine is building: no error worth a pop-up,
        // and the next key asks again
        let (me, starting) = (self.clone(), method == "initialize");
        later(if starting { 120_000 } else { 30_000 }, move || {
            let f = me.waiting.borrow_mut().remove(&id);
            if let Some(f) = f {
                let _ = f.call0(&JsValue::NULL);
                let turn = BUSY.with(|b| b.replace(b.get() + 1)) + 1;
                app::status("lsp-slow", "language server busy", Status { order: 21, title: "clangd or rust-analyzer took too long to answer; completion catches up when it's free", ..Status::default() });
                later(15_000, move || {
                    if BUSY.with(Cell::get) == turn {
                        app::status("lsp-slow", "", Status::default());
                    }
                });
            }
        });
        (id, promise)
    }
    async fn ask_now(self: &Rc<Self>, method: &str, params: Value) -> Value {
        let (id, promise) = self.waiter(method);
        self.say_now(&json!({ "id": id, "method": method, "params": params }));
        JsFuture::from(promise).await.map_or(Value::Null, |v| app::from_js(&v))
    }
    async fn ask(self: &Rc<Self>, method: &str, params: Value) -> Value {
        if self.gone.get() {
            return Value::Null;
        }
        let (id, promise) = self.waiter(method);
        self.say(json!({ "id": id, "method": method, "params": params }));
        JsFuture::from(promise).await.map_or(Value::Null, |v| app::from_js(&v))
    }

    fn heard(self: &Rc<Self>, m: &Value) {
        let id = &m["id"];
        let Some(method) = m["method"].as_str() else {
            let f = id.as_u64().and_then(|id| self.waiting.borrow_mut().remove(&id));
            if let Some(f) = f {
                let _ = f.call1(&JsValue::NULL, &app::to_js(&m["result"]));
            }
            return;
        };
        let p = &m["params"];
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(e) = p["uri"].as_str().and_then(|u| editor::of_file(&path(u))) else { return };
                let current = match &*e.server.borrow() {
                    Some(f) => p["version"].as_i64().is_none_or(|v| v == f.version.get()),
                    None => false,
                };
                if current {
                    let list = {
                        let s = e.st.borrow();
                        p["diagnostics"].as_array().into_iter().flatten().map(|d| problem(&s.text, d)).collect()
                    };
                    e.set_problems(list);
                }
            }
            "workspace/applyEdit" => {
                let (me, edit, id) = (self.clone(), p["edit"].clone(), id.clone());
                spawn_local(async move {
                    let n = apply(&edit).await;
                    me.say(json!({ "id": id, "result": { "applied": n.is_ok() } }));
                });
            }
            "workspace/configuration" => {
                let nothing: Vec<Value> = p["items"].as_array().into_iter().flatten().map(|_| Value::Null).collect();
                self.say_now(&json!({ "id": id, "result": nothing }));
            }
            _ if !id.is_null() => self.say_now(&json!({ "id": id, "result": null })),
            _ => {}
        }
    }
}

fn problem(t: &Text, d: &Value) -> Problem {
    let severity = match d["severity"].as_u64() {
        Some(1) | None => "error",
        Some(2) => "warning",
        _ => "info",
    };
    let code = d["code"].as_str().map(|c| format!(" [{c}]")).unwrap_or_default();
    Problem { from: from_server(t, &d["range"]["start"]), to: from_server(t, &d["range"]["end"]), severity: severity.into(), message: d["message"].as_str().unwrap_or("").into(), source: format!("{}{code}", d["source"].as_str().unwrap_or("")) }
}

pub fn attach(e: &Rc<Editor>, root: &str, server: &str, language: &str) {
    let Some(client) = Client::get(root, server) else { return };
    let uri = uri(&e.file);
    let (text, version) = {
        let s = e.st.borrow();
        (s.text.all(), s.text.version)
    };
    client.notify("textDocument/didOpen", json!({ "textDocument": { "uri": uri, "languageId": language, "version": 0, "text": text } }));
    *e.server.borrow_mut() = Some(Rc::new(File { client, uri, version: Cell::new(0), sent: Cell::new(version), editor: Rc::downgrade(e) }));
}

/// clangd's settings may change for a file: `import std;` built with a module
#[wasm_bindgen(js_name = tellClangd)]
pub fn tell_clangd(root: &str, settings: &JsValue) {
    if let Some(c) = client(&json!({ "root": root, "server": "clangd" })) {
        c.notify("workspace/didChangeConfiguration", json!({ "settings": app::from_js(settings) }));
    }
}

fn words(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(list) => list.iter().map(words).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => match (o.get("language").and_then(Value::as_str), o.get("value").and_then(Value::as_str)) {
            (Some(l), Some(v)) => format!("```{l}\n{v}\n```"),
            (_, Some(v)) => v.into(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

fn edits(t: &Text, list: &Value) -> Vec<Edit> {
    let mut out: Vec<Edit> = list.as_array().into_iter().flatten().map(|e| Edit::new(from_server(t, &e["range"]["start"]), from_server(t, &e["range"]["end"]), e["newText"].as_str().unwrap_or("").replace("\r\n", "\n"))).collect();
    out.sort_by_key(|e| (e.from, e.to));
    out
}

impl File {
    pub fn close(&self) {
        self.client.notify("textDocument/didClose", json!({ "textDocument": { "uri": self.uri } }));
    }
    /// A moment after you stop, unless something is asked before
    pub fn changed(self: &Rc<Self>, e: &Rc<Editor>) {
        let version = e.st.borrow().text.version;
        let me = Rc::downgrade(self);
        later(250, move || {
            if let Some(me) = me.upgrade()
                && let Some(e) = me.editor.upgrade()
                && e.st.borrow().text.version == version
            {
                me.sync(&e);
            }
        });
    }
    fn sync(&self, e: &Rc<Editor>) {
        let s = e.st.borrow();
        if self.sent.replace(s.text.version) != s.text.version {
            self.version.set(self.version.get() + 1);
            self.client.notify("textDocument/didChange", json!({ "textDocument": { "uri": self.uri, "version": self.version.get() }, "contentChanges": [{ "text": s.text.all() }] }));
        }
    }
    fn can(&self, what: &str) -> bool {
        let c = &self.client.can.borrow()[what];
        !c.is_null() && *c != false
    }
    fn here(&self, e: &Rc<Editor>, p: Option<Pos>) -> Value {
        self.sync(e);
        let s = e.st.borrow();
        json!({ "textDocument": { "uri": self.uri }, "position": to_server(&s.text, p.unwrap_or(s.text.head())) })
    }

    pub fn triggers(&self, c: char) -> bool {
        let can = self.client.can.borrow();
        can["completionProvider"]["triggerCharacters"].as_array().is_some_and(|l| l.iter().any(|t| t.as_str().is_some_and(|t| t.starts_with(c))))
    }

    /// The list, and whether there's more when you type on
    pub async fn complete(self: &Rc<Self>, e: &Rc<Editor>, trigger: Option<char>) -> Option<(Vec<Offer>, bool)> {
        if !self.can("completionProvider") {
            return None;
        }
        let mut p = self.here(e, None);
        p["context"] = match trigger {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c }),
            None => json!({ "triggerKind": 1 }),
        };
        let version = e.st.borrow().text.version;
        let mut a = self.client.ask("textDocument/completion", p).await;
        let unfinished = a["isIncomplete"] == true || e.st.borrow().text.version != version;
        let list = if a.is_array() { a.take() } else { a["items"].take() };
        let s = e.st.borrow();
        let Value::Array(list) = list else { return None };
        Some((list.into_iter().map(|i| offer(&s.text, i)).collect(), unfinished))
    }

    /// What it says about one of them, and what else changes with it
    pub async fn about(&self, raw: Value) -> Option<(String, Vec<Edit>)> {
        if self.client.can.borrow()["completionProvider"]["resolveProvider"] != true {
            return None;
        }
        let a = self.client.ask("completionItem/resolve", raw).await;
        let e = self.editor.upgrade()?;
        let s = e.st.borrow();
        let code = a["detail"].as_str().filter(|d| !d.is_empty()).map(|d| format!("```{}\n{d}\n```\n\n", if self.client.server == "clangd" { "cpp" } else { "rust" })).unwrap_or_default();
        a.is_object().then(|| (code + &words(&a["documentation"]), edits(&s.text, &a["additionalTextEdits"])))
    }

    pub async fn hover(self: &Rc<Self>, e: &Rc<Editor>, p: Pos) -> Option<String> {
        if !self.can("hoverProvider") {
            return None;
        }
        let a = self.client.ask("textDocument/hover", self.here(e, Some(p))).await;
        a.is_object().then(|| words(&a["contents"]))
    }

    /// The call you're writing, which part of it is the parameter you're at,
    /// and what it says about it
    pub async fn signature(self: &Rc<Self>, e: &Rc<Editor>) -> Option<(String, Range<usize>, String)> {
        if !self.can("signatureHelpProvider") {
            return None;
        }
        let a = self.client.ask("textDocument/signatureHelp", self.here(e, None)).await;
        let sig = &a["signatures"][a["activeSignature"].as_u64().unwrap_or(0) as usize];
        let label = sig["label"].as_str()?.to_string();
        let n = sig["activeParameter"].as_u64().or(a["activeParameter"].as_u64()).unwrap_or(0) as usize;
        let part = &sig["parameters"][n]["label"];
        let range = match (part.as_str(), part[0].as_u64(), part[1].as_u64()) {
            (Some(p), ..) => label.find(p).map(|i| i..i + p.len()),
            (_, Some(a), Some(b)) => Some(crate::text::from_utf16(&label, a as usize)..crate::text::from_utf16(&label, b as usize)),
            _ => None,
        };
        let text = words(&sig["documentation"]);
        Some((label, range.filter(|r| r.start <= r.end).unwrap_or(0..0), text))
    }
}

fn offer(t: &Text, i: Value) -> Offer {
    let text = |k: &str| i[k].as_str().unwrap_or("").to_string();
    let label = text("label").trim().trim_start_matches('•').to_string();
    let place = &i["textEdit"]["range"];
    let new = i["textEdit"]["newText"].as_str().or(i["insertText"].as_str()).unwrap_or(&label).to_string();
    let kind = match i["kind"].as_u64() {
        Some(2..=4) => "function",
        Some(5 | 6 | 10) => "variable",
        Some(7 | 8 | 13 | 22 | 25) => "class",
        Some(9) => "namespace",
        Some(14) => "keyword",
        Some(15) => "snippet",
        Some(17 | 19) => "file",
        Some(20 | 21) => "constant",
        _ => "",
    };
    let more = i["labelDetails"]["detail"].as_str().unwrap_or("");
    Offer {
        filter: i["filterText"].as_str().unwrap_or(&label).trim().into(),
        sort: i["sortText"].as_str().unwrap_or(&label).into(),
        detail: match i["labelDetails"]["description"].as_str() {
            Some(d) => format!("{more} {d}").trim().into(),
            None => text("detail"),
        },
        kind,
        info: words(&i["documentation"]),
        insert: if i["insertTextFormat"] == 2 { theirs(&new) } else { Snippet { text: new, stops: vec![] } },
        place: (!place.is_null()).then(|| (from_server(t, &place["start"]), from_server(t, &place["end"]))),
        more: edits(t, &i["additionalTextEdits"]),
        label,
        raw: i,
        ours: false,
    }
}

fn server_of(e: &Rc<Editor>, what: &str) -> Option<Rc<File>> {
    let s = e.server.borrow().clone().filter(|s| !s.client.gone.get());
    if s.is_none() {
        app::toast(&format!("{what} needs clangd (C and C++) or rust-analyzer (Rust), and it isn't running for this file"), "info", 5000);
    }
    s
}

async fn show(uri: &str, place: &Value) {
    let file = path(uri);
    if app::open_file(&file).await.is_ok()
        && let Some(e) = editor::of_file(&file)
    {
        let p = from_server(&e.st.borrow().text, place);
        e.go_to(p);
    }
}

pub fn definition(e: Rc<Editor>) {
    let Some(s) = server_of(&e, "Go to definition") else { return };
    spawn_local(async move {
        let a = s.client.ask("textDocument/definition", s.here(&e, None)).await;
        let first = if a.is_array() { a[0].clone() } else { a };
        let uri = first["targetUri"].as_str().or(first["uri"].as_str());
        match uri {
            Some(u) => show(u, if first["targetUri"].is_string() { &first["targetSelectionRange"]["start"] } else { &first["range"]["start"] }).await,
            None => app::toast("No definition found here", "info", 2500),
        }
    });
}

pub fn references(e: Rc<Editor>) {
    let Some(s) = server_of(&e, "Find references") else { return };
    spawn_local(async move {
        let mut p = s.here(&e, None);
        p["context"] = json!({ "includeDeclaration": true });
        let a = s.client.ask("textDocument/references", p).await;
        let found = a.as_array().cloned().unwrap_or_default();
        if found.is_empty() {
            return app::toast("No references found here", "info", 2500);
        }
        let mut texts: HashMap<String, Text> = HashMap::new();
        let mut list = vec![];
        for r in &found {
            let file = path(r["uri"].as_str().unwrap_or(""));
            if !texts.contains_key(&file) {
                let text = text_of(&file).await.unwrap_or_default();
                texts.insert(file.clone(), Text::new(&text, crate::syntax::Lang::Text));
            }
            let line = r["range"]["start"]["line"].as_u64().unwrap_or(0) as usize;
            let code: String = texts[&file].line(line).trim().chars().take(90).collect();
            list.push((code, format!("{}:{}", file.strip_prefix(&format!("{}/", s.client.root)).unwrap_or(&file), line + 1)));
        }
        if let Some(n) = app::pick(&format!("{} reference{}", list.len(), app::s(list.len() as u64)), &list).await {
            show(found[n]["uri"].as_str().unwrap_or(""), &found[n]["range"]["start"]).await;
        }
    });
}
async fn text_of(file: &str) -> Result<String, String> {
    if let Some(e) = editor::of_file(file) {
        return Ok(e.text());
    }
    Ok(app::call("files.read", json!({ "file": file })).await?["text"].as_str().unwrap_or("").into())
}

/// Changes in any number of files: those that are open, and those that aren't
async fn apply(edit: &Value) -> Result<usize, String> {
    let mut files: Vec<(String, Value)> = vec![];
    for (u, list) in edit["changes"].as_object().into_iter().flatten() {
        files.push((path(u), list.clone()));
    }
    for d in edit["documentChanges"].as_array().into_iter().flatten().filter(|d| d["edits"].is_array()) {
        files.push((path(d["textDocument"]["uri"].as_str().unwrap_or("")), d["edits"].clone()));
    }
    for (file, list) in &files {
        if let Some(e) = editor::of_file(file) {
            let list = edits(&e.st.borrow().text, list);
            e.apply(list);
            continue;
        }
        let r = app::call("files.read", json!({ "file": file })).await?;
        let mut t = Text::new(r["text"].as_str().unwrap_or(""), crate::syntax::Lang::Text);
        let list = edits(&t, list);
        t.edit(list, None, crate::text::Step::Alone);
        app::call("files.write", json!({ "file": file, "text": t.all(), "expectMtime": r["mtime"] })).await?;
    }
    Ok(files.len())
}

pub fn rename(e: Rc<Editor>) {
    let Some(s) = server_of(&e, "Rename") else { return };
    let (word, p) = {
        let st = e.st.borrow();
        let p = st.text.head();
        (st.text.word_at(p).map(|w| st.text.line(p.line)[w].to_string()), p)
    };
    let Some(word) = word else { return app::toast("Put the cursor on a name first", "info", 2500) };
    spawn_local(async move {
        let Some(new) = app::prompt("Rename", &format!("New name for {word}"), &word, "", "").await.filter(|n| !n.trim().is_empty() && *n != word) else { return e.focus() };
        let mut q = s.here(&e, Some(p));
        q["newName"] = new.trim().into();
        let a = s.client.ask("textDocument/rename", q).await;
        if !a.is_object() {
            return app::toast("That can't be renamed", "error", 4000);
        }
        match apply(&a).await {
            Ok(n) => app::toast(&format!("Renamed in {n} file{}", app::s(n as u64)), "ok", 3000),
            Err(why) => app::toast(&why, "error", 8000),
        }
        e.focus();
    });
}

pub async fn format(e: Rc<Editor>) -> bool {
    let Some(s) = e.server.borrow().clone().filter(|s| !s.client.gone.get() && s.can("documentFormattingProvider")) else { return false };
    s.sync(&e);
    let (version, size, tabs) = {
        let st = e.st.borrow();
        (st.text.version, st.text.indent.size, st.text.indent.tabs)
    };
    let a = s.client.ask("textDocument/formatting", json!({ "textDocument": { "uri": s.uri }, "options": { "tabSize": size, "insertSpaces": !tabs } })).await;
    if !a.is_array() {
        return false;
    }
    // you typed meanwhile
    if e.st.borrow().text.version == version {
        let list = edits(&e.st.borrow().text, &a);
        if !list.is_empty() {
            e.apply(list);
        }
    }
    true
}
