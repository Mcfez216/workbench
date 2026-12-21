//! Messages between a window and the app, and who answers them.
//!
//! ```text
//! window -> app   {"id": 7, "m": "files.read", "p": {"file": "/home/you/a.c"}}
//! app -> window   {"id": 7, "r": {...}}  or  {"id": 7, "e": "what went wrong"}
//! app -> windows  {"ev": "pty.data", "d": {...}}      (every window gets these)
//! ```
//!
//! `RawValue` is a piece of JSON that is checked but not unpacked. Most
//! messages only pass through on their way to Node, so there's no reason to
//! take them apart and build them again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use tokio::sync::{mpsc::UnboundedSender, watch};

use crate::{files, node, run::Runs, state::State};

/// A method's answer: JSON, or a sentence to show
pub type Answer = Result<Box<RawValue>, String>;

/// Turn any result into an [`Answer`]
pub fn answer<T: Serialize>(value: T) -> Answer {
    // Paths go to the window with forward slashes on Windows (it splits on /)
    let raw = to_raw_value(&value).map_err(|e| e.to_string())?;
    if cfg!(windows)
        && let Ok(mut v) = serde_json::from_str(raw.get())
    {
        crate::paths::forward_slashes(&mut v);
        return to_raw_value(&v).map_err(|e| e.to_string());
    }
    Ok(raw)
}

/// Everything the methods share
pub struct App {
    pub windows: Arc<Windows>,
    pub node: node::Sender,
    pub state: Arc<State>,
    pub runs: Arc<Runs>,
}

#[derive(Deserialize)]
struct Request<'a> {
    #[serde(borrow)]
    id: &'a RawValue,
    m: String,
    #[serde(borrow, default)]
    p: Option<&'a RawValue>,
}

/// One message from a window. The answer goes back through `window`, now or
/// when it's ready; messages are taken in the order they were sent.
pub fn receive(app: &Arc<App>, window: &Window, text: &str) {
    let Ok(req) = serde_json::from_str::<Request>(text) else { return };
    let params = req.p.map_or("{}", RawValue::get);

    match req.m.as_str() {
        // Only touches memory: answered on the spot
        m if m.starts_with("state.") => {
            let result = app.state.call(m, params);
            window.reply(req.id.get(), result);
        }
        "build.cancel" => window.reply(req.id.get(), app.runs.cancel(params)),
        // Touches the disk, which can be slow: on a thread of its own, so a
        // big search doesn't hold up typing in a terminal
        m if files::METHODS.contains(&m) => {
            let (method, params) = (m.to_string(), well_formed(params));
            let (id, window) = (req.id.get().to_string(), window.clone());
            tokio::task::spawn_blocking(move || {
                window.reply(&id, files::call(&method, &params));
            });
        }
        // Not moved yet
        m => app.node.send(window.clone(), req.id.get(), m, params),
    }
}

/// JavaScript text can hold half of a two-part character (an emoji cut in the
/// middle); Rust's `String` can't, and serde_json refuses the message. Node
/// writes such a half to disk as U+FFFD, so do the same here.
fn well_formed(json: &str) -> String {
    let unit = |s: &str| -> Option<u32> {
        let hex = s.strip_prefix("\\u")?.get(..4)?;
        u32::from_str_radix(hex, 16).ok()
    };
    let mut out = String::with_capacity(json.len());
    let mut rest = json;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // an escape is \uXXXX (6 bytes) or one character after the backslash
        let taken = match unit(rest) {
            Some(0xD800..=0xDBFF) if matches!(rest.get(6..).and_then(unit), Some(0xDC00..=0xDFFF)) => 12,
            Some(0xD800..=0xDFFF) => {
                out.push('\u{FFFD}');
                rest = &rest[6..];
                continue;
            }
            Some(_) => 6,
            None => 2,
        };
        out.push_str(&rest[..taken]);
        rest = &rest[taken..];
    }
    out.push_str(rest);
    out
}

/// One open window: a queue of messages that its WebSocket sends
#[derive(Clone)]
pub struct Window(pub UnboundedSender<Arc<str>>);

impl Window {
    pub fn reply(&self, id: &str, result: Answer) {
        let text = match result {
            Ok(r) => format!(r#"{{"id":{id},"r":{}}}"#, r.get()),
            Err(e) => format!(r#"{{"id":{id},"e":{}}}"#, serde_json::Value::from(e)),
        };
        self.send(text.into());
    }
    pub fn send(&self, text: Arc<str>) {
        // An error means the window has closed: nobody is waiting any more
        let _ = self.0.send(text);
    }
}

/// Every open window
pub struct Windows {
    open: Mutex<HashMap<u64, Window>>,
    next: AtomicU64,
    /// (how many are open, whether there has ever been one)
    count: watch::Sender<(usize, bool)>,
}

impl Default for Windows {
    fn default() -> Self {
        Windows { open: Mutex::default(), next: AtomicU64::new(0), count: watch::channel((0, false)).0 }
    }
}

impl Windows {
    pub fn add(&self, window: Window) -> u64 {
        let key = self.next.fetch_add(1, Ordering::Relaxed);
        let mut open = self.open.lock().unwrap();
        open.insert(key, window);
        self.count.send_replace((open.len(), true));
        key
    }
    pub fn remove(&self, key: u64) {
        let mut open = self.open.lock().unwrap();
        open.remove(&key);
        self.count.send_replace((open.len(), true));
    }
    /// Tell every window something happened
    pub fn event(&self, name: &str, data: impl Serialize) {
        if let Ok(d) = answer(data) {
            self.broadcast(format!(r#"{{"ev":"{name}","d":{}}}"#, d.get()).into());
        }
    }
    pub fn broadcast(&self, text: Arc<str>) {
        for w in self.open.lock().unwrap().values() {
            w.send(text.clone());
        }
    }

    /// Browser-window mode (OpenBSD): CPW_EXIT_WHEN_CLOSED=seconds stops the
    /// app once its window has been closed that long (a reload is shorter).
    /// Returns why; without the variable it never does.
    pub async fn all_closed(&self) -> &'static str {
        let Some(setting) = std::env::var("CPW_EXIT_WHEN_CLOSED").ok().filter(|s| !s.is_empty()) else {
            return std::future::pending().await;
        };
        let idle = Duration::from_secs(setting.parse().unwrap_or(20).max(2));
        let mut count = self.count.subscribe();
        loop {
            let now = *count.borrow_and_update();
            let (wait, why) = match now {
                (0, true) => (idle, "The window was closed: stopping."),
                (0, false) => (Duration::from_secs(120), "No window connected in 2 minutes: stopping."),
                _ => {
                    let _ = count.changed().await;
                    continue;
                }
            };
            if tokio::time::timeout(wait, count.changed()).await.is_err() {
                return why;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::well_formed;

    #[test]
    fn half_characters_become_replacement_characters() {
        assert_eq!(well_formed(r#""a\ud83db""#), "\"a\u{FFFD}b\"");
        assert_eq!(well_formed(r#""\udc00\ud800""#), "\"\u{FFFD}\u{FFFD}\"");
    }

    #[test]
    fn whole_characters_and_other_escapes_are_left_alone() {
        for ok in [r#""\ud83d\ude00""#, r#""\\ud83d""#, r#""\n\"\\""#, r#""é\u00e9""#, "{}"] {
            assert_eq!(well_formed(ok), ok);
        }
    }
}
