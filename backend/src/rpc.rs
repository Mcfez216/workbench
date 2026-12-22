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
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::{about, build, config, irc, learn, libraries, mail, memory, project, security, debugger, files, git, guides, lsp, node, run::Runs, state::State, terminal, update};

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
    pub terminals: Arc<terminal::Terminals>,
    pub builder: Arc<build::Builder>,
    pub learn: Arc<learn::Learn>,
    pub irc: Arc<irc::Irc>,
    pub mail: Arc<mail::Mail>,
    pub debugger: Arc<debugger::Debugger>,
    pub update: Arc<update::Update>,
    pub config: Arc<config::Config>,
    pub guides: Arc<guides::Guides>,
    pub lsp: Arc<lsp::Servers>,
    /// The app's folder
    pub root: PathBuf,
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
    // Answer when it's ready
    let later = |work: Pin<Box<dyn Future<Output = Answer> + Send>>| {
        let (id, window) = (req.id.get().to_string(), window.clone());
        tokio::spawn(async move { window.reply(&id, work.await) });
    };
    let on_a_thread = |work: Box<dyn FnOnce() -> Answer + Send>| {
        let (id, window) = (req.id.get().to_string(), window.clone());
        tokio::task::spawn_blocking(move || window.reply(&id, work()));
    };

    match req.m.as_str() {
        // Only touches memory: answered on the spot
        m if m.starts_with("state.") => {
            let result = app.state.call(m, params);
            window.reply(req.id.get(), result);
        }
        "build.cancel" => window.reply(req.id.get(), app.runs.cancel(params)),
        m if terminal::METHODS.contains(&m) => {
            app.terminals.call(m, &well_formed(params), |result| window.reply(req.id.get(), result));
        }
        // Takes as long as a build, or as gdb: answered when it's ready
        m if m.starts_with("dbg.") => {
            let (id, window) = (req.id.get().to_string(), window.clone());
            app.debugger.call(m, &well_formed(params), move |result| window.reply(&id, result));
        }
        m if m.starts_with("update.") => {
            let (method, update) = (m.to_string(), app.update.clone());
            later(Box::pin(async move { update.call(&method).await }));
        }
        // Touches the disk, which can be slow: on a thread of its own, so a
        // big search doesn't hold up typing in a terminal
        m if files::METHODS.contains(&m) => {
            let (method, params) = (m.to_string(), well_formed(params));
            on_a_thread(Box::new(move || files::call(&method, &params)));
        }
        m if m.starts_with("guides.") => {
            let (method, params, guides) = (m.to_string(), well_formed(params), app.guides.clone());
            on_a_thread(Box::new(move || guides.call(&method, &params)));
        }
        "vaults.updateCourse" => {
            let app = app.clone();
            later(Box::pin(async move {
                let config = app.config.clone();
                let got = tokio::task::spawn_blocking(move || config.update_course()).await.map_err(|e| e.to_string())??;
                app.node.ask("config.reload", "{}").await?;
                answer(got)
            }));
        }
        "config.get" => window.reply(req.id.get(), answer(app.config.get())),
        "config.save" => {
            let (params, app) = (well_formed(params), app.clone());
            later(Box::pin(async move {
                let next = serde_json::from_str(&params).map_err(|e| format!("config.save: {e}"))?;
                let saved = app.config.save(&next)?;
                // the Node half has a copy
                app.node.ask("config.reload", "{}").await?;
                answer(saved)
            }));
        }
        // As long as a build takes
        m if build::METHODS.contains(&m) => {
            let (method, params, builder) = (m.to_string(), well_formed(params), app.builder.clone());
            later(Box::pin(async move { builder.call(&method, &params).await }));
        }
        m if learn::Learn::answers(m) => {
            let (method, params, learn) = (m.to_string(), well_formed(params), app.learn.clone());
            later(Box::pin(async move { learn.call(&method, &params).await }));
        }
        m if project::METHODS.contains(&m) => {
            let (method, params, config) = (m.to_string(), well_formed(params), app.config.clone());
            on_a_thread(Box::new(move || project::call(&method, &params, &config)));
        }
        m if m.starts_with("security.") || m == "man.page" => {
            let (method, params, builder) = (m.to_string(), well_formed(params), app.builder.clone());
            later(Box::pin(async move { security::call(&method, &params, &builder).await }));
        }
        m if m.starts_with("irc.") => {
            let (method, params, irc) = (m.to_string(), well_formed(params), app.irc.clone());
            later(Box::pin(async move { irc.call(&method, &params).await }));
        }
        m if m.starts_with("mail.") => {
            let (method, params, mail) = (m.to_string(), well_formed(params), app.mail.clone());
            later(Box::pin(async move { mail.call(&method, &params).await }));
        }
        "memviz.trace" => {
            let (params, builder) = (well_formed(params), app.builder.clone());
            later(Box::pin(async move { memory::trace(&params, &builder).await }));
        }
        m if m.starts_with("libs.") => {
            let (method, params, builder) = (m.to_string(), well_formed(params), app.builder.clone());
            later(Box::pin(async move { libraries::call(&method, &params, &builder).await }));
        }
        m if m.starts_with("git.") => {
            let (method, params) = (m.to_string(), well_formed(params));
            later(Box::pin(async move { git::call(&method, &params).await }));
        }
        // on the spot: what you type has to arrive in order
        m if m.starts_with("lsp.") => window.reply(req.id.get(), app.lsp.call(m, &well_formed(params))),
        "app.info" => window.reply(req.id.get(), about::info(&app.root)),
        "music.windows" => {
            let params = params.to_string();
            later(Box::pin(async move { about::music_in_windows(&params).await }));
        }
        // Not moved yet
        m => app.node.send(window.clone(), req.id.get(), m, params),
    }
}

/// A run's or a terminal's number, which the window may send as text
pub fn id(v: &serde_json::Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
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
pub struct Window {
    queue: UnboundedSender<Arc<str>>,
    /// Bytes in the queue
    waiting: Arc<AtomicUsize>,
}

impl Window {
    /// And the other end of the queue
    pub fn new() -> (Self, UnboundedReceiver<Arc<str>>) {
        let (queue, outbox) = unbounded_channel();
        (Window { queue, waiting: Arc::default() }, outbox)
    }
    pub fn reply(&self, id: &str, result: Answer) {
        let text = match result {
            Ok(r) => format!(r#"{{"id":{id},"r":{}}}"#, r.get()),
            Err(e) => format!(r#"{{"id":{id},"e":{}}}"#, serde_json::Value::from(e)),
        };
        self.send(text.into());
    }
    pub fn send(&self, text: Arc<str>) {
        // An error means the window has closed: nobody is waiting any more
        self.waiting.fetch_add(text.len(), Ordering::Relaxed);
        let _ = self.queue.send(text);
    }
    /// That much has gone out
    pub fn sent(&self, bytes: usize) {
        self.waiting.fetch_sub(bytes, Ordering::Relaxed);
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
    /// The same, with nothing in it changed: what a program printed is not ours
    /// to tidy up
    pub fn event_as_is(&self, name: &str, data: serde_json::Value) {
        self.broadcast(format!(r#"{{"ev":"{name}","d":{data}}}"#).into());
    }
    /// How many bytes the slowest window still has to get
    pub fn behind(&self) -> usize {
        self.open.lock().unwrap().values().map(|w| w.waiting.load(Ordering::Relaxed)).max().unwrap_or(0)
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
