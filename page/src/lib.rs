//! What's inside MHDE's window, in Rust. The browser runs it as WebAssembly;
//! make/ builds it. The modules that haven't moved yet are in web/src.

mod app;
mod asm_compare;
mod banned;
mod compare;
mod compare_data;
mod coverage;
mod debugger;
mod desktop;
mod dom;
mod drills;
mod editor;
mod git;
mod habits;
mod irc;
mod judge;
mod libraries;
mod lsp;
mod memory;
mod music;
mod outline;
mod outline_side;
mod ownership;
mod palette;
mod profiler;
mod progress;
mod reference;
mod reference_data;
mod revise;
mod russian;
mod russian_data;
mod screen;
mod security;
mod stop;
mod syntax;
mod terminal;
mod emacs;
mod snippets;
mod text;
mod update;
mod vim;
mod welcome;
mod welcome_data;

use wasm_bindgen::prelude::*;

/// The window is built: add what's here to it
#[wasm_bindgen]
pub fn start() {
    std::panic::set_hook(Box::new(|info| js_sys::Reflect::apply(&console_error(), &JsValue::UNDEFINED, &js_sys::Array::of1(&info.to_string().into())).map(drop).unwrap_or(())));
    memory::init();
    debugger::init();
    desktop::init();
    music::init();
    progress::init();
    drills::init();
    asm_compare::init();
    russian::init();
    compare::init();
    reference::init();
    palette::init();
    libraries::init();
    revise::init();
    judge::init();
    habits::init();
    irc::init();
    welcome::init();
    coverage::init();
    profiler::init();
    ownership::init();
    security::init();
    update::init();
}

/// The toolbar is there too
#[wasm_bindgen(js_name = startStop)]
pub fn start_stop() {
    stop::init();
}

/// From the settings
#[wasm_bindgen(js_name = setMusic)]
pub fn set_music(url: Option<String>, place: Option<String>, wsl: bool) {
    music::set(url, place, wsl);
}

/// Code as HTML, coloured
#[wasm_bindgen(js_name = highlightToHtml)]
pub fn highlight_to_html(code: &str, lang: Option<String>) -> String {
    syntax::html(code, lang.as_deref().unwrap_or(""))
}

/// The Outline has its place in the sidebar
#[wasm_bindgen(js_name = startOutline)]
pub fn start_outline() {
    outline_side::init();
}

#[wasm_bindgen(js_name = startGit)]
pub fn start_git() {
    git::init();
}

/// Before the other panels: the terminal is the first
#[wasm_bindgen(js_name = startTerminal)]
pub fn start_terminal() {
    editor::init();
    lsp::init();
    terminal::init();
}

/// Commands from a guide
#[wasm_bindgen(js_name = pasteToTerminal)]
pub async fn paste_to_terminal(text: String) {
    terminal::paste(text).await;
}

#[wasm_bindgen(js_name = lookForUpdates)]
pub async fn look_for_updates() {
    update::look().await;
}

fn console_error() -> js_sys::Function {
    app::get(&app::get(&js_sys::global(), "console"), "error").into()
}
