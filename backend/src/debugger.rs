//! The visual debugger: `dbg.*`. Breakpoints, stepping, the variables and the
//! call stack at each stop, and watches, for C, C++ and Rust. [`crate::gdb`]
//! does the talking; the Node half builds the program and says how to debug it
//! (`dbg.prepare`, in server/debugger.js).
//!
//! The program's own input and output go to a terminal tab, so `std::cin`
//! works while you debug. (On Windows it gets a console window instead.) A
//! crash pauses on the line that did it; so does a Rust panic.
//!
//! Two locks, held for different lengths of time:
//!
//! - `Session::talk`, for a whole conversation with gdb. Someone who clicks
//!   another stack frame while the variables are being read has to wait.
//! - the plain `Mutex`es, only to look at something or change it. Stop and
//!   Pause need no more than these, so they always work at once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

use crate::gdb::{Gdb, News};
use crate::node;
use crate::rpc::{Answer, Windows, answer};
use crate::terminal::Terminals;

const NOT_DEBUGGING: &str = "Not debugging: press Debug (Ctrl+Shift+D) first";
const NOTHING_TO_RETURN_TO: &str = "This is main: there's nothing to return to. Use Continue or Step over.";

pub struct Debugger {
    windows: Arc<Windows>,
    terminals: Arc<Terminals>,
    node: node::Sender,
    /// Held from Start until the program runs: a second Start waits its turn
    starting: tokio::sync::Mutex<()>,
    desk: Mutex<Desk>,
}

/// What stays when a session ends
#[derive(Default)]
struct Desk {
    session: Option<Arc<Session>>,
    /// The window's: file -> lines
    breakpoints: BTreeMap<String, Vec<u64>>,
    watches: Vec<String>,
    /// The last program's terminal, closed when the next one starts
    terminal: Option<String>,
}

struct Session {
    gdb: Gdb,
    terminal: Option<String>,
    talk: tokio::sync::Mutex<Talk>,
    live: Arc<Mutex<Live>>,
}

#[derive(Default)]
struct Live {
    running: bool,
    /// The last stop, as the windows were told
    paused: Option<Paused>,
}

struct Talk {
    /// Breakpoints gdb has
    set: Vec<Set>,
    /// Files whose breakpoints changed while the program ran
    changed: BTreeSet<String>,
    first: bool,
    /// The stack frame you chose to look at
    level: Option<u64>,
    step: Option<StepFrom>,
}

struct Set {
    number: String,
    file: String,
    /// Where it really is: the next line with code on it
    line: u64,
}

struct StepFrom {
    line: Option<u64>,
    func: Option<String>,
    tries: u32,
}

#[derive(Clone, Serialize)]
struct Paused {
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    func: Option<String>,
    frames: Vec<Frame>,
    level: u64,
    locals: Vec<Variable>,
    watches: Vec<Watched>,
    crashed: bool,
}

#[derive(Clone, Serialize)]
struct Frame {
    level: u64,
    func: String,
    file: String,
    /// The file as the compiler was given it
    short: String,
    line: u64,
    /// Not your code
    library: bool,
}

#[derive(Clone, Serialize)]
struct Variable {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    value: String,
    arg: bool,
}

#[derive(Clone, Serialize)]
struct Watched {
    expr: String,
    #[serde(flatten)]
    result: Evaluated,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "lowercase")]
enum Evaluated {
    Value(String),
    Error(String),
}

/// Node's answer to `dbg.prepare`
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prepared {
    exe: String,
    cwd: String,
    gdb: String,
    main_break: String,
    /// Anything else gdb should be told first
    #[serde(default)]
    gdb_commands: Vec<String>,
    target: String,
    lang: String,
    #[serde(default)]
    problems: Value,
    /// The environment, as JSON in a string: on Windows, answers from Node
    /// have their backslashes turned, and PATH should keep them
    env: String,
}

impl Debugger {
    pub fn new(windows: Arc<Windows>, terminals: Arc<Terminals>, node: node::Sender) -> Arc<Self> {
        Arc::new(Debugger { windows, terminals, node, starting: Default::default(), desk: Mutex::default() })
    }

