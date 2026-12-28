//! The rest of the window, as the modules here see it: calls to the backend,
//! tabs, commands, questions and messages. Those parts are still JavaScript
//! (web/src/bridge.js hands them over), and when they move, only this file
//! changes.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use js_sys::{Array, Function, JSON, Object, Promise, Reflect};
use serde_json::Value;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};

use crate::dom::{El, callback, div, el, span};

mod js {
    use super::*;
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = mhde, js_name = call)]
        pub fn call(method: &str, params: &JsValue) -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = on)]
        pub fn on(event: &str, f: &Function);
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn toast(text: &str, kind: &str, ms: i32);
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn dialog(question: &Object) -> Promise;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn prompt(title: &str, label: &str, value: &str, more: &Object) -> Promise;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn command(id: &str, title: &str, keys: &Array, run: &Function, more: &Object);
        #[wasm_bindgen(js_namespace = mhde, js_name = runCommand, variadic)]
        pub fn run_command(id: &str, args: &Array) -> JsValue;
        #[wasm_bindgen(js_namespace = ["mhde", "tabs"], js_name = open)]
        pub fn open_tab(tab: &Object) -> JsValue;
        #[wasm_bindgen(js_namespace = ["mhde", "tabs"], js_name = get)]
        pub fn tab(id: &str) -> JsValue;
        #[wasm_bindgen(js_namespace = mhde, js_name = unsaved)]
        pub fn unsaved() -> Array;
        #[wasm_bindgen(js_namespace = ["mhde", "status"], js_name = set)]
        pub fn status(key: &str, text: &str, more: &Object);
        #[wasm_bindgen(js_namespace = ["mhde", "panel"], js_name = show)]
        pub fn show_panel(id: &str);
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn language() -> String;
        #[wasm_bindgen(js_namespace = mhde, js_name = sandboxWith)]
        pub fn sandbox_with(code: &str, lang: &str);
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn sandbox() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn cursor() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde, js_name = openGuide)]
        pub fn open_guide(name: &str, heading: &JsValue, more: &Object);
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn menus() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde, js_name = commandList)]
        pub fn command_list() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn looks() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn message(title: &str, text: &str);
        #[wasm_bindgen(js_namespace = ["mhde", "panel"], js_name = add)]
        pub fn add_panel(panel: &Object);
        #[wasm_bindgen(js_namespace = ["mhde", "panel"], js_name = toggle)]
        pub fn toggle_panel(id: &str);
        #[wasm_bindgen(js_namespace = mhde, js_name = panelShows)]
        pub fn panel_shows(id: &str) -> bool;
        #[wasm_bindgen(js_namespace = mhde, js_name = popupMenu)]
        pub fn popup_menu(items: &Array, x: i32, y: i32);
        #[wasm_bindgen(js_namespace = mhde, js_name = onThemeChange)]
        pub fn on_theme(f: &Function);
        #[wasm_bindgen(js_namespace = mhde, js_name = terminalLook)]
        pub fn terminal_look() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde, js_name = goTo)]
        pub fn go_to(file: &str, line: Option<usize>);
        #[wasm_bindgen(js_namespace = mhde, js_name = goTo)]
        pub fn went_to(file: &str, line: usize) -> Promise;
        #[wasm_bindgen(js_namespace = ["mhde", "sidebar"], js_name = add)]
        pub fn add_side(view: &Object);
        #[wasm_bindgen(js_namespace = ["mhde", "sidebar"], js_name = show)]
        pub fn show_side(id: &str);
        #[wasm_bindgen(js_namespace = mhde, js_name = sideShows)]
        pub fn side_shows(id: &str) -> bool;
        #[wasm_bindgen(js_namespace = mhde, js_name = onTab)]
        pub fn on_tab(f: &Function);
        #[wasm_bindgen(js_namespace = mhde, js_name = goToSandbox)]
        pub fn go_to_sandbox(line: usize);
        #[wasm_bindgen(js_namespace = mhde, js_name = markCoverage)]
        pub fn mark_coverage(files: &JsValue);
        #[wasm_bindgen(js_namespace = mhde, js_name = markProfile)]
        pub fn mark_profile(files: &JsValue, sandbox: Option<&str>, lines: &JsValue);
        #[wasm_bindgen(js_namespace = mhde, js_name = withTarget)]
        pub fn with_target(method: &str, more: &JsValue) -> Promise;
        #[wasm_bindgen(js_namespace = ["mhde", "tabs"], js_name = setTitle)]
        pub fn set_title(id: &str, title: &str);
        #[wasm_bindgen(js_namespace = mhde, js_name = workspaceRoot)]
        pub fn workspace() -> Option<String>;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn ago(ms: f64) -> String;
        #[wasm_bindgen(js_namespace = mhde, js_name = functionHere)]
        pub fn function_here() -> JsValue;
        #[wasm_bindgen(js_namespace = mhde, js_name = openBeside)]
        pub fn open_beside(file: &str, after: &str) -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = reloadFiles)]
        pub fn reload_files(root: &str) -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = activeTab)]
        pub fn active_tab() -> Option<String>;
        #[wasm_bindgen(js_namespace = mhde, js_name = fileLanguage)]
        pub fn file_language(file: &str) -> Option<String>;
        #[wasm_bindgen(js_namespace = mhde, js_name = pathText)]
        pub fn path_text(path: &str) -> String;
        #[wasm_bindgen(js_namespace = mhde)]
        pub fn markdown(text: &str) -> String;
        #[wasm_bindgen(js_namespace = mhde, js_name = markdownLine)]
        pub fn markdown_line(text: &str) -> String;
        #[wasm_bindgen(js_namespace = mhde, js_name = mistakeCards)]
        pub fn mistake_cards() -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = openFile)]
        pub fn open_file(file: &str) -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = saveIfChanged)]
        pub fn save_if_changed(file: &str) -> Promise;
        #[wasm_bindgen(js_namespace = mhde, js_name = startRun)]
        pub fn start_run(title: &str);
        #[wasm_bindgen(js_namespace = mhde, js_name = finishRun)]
        pub fn finish_run(result: &JsValue, ok: &str, failed: &JsValue);
    }
}
pub use js::{active_tab, ago, file_language, go_to, go_to_sandbox, language, markdown, markdown_line, message, panel_shows, path_text, sandbox_with, show_panel, show_side, side_shows, start_run, toggle_panel, workspace};

