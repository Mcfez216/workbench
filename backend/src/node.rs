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

use serde::Deserialize;
use serde_json::value::{RawValue, to_raw_value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::parse::Parser;
use crate::rpc::{Answer, Window, Windows};

const GONE: &str = "The Node half of the backend has stopped. Your files are safe to save; then restart the app";

/// Requests Node hasn't answered yet. Two windows both count from 1, so each
/// request gets a number of ours, and this says whose it was.
struct Waiting {
    next: u64,
    /// ours -> (the window, the id it used)
    from: HashMap<u64, (Window, String)>,
    /// Node's stdin, through a queue. None once Node has stopped.
    pipe: Option<UnboundedSender<String>>,
}

#[derive(Clone)]
pub struct Sender(Arc<Mutex<Waiting>>);

impl Sender {
    pub fn send(&self, window: Window, id: &str, method: &str, params: &str) {
        let mut w = self.0.lock().unwrap();
        let Some(pipe) = &w.pipe else { return window.reply(id, Err(GONE.into())) };
        let ours = w.next;
        let method = serde_json::Value::from(method);
        // A closed queue means Node just stopped: stopped() answers this one.
        // JSON text can't contain a newline unless someone put one between
        // values, which would cut the message in two.
        let _ = pipe.send(format!("{{\"id\":{ours},\"m\":{method},\"p\":{}}}\n", params.replace(['\n', '\r'], " ")));
        w.next += 1;
        w.from.insert(ours, (window, id.to_string()));
    }

    fn answer_node(&self, ask: u64, result: Answer) {
        let text = match result {
            Ok(r) => format!("{{\"answer\":{ask},\"r\":{}}}\n", r.get()),
            Err(e) => format!("{{\"answer\":{ask},\"e\":{}}}\n", serde_json::Value::from(e)),
        };
        if let Some(pipe) = &self.0.lock().unwrap().pipe {
            let _ = pipe.send(text);
        }
    }

    /// Node has gone: tell everyone who is still waiting, and stop accepting
    fn stopped(&self) {
        let mut w = self.0.lock().unwrap();
        w.pipe = None;
        for (window, id) in std::mem::take(&mut w.from).into_values() {
            window.reply(&id, Err(GONE.into()));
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
    pub async fn start(program: &str, root: &Path, windows: Arc<Windows>) -> Result<Node, String> {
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
        tokio::spawn(read_answers(lines, sender.clone(), windows));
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
#[derive(Default)]
struct Asked {
    /// The builds and programs running now, by the number Node gave each
    parsers: HashMap<u64, Parser>,
}

#[derive(Deserialize)]
struct Feed {
    id: u64,
    cwd: String,
    source: Option<String>,
    lines: Vec<String>,
    /// Send back the problems so far
    want: bool,
    /// There are no more lines
    end: bool,
}

impl Asked {
    fn call(&mut self, method: &str, params: &str) -> Answer {
        match method {
            "parse.feed" => {
                let f: Feed = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
                let parser = self.parsers.entry(f.id).or_insert_with(|| Parser::new(&f.cwd, f.source));
                for line in &f.lines {
                    parser.line(line);
                }
                // Not rpc::answer: Node compares these paths with its own, so
                // on Windows they keep their backslashes until it passes them on
                let problems = to_raw_value(&f.want.then(|| parser.problems())).map_err(|e| e.to_string());
                if f.end {
                    self.parsers.remove(&f.id);
                }
                problems
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }
}

async fn read_answers(mut lines: Lines<BufReader<ChildStdout>>, sender: Sender, windows: Arc<Windows>) {
    let mut asked = Asked::default();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<FromNode>(&line) else {
            eprintln!("from Node, not a message: {line}");
            continue;
        };
        if let Some(ask) = msg.ask {
            // here and now: a program's lines have to be read in order
            sender.answer_node(ask, asked.call(&msg.m, msg.p.map_or("{}", RawValue::get)));
            continue;
        }
        let Some(id) = msg.id else {
            windows.broadcast(line.into());
            continue;
        };
        let asked = sender.0.lock().unwrap().from.remove(&id);
        if let Some((window, id)) = asked {
            window.reply(&id, match (msg.e, msg.r) {
                (Some(e), _) => Err(e),
                (None, Some(r)) => Ok(r.to_owned()),
                (None, None) => Ok(RawValue::NULL.to_owned()),
            });
        }
    }
    sender.stopped();
}