    /// A `dbg.` method
    pub fn call(self: &Arc<Self>, method: &str, params: &str, reply: impl FnOnce(Answer) + Send + 'static) {
        let p: Value = match serde_json::from_str(params) {
            Ok(p) => p,
            Err(e) => return reply(Err(format!("{method}: {e}"))),
        };
        // Here, not in the task: tasks can overtake each other, and the last
        // breakpoints you set have to win
        match method {
            "dbg.setBreakpoints" => self.keep_breakpoints(&p["file"], &p["lines"]),
            "dbg.setWatches" => {
                let list = p["list"].as_array().into_iter().flatten().filter_map(Value::as_str);
                self.desk.lock().unwrap().watches = list.filter(|w| !w.trim().is_empty()).take(30).map(String::from).collect();
            }
            _ => {}
        }
        let (me, method) = (self.clone(), method.to_string());
        tokio::spawn(async move { reply(me.answer(&method, &p).await.and_then(answer)) });
    }

    async fn answer(self: &Arc<Self>, method: &str, p: &Value) -> Result<Value, String> {
        let ok = Ok(json!({ "ok": true }));
        let text = |k: &str| p[k].as_str().unwrap_or("");
        match method {
            "dbg.start" => self.start(p).await,
            "dbg.stop" => {
                if let Some(s) = self.session() {
                    self.end(&s, "Stopped.", None);
                }
                ok
            }
            "dbg.pause" => match self.session() {
                Some(s) if s.live.lock().unwrap().running => {
                    let _ = s.gdb.ask("-exec-interrupt").await;
                    ok
                }
                _ => Ok(json!({ "ok": false })),
            },
            "dbg.state" => Ok(self.state()),
            "dbg.setBreakpoints" => Ok(self.breakpoints_changed(text("file")).await),
            "dbg.setWatches" => Ok(self.watches_changed().await),
            _ => {
                let s = self.session().ok_or(NOT_DEBUGGING)?;
                let mut talk = s.talk.lock().await;
                if s.live.lock().unwrap().running {
                    return Err("The program is running: Pause first".into());
                }
                match method {
                    "dbg.resume" => s.resume(&mut talk, p["how"].as_str().unwrap_or("continue")).await?,
                    "dbg.runTo" => {
                        s.gdb.ask(&format!("-break-insert -t {}", quoted(&format!("{}:{}", slashes(text("file")), p["line"])))).await?;
                        s.gdb.ask("-exec-continue").await?;
                    }
                    "dbg.selectFrame" => {
                        talk.level = p["level"].as_u64();
                        let (reason, crashed) = s.live.lock().unwrap().paused.as_ref().map_or(("Paused.".into(), false), |p| (p.reason.clone(), p.crashed));
                        self.report(&s, &talk, reason, crashed).await;
                    }
                    "dbg.evaluate" => {
                        s.breakpoints_on(false).await;
                        let result = s.evaluate(text("expr"), 2000).await;
                        s.breakpoints_on(true).await;
                        return Ok(json!(result));
                    }
                    _ => return Err(format!("Unknown method {method}")),
                }
                ok
            }
        }
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.desk.lock().unwrap().session.clone()
    }

    fn is_current(&self, s: &Arc<Session>) -> bool {
        self.desk.lock().unwrap().session.as_ref().is_some_and(|c| Arc::ptr_eq(c, s))
    }

    fn state(&self) -> Value {
        let desk = self.desk.lock().unwrap();
        let live = desk.session.as_ref().map(|s| s.live.lock().unwrap());
        let running = live.as_ref().is_some_and(|l| l.running);
        json!({
            "active": live.is_some(), "running": running, "paused": live.filter(|_| !running).and_then(|l| l.paused.clone()),
            "breakpoints": desk.breakpoints, "watches": desk.watches, "terminal": desk.session.as_ref().and_then(|s| s.terminal.clone()),
        })
    }

    // ---- starting and ending ------------------------------------------------