pub use crate::syntax::html as highlight;

fn object(fields: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (k, v) in fields.iter().filter(|(_, v)| !v.is_undefined()) {
        let _ = Reflect::set(&o, &(*k).into(), v);
    }
    o
}

pub fn get(from: &JsValue, field: &str) -> JsValue {
    if from.is_undefined() || from.is_null() { JsValue::UNDEFINED } else { Reflect::get(from, &field.into()).unwrap_or(JsValue::UNDEFINED) }
}

pub fn to_js(v: &Value) -> JsValue {
    JSON::parse(&v.to_string()).unwrap_or(JsValue::UNDEFINED)
}

pub fn from_js(v: &JsValue) -> Value {
    JSON::stringify(v).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// As JavaScript sees it, and some of the backend's answers mean it
pub fn truthy(v: &Value) -> bool {
    !(v.is_null() || *v == false || *v == "" || v.as_f64() == Some(0.0))
}

/// What an Error says
fn said(e: JsValue) -> String {
    get(&e, "message").as_string().or_else(|| e.as_string()).unwrap_or_else(|| "Something went wrong".into())
}

// ---- the backend

pub async fn call(method: &str, params: Value) -> Result<Value, String> {
    JsFuture::from(js::call(method, &to_js(&params))).await.map(|v| from_js(&v)).map_err(said)
}

/// One whose answer nobody waits for
pub fn send(method: &'static str, params: Value) {
    spawn_local(async move { drop(call(method, params).await) });
}

pub async fn remembered(key: &str, otherwise: Value) -> Value {
    match call("state.get", serde_json::json!({ "key": key, "fallback": otherwise })).await {
        Ok(v) if !v.is_null() => v,
        _ => otherwise,
    }
}

pub fn remember(key: &str, value: &Value) {
    send("state.set", serde_json::json!({ "key": key, "value": value }));
}

pub fn on(event: &str, mut f: impl FnMut(Value) + 'static) {
    js::on(event, &callback(move |d: JsValue| f(from_js(&d))));
}

pub async fn sleep(ms: i32) {
    let wait = Promise::new(&mut |done, _| crate::dom::later(ms, move || drop(done.call0(&JsValue::UNDEFINED))));
    let _ = JsFuture::from(wait).await;
}

// ---- commands

/// An error it ends with is shown to you
pub fn command<F: Future<Output = Result<(), String>> + 'static>(id: &str, title: &str, keys: &[&str], priority: bool, run: impl Fn() -> F + 'static) {
    let keys: Array = keys.iter().map(|k| JsValue::from(*k)).collect();
    let run = Closure::<dyn Fn() -> Promise>::new(move || {
        let doing = run();
        future_to_promise(async move { doing.await.map(|()| JsValue::UNDEFINED).map_err(|e| js_sys::Error::new(&e).into()) })
    });
    let more = if priority { object(&[("priority", true.into())]) } else { Object::new() };
    js::command(id, title, &keys, run.into_js_value().unchecked_ref(), &more);
}

