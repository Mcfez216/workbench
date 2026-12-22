//! The Node half: server/bridge.js, a child process that answers every method
//! that hasn't been moved to Rust. One JSON message per line, each way.
//!
//! It works the other way round too: Node code that isn't moved yet can ask
//! for something that is ([`Asked`]).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::rpc::{Answer, Window, Windows};
use crate::run::{self, Runs};
use crate::terminal::{self, Terminals};

const GONE: &str = "The Node half of the backend has stopped. Your files are safe to save; then restart the app";

/// Requests Node hasn't answered yet. Two windows both count from 1, so each
/// request gets a number of ours, and this says whose it was.
struct Waiting {
    next: u64,
    from: HashMap<u64, Asker>,
    /// Node's stdin, through a queue. None once Node has stopped.
    pipe: Option<UnboundedSender<String>>,
}

enum Asker {
    /// With the id it used
    Window(Window, String),
    /// Rust code that needs something Node still does
    Us(oneshot::Sender<Answer>),
}

impl Asker {
    fn answer(self, result: Answer) {
        match self {
            Asker::Window(window, id) => window.reply(&id, result),
            Asker::Us(waiting) => drop(waiting.send(result)),
        }
    }
}

#[derive(Clone)]
pub struct Sender(Arc<Mutex<Waiting>>);

impl Sender {
    pub fn send(&self, window: Window, id: &str, method: &str, params: &str) {
        self.pass_on(Asker::Window(window, id.to_string()), method, params);
    }

    /// The same, from Rust code
    pub async fn ask(&self, method: &str, params: &str) -> Answer {
        let (tx, rx) = oneshot::channel();
        self.pass_on(Asker::Us(tx), method, params);
        rx.await.unwrap_or(Err(GONE.into()))
    }

    fn pass_on(&self, asker: Asker, method: &str, params: &str) {
        let mut w = self.0.lock().unwrap();
        let Some(pipe) = &w.pipe else { return asker.answer(Err(GONE.into())) };
        let ours = w.next;
        let method = serde_json::Value::from(method);
        // A closed queue means Node just stopped: stopped() answers this one.
        // JSON text can't contain a newline unless someone put one between
        // values, which would cut the message in two.
        let _ = pipe.send(format!("{{\"id\":{ours},\"m\":{method},\"p\":{}}}\n", params.replace(['\n', '\r'], " ")));
        w.next += 1;
        w.from.insert(ours, asker);
    }

    fn answer_node(&self, ask: u64, result: Answer) {
        match result {
            Ok(r) => self.tell_node(ask, "r", r.get()),
            Err(e) => self.tell_node(ask, "e", &serde_json::Value::from(e).to_string()),
        }
    }

    /// `key`: r (the answer), e (an error) or part (something before the answer)
    fn tell_node(&self, ask: u64, key: &str, json: &str) {
        let text = format!("{{\"answer\":{ask},\"{key}\":{json}}}\n");
        if let Some(pipe) = &self.0.lock().unwrap().pipe {
            let _ = pipe.send(text);
        }
    }

    /// Node has gone: tell everyone who is still waiting, and stop accepting
    fn stopped(&self) {
        let mut w = self.0.lock().unwrap();
        w.pipe = None;
        for asker in std::mem::take(&mut w.from).into_values() {
            asker.answer(Err(GONE.into()));
        }
    }
}

pub struct Node {
    child: Child,
    sender: Sender,
}

#[derive(Deserialize)]
struct FromNode<'a> {
    id: Option<u64>,
    #[serde(borrow)]
    r: Option<&'a RawValue>,
    e: Option<String>,
    /// Or: a question from Node, with `m` and `p` as in a window's message
    ask: Option<u64>,
    #[serde(default)]
    m: String,
    #[serde(borrow)]
    p: Option<&'a RawValue>,
}