    async fn start(self: &Arc<Self>, p: &Value) -> Result<Value, String> {
        let _turn = self.starting.lock().await;
        if let Some(s) = self.session() {
            self.end(&s, "", None);
        }
        let last = self.desk.lock().unwrap().terminal.take();
        if let Some(id) = last {
            self.terminals.call("pty.close", &json!({ "id": id }).to_string(), |_| {});
        }
        for (file, lines) in p["breakpoints"].as_object().into_iter().flatten() {
            self.keep_breakpoints(&json!(file), lines);
        }

        // Build it
        let ready = self.node.ask("dbg.prepare", &p.to_string()).await?;
        let ready: Value = serde_json::from_str(ready.get()).map_err(|e| e.to_string())?;
        if ready["ok"] != true {
            return Ok(ready);
        }
        let ready: Prepared = serde_json::from_value(ready).map_err(|e| format!("dbg.prepare: {e}"))?;
        let mut env: BTreeMap<String, String> = serde_json::from_str(&ready.env).map_err(|e| format!("dbg.prepare: {e}"))?;

        // A terminal for the program
        let (mut terminal, mut tty) = (None, None);
        if cfg!(unix) {
            let (terminals, title, env) = (self.terminals.clone(), format!("program: {}", ready.target), env.clone());
            let opened = tokio::task::spawn_blocking(move || terminals.open_for_program(title, env)).await.map_err(|e| e.to_string())?;
            tty = opened.1;
            self.desk.lock().unwrap().terminal = Some(opened.0.clone());
            terminal = Some(opened.0);
        }

        for (k, v) in [("LC_ALL", "C"), ("ASAN_OPTIONS", "detect_leaks=0:abort_on_error=1"), ("UBSAN_OPTIONS", "print_stacktrace=1"), ("RUST_BACKTRACE", "0")] {
            env.insert(k.into(), v.into());
        }
        let cannot = |why: String| json!({ "ok": false, "code": 1, "problems": [], "error": why });
        let s = match self.session_with(&ready, &env, terminal.clone()) {
            Ok(s) => s,
            Err(e) => {
                self.windows.event("dbg.ended", json!({ "message": format!("The debugger couldn't start: {e}"), "code": null, "terminal": terminal }));
                return Ok(cannot(e));
            }
        };
        let args = p["args"].as_str().unwrap_or("");
        if let Err(e) = self.run(&s, &ready, args, tty).await {
            self.end(&s, &format!("The debugger couldn't start: {e}"), None);
            return Ok(cannot(e));
        }
        let problems = if ready.problems.is_array() { ready.problems } else { json!([]) };
        Ok(json!({ "ok": true, "target": ready.target, "terminal": terminal, "code": 0, "problems": problems }))
    }

    /// Start gdb, and make this the session
    fn session_with(self: &Arc<Self>, ready: &Prepared, env: &BTreeMap<String, String>, terminal: Option<String>) -> Result<Arc<Session>, String> {
        let live = Arc::new(Mutex::new(Live::default()));
        let (stops, mut stopped) = unbounded_channel::<Option<Value>>();
        // gdb's messages are only for the windows while this is the session
        let current = Arc::new(AtomicBool::new(true));
        let gdb = Gdb::start(&ready.gdb, &ready.cwd, env, {
            let (live, windows, current) = (live.clone(), self.windows.clone(), current.clone());
            move |news| {
                if !current.load(Relaxed) {
                    return;
                }
                match news {
                    News::Going => live.lock().unwrap().running = true,
                    News::Record(kind, _) if kind == "running" => {
                        live.lock().unwrap().running = true;
                        windows.event("dbg.running", json!({}));
                    }
                    News::Record(kind, body) if kind == "stopped" => drop(stops.send(Some(body))),
                    News::Record(..) => {}
                    News::Console(text) if text.trim().is_empty() => {}
                    News::Console(text) => windows.event("dbg.console", json!({ "text": text })),
                    News::Program(text) => windows.event("dbg.output", json!({ "text": text })),
                    News::Exited => drop(stops.send(None)),
                }
            }
        })?;
        let talk = Talk { set: Vec::new(), changed: BTreeSet::new(), first: true, level: None, step: None };
        let s = Arc::new(Session { gdb, terminal, talk: tokio::sync::Mutex::new(talk), live });
        self.desk.lock().unwrap().session = Some(s.clone());
        // Each stop takes some talking, which the task that hears gdb can't do
        let me = self.clone();
        tokio::spawn({
            let s = s.clone();
            async move {
                while let Some(Some(body)) = stopped.recv().await {
                    me.stopped(&s, &body).await;
                }
                me.end(&s, "The debugger stopped.", None);
                current.store(false, Relaxed);
            }
        });
        Ok(s)
    }