/// One that can be given something: a folder, a file
pub fn command_with<F: Future<Output = Result<(), String>> + 'static>(id: &str, title: &str, keys: &[&str], run: impl Fn(Option<String>) -> F + 'static) {
    let keys: Array = keys.iter().map(|k| JsValue::from(*k)).collect();
    let run = Closure::<dyn Fn(JsValue) -> Promise>::new(move |arg: JsValue| {
        let doing = run(arg.as_string());
        future_to_promise(async move { doing.await.map(|()| JsValue::UNDEFINED).map_err(|e| js_sys::Error::new(&e).into()) })
    });
    js::command(id, title, &keys, run.into_js_value().unchecked_ref(), &Object::new());
}

/// One that takes its key from the rest while `when` says so
pub fn command_when<F: Future<Output = Result<(), String>> + 'static>(id: &str, title: &str, key: &str, when: fn() -> bool, run: impl Fn() -> F + 'static) {
    let run = Closure::<dyn Fn() -> Promise>::new(move || {
        let doing = run();
        future_to_promise(async move { doing.await.map(|()| JsValue::UNDEFINED).map_err(|e| js_sys::Error::new(&e).into()) })
    });
    let when = Closure::<dyn Fn() -> bool>::new(when).into_js_value();
    js::command(id, title, &Array::of1(&key.into()), run.into_js_value().unchecked_ref(), &object(&[("priority", true.into()), ("when", when)]));
}

pub fn run(id: &str) {
    js::run_command(id, &Array::new());
}

/// With the arguments a menu gives it
pub fn run_menu(id: &str, args: &Value) {
    js::run_command(id, to_js(args).dyn_ref().unwrap_or(&Array::new()));
}

pub fn run_with(id: &str, arg: &str) {
    js::run_command(id, &Array::of1(&arg.into()));
}

/// Goes on when the command has done its work
pub async fn run_and_wait(id: &str) {
    if let Ok(p) = js::run_command(id, &Array::new()).dyn_into::<Promise>() {
        let _ = JsFuture::from(p).await;
    }
}

/// The menus, as main.js describes them, and every command
pub fn menus() -> Value {
    from_js(&js::menus())
}
pub fn commands() -> Value {
    from_js(&js::command_list())
}
/// `themes` and `palettes` (each an id and a name), and the theme that's on
pub fn looks() -> Value {
    from_js(&js::looks())
}

