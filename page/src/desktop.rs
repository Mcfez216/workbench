//! The app's own window (window/). In a browser there's no
//! `window.mhdeWindow`, and none of this does anything.

use std::cell::Cell;
use std::pin::Pin;

use js_sys::{Function, Reflect};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::Event;

use crate::app;
use crate::dom::{later, p, window};

pub fn in_window() -> bool {
    app::get(&window(), "mhdeWindow").is_truthy()
}

pub fn tell(message: Value) {
    let w = app::get(&window(), "mhdeWindow");
    if let Ok(send) = app::get(&w, "send").dyn_into::<Function>() {
        let _ = send.call1(&w, &app::to_js(&message));
    }
}

/// Something window/ calls
pub fn answer_to(name: &str, f: impl Fn(JsValue) + 'static) {
    let _ = Reflect::set(&window(), &name.into(), &Closure::<dyn Fn(JsValue)>::new(f).into_js_value());
}

pub type Doing = Pin<Box<dyn Future<Output = Result<(), String>>>>;

/// You closed the window: it waits a few seconds for {do: "quit"} or, while
/// there's a question on the screen, for as long as you need. `first` is
/// something to do once it's certain.
pub async fn quit(first: Option<Doing>) -> Result<(), String> {
    thread_local!(static ASKING: Cell<bool> = const { Cell::new(false) });
    if ASKING.get() {
        tell(json!({ "do": "asking" }));
        return Ok(());
    }
    let unsaved = app::unsaved();
    if !unsaved.is_empty() {
        tell(json!({ "do": "asking" }));
        ASKING.set(true);
        let answer = app::ask(
            "Unsaved changes",
            "",
            p(&format!("These have changes you haven't saved: {}.", unsaved.join(", "))),
            &[("Keep editing", "stay"), ("Quit without saving", "quit"), ("Save all and quit", "save")],
        )
        .await;
        ASKING.set(false);
        match answer.as_deref() {
            Some("quit") => {}
            Some("save") => {
                app::run_and_wait("file.saveAll").await;
                if !app::unsaved().is_empty() {
                    app::toast("Not everything could be saved, so MHDE is still open", "error", 7000);
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
    }
    if let Some(first) = first {
        tell(json!({ "do": "asking" })); // this can take a moment
        first.await?;
    }
    if let Ok(e) = Event::new("mhde-closing") {
        let _ = window().dispatch_event(&e); // where you were (comfort.js)
    }
    // it goes whether that's been written down or not
    thread_local!(static GONE: Cell<bool> = const { Cell::new(false) });
    GONE.set(false);
    let go = || {
        if !GONE.replace(true) {
            tell(json!({ "do": "quit" }));
        }
    };
    later(1000, go);
    let _ = app::call("state.set", json!({ "key": "where.lastSeen", "value": js_sys::Date::now() })).await;
    go();
    Ok(())
}

pub fn init() {
    if !in_window() {
        return;
    }
    answer_to("mhdeClosing", |_| {
        spawn_local(async {
            let _ = quit(None).await;
        });
    });
    tell(json!({ "do": "here" }));
    // while debugging, F11 is Step into
    app::command("view.fullscreen", "Full screen on/off", &["F11"], false, || async {
        tell(json!({ "do": "fullscreen" }));
        Ok(())
    });
    app::command("app.devtools", "Web developer tools", &["Ctrl+Shift+I"], false, || async {
        tell(json!({ "do": "devtools" }));
        Ok(())
    });
}