    async fn run(&self, s: &Arc<Session>, ready: &Prepared, args: &str, tty: Option<String>) -> Result<(), String> {
        let mut talk = s.talk.lock().await;
        let gdb = &s.gdb;
        // without mi-async, gdb doesn't listen while the program runs, and Pause does nothing
        let _ = gdb.ask("-gdb-set mi-async on").await;
        let _ = gdb.ask("-gdb-set unwindonsignal on").await;
        for setting in ["pagination off", "confirm off", "print elements 64", "print repeats 10"] {
            gdb.ask(&format!("-gdb-set {setting}")).await?;
        }
        gdb.ask(&format!("-file-exec-and-symbols {}", quoted(&slashes(&ready.exe)))).await?;
        if !args.is_empty() {
            gdb.ask(&format!("-exec-arguments {args}")).await?;
        }
        if let Some(tty) = tty {
            gdb.ask(&format!("-inferior-tty-set {tty}")).await?;
        }
        if cfg!(windows) {
            let _ = gdb.ask("-gdb-set new-console on").await;
        }
        for command in ready.gdb_commands.iter().map(String::as_str).chain(skips(&ready.lang).iter().copied()) {
            let _ = gdb.ask(&format!("-interpreter-exec console {}", quoted(command))).await;
        }
        let files: Vec<String> = self.desk.lock().unwrap().breakpoints.keys().cloned().collect();
        for file in files {
            self.insert(s, &mut talk, &file).await;
        }
        if ready.lang == "rust" {
            // every panic goes through panic_fmt (rust_panic's name moves between versions)
            for f in ["core::panicking::panic_fmt", "rust_panic"] {
                let _ = gdb.ask(&format!("-break-insert -f {}", quoted(f))).await;
            }
        }
        // no breakpoints you set: stop at the start of main
        if talk.set.is_empty() {
            gdb.ask(&format!("-break-insert -t {}", ready.main_break)).await?;
        }
        if self.is_current(s) {
            self.windows.event("dbg.started", json!({ "target": ready.target, "terminal": s.terminal, "lang": ready.lang }));
        }
        gdb.ask("-exec-run").await.map(drop)
    }

    /// Does nothing if it has already ended
    fn end(&self, s: &Arc<Session>, message: &str, code: Option<u32>) {
        if self.desk.lock().unwrap().session.take_if(|c| Arc::ptr_eq(c, s)).is_some() {
            s.gdb.quit();
            self.windows.event("dbg.ended", json!({ "message": message, "code": code, "terminal": s.terminal }));
        }
    }

    /// The app is closing: the program goes too
    pub async fn stop(&self) {
        let session = self.desk.lock().unwrap().session.take();
        if let Some(s) = session {
            s.gdb.quit();
            let _ = tokio::time::timeout(Duration::from_secs(2), s.gdb.gone()).await;
        }
    }

    // ---- a stop -------------------------------------------------------------