/// Whenever you choose another one, or another size
pub fn on_theme(mut f: impl FnMut() + 'static) {
    js::on_theme(&callback(move |_: JsValue| f()));
}
/// Its colours and its cursor
pub fn terminal_look() -> Value {
    from_js(&js::terminal_look())
}
/// The app's own fonts come a moment after the page
pub fn when_fonts_are_ready(f: impl FnOnce() + 'static) {
    if let Ok(ready) = get(&get(&crate::dom::document(), "fonts"), "ready").dyn_into::<Promise>() {
        spawn_local(async move {
            let _ = JsFuture::from(ready).await;
            f();
        });
    }
}

// ---- files, builds, notes

pub async fn open_file(file: &str) -> Result<(), String> {
    JsFuture::from(js::open_file(file)).await.map(drop).map_err(said)
}

/// Done when it's open there
pub async fn go_to_now(file: &str, line: usize) {
    let _ = JsFuture::from(js::went_to(file, line)).await;
}

/// At the side, with the cursor after the last `after` in it
pub async fn open_beside(file: &str, after: &str) -> Result<(), String> {
    JsFuture::from(js::open_beside(file, after)).await.map(drop).map_err(said)
}

/// Those open from this folder: as they are on disk now
pub async fn reload_files(root: &str) -> Result<(), String> {
    JsFuture::from(js::reload_files(root)).await.map(drop).map_err(said)
}

/// The function the cursor is in: its name and signature
pub fn function_here() -> Value {
    from_js(&js::function_here())
}

/// If it's open and you've changed it
pub async fn save_if_changed(file: &str) -> Result<(), String> {
    JsFuture::from(js::save_if_changed(file)).await.map(drop).map_err(said)
}

/// The Build panel's end of what `start_run` began
pub fn finish_run(result: &Value, ok: &str, failed: Option<&str>) {
    js::finish_run(&to_js(result), ok, &failed.map_or(JsValue::UNDEFINED, JsValue::from));
}

/// For the program you're working on (it asks which, if there are several), with
/// the Build panel. Null if you didn't choose one.
pub async fn with_target(method: &str, more: Value) -> Result<Value, String> {
    JsFuture::from(js::with_target(method, &to_js(&more))).await.map(|v| from_js(&v)).map_err(said)
}

/// `vault`: its folder, if you know which
pub fn open_guide(name: &str, vault: Option<&str>) {
    js::open_guide(name, &JsValue::UNDEFINED, &object(&[("vault", vault.map_or(JsValue::UNDEFINED, JsValue::from))]));
}

pub async fn mistake_cards() -> Value {
    JsFuture::from(js::mistake_cards()).await.map_or(Value::Null, |v| from_js(&v))
}

// ---- tabs

pub struct Tab<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    /// The command that brings it back when you open MHDE again
    pub again: Option<&'a str>,
}

/// Brings it to the front if it's open already: `draw` is only for a new one,
/// `shown` for every time.
pub fn open_tab(tab: Tab, draw: impl FnOnce(El) + 'static, shown: impl Fn() + 'static) {
    let session = tab.again.map_or(JsValue::UNDEFINED, |command| object(&[("kind", format!("page:{command}").into())]).into());
    let draw = Closure::once_into_js(move |el: web_sys::HtmlElement| draw(El(el)));
    let shown = Closure::<dyn Fn()>::new(shown).into_js_value();
    js::open_tab(&object(&[("id", tab.id.into()), ("kind", tab.kind.into()), ("title", tab.title.into()), ("session", session), ("render", draw), ("onShow", shown)]));
}

/// When this tab is closed
pub fn on_close(tab: &str, f: impl Fn() + 'static) {
    let _ = Reflect::set(&js::tab(tab), &"onClose".into(), &Closure::<dyn Fn()>::new(f).into_js_value());
}
/// Whenever another tab comes to the front, or the last one closes
pub fn on_tab(mut f: impl FnMut() + 'static) {
    js::on_tab(&callback(move |_: JsValue| f()));
}