impl Node {
    pub async fn start(program: &str, root: &Path, windows: Arc<Windows>, runs: Arc<Runs>, terminals: Arc<Terminals>) -> Result<Node, String> {
        let mut cmd = Command::new(program);
        cmd.arg(root.join("server").join("bridge.js")).stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
        let mut child = cmd.spawn().map_err(|e| format!("couldn't start {program}: {e}"))?;

        let mut stdin = child.stdin.take().expect("piped above");
        let mut lines = BufReader::new(child.stdout.take().expect("piped above")).lines();

        // Its first line says that every module loaded
        match tokio::time::timeout(Duration::from_secs(60), lines.next_line()).await {
            Ok(Ok(Some(_))) => {}
            Ok(_) => return Err("the Node half stopped while starting (its message is above)".into()),
            Err(_) => return Err("the Node half didn't start within a minute".into()),
        }

        let (pipe, mut queue) = unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
            // stdin is dropped here, which closes the pipe: bridge.js stops
        });

        let sender = Sender(Arc::new(Mutex::new(Waiting { next: 1, from: HashMap::new(), pipe: Some(pipe) })));
        tokio::spawn(read_answers(lines, sender.clone(), windows, runs, terminals));
        Ok(Node { child, sender })
    }

    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// Close the pipe, and give Node time to end the programs it started
    pub async fn stop(&mut self) {
        self.sender.stopped();
        if tokio::time::timeout(crate::STOP_TIME, self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}

/// What Node can ask for
struct Asked {
    node: Sender,
    windows: Arc<Windows>,
    runs: Arc<Runs>,
    terminals: Arc<Terminals>,
}

impl Asked {
    /// Answer now if it's quick; a program that runs gets a task of its own
    fn call(&self, ask: u64, method: &str, params: &str) {
        let node = self.node.clone();
        match method {
            "pty.open" => match args::<terminal::Open>(method, params) {
                Ok(p) => {
                    let terminals = self.terminals.clone();
                    tokio::task::spawn_blocking(move || node.answer_node(ask, native(&terminals.open(p))));
                }
                Err(e) => node.answer_node(ask, Err(e)),
            },
            "pty.close" => self.terminals.call(method, params, |r| node.answer_node(ask, r)),
            "run.stream" => match args::<run::Stream>(method, params) {
                Ok(p) => {
                    let (runs, windows) = (self.runs.clone(), self.windows.clone());
                    tokio::spawn(async move {
                        let part = |lines: &[String]| node.tell_node(ask, "part", &serde_json::json!(lines).to_string());
                        let done = runs.stream(p, &windows, part).await;
                        node.answer_node(ask, native(&done));
                    });
                }
                Err(e) => node.answer_node(ask, Err(e)),
            },
            "run.capture" => match args::<run::Capture>(method, params) {
                Ok(p) => {
                    let runs = self.runs.clone();
                    tokio::spawn(async move { node.answer_node(ask, native(&runs.capture(p).await)) });
                }
                Err(e) => node.answer_node(ask, Err(e)),
            },
            _ => node.answer_node(ask, Err(format!("Unknown method {method}"))),
        }
    }
}

fn args<T: DeserializeOwned>(method: &str, params: &str) -> Result<T, String> {
    serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))
}

/// An answer for Node, not for a window: it compares paths with its own, so
/// on Windows they keep their backslashes until Node passes them on
fn native<T: Serialize>(value: &T) -> Answer {
    to_raw_value(value).map_err(|e| e.to_string())
}

async fn read_answers(mut lines: Lines<BufReader<ChildStdout>>, sender: Sender, windows: Arc<Windows>, runs: Arc<Runs>, terminals: Arc<Terminals>) {
    let asked = Asked { node: sender.clone(), windows: windows.clone(), runs, terminals };
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<FromNode>(&line) else {
            eprintln!("from Node, not a message: {line}");
            continue;
        };
        if let Some(ask) = msg.ask {
            asked.call(ask, &msg.m, msg.p.map_or("{}", RawValue::get));
            continue;
        }
        let Some(id) = msg.id else {
            windows.broadcast(line.into());
            continue;
        };
        let asked = sender.0.lock().unwrap().from.remove(&id);
        if let Some(asker) = asked {
            asker.answer(match (msg.e, msg.r) {
                (Some(e), _) => Err(e),
                (None, Some(r)) => Ok(r.to_owned()),
                (None, None) => Ok(RawValue::NULL.to_owned()),
            });
        }
    }
    sender.stopped();
}