    async fn stopped(&self, s: &Arc<Session>, d: &Value) {
        let field = |k: &str| d[k].as_str();
        let why = field("reason").unwrap_or("");
        if why.starts_with("exited") {
            let signal = field("signal-name").unwrap_or("a signal");
            let (message, code) = match why {
                "exited-signalled" => (format!("The program was killed by {signal}."), None),
                _ => {
                    // gdb gives it in octal
                    let code = u32::from_str_radix(field("exit-code").unwrap_or("0"), 8).unwrap_or(0);
                    (format!("The program finished (exit code {code})."), Some(code))
                }
            };
            return self.end(s, &message, code);
        }
        let mut talk = s.talk.lock().await;
        // Step into over a line whose only calls are library code (skipped)
        // stops on the same line again: step once more, so F11 moves on
        let at = &d["frame"];
        if let Some(from) = &mut talk.step
            && matches!(why, "end-stepping-range" | "function-finished")
            && from.tries < 3
            && number(&at["line"]) == from.line
            && at["func"].as_str() == from.func.as_deref()
        {
            from.tries += 1;
            let _ = s.gdb.ask("-exec-step").await;
            return;
        }
        talk.step = None;
        talk.level = None;
        s.live.lock().unwrap().running = false;
        for file in std::mem::take(&mut talk.changed) {
            self.insert(s, &mut talk, &file).await;
        }
        let signal = field("signal-name").unwrap_or("");
        let first = std::mem::replace(&mut talk.first, false);
        let reason = match why {
            "breakpoint-hit" if first && field("disp") == Some("del") => "Paused at the start. Click left of a line number to add a breakpoint, then Continue (F5).".into(),
            "breakpoint-hit" => "Stopped at a breakpoint.".into(),
            "end-stepping-range" => "Stepped.".into(),
            "function-finished" => match field("return-value") {
                Some(v) => format!("Returned from the function. It gave back {}.", short(v, 120)),
                None => "Returned from the function.".into(),
            },
            "location-reached" => "Reached the line.".into(),
            "signal-received" => signal_words(signal, field("signal-meaning").unwrap_or("a signal")),
            _ => "Paused.".into(),
        };
        let crashed = why == "signal-received" && !signal.contains("SIGINT") && !signal.contains("SIGTRAP");
        self.report(s, &talk, reason, crashed).await;
    }

    /// Everything the window shows while the program is paused
    async fn report(&self, s: &Arc<Session>, talk: &Talk, reason: String, crashed: bool) {
        let frames = s.frames().await;
        let panicked = frames.iter().any(|f| ["rust_panic", "rust_begin_unwind", "panic_fmt"].iter().any(|p| f.func.contains(p)));
        // stopped inside a library: show the line of yours that called it
        let yours = || match frames.first() {
            Some(top) if top.library => frames.iter().find(|f| !f.library).map_or(0, |f| f.level),
            _ => 0,
        };
        let level = talk.level.unwrap_or_else(yours);
        if level > 0 {
            let _ = s.gdb.ask(&format!("-stack-select-frame {level}")).await;
        }
        let locals = s.variables().await;
        let watches = self.watched(s).await;
        let reason = if panicked { "The program panicked. The highlighted line is where; the panic message is in the program's terminal.".into() } else { reason };
        let at = frames.iter().find(|f| f.level == level).or(frames.first());
        let paused = Paused { reason, file: at.map(|f| f.file.clone()), line: at.map(|f| f.line), func: at.map(|f| f.func.clone()), level, locals, watches, crashed, frames };
        self.tell(s, paused);
    }

    fn tell(&self, s: &Arc<Session>, paused: Paused) {
        // stopped meanwhile: what gdb said is no use
        if self.is_current(s) {
            s.live.lock().unwrap().paused = Some(paused.clone());
            self.windows.event("dbg.paused", paused);
        }
    }

    async fn watched(&self, s: &Session) -> Vec<Watched> {
        let list = self.desk.lock().unwrap().watches.clone();
        let mut out = Vec::new();
        if list.is_empty() {
            return out;
        }
        s.breakpoints_on(false).await;
        for expr in list {
            let result = match s.evaluate(&expr, 400).await {
                Evaluated::Error(e) => Evaluated::Error(match e.strip_prefix("No symbol \"").and_then(|e| e.strip_suffix("\" in current context.")) {
                    Some(name) => format!("{name} isn't defined here"),
                    None => e,
                }),
                value => value,
            };
            out.push(Watched { expr, result });
        }
        s.breakpoints_on(true).await;
        out
    }

    // ---- breakpoints and watches ----------------------------------------------