/// In the sidebar, after what's there already. `command` is for its key.
pub fn add_side(id: &str, title: &str, short: &str, command: &str, draw: impl Fn(El) + 'static, shown: impl Fn() + 'static) {
    let draw = Closure::<dyn Fn(web_sys::HtmlElement)>::new(move |el| draw(El(el))).into_js_value();
    let shown = Closure::<dyn Fn()>::new(shown).into_js_value();
    js::add_side(&object(&[("id", id.into()), ("title", title.into()), ("short", short.into()), ("cmd", command.into()), ("render", draw), ("onShow", shown)]));
}

pub fn is_open(tab: &str) -> bool {
    !js::tab(tab).is_undefined()
}

pub fn set_title(tab: &str, title: &str) {
    if is_open(tab) {
        js::set_title(tab, title);
    }
}

/// The titles of those with changes you haven't saved
pub fn unsaved() -> Vec<String> {
    js::unsaved().iter().filter_map(|t| t.as_string()).collect()
}

/// The sandbox, if it's open
pub struct Sandbox {
    pub lang: String,
    pub source: String,
    pub compiler: String,
    /// The standard, or Rust's edition
    pub std: String,
}
pub fn sandbox() -> Option<Sandbox> {
    let s = js::sandbox();
    let text = |k: &str| get(&s, k).as_string();
    Some(Sandbox { lang: text("lang")?, source: text("source")?, compiler: text("compiler").unwrap_or_default(), std: text("std").unwrap_or_default() })
}

/// At the bottom, beside Problems and the terminal
pub fn add_panel(id: &str, title: &str, draw: impl FnOnce(El) + 'static) {
    add_panel_shown(id, title, draw, |_| {});
}
/// `shown`: every time, and whether you asked for it by its key
pub fn add_panel_shown(id: &str, title: &str, draw: impl FnOnce(El) + 'static, shown: impl Fn(bool) + 'static) {
    let draw = Closure::once_into_js(move |el: web_sys::HtmlElement| draw(El(el)));
    let shown = Closure::<dyn Fn(JsValue)>::new(move |focus: JsValue| shown(focus.is_truthy())).into_js_value();
    js::add_panel(&object(&[("id", id.into()), ("title", title.into()), ("render", draw), ("onShow", shown)]));
}

/// The numbers beside the lines, in the files that are open: by file, by line
pub fn mark_coverage(files: &Value) {
    js::mark_coverage(&to_js(files));
}
/// `sandbox`: its language, if `lines` are the sandbox's
pub fn mark_profile(files: &Value, sandbox: Option<&str>, lines: &Value) {
    js::mark_profile(&to_js(files), sandbox, &to_js(lines));
}

/// Where you are in the editor
pub struct Cursor {
    pub file: String,
    pub selected: String,
    pub line: String,
    /// In UTF-16 units, as the browser counts
    pub col: usize,
}
pub fn cursor() -> Option<Cursor> {
    let c = js::cursor();
    let text = |k: &str| get(&c, k).as_string();
    Some(Cursor { file: text("file")?, selected: text("selected")?, line: text("line")?, col: get(&c, "col").as_f64()? as usize })
}

// ---- messages and questions

#[derive(Default)]
pub struct Status<'a> {
    pub order: u32,
    pub title: &'a str,
    pub left: bool,
    pub class: &'a str,
    /// The command a click runs
    pub click: Option<&'static str>,
    /// The panel a click shows
    pub panel: Option<&'static str>,
}
pub fn status(key: &str, text: &str, s: Status) {
    let click = match (s.click, s.panel) {
        (Some(id), _) => callback(move |_: JsValue| run(id)).into(),
        (_, Some(id)) => callback(move |_: JsValue| show_panel(id)).into(),
        _ => JsValue::UNDEFINED,
    };
    js::status(key, text, &object(&[("order", s.order.into()), ("title", s.title.into()), ("cls", s.class.into()), ("side", if s.left { "left" } else { "right" }.into()), ("onclick", click)]));
}

