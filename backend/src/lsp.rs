//! `lsp.*`: clangd and rust-analyzer, the programs that know about completion
//! and errors as you type. One per project; the editor speaks their language
//! (the Language Server Protocol) itself, so messages pass through unread.
//!
//! Each time the window loads is a session. A server can only be greeted
//! once, so a new session for the same project replaces the old server.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::config::Config;
use crate::paths::not_started;
use crate::roots;
use crate::rpc::{Answer, Windows, answer};
use crate::system::install_hint;

const RUST: &str = "rust-analyzer";

pub struct Servers {
    windows: Arc<Windows>,
    config: Arc<Config>,
    /// By project and program
    running: Mutex<HashMap<(String, String), Server>>,
}

struct Server {
    session: String,
    /// What to tell it. Dropping this stops the server.
    messages: UnboundedSender<String>,
}

#[derive(Deserialize)]
struct Params {
    #[serde(default)]
    root: String,
    #[serde(default)]
    session: String,
    #[serde(default = "clangd")]
    server: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    file: PathBuf,
}
fn clangd() -> String {
    "clangd".into()
}

impl Servers {
    pub fn new(windows: Arc<Windows>, config: Arc<Config>) -> Arc<Self> {
        Arc::new(Servers { windows, config, running: Mutex::default() })
    }

    pub fn call(self: &Arc<Self>, method: &str, params: &str) -> Answer {
        let p: Params = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        let key = (p.root.clone(), p.server.clone());
        match method {
            "lsp.root" => {
                let rust = p.file.extension().is_some_and(|e| e.eq_ignore_ascii_case("rs"));
                answer(json!({ "root": root_for(&p.file, rust), "server": if rust { RUST } else { "clangd" } }))
            }
            "lsp.start" => answer(self.start(p)?),
            "lsp.send" => {
                let running = self.running.lock().unwrap();
                answer(running.get(&key).is_some_and(|s| s.session == p.session && s.messages.send(p.message).is_ok()))
            }
            "lsp.stop" => {
                self.running.lock().unwrap().remove(&key);
                answer(true)
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    pub fn stop_all(&self) {
        self.running.lock().unwrap().clear();
    }

    fn start(self: &Arc<Self>, p: Params) -> Result<Value, String> {
        let key = (p.root.clone(), p.server.clone());
        let started = json!({ "root": p.root, "running": true });
        let mut running = self.running.lock().unwrap();
        if running.get(&key).is_some_and(|s| s.session == p.session) {
            return Ok(started);
        }
        running.remove(&key);
        let settings = &self.config.get()["clangd"];
        let (program, args) = if p.server == RUST {
            (RUST, vec![])
        } else {
            if settings["enabled"] == false {
                return Err("clangd is turned off in Settings".into());
            }
            let args = settings["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            (settings["command"].as_str().filter(|c| !c.is_empty()).unwrap_or("clangd"), args)
        };
        let mut cmd = Command::new(program);
        // (it logs a lot on stderr)
        cmd.args(args).current_dir(&p.root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // no console window
        let child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound if Path::new(&p.root).is_dir() => format!("{program} is not installed ({}); completion and errors-as-you-type are off", install_hint(program)),
            _ => not_started(program, &e),
        })?;
        let (messages, queue) = unbounded_channel();
        running.insert(key, Server { session: p.session.clone(), messages: messages.clone() });
        tokio::spawn(self.clone().look_after(child, queue, messages.downgrade(), p));
        Ok(started)
    }

    /// Carry messages both ways until it ends, or nobody wants it any more
    async fn look_after(self: Arc<Self>, mut child: Child, queue: UnboundedReceiver<String>, me: tokio::sync::mpsc::WeakUnboundedSender<String>, p: Params) {
        let about = |more: Value| {
            let mut v = json!({ "root": p.root, "session": p.session, "server": p.server });
            v.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
            v
        };
        let mut out = BufReader::new(child.stdout.take().expect("piped above"));
        let stdin = child.stdin.take().expect("piped above");
        let hear = async {
            while let Some(message) = next_message(&mut out).await {
                self.windows.event("lsp.message", about(json!({ "message": message })));
            }
        };
        // It ends by itself: its output closes. Or we've dropped the queue.
        tokio::select! {
            () = hear => {}
            () = tell(stdin, queue) => { let _ = child.start_kill(); }
        }
        let code = child.wait().await.ok().and_then(|s| s.code());
        {
            let mut running = self.running.lock().unwrap();
            let key = (p.root.clone(), p.server.clone());
            // unless a new session has taken its place
            if running.get(&key).is_some_and(|s| me.upgrade().is_some_and(|m| m.same_channel(&s.messages))) {
                running.remove(&key);
            }
        }
        self.windows.event("lsp.exit", about(json!({ "code": code })));
    }
}

async fn tell(mut stdin: ChildStdin, mut queue: UnboundedReceiver<String>) {
    while let Some(m) = queue.recv().await {
        if stdin.write_all(format!("Content-Length: {}\r\n\r\n{m}", m.len()).as_bytes()).await.is_err() {
            // it has stopped: its output closing is the end of it
            return std::future::pending().await;
        }
    }
}

/// `Content-Length: 123`, an empty line, and that many bytes of JSON
async fn next_message(out: &mut BufReader<ChildStdout>) -> Option<String> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if out.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        match (line.trim_end(), length) {
            ("", Some(n)) => {
                let mut body = vec![0; n];
                out.read_exact(&mut body).await.ok()?;
                return Some(String::from_utf8_lossy(&body).into_owned());
            }
            (header, _) => {
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().ok();
                }
            }
        }
    }
}

/// The project a file belongs to; without one, the nearest folder that has
/// something for clangd in it or is a git repository; or its own folder
fn root_for(file: &Path, rust: bool) -> PathBuf {
    let own = file.parent().unwrap_or(file).to_path_buf();
    if rust {
        return roots::cargo(file).unwrap_or(own);
    }
    let marked = |d: &&Path| ["compile_commands.json", "compile_flags.txt", ".clangd", ".git"].iter().any(|m| d.join(m).exists());
    roots::cmake(file).or_else(|| own.ancestors().find(marked).map(Path::to_path_buf)).unwrap_or(own)
}