    fn keep_breakpoints(&self, file: &Value, lines: &Value) {
        let Some(file) = file.as_str() else { return };
        let lines: BTreeSet<u64> = lines.as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|n| *n > 0).collect();
        let breakpoints = &mut self.desk.lock().unwrap().breakpoints;
        if lines.is_empty() {
            breakpoints.remove(file);
        } else {
            breakpoints.insert(file.into(), lines.into_iter().collect());
        }
    }

    fn lines(&self, file: &str) -> Vec<u64> {
        self.desk.lock().unwrap().breakpoints.get(file).cloned().unwrap_or_default()
    }

    async fn breakpoints_changed(&self, file: &str) -> Value {
        let mut actual = None;
        if let Some(s) = self.session() {
            let mut talk = s.talk.lock().await;
            let running = s.live.lock().unwrap().running;
            if running {
                talk.changed.insert(file.into());
            } else {
                self.insert(&s, &mut talk, file).await;
            }
            actual = Some(talk.set.iter().filter(|b| b.file == file).map(|b| b.line).collect::<Vec<_>>());
        }
        let lines = self.lines(file);
        json!({ "ok": true, "file": file, "actual": actual.as_ref().unwrap_or(&lines), "lines": lines })
    }

    /// Give gdb a file's breakpoints, in place of the ones it has
    async fn insert(&self, s: &Session, talk: &mut Talk, file: &str) {
        let (old, rest): (Vec<Set>, Vec<Set>) = std::mem::take(&mut talk.set).into_iter().partition(|b| b.file == file);
        talk.set = rest;
        if !old.is_empty() {
            let numbers: Vec<&str> = old.iter().map(|b| b.number.as_str()).collect();
            let _ = s.gdb.ask(&format!("-break-delete {}", numbers.join(" "))).await;
        }
        for line in self.lines(file) {
            // an error: no code there, so it just isn't set
            if let Ok(r) = s.gdb.ask(&format!("-break-insert -f {}", quoted(&format!("{}:{line}", slashes(file))))).await {
                let b = &r["bkpt"];
                talk.set.push(Set { number: b["number"].as_str().unwrap_or("").into(), file: file.into(), line: number(&b["line"]).unwrap_or(line) });
            }
        }
    }

    async fn watches_changed(&self) -> Value {
        if let Some(s) = self.session() {
            let _talk = s.talk.lock().await;
            let paused = Some(s.live.lock().unwrap()).filter(|l| !l.running).and_then(|l| l.paused.clone());
            if let Some(mut paused) = paused {
                paused.watches = self.watched(&s).await;
                self.tell(&s, paused);
            }
        }
        json!({ "ok": true, "watches": self.desk.lock().unwrap().watches })
    }
}

impl Session {
    async fn resume(&self, talk: &mut Talk, how: &str) -> Result<(), String> {
        let command = match how {
            "continue" => "-exec-continue",
            "next" => "-exec-next",
            "step" => "-exec-step",
            "finish" => "-exec-finish",
            _ => return Err(format!("Unknown step {how}")),
        };
        // you were looking at another frame: step from there
        let level = talk.level.filter(|l| *l > 0);
        if let Some(level) = level {
            let _ = self.gdb.ask(&format!("-stack-select-frame {level}")).await;
        }
        talk.step = None;
        if how == "step" && level.is_none() {
            talk.step = self.live.lock().unwrap().paused.as_ref().map(|p| StepFrom { line: p.line, func: p.func.clone(), tries: 0 });
        }
        match self.gdb.ask(command).await {
            Err(e) if e.contains("outermost frame") => Err(NOTHING_TO_RETURN_TO.into()),
            other => other.map(drop),
        }
    }

    async fn frames(&self) -> Vec<Frame> {
        let r = self.gdb.ask("-stack-list-frames 0 40").await.unwrap_or_default();
        let one = |f: &Value| {
            let text = |k: &str| f[k].as_str().filter(|s| !s.is_empty());
            let full = text("fullname").or(text("file")).unwrap_or("");
            Frame {
                level: number(&f["level"]).unwrap_or(0),
                func: text("func").unwrap_or("??").into(),
                file: full.into(),
                short: text("file").unwrap_or("").into(),
                line: number(&f["line"]).unwrap_or(0),
                library: is_library(full),
            }
        };
        r["stack"].as_array().into_iter().flatten().map(one).collect()
    }