pub fn toast(text: &str, kind: &str, ms: i32) {
    js::toast(text, kind, ms);
}

/// A line of a menu
pub struct Choice(Object);
impl Choice {
    pub fn new(label: &str, keys: &str, run: impl FnMut() + 'static) -> Choice {
        Choice(object(&[("label", label.into()), ("keys", keys.into()), ("run", Closure::<dyn FnMut()>::new(run).into_js_value())]))
    }
    pub fn line() -> Choice {
        Choice(object(&[("sep", true.into())]))
    }
    pub fn off(self, off: bool) -> Choice {
        let _ = Reflect::set(&self.0, &"disabled".into(), &off.into());
        self
    }
}
pub fn popup_menu(items: Vec<Choice>, x: i32, y: i32) {
    js::popup_menu(&items.into_iter().map(|c| c.0).collect(), x, y);
}

/// Closes a dialog, with an answer
#[derive(Clone, Default)]
pub struct Close(Rc<RefCell<Option<Function>>>);
impl Close {
    pub fn with(&self, answer: impl Into<JsValue>) {
        if let Some(f) = &*self.0.borrow() {
            let _ = f.call1(&JsValue::UNDEFINED, &answer.into());
        }
    }
}

/// Buttons: what it says, and what you get. Enter's is the `main` one.
pub struct Dialog<'a> {
    pub title: &'a str,
    pub width: &'a str,
    pub buttons: &'a [(&'a str, &'a str)],
    pub main: Option<usize>,
}
impl Dialog<'_> {
    /// None is Escape. What's in `body` can close it too, with `close`.
    pub async fn show(self, body: El, close: Close) -> Option<String> {
        let list: Array = self.buttons.iter().enumerate().map(|(i, (label, value))| JsValue::from(object(&[("label", (*label).into()), ("value", (*value).into()), ("primary", (Some(i) == self.main).into())]))).collect();
        let width = if self.width.is_empty() { JsValue::UNDEFINED } else { self.width.into() };
        let opened = Closure::once_into_js(move |_: JsValue, done: Function| {
            close.0.replace(Some(done));
        });
        let question = object(&[("title", self.title.into()), ("width", width), ("body", body.0.into()), ("buttons", list.into()), ("onOpen", opened)]);
        JsFuture::from(js::dialog(&question)).await.ok()?.as_string()
    }
}

/// The last button is Enter's
pub async fn ask(title: &str, width: &str, body: El, buttons: &[(&str, &str)]) -> Option<String> {
    Dialog { title, width, buttons, main: buttons.len().checked_sub(1) }.show(body, Close::default()).await
}

/// Which of these (each with a hint)? Escape is none of them.
pub async fn pick(title: &str, list: &[(String, String)]) -> Option<usize> {
    let (body, close) = (div("pick-list"), Close::default());
    for (i, (label, hint)) in list.iter().enumerate() {
        let close = close.clone();
        body.add(el("button").attr("type", "button").class("list-row pick").kid((span("grow", label), span("muted", hint))).click(move || close.with(i.to_string())));
    }
    if let Some(first) = body.find(".pick") {
        first.focus_soon();
    }
    Dialog { title, width: "50em", buttons: &[("Cancel", "")], main: None }.show(body, close).await?.parse().ok()
}

pub async fn say(title: &str, body: El) {
    ask(title, "", body, &[("OK", "ok")]).await;
}

pub async fn prompt(title: &str, label: &str, value: &str, example: &str, hint: &str) -> Option<String> {
    JsFuture::from(js::prompt(title, label, value, &object(&[("placeholder", example.into()), ("hint", hint.into())]))).await.ok()?.as_string()
}

/// "s" when there isn't exactly one
pub fn s(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}