    async fn variables(&self) -> Vec<Variable> {
        let (typed, full) = tokio::join!(self.gdb.ask("-stack-list-variables --simple-values"), self.gdb.ask("-stack-list-variables --all-values"));
        let (typed, full) = (typed.unwrap_or_default(), full.unwrap_or_default());
        let list = |r: &Value| r["variables"].as_array().cloned().unwrap_or_default();
        // two of one name (an inner block's hides the outer): the last one's type, as gdb lists them
        let types: BTreeMap<String, String> = list(&typed).iter().filter_map(|v| Some((v["name"].as_str()?.into(), v["type"].as_str()?.into()))).collect();
        let one = |v: &Value| {
            let name = v["name"].as_str()?;
            // the compiler's own helpers (__for_range, __for_begin...) aren't yours
            (!name.starts_with("__")).then(|| Variable {
                name: name.into(),
                kind: types.get(name).cloned().unwrap_or_default(),
                value: short(v["value"].as_str().unwrap_or(""), 400),
                arg: v["arg"] == "1",
            })
        };
        list(&full).iter().filter_map(one).collect()
    }

    /// An expression can call your functions: `twice(4)`. A breakpoint in one
    /// would stop inside the watch, and leave the call on the stack; so they're
    /// off meanwhile. (A call that crashes is undone: `unwindonsignal`.)
    async fn breakpoints_on(&self, on: bool) {
        let _ = self.gdb.ask(if on { "-break-enable" } else { "-break-disable" }).await;
    }

    async fn evaluate(&self, expr: &str, longest: usize) -> Evaluated {
        match self.gdb.ask(&format!("-data-evaluate-expression {}", quoted(expr))).await {
            Ok(r) => Evaluated::Value(short(r["value"].as_str().unwrap_or(""), longest)),
            Err(e) => Evaluated::Error(e),
        }
    }
}

// ---- small things -------------------------------------------------------------

/// gdb gives numbers as text
fn number(v: &Value) -> Option<u64> {
    v.as_str()?.parse().ok()
}

/// As gdb wants a string
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// gdb on Windows takes C:/x, and reads \x as an escape
fn slashes(file: &str) -> String {
    if cfg!(windows) { file.replace('\\', "/") } else { file.into() }
}

fn short(s: &str, longest: usize) -> String {
    match s.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.into(),
    }
}

/// Is this someone else's code (the standard library, the Rust runtime)?
fn is_library(file: &str) -> bool {
    static PLACES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/usr/(include|lib|share)/|/rustc/|/lib/rustlib/|/include/c\+\+/|libstdc\+\+|/libcxx/|/mingw/include/").expect("a pattern"));
    file.is_empty() || PLACES.is_match(&file.replace('\\', "/")) || !Path::new(file).exists()
}

/// What gdb shouldn't step into, so Step into (F11) stays in your code
fn skips(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" => &["skip -rfu ^core::", "skip -rfu ^alloc::", "skip -rfu ^std::", "skip -rfu ^<"],
        _ => &[
            "skip -gfi /usr/include/*",
            "skip -gfi /usr/include/*/*",
            "skip -gfi /usr/include/*/*/*",
            "skip -gfi /usr/include/c++/*/*",
            "skip -gfi /usr/include/c++/*/bits/*",
            "skip -rfu ^std::",
        ],
    }
}

fn signal_words(name: &str, meaning: &str) -> String {
    match name {
        "SIGSEGV" => "The program crashed: a segmentation fault. It used memory it doesn't own (a NULL, freed or wild pointer). The highlighted line did it.",
        "SIGABRT" => "The program stopped itself (abort). If AddressSanitizer or UBSan found a bug, its report is in the program's terminal; the call stack shows where.",
        "SIGFPE" => "The program crashed: an arithmetic error, usually dividing by zero.",
        "SIGILL" => "The program stopped on an illegal instruction: on OpenBSD and Windows, that's how UBSan reports undefined behaviour.",
        "SIGINT" | "SIGTRAP" | "0" => "Paused.",
        _ => return format!("The program got {name} ({meaning})."),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_code() {
        for f in ["", "/usr/include/c++/13/bits/stl_vector.h", "/rustc/abc/library/std/src/panicking.rs", "C:\\w64devkit\\mingw\\include\\x.h", "/not/there.c"] {
            assert!(is_library(f), "{f}");
        }
        assert!(!is_library(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")));
    }

    #[test]
    fn cut_and_quoted() {
        assert_eq!(short("héé", 2), "hé…");
        assert_eq!(short("hé", 2), "hé");
        assert_eq!(quoted(r#"a"\b"#), r#""a\"\\b""#);
    }
}
